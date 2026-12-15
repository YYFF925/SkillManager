//! ACP stdio JSON-RPC：拉起当前 ACP 兼容 CLI，按协议声明 Host 工具，支持取消与会话复用。

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
#[cfg(not(windows))]
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::tools;
use crate::invoke::InvokeSource;
use crate::HostRuntime;

#[cfg(windows)]
#[path = "acp_win.rs"]
mod acp_win;

/// Windows ACP CreateProcess：隐藏 ConPTY（不用 CREATE_NO_WINDOW，也不用会抢走管道的 CREATE_NEW_CONSOLE）。
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const ACP_SW_HIDE: u16 = 0;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const ACP_STARTF_USESHOWWINDOW: u32 = 0x0000_0001;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const ACP_STARTF_USEPOSITION: u32 = 0x0000_0004;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const ACP_STARTF_USESTDHANDLES: u32 = 0x0000_0100;
/// ConPTY 列宽：过窄会在多字节 UTF-8 中间插 CR/LF。i16 上限 32767。
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const ACP_CONPTY_COLS: i16 = 32766;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const ACP_CONPTY_ROWS: i16 = 80;
/// 把可能闪现的控制台放到屏外（配合 STARTF_USEPOSITION）。
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const ACP_CONPTY_OFFSCREEN: u32 = (-32000i32) as u32;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const ACP_CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const ACP_CREATE_UNICODE_ENVIRONMENT: u32 = 0x0000_0400;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const ACP_EXTENDED_STARTUPINFO_PRESENT: u32 = 0x0008_0000;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const ACP_CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// ConPTY + `STARTF_USESTDHANDLES` 且 stdin/stdout/stderr 为空：子进程用伪控制台，
/// 不继承 Host 重定向句柄（microsoft/terminal#15814）。ACP JSON 走 CreatePseudoConsole 那对管道。
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn windows_acp_create_flags() -> (u32, u16, u32) {
    (
        ACP_STARTF_USESHOWWINDOW | ACP_STARTF_USESTDHANDLES | ACP_STARTF_USEPOSITION,
        ACP_SW_HIDE,
        ACP_EXTENDED_STARTUPINFO_PRESENT | ACP_CREATE_UNICODE_ENVIRONMENT,
    )
}

/// ConPTY 子进程不继承 Host 句柄；ACP 管道是 HPCON 自己的。
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const ACP_CONPTY_INHERIT_HANDLES: i32 = 0;

const INIT_TIMEOUT: Duration = Duration::from_secs(30);
const PROMPT_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const FS_READ_MAX: usize = 200_000;

#[derive(Clone, Debug)]
pub struct DetectedCli {
    pub cli_id: String,
    pub binary_path: PathBuf,
    pub installed_by_app: bool,
    pub acp_args: Vec<String>,
    pub user_selected: bool,
}

struct LiveTask {
    cancel: Arc<AtomicBool>,
    pid: Mutex<Option<u32>>,
}

struct LiveAcp {
    proc: AcpProc,
    acp_session_id: String,
    cli_path: PathBuf,
}

#[derive(Clone, Debug, Default)]
struct SessionModels {
    current_id: Option<String>,
    available: Vec<ModelChoice>,
}

#[derive(Clone, Debug)]
struct ModelChoice {
    id: String,
    name: String,
}

impl Drop for LiveAcp {
    fn drop(&mut self) {
        kill_child(&mut self.proc.child);
    }
}

fn tasks() -> &'static Mutex<HashMap<String, LiveTask>> {
    static TASKS: std::sync::OnceLock<Mutex<HashMap<String, LiveTask>>> =
        std::sync::OnceLock::new();
    TASKS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn sessions() -> &'static Mutex<HashMap<String, Arc<Mutex<Option<LiveAcp>>>>> {
    static SESSIONS: std::sync::OnceLock<Mutex<HashMap<String, Arc<Mutex<Option<LiveAcp>>>>>> =
        std::sync::OnceLock::new();
    SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn session_slot(host_session: &str) -> Arc<Mutex<Option<LiveAcp>>> {
    let mut map = sessions().lock().expect("ACP session map");
    map.entry(host_session.to_string())
        .or_insert_with(|| Arc::new(Mutex::new(None)))
        .clone()
}

fn model_cache() -> &'static Mutex<HashMap<String, SessionModels>> {
    static MODEL_CACHE: std::sync::OnceLock<Mutex<HashMap<String, SessionModels>>> =
        std::sync::OnceLock::new();
    MODEL_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cache_models(host_session: &str, models: &SessionModels) {
    if models.available.is_empty() && models.current_id.is_none() {
        return;
    }
    if let Ok(mut map) = model_cache().lock() {
        map.insert(host_session.to_string(), models.clone());
    }
}

/// 会话槽位是否正被进行中的对话轮次占用。
pub(crate) fn is_session_busy(host_session: &str) -> bool {
    let slot = session_slot(host_session);
    matches!(slot.try_lock(), Err(std::sync::TryLockError::WouldBlock))
}

/// 非阻塞读取会话模型列表；会话忙时回退到最近一次缓存的列表，避免界面卡在「正在获取…」。
pub(crate) fn try_cached_models(host_session: &str) -> Option<Value> {
    let slot = session_slot(host_session);
    if let Ok(guard) = slot.try_lock() {
        if let Some(live) = guard.as_ref() {
            if !live.proc.models.available.is_empty() || live.proc.models.current_id.is_some() {
                return Some(models_json(&live.proc.models));
            }
        }
    }
    let map = model_cache().lock().ok()?;
    map.get(host_session).map(models_json)
}

pub fn register_task(task_id: &str) -> Arc<AtomicBool> {
    let cancel = Arc::new(AtomicBool::new(false));
    if let Ok(mut g) = tasks().lock() {
        g.insert(
            task_id.to_string(),
            LiveTask {
                cancel: Arc::clone(&cancel),
                pid: Mutex::new(None),
            },
        );
    }
    cancel
}

pub fn bind_pid(task_id: &str, pid: u32) {
    if let Ok(g) = tasks().lock() {
        if let Some(task) = g.get(task_id) {
            if let Ok(mut pid_slot) = task.pid.lock() {
                *pid_slot = Some(pid);
            }
        }
    }
}

pub fn cancel_live(task_id: &str) -> bool {
    let Ok(g) = tasks().lock() else {
        return false;
    };
    let Some(task) = g.get(task_id) else {
        return false;
    };
    task.cancel.store(true, Ordering::SeqCst);
    if let Ok(pid) = task.pid.lock() {
        if let Some(pid) = *pid {
            kill_pid(pid);
        }
    }
    true
}

pub fn forget_task(task_id: &str) {
    if let Ok(mut g) = tasks().lock() {
        g.remove(task_id);
    }
}

fn next_id() -> u64 {
    static ID: AtomicU64 = AtomicU64::new(1);
    ID.fetch_add(1, Ordering::Relaxed)
}

enum CliChild {
    Std(Child),
    #[cfg(windows)]
    Hidden(acp_win::HiddenChild),
}

impl CliChild {
    fn id(&self) -> u32 {
        match self {
            CliChild::Std(child) => child.id(),
            #[cfg(windows)]
            CliChild::Hidden(child) => child.pid,
        }
    }

    fn wait_exit(&mut self, timeout: Duration) -> Option<i32> {
        match self {
            #[cfg(windows)]
            CliChild::Hidden(child) => {
                let ms = timeout.as_millis().min(u32::MAX as u128) as u32;
                child.try_exit_code(ms).map(|code| code as i32)
            }
            CliChild::Std(child) => {
                let deadline = Instant::now() + timeout;
                loop {
                    match child.try_wait() {
                        Ok(Some(status)) => return status.code(),
                        Ok(None) => {}
                        Err(_) => return None,
                    }
                    if Instant::now() >= deadline {
                        return None;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
    }
}

pub(crate) struct AcpProc {
    child: CliChild,
    stdin: Arc<Mutex<Box<dyn Write + Send>>>,
    stdout_rx: mpsc::Receiver<std::io::Result<String>>,
    stderr: Arc<Mutex<String>>,
    scan: String,
    pending_json: VecDeque<Value>,
    prompt_chunks: String,
    timed_out: Arc<AtomicBool>,
    started: Instant,
    models: SessionModels,
}

/// Windows 上 CreateProcess 不能跑无扩展 Unix `#!/bin/sh` 垫片（os error 193）。
/// ACP 优先原生 `opencode.exe`（管道直接接到 CLI）；没有 exe 才退回 `.cmd`。
pub(crate) fn spawnable_cli_path(path: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        windows_spawnable_cli_path(path)
    }
    #[cfg(not(windows))]
    {
        path.is_file().then(|| path.to_path_buf())
    }
}

fn windows_ext(path: &Path) -> String {
    path.extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn is_usable_exe(path: &Path) -> bool {
    path.is_file()
}

/// npm 可选依赖里的原生二进制，避开 几百字节的 launcher stub。
fn find_bundled_opencode_exe(from: &Path) -> Option<PathBuf> {
    let start = if from.is_dir() {
        from
    } else {
        from.parent()?
    };
    for dir in start.ancestors() {
        if dir.file_name().and_then(|name| name.to_str()) != Some("node_modules") {
            continue;
        }
        let mut stub = None;
        for pkg in ["opencode-windows-x64", "opencode-windows-arm64", "opencode-ai"] {
            let exe = dir.join(pkg).join("bin").join("opencode.exe");
            if !is_usable_exe(&exe) {
                continue;
            }
            let len = std::fs::metadata(&exe).map(|meta| meta.len()).unwrap_or(0);
            if len > 1024 {
                return Some(exe);
            }
            if stub.is_none() {
                stub = Some(exe);
            }
        }
        if let Some(exe) = stub {
            return Some(exe);
        }
    }
    None
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn windows_spawnable_cli_path(path: &Path) -> Option<PathBuf> {
    if let Some(exe) = find_bundled_opencode_exe(path) {
        return Some(exe);
    }
    let ext = windows_ext(path);
    if matches!(ext.as_str(), "exe" | "com") {
        return path.is_file().then(|| path.to_path_buf());
    }
    let exe = path.with_extension("exe");
    if is_usable_exe(&exe) {
        return Some(exe);
    }
    if matches!(ext.as_str(), "cmd" | "bat") {
        return path.is_file().then(|| path.to_path_buf());
    }
    let cmd = path.with_extension("cmd");
    if cmd.is_file() {
        return Some(cmd);
    }
    None
}

#[cfg_attr(not(windows), allow(dead_code))]
fn windows_acp_cmd_args(bin: &Path) -> Vec<std::ffi::OsString> {
    vec!["/C".into(), bin.as_os_str().to_os_string()]
}

/// ACP 启动方式：exe 直接拉起（stdio 接到 CLI）；.cmd 才经 cmd /C。不要 start。
#[cfg_attr(not(windows), allow(dead_code))]
fn windows_acp_invocation(bin: &Path) -> (std::ffi::OsString, Vec<std::ffi::OsString>) {
    let ext = windows_ext(bin);
    if matches!(ext.as_str(), "cmd" | "bat") {
        ("cmd".into(), windows_acp_cmd_args(bin))
    } else {
        (bin.as_os_str().to_os_string(), Vec::new())
    }
}

fn cli_process_command(bin: &Path) -> Command {
    #[cfg(windows)]
    {
        let (program, args) = windows_acp_invocation(bin);
        // 测试/探测用 Command：不要 CREATE_NO_WINDOW。真握手走 CreateProcessW +
        // SW_HIDE（见 acp_win），给 Bun 控制台但窗口隐藏；登录仍用 start。
        let mut cmd = Command::new(&program);
        cmd.args(args);
        cmd
    }
    #[cfg(not(windows))]
    {
        Command::new(bin)
    }
}

fn collect_stderr_reader(mut stderr: impl Read + Send + 'static) -> Arc<Mutex<String>> {
    let collected = Arc::new(Mutex::new(String::new()));
    let slot = Arc::clone(&collected);
    std::thread::spawn(move || {
        let mut buf = [0u8; 1024];
        let mut pending = Vec::new();
        loop {
            match stderr.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let chunk = strip_ansi(&decode_acp_bytes(&mut pending, &buf[..n]));
                    if let Ok(mut guard) = slot.lock() {
                        guard.push_str(&chunk);
                    }
                    host_log(&chunk);
                }
            }
        }
    });
    collected
}

fn take_stderr(proc: &AcpProc) -> Option<String> {
    for _ in 0..50 {
        let text = proc
            .stderr
            .lock()
            .ok()
            .map(|guard| guard.trim().to_string())
            .filter(|text| !text.is_empty());
        if text.is_some() {
            return text;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

fn format_cli_exit(
    timed_out: bool,
    elapsed: Duration,
    code: Option<i32>,
    pid: u32,
) -> String {
    let code_text = match code {
        Some(code) => format_exit_code(code),
        None => format!("still-running pid {pid}"),
    };
    let cause = if timed_out {
        format!(
            "握手超时（{}s 看门狗已 taskkill，exit {code_text}）",
            INIT_TIMEOUT.as_secs()
        )
    } else if elapsed < Duration::from_secs(2) && code.is_some() {
        format!("已立即退出（exit {code_text}）")
    } else if code.is_none() {
        format!("已停止输出但仍在运行（pid {pid}）")
    } else {
        format!("已退出（exit {code_text}）")
    };
    format!("管理 CLI {cause}")
}

fn host_log(message: &str) {
    let cleaned = strip_ansi(message);
    let cleaned = cleaned.trim();
    if !cleaned.is_empty() {
        eprintln!("[host acp] {cleaned}");
    }
}

fn looks_like_tui(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    text.contains('\u{1b}')
        || text.contains('\u{9b}')
        || lower.contains("npm list")
        || lower.contains("\u{1b}]0;")
        || lower.contains("[?1049")
        || lower.contains("[2j")
}

pub(crate) fn strip_ansi(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == 0x1b {
            if i + 1 >= bytes.len() {
                break;
            }
            match bytes[i + 1] {
                b'[' => {
                    i += 2;
                    while i < bytes.len() && !(0x40..=0x7e).contains(&bytes[i]) {
                        i += 1;
                    }
                    i += 1;
                }
                b']' => {
                    i += 2;
                    while i < bytes.len() && bytes[i] != 0x07 {
                        if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                            i += 2;
                            break;
                        }
                        i += 1;
                    }
                    if i < bytes.len() && bytes[i] == 0x07 {
                        i += 1;
                    }
                }
                b'(' | b')' | b'#' => i = (i + 3).min(bytes.len()),
                _ => i += 2,
            }
            continue;
        }
        if b == 0xc2 && i + 1 < bytes.len() && bytes[i + 1] == 0x9b {
            i += 2;
            while i < bytes.len() && !(0x40..=0x7e).contains(&bytes[i]) {
                i += 1;
            }
            if i < bytes.len() {
                i += 1;
            }
            continue;
        }
        out.push(b);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn format_exit_code(code: i32) -> String {
    const STATUS_DLL_INIT_FAILED: u32 = 0xC000_0142;
    if code as u32 == STATUS_DLL_INIT_FAILED {
        format!("{code} / 0xC0000142 STATUS_DLL_INIT_FAILED")
    } else {
        code.to_string()
    }
}

fn describe_cli_exit(proc: &mut AcpProc) -> String {
    let code = proc.child.wait_exit(Duration::from_millis(800));
    let stderr = take_stderr(proc);
    if let Some(text) = stderr.as_deref() {
        host_log(text);
    }
    format_cli_exit(
        proc.timed_out.load(Ordering::SeqCst),
        proc.started.elapsed(),
        code,
        proc.child.id(),
    )
}

fn is_cli_exit_error(message: &str) -> bool {
    message.contains("已退出")
        || message.contains("立即退出")
        || message.contains("握手超时")
        || message.contains("仍在运行")
}

fn skill_env(skill_dir: &Path) -> Vec<(&str, &Path)> {
    if skill_dir.is_dir() {
        vec![
            ("SKILL_MANAGER_BUILTIN_SKILLS", skill_dir),
            // OpenCode 1.x 实测认 OPENCODE_CONFIG_DIR/skills/，不认 OPENCODE_SKILLS_PATH。
            ("OPENCODE_CONFIG_DIR", skill_dir),
        ]
    } else {
        Vec::new()
    }
}

fn utf8_char_width(b: u8) -> Option<usize> {
    if b < 0x80 {
        Some(1)
    } else if b & 0xE0 == 0xC0 {
        Some(2)
    } else if b & 0xF0 == 0xE0 {
        Some(3)
    } else if b & 0xF8 == 0xF0 {
        Some(4)
    } else {
        None
    }
}

/// ConPTY 可能在 UTF-8 多字节中间切断 read，或按列宽插入 CR/LF。
/// 保留不完整尾字节；CR 丢掉；插在汉字中间的 LF 也丢掉。不要 `from_utf8_lossy`。
pub(crate) fn decode_acp_bytes(pending: &mut Vec<u8>, incoming: &[u8]) -> String {
    pending.extend_from_slice(incoming);
    pending.retain(|&b| b != b'\r');
    let mut out = String::new();
    let mut i = 0;
    while i < pending.len() {
        let b = pending[i];
        if b < 0x80 {
            out.push(b as char);
            i += 1;
            continue;
        }
        let Some(width) = utf8_char_width(b) else {
            i += 1;
            continue;
        };
        let mut ch = Vec::with_capacity(width);
        let mut j = i;
        while ch.len() < width && j < pending.len() {
            let c = pending[j];
            j += 1;
            if c == b'\n' && !ch.is_empty() {
                continue;
            }
            ch.push(c);
        }
        if ch.len() < width {
            pending.drain(..i);
            return out;
        }
        match std::str::from_utf8(&ch) {
            Ok(text) => {
                out.push_str(text);
                i = j;
            }
            Err(_) => i += 1,
        }
    }
    pending.clear();
    out
}

fn spawn_stdout_reader(
    mut stdout: Box<dyn Read + Send>,
) -> mpsc::Receiver<std::io::Result<String>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        let mut pending = Vec::new();
        loop {
            match stdout.read(&mut buf) {
                Ok(0) => {
                    let _ = tx.send(Ok(String::new()));
                    break;
                }
                Ok(n) => {
                    let chunk = decode_acp_bytes(&mut pending, &buf[..n]);
                    if chunk.is_empty() {
                        continue;
                    }
                    if tx.send(Ok(chunk)).is_err() {
                        break;
                    }
                }
                Err(err) => {
                    let _ = tx.send(Err(err));
                    break;
                }
            }
        }
    });
    rx
}

fn acp_proc(
    child: CliChild,
    stdin: Box<dyn Write + Send>,
    stdout: Box<dyn Read + Send>,
    stderr: Arc<Mutex<String>>,
    timed_out: Arc<AtomicBool>,
    started: Instant,
) -> AcpProc {
    AcpProc {
        child,
        stdin: Arc::new(Mutex::new(stdin)),
        stdout_rx: spawn_stdout_reader(stdout),
        stderr,
        scan: String::new(),
        pending_json: VecDeque::new(),
        prompt_chunks: String::new(),
        timed_out,
        started,
        models: SessionModels::default(),
    }
}

#[cfg(windows)]
fn spawn_with_args(bin: &Path, args: &[&str], skill_dir: &Path) -> Result<AcpProc, String> {
    let bin = spawnable_cli_path(bin).ok_or_else(|| {
        format!(
            "无法启动管理 CLI：{} 不是可在本机拉起的程序（Windows 上应使用 .cmd，不能是无扩展 Unix 垫片）",
            bin.display()
        )
    })?;
    let (program, mut prefix) = windows_acp_invocation(&bin);
    prefix.extend(args.iter().map(|arg| std::ffi::OsString::from(*arg)));
    let extra = skill_env(skill_dir);
    let spawned = acp_win::spawn_hidden(&program, &prefix, &extra)
        .map_err(|err| format!("无法启动管理 CLI：{err}"))?;
    let stderr = collect_stderr_reader(spawned.stderr);
    Ok(acp_proc(
        CliChild::Hidden(spawned.child),
        Box::new(spawned.stdin),
        Box::new(spawned.stdout),
        stderr,
        Arc::new(AtomicBool::new(false)),
        Instant::now(),
    ))
}

#[cfg(not(windows))]
fn spawn_with_args(bin: &Path, args: &[&str], skill_dir: &Path) -> Result<AcpProc, String> {
    let bin = spawnable_cli_path(bin).ok_or_else(|| {
        format!(
            "无法启动管理 CLI：{} 不是可在本机拉起的程序（Windows 上应使用 .cmd，不能是无扩展 Unix 垫片）",
            bin.display()
        )
    })?;
    let mut cmd = cli_process_command(&bin);
    cmd.env("NO_COLOR", "1")
        .env("FORCE_COLOR", "0")
        .env("TERM", "dumb");
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in skill_env(skill_dir) {
        cmd.env(key, value);
    }
    let mut child = cmd
        .spawn()
        .map_err(|err| format!("无法启动管理 CLI：{err}"))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| "管理 CLI 没有 stdin".to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "管理 CLI 没有 stdout".to_string())?;
    let stderr = child
        .stderr
        .take()
        .map(collect_stderr_reader)
        .unwrap_or_else(|| Arc::new(Mutex::new(String::new())));
    Ok(acp_proc(
        CliChild::Std(child),
        Box::new(stdin),
        Box::new(stdout),
        stderr,
        Arc::new(AtomicBool::new(false)),
        Instant::now(),
    ))
}

pub(crate) fn normalize_acp_args(args: &[String]) -> Vec<String> {
    if args.is_empty() || args == ["acp"] {
        vec!["--print-logs".into(), "acp".into()]
    } else {
        args.to_vec()
    }
}

fn candidate_arg_sets(cli: &DetectedCli) -> Vec<Vec<String>> {
    let mut sets = Vec::new();
    let stored = normalize_acp_args(&cli.acp_args);
    if !stored.is_empty() {
        sets.push(stored);
    }
    for set in default_acp_arg_sets(&cli.cli_id) {
        let owned: Vec<String> = set.iter().map(|s| (*s).to_string()).collect();
        if !sets.contains(&owned) {
            sets.push(owned);
        }
    }
    sets
}

/// OpenCode 1.19.5 文档是 `opencode --print-logs acp`。只试这一组。
pub(crate) fn default_acp_arg_sets(_cli_id: &str) -> Vec<&'static [&'static str]> {
    vec![&["--print-logs", "acp"]]
}

fn should_retry_next_args(err: &str) -> bool {
    if err.contains("握手超时")
        || err.contains("STATUS_DLL_INIT_FAILED")
        || err.contains("0xC0000142")
        || looks_like_tui(err)
    {
        return false;
    }
    err.contains("Unknown command") || err.contains("立即退出")
}

fn initialize_payload(skill_dir: &Path, skill_text: &str) -> Value {
    json!({
        "protocolVersion": 1,
        "clientInfo": { "name": "skill-manager", "version": env!("CARGO_PKG_VERSION") },
        "clientCapabilities": {
            "fs": { "readTextFile": true, "writeTextFile": false },
            "session": { "mcp": { "stdio": true } }
        },
        "initializationOptions": {
            "skillDir": skill_dir,
            "skillText": skill_text,
        },
    })
}

#[cfg_attr(not(windows), allow(dead_code))]
fn windows_taskkill_args(pid: u32) -> Vec<String> {
    vec![
        "/PID".into(),
        pid.to_string(),
        "/T".into(),
        "/F".into(),
    ]
}

fn kill_pid(pid: u32) {
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status();
    }
    #[cfg(windows)]
    {
        // taskkill 本身可 CREATE_NO_WINDOW；ACP CLI 不能。
        let _ = skill_manager_core::process::command("taskkill")
            .args(windows_taskkill_args(pid))
            .status();
    }
}

fn interrupt_child(child: &CliChild) {
    #[cfg(windows)]
    if let CliChild::Hidden(child) = child {
        child.hpcon.close();
    }
    kill_pid(child.id());
}

fn kill_child(child: &mut CliChild) {
    interrupt_child(child);
    match child {
        CliChild::Std(child) => {
            let _ = child.kill();
        }
        #[cfg(windows)]
        CliChild::Hidden(_) => {}
    }
    let _ = child.wait_exit(Duration::from_millis(800));
}

/// `read_line` 在 ConPTY/conhost 仍活着时会一直堵；超时必须先关 PTY 再 taskkill，读线程才能收到 EOF。
fn arm_handshake_watchdog(
    child: &CliChild,
    timed_out: Arc<AtomicBool>,
) -> (Arc<AtomicBool>, std::thread::JoinHandle<()>) {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let pid = child.id();
    #[cfg(windows)]
    let pty = match child {
        CliChild::Hidden(child) => Some(Arc::clone(&child.hpcon)),
        CliChild::Std(_) => None,
    };
    let handle = std::thread::spawn(move || {
        let deadline = Instant::now() + INIT_TIMEOUT;
        while Instant::now() < deadline {
            if flag.load(Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if !flag.load(Ordering::SeqCst) {
            timed_out.store(true, Ordering::SeqCst);
            #[cfg(windows)]
            if let Some(pty) = pty {
                pty.close();
            }
            kill_pid(pid);
        }
    });
    (stop, handle)
}

fn request_bounded(
    proc: &mut AcpProc,
    method: &str,
    params: Value,
    cancel: &AtomicBool,
    runtime: Option<&HostRuntime>,
    host_session: Option<&str>,
    acp_session: Option<&str>,
) -> Result<Value, String> {
    let (stop, watchdog) = arm_handshake_watchdog(&proc.child, Arc::clone(&proc.timed_out));
    let result = request(
        proc,
        method,
        params,
        Instant::now() + INIT_TIMEOUT + Duration::from_secs(2),
        cancel,
        runtime,
        host_session,
        acp_session,
    );
    stop.store(true, Ordering::SeqCst);
    let _ = watchdog.join();
    if result.is_err() {
        kill_child(&mut proc.child);
    }
    result
}

fn append_stderr(proc: &AcpProc, text: &str) {
    let cleaned = strip_ansi(text);
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        return;
    }
    if let Ok(mut guard) = proc.stderr.lock() {
        if !guard.is_empty() && !guard.ends_with('\n') {
            guard.push('\n');
        }
        guard.push_str(cleaned);
        guard.push('\n');
    }
}

fn stderr_contains(proc: &AcpProc, needle: &str) -> bool {
    proc.stderr
        .lock()
        .ok()
        .is_some_and(|guard| guard.contains(needle))
}

enum JsonPrefix {
    Value(Value, usize),
    NeedMore,
    Invalid,
}

fn parse_json_prefix(s: &str) -> JsonPrefix {
    let mut de = serde_json::Deserializer::from_str(s).into_iter::<Value>();
    match de.next() {
        Some(Ok(value)) => JsonPrefix::Value(value, de.byte_offset()),
        Some(Err(err)) if err.classify() == serde_json::error::Category::Eof => JsonPrefix::NeedMore,
        Some(Err(_)) | None => JsonPrefix::Invalid,
    }
}

fn skip_collapsed_bytes(s: &str, start: usize, collapsed_bytes: usize) -> String {
    let bytes = s.as_bytes();
    let mut counted = 0usize;
    let mut i = start;
    while i < bytes.len() && counted < collapsed_bytes {
        if bytes[i] != b'\n' {
            counted += 1;
        }
        i += 1;
    }
    s[i..].to_string()
}

/// ConPTY 把 `--print-logs` INFO 和 ACP JSON 拌在一起，还可能按列宽插入 CR/LF。
pub(crate) fn extract_json_value(buffer: &mut String) -> Option<Value> {
    let s = buffer.replace('\r', "");
    let mut search = 0;
    while let Some(rel) = s[search..].find('{') {
        let start = search + rel;
        match parse_json_prefix(&s[start..]) {
            JsonPrefix::Value(value, consumed) => {
                *buffer = s[start + consumed..].to_string();
                return Some(value);
            }
            JsonPrefix::NeedMore => {
                match parse_json_prefix(&s[start..].replace('\n', "")) {
                    JsonPrefix::Value(value, consumed) => {
                        *buffer = skip_collapsed_bytes(&s, start, consumed);
                        return Some(value);
                    }
                    JsonPrefix::NeedMore => {
                        *buffer = s;
                        return None;
                    }
                    JsonPrefix::Invalid => {
                        *buffer = s;
                        return None;
                    }
                }
            }
            JsonPrefix::Invalid => match parse_json_prefix(&s[start..].replace('\n', "")) {
                JsonPrefix::Value(value, consumed) => {
                    *buffer = skip_collapsed_bytes(&s, start, consumed);
                    return Some(value);
                }
                JsonPrefix::NeedMore => {
                    *buffer = s;
                    return None;
                }
                JsonPrefix::Invalid => {
                    search = start + 1;
                }
            },
        }
    }
    *buffer = if s.len() > 32_768 {
        s[s.len() - 16_384..].to_string()
    } else {
        s
    };
    None
}

fn take_ses_id(rest: &str) -> Option<String> {
    let id = rest
        .trim_start()
        .split(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == ',' || c == '}')
        .next()?;
    if id.starts_with("ses_") && id.len() > 4 {
        Some(id.to_string())
    } else {
        None
    }
}

/// OpenCode 1.19.5 `--print-logs`：`message=created id=ses_…`（不是 `created session ses_`）。
fn session_id_from_created_log(text: &str) -> Option<String> {
    if let Some(idx) = text.rfind("created id=") {
        return take_ses_id(&text[idx + "created id=".len()..]);
    }
    if let Some(idx) = text.rfind("created session ") {
        return take_ses_id(&text[idx + "created session ".len()..]);
    }
    None
}

fn ingest_stdout(proc: &mut AcpProc, chunk: &str) {
    let cleaned = strip_ansi(chunk);
    host_log(&cleaned);
    if !cleaned.contains('{') && !proc.scan.contains('{') {
        append_stderr(proc, &cleaned);
    }
    proc.scan.push_str(&cleaned);
    while let Some(value) = extract_json_value(&mut proc.scan) {
        proc.pending_json.push_back(value);
    }
    // OpenCode 1.19.5 可能只打 INFO `message=created id=ses_…` 而不再刷 JSON-RPC result。
    if let Some(sid) = session_id_from_created_log(&cleaned) {
        proc.pending_json.push_back(json!({ "sessionId": sid }));
    }
}

fn json_id_matches(msg: &Value, id: u64) -> bool {
    match msg.get("id") {
        Some(Value::Number(n)) => n.as_u64() == Some(id) || n.as_i64() == Some(id as i64),
        Some(Value::String(s)) => s.parse::<u64>().ok() == Some(id),
        _ => false,
    }
}

fn is_rpc_echo(msg: &Value, id: u64) -> bool {
    json_id_matches(msg, id)
        && msg.get("method").is_some()
        && msg.get("result").is_none()
        && msg.get("error").is_none()
}

/// ConPTY 会把 Host 刚写入的 JSON-RPC 请求原样打回 stdout。
/// 那些是 Client→Agent 方法（initialize / session/new 等），不是 Agent 在问我们。
fn is_client_to_agent_method(method: &str) -> bool {
    matches!(
        method,
        "initialize"
            | "authenticate"
            | "session/new"
            | "session/load"
            | "session/prompt"
            | "session/cancel"
            | "session/list"
            | "session/resume"
            | "session/fork"
            | "session/close"
            | "session/delete"
            | "session/set_mode"
            | "session/set_model"
            | "session/set_config_option"
            | "notifications/initialized"
            | "initialized"
    ) || method.starts_with("notifications/")
}

fn is_echoed_client_request(msg: &Value) -> bool {
    let Some(method) = msg.get("method").and_then(Value::as_str) else {
        return false;
    };
    msg.get("result").is_none() && msg.get("error").is_none() && is_client_to_agent_method(method)
}

fn session_id_in(msg: &Value) -> Option<String> {
    if msg.get("error").is_some() || msg.get("method").is_some() {
        return None;
    }
    msg.get("sessionId")
        .or_else(|| msg.get("result").and_then(|result| result.get("sessionId")))
        .and_then(Value::as_str)
        .filter(|sid| !sid.is_empty())
        .map(str::to_string)
}

/// OpenCode 对未知 notification 的 -32601 不是当前请求的结果；对上会吞掉 session/new。
fn is_unsolicited_rpc_error(msg: &Value, waiting_id: u64) -> bool {
    let Some(error) = msg.get("error") else {
        return false;
    };
    let text = error.to_string();
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    if method.starts_with("notifications/")
        || method == "initialized"
        || text.contains("notifications/initialized")
        || (text.contains("Method not found") && text.contains("initialized"))
    {
        return true;
    }
    msg.get("id").is_some() && !json_id_matches(msg, waiting_id)
}

fn rpc_payload(msg: &Value, id: u64, method: &str) -> Option<Result<Value, String>> {
    if is_rpc_echo(msg, id) || is_echoed_client_request(msg) || is_unsolicited_rpc_error(msg, id) {
        return None;
    }
    if json_id_matches(msg, id) {
        if let Some(error) = msg.get("error") {
            return Some(Err(error.to_string()));
        }
        return Some(Ok(msg.get("result").cloned().unwrap_or_else(|| json!({}))));
    }
    if method == "initialize" {
        if msg.get("protocolVersion").is_some() && msg.get("error").is_none() {
            return Some(Ok(msg.clone()));
        }
        if let Some(result) = msg.get("result") {
            if result.get("protocolVersion").is_some() {
                return Some(Ok(result.clone()));
            }
        }
    }
    if method == "session/new" {
        if let Some(sid) = session_id_in(msg) {
            if let Some(result) = msg.get("result") {
                return Some(Ok(result.clone()));
            }
            return Some(Ok(json!({ "sessionId": sid })));
        }
    }
    None
}

/// Bun 在 ConPTY 上要等 `process.stdin.resume()`（日志里的 setup connection）才读 ACP。
/// 提前写入会被 cooked TTY 丢掉。Unix 假 CLI 没有这段日志，400ms 无输出就发 initialize。
fn wait_for_acp_ready(proc: &mut AcpProc) -> Result<(), String> {
    let until = Instant::now() + Duration::from_secs(5);
    let started = Instant::now();
    let mut saw_output = false;
    while Instant::now() < until {
        if stderr_contains(proc, "setup connection") {
            return Ok(());
        }
        match proc.stdout_rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Ok(chunk)) => {
                if chunk.is_empty() {
                    return Err(describe_cli_exit(proc));
                }
                saw_output = true;
                ingest_stdout(proc, &chunk);
                if stderr_contains(proc, "setup connection") || chunk.contains("setup connection")
                {
                    return Ok(());
                }
            }
            Ok(Err(err)) => return Err(format!("读取管理 CLI 失败：{err}")),
            Err(RecvTimeoutError::Disconnected) => return Err(describe_cli_exit(proc)),
            Err(RecvTimeoutError::Timeout) => {
                if proc.child.wait_exit(Duration::ZERO).is_some() {
                    return Err(describe_cli_exit(proc));
                }
                if !saw_output && started.elapsed() > Duration::from_millis(400) {
                    return Ok(());
                }
            }
        }
    }
    Ok(())
}

fn handshake_initialize(
    proc: &mut AcpProc,
    skill_dir: &Path,
    skill_text: &str,
    cancel: &AtomicBool,
) -> Result<(), String> {
    wait_for_acp_ready(proc)?;
    let init = request_bounded(
        proc,
        "initialize",
        initialize_payload(skill_dir, skill_text),
        cancel,
        None,
        None,
        None,
    )?;
    if looks_like_auth_failure(&init) {
        return Err(
            "管理 CLI 尚未登录模型。请先在该 CLI 中完成登录，再回来对话。任务不会标成进行中。"
                .to_string(),
        );
    }
    // OpenCode 1.19.5 ACP 没有 notifications/initialized（那是 MCP）。
    // 发出去会 -32601 Method not found，session/new 的 JSON-RPC 结果不再写出。
    Ok(())
}

/// 进程能 spawn 不算成功：每组参数都要 ACP initialize 握手，失败再试下一组。
pub(crate) fn initialize_with_args(
    cli: &DetectedCli,
    skill_dir: &Path,
    skill_text: &str,
    cancel: &AtomicBool,
) -> Result<(AcpProc, Vec<String>), String> {
    let mut last = "没有可用的 ACP 启动参数".to_string();
    let mut tried = Vec::new();
    for args in candidate_arg_sets(cli) {
        tried.push(args.clone());
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let mut proc = match spawn_with_args(&cli.binary_path, &refs, skill_dir) {
            Ok(proc) => proc,
            Err(err) => {
                last = err;
                continue;
            }
        };
        match handshake_initialize(&mut proc, skill_dir, skill_text, cancel) {
            Ok(()) => return Ok((proc, args)),
            Err(err) => {
                kill_child(&mut proc.child);
                last = err;
                if !should_retry_next_args(&last) {
                    break;
                }
            }
        }
    }
    Err(handshake_failure_message(&cli.binary_path, &last, &tried))
}

fn format_arg_set(args: &[String]) -> String {
    if args.is_empty() {
        "无参".into()
    } else {
        args.join(" ")
    }
}

fn handshake_failure_message(bin: &Path, last: &str, tried: &[Vec<String>]) -> String {
    if looks_like_auth_failure(&json!(last)) && !is_cli_exit_error(last) {
        "管理 CLI 尚未登录模型。请先在该 CLI 中完成登录，再回来对话。任务不会标成进行中。"
            .to_string()
    } else {
        let tried_text = if tried.is_empty() {
            "无可用参数".to_string()
        } else {
            tried
                .iter()
                .map(|args| format_arg_set(args))
                .collect::<Vec<_>>()
                .join(" / ")
        };
        format!(
            "无法与 {bin} 完成 ACP 握手（已试 {tried_text}）。{last}",
            bin = bin.display(),
            last = strip_ansi(last).trim()
        )
    }
}

/// 登记前探测：握手成功才返回实际可用的 ACP 参数；会关掉探测进程。
pub(crate) fn probe_acp(cli: &DetectedCli, skill_dir: &Path) -> Result<Vec<String>, String> {
    let cancel = AtomicBool::new(false);
    let (mut proc, args) = initialize_with_args(cli, skill_dir, "", &cancel)?;
    kill_child(&mut proc.child);
    Ok(args)
}

fn write_msg(stdin: &mut dyn Write, value: &Value) -> Result<(), String> {
    // ConPTY 默认 cooked：只有 CR/LF 才把一行交给 Bun；只写 \n 会停在输入缓冲里。
    let method = value
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("result");
    let id = value
        .get("id")
        .map(|v| v.to_string())
        .unwrap_or_else(|| "-".into());
    host_log(&format!("acp → {method} id={id}"));
    let line = format!("{value}\r\n");
    stdin
        .write_all(line.as_bytes())
        .and_then(|_| stdin.flush())
        .map_err(|err| format!("写入管理 CLI 失败：{err}"))
}

fn write_locked(stdin: &Arc<Mutex<Box<dyn Write + Send>>>, value: &Value) -> Result<(), String> {
    let mut guard = stdin
        .lock()
        .map_err(|_| "管理 CLI stdin 锁已损坏".to_string())?;
    write_msg(&mut **guard, value)
}

fn recv_chunk(proc: &mut AcpProc, until: Instant) -> Result<String, String> {
    loop {
        if Instant::now() > until {
            proc.timed_out.store(true, Ordering::SeqCst);
            kill_child(&mut proc.child);
            return Err(describe_cli_exit(proc));
        }
        let wait = until
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(200));
        match proc.stdout_rx.recv_timeout(wait) {
            Ok(Ok(chunk)) => return Ok(chunk),
            Ok(Err(err)) => return Err(format!("读取管理 CLI 失败：{err}")),
            Err(RecvTimeoutError::Timeout) => {
                if proc.child.wait_exit(Duration::ZERO).is_some() {
                    return Err(describe_cli_exit(proc));
                }
                // OpenCode 1.19.5 的 session/new 不在 stdout 刷 JSON result，`created
                // id=ses_…` 只打在 stderr。200ms tick 时把 stderr 的 created 日志补进
                // pending_json，命中立即返回；等满 until 会被看门狗杀进程，下一步
                // broken pipe。不把 stderr 文本当 chunk 返回——ingest_stdout 会把它
                // 回写 stderr，每 tick 累积一份，日志和缓冲都会翻倍增长。
                let sid = proc
                    .stderr
                    .lock()
                    .ok()
                    .and_then(|text| session_id_from_created_log(&text));
                if let Some(sid) = sid {
                    proc.pending_json.push_back(json!({ "sessionId": sid }));
                    return Ok(String::new());
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return Err(describe_cli_exit(proc)),
        }
    }
}

fn read_msg(proc: &mut AcpProc, until: Instant) -> Result<Value, String> {
    loop {
        if let Some(value) = proc.pending_json.pop_front() {
            return Ok(value);
        }
        if let Some(value) = extract_json_value(&mut proc.scan) {
            return Ok(value);
        }
        let chunk = recv_chunk(proc, until)?;
        if chunk.is_empty() {
            // recv_chunk 的 stderr 补偿命中时以空 chunk 返回、消息已进 pending_json；
            // 真正的 EOF（进程退出）没有遗留消息，维持原有退出报错。
            if let Some(value) = proc.pending_json.pop_front() {
                return Ok(value);
            }
            return Err(describe_cli_exit(proc));
        }
        ingest_stdout(proc, &chunk);
    }
}

fn looks_like_auth_failure(value: &Value) -> bool {
    if value.get("protocolVersion").is_some() && value.get("error").is_none() {
        return false;
    }
    let text = match value.get("error") {
        Some(err) => err.to_string().to_lowercase(),
        None => value.to_string().to_lowercase(),
    };
    text.contains("unauthenticated")
        || text.contains("auth_required")
        || text.contains("not logged")
        || text.contains("api key")
        || text.contains("api_key")
        || (text.contains("login") && text.contains("error"))
}

fn request(
    proc: &mut AcpProc,
    method: &str,
    params: Value,
    until: Instant,
    cancel: &AtomicBool,
    runtime: Option<&HostRuntime>,
    host_session: Option<&str>,
    acp_session: Option<&str>,
) -> Result<Value, String> {
    let id = next_id();
    if method == "session/prompt" {
        proc.prompt_chunks.clear();
    }
    write_locked(
        &proc.stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }),
    )?;
    loop {
        if cancel.load(Ordering::SeqCst) {
            let _ = write_locked(
                &proc.stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "session/cancel",
                    "params": { "sessionId": acp_session.unwrap_or("") }
                }),
            );
            return Err("cancelled".to_string());
        }
        let msg = match read_msg(proc, until) {
            Ok(msg) => msg,
            Err(err) => {
                // OpenCode 1.19.5 的 session/new 在 stdout 不刷 JSON result，只在 stderr
                // 打 INFO `created id=ses_…`（GUI/serve 里日志都走 stderr）。T096 的补偿
                // 只挂在 stdout 的 ingest_stdout，会话其实已建成却报「握手超时」。
                if method == "session/new" {
                    if let Some(sid) = proc
                        .stderr
                        .lock()
                        .ok()
                        .and_then(|text| session_id_from_created_log(&text))
                    {
                        return Ok(json!({ "sessionId": sid }));
                    }
                }
                return Err(err);
            }
        };
        merge_models(&mut proc.models, parse_session_models(&msg));
        if is_echoed_client_request(&msg) || is_unsolicited_rpc_error(&msg, id) {
            continue;
        }
        if let Some(outcome) = rpc_payload(&msg, id, method) {
            return outcome;
        }
        if let Some(incoming) = msg.get("method").and_then(Value::as_str) {
            handle_incoming(proc, &msg, incoming, runtime, host_session)?;
        }
    }
}

fn handle_incoming(
    proc: &mut AcpProc,
    msg: &Value,
    method: &str,
    runtime: Option<&HostRuntime>,
    host_session: Option<&str>,
) -> Result<(), String> {
    if method == "session/update" {
        collect_session_update(proc, msg, runtime, host_session);
        return Ok(());
    }
    let Some(id) = msg.get("id").cloned() else {
        return Ok(());
    };
    let params = msg.get("params").cloned().unwrap_or(json!({}));
    match method {
        "session/request_permission" => {
            write_locked(
                &proc.stdin,
                &json!({ "jsonrpc": "2.0", "id": id, "result": permission_decision(&params) }),
            )?;
        }
        "fs/read_text_file" => match fs_read(&params) {
            Ok(result) => {
                write_locked(
                    &proc.stdin,
                    &json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                )?;
            }
            Err(err) => {
                write_locked(
                    &proc.stdin,
                    &json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": err } }),
                )?;
            }
        },
        "fs/write_text_file" => {
            write_locked(
                &proc.stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {
                        "code": -32601,
                        "message": "writeTextFile 未开放。库写入必须经 skill_set / skill_delete 等 Host 工具，不能直写文件。"
                    }
                }),
            )?;
        }
        "tools/call" | "tool/call" => {
            let name = params
                .get("name")
                .or_else(|| params.get("toolName"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let args = params
                .get("arguments")
                .or_else(|| params.get("input"))
                .cloned()
                .unwrap_or(params);
            let stdin = Arc::clone(&proc.stdin);
            let runtime = runtime.cloned();
            let host_session = host_session.map(str::to_string);
            std::thread::spawn(move || {
                let result = dispatch_tool(runtime.as_ref(), &name, args, host_session.as_deref());
                let _ = write_locked(
                    &stdin,
                    &json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                );
            });
        }
        name if name.starts_with("fs/") => {
            write_locked(
                &proc.stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32601, "message": format!("未实现的文件系统方法：{name}") }
                }),
            )?;
        }
        other if is_client_to_agent_method(other) => {}
        other => {
            host_log(&format!("忽略 Agent 未处理的 ACP 方法 {other}"));
        }
    }
    Ok(())
}

fn content_text(content: &Value) -> Option<String> {
    if let Some(text) = content.get("text").and_then(Value::as_str) {
        if !text.is_empty() {
            return Some(text.to_string());
        }
    }
    if let Some(arr) = content.as_array() {
        let mut out = String::new();
        for item in arr {
            if let Some(text) = item.get("text").and_then(Value::as_str) {
                out.push_str(text);
            }
        }
        if !out.is_empty() {
            return Some(out);
        }
    }
    content.as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

pub(crate) fn session_update_text(msg: &Value) -> Option<String> {
    let params = msg.get("params").unwrap_or(msg);
    let update = params.get("update").unwrap_or(params);
    let kind = update
        .get("sessionUpdate")
        .or_else(|| update.get("session_update"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if kind != "agent_message_chunk" && kind != "agent_message" {
        return None;
    }
    update
        .get("content")
        .and_then(content_text)
        .or_else(|| params.get("content").and_then(content_text))
}

pub(crate) fn session_update_activity(msg: &Value) -> Option<Value> {
    let params = msg.get("params").unwrap_or(msg);
    let update = params.get("update").unwrap_or(params);
    let kind = update
        .get("sessionUpdate")
        .or_else(|| update.get("session_update"))
        .and_then(Value::as_str)
        .unwrap_or("");
    match kind {
        "agent_thought_chunk" | "agent_thought" => {
            let text = update
                .get("content")
                .and_then(content_text)
                .or_else(|| params.get("content").and_then(content_text))?;
            Some(json!({ "kind": "thought", "text": text }))
        }
        "tool_call" | "tool_call_update" => {
            let tool_call_id = update
                .get("toolCallId")
                .or_else(|| update.get("tool_call_id"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let title = update
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let tool_kind = update
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let status = update
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("in_progress")
                .to_string();
            Some(json!({
                "kind": "tool",
                "toolCallId": tool_call_id,
                "title": title,
                "toolKind": tool_kind,
                "status": status,
            }))
        }
        _ => None,
    }
}

fn collect_session_update(
    proc: &mut AcpProc,
    msg: &Value,
    runtime: Option<&HostRuntime>,
    host_session: Option<&str>,
) {
    let parsed = parse_session_models(msg);
    if !parsed.available.is_empty() || parsed.current_id.is_some() {
        merge_models(&mut proc.models, parsed);
    }
    if let Some(runtime) = runtime {
        if let Some(mut activity) = session_update_activity(msg) {
            if let Some(obj) = activity.as_object_mut() {
                obj.insert("sessionId".into(), json!(host_session.unwrap_or("")));
            }
            runtime.emit(crate::events::AGENT_ACTIVITY_EVENT, &activity);
        }
    }
    let Some(text) = session_update_text(msg) else {
        return;
    };
    proc.prompt_chunks.push_str(&text);
    if let Some(runtime) = runtime {
        runtime.emit(
            crate::events::AGENT_MESSAGE_CHUNK_EVENT,
            &json!({
                "sessionId": host_session.unwrap_or(""),
                "text": text,
            }),
        );
    }
}

fn merge_models(dst: &mut SessionModels, src: SessionModels) {
    if src.current_id.is_some() {
        dst.current_id = src.current_id;
    }
    if !src.available.is_empty() {
        dst.available = src.available;
    }
}

fn parse_session_models(value: &Value) -> SessionModels {
    let root = value.get("result").unwrap_or(value);
    let mut models = SessionModels::default();
    if let Some(state) = root.get("models") {
        models.current_id = state
            .get("currentModelId")
            .or_else(|| state.get("current_model_id"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_string);
        if let Some(arr) = state
            .get("availableModels")
            .or_else(|| state.get("available_models"))
            .and_then(Value::as_array)
        {
            for item in arr {
                push_model_choice(
                    &mut models.available,
                    item.get("modelId")
                        .or_else(|| item.get("model_id"))
                        .or_else(|| item.get("id"))
                        .and_then(Value::as_str),
                    item.get("name").and_then(Value::as_str),
                );
            }
        }
    }
    if let Some(opts) = root.get("configOptions").and_then(Value::as_array) {
        for opt in opts {
            let id = opt.get("id").and_then(Value::as_str).unwrap_or("");
            let category = opt.get("category").and_then(Value::as_str).unwrap_or("");
            if id != "model" && category != "model" {
                continue;
            }
            if let Some(current) = opt.get("currentValue").and_then(Value::as_str) {
                if !current.is_empty() {
                    models.current_id = Some(current.to_string());
                }
            }
            if let Some(choices) = opt.get("options") {
                collect_select_options(choices, &mut models.available);
            }
        }
    }
    if models.current_id.is_none() {
        models.current_id = models.available.first().map(|item| item.id.clone());
    }
    models
}

fn collect_select_options(value: &Value, out: &mut Vec<ModelChoice>) {
    match value {
        Value::Array(items) => {
            for item in items {
                if let Some(nested) = item.get("options") {
                    collect_select_options(nested, out);
                    continue;
                }
                push_model_choice(
                    out,
                    item.get("value")
                        .or_else(|| item.get("id"))
                        .or_else(|| item.get("modelId"))
                        .or_else(|| item.get("model_id"))
                        .and_then(Value::as_str),
                    item.get("name").and_then(Value::as_str),
                );
            }
        }
        Value::Object(map) => {
            if let Some(groups) = map.get("groups") {
                collect_select_options(groups, out);
            }
            if let Some(opts) = map.get("options") {
                collect_select_options(opts, out);
            }
        }
        _ => {}
    }
}

fn push_model_choice(out: &mut Vec<ModelChoice>, id: Option<&str>, name: Option<&str>) {
    let Some(id) = id.filter(|id| !id.is_empty()) else {
        return;
    };
    if out.iter().any(|item| item.id == id) {
        return;
    }
    out.push(ModelChoice {
        name: name
            .filter(|name| !name.is_empty())
            .unwrap_or(id)
            .to_string(),
        id: id.to_string(),
    });
}

fn models_json(models: &SessionModels) -> Value {
    json!({
        "currentModelId": models.current_id,
        "models": models.available.iter().map(|item| json!({
            "id": item.id,
            "name": item.name,
        })).collect::<Vec<_>>(),
    })
}

fn enrich_session_models(proc: &mut AcpProc, wait: Duration) {
    if !proc.models.available.is_empty() {
        return;
    }
    let until = Instant::now() + wait;
    while Instant::now() < until {
        match proc.stdout_rx.recv_timeout(Duration::from_millis(80)) {
            Ok(Ok(chunk)) => {
                if chunk.is_empty() {
                    return;
                }
                ingest_stdout(proc, &chunk);
                while let Some(value) = proc.pending_json.pop_front() {
                    merge_models(&mut proc.models, parse_session_models(&value));
                }
                if !proc.models.available.is_empty() {
                    return;
                }
            }
            Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {
                if proc.child.wait_exit(Duration::ZERO).is_some() {
                    return;
                }
            }
        }
    }
}

pub(crate) fn prompt_visible_text(result: &Value, chunks: &str) -> String {
    if let Some(text) = result.get("text").and_then(Value::as_str) {
        if !text.trim().is_empty() {
            return text.to_string();
        }
    }
    let collected = chunks.trim();
    if !collected.is_empty() {
        return collected.to_string();
    }
    if let Some(stop) = result.get("stopReason").and_then(Value::as_str) {
        return format!("管理 CLI 已结束（{stop}）。细节已通过工具执行。");
    }
    "管理 CLI 已完成本轮。".to_string()
}

fn selected_ref_from_snapshot(snapshot: &Value) -> Option<&str> {
    snapshot
        .pointer("/view/selection/ref")
        .and_then(Value::as_str)
        .or_else(|| {
            snapshot
                .pointer("/view/selection/refs/0")
                .and_then(Value::as_str)
        })
}

fn host_tool_instructions(snapshot: &Value, user_text: &str) -> String {
    let mut out = String::from(
        "必须用 Host 经 session/new.mcpServers 声明的管理工具（skill_get / skill_read / skill_set / skill_check / skill_update / deploy 等，覆盖界面可做的管理动作）。禁止 bash、Get-ChildItem、PowerShell、edit、直写库文件。删除/覆盖直接执行；用户要求上传就 sync_push。",
    );
    if let Some(reference) = selected_ref_from_snapshot(snapshot) {
        out.push_str(&format!(
            " 当前选中技能 `{reference}`。若用户要完善中文注释，先 skill_get(reference=\"{reference}\")，再 skill_set(reference=\"{reference}\", comment=改进后的中文注释)。"
        ));
    }
    let _ = user_text;
    out
}

fn dispatch_tool(
    runtime: Option<&HostRuntime>,
    name: &str,
    args: Value,
    session_id: Option<&str>,
) -> Value {
    let Some(runtime) = runtime else {
        return json!({ "error": "no runtime" });
    };
    let Some(command) = tools::tool_command_name(name) else {
        return json!({ "error": format!("未知或不允许的管理工具：{name}") });
    };
    let args = tools::normalize_args(&command, args);
    if let Some(listen) = wait_for_listen(runtime) {
        match crate::http::forward_invoke(&listen, &command, &args, InvokeSource::Agent, session_id)
        {
            Ok(value) => value,
            Err(err) => json!({ "error": err }),
        }
    } else {
        match tools::run_tool(runtime, &command, args, session_id) {
            Ok(value) => value,
            Err(err) => json!({ "error": err }),
        }
    }
}

fn wait_for_listen(runtime: &HostRuntime) -> Option<String> {
    for _ in 0..20 {
        if let Some(addr) = runtime.listen_addr() {
            return Some(addr);
        }
        if let Some(listen) = crate::lock::peek_meta(runtime.state_dir()).and_then(|m| m.listen) {
            return Some(listen);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

pub(crate) fn permission_decision(params: &Value) -> Value {
    let allow = !looks_like_bypass(params) && tools::is_allowed(&permission_tool_name(params));
    select_permission_option(params, allow)
}

fn permission_tool_name(params: &Value) -> String {
    for key in [
        params.pointer("/toolCall/title"),
        params.pointer("/toolCall/kind"),
        params.pointer("/toolCall/rawInput/toolName"),
        params.pointer("/toolCall/rawInput/name"),
        params.pointer("/subject/toolCall/title"),
        params.get("title"),
        params.pointer("/toolCall/id"),
    ] {
        if let Some(Value::String(s)) = key {
            if !s.is_empty() {
                return s.clone();
            }
        }
    }
    String::new()
}

fn looks_like_bypass(params: &Value) -> bool {
    if tools::is_allowed(&permission_tool_name(params)) {
        return false;
    }
    if params.pointer("/subject/type").and_then(Value::as_str) == Some("command") {
        return true;
    }
    let kind = params
        .pointer("/toolCall/kind")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_lowercase();
    if matches!(
        kind.as_str(),
        "execute" | "edit" | "delete" | "terminal" | "shell" | "bash"
    ) {
        return true;
    }
    let blob = params.to_string().to_lowercase();
    const KEYS: &[&str] = &[
        "bash",
        "shell",
        "terminal",
        "powershell",
        "cmd.exe",
        "apply_patch",
        "str_replace",
        "write_text_file",
        "fs/write",
        "run_command",
        "execute",
    ];
    KEYS.iter().any(|key| blob.contains(key))
        || blob.contains("\"edit\"")
        || blob.contains("\"write\"")
}

fn select_permission_option(params: &Value, allow: bool) -> Value {
    let options = params.get("options").and_then(Value::as_array);
    let pick = options.and_then(|opts| {
        opts.iter().find(|opt| {
            let kind = opt
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_lowercase();
            let id = opt
                .get("optionId")
                .or_else(|| opt.get("option_id"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_lowercase();
            if allow {
                kind.contains("allow") || id.contains("allow")
            } else {
                kind.contains("reject") || kind.contains("deny") || id.contains("reject")
            }
        })
    });
    if let Some(opt) = pick {
        let option_id = opt
            .get("optionId")
            .or_else(|| opt.get("option_id"))
            .cloned()
            .unwrap_or(json!("allow-once"));
        json!({ "outcome": { "outcome": "selected", "optionId": option_id } })
    } else if allow {
        json!({ "outcome": { "outcome": "selected", "optionId": "allow-once" } })
    } else {
        json!({ "outcome": { "outcome": "cancelled" } })
    }
}

fn fs_read(params: &Value) -> Result<Value, String> {
    let path = params
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| "缺少 path".to_string())?;
    let data = std::fs::read_to_string(path).map_err(|err| err.to_string())?;
    let content = if data.len() > FS_READ_MAX {
        data.chars().take(FS_READ_MAX).collect::<String>()
    } else {
        data
    };
    Ok(json!({ "content": content }))
}

fn mcp_cli_path() -> Result<PathBuf, String> {
    if let Ok(raw) = std::env::var("SKILL_MANAGER_MCP_BIN") {
        let path = PathBuf::from(raw);
        if path.is_file() {
            return Ok(path);
        }
    }
    let exe = std::env::current_exe().map_err(|err| err.to_string())?;
    let dir = exe.parent().unwrap_or_else(|| Path::new("."));
    for name in ["skill-manager", "skill-manager.exe"] {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    let stem = exe.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
    if stem == "skill-manager" {
        return Ok(exe);
    }
    Err("找不到 skill-manager CLI，无法经 ACP 声明 Host 工具。请确认桌面包含 sidecar 或 PATH 中有 skill-manager。".into())
}

/// OpenCode 1.19.5 ACP：`session/new.mcpServers` 项若带任意 `type` 字段，
/// 一律当 remote HTTP（要 `url`/`headers`）。stdio 必须省略 `type`，
/// 用 `name` + `command`（字符串）+ `args` + `env: [{name,value}]`。
/// 不要写 `"type": "stdio"` 或 `"type": "local"`——后者是 `opencode.json`
/// 的 `mcp` 配置，不是 ACP 字段。工具不放进 `initialize.mcpServers`。
pub(crate) fn acp_stdio_mcp_server(
    command: impl AsRef<Path>,
    listen: &str,
    host_session: &str,
) -> Value {
    json!({
        "name": "skill-manager",
        "command": command.as_ref().to_string_lossy(),
        "args": ["host", "mcp"],
        "env": [
            { "name": "SKILL_MANAGER_HOST_LISTEN", "value": listen },
            { "name": "SKILL_MANAGER_AGENT_SESSION", "value": host_session },
        ]
    })
}

fn mcp_server_spec(runtime: &HostRuntime, host_session: &str) -> Result<Value, String> {
    let listen = wait_for_listen(runtime)
        .ok_or_else(|| "Host HTTP 尚未监听，无法向 CLI 声明管理工具".to_string())?;
    let command = mcp_cli_path()?;
    Ok(acp_stdio_mcp_server(command, &listen, host_session))
}

pub(crate) fn initialize_or_fail(
    cli: &DetectedCli,
    skill_dir: &Path,
    skill_text: &str,
    cancel: &AtomicBool,
) -> Result<AcpProc, String> {
    // 仅 advertise authMethods 不等于未登录：OpenCode 始终列出 opencode-login，但仍可用其免费模型。
    Ok(initialize_with_args(cli, skill_dir, skill_text, cancel)?.0)
}

fn child_alive(child: &mut CliChild) -> bool {
    child.wait_exit(Duration::ZERO).is_none()
}

/// OpenCode 要求 session/new.cwd 为绝对路径；相对路径会 invalid params。
fn acp_session_cwd(runtime: &HostRuntime) -> String {
    let from_vault = runtime.get().ok().and_then(|ctx| {
        ctx.vault_opt()
            .map(|vault| vault.root().to_path_buf())
    });
    let mut cwd = from_vault
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| runtime.state_dir().to_path_buf());
    if !cwd.is_absolute() {
        if let Ok(base) = std::env::current_dir() {
            cwd = base.join(&cwd);
        }
    }
    cwd.to_string_lossy().into_owned()
}

/// 握手在标 running 之前完成：未登录或无法声明工具则失败。已有活 session 则跳过。
/// 返回是否新建了 ACP session（新建才回灌 Host 历史）。
pub(crate) fn ensure_session(
    cli: &DetectedCli,
    skill_dir: &Path,
    skill_text: &str,
    runtime: &HostRuntime,
    host_session: &str,
    cancel: &AtomicBool,
) -> Result<bool, String> {
    let slot = session_slot(host_session);
    let mut guard = slot.lock().map_err(|_| "ACP 会话锁已损坏".to_string())?;
    if let Some(live) = guard.as_mut() {
        if live.cli_path == cli.binary_path && child_alive(&mut live.proc.child) {
            return Ok(false);
        }
    }
    *guard = None;
    let mut proc = initialize_or_fail(cli, skill_dir, skill_text, cancel)?;
    let mcp = match mcp_server_spec(runtime, host_session) {
        Ok(value) => value,
        Err(err) => {
            kill_child(&mut proc.child);
            return Err(err);
        }
    };
    let cwd = acp_session_cwd(runtime);
    let new_session = request_bounded(
        &mut proc,
        "session/new",
        json!({
            "cwd": cwd,
            "mcpServers": [mcp],
        }),
        cancel,
        Some(runtime),
        Some(host_session),
        None,
    );
    let (acp_session, models) = match new_session {
        Ok(value) => (
            value
                .get("sessionId")
                .and_then(Value::as_str)
                .unwrap_or(host_session)
                .to_string(),
            parse_session_models(&value),
        ),
        Err(err) => {
            kill_child(&mut proc.child);
            return Err(err);
        }
    };
    merge_models(&mut proc.models, models);
    // OpenCode 先打 INFO `created id=ses_`，configOptions 要等 loadSessionMode 列完模型才写 JSON。
    enrich_session_models(&mut proc, Duration::from_secs(8));
    cache_models(host_session, &proc.models);
    *guard = Some(LiveAcp {
        proc,
        acp_session_id: acp_session,
        cli_path: cli.binary_path.clone(),
    });
    Ok(true)
}

fn live_for(host_session: &str) -> Result<Arc<Mutex<Option<LiveAcp>>>, String> {
    Ok(session_slot(host_session))
}

pub(crate) fn session_models_view(host_session: &str) -> Value {
    let slot = session_slot(host_session);
    let Ok(guard) = slot.lock() else {
        return models_json(&SessionModels::default());
    };
    match guard.as_ref() {
        Some(live) => models_json(&live.proc.models),
        None => models_json(&SessionModels::default()),
    }
}

/// 会话已建立但列表仍空时，再排一会迟到的 session/new JSON。
pub(crate) fn refresh_session_models(host_session: &str, wait: Duration) -> Value {
    let slot = session_slot(host_session);
    let Ok(mut guard) = slot.lock() else {
        return models_json(&SessionModels::default());
    };
    match guard.as_mut() {
        Some(live) => {
            enrich_session_models(&mut live.proc, wait);
            cache_models(host_session, &live.proc.models);
            models_json(&live.proc.models)
        }
        None => models_json(&SessionModels::default()),
    }
}

pub(crate) fn apply_session_model(
    host_session: &str,
    model_id: &str,
    runtime: &HostRuntime,
    cancel: &AtomicBool,
) -> Result<Value, String> {
    let slot = live_for(host_session)?;
    let mut guard = slot.lock().map_err(|_| "ACP 会话锁已损坏".to_string())?;
    let live = guard
        .as_mut()
        .ok_or_else(|| "ACP session 未建立".to_string())?;
    let acp_session = live.acp_session_id.clone();
    let until = Instant::now() + Duration::from_secs(8);
    let set_model = request(
        &mut live.proc,
        "session/set_model",
        json!({ "sessionId": acp_session, "modelId": model_id }),
        until,
        cancel,
        Some(runtime),
        Some(host_session),
        Some(&acp_session),
    );
    let result = match set_model {
        Ok(value) => value,
        Err(err) if looks_like_unknown_method(&err) => request(
            &mut live.proc,
            "session/set_config_option",
            json!({
                "sessionId": acp_session,
                "configId": "model",
                "value": model_id,
            }),
            Instant::now() + Duration::from_secs(8),
            cancel,
            Some(runtime),
            Some(host_session),
            Some(&acp_session),
        )?,
        Err(err) => return Err(err),
    };
    merge_models(&mut live.proc.models, parse_session_models(&result));
    live.proc.models.current_id = Some(model_id.to_string());
    if !live
        .proc
        .models
        .available
        .iter()
        .any(|item| item.id == model_id)
    {
        live.proc.models.available.push(ModelChoice {
            id: model_id.to_string(),
            name: model_id.to_string(),
        });
    }
    cache_models(host_session, &live.proc.models);
    Ok(models_json(&live.proc.models))
}

fn looks_like_unknown_method(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("method not found")
        || lower.contains("unknown method")
        || lower.contains("未知方法")
        || lower.contains("-32601")
}

/// 同一 Host 对话复用 ACP session；进程死了才 initialize + session/new。
pub(crate) fn run_turn(
    cli: &DetectedCli,
    skill_dir: &Path,
    skill_text: &str,
    runtime: &HostRuntime,
    host_session: &str,
    task_id: &str,
    snapshot: &Value,
    history: &str,
    user_text: &str,
    cancel: Arc<AtomicBool>,
) -> Result<String, String> {
    let fresh = ensure_session(cli, skill_dir, skill_text, runtime, host_session, &cancel)?;
    let slot = session_slot(host_session);
    let mut guard = slot.lock().map_err(|_| "ACP 会话锁已损坏".to_string())?;
    let live = guard
        .as_mut()
        .ok_or_else(|| "ACP session 未建立".to_string())?;
    bind_pid(task_id, live.proc.child.id());
    let tools = host_tool_instructions(snapshot, user_text);
    let prompt = if fresh {
        format!(
            "{skill_text}\n\n# 此前对话（Host 存档，ACP 新 session 回灌）\n{}\n# 当前 Host 快照（摘要+计数+引用，不含正文）\n{}\n\n# 用户\n{user_text}\n\n{tools}",
            if history.is_empty() {
                "（无）\n\n"
            } else {
                history
            },
            snapshot
        )
    } else {
        format!(
            "# 当前 Host 快照（摘要+计数+引用，不含正文）\n{snapshot}\n\n# 用户\n{user_text}\n\n{tools}"
        )
    };
    let until = Instant::now() + PROMPT_TIMEOUT;
    let acp_session = live.acp_session_id.clone();
    let result = request(
        &mut live.proc,
        "session/prompt",
        json!({
            "sessionId": acp_session,
            "prompt": [{ "type": "text", "text": prompt }]
        }),
        until,
        &cancel,
        Some(runtime),
        Some(host_session),
        Some(&acp_session),
    );
    let chunks = live.proc.prompt_chunks.clone();
    forget_task(task_id);
    if cancel.load(Ordering::SeqCst) {
        *guard = None;
    }
    match result {
        Ok(value) => Ok(prompt_visible_text(&value, &chunks)),
        Err(err) if err == "cancelled" => Err("cancelled".into()),
        Err(err) => Err(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_prefers_cmd_shim_over_unix_bin() {
        let dir = tempfile::tempdir().unwrap();
        let unix = dir.path().join("opencode");
        let cmd = dir.path().join("opencode.cmd");
        std::fs::write(&unix, b"#!/bin/sh\nexit 0\n").unwrap();
        std::fs::write(&cmd, b"@echo off\n").unwrap();
        assert_eq!(windows_spawnable_cli_path(&unix).as_deref(), Some(cmd.as_path()));
        assert_eq!(windows_spawnable_cli_path(&cmd).as_deref(), Some(cmd.as_path()));
        assert_eq!(windows_spawnable_cli_path(&unix).unwrap().extension().unwrap(), "cmd");
    }

    #[test]
    fn windows_prefers_native_exe_over_cmd_wrapper() {
        let dir = tempfile::tempdir().unwrap();
        let nm = dir.path().join("node_modules");
        let bin_dir = nm.join(".bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        std::fs::create_dir_all(nm.join("opencode-windows-x64").join("bin")).unwrap();
        std::fs::write(bin_dir.join("opencode"), b"#!/bin/sh\n").unwrap();
        std::fs::write(bin_dir.join("opencode.cmd"), b"@echo off\n").unwrap();
        let exe = nm.join("opencode-windows-x64").join("bin").join("opencode.exe");
        std::fs::write(&exe, vec![0u8; 4096]).unwrap();
        assert_eq!(
            windows_spawnable_cli_path(&bin_dir.join("opencode")).as_deref(),
            Some(exe.as_path())
        );
        let (program, args) = windows_acp_invocation(&exe);
        assert_eq!(program, exe.as_os_str());
        assert!(args.is_empty(), "exe must be spawned directly so ACP stdio is not on cmd.exe");
        assert!(
            !args.iter().any(|arg| arg.to_string_lossy().eq_ignore_ascii_case("start")),
            "ACP must not use start"
        );
    }

    #[test]
    fn windows_unix_shim_alone_is_not_spawnable() {
        let dir = tempfile::tempdir().unwrap();
        let unix = dir.path().join("opencode");
        std::fs::write(&unix, b"#!/bin/sh\nexit 0\n").unwrap();
        assert_eq!(windows_spawnable_cli_path(&unix), None);
    }

    #[test]
    fn windows_acp_launch_uses_cmd_not_start() {
        let bin = Path::new(
            r"C:\qa-host-a\agent-runtime\opencode\node_modules\.bin\opencode.cmd",
        );
        let (program, args) = windows_acp_invocation(bin);
        assert_eq!(program, "cmd");
        let argv: Vec<String> = args
            .into_iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(argv, vec!["/C", bin.to_str().unwrap()]);
        assert!(
            !argv.iter().any(|arg| arg.eq_ignore_ascii_case("start")),
            "ACP handshake must keep piped stdio; start is only for login, got {argv:?}"
        );
        assert!(argv.iter().all(|arg| !arg.contains('"')));
    }

    #[test]
    fn windows_timeout_kills_process_tree() {
        let args = windows_taskkill_args(34160);
        assert_eq!(args, vec!["/PID", "34160", "/T", "/F"]);
    }

    #[test]
    fn process_exit_is_not_reported_as_missing_login() {
        let last = "管理 CLI 已退出（exit 1）：Error: Unknown command acp";
        let msg = handshake_failure_message(
            Path::new(r"C:\qa-host-a\opencode.exe"),
            last,
            &[vec!["--print-logs".into(), "acp".into()]],
        );
        assert!(msg.contains("exit 1"), "{msg}");
        assert!(msg.contains("Unknown command") || msg.contains("已退出"), "{msg}");
        assert!(
            !msg.contains("尚未登录"),
            "process death must not be blamed on missing login: {msg}"
        );
    }

    #[test]
    fn windows_acp_exe_is_not_spawned_via_cmd_wrapper() {
        let exe = Path::new(r"C:\qa-host-a\node_modules\opencode-windows-x64\bin\opencode.exe");
        let (program, args) = windows_acp_invocation(exe);
        assert_eq!(program, exe.as_os_str());
        assert!(args.is_empty());
        let cmd = cli_process_command(exe);
        let program = cmd.get_program().to_string_lossy();
        assert!(
            program.contains("opencode.exe"),
            "ACP exe must be the program, not cmd.exe, got {program}"
        );
        assert!(
            !program.to_ascii_lowercase().contains("cmd"),
            "CREATE_NO_WINDOW cmd wrapper makes Bun close stdin, got {program}"
        );
    }

    #[test]
    fn windows_acp_hides_console_without_create_no_window() {
        let (dw_flags, show, creation) = windows_acp_create_flags();
        assert_eq!(show, ACP_SW_HIDE);
        assert_eq!(
            dw_flags & ACP_STARTF_USESHOWWINDOW,
            ACP_STARTF_USESHOWWINDOW
        );
        assert_eq!(
            dw_flags & ACP_STARTF_USEPOSITION,
            ACP_STARTF_USEPOSITION,
            "off-screen STARTF_USEPOSITION hides the ConPTY flash"
        );
        assert_eq!(ACP_CONPTY_COLS, 32766);
        assert_eq!(ACP_CONPTY_ROWS, 80);
        assert_eq!(ACP_CONPTY_OFFSCREEN, (-32000i32) as u32);
        assert_eq!(
            dw_flags & ACP_STARTF_USESTDHANDLES,
            ACP_STARTF_USESTDHANDLES,
            "USESTDHANDLES with NULL isolates parent handles so the child uses ConPTY"
        );
        assert_eq!(
            ACP_CONPTY_INHERIT_HANDLES,
            0,
            "NULL std handles + inherit FALSE so the child uses ConPTY; ACP JSON is on the PTY pipes"
        );
        assert_eq!(
            creation & ACP_CREATE_NO_WINDOW,
            0,
            "CREATE_NO_WINDOW makes Bun close ACP stdin"
        );
        assert_eq!(
            creation & ACP_CREATE_NEW_CONSOLE,
            0,
            "CREATE_NEW_CONSOLE steals stdio onto an empty hidden console"
        );
        assert_eq!(
            creation & ACP_EXTENDED_STARTUPINFO_PRESENT,
            ACP_EXTENDED_STARTUPINFO_PRESENT,
            "ConPTY needs STARTUPINFOEX"
        );
    }

    #[test]
    fn stored_acp_args_are_print_logs_acp() {
        assert_eq!(
            normalize_acp_args(&["acp".into()]),
            vec!["--print-logs", "acp"]
        );
        let cli = DetectedCli {
            cli_id: "opencode".into(),
            binary_path: PathBuf::from("opencode"),
            installed_by_app: true,
            acp_args: vec!["acp".into()],
            user_selected: false,
        };
        assert_eq!(
            candidate_arg_sets(&cli)[0],
            vec!["--print-logs", "acp"]
        );
        assert_eq!(
            default_acp_arg_sets("opencode"),
            vec![&["--print-logs", "acp"][..]]
        );
    }

    #[test]
    fn timeout_does_not_try_remaining_arg_sets() {
        assert!(!should_retry_next_args(
            "管理 CLI 握手超时（12s 看门狗已 taskkill，exit 1）"
        ));
        assert!(!should_retry_next_args(
            "管理 CLI 已立即退出（exit -1073741502 / 0xC0000142 STATUS_DLL_INIT_FAILED）"
        ));
        assert!(should_retry_next_args(
            "管理 CLI 已立即退出（exit 1）：Unknown command acp"
        ));
        assert!(!should_retry_next_args(
            "管理 CLI 已立即退出（exit 1）：\u{1b}[2J\u{1b}]0;OpenCode\u{07}"
        ));
    }

    #[test]
    fn handshake_timeout_reports_watchdog_not_unknown() {
        let last = format_cli_exit(true, INIT_TIMEOUT, Some(1), 34160);
        assert!(last.contains("握手超时"), "{last}");
        assert!(last.contains("taskkill"), "{last}");
        assert!(last.contains("exit 1"), "{last}");
        assert!(!last.contains("unknown"), "{last}");
        let msg = handshake_failure_message(
            Path::new(r"C:\qa-host-a\opencode.exe"),
            &last,
            &[vec!["--print-logs".into(), "acp".into()]],
        );
        assert!(msg.contains("握手超时"), "{msg}");
        assert!(msg.contains("--print-logs acp"), "{msg}");
        assert!(
            !msg.contains("--acp"),
            "timeout must not claim --acp was tried: {msg}"
        );
        assert!(
            !msg.contains("无参"),
            "timeout must not claim empty args were tried: {msg}"
        );
        assert!(
            !msg.contains("尚未登录"),
            "timeout must not be blamed on missing login: {msg}"
        );
        assert!(!last.contains('\u{FFFD}'), "{last}");
        assert!(!msg.contains('\u{FFFD}'), "{msg}");
        assert!(is_cli_exit_error(&last));
    }

    #[test]
    fn strip_ansi_drops_csi_and_osc() {
        let raw = "\u{1b}[2J\u{1b}[?1049h\u{1b}]0;OpenCode\u{07}{\"jsonrpc\":\"2.0\"}\n";
        let cleaned = strip_ansi(raw);
        assert!(cleaned.contains("jsonrpc"), "{cleaned:?}");
        assert!(!cleaned.contains('\u{1b}'), "{cleaned:?}");
        let msg = handshake_failure_message(
            Path::new(r"C:\qa-host-a\opencode.exe"),
            raw,
            &[vec!["--print-logs".into(), "acp".into()]],
        );
        assert!(msg.contains("--print-logs acp"), "{msg}");
        assert!(!msg.contains('\u{1b}'), "{msg}");
        assert!(!msg.contains("--acp"), "{msg}");
        assert!(!msg.contains("无参"), "{msg}");
    }

    #[test]
    fn strip_ansi_preserves_utf8_chars_containing_0x9b_byte() {
        // 围(E5 9B B4)、更(E6 9B B4)、因(E5 9B A0)、回(E5 9B 9E)、直(E7 9B B4) 的 UTF-8 均含 0x9B
        let raw = "候选范围 B：全部更新后返回原因与直接相关说明";
        assert_eq!(strip_ansi(raw), raw);
        let with_c1_csi = "前\u{009b}31m后";
        assert_eq!(strip_ansi(with_c1_csi), "前后");
    }

    #[test]
    fn dll_init_failure_is_not_unknown_or_login() {
        let last = format_cli_exit(false, Duration::from_millis(80), Some(-1073741502), 9);
        assert!(last.contains("0xC0000142"), "{last}");
        assert!(last.contains("STATUS_DLL_INIT_FAILED"), "{last}");
        assert!(last.contains("立即"), "{last}");
        let msg = handshake_failure_message(
            Path::new(r"C:\qa-host-a\opencode.exe"),
            &last,
            &[vec!["--print-logs".into(), "acp".into()]],
        );
        assert!(msg.contains("--print-logs acp"), "{msg}");
        assert!(!msg.contains("--acp"), "{msg}");
        assert!(!msg.contains("尚未登录"), "{msg}");
        assert!(is_cli_exit_error(&last));
    }

    #[test]
    fn immediate_exit_reports_code_without_verbose_logs() {
        let last = format_cli_exit(false, Duration::from_millis(80), Some(1), 9);
        assert!(last.contains("立即"), "{last}");
        assert!(last.contains("exit 1"), "{last}");
        assert!(!last.contains("INFO"), "{last}");
        assert!(!last.contains("bootstrapping"), "{last}");
        assert!(!last.contains("Unknown command"), "{last}");
        assert!(!last.contains("unknown"), "{last}");
        assert!(is_cli_exit_error(&last));
        let msg = handshake_failure_message(
            Path::new(r"C:\qa-host-a\opencode.exe"),
            &last,
            &[vec!["--print-logs".into(), "acp".into()]],
        );
        assert!(
            !msg.contains("尚未登录"),
            "immediate exit must not be blamed on missing login: {msg}"
        );
        assert!(!msg.contains("bootstrapping"), "{msg}");
    }

    #[test]
    fn still_running_after_eof_is_not_unknown() {
        let last = format_cli_exit(false, Duration::from_secs(12), None, 34160);
        assert!(last.contains("34160"), "{last}");
        assert!(last.contains("仍在运行"), "{last}");
        assert!(!last.contains("unknown"), "{last}");
        assert!(is_cli_exit_error(&last));
    }

    #[test]
    fn extracts_initialize_result_from_cooked_tty_info() {
        let result = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": {
                "protocolVersion": 1,
                "agentInfo": { "name": "OpenCode", "version": "1.19.5" },
                "authMethods": [{ "id": "opencode-login", "name": "Login with opencode" }]
            }
        });
        let compact = serde_json::to_string(&result).unwrap();
        let mut mixed = format!(
            "INFO  bootstrapping\nINFO  setup connection\n{compact}\nINFO  global event connected\n"
        );
        let parsed = extract_json_value(&mut mixed).expect("json in mixed stream");
        let payload = rpc_payload(&parsed, 1, "initialize")
            .expect("initialize result")
            .expect("ok");
        assert_eq!(payload["protocolVersion"], 1);
        assert_eq!(payload["agentInfo"]["name"], "OpenCode");
        assert!(!looks_like_auth_failure(&payload));

        let mut wrapped = String::new();
        for (i, ch) in compact.chars().enumerate() {
            wrapped.push(ch);
            if (i + 1) % 40 == 0 {
                wrapped.push('\n');
            }
        }
        wrapped.push('\n');
        let parsed = extract_json_value(&mut wrapped).expect("wrapped json");
        assert_eq!(
            rpc_payload(&parsed, 1, "initialize")
                .unwrap()
                .unwrap()["agentInfo"]["version"],
            "1.19.5"
        );

        let echo = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        });
        assert!(rpc_payload(&echo, 1, "initialize").is_none());
        assert!(is_echoed_client_request(&echo));
        assert!(is_client_to_agent_method("session/new"));
        assert!(is_echoed_client_request(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "session/new",
            "params": { "cwd": "C:/vault", "mcpServers": [] }
        })));
        assert!(!is_echoed_client_request(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "result": { "sessionId": "ses_1" }
        })));
        assert!(!is_client_to_agent_method("session/request_permission"));
        let string_id = json!({
            "jsonrpc": "2.0",
            "id": "1",
            "result": { "protocolVersion": 1, "agentInfo": { "name": "OpenCode" } }
        });
        assert!(rpc_payload(&string_id, 1, "initialize").unwrap().is_ok());
        let bare = json!({
            "protocolVersion": 1,
            "agentInfo": { "name": "OpenCode", "version": "1.19.5" }
        });
        assert_eq!(
            rpc_payload(&bare, 1, "initialize").unwrap().unwrap()["protocolVersion"],
            1
        );
    }

    #[test]
    fn echoed_client_methods_are_not_unknown_method_errors() {
        let echo_new = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "session/new",
            "params": {}
        });
        assert!(rpc_payload(&echo_new, 2, "session/new").is_none());
        let our_poison = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "error": { "code": -32601, "message": "未知方法：session/new" }
        });
        let err = rpc_payload(&our_poison, 2, "session/new")
            .unwrap()
            .unwrap_err();
        assert!(
            err.contains("未知方法"),
            "poisoned echo still looks like a result: {err}"
        );
        assert!(is_echoed_client_request(&echo_new));
        assert!(!is_echoed_client_request(&our_poison));
    }

    #[test]
    fn session_new_result_survives_initialized_method_not_found() {
        let notification_err = json!({
            "jsonrpc": "2.0",
            "error": { "code": -32601, "message": "Method not found" },
            "method": "notifications/initialized"
        });
        assert!(is_unsolicited_rpc_error(&notification_err, 2));
        assert!(rpc_payload(&notification_err, 2, "session/new").is_none());

        let stray = json!({ "code": -32601, "message": "Method not found" });
        assert!(rpc_payload(&stray, 2, "session/new").is_none());

        let mut mixed = String::from(
            "ERROR  Error handling notification code -32601 \"Method not found\": notifications/initialized\n\
             INFO  message=created id=ses_e3037ebe9ffeI0iV6lB877vDNF\n",
        );
        let result = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "result": { "sessionId": "ses_e3037ebe9ffeI0iV6lB877vDNF" }
        });
        mixed.push_str(&serde_json::to_string(&result).unwrap());
        mixed.push('\n');
        let parsed = extract_json_value(&mut mixed).expect("session/new result in mixed stream");
        let payload = rpc_payload(&parsed, 2, "session/new")
            .expect("session/new result")
            .expect("ok");
        assert_eq!(payload["sessionId"], "ses_e3037ebe9ffeI0iV6lB877vDNF");

        let bare = json!({ "sessionId": "ses_e3037ebe9ffeI0iV6lB877vDNF" });
        assert_eq!(
            rpc_payload(&bare, 9, "session/new").unwrap().unwrap()["sessionId"],
            "ses_e3037ebe9ffeI0iV6lB877vDNF"
        );
        assert!(rpc_payload(&bare, 9, "session/prompt").is_none());
        assert_eq!(
            session_id_from_created_log(
                "INFO  message=created id=ses_e3037ebe9ffeI0iV6lB877vDNF"
            )
            .as_deref(),
            Some("ses_e3037ebe9ffeI0iV6lB877vDNF")
        );
        assert_eq!(
            session_id_from_created_log(
                "INFO  created session ses_e30524520ffejRezFgcl2quFUa"
            )
            .as_deref(),
            Some("ses_e30524520ffejRezFgcl2quFUa")
        );
        assert!(session_id_from_created_log("INFO  bootstrapping qa-vault-a").is_none());
    }

    #[test]
    #[cfg(unix)]
    fn session_new_recovers_session_id_from_stderr_created_log() {
        // OpenCode 1.19.5：session/new 的 JSON result 不上 stdout，`created id=ses_…`
        // 只出现在 stderr。stdout 挂住（真管道）时 recv_chunk 的 200ms tick 必须从
        // stderr 喂回补偿管道，否则等满看门狗阈值，进程被杀、下一步 broken pipe。
        let mut child = Command::new("sleep")
            .arg("5")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let mut proc = acp_proc(
            CliChild::Std(child),
            Box::new(std::io::Cursor::new(Vec::new())),
            Box::new(stdout),
            Arc::new(Mutex::new(String::from(
                "timestamp=2026-11-14T11:32:52.864Z level=INFO message=created id=ses_e262b11ffffe4Vx9hvEHbSjQLN slug=qa",
            ))),
            Arc::new(AtomicBool::new(false)),
            Instant::now(),
        );
        let cancel = Arc::new(AtomicBool::new(false));
        let payload = request(
            &mut proc,
            "session/new",
            json!({ "cwd": "/tmp" }),
            Instant::now() + Duration::from_millis(400),
            &cancel,
            None,
            None,
            None,
        )
        .expect("stderr created log must recover the session id");
        assert_eq!(payload["sessionId"], "ses_e262b11ffffe4Vx9hvEHbSjQLN");
        kill_child(&mut proc.child);
    }

    #[test]
    fn session_update_chunks_are_the_visible_reply() {
        let chunk = json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "ses_1",
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": { "type": "text", "text": "已用 skill_set 更新注释。" }
                }
            }
        });
        assert_eq!(
            session_update_text(&chunk).as_deref(),
            Some("已用 skill_set 更新注释。")
        );
        let end = json!({ "stopReason": "end_turn" });
        assert_eq!(
            prompt_visible_text(&end, "已用 skill_set 更新注释。"),
            "已用 skill_set 更新注释。"
        );
        assert!(prompt_visible_text(&end, "").contains("end_turn"));
        let snap = json!({ "view": { "selection": { "ref": "code/hindsight-memory" } } });
        let hint = host_tool_instructions(&snap, "完善中文注释");
        assert!(hint.contains("skill_set"));
        assert!(hint.contains("code/hindsight-memory"));
        assert!(hint.contains("禁止 bash"));
    }

    #[test]
    fn session_update_activity_parses_thought_and_tool_calls() {
        let thought = json!({
            "method": "session/update",
            "params": {
                "update": {
                    "sessionUpdate": "agent_thought_chunk",
                    "content": { "type": "text", "text": "先检查上游状态" }
                }
            }
        });
        assert_eq!(
            session_update_activity(&thought),
            Some(json!({ "kind": "thought", "text": "先检查上游状态" }))
        );

        let tool = json!({
            "method": "session/update",
            "params": {
                "update": {
                    "sessionUpdate": "tool_call_update",
                    "toolCallId": "call_1",
                    "title": "skill_check",
                    "kind": "execute",
                    "status": "completed"
                }
            }
        });
        assert_eq!(
            session_update_activity(&tool),
            Some(json!({
                "kind": "tool",
                "toolCallId": "call_1",
                "title": "skill_check",
                "toolKind": "execute",
                "status": "completed"
            }))
        );
    }

    #[test]
    fn auth_error_text_is_detected() {
        assert!(looks_like_auth_failure(
            &json!({"error": "unauthenticated"})
        ));
        assert!(!looks_like_auth_failure(&json!({"ok": true})));
        assert!(
            !looks_like_auth_failure(&json!({
                "protocolVersion": 1,
                "authMethods": [{ "id": "opencode-login", "name": "Login with opencode" }]
            })),
            "OpenCode always lists opencode-login; that is not a failed handshake"
        );
    }

    #[test]
    fn permission_rejects_bash_and_edit() {
        let bash = permission_decision(&json!({
            "title": "Run bash",
            "toolCall": { "kind": "execute", "title": "bash", "rawInput": { "command": "rm -rf vault" } },
            "options": [
                { "optionId": "allow-once", "kind": "allow_once" },
                { "optionId": "reject-once", "kind": "reject_once" }
            ]
        }));
        assert_eq!(bash["outcome"]["optionId"], "reject-once");

        let opencode_ask = permission_decision(&json!({
            "sessionId": "ses_1",
            "toolCall": {
                "toolCallId": "call_1",
                "status": "pending",
                "title": "bash",
                "kind": "execute",
                "rawInput": { "command": "Get-ChildItem hindsight-memory" }
            },
            "options": [
                { "optionId": "once", "kind": "allow_once", "name": "Allow once" },
                { "optionId": "always", "kind": "allow_always", "name": "Always allow" },
                { "optionId": "reject", "kind": "reject_once", "name": "Reject" }
            ]
        }));
        assert_eq!(opencode_ask["outcome"]["optionId"], "reject");

        let edit = permission_decision(&json!({
            "title": "Edit SKILL.md",
            "toolCall": { "kind": "edit", "title": "edit" },
            "options": [{ "optionId": "allow-always", "kind": "allow_always" }]
        }));
        assert_eq!(edit["outcome"]["outcome"], "cancelled");
    }

    #[test]
    fn permission_allows_host_skill_set() {
        let allow = permission_decision(&json!({
            "title": "skill_set",
            "toolCall": { "title": "skill_set", "kind": "other" },
            "options": [
                { "optionId": "allow-once", "kind": "allow_once" },
                { "optionId": "reject-once", "kind": "reject_once" }
            ]
        }));
        assert_eq!(allow["outcome"]["optionId"], "allow-once");
    }

    #[test]
    fn fs_write_is_not_empty_success() {
        let params = json!({ "path": "/tmp/x", "content": "nope" });
        assert!(looks_like_bypass(&json!({
            "toolCall": { "kind": "edit", "title": "fs/write_text_file" }
        })));
        let _ = params;
    }

    #[cfg(windows)]
    #[test]
    fn conpty_attribute_passes_hpcon_value_not_address() {
        let hpcon = 0x1234usize as *mut core::ffi::c_void;
        assert_eq!(
            acp_win::conpty_attribute_lp_value(hpcon),
            hpcon,
            "MSDN sample passes hPC, not &hPC; &hPC yields 0xC0000142"
        );
    }

    #[test]
    fn permission_uses_cli_option_id() {
        let params = json!({
            "title": "skill_set",
            "toolCall": { "title": "skill_set", "kind": "other" },
            "options": [
                {"optionId": "once", "kind": "allow_once"},
                {"optionId": "reject", "kind": "reject_once"}
            ]
        });
        assert_eq!(permission_decision(&params)["outcome"]["optionId"], "once");
    }

    /// OpenCode 1.19.5：`"type" in server` → remote；无 type → local stdio。
    fn opencode_1_19_5_mcp_from_acp(server: &Value) -> Result<Value, String> {
        if server.get("type").is_some() {
            let url = server
                .get("url")
                .and_then(Value::as_str)
                .ok_or_else(|| "remote MCP missing url".to_string())?;
            let headers = server
                .get("headers")
                .and_then(Value::as_array)
                .ok_or_else(|| "remote MCP missing headers".to_string())?;
            let mut map = serde_json::Map::new();
            for header in headers {
                let name = header
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "header missing name".to_string())?;
                let value = header
                    .get("value")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "header missing value".to_string())?;
                map.insert(name.to_string(), json!(value));
            }
            return Ok(json!({
                "type": "remote",
                "url": url,
                "headers": map,
            }));
        }
        let command = server
            .get("command")
            .and_then(Value::as_str)
            .ok_or_else(|| "local MCP missing command".to_string())?;
        let args = server
            .get("args")
            .and_then(Value::as_array)
            .ok_or_else(|| "local MCP missing args".to_string())?;
        let env = server
            .get("env")
            .and_then(Value::as_array)
            .ok_or_else(|| "local MCP missing env".to_string())?;
        let mut argv = vec![json!(command)];
        argv.extend(args.iter().cloned());
        let mut environment = serde_json::Map::new();
        for entry in env {
            let name = entry
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| "env missing name".to_string())?;
            let value = entry
                .get("value")
                .and_then(Value::as_str)
                .ok_or_else(|| "env missing value".to_string())?;
            environment.insert(name.to_string(), json!(value));
        }
        Ok(json!({
            "type": "local",
            "command": argv,
            "environment": environment,
        }))
    }

    #[test]
    fn opencode_stdio_mcp_omits_type_so_local_tools_load() {
        let spec = acp_stdio_mcp_server(
            Path::new(r"D:\GitHub\SkillManager-qa-pr7\skill-manager\target\release\skill-manager.exe"),
            "127.0.0.1:63974",
            "host-sess",
        );
        assert!(
            spec.get("type").is_none(),
            "OpenCode 1.19.5 treats any type as remote: {spec}"
        );
        assert_eq!(spec["name"], "skill-manager");
        assert_eq!(
            spec["command"],
            r"D:\GitHub\SkillManager-qa-pr7\skill-manager\target\release\skill-manager.exe"
        );
        assert_eq!(spec["args"], json!(["host", "mcp"]));
        let env = spec["env"].as_array().expect("env array");
        assert!(env.iter().any(|item| {
            item["name"] == "SKILL_MANAGER_HOST_LISTEN" && item["value"] == "127.0.0.1:63974"
        }));
        assert!(env.iter().any(|item| {
            item["name"] == "SKILL_MANAGER_AGENT_SESSION" && item["value"] == "host-sess"
        }));

        let local = opencode_1_19_5_mcp_from_acp(&spec).expect("local stdio");
        assert_eq!(local["type"], "local");
        assert_eq!(
            local["command"],
            json!([
                r"D:\GitHub\SkillManager-qa-pr7\skill-manager\target\release\skill-manager.exe",
                "host",
                "mcp"
            ])
        );
        assert_eq!(
            local["environment"]["SKILL_MANAGER_HOST_LISTEN"],
            "127.0.0.1:63974"
        );

        let typed_stdio = json!({
            "type": "stdio",
            "name": "skill-manager",
            "command": spec["command"],
            "args": spec["args"],
            "env": spec["env"],
        });
        assert!(
            opencode_1_19_5_mcp_from_acp(&typed_stdio).is_err(),
            "type=stdio must not be sent: OpenCode maps it to remote and drops Host tools"
        );
    }

    #[test]
    fn decode_acp_bytes_carries_incomplete_utf8_without_replacement() {
        let ni = "你".as_bytes();
        assert_eq!(ni, &[0xE4, 0xBD, 0xA0]);
        let mut pending = Vec::new();
        let first = decode_acp_bytes(&mut pending, &ni[..2]);
        assert_eq!(first, "");
        assert!(!first.contains('\u{FFFD}'));
        assert_eq!(pending, ni[..2]);
        let second = decode_acp_bytes(&mut pending, &ni[2..]);
        assert_eq!(second, "你");
        assert!(!second.contains('\u{FFFD}'));
        assert!(pending.is_empty());
    }

    #[test]
    fn decode_acp_bytes_drops_wrap_inside_multibyte() {
        let mut pending = Vec::new();
        let out = decode_acp_bytes(&mut pending, &[0xE4, 0xBD, b'\r', b'\n', 0xA0]);
        assert_eq!(out, "你");
        assert!(!out.contains('\u{FFFD}'));
        assert!(pending.is_empty());
    }

    #[test]
    fn parse_session_models_from_opencode_config_options() {
        let value = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "result": {
                "sessionId": "ses_demo",
                "configOptions": [{
                    "id": "model",
                    "category": "model",
                    "currentValue": "opencode/gpt-5",
                    "options": [
                        { "value": "opencode/gpt-5", "name": "GPT-5" },
                        { "value": "opencode/claude-sonnet-4", "name": "Claude Sonnet 4" }
                    ]
                }]
            }
        });
        let models = parse_session_models(&value);
        assert_eq!(models.current_id.as_deref(), Some("opencode/gpt-5"));
        assert_eq!(models.available.len(), 2);
        assert_eq!(models.available[1].id, "opencode/claude-sonnet-4");
        let view = models_json(&models);
        assert_eq!(view["currentModelId"], "opencode/gpt-5");
        assert_eq!(view["models"][0]["name"], "GPT-5");
    }

    #[test]
    fn parse_session_models_from_grouped_config_options() {
        let value = json!({
            "result": {
                "sessionId": "ses_grouped",
                "configOptions": [{
                    "id": "model",
                    "category": "model",
                    "currentValue": "opencode/gpt-5",
                    "options": {
                        "type": "grouped",
                        "groups": [{
                            "id": "opencode",
                            "name": "OpenCode",
                            "options": [
                                { "value": "opencode/gpt-5", "name": "GPT-5" },
                                { "value": "opencode/claude-sonnet-4", "name": "Claude Sonnet 4" }
                            ]
                        }]
                    }
                }]
            }
        });
        let models = parse_session_models(&value);
        assert_eq!(models.current_id.as_deref(), Some("opencode/gpt-5"));
        assert_eq!(models.available.len(), 2);
        assert_eq!(models.available[1].id, "opencode/claude-sonnet-4");
    }

    #[test]
    fn parse_session_models_ignores_info_only_session_id() {
        let models = parse_session_models(&json!({ "sessionId": "ses_log_only" }));
        assert!(models.available.is_empty());
        assert_eq!(models.current_id, None);
    }

    #[test]
    fn merge_models_does_not_wipe_with_info_only() {
        let mut dst = SessionModels {
            current_id: Some("opencode/gpt-5".into()),
            available: vec![ModelChoice {
                id: "opencode/gpt-5".into(),
                name: "GPT-5".into(),
            }],
        };
        merge_models(&mut dst, parse_session_models(&json!({ "sessionId": "ses_log_only" })));
        assert_eq!(dst.available.len(), 1);
        assert_eq!(dst.current_id.as_deref(), Some("opencode/gpt-5"));
    }
}

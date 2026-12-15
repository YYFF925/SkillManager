//! 默认管理 CLI 钉死为 OpenCode；用户仍可覆盖为任意 ACP 兼容 CLI。
//! 不扫描一长串厂商命令行。安装与登录是产品流程，不是测试跳过条件。

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::{json, Value};
use uuid::Uuid;

use super::acp::{self, DetectedCli};
use super::context::{self, AgentMessage, AgentSession};
use super::tools;
use crate::HostRuntime;

/// D9 已跑通 ACP 的引导宿主。产品默认钉这一家，不再探测厂商清单。
const DEFAULT_CLI_ID: &str = "opencode";
const DEFAULT_CLI_NAME: &str = "OpenCode";
const DEFAULT_BIN: &str = "opencode";
const DEFAULT_PACKAGE: &str = "opencode-ai";
const DEFAULT_ACP_ARGS: &[&str] = &["--print-logs", "acp"];
const DEFAULT_LOGIN_ARGS: &[&str] = &["auth", "login"];

const INSTALL_HINT: &str = "尚未安装默认管理 CLI OpenCode。请在对话面板点「安装 OpenCode」，或执行 host agent-cli --install。装到本机 Host 目录，不打进 Skill Manager 安装包。对话不可用，不会假装已经改库。";
const LOGIN_HINT: &str = "在本机完成 OpenCode 登录（浏览器授权）。密钥留在该 CLI，不会写入 Host、Vault 或管理站。";

pub fn detect_and_lock() -> Result<DetectedCli, String> {
    detect_and_lock_in(None)
}

pub fn detect_and_lock_in(runtime: Option<&HostRuntime>) -> Result<DetectedCli, String> {
    let resolved = resolve_runtime(runtime);
    resolved.cli.ok_or(resolved.message)
}

pub fn runtime_view(runtime: &HostRuntime) -> Value {
    runtime_status_json(&resolve_runtime(Some(runtime)))
}

pub fn install_default_cli(runtime: &HostRuntime) -> Result<Value, String> {
    let dest = install_dir(runtime).join(DEFAULT_CLI_ID);
    let path = install_package(&dest, DEFAULT_PACKAGE, DEFAULT_BIN)?;
    let cli = default_detected(path, true, false);
    persist_runtime(runtime, &cli)?;
    Ok(runtime_status_json(&ready_status(cli)))
}

pub fn launch_login(runtime: &HostRuntime) -> Result<Value, String> {
    let resolved = resolve_runtime(Some(runtime));
    let Some(cli) = resolved.cli.clone() else {
        return Err(resolved.message);
    };
    let command = login_command(&cli);
    match spawn_login(&cli) {
        Ok(()) => Ok(json!({
            "ok": true,
            "cliId": cli.cli_id,
            "loginCommand": command,
            "needsLogin": true,
            "message": format!("已打开 {DEFAULT_CLI_NAME} 登录。在本机窗口或浏览器完成授权后回到对话。{LOGIN_HINT}"),
        })),
        Err(err) => Ok(json!({
            "ok": false,
            "cliId": cli.cli_id,
            "loginCommand": command,
            "needsLogin": true,
            "message": format!("无法自动打开登录窗口（{err}）。请在本机执行：{command}。{LOGIN_HINT}"),
        })),
    }
}

pub fn set_user_cli(
    runtime: &HostRuntime,
    bin: &str,
    acp_args: Vec<String>,
    cli_id: Option<&str>,
) -> Result<DetectedCli, String> {
    let path = resolve_bin(bin).ok_or_else(|| format!("找不到可执行文件：{bin}"))?;
    ensure_executable(&path)?;
    let id = cli_id
        .map(str::to_string)
        .unwrap_or_else(|| infer_cli_id(&path));
    let mut cli = DetectedCli {
        cli_id: id,
        binary_path: path,
        installed_by_app: false,
        acp_args,
        user_selected: true,
    };
    let skill_dir = tools::prepare_opencode_config(runtime.state_dir())
        .unwrap_or_else(|_| tools::builtin_skill_dir());
    cli.acp_args = acp::probe_acp(&cli, &skill_dir)?;
    persist_runtime(runtime, &cli)?;
    Ok(cli)
}

pub fn clear_user_cli(runtime: &HostRuntime) -> Result<(), String> {
    let ctx = runtime.get()?;
    ctx.state()
        .connection()
        .execute("DELETE FROM agent_runtime WHERE id = 1", [])
        .map_err(|err| err.to_string())?;
    Ok(())
}

struct ResolvedRuntime {
    cli: Option<DetectedCli>,
    needs_install: bool,
    needs_login: bool,
    message: String,
}

fn ready_status(cli: DetectedCli) -> ResolvedRuntime {
    ResolvedRuntime {
        cli: Some(cli),
        needs_install: false,
        needs_login: false,
        message: String::new(),
    }
}

fn pin_spawnable(
    runtime: Option<&HostRuntime>,
    mut cli: DetectedCli,
    persist: bool,
) -> Option<ResolvedRuntime> {
    let path = acp::spawnable_cli_path(&cli.binary_path)?;
    let changed = path != cli.binary_path;
    cli.binary_path = path;
    if persist || changed {
        if let Some(runtime) = runtime {
            let _ = persist_runtime(runtime, &cli);
        }
    }
    Some(ready_status(cli))
}

fn resolve_runtime(runtime: Option<&HostRuntime>) -> ResolvedRuntime {
    if let Some(cli) = from_env() {
        if let Some(ready) = pin_spawnable(runtime, cli.clone(), true) {
            return ready;
        }
        return ResolvedRuntime {
            cli: None,
            needs_install: false,
            needs_login: false,
            message: format!(
                "环境变量 SKILL_MANAGER_AGENT_CLI 指向的命令行无法在本机拉起：{}",
                cli.binary_path.display()
            ),
        };
    }
    if let Some(runtime) = runtime {
        if let Some(stored) = load_runtime(runtime) {
            if let Some(ready) = pin_spawnable(Some(runtime), stored, false) {
                return ready;
            }
        }
        if let Some(cli) = look_for_app_install(runtime) {
            let _ = persist_runtime(runtime, &cli);
            return ready_status(cli);
        }
    }
    // 只认钉死的默认名，不扫 claude / codex / gemini / hermes 等清单。
    if let Some(path) = which(DEFAULT_BIN).and_then(|path| acp::spawnable_cli_path(&path)) {
        let cli = default_detected(path, false, false);
        if let Some(runtime) = runtime {
            let _ = persist_runtime(runtime, &cli);
        }
        return ready_status(cli);
    }
    ResolvedRuntime {
        cli: None,
        needs_install: true,
        needs_login: false,
        message: INSTALL_HINT.to_string(),
    }
}

fn runtime_status_json(resolved: &ResolvedRuntime) -> Value {
    let cli = resolved.cli.as_ref();
    json!({
        "cliId": cli.map(|c| Value::String(c.cli_id.clone())).unwrap_or(Value::String(DEFAULT_CLI_ID.into())),
        "displayName": cli.map(|c| display_name(&c.cli_id)).unwrap_or_else(|| DEFAULT_CLI_NAME.to_string()),
        "defaultCliId": DEFAULT_CLI_ID,
        "binaryPath": cli.map(|c| Value::String(c.binary_path.display().to_string())).unwrap_or(Value::Null),
        "acpArgs": cli.map(|c| json!(c.acp_args)).unwrap_or_else(|| json!(DEFAULT_ACP_ARGS)),
        "userSelected": cli.map(|c| c.user_selected).unwrap_or(false),
        "installedByApp": cli.map(|c| c.installed_by_app).unwrap_or(false),
        "pinned": cli.is_some(),
        "ready": cli.is_some() && !resolved.needs_login,
        "installed": cli.is_some(),
        "needsInstall": resolved.needs_install,
        "needsLogin": resolved.needs_login,
        "loginCommand": cli.map(login_command).unwrap_or_else(|| format!("{DEFAULT_BIN} {}", DEFAULT_LOGIN_ARGS.join(" "))),
        "loginHint": LOGIN_HINT,
        "installHint": INSTALL_HINT,
        "exclusiveVendors": false,
        "error": if resolved.message.is_empty() { Value::Null } else { Value::String(resolved.message.clone()) },
    })
}

fn display_name(cli_id: &str) -> String {
    if cli_id == DEFAULT_CLI_ID || cli_id == "opencode-ai" {
        DEFAULT_CLI_NAME.to_string()
    } else {
        cli_id.to_string()
    }
}

fn login_command(cli: &DetectedCli) -> String {
    format!("{} {}", cli.binary_path.display(), DEFAULT_LOGIN_ARGS.join(" "))
}

fn default_detected(path: PathBuf, installed_by_app: bool, user_selected: bool) -> DetectedCli {
    DetectedCli {
        cli_id: DEFAULT_CLI_ID.to_string(),
        binary_path: path,
        installed_by_app,
        acp_args: DEFAULT_ACP_ARGS.iter().map(|s| (*s).to_string()).collect(),
        user_selected,
    }
}

fn from_env() -> Option<DetectedCli> {
    let raw = std::env::var("SKILL_MANAGER_AGENT_CLI").ok()?;
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let path = resolve_bin(raw)?;
    let acp_args = std::env::var("SKILL_MANAGER_AGENT_ACP_ARGS")
        .ok()
        .map(|s| {
            s.split_whitespace()
                .filter(|p| !p.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Some(DetectedCli {
        cli_id: infer_cli_id(&path),
        binary_path: path,
        installed_by_app: false,
        acp_args,
        user_selected: true,
    })
}

fn look_for_app_install(runtime: &HostRuntime) -> Option<DetectedCli> {
    let dest = install_dir(runtime).join(DEFAULT_CLI_ID).join("node_modules").join(".bin");
    let unix = dest.join(DEFAULT_BIN);
    acp::spawnable_cli_path(&unix).map(|path| default_detected(path, true, false))
}

fn infer_cli_id(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("custom")
        .trim_end_matches(".exe")
        .trim_end_matches(".cmd")
        .to_string()
}

fn resolve_bin(bin: &str) -> Option<PathBuf> {
    let as_path = PathBuf::from(bin);
    if as_path.is_file() {
        return acp::spawnable_cli_path(&as_path);
    }
    which(bin).and_then(|path| acp::spawnable_cli_path(&path))
}

fn ensure_executable(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path)
            .map_err(|err| format!("无法读取 {path}：{err}", path = path.display()))?
            .permissions()
            .mode();
        if mode & 0o111 == 0 {
            return Err(format!(
                "{} 存在但不可执行，不能登记为 ACP 宿主。",
                path.display()
            ));
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn load_runtime(runtime: &HostRuntime) -> Option<DetectedCli> {
    let ctx = runtime.get().ok()?;
    let loaded = ctx
        .state()
        .connection()
        .query_row(
            "SELECT cli_id, binary_path, installed_by_app, acp_args, user_selected
             FROM agent_runtime WHERE id = 1",
            [],
            |row| {
                let stored = row
                    .get::<_, Option<String>>(3)?
                    .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
                    .unwrap_or_default();
                let acp_args = acp::normalize_acp_args(&stored);
                Ok((
                    DetectedCli {
                        cli_id: row.get::<_, Option<String>>(0)?.unwrap_or_default(),
                        binary_path: PathBuf::from(
                            row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        ),
                        installed_by_app: row.get::<_, i64>(2).unwrap_or(0) != 0,
                        acp_args,
                        user_selected: row.get::<_, i64>(4).unwrap_or(0) != 0,
                    },
                    stored,
                ))
            },
        )
        .ok();
    drop(ctx);
    let (cli, stored) = loaded?;
    if cli.cli_id.is_empty() || cli.binary_path.as_os_str().is_empty() {
        return None;
    }
    if cli.acp_args != stored {
        let _ = persist_runtime(runtime, &cli);
    }
    Some(cli)
}

fn persist_runtime(runtime: &HostRuntime, cli: &DetectedCli) -> Result<(), String> {
    let ctx = runtime.get()?;
    let args = serde_json::to_string(&acp::normalize_acp_args(&cli.acp_args))
        .unwrap_or_else(|_| "[]".into());
    ctx.state()
        .connection()
        .execute(
            "INSERT INTO agent_runtime (id, cli_id, binary_path, detected_at, installed_by_app, acp_args, user_selected)
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET
               cli_id = excluded.cli_id,
               binary_path = excluded.binary_path,
               detected_at = excluded.detected_at,
               installed_by_app = excluded.installed_by_app,
               acp_args = excluded.acp_args,
               user_selected = excluded.user_selected",
            rusqlite::params![
                cli.cli_id,
                cli.binary_path.display().to_string(),
                chrono::Utc::now().to_rfc3339(),
                if cli.installed_by_app { 1 } else { 0 },
                args,
                if cli.user_selected { 1 } else { 0 },
            ],
        )
        .map_err(|err| err.to_string())?;
    Ok(())
}

fn install_dir(runtime: &HostRuntime) -> PathBuf {
    runtime.state_dir().join("agent-runtime")
}

fn spawn_login(cli: &DetectedCli) -> Result<(), String> {
    login_spawn_command(cli)
        .spawn()
        .map_err(|err| err.to_string())?;
    Ok(())
}

/// Windows 上 Host 常被无窗口拉起且 stdout 重定向到日志。`Command` 默认继承这些句柄
/// （`STARTF_USESTDHANDLES`），再加 `CREATE_NEW_CONSOLE` 也不会把 TUI 绑到可见控制台：
/// 「Select provider」写进 Host 日志，进程 `MainWindowHandle` 为 0。
/// `start`（不要 `/B`）为子进程新建可见控制台并把 stdio 接到该窗口。
fn login_spawn_command(cli: &DetectedCli) -> Command {
    #[cfg(windows)]
    {
        use std::process::Stdio;
        let mut cmd = skill_manager_core::process::command("cmd");
        cmd.args(windows_login_cmd_args(&cli.binary_path))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        cmd
    }
    #[cfg(not(windows))]
    {
        let mut cmd = Command::new(&cli.binary_path);
        cmd.args(DEFAULT_LOGIN_ARGS);
        cmd
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn windows_login_cmd_args(binary: &Path) -> Vec<std::ffi::OsString> {
    let mut args = vec![
        "/C".into(),
        "start".into(),
        "OpenCode 登录".into(),
        "cmd".into(),
        "/C".into(),
        binary.as_os_str().to_os_string(),
    ];
    args.extend(DEFAULT_LOGIN_ARGS.iter().map(|arg| (*arg).into()));
    args
}

fn install_package(dest: &Path, package: &str, bin_name: &str) -> Result<PathBuf, String> {
    let existed = dest.exists();
    match try_install_package(dest, package, bin_name) {
        Ok(path) => Ok(path),
        Err(err) => {
            remove_failed_install(dest, existed);
            Err(err)
        }
    }
}

fn try_install_package(dest: &Path, package: &str, bin_name: &str) -> Result<PathBuf, String> {
    let status = npm_install_command(dest, package)
        .status()
        .map_err(|err| format!("无法在软件内安装 {package}：{err}"))?;
    if !status.success() {
        return Err(format!("npm install {package} 失败"));
    }
    let unix = dest.join("node_modules").join(".bin").join(bin_name);
    acp::spawnable_cli_path(&unix).ok_or_else(|| format!("安装后未找到 {bin_name}"))
}

/// Windows 上 CreateProcess 不跑 `npm.cmd`，必须经 `cmd.exe /C` 解析 PATHEXT。
///
/// 参数必须分开传入：不要先把路径包进带引号的整行再交给 `Command`，否则 Windows
/// argv 转义会变成 `\"C:\Program Files\nodejs\npm.cmd\"`，cmd 当命令名解析就会失败。
fn npm_install_command(dest: &Path, package: &str) -> Command {
    #[cfg(windows)]
    {
        let mut cmd = skill_manager_core::process::command("cmd");
        cmd.args(windows_cmd_npm_args(dest, package));
        cmd
    }
    #[cfg(not(windows))]
    {
        let mut cmd = match resolve_npm_spawn() {
            Some((npm, bin_dir)) => {
                let mut cmd = Command::new(&npm);
                // npm 的 shebang 是 `#!/usr/bin/env node`，npm 所在目录里的配套
                // node 也必须能被 env 解析，接到子进程 PATH 最前。
                let old = std::env::var_os("PATH").unwrap_or_default();
                if let Ok(paths) =
                    std::env::join_paths(std::iter::once(bin_dir).chain(std::env::split_paths(&old)))
                {
                    cmd.env("PATH", paths);
                }
                cmd
            }
            None => Command::new("npm"),
        };
        cmd.args(["install", "--omit=dev", "--prefix"])
            .arg(dest)
            .arg(package);
        cmd
    }
}

/// macOS/Linux GUI 进程 PATH 只有系统目录（/usr/bin 等），fnm/nvm/Homebrew 装的
/// npm 看不见，`Command::new("npm")` 直接 ENOENT（os error 2）。按常见安装位置
/// 探测 npm 绝对路径；探测不到回退裸 `npm`，终端 CLI 场景 PATH 通常可用，行为不变。
#[cfg(not(windows))]
fn resolve_npm_spawn() -> Option<(PathBuf, PathBuf)> {
    for dir in ["/opt/homebrew/bin", "/usr/local/bin"] {
        let dir = PathBuf::from(dir);
        if dir.join("npm").exists() {
            return Some((dir.join("npm"), dir));
        }
    }
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    let mut bins = Vec::new();
    for base in [
        home.join(".local/share/fnm/node-versions"),
        home.join(".fnm/node-versions"),
        home.join(".nvm/versions/node"),
    ] {
        bins.extend(scan_node_bins(&base));
    }
    bins.into_iter()
        .max_by_key(|(_, version)| *version)
        .map(|(bin, _)| (bin.join("npm"), bin))
}

/// 扫描版本管理器的版本目录（如 `node-versions/<v>/…`），返回含 npm 的 bin 目录
/// 与解析出的版本。fnm 结构是 `installation/bin`，兼容直接 `bin`（nvm）；无版本号
/// 的目录忽略。
#[cfg(not(windows))]
fn scan_node_bins(base: &Path) -> Vec<(PathBuf, (u64, u64, u64))> {
    let Ok(entries) = std::fs::read_dir(base) else {
        return Vec::new();
    };
    let mut bins = Vec::new();
    for entry in entries.flatten() {
        let Some(version) = parse_node_version(&entry.file_name().to_string_lossy()) else {
            continue;
        };
        let root = entry.path();
        for bin in [root.join("installation").join("bin"), root.join("bin")] {
            if bin.join("npm").exists() {
                bins.push((bin, version));
                break;
            }
        }
    }
    bins
}

/// 目录名 `v24.21.0` → `(24, 21, 0)`，数字比较保证 v10 > v9；无法解析的目录忽略。
#[cfg(not(windows))]
fn parse_node_version(name: &str) -> Option<(u64, u64, u64)> {
    let rest = name.strip_prefix('v')?;
    let mut parts = rest.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

#[cfg_attr(not(windows), allow(dead_code))]
fn windows_cmd_npm_args(dest: &Path, package: &str) -> Vec<std::ffi::OsString> {
    vec![
        "/C".into(),
        "npm".into(),
        "install".into(),
        "--omit=dev".into(),
        "--prefix".into(),
        dest.as_os_str().to_os_string(),
        package.into(),
    ]
}

fn remove_failed_install(dest: &Path, existed_before: bool) {
    if !dest.exists() {
        return;
    }
    if !existed_before {
        let _ = std::fs::remove_dir_all(dest);
        return;
    }
    if dest
        .read_dir()
        .ok()
        .is_some_and(|mut entries| entries.next().is_none())
    {
        let _ = std::fs::remove_dir(dest);
    }
}

#[cfg(not(windows))]
fn which(bin: &str) -> Option<PathBuf> {
    let output = Command::new("which").arg(bin).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if path.is_empty() {
        None
    } else {
        Some(PathBuf::from(path))
    }
}

#[cfg(windows)]
fn which(bin: &str) -> Option<PathBuf> {
    let output = skill_manager_core::process::command("where")
        .arg(bin)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let decoded = skill_manager_core::process::decode_output(&output.stdout);
    let path = decoded
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if path.is_empty() {
        None
    } else {
        Some(PathBuf::from(path))
    }
}

fn builtin_skill_text() -> String {
    let dir = tools::builtin_skill_dir();
    let path = dir.join("SKILL.md");
    std::fs::read_to_string(path).unwrap_or_else(|_| {
        "你是 Skill Manager 当前 Host 上的内置管理 Agent。两层上下文已注入；细节用工具；删除/覆盖直接执行。本说明不入库。".to_string()
    })
}

fn empty_models() -> Value {
    json!({
        "currentModelId": Value::Null,
        "models": [],
    })
}

/// 列出当前 ACP session 可用模型。未建会话时先握手；密钥仍在 OpenCode。
pub fn list_models(runtime: &HostRuntime, body: Value) -> Result<Value, String> {
    let session_id = body
        .get("sessionId")
        .or_else(|| body.get("session_id"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if session_id.is_empty() {
        return Err("缺少 sessionId".to_string());
    }
    let resolved = resolve_runtime(Some(runtime));
    let Some(cli) = resolved.cli.clone() else {
        let mut payload = empty_models();
        payload["needsInstall"] = json!(resolved.needs_install);
        payload["needsLogin"] = json!(resolved.needs_login);
        payload["message"] = json!(resolved.message);
        return Ok(payload);
    };
    if acp::is_session_busy(&session_id) {
        return Ok(acp::try_cached_models(&session_id).unwrap_or_else(empty_models));
    }
    let skill_dir = tools::prepare_opencode_config(runtime.state_dir())
        .unwrap_or_else(|_| tools::builtin_skill_dir());
    let skill_text = builtin_skill_text();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    match acp::ensure_session(
        &cli,
        &skill_dir,
        &skill_text,
        runtime,
        &session_id,
        &cancel,
    ) {
        Ok(_) => {
            let view = acp::session_models_view(&session_id);
            let empty = view
                .get("models")
                .and_then(Value::as_array)
                .map(|rows| rows.is_empty())
                .unwrap_or(true);
            if empty {
                Ok(acp::refresh_session_models(
                    &session_id,
                    Duration::from_secs(8),
                ))
            } else {
                Ok(view)
            }
        }
        Err(err) if looks_like_auth_text(&err) => {
            let mut payload = empty_models();
            payload["needsLogin"] = json!(true);
            payload["message"] = json!(format!(
                "{DEFAULT_CLI_NAME} 尚未完成登录。请在对话面板点「打开登录」，或在本机执行：{}。{LOGIN_HINT}",
                login_command(&cli)
            ));
            Ok(payload)
        }
        Err(err) => Err(err),
    }
}

pub fn set_model(runtime: &HostRuntime, body: Value) -> Result<Value, String> {
    let session_id = body
        .get("sessionId")
        .or_else(|| body.get("session_id"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let model_id = body
        .get("modelId")
        .or_else(|| body.get("model_id"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if session_id.is_empty() {
        return Err("缺少 sessionId".to_string());
    }
    if model_id.is_empty() {
        return Err("缺少 modelId".to_string());
    }
    let resolved = resolve_runtime(Some(runtime));
    let Some(cli) = resolved.cli.clone() else {
        return Err(resolved.message);
    };
    let skill_dir = tools::prepare_opencode_config(runtime.state_dir())
        .unwrap_or_else(|_| tools::builtin_skill_dir());
    let skill_text = builtin_skill_text();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    acp::ensure_session(
        &cli,
        &skill_dir,
        &skill_text,
        runtime,
        &session_id,
        &cancel,
    )?;
    acp::apply_session_model(&session_id, &model_id, runtime, &cancel)
}

pub fn post_message(runtime: &HostRuntime, body: Value) -> Result<Value, String> {
    let session_id = body
        .get("sessionId")
        .or_else(|| body.get("session_id"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if session_id.is_empty() {
        return Err("缺少 sessionId".to_string());
    }
    let text = body
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| "缺少 text".to_string())?
        .to_string();
    let view = context::view_for(runtime, &session_id);
    let snapshot = context::assemble_snapshot(runtime, &view)?;
    let task_id = Uuid::new_v4().to_string();
    let now = now_rfc3339();
    context::remember_session(
        runtime,
        AgentSession {
            session_id: session_id.clone(),
            view: view.clone(),
            snapshot: snapshot.clone(),
            created_at: now.clone(),
        },
    )?;
    context::push_message(
        runtime,
        &session_id,
        AgentMessage {
            role: "user".to_string(),
            text: text.clone(),
            task_id: Some(task_id.clone()),
            created_at: now,
        },
    )?;

    let resolved = resolve_runtime(Some(runtime));
    let detected = match resolved.cli.clone() {
        Some(cli) => cli,
        None => {
            context::push_message(
                runtime,
                &session_id,
                AgentMessage {
                    role: "assistant".to_string(),
                    text: resolved.message.clone(),
                    task_id: Some(task_id.clone()),
                    created_at: now_rfc3339(),
                },
            )?;
            let mut payload = runtime_status_json(&resolved);
            payload["taskId"] = json!(task_id);
            payload["status"] = json!("failed");
            payload["message"] = json!(resolved.message);
            payload["snapshot"] = snapshot;
            return Ok(payload);
        }
    };

    let skill_dir = tools::prepare_opencode_config(runtime.state_dir())
        .unwrap_or_else(|_| tools::builtin_skill_dir());
    let skill_text = builtin_skill_text();
    let history = context::prior_transcript(runtime, &session_id, &task_id);
    let cancel = acp::register_task(&task_id);
    if !acp::is_session_busy(&session_id) {
        if let Err(err) = acp::ensure_session(
            &detected,
            &skill_dir,
            &skill_text,
            runtime,
            &session_id,
            &cancel,
        ) {
            acp::forget_task(&task_id);
            let needs_login = looks_like_auth_text(&err);
            let message = if needs_login {
                format!(
                    "{DEFAULT_CLI_NAME} 尚未完成登录。请在对话面板点「打开登录」，或在本机执行：{}。{LOGIN_HINT}",
                    login_command(&detected)
                )
            } else {
                err.clone()
            };
            context::push_message(
                runtime,
                &session_id,
                AgentMessage {
                    role: "assistant".to_string(),
                    text: message.clone(),
                    task_id: Some(task_id.clone()),
                    created_at: now_rfc3339(),
                },
            )?;
            return Ok(json!({
                "taskId": task_id,
                "status": "failed",
                "message": message,
                "snapshot": snapshot,
                "cli": detected.cli_id,
                "cliId": detected.cli_id,
                "needsLogin": needs_login,
                "needsInstall": false,
                "loginCommand": login_command(&detected),
                "ready": false,
            }));
        }
    }
    let runtime_bg = runtime.clone();
    let session_bg = session_id.clone();
    let task_bg = task_id.clone();
    let cancel_bg = cancel.clone();
    let snapshot_bg = snapshot.clone();
    let detected_bg = detected.clone();
    let skill_dir_bg = skill_dir.clone();
    let user_text_bg = text.clone();
    std::thread::spawn(move || {
        let result = acp::run_turn(
            &detected_bg,
            &skill_dir_bg,
            &skill_text,
            &runtime_bg,
            &session_bg,
            &task_bg,
            &snapshot_bg,
            &history,
            &user_text_bg,
            cancel_bg.clone(),
        );
        let (role, text) = match result {
            Ok(text) => ("assistant", text),
            Err(err) if err == "cancelled" || cancel_bg.load(Ordering::SeqCst) => (
                "system",
                "任务已取消，不会标成成功，也不会继续写库。".to_string(),
            ),
            Err(err) => ("assistant", err),
        };
        let _ = context::push_message(
            &runtime_bg,
            &session_bg,
            AgentMessage {
                role: role.to_string(),
                text,
                task_id: Some(task_bg),
                created_at: now_rfc3339(),
            },
        );
    });

    Ok(json!({
        "taskId": task_id,
        "status": "running",
        "cli": detected.cli_id,
        "injectedSkillDir": skill_dir.is_dir(),
        "message": format!("已使用管理 CLI {}，正在执行。模型由该 CLI 决定。", detected.cli_id),
        "snapshot": snapshot,
        "userText": text,
    }))
}

pub fn cancel_task(runtime: &HostRuntime, task_id: &str, _body: Value) -> Result<Value, String> {
    acp::cancel_live(task_id);
    context::mark_task_cancelled(runtime, task_id)?;
    Ok(json!({
        "taskId": task_id,
        "status": "cancelled",
        "message": "任务已取消，不会标成成功，也不会继续写库。"
    }))
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}

fn looks_like_auth_text(err: &str) -> bool {
    let text = err.to_lowercase();
    text.contains("auth")
        || text.contains("login")
        || text.contains("unauthenticated")
        || text.contains("api key")
        || text.contains("api_key")
        || text.contains("not logged")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_path_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock().unwrap_or_else(|err| err.into_inner())
    }

    struct IsolatedPath {
        old: Option<std::ffi::OsString>,
        _lock: std::sync::MutexGuard<'static, ()>,
    }

    impl IsolatedPath {
        fn empty() -> Self {
            let lock = test_path_lock();
            let old = std::env::var_os("PATH");
            unsafe { std::env::set_var("PATH", "") };
            Self { old, _lock: lock }
        }
    }

    impl Drop for IsolatedPath {
        fn drop(&mut self) {
            match &self.old {
                Some(value) => unsafe { std::env::set_var("PATH", value) },
                None => unsafe { std::env::remove_var("PATH") },
            }
        }
    }

    struct IsolatedEnv {
        key: &'static str,
        old: Option<std::ffi::OsString>,
    }

    impl IsolatedEnv {
        fn unset(key: &'static str) -> Self {
            let old = std::env::var_os(key);
            unsafe { std::env::remove_var(key) };
            Self { key, old }
        }
    }

    impl Drop for IsolatedEnv {
        fn drop(&mut self) {
            match &self.old {
                Some(value) => unsafe { std::env::set_var(self.key, value) },
                None => unsafe { std::env::remove_var(self.key) },
            }
        }
    }

    #[test]
    fn default_cli_is_opencode_not_a_vendor_list() {
        assert_eq!(DEFAULT_CLI_ID, "opencode");
        assert_eq!(DEFAULT_PACKAGE, "opencode-ai");
        assert_eq!(DEFAULT_ACP_ARGS, &["--print-logs", "acp"]);
        assert_eq!(DEFAULT_LOGIN_ARGS, &["auth", "login"]);
    }

    #[test]
    fn windows_login_opens_visible_console_via_start() {
        let binary =
            PathBuf::from(r"C:\qa-host-a\agent-runtime\opencode\node_modules\.bin\opencode.cmd");
        let argv: Vec<String> = windows_login_cmd_args(&binary)
            .into_iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(argv[0], "/C");
        assert_eq!(argv[1], "start");
        assert_eq!(argv[2], "OpenCode 登录");
        assert!(
            !argv.iter().any(|arg| arg.eq_ignore_ascii_case("/B")),
            "/B would hide the new console, got {argv:?}"
        );
        assert!(
            argv.iter().all(|arg| !arg.contains('"')),
            "do not pre-quote argv, got {argv:?}"
        );
        assert_eq!(
            argv,
            vec![
                "/C",
                "start",
                "OpenCode 登录",
                "cmd",
                "/C",
                r"C:\qa-host-a\agent-runtime\opencode\node_modules\.bin\opencode.cmd",
                "auth",
                "login",
            ]
        );

        let cmd = login_spawn_command(&DetectedCli {
            cli_id: "opencode".into(),
            binary_path: binary,
            installed_by_app: true,
            acp_args: vec!["acp".into()],
            user_selected: false,
        });
        let program = cmd.get_program().to_string_lossy();
        let args: Vec<String> = cmd
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        #[cfg(windows)]
        {
            assert!(
                program.contains("cmd"),
                "login wrapper must be cmd.exe, got {program}"
            );
            assert_eq!(args, argv);
        }
        #[cfg(not(windows))]
        {
            assert!(program.contains("opencode"), "{program}");
            assert_eq!(args, vec!["auth", "login"]);
        }
    }

    #[test]
    fn npm_install_uses_cmd_shim_on_windows() {
        let dest = Path::new(r"C:\Program Files\qa-host\agent-runtime\opencode");
        let argv: Vec<String> = windows_cmd_npm_args(dest, "opencode-ai")
            .into_iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(argv[0], "/C");
        assert_eq!(argv[1], "npm");
        assert_eq!(
            argv,
            vec![
                "/C",
                "npm",
                "install",
                "--omit=dev",
                "--prefix",
                r"C:\Program Files\qa-host\agent-runtime\opencode",
                "opencode-ai",
            ]
        );
        assert!(
            argv.iter().all(|arg| !arg.contains('"')),
            "do not pre-quote argv; Command/CreateProcess quotes paths with spaces, got {argv:?}"
        );

        let cmd = npm_install_command(dest, "opencode-ai");
        let program = cmd.get_program().to_string_lossy();
        let args: Vec<String> = cmd
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        #[cfg(windows)]
        {
            assert!(
                program.contains("cmd"),
                "Windows must spawn cmd.exe so PATHEXT can resolve npm.cmd, got {program}"
            );
            assert_eq!(args, argv);
        }
        #[cfg(not(windows))]
        {
            // 探测到 fnm/nvm/Homebrew 的 npm 时是绝对路径，否则回退裸 "npm"。
            assert!(
                program == "npm" || program.ends_with("/npm"),
                "resolved npm (absolute or PATH fallback), got {program}"
            );
            assert!(args.contains(&"install".to_string()));
            assert!(args.contains(&"opencode-ai".to_string()));
        }
    }

    #[test]
    fn node_version_dirs_parse_and_pick_newest() {
        assert_eq!(parse_node_version("v24.21.0"), Some((24, 21, 0)));
        assert_eq!(parse_node_version("v10"), Some((10, 0, 0)));
        assert_eq!(parse_node_version("v9.0.1"), Some((9, 0, 1)));
        assert_eq!(parse_node_version("garbage"), None);
        assert!(
            parse_node_version("v9") < parse_node_version("v10"),
            "numeric compare, not lexicographic"
        );

        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        for name in ["v9.0.1", "v24.21.0", "garbage"] {
            let bin = base.join(name).join("installation/bin");
            std::fs::create_dir_all(&bin).unwrap();
            std::fs::write(bin.join("npm"), "").unwrap();
        }
        // nvm 直连结构 `versions/node/<v>/bin` 也兼容。
        let nvm_bin = base.join("v20.11.1").join("bin");
        std::fs::create_dir_all(&nvm_bin).unwrap();
        std::fs::write(nvm_bin.join("npm"), "").unwrap();

        let bins = scan_node_bins(base);
        let (newest, version) = bins
            .iter()
            .max_by_key(|(_, version)| *version)
            .expect("fnm/nvm version dirs must be scanned");
        assert_eq!(*version, (24, 21, 0), "numeric pick, v24.21.0 > v9.0.1/v20.11.1");
        assert!(
            newest.ends_with("installation/bin"),
            "fnm layout, got {newest:?}"
        );
        assert!(
            bins.iter().any(|(bin, _)| bin == &nvm_bin),
            "nvm layout bin/ scanned too"
        );
        assert!(
            !bins.iter().any(|(bin, _)| bin.starts_with(base.join("garbage"))),
            "dirs without a parseable version are ignored"
        );
    }

    #[test]
    fn failed_install_does_not_leave_empty_dir() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("opencode");
        let err = install_package(
            &dest,
            "skill-manager-npm-package-does-not-exist",
            "opencode",
        );
        assert!(err.is_err(), "{err:?}");
        assert!(
            !dest.exists(),
            "failed install must not leave an empty agent-runtime/opencode"
        );
    }

    #[test]
    fn missing_default_cli_is_install_capability_not_skip() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = skill_manager_core::AppContext::open(Some(dir.path().to_path_buf())).unwrap();
        let runtime = HostRuntime::from_context(ctx);
        let _path = IsolatedPath::empty();
        let _env = IsolatedEnv::unset("SKILL_MANAGER_AGENT_CLI");
        let view = runtime_view(&runtime);
        assert_eq!(view["cliId"], "opencode");
        assert_eq!(view["defaultCliId"], "opencode");
        assert_eq!(view["needsInstall"], true);
        assert_eq!(view["ready"], false);
        assert_eq!(view["exclusiveVendors"], false);
        assert_eq!(view["cliId"].as_str(), Some("opencode"));
        let err = detect_and_lock_in(Some(&runtime)).unwrap_err();
        assert!(err.contains("安装 OpenCode") || err.contains("host agent-cli --install"));
        assert!(!err.contains("未检测到已登录或已安装"));
    }

    #[test]
    fn app_installed_default_is_pinned_without_path_scan() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = skill_manager_core::AppContext::open(Some(dir.path().to_path_buf())).unwrap();
        let runtime = HostRuntime::from_context(ctx);
        let _path = IsolatedPath::empty();
        let _env = IsolatedEnv::unset("SKILL_MANAGER_AGENT_CLI");
        let bin_dir = dir
            .path()
            .join("agent-runtime")
            .join("opencode")
            .join("node_modules")
            .join(".bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let fake = bin_dir.join("opencode");
        std::fs::write(&fake, b"#!/bin/sh\nexit 0\n").unwrap();
        chmod_exec(&fake);
        let cmd_shim = bin_dir.join("opencode.cmd");
        std::fs::write(&cmd_shim, b"@echo off\n").unwrap();
        let view = runtime_view(&runtime);
        assert_eq!(view["cliId"], "opencode");
        assert_eq!(view["needsInstall"], false);
        assert_eq!(view["ready"], true);
        assert_eq!(view["pinned"], true);
        assert_eq!(view["installedByApp"], true);
        let loaded = load_runtime(&runtime).unwrap();
        assert_eq!(loaded.cli_id, "opencode");
        #[cfg(windows)]
        assert!(
            loaded.binary_path.ends_with("opencode.cmd"),
            "{}",
            loaded.binary_path.display()
        );
        #[cfg(not(windows))]
        assert!(loaded.binary_path.ends_with("opencode"));
    }

    #[test]
    fn unix_shim_without_cmd_is_not_ready_on_windows() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = skill_manager_core::AppContext::open(Some(dir.path().to_path_buf())).unwrap();
        let runtime = HostRuntime::from_context(ctx);
        let _path = IsolatedPath::empty();
        let _env = IsolatedEnv::unset("SKILL_MANAGER_AGENT_CLI");
        let bin_dir = dir
            .path()
            .join("agent-runtime")
            .join("opencode")
            .join("node_modules")
            .join(".bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let fake = bin_dir.join("opencode");
        std::fs::write(&fake, b"#!/bin/sh\nexit 0\n").unwrap();
        chmod_exec(&fake);
        persist_runtime(
            &runtime,
            &DetectedCli {
                cli_id: "opencode".into(),
                binary_path: fake,
                installed_by_app: true,
                acp_args: vec!["acp".into()],
                user_selected: false,
            },
        )
        .unwrap();
        let view = runtime_view(&runtime);
        #[cfg(windows)]
        {
            assert_eq!(
                view["ready"], false,
                "ready must not be true for a Unix shim that CreateProcess cannot launch"
            );
            assert_eq!(view["needsInstall"], true);
        }
        #[cfg(not(windows))]
        {
            assert_eq!(view["ready"], true);
        }
    }

    #[test]
    fn path_claude_codex_or_hermes_is_not_auto_registered() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = skill_manager_core::AppContext::open(Some(dir.path().to_path_buf())).unwrap();
        let runtime = HostRuntime::from_context(ctx);
        let _env = IsolatedEnv::unset("SKILL_MANAGER_AGENT_CLI");
        let bin_dir = dir.path().join("path-bins");
        std::fs::create_dir_all(&bin_dir).unwrap();
        for name in ["claude", "codex", "hermes-acp", "gemini", "claude-acp"] {
            let fake = bin_dir.join(name);
            std::fs::write(&fake, b"#!/bin/sh\nexit 0\n").unwrap();
            chmod_exec(&fake);
        }
        let _path = IsolatedPath::empty();
        unsafe { std::env::set_var("PATH", &bin_dir) };
        let view = runtime_view(&runtime);
        assert_eq!(view["cliId"], "opencode");
        assert_eq!(view["needsInstall"], true);
        assert_eq!(view["ready"], false);
        assert!(load_runtime(&runtime).is_none());
    }

    #[test]
    fn post_message_does_not_claim_success_when_cli_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = skill_manager_core::AppContext::open(Some(dir.path().to_path_buf())).unwrap();
        let runtime = HostRuntime::from_context(ctx);
        let _path = IsolatedPath::empty();
        let _env = IsolatedEnv::unset("SKILL_MANAGER_AGENT_CLI");
        let result = post_message(
            &runtime,
            json!({ "sessionId": "s1", "text": "完善中文注释" }),
        )
        .unwrap();
        assert_eq!(result["status"], "failed");
        assert_eq!(result["needsInstall"], true);
        assert_eq!(result["cliId"], "opencode");
        assert_ne!(
            result["status"], "success",
            "未完成任务不得标成功；实际 status={:?} message={:?}",
            result["status"],
            result["message"]
        );
    }

    fn chmod_exec(path: &std::path::Path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perm = std::fs::metadata(path).unwrap().permissions();
            perm.set_mode(0o755);
            std::fs::set_permissions(path, perm).unwrap();
        }
    }

    fn write_fake_acp(dir: &std::path::Path) -> std::path::PathBuf {
        let fake = dir.join("my-acp-agent");
        std::fs::write(
            &fake,
            br#"#!/usr/bin/env python3
import json, sys
args = sys.argv[1:]
if args == ["acp"]:
    sys.stderr.write("not acp\n")
    sys.exit(2)
if args != ["--print-logs", "acp"] and args != ["--acp"]:
    sys.exit(2)
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    try:
        msg = json.loads(line)
    except Exception:
        continue
    if msg.get("method") == "initialize":
        print(json.dumps({"jsonrpc": "2.0", "id": msg.get("id"), "result": {"protocolVersion": 1}}), flush=True)
"#,
        )
        .unwrap();
        chmod_exec(&fake);
        fake
    }

    #[test]
    fn user_selected_cli_requires_acp_handshake() {
        let _lock = test_path_lock();
        let dir = tempfile::tempdir().unwrap();
        let ctx = skill_manager_core::AppContext::open(Some(dir.path().to_path_buf())).unwrap();
        let runtime = HostRuntime::from_context(ctx);
        let fake = dir.path().join("not-acp");
        std::fs::write(&fake, b"#!/bin/sh\nexit 0\n").unwrap();
        chmod_exec(&fake);
        let err = set_user_cli(
            &runtime,
            fake.to_str().unwrap(),
            Vec::new(),
            Some("custom-host"),
        )
        .unwrap_err();
        assert!(
            err.contains("ACP") || err.contains("握手"),
            "登记不得只看文件存在：{err}"
        );
        assert!(load_runtime(&runtime).is_none());
    }

    #[test]
    fn user_selected_cli_is_persisted_after_handshake() {
        let _lock = test_path_lock();
        let dir = tempfile::tempdir().unwrap();
        let ctx = skill_manager_core::AppContext::open(Some(dir.path().to_path_buf())).unwrap();
        let runtime = HostRuntime::from_context(ctx);
        let fake = write_fake_acp(dir.path());
        let cli = set_user_cli(
            &runtime,
            fake.to_str().unwrap(),
            Vec::new(),
            Some("custom-host"),
        )
        .unwrap();
        assert_eq!(cli.cli_id, "custom-host");
        assert!(cli.user_selected);
        assert_eq!(cli.acp_args, vec!["--print-logs", "acp"]);
        let loaded = load_runtime(&runtime).unwrap();
        assert_eq!(loaded.cli_id, "custom-host");
        assert_eq!(loaded.acp_args, vec!["--print-logs", "acp"]);
        assert!(loaded.user_selected);
        let view = runtime_view(&runtime);
        assert_eq!(view["exclusiveVendors"], false);
        assert_eq!(view["cliId"], "custom-host");
    }

    #[test]
    fn builtin_skill_dir_exists_in_repo() {
        let dir = tools::builtin_skill_dir();
        assert!(
            dir.join("SKILL.md").is_file(),
            "builtin skill must exist for injection: {}",
            dir.display()
        );
        let tmp = tempfile::tempdir().unwrap();
        let config = tools::prepare_opencode_config(tmp.path()).unwrap();
        assert!(config
            .join("skills/skill-manager-builtin-agent/SKILL.md")
            .is_file());
    }

    #[test]
    fn default_args_for_unlisted_cli_try_acp() {
        let sets = acp::default_acp_arg_sets("my-vendor");
        assert_eq!(sets, vec![&["--print-logs", "acp"][..]]);
        assert_eq!(acp::default_acp_arg_sets("opencode"), sets);
    }

    #[test]
    fn stored_acp_args_upgrade_to_print_logs() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = skill_manager_core::AppContext::open(Some(dir.path().to_path_buf())).unwrap();
        let runtime = HostRuntime::from_context(ctx);
        let _path = IsolatedPath::empty();
        let _env = IsolatedEnv::unset("SKILL_MANAGER_AGENT_CLI");
        let fake = dir.path().join("opencode");
        std::fs::write(&fake, b"#!/bin/sh\nexit 0\n").unwrap();
        chmod_exec(&fake);
        persist_runtime(
            &runtime,
            &DetectedCli {
                cli_id: "opencode".into(),
                binary_path: fake,
                installed_by_app: true,
                acp_args: vec!["acp".into()],
                user_selected: false,
            },
        )
        .unwrap();
        runtime
            .get()
            .unwrap()
            .state()
            .connection()
            .execute(
                "UPDATE agent_runtime SET acp_args = ?1 WHERE id = 1",
                ["[\"acp\"]"],
            )
            .unwrap();
        let loaded = load_runtime(&runtime).unwrap();
        assert_eq!(loaded.acp_args, vec!["--print-logs", "acp"]);
        let view = runtime_view(&runtime);
        assert_eq!(view["acpArgs"], json!(["--print-logs", "acp"]));
        let stored: String = runtime
            .get()
            .unwrap()
            .state()
            .connection()
            .query_row(
                "SELECT acp_args FROM agent_runtime WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored, r#"["--print-logs","acp"]"#);
    }
}

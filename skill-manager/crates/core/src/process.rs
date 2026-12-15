//! 子进程创建：Windows 上不新建控制台窗口。
//!
//! GUI（图形界面）进程自身没有控制台；调用 `git`、`cmd`、`sh` 这类控制台程序时，
//! Windows 默认会为子进程新建控制台窗口，表现为用户看到黑框不断闪现。
//! 产品所有子进程都经此创建，避免该窗口；命令行入口在既有控制台内运行，行为不变。

use std::process::Command;

/// `CREATE_NO_WINDOW`：不为子进程创建控制台（`winbase.h`）。
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 创建子进程命令；Windows 上不新建控制台窗口，其他平台等价于 `Command::new`。
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// 将子进程标准输出/错误字节解码为文本。
///
/// 先尝试 UTF-8（跨平台默认与工具自带 UTF-8 输出）；在 Windows 中文系统下
/// `cmd.exe`、`where`、`git` 本地提示等会按主机代码页（`CP_OEMCP` / `CP_ACP`，如 CP936/GBK）输出，
/// 直接使用 `from_utf8_lossy` 会变成菱形问号乱码；这里仅在 UTF-8 解析失败时
/// 回退主机 OEM/ANSI 代码页解码，最后再兜底 lossy 转换。
pub fn decode_output(bytes: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_string();
    }
    #[cfg(windows)]
    {
        const CP_ACP: u32 = 0;
        const CP_OEMCP: u32 = 1;
        const MB_ERR_INVALID_CHARS: u32 = 0x0000_0008;
        if let Some(text) = decode_windows_code_page(bytes, CP_OEMCP, MB_ERR_INVALID_CHARS) {
            return text;
        }
        if let Some(text) = decode_windows_code_page(bytes, CP_ACP, MB_ERR_INVALID_CHARS) {
            return text;
        }
        if let Some(text) = decode_windows_code_page(bytes, CP_OEMCP, 0) {
            return text;
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(windows)]
fn decode_windows_code_page(bytes: &[u8], code_page: u32, flags: u32) -> Option<String> {
    if bytes.is_empty() {
        return Some(String::new());
    }
    let len = i32::try_from(bytes.len()).ok()?;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MultiByteToWideChar(
            code_page: u32,
            dw_flags: u32,
            lp_multi_byte_str: *const u8,
            cb_multi_byte: i32,
            lp_wide_char_str: *mut u16,
            cch_wide_char: i32,
        ) -> i32;
    }
    let wide_len = unsafe {
        MultiByteToWideChar(
            code_page,
            flags,
            bytes.as_ptr(),
            len,
            std::ptr::null_mut(),
            0,
        )
    };
    if wide_len <= 0 {
        return None;
    }
    let mut wide = vec![0u16; wide_len as usize];
    let written = unsafe {
        MultiByteToWideChar(
            code_page,
            flags,
            bytes.as_ptr(),
            len,
            wide.as_mut_ptr(),
            wide_len,
        )
    };
    if written <= 0 {
        return None;
    }
    String::from_utf16(&wide[..written as usize]).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_output_preserves_utf8_and_handles_empty_or_invalid_bytes() {
        assert_eq!(decode_output(b""), "");
        assert_eq!(decode_output("hello 中文 1.2.3".as_bytes()), "hello 中文 1.2.3");
        let invalid = [0xff, 0xfe, b'a', b'b'];
        let decoded = decode_output(&invalid);
        assert!(decoded.contains("ab"), "{decoded}");
    }

    #[cfg(windows)]
    #[test]
    fn decode_windows_code_page_936_decodes_cmd_gbk_message() {
        // `'sh' 不是内部或外部命令` 的 CP936/GBK 字节序列
        let gbk = [
            b'\'', b's', b'h', b'\'', b' ', 0xb2, 0xbb, 0xca, 0xc7, 0xc4, 0xda, 0xb2, 0xbf, 0xbb,
            0xf2, 0xcd, 0xe2, 0xb2, 0xbf, 0xc3, 0xfc, 0xc1, 0xee,
        ];
        let text = decode_windows_code_page(&gbk, 936, 0x0000_0008).unwrap();
        assert_eq!(text, "'sh' 不是内部或外部命令");
    }
}

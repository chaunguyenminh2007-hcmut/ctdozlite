//! OS login autostart registration for launching `ctdozlite` silently in the background.

use std::{io, path::Path};

/// CLI flag passed by OS autostart entries so `ctdozlite` starts hidden in the tray.
pub const START_HIDDEN_ARG: &str = "--start-hidden";

#[cfg(target_os = "windows")]
const WINDOWS_RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(target_os = "windows")]
const WINDOWS_RUN_VALUE: &str = "ctdozlite";
#[cfg(target_os = "linux")]
const LINUX_DESKTOP_FILENAME: &str = "ctdozlite.desktop";
#[cfg(any(target_os = "macos", test))]
const MACOS_PLIST_LABEL: &str = "net.ctdo.ctdozlite";
#[cfg(target_os = "macos")]
const MACOS_PLIST_FILENAME: &str = "net.ctdo.ctdozlite.plist";

/// Returns `true` when CLI arguments request launching hidden without opening a visible window.
pub fn wants_start_hidden(args: &[String]) -> bool {
    args.iter().any(|arg| {
        matches!(
            arg.as_str(),
            "--start-hidden" | "--minimized" | "--tray" | "--background"
        )
    })
}

/// Normalizes an executable path for OS startup descriptors and rejects control characters.
fn normalize_exe_path(exe_path: &Path) -> io::Result<String> {
    let raw = exe_path.to_str().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "Executable path is not valid UTF-8",
        )
    })?;
    let stripped = if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(plain) = raw.strip_prefix(r"\\?\") {
        plain.to_string()
    } else {
        raw.to_string()
    };
    let trimmed = stripped.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| matches!(c, '\0' | '\r' | '\n')) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Executable path is empty or contains disallowed control characters",
        ));
    }
    Ok(trimmed.to_string())
}

/// Formats the `HKCU\...\Run` command string that starts `ctdozlite` hidden on Windows logon.
#[cfg(any(target_os = "windows", test))]
pub fn format_windows_run_command(exe_path: &Path) -> io::Result<String> {
    let path = normalize_exe_path(exe_path)?;
    if path.contains('"') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Windows executable path must not contain quotes",
        ));
    }
    Ok(format!("\"{path}\" {START_HIDDEN_ARG}"))
}

/// Extracts the executable path portion from a stored Windows `Run` command string.
#[cfg(any(target_os = "windows", test))]
pub fn parse_windows_run_exe_path(command: &str) -> Option<&str> {
    let trimmed = command.trim();
    if let Some(rest) = trimmed.strip_prefix('"') {
        let end = rest.find('"')?;
        let path = &rest[..end];
        (!path.is_empty()).then_some(path)
    } else {
        let token = trimmed.split_whitespace().next()?;
        (!token.is_empty()).then_some(token)
    }
}

/// Formats an XDG autostart `.desktop` entry that launches `ctdozlite --start-hidden`.
#[cfg(any(target_os = "linux", test))]
pub fn format_linux_desktop_entry(exe_path: &Path) -> io::Result<String> {
    let path = normalize_exe_path(exe_path)?;
    let mut escaped = String::with_capacity(path.len());
    for ch in path.chars() {
        match ch {
            '\\' | '"' | '`' | '$' => {
                escaped.push('\\');
                escaped.push(ch);
            }
            _ => escaped.push(ch),
        }
    }
    Ok(format!(
        "[Desktop Entry]\nType=Application\nVersion=1.0\nName=ctdozlite\nComment=Lightweight Zalo desktop client\nExec=\"{escaped}\" {START_HIDDEN_ARG}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
    ))
}

/// Formats a macOS `LaunchAgents` property list that launches `ctdozlite --start-hidden`.
#[cfg(any(target_os = "macos", test))]
pub fn format_macos_launch_agent_plist(exe_path: &Path) -> io::Result<String> {
    let path = normalize_exe_path(exe_path)?;
    let mut escaped = String::with_capacity(path.len());
    for ch in path.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            _ => escaped.push(ch),
        }
    }
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n    <key>Label</key>\n    <string>{MACOS_PLIST_LABEL}</string>\n    <key>ProgramArguments</key>\n    <array>\n        <string>{escaped}</string>\n        <string>{START_HIDDEN_ARG}</string>\n    </array>\n    <key>RunAtLoad</key>\n    <true/>\n    <key>ProcessType</key>\n    <string>Interactive</string>\n</dict>\n</plist>\n"
    ))
}

/// Returns whether OS login autostart is currently registered for `ctdozlite`.
pub fn is_enabled() -> bool {
    platform::is_enabled()
}

/// Registers or removes the OS login autostart entry that runs `ctdozlite --start-hidden`.
///
/// # Errors
/// Returns an `io::Error` if the current executable cannot be resolved or OS registration fails.
pub fn set_enabled(enabled: bool) -> io::Result<()> {
    platform::set_enabled(enabled)
}

/// Updates an existing release autostart entry if its target executable moved or lacks `--start-hidden`.
pub fn refresh_if_stale() -> io::Result<()> {
    #[cfg(not(debug_assertions))]
    {
        platform::refresh_if_stale()
    }
    #[cfg(debug_assertions)]
    {
        Ok(())
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::{format_windows_run_command, WINDOWS_RUN_SUBKEY, WINDOWS_RUN_VALUE};
    use std::{io, ptr};

    type Hkey = isize;
    const HKEY_CURRENT_USER: Hkey = -0x7FFF_FFFF_isize;
    const KEY_QUERY_VALUE: u32 = 0x0001;
    const KEY_SET_VALUE: u32 = 0x0002;
    const REG_SZ: u32 = 1;
    const ERROR_SUCCESS: i32 = 0;
    const ERROR_FILE_NOT_FOUND: i32 = 2;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegCreateKeyExW(
            hkey: Hkey,
            lp_sub_key: *const u16,
            reserved: u32,
            lp_class: *const u16,
            dw_options: u32,
            sam_desired: u32,
            lp_security_attributes: *const core::ffi::c_void,
            phk_result: *mut Hkey,
            lpdw_disposition: *mut u32,
        ) -> i32;
        fn RegOpenKeyExW(
            hkey: Hkey,
            lp_sub_key: *const u16,
            ul_options: u32,
            sam_desired: u32,
            phk_result: *mut Hkey,
        ) -> i32;
        fn RegSetValueExW(
            hkey: Hkey,
            lp_value_name: *const u16,
            reserved: u32,
            dw_type: u32,
            lp_data: *const u8,
            cb_data: u32,
        ) -> i32;
        fn RegDeleteValueW(hkey: Hkey, lp_value_name: *const u16) -> i32;
        fn RegQueryValueExW(
            hkey: Hkey,
            lp_value_name: *const u16,
            lp_reserved: *mut u32,
            lp_type: *mut u32,
            lp_data: *mut u8,
            lpcb_data: *mut u32,
        ) -> i32;
        fn RegCloseKey(hkey: Hkey) -> i32;
    }

    struct RegKeyGuard(Hkey);

    impl Drop for RegKeyGuard {
        fn drop(&mut self) {
            if self.0 != 0 {
                // SAFETY: `self.0` is an open registry key handle returned by `RegOpenKeyExW`/`RegCreateKeyExW`.
                unsafe {
                    let _ = RegCloseKey(self.0);
                }
            }
        }
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn read_registered_command() -> Option<String> {
        let subkey = to_wide(WINDOWS_RUN_SUBKEY);
        let value = to_wide(WINDOWS_RUN_VALUE);
        let mut hkey: Hkey = 0;
        // SAFETY: Null-terminated UTF-16 subkey and valid stack out-pointer `hkey`.
        let rc = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                KEY_QUERY_VALUE,
                &mut hkey,
            )
        };
        if rc != ERROR_SUCCESS || hkey == 0 {
            return None;
        }
        let _guard = RegKeyGuard(hkey);

        let mut reg_type: u32 = 0;
        let mut byte_len: u32 = 0;
        // SAFETY: Size-probe call with null data buffer and valid out-pointers.
        let probe = unsafe {
            RegQueryValueExW(
                hkey,
                value.as_ptr(),
                ptr::null_mut(),
                &mut reg_type,
                ptr::null_mut(),
                &mut byte_len,
            )
        };
        if probe != ERROR_SUCCESS || reg_type != REG_SZ || byte_len == 0 || byte_len > 65_536 {
            return None;
        }

        let wide_len = (byte_len as usize).div_ceil(2);
        let mut buf = vec![0u16; wide_len];
        let mut actual_bytes = (buf.len() * 2) as u32;
        // SAFETY: `buf` is writable for `actual_bytes` bytes and aligned for `u16`.
        let read_rc = unsafe {
            RegQueryValueExW(
                hkey,
                value.as_ptr(),
                ptr::null_mut(),
                &mut reg_type,
                buf.as_mut_ptr().cast(),
                &mut actual_bytes,
            )
        };
        if read_rc != ERROR_SUCCESS || reg_type != REG_SZ {
            return None;
        }
        let units = (actual_bytes as usize / 2).min(buf.len());
        let trimmed = buf[..units]
            .iter()
            .copied()
            .take_while(|&u| u != 0)
            .collect::<Vec<u16>>();
        let decoded = String::from_utf16_lossy(&trimmed);
        let trimmed_str = decoded.trim();
        (!trimmed_str.is_empty()).then(|| trimmed_str.to_string())
    }

    pub(super) fn is_enabled() -> bool {
        read_registered_command().is_some()
    }

    pub(super) fn set_enabled(enabled: bool) -> io::Result<()> {
        let subkey = to_wide(WINDOWS_RUN_SUBKEY);
        let value = to_wide(WINDOWS_RUN_VALUE);
        if enabled {
            let exe = std::env::current_exe()?;
            let cmd = format_windows_run_command(&exe)?;
            let wide_cmd = to_wide(&cmd);
            let byte_len = u32::try_from(wide_cmd.len() * 2).map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidInput, "Autostart command too long")
            })?;
            let mut hkey: Hkey = 0;
            // SAFETY: Null-terminated UTF-16 subkey and valid stack out-pointer `hkey`.
            let open_rc = unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    subkey.as_ptr(),
                    0,
                    ptr::null(),
                    0,
                    KEY_SET_VALUE,
                    ptr::null(),
                    &mut hkey,
                    ptr::null_mut(),
                )
            };
            if open_rc != ERROR_SUCCESS || hkey == 0 {
                return Err(io::Error::from_raw_os_error(open_rc));
            }
            let _guard = RegKeyGuard(hkey);
            // SAFETY: `wide_cmd` is NUL-terminated UTF-16 with exact byte length `byte_len`.
            let set_rc = unsafe {
                RegSetValueExW(
                    hkey,
                    value.as_ptr(),
                    0,
                    REG_SZ,
                    wide_cmd.as_ptr().cast(),
                    byte_len,
                )
            };
            if set_rc != ERROR_SUCCESS {
                return Err(io::Error::from_raw_os_error(set_rc));
            }
            Ok(())
        } else {
            let mut hkey: Hkey = 0;
            // SAFETY: Null-terminated UTF-16 subkey and valid stack out-pointer `hkey`.
            let open_rc = unsafe {
                RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    subkey.as_ptr(),
                    0,
                    KEY_SET_VALUE,
                    &mut hkey,
                )
            };
            if open_rc == ERROR_FILE_NOT_FOUND {
                return Ok(());
            }
            if open_rc != ERROR_SUCCESS || hkey == 0 {
                return Err(io::Error::from_raw_os_error(open_rc));
            }
            let _guard = RegKeyGuard(hkey);
            // SAFETY: `hkey` is open with `KEY_SET_VALUE` and `value` is NUL-terminated UTF-16.
            let del_rc = unsafe { RegDeleteValueW(hkey, value.as_ptr()) };
            if del_rc == ERROR_SUCCESS || del_rc == ERROR_FILE_NOT_FOUND {
                Ok(())
            } else {
                Err(io::Error::from_raw_os_error(del_rc))
            }
        }
    }

    #[cfg(not(debug_assertions))]
    pub(super) fn refresh_if_stale() -> io::Result<()> {
        use super::{parse_windows_run_exe_path, START_HIDDEN_ARG};
        use std::path::Path;
        let Some(cmd) = read_registered_command() else {
            return Ok(());
        };
        let target_missing = parse_windows_run_exe_path(&cmd)
            .map(|p| !Path::new(p).exists())
            .unwrap_or(true);
        let lacks_hidden_flag = !cmd.contains(START_HIDDEN_ARG);
        if target_missing || lacks_hidden_flag {
            set_enabled(true)?;
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::{format_linux_desktop_entry, LINUX_DESKTOP_FILENAME};
    use std::{fs, io, path::PathBuf};

    fn entry_path() -> io::Result<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .filter(|v| !v.is_empty())
                    .map(|h| PathBuf::from(h).join(".config"))
            })
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "Neither XDG_CONFIG_HOME nor HOME is set",
                )
            })?;
        Ok(base.join("autostart").join(LINUX_DESKTOP_FILENAME))
    }

    pub(super) fn is_enabled() -> bool {
        entry_path().is_ok_and(|p| p.is_file())
    }

    pub(super) fn set_enabled(enabled: bool) -> io::Result<()> {
        let path = entry_path()?;
        if enabled {
            let exe = std::env::current_exe()?;
            let content = format_linux_desktop_entry(&exe)?;
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            let tmp = path.with_extension("desktop.tmp");
            fs::write(&tmp, content)?;
            fs::rename(&tmp, &path)?;
            Ok(())
        } else {
            match fs::remove_file(&path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
            }
        }
    }

    #[cfg(not(debug_assertions))]
    pub(super) fn refresh_if_stale() -> io::Result<()> {
        use super::START_HIDDEN_ARG;
        let Ok(path) = entry_path() else {
            return Ok(());
        };
        let Ok(body) = fs::read_to_string(&path) else {
            return Ok(());
        };
        if !body.contains(START_HIDDEN_ARG) {
            set_enabled(true)?;
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::{format_macos_launch_agent_plist, MACOS_PLIST_FILENAME};
    use std::{fs, io, path::PathBuf};

    fn entry_path() -> io::Result<PathBuf> {
        let home = std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is not set"))?;
        Ok(home
            .join("Library")
            .join("LaunchAgents")
            .join(MACOS_PLIST_FILENAME))
    }

    pub(super) fn is_enabled() -> bool {
        entry_path().is_ok_and(|p| p.is_file())
    }

    pub(super) fn set_enabled(enabled: bool) -> io::Result<()> {
        let path = entry_path()?;
        if enabled {
            let exe = std::env::current_exe()?;
            let content = format_macos_launch_agent_plist(&exe)?;
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            let tmp = path.with_extension("plist.tmp");
            fs::write(&tmp, content)?;
            fs::rename(&tmp, &path)?;
            Ok(())
        } else {
            match fs::remove_file(&path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
            }
        }
    }

    #[cfg(not(debug_assertions))]
    pub(super) fn refresh_if_stale() -> io::Result<()> {
        use super::START_HIDDEN_ARG;
        let Ok(path) = entry_path() else {
            return Ok(());
        };
        let Ok(body) = fs::read_to_string(&path) else {
            return Ok(());
        };
        if !body.contains(START_HIDDEN_ARG) {
            set_enabled(true)?;
        }
        Ok(())
    }
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
mod platform {
    use std::io;

    pub(super) fn is_enabled() -> bool {
        false
    }

    pub(super) fn set_enabled(_enabled: bool) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Autostart is not supported on this operating system",
        ))
    }

    #[cfg(not(debug_assertions))]
    pub(super) fn refresh_if_stale() -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn wants_start_hidden_matches_supported_flags() {
        assert!(!wants_start_hidden(&[]));
        assert!(!wants_start_hidden(&["--gui".into(), "--dev".into()]));
        for flag in ["--start-hidden", "--minimized", "--tray", "--background"] {
            assert!(wants_start_hidden(&["--gui".into(), flag.into()]));
        }
    }

    #[test]
    fn format_windows_run_command_quotes_strips_verbatim_and_rejects_injection() {
        let normal = PathBuf::from(r"C:\Program Files\ctdozlite\ctdozlite.exe");
        assert_eq!(
            format_windows_run_command(&normal).unwrap(),
            r#""C:\Program Files\ctdozlite\ctdozlite.exe" --start-hidden"#
        );

        let verbatim = PathBuf::from(r"\\?\C:\Users\Alice\ctdozlite.exe");
        assert_eq!(
            format_windows_run_command(&verbatim).unwrap(),
            r#""C:\Users\Alice\ctdozlite.exe" --start-hidden"#
        );

        let unc = PathBuf::from(r"\\?\UNC\server\share\ctdozlite.exe");
        assert_eq!(
            format_windows_run_command(&unc).unwrap(),
            r#""\\server\share\ctdozlite.exe" --start-hidden"#
        );

        assert!(format_windows_run_command(Path::new("")).is_err());
        assert!(format_windows_run_command(Path::new(r#"C:\bad"quote\a.exe"#)).is_err());
        assert!(format_windows_run_command(Path::new("C:\\bad\nline\\a.exe")).is_err());
        assert!(format_windows_run_command(Path::new("C:\\bad\0nul\\a.exe")).is_err());
    }

    #[test]
    fn parse_windows_run_exe_path_extracts_quoted_and_unquoted_paths() {
        assert_eq!(
            parse_windows_run_exe_path(
                r#""C:\Program Files\ctdozlite\ctdozlite.exe" --start-hidden"#
            ),
            Some(r"C:\Program Files\ctdozlite\ctdozlite.exe")
        );
        assert_eq!(
            parse_windows_run_exe_path(r"C:\ctdozlite.exe --start-hidden"),
            Some(r"C:\ctdozlite.exe")
        );
        assert_eq!(parse_windows_run_exe_path(""), None);
        assert_eq!(parse_windows_run_exe_path(r#""""#), None);
    }

    #[test]
    fn format_linux_desktop_entry_escapes_exec_and_passes_hidden_flag() {
        let path = Path::new(r#"/opt/my "app"/$bin/ctdozlite"#);
        let entry = format_linux_desktop_entry(path).unwrap();
        assert!(entry.contains("[Desktop Entry]"));
        assert!(entry.contains(r#"Exec="/opt/my \"app\"/\$bin/ctdozlite" --start-hidden"#));
        assert!(entry.contains("X-GNOME-Autostart-enabled=true"));
    }

    #[test]
    fn format_macos_launch_agent_plist_escapes_xml_and_sets_run_at_load() {
        let path = Path::new("/Applications/ctdo & <lite>.app/Contents/MacOS/ctdozlite");
        let plist = format_macos_launch_agent_plist(path).unwrap();
        assert!(plist.contains("<string>net.ctdo.ctdozlite</string>"));
        assert!(plist.contains(
            "<string>/Applications/ctdo &amp; &lt;lite&gt;.app/Contents/MacOS/ctdozlite</string>"
        ));
        assert!(plist.contains("<string>--start-hidden</string>"));
        assert!(plist.contains("<key>RunAtLoad</key>\n    <true/>"));
    }
}

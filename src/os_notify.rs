//! Fire-and-forget OS desktop banners + notification sound for chat events.
//!
//! The updater previously owned the only OS-notify path
//! (`updater::notify_os_new_update`: `osascript` / `notify-send` / PowerShell
//! `NotifyIcon`). Chat notifications reuse that exact delivery here so there is
//! a single banner backend. The `DailyNotifier` helper is intentionally NOT
//! used: its payload is a hardcoded generic string and cannot carry chat text.

#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::path::Path;

#[cfg(target_os = "windows")]
static ACTIVE_TRAY_HWND: std::sync::Mutex<usize> = std::sync::Mutex::new(0);

#[cfg(target_os = "windows")]
static PS_NOTIFY_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(target_os = "windows")]
pub(crate) fn register_windows_tray_hwnd(hwnd: usize) {
    if let Ok(mut guard) = ACTIVE_TRAY_HWND.lock() {
        *guard = hwnd;
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn unregister_windows_tray_hwnd(hwnd: usize) {
    if let Ok(mut guard) = ACTIVE_TRAY_HWND.lock() {
        if *guard == hwnd {
            *guard = 0;
        }
    }
}

#[cfg(target_os = "windows")]
fn wide_text<const N: usize>(value: &str) -> [u16; N] {
    let mut text = [0u16; N];
    let mut pos = 0usize;
    let mut scratch = [0u16; 2];
    for ch in value.chars() {
        let encoded = ch.encode_utf16(&mut scratch);
        if pos + encoded.len() >= N {
            break;
        }
        text[pos..pos + encoded.len()].copy_from_slice(encoded);
        pos += encoded.len();
    }
    text
}

/// Show a balloon tip via the active Win32 tray icon without spawning PowerShell.
#[cfg(target_os = "windows")]
pub(crate) fn show_balloon(title: &str, body: &str) -> bool {
    use windows_sys::Win32::{
        Foundation::HWND,
        UI::Shell::{
            Shell_NotifyIconW, NIF_INFO, NIIF_INFO, NIIF_NOSOUND, NIIF_RESPECT_QUIET_TIME,
            NIM_MODIFY, NOTIFYICONDATAW,
        },
    };
    let Ok(guard) = ACTIVE_TRAY_HWND.lock() else {
        return false;
    };
    let hwnd = *guard;
    if hwnd == 0 {
        return false;
    }
    let data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd as HWND,
        uID: 1,
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_INFO | NIIF_RESPECT_QUIET_TIME | NIIF_NOSOUND,
        szInfoTitle: wide_text(title),
        szInfo: wide_text(body),
        ..Default::default()
    };
    // SAFETY: `ACTIVE_TRAY_HWND` remains locked so `Tray::drop` cannot remove the icon or
    // destroy `hwnd` until `Shell_NotifyIconW` returns, and `data.cbSize` is initialized.
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) != 0 }
}

#[cfg(target_os = "windows")]
struct PsNotifySlot<'a>(&'a std::sync::atomic::AtomicBool);

#[cfg(target_os = "windows")]
impl<'a> PsNotifySlot<'a> {
    fn try_acquire(flag: &'a std::sync::atomic::AtomicBool) -> Option<Self> {
        flag.compare_exchange(
            false,
            true,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
        )
        .ok()
        .map(|_| Self(flag))
    }
}

#[cfg(target_os = "windows")]
impl Drop for PsNotifySlot<'_> {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::Release);
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn coalesce_windows_batch_i18n(
    pending: &[(String, String)],
    en: bool,
) -> (String, String) {
    let Some((first_title, first_body)) = pending.first() else {
        return (String::new(), String::new());
    };
    if pending.len() == 1 {
        return (first_title.clone(), first_body.clone());
    }
    let head_title = compact_text(first_title, 40);
    let head_body = compact_text(first_body, 140);
    let extra = pending.len() - 1;
    let suffix = if en {
        format!("(+{extra} other chats)")
    } else {
        format!("(+{extra} hội thoại khác)")
    };
    let summary = match (head_title.is_empty(), head_body.is_empty()) {
        (false, false) => format!("{head_title}: {head_body} {suffix}"),
        (false, true) => format!("{head_title} {suffix}"),
        (true, false) => format!("{head_body} {suffix}"),
        (true, true) => {
            if en {
                format!("{} chats have new messages", pending.len())
            } else {
                format!("Có {} hội thoại có tin nhắn mới", pending.len())
            }
        }
    };
    ("ctdozlite".to_string(), summary)
}

#[cfg(target_os = "windows")]
fn coalesce_windows_batch(banners: &[(String, String)]) -> (String, String) {
    coalesce_windows_batch_i18n(banners, crate::i18n::is_english())
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
fn batch_overflow_summary_i18n(extra: usize, en: bool) -> String {
    if en {
        format!("… and {extra} other chats have new messages")
    } else {
        format!("… và {extra} hội thoại khác có tin nhắn mới")
    }
}

/// Collapse whitespace/newlines and truncate to `max_chars` characters
/// (char boundary safe). Appends "…" when truncated.
pub(crate) fn compact_text(raw: &str, max_chars: usize) -> String {
    let collapsed = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string();
    if collapsed.chars().count() <= max_chars {
        return collapsed;
    }
    let mut out: String = collapsed.chars().take(max_chars).collect();
    out.push('…');
    out
}

/// Escape for embedding inside a double-quoted AppleScript string literal.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn escape_osascript(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

#[allow(unused_variables)]
fn dispatch(title: &str, body: &str, linux_icon: &str, mac_sound: Option<&str>) {
    let title = compact_text(title, 80);
    let body = compact_text(body, 240);
    if title.is_empty() && body.is_empty() {
        return;
    }

    #[cfg(target_os = "macos")]
    {
        let script = match mac_sound {
            Some(sound) => format!(
                "display notification \"{}\" with title \"{}\" sound name \"{sound}\"",
                escape_osascript(&body),
                escape_osascript(&title),
            ),
            None => format!(
                "display notification \"{}\" with title \"{}\"",
                escape_osascript(&body),
                escape_osascript(&title),
            ),
        };
        let _ = std::process::Command::new("osascript")
            .args(["-e", &script])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }

    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("notify-send")
            .args(["-a", "ctdozlite", "-i", linux_icon, "--", &title, &body])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        if show_balloon(&title, &body) {
            return;
        }
        let Some(slot) = PsNotifySlot::try_acquire(&PS_NOTIFY_ACTIVE) else {
            return;
        };
        // Pass notification text as data (environment), never as PowerShell code:
        // even doubled `''` escaping is fragile against smart-quote/encoding
        // edge cases (`’; Start-Process calc; ’x`). The script below contains
        // no interpolated text; it reads the literal values from the environment.
        let ps_script =
            "Add-Type -AssemblyName System.Windows.Forms; \
             $n = New-Object System.Windows.Forms.NotifyIcon; \
             $n.Icon = [System.Drawing.SystemIcons]::Information; \
             $n.BalloonTipTitle = $env:CTDOZLITE_NOTIFY_TITLE; \
             $n.BalloonTipText = $env:CTDOZLITE_NOTIFY_BODY; \
             $n.Visible = $true; \
             $n.ShowBalloonTip(6000); \
             Start-Sleep -Seconds 6; \
             $n.Dispose();";
        if let Ok(mut child) = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                ps_script,
            ])
            .env("CTDOZLITE_NOTIFY_TITLE", &title)
            .env("CTDOZLITE_NOTIFY_BODY", &body)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            let _ = std::thread::Builder::new()
                .name("os-notify-wait".into())
                .spawn(move || {
                    let _slot = slot;
                    let _ = child.wait();
                });
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = (title, body, linux_icon, mac_sound);
    }
}

/// Post a generic chat OS banner (no bundled sound; sound goes through
/// [`play_notification_sound`] so the settings toggle stays authoritative).
pub fn notify(title: &str, body: &str) {
    dispatch(title, body, "dialog-information", None);
}

/// Post the updater banner, preserving its historical `Glass` sound on macOS.
pub fn notify_update(title: &str, body: &str) {
    dispatch(title, body, "software-update-available", Some("Glass"));
}

/// Post one banner per new-message thread (at most 3), plus a summary banner
/// when more threads have unread mail. No-op on an empty slice.
pub fn notify_chat_batch(banners: &[(String, String)]) {
    if banners.is_empty() {
        return;
    }
    #[cfg(target_os = "windows")]
    {
        let (title, body) = coalesce_windows_batch(banners);
        notify(&title, &body);
    }
    #[cfg(not(target_os = "windows"))]
    {
        for (title, body) in banners.iter().take(3) {
            notify(title, body);
        }
        if banners.len() > 3 {
            let summary =
                batch_overflow_summary_i18n(banners.len() - 3, crate::i18n::is_english());
            notify("ctdozlite", &summary);
        }
    }
}

/// Banner body for a reaction on one of my own messages.
/// `reactor` is the display name (or uid fallback), `emoji` the reaction glyph
/// (empty for legacy payloads → generic "cảm xúc"), `snippet` the reacted-to
/// message text (may be empty).
pub(crate) fn reaction_banner_body(reactor: &str, emoji: &str, snippet: &str) -> String {
    reaction_banner_body_i18n(reactor, emoji, snippet, crate::i18n::is_english())
}

pub(crate) fn reaction_banner_body_i18n(
    reactor: &str,
    emoji: &str,
    snippet: &str,
    en: bool,
) -> String {
    let reactor = reactor.trim();
    let what = {
        let e = emoji.trim();
        if e.is_empty() {
            crate::i18n::tr_flag(en, "cảm xúc", "a reaction").to_string()
        } else {
            e.to_string()
        }
    };
    let mut body = if en {
        format!("{reactor} reacted {what} to your message")
    } else {
        format!("{reactor} đã thả {what} vào tin nhắn của bạn")
    };
    let snippet = compact_text(snippet, 120);
    if !snippet.is_empty() {
        body.push_str(&format!(": {snippet}"));
    }
    body
}

/// Play the notification sound once, fire-and-forget. Only call when both
/// `enable_notifications` and `play_notification_sound` are on.
pub fn play_notification_sound() {
    #[cfg(target_os = "macos")]
    {
        for candidate in [
            "/System/Library/Sounds/Glass.aiff",
            "/System/Library/Sounds/Ping.aiff",
        ] {
            if Path::new(candidate).exists() {
                let _ = std::process::Command::new("afplay")
                    .arg(candidate)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn();
                break;
            }
        }
    }

    #[cfg(target_os = "linux")]
    {
        let mut played = false;
        let ogg = "/usr/share/sounds/freedesktop/stereo/message.oga";
        if Path::new(ogg).exists() {
            played = std::process::Command::new("paplay")
                .arg(ogg)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .is_ok();
        }
        if !played {
            let _ = std::process::Command::new("canberra-gtk-play")
                .args(["-i", "message"])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
        }
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                "[System.Media.SystemSounds]::Asterisk.Play();",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "windows")]
    use std::sync::atomic::AtomicBool;

    #[test]
    #[cfg(target_os = "windows")]
    fn show_balloon_returns_false_without_registered_tray() {
        assert!(!show_balloon("ctdozlite", "hello"));
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn ps_notify_slot_allows_only_one_concurrent_holder() {
        let flag = AtomicBool::new(false);
        let first = PsNotifySlot::try_acquire(&flag);
        assert!(first.is_some());
        assert!(PsNotifySlot::try_acquire(&flag).is_none());
        drop(first);
        assert!(PsNotifySlot::try_acquire(&flag).is_some());
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn coalesce_windows_batch_merges_multiple_threads() {
        let single = [("Alice".to_string(), "hi".to_string())];
        assert_eq!(
            coalesce_windows_batch(&single),
            ("Alice".to_string(), "hi".to_string())
        );

        let multi = [
            ("Alice".to_string(), "hi there".to_string()),
            ("Bob".to_string(), "ping".to_string()),
            ("Carol".to_string(), "yo".to_string()),
        ];
        assert_eq!(
            coalesce_windows_batch(&multi),
            (
                "ctdozlite".to_string(),
                "Alice: hi there (+2 hội thoại khác)".to_string()
            )
        );
    }

    #[test]
    fn coalesce_windows_batch_i18n_supports_english_and_vietnamese() {
        let multi = [
            ("Alice".to_string(), "hi there".to_string()),
            ("Bob".to_string(), "ping".to_string()),
            ("Carol".to_string(), "yo".to_string()),
        ];
        assert_eq!(
            coalesce_windows_batch_i18n(&multi, true),
            (
                "ctdozlite".to_string(),
                "Alice: hi there (+2 other chats)".to_string()
            )
        );
        assert_eq!(
            coalesce_windows_batch_i18n(&multi, false),
            (
                "ctdozlite".to_string(),
                "Alice: hi there (+2 hội thoại khác)".to_string()
            )
        );

        let blank_head = [
            (String::new(), String::new()),
            ("Bob".to_string(), "ping".to_string()),
        ];
        assert_eq!(
            coalesce_windows_batch_i18n(&blank_head, true),
            (
                "ctdozlite".to_string(),
                "2 chats have new messages".to_string()
            )
        );
        assert_eq!(
            coalesce_windows_batch_i18n(&blank_head, false),
            (
                "ctdozlite".to_string(),
                "Có 2 hội thoại có tin nhắn mới".to_string()
            )
        );

        assert_eq!(
            batch_overflow_summary_i18n(4, true),
            "… and 4 other chats have new messages"
        );
        assert_eq!(
            batch_overflow_summary_i18n(4, false),
            "… và 4 hội thoại khác có tin nhắn mới"
        );
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn wide_text_terminates_without_splitting_surrogate_pairs() {
        assert_eq!(wide_text::<3>("a😀"), [b'a' as u16, 0, 0]);
        assert_eq!(wide_text::<4>("a😀"), [b'a' as u16, 0xD83D, 0xDE00, 0]);
    }
}

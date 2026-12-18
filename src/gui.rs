//! Complete native desktop GUI powered by `eframe` and `egui`.
//!
//! Designed with the UI/UX Pro Max Minimalism & Swiss Style system:
//! - Zero-idle-CPU reactive architecture (event-driven repaint, zero per-frame Thread cloning)
//! - Custom vector icons rendered via `egui::Painter` (zero texture/SVG bloat)
//! - High-contrast Light & Dark semantic color tokens (`#0068FF` / `#2563EB` primary, `#059669` online accent)
//! - Filterable conversation sidebar (`Tất cả`, `Cá nhân`, `Nhóm`), avatar badges, and grouped chat bubbles
//! - Built-in Zalo Sticker rendering & picker (`[Nhãn dán]`)

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

use eframe::egui::{
    self, Align, Color32, CursorIcon, FontId, Id, Key, Layout, Margin, Pos2, Rect, RichText,
    Rounding, Sense, Stroke, TextureHandle, TextureOptions, Vec2,
};

use crate::chat::{ChatMessage, Thread};
use crate::logger::{self, FindingLevel, LogEntry, ScanFinding};
use crate::qr::QrLogin;
use crate::session::Session;

mod app_lock_ui;
pub(crate) mod attachments;
pub mod compose_state;
pub mod layout;
mod color_emoji;
pub(crate) mod messages;
pub use messages::{compute_video_thumb_size, photo_display_size};
mod modals;
mod call_overlay;
mod media_viewers;
mod social_pages;
mod poll_card;
mod reactions_dialog;
mod stickers;
pub mod theme;
#[cfg(target_os = "linux")]
mod tray;
pub(crate) mod updater_worker;
#[cfg(windows)]
mod windows_tray;
pub(crate) mod worker;
pub(crate) mod workspace;

pub use messages::{
    cover_uv_for, image_file_preview_size, media_source_size,
    normalize_external_http_url, parse_inline_md_runs, parse_inline_md_runs_for_message,
    photo_open_target, validate_local_media_file, InlineMdRun,
};
use messages::*;
use poll_card::*;
use stickers::*;
use theme::*;
pub use theme::{emoji_to_tex_key, load_app_icon, lucide, REACTION_LIST};
pub use worker::{
    downscale_decoded_for_key, target_decode_max_dim, upscale_small_image_crisp, WorkerCmd,
};
#[cfg(windows)]
pub use worker::{
    flush_app_settings_with, save_app_settings_with, start_settings_writer_with,
    write_app_settings, SettingsRequest,
};
use worker::*;

fn merge_sent_message(thread: &mut Thread, message: ChatMessage) {
    crate::chat::merge_sent_message(thread, message);
}

#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct WinRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl WinRect {
    #[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
    fn width(self) -> i32 {
        self.right.saturating_sub(self.left)
    }

    #[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
    fn height(self) -> i32 {
        self.bottom.saturating_sub(self.top)
    }
}

#[cfg(target_os = "windows")]
#[derive(Clone, Copy, Debug)]
struct WinResizeDrag {
    dir: egui::ResizeDirection,
    start_cursor_x: i32,
    start_cursor_y: i32,
    start_rect: WinRect,
    last_rect: WinRect,
}

/// Computes the target Win32 window rectangle during an 8-direction border drag,
/// clamping width and height to `(min_w, min_h)` without flipping opposite edges.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
fn compute_resized_rect(
    start: WinRect,
    dir: egui::ResizeDirection,
    dx: i32,
    dy: i32,
    min_w: i32,
    min_h: i32,
) -> WinRect {
    let min_w = min_w.max(1);
    let min_h = min_h.max(1);
    let mut r = start;

    match dir {
        egui::ResizeDirection::West
        | egui::ResizeDirection::NorthWest
        | egui::ResizeDirection::SouthWest => {
            let max_left = r.right.saturating_sub(min_w);
            r.left = start.left.saturating_add(dx).min(max_left);
        }
        egui::ResizeDirection::East
        | egui::ResizeDirection::NorthEast
        | egui::ResizeDirection::SouthEast => {
            let min_right = r.left.saturating_add(min_w);
            r.right = start.right.saturating_add(dx).max(min_right);
        }
        egui::ResizeDirection::North | egui::ResizeDirection::South => {}
    }

    match dir {
        egui::ResizeDirection::North
        | egui::ResizeDirection::NorthWest
        | egui::ResizeDirection::NorthEast => {
            let max_top = r.bottom.saturating_sub(min_h);
            r.top = start.top.saturating_add(dy).min(max_top);
        }
        egui::ResizeDirection::South
        | egui::ResizeDirection::SouthWest
        | egui::ResizeDirection::SouthEast => {
            let min_bottom = r.top.saturating_add(min_h);
            r.bottom = start.bottom.saturating_add(dy).max(min_bottom);
        }
        egui::ResizeDirection::West | egui::ResizeDirection::East => {}
    }

    r
}

#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
#[inline]
fn is_valid_wgl_proc_addr(addr: usize) -> bool {
    !matches!(addr, 0 | 1 | 2 | 3 | usize::MAX)
}

/// Deferred post-notification Windows recovery state so focus restoration and WGL swap-interval
/// refresh execute strictly after a secondary popup viewport has been destroyed or a parked tray
/// window has finished its `WM_SIZE` restoration.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum WinPostNotifyAction {
    #[default]
    None,
    RefreshWglOnly(u8),
    ActivateAndRefresh(u8),
}

#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WinPostNotifyStep {
    Idle,
    WaitFrame { unminimize_now: bool },
    RefreshWglOnly,
    ActivateAndRefresh,
}

impl WinPostNotifyAction {
    #[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
    pub(super) fn schedule(&mut self, activate: bool) {
        if activate || matches!(self, Self::ActivateAndRefresh(_)) {
            *self = Self::ActivateAndRefresh(2);
        } else {
            *self = Self::RefreshWglOnly(2);
        }
    }

    #[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
    pub(super) fn step(&mut self) -> WinPostNotifyStep {
        match *self {
            Self::None => WinPostNotifyStep::Idle,
            Self::RefreshWglOnly(n) if n > 1 => {
                *self = Self::RefreshWglOnly(n - 1);
                WinPostNotifyStep::WaitFrame {
                    unminimize_now: false,
                }
            }
            Self::RefreshWglOnly(_) => {
                *self = Self::None;
                WinPostNotifyStep::RefreshWglOnly
            }
            Self::ActivateAndRefresh(n) if n > 1 => {
                *self = Self::ActivateAndRefresh(n - 1);
                WinPostNotifyStep::WaitFrame {
                    unminimize_now: true,
                }
            }
            Self::ActivateAndRefresh(_) => {
                *self = Self::None;
                WinPostNotifyStep::ActivateAndRefresh
            }
        }
    }
}

#[cfg(target_os = "windows")]
mod win32_frameless {
    use super::{is_valid_wgl_proc_addr, WinRect};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex, OnceLock,
    };

    const GWL_STYLE: i32 = -16;
    const GWL_EXSTYLE: i32 = -20;
    const GWLP_WNDPROC: i32 = -4;

    const WM_STYLECHANGING: u32 = 0x007C;
    const WM_NCDESTROY: u32 = 0x0082;

    // winit 0.30 keeps WS_CAPTION | WS_THICKFRAME and WS_EX_WINDOWEDGE even for undecorated
    // windows. Intel/hybrid WGL drivers use AdjustWindowRectEx on those bits and shift rendering,
    /// leaving an unrendered black border on the top/left edges.
    const WS_BORDER: u32 = 0x0080_0000;
    const WS_DLGFRAME: u32 = 0x0040_0000;
    const WS_CAPTION: u32 = WS_BORDER | WS_DLGFRAME;
    const WS_THICKFRAME: u32 = 0x0004_0000;
    const STRIP_STYLE_MASK: u32 = WS_CAPTION | WS_THICKFRAME;

    const WS_EX_DLGMODALFRAME: u32 = 0x0000_0001;
    const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
    const WS_EX_WINDOWEDGE: u32 = 0x0000_0100;
    const WS_EX_CLIENTEDGE: u32 = 0x0000_0200;
    const WS_EX_APPWINDOW: u32 = 0x0004_0000;
    const STRIP_EX_STYLE_MASK: u32 = WS_EX_DLGMODALFRAME | WS_EX_WINDOWEDGE | WS_EX_CLIENTEDGE;
    const DWMWA_CLOAK: u32 = 13;

    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_FRAMECHANGED: u32 = 0x0020;
    const SWP_SHOWWINDOW: u32 = 0x0040;
    const SWP_NOCOPYBITS: u32 = 0x0100;
    const HWND_TOP: usize = 0;
    const SW_SHOW: i32 = 5;
    const SW_RESTORE: i32 = 9;
    const RDW_INVALIDATE: u32 = 0x0001;
    const RDW_ALLCHILDREN: u32 = 0x0080;
    const RDW_FRAME: u32 = 0x0400;

    const GW_OWNER: u32 = 4;
    const MONITOR_DEFAULTTONEAREST: u32 = 2;
    const SPI_GETWORKAREA: u32 = 0x0030;

    static ORIG_WNDPROCS: OnceLock<Mutex<Vec<(usize, usize)>>> = OnceLock::new();
    static STARTUP_STEALTH_HWND: AtomicUsize = AtomicUsize::new(0);

    #[repr(C)]
    struct StyleStruct {
        style_old: u32,
        style_new: u32,
    }

    #[repr(C)]
    struct RawPoint {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct MonitorInfo {
        cb_size: u32,
        rc_monitor: WinRect,
        rc_work: WinRect,
        dw_flags: u32,
    }

    struct EnumSearchState {
        visible_match: usize,
        any_match: usize,
    }

    struct EnumTitleState<'a> {
        target_title: &'a str,
        matched: usize,
    }

    #[link(name = "opengl32")]
    extern "system" {
        fn wglGetCurrentDC() -> usize;
        fn wglGetCurrentContext() -> usize;
        fn wglGetProcAddress(lpsz_proc: *const u8) -> usize;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: usize,
            dw_attribute: u32,
            pv_attribute: *const u32,
            cb_attribute: u32,
        ) -> i32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateRectRgn(x1: i32, y1: i32, x2: i32, y2: i32) -> usize;
        fn DeleteObject(ho: usize) -> i32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn SetWindowRgn(hwnd: usize, hrgn: usize, b_redraw: i32) -> i32;
        fn WindowFromDC(hdc: usize) -> usize;
        fn GetActiveWindow() -> usize;
        fn EnumThreadWindows(
            dw_thread_id: u32,
            lpfn: unsafe extern "system" fn(usize, isize) -> i32,
            l_param: isize,
        ) -> i32;
        fn GetWindow(hwnd: usize, u_cmd: u32) -> usize;
        fn GetWindowTextW(hwnd: usize, lp_string: *mut u16, n_max_count: i32) -> i32;
        fn IsWindow(hwnd: usize) -> i32;
        fn IsWindowVisible(hwnd: usize) -> i32;
        fn IsIconic(hwnd: usize) -> i32;
        fn ShowWindow(hwnd: usize, n_cmd_show: i32) -> i32;
        fn GetForegroundWindow() -> usize;
        fn SetForegroundWindow(hwnd: usize) -> i32;
        fn BringWindowToTop(hwnd: usize) -> i32;
        fn SetActiveWindow(hwnd: usize) -> usize;
        fn SetFocus(hwnd: usize) -> usize;
        fn GetWindowThreadProcessId(hwnd: usize, lpdw_process_id: *mut u32) -> u32;
        fn AttachThreadInput(id_attach: u32, id_attach_to: u32, f_attach: i32) -> i32;
        fn RedrawWindow(
            hwnd: usize,
            lprc_update: *const WinRect,
            hrgn_update: usize,
            flags: u32,
        ) -> i32;
        fn GetWindowLongW(hwnd: usize, n_index: i32) -> i32;
        fn SetWindowLongW(hwnd: usize, n_index: i32, dw_new_long: i32) -> i32;
        #[cfg(target_pointer_width = "64")]
        fn SetWindowLongPtrW(hwnd: usize, n_index: i32, dw_new_long: isize) -> isize;
        fn CallWindowProcW(
            lp_prev_wnd_func: usize,
            hwnd: usize,
            msg: u32,
            w_param: usize,
            l_param: isize,
        ) -> isize;
        fn SetWindowPos(
            hwnd: usize,
            hwnd_insert_after: usize,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            u_flags: u32,
        ) -> i32;
        fn GetWindowRect(hwnd: usize, lp_rect: *mut WinRect) -> i32;
        fn GetCursorPos(lp_point: *mut RawPoint) -> i32;
        fn MonitorFromWindow(hwnd: usize, dw_flags: u32) -> usize;
        fn GetMonitorInfoW(h_monitor: usize, lpmi: *mut MonitorInfo) -> i32;
        fn SystemParametersInfoW(
            ui_action: u32,
            ui_param: u32,
            pv_param: *mut WinRect,
            f_win_ini: u32,
        ) -> i32;
    }

    #[inline]
    fn strip_style_bits(style: u32) -> u32 {
        style & !STRIP_STYLE_MASK
    }

    #[inline]
    fn strip_ex_style_bits(ex_style: u32) -> u32 {
        ex_style & !STRIP_EX_STYLE_MASK
    }

    unsafe fn set_window_long_ptr(hwnd: usize, index: i32, new_val: isize) -> isize {
        #[cfg(target_pointer_width = "64")]
        // SAFETY: Caller passes a valid Win32 `HWND` and pointer-sized index/value on 64-bit Windows.
        unsafe {
            SetWindowLongPtrW(hwnd, index, new_val)
        }
        #[cfg(not(target_pointer_width = "64"))]
        // SAFETY: On 32-bit Windows `SetWindowLongW` accepts pointer-width values.
        unsafe {
            SetWindowLongW(hwnd, index, new_val as i32) as isize
        }
    }

    fn wndproc_map() -> &'static Mutex<Vec<(usize, usize)>> {
        ORIG_WNDPROCS.get_or_init(|| Mutex::new(Vec::new()))
    }

    fn lookup_orig_wndproc(hwnd: usize) -> usize {
        let guard = wndproc_map().lock().unwrap_or_else(|e| e.into_inner());
        guard
            .iter()
            .find(|&&(h, _)| h == hwnd)
            .map_or(0, |&(_, proc_ptr)| proc_ptr)
    }

    fn store_orig_wndproc(hwnd: usize, orig: usize) {
        let mut guard = wndproc_map().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.iter_mut().find(|entry| entry.0 == hwnd) {
            entry.1 = orig;
        } else {
            guard.push((hwnd, orig));
        }
    }

    fn remove_orig_wndproc(hwnd: usize) -> usize {
        let mut guard = wndproc_map().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(idx) = guard.iter().position(|&(h, _)| h == hwnd) {
            guard.swap_remove(idx).1
        } else {
            0
        }
    }

    /// Intercepts `WM_STYLECHANGING` synchronously before Win32 commits `SetWindowLongW` changes,
    /// preventing `winit` (`set_visible`, maximize/restore, DPI updates) from re-enabling borders.
    unsafe extern "system" fn frameless_subclass_wndproc(
        hwnd: usize,
        msg: u32,
        w_param: usize,
        l_param: isize,
    ) -> isize {
        if msg == WM_STYLECHANGING && l_param != 0 {
            // Win32 places `GWL_STYLE` (-16) / `GWL_EXSTYLE` (-20) in the low 32 bits of `w_param`.
            let style_kind = w_param as i32;
            // SAFETY: For `WM_STYLECHANGING` with non-null `l_param`, Win32 guarantees `l_param`
            // points to a live mutable `STYLESTRUCT` for the duration of the message.
            let style_struct = unsafe { &mut *(l_param as *mut StyleStruct) };
            if style_kind == GWL_STYLE {
                style_struct.style_new = strip_style_bits(style_struct.style_new);
            } else if style_kind == GWL_EXSTYLE {
                let mut next = strip_ex_style_bits(style_struct.style_new);
                if STARTUP_STEALTH_HWND.load(Ordering::Acquire) == hwnd {
                    next = (next | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW;
                }
                style_struct.style_new = next;
            }
        }

        let orig = if msg == WM_NCDESTROY {
            let _ = STARTUP_STEALTH_HWND.compare_exchange(
                hwnd,
                0,
                Ordering::AcqRel,
                Ordering::Relaxed,
            );
            let removed = remove_orig_wndproc(hwnd);
            if removed != 0 {
                // SAFETY: Restoring original `WndProc` on `WM_NCDESTROY` detaches subclass cleanly.
                let _ = unsafe { set_window_long_ptr(hwnd, GWLP_WNDPROC, removed as isize) };
            }
            removed
        } else {
            lookup_orig_wndproc(hwnd)
        };

        if orig != 0 {
            // SAFETY: `orig` is the valid previous `WndProc` saved when this subclass was installed.
            unsafe { CallWindowProcW(orig, hwnd, msg, w_param, l_param) }
        } else {
            0
        }
    }

    unsafe extern "system" fn enum_thread_window_cb(hwnd: usize, l_param: isize) -> i32 {
        // SAFETY: `l_param` points to stack-allocated `EnumSearchState` owned by `find_window_hwnd`.
        let state = unsafe { &mut *(l_param as *mut EnumSearchState) };
        // SAFETY: Win32 passes a valid thread `HWND` into `EnumThreadWindows` callback.
        let is_top_level = unsafe { GetWindow(hwnd, GW_OWNER) } == 0;
        if !is_top_level {
            return 1;
        }
        let Some(rect) = get_window_rect(hwnd) else {
            return 1;
        };
        // Skip winit/IME helper windows and the 380x156 corner popup so only the main window matches.
        if rect.width() < 400 || rect.height() < 300 {
            return 1;
        }
        // SAFETY: `hwnd` was enumerated by Win32 and verified non-null above.
        if unsafe { IsWindowVisible(hwnd) } != 0 {
            state.visible_match = hwnd;
            return 0;
        }
        if state.any_match == 0 {
            state.any_match = hwnd;
        }
        1
    }

    unsafe extern "system" fn enum_title_window_cb(hwnd: usize, l_param: isize) -> i32 {
        // SAFETY: `l_param` points to stack-allocated `EnumTitleState` owned by caller.
        let state = unsafe { &mut *(l_param as *mut EnumTitleState<'_>) };
        let mut buf = [0u16; 128];
        // SAFETY: `hwnd` comes from `EnumThreadWindows` and `buf` is a 128-unit stack buffer.
        let len = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if len > 0 {
            let title = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
            if title == state.target_title {
                state.matched = hwnd;
                return 0;
            }
        }
        1
    }

    fn find_thread_window_by_title(title: &str) -> usize {
        let mut state = EnumTitleState {
            target_title: title,
            matched: 0,
        };
        // SAFETY: `state` outlives the synchronous `EnumThreadWindows` call on this thread.
        unsafe {
            let tid = GetCurrentThreadId();
            let _ = EnumThreadWindows(
                tid,
                enum_title_window_cb,
                (&mut state as *mut EnumTitleState<'_>) as isize,
            );
        }
        state.matched
    }

    pub(super) fn is_valid_window(hwnd: usize) -> bool {
        if hwnd == 0 {
            return false;
        }
        // SAFETY: `IsWindow` safely validates arbitrary handle integers without dereferencing.
        unsafe { IsWindow(hwnd) != 0 }
    }

    pub(super) fn find_window_hwnd() -> usize {
        // SAFETY: `wglGetCurrentDC` and `WindowFromDC` operate on thread-local GL state.
        let dc_hwnd = unsafe {
            let hdc = wglGetCurrentDC();
            if hdc == 0 {
                0
            } else {
                WindowFromDC(hdc)
            }
        };
        if dc_hwnd != 0
            && get_window_rect(dc_hwnd).is_some_and(|r| r.width() >= 400 && r.height() >= 300)
        {
            return dc_hwnd;
        }

        // Prefer exact main window title lookup before falling back to active/size heuristics.
        let by_title = find_thread_window_by_title("ctdozlite");
        if by_title != 0 {
            return by_title;
        }

        // SAFETY: `GetActiveWindow` returns the calling thread's active window or zero.
        let active = unsafe { GetActiveWindow() };
        if active != 0 {
            // SAFETY: `active` is non-zero and owned by the calling thread.
            let is_top_level = unsafe { GetWindow(active, GW_OWNER) } == 0;
            if is_top_level
                && get_window_rect(active).is_some_and(|r| r.width() >= 400 && r.height() >= 300)
            {
                return active;
            }
        }

        let mut state = EnumSearchState {
            visible_match: 0,
            any_match: 0,
        };
        // SAFETY: `state` outlives the synchronous `EnumThreadWindows` call on this thread.
        unsafe {
            let tid = GetCurrentThreadId();
            let _ = EnumThreadWindows(
                tid,
                enum_thread_window_cb,
                (&mut state as *mut EnumSearchState) as isize,
            );
        }
        if state.visible_match != 0 {
            state.visible_match
        } else {
            state.any_match
        }
    }

    /// Strips any pre-existing caption/thickframe bits and issues `SWP_FRAMECHANGED` so Win32 and
    /// WGL immediately reset the drawable origin to `(0, 0)`.
    pub(super) fn sync_frameless_style(hwnd: usize) -> bool {
        if !is_valid_window(hwnd) {
            return false;
        }
        // SAFETY: `hwnd` was just verified by `IsWindow` on the GUI thread.
        unsafe {
            let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if (style & STRIP_STYLE_MASK) == 0 && (ex_style & STRIP_EX_STYLE_MASK) == 0 {
                return false;
            }
            let new_style = strip_style_bits(style) as i32;
            let new_ex_style = strip_ex_style_bits(ex_style) as i32;
            let _ = SetWindowLongW(hwnd, GWL_STYLE, new_style);
            let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, new_ex_style);
            let _ = SetWindowPos(
                hwnd,
                0,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
            true
        }
    }

    /// Attaches the `WM_STYLECHANGING` filter once per `HWND` and strips initial border bits.
    /// Returns `(newly_subclassed, style_changed)`.
    pub(super) fn install_frameless_subclass(hwnd: usize) -> (bool, bool) {
        if !is_valid_window(hwnd) {
            return (false, false);
        }
        let mut newly_subclassed = false;
        if lookup_orig_wndproc(hwnd) == 0 {
            let sub_ptr = frameless_subclass_wndproc as *const () as usize;
            // SAFETY: `hwnd` is a valid Win32 window created on this GUI thread.
            let prev =
                unsafe { set_window_long_ptr(hwnd, GWLP_WNDPROC, sub_ptr as isize) } as usize;
            if prev != 0 && prev != sub_ptr {
                store_orig_wndproc(hwnd, prev);
                newly_subclassed = true;
            }
        }
        let style_changed = sync_frameless_style(hwnd);
        (newly_subclassed, style_changed)
    }

    /// Toggles DWM cloaking on `hwnd` so silent startup never composites a visible frame.
    pub(super) fn set_window_cloaked(hwnd: usize, cloaked: bool) {
        if !is_valid_window(hwnd) {
            return;
        }
        let flag: u32 = u32::from(cloaked);
        // SAFETY: `hwnd` was verified by `IsWindow` and `flag` is a valid stack DWORD.
        let _ = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_CLOAK,
                &flag,
                std::mem::size_of::<u32>() as u32,
            )
        };
    }

    /// Cloaks `hwnd`, clips it to an empty region, and holds `WS_EX_TOOLWINDOW` across `eframe`'s
    /// first-frame `set_visible(true)` so launching with `--start-hidden` shows zero window or taskbar flash.
    pub(super) fn begin_startup_stealth(hwnd: usize) -> Option<isize> {
        if !is_valid_window(hwnd) {
            return None;
        }
        // SAFETY: `hwnd` was verified by `IsWindow` on the GUI thread.
        unsafe {
            let orig_ex = (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32) & !WS_EX_TOOLWINDOW;
            STARTUP_STEALTH_HWND.store(hwnd, Ordering::Release);
            set_window_cloaked(hwnd, true);
            let empty_rgn = CreateRectRgn(0, 0, 0, 0);
            if empty_rgn != 0 && SetWindowRgn(hwnd, empty_rgn, 0) == 0 {
                let _ = DeleteObject(empty_rgn);
            }
            let hidden_ex = (orig_ex | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW;
            let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, hidden_ex as i32);
            Some(orig_ex as isize)
        }
    }

    /// Releases the `WM_STYLECHANGING` tool-window override for `hwnd` once tray parking takes over.
    pub(super) fn clear_startup_stealth_guard(hwnd: usize) {
        let _ =
            STARTUP_STEALTH_HWND.compare_exchange(hwnd, 0, Ordering::AcqRel, Ordering::Relaxed);
    }

    /// Re-arms the `WM_STYLECHANGING` tool-window override while waiting to retry tray registration.
    pub(super) fn rearm_startup_stealth_guard(hwnd: usize) {
        if is_valid_window(hwnd) {
            STARTUP_STEALTH_HWND.store(hwnd, Ordering::Release);
        }
    }

    /// Tears down the silent-startup cloak, region clip, and tool-window style override on `hwnd`.
    pub(super) fn abort_startup_stealth(hwnd: usize, orig_ex_style: Option<isize>) {
        clear_startup_stealth_guard(hwnd);
        if !is_valid_window(hwnd) {
            return;
        }
        // SAFETY: `hwnd` was verified by `IsWindow` on the GUI thread.
        unsafe {
            let _ = SetWindowRgn(hwnd, 0, 1);
            if let Some(ex) = orig_ex_style {
                let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, ex as i32);
            }
            set_window_cloaked(hwnd, false);
            let _ = SetWindowPos(
                hwnd,
                0,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }

    /// Protects secondary frameless viewports (such as the corner notification popup) identified by
    /// their exact title on the GUI thread, returning `None` until the HWND exists or `Some(changed)`
    /// once subclassed/synced.
    pub(super) fn sync_frameless_window_by_title(title: &str, rounded_corners: bool) -> Option<bool> {
        let matched = find_thread_window_by_title(title);
        if matched == 0 {
            return None;
        }
        let (newly_subclassed, style_changed) = install_frameless_subclass(matched);
        if rounded_corners && (newly_subclassed || style_changed) {
            /// Enable hardware-clipped rounded corners on Windows 11; Windows 10 ignores safely.
            const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
            const DWMWCP_ROUND: u32 = 2;
            let pref = DWMWCP_ROUND;
            // SAFETY: `matched` is a valid HWND and `pref` is a stack 4-byte DWORD.
            let _ = unsafe {
                DwmSetWindowAttribute(
                    matched,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    &pref,
                    std::mem::size_of::<u32>() as u32,
                )
            };
        }
        Some(newly_subclassed || style_changed)
    }

    /// Restores and foregrounds `hwnd` cleanly without injecting synthetic Alt keystrokes,
    /// flushing cached Win32/DWM frame state so GPU drivers resume full refresh cadence.
    pub(super) fn restore_and_focus_window(hwnd: usize) -> bool {
        if !is_valid_window(hwnd) {
            return false;
        }
        // SAFETY: `hwnd` was verified via `IsWindow` on the owning GUI thread.
        unsafe {
            if IsIconic(hwnd) != 0 {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            } else if IsWindowVisible(hwnd) == 0 {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
            let _ = SetWindowPos(
                hwnd,
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
            );
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
            if GetForegroundWindow() != hwnd {
                let fg = GetForegroundWindow();
                let cur_tid = GetCurrentThreadId();
                let fg_tid = if fg != 0 {
                    GetWindowThreadProcessId(fg, std::ptr::null_mut())
                } else {
                    0
                };
                if fg_tid != 0 && fg_tid != cur_tid {
                    let attached = AttachThreadInput(fg_tid, cur_tid, 1) != 0;
                    let _ = BringWindowToTop(hwnd);
                    let _ = SetForegroundWindow(hwnd);
                    let _ = SetActiveWindow(hwnd);
                    let _ = SetFocus(hwnd);
                    if attached {
                        let _ = AttachThreadInput(fg_tid, cur_tid, 0);
                    }
                }
            }
            let _ = RedrawWindow(
                hwnd,
                std::ptr::null(),
                0,
                RDW_INVALIDATE | RDW_FRAME | RDW_ALLCHILDREN,
            );
            GetForegroundWindow() == hwnd
        }
    }

    /// Re-synchronizes `wglSwapIntervalEXT(1)` on `hwnd`'s active WGL context via a `0 -> 1` reset
    /// after closing a secondary WGL viewport or restoring from iconic tray parking.
    pub(super) fn refresh_wgl_swap_interval_for(hwnd: usize) -> bool {
        if !is_valid_window(hwnd) {
            return false;
        }
        // SAFETY: Runs on the GUI thread with a verified `HWND`; we check current DC/HGLRC
        // ownership and validate the WGL extension pointer against all MSDN error sentinels.
        unsafe {
            let hdc = wglGetCurrentDC();
            let hglrc = wglGetCurrentContext();
            if hdc == 0 || hglrc == 0 || WindowFromDC(hdc) != hwnd {
                return false;
            }
            let proc_addr = wglGetProcAddress(c"wglSwapIntervalEXT".as_ptr().cast());
            if !is_valid_wgl_proc_addr(proc_addr) {
                return false;
            }
            let set_swap_interval: unsafe extern "system" fn(i32) -> i32 =
                std::mem::transmute(proc_addr);
            let _ = set_swap_interval(0);
            set_swap_interval(1) != 0
        }
    }

    pub(super) fn get_window_rect(hwnd: usize) -> Option<WinRect> {
        if !is_valid_window(hwnd) {
            return None;
        }
        let mut raw = WinRect::default();
        // SAFETY: `hwnd` is a valid Win32 window and `raw` is a properly aligned output struct.
        let ok = unsafe { GetWindowRect(hwnd, &mut raw) != 0 };
        ok.then_some(raw)
    }

    pub(super) fn set_window_rect(hwnd: usize, rect: WinRect, frame_changed: bool) {
        if !is_valid_window(hwnd) {
            return;
        }
        let mut flags = SWP_NOZORDER | SWP_NOACTIVATE;
        if frame_changed {
            flags |= SWP_FRAMECHANGED;
        } else {
            flags |= SWP_NOCOPYBITS;
        }
        // SAFETY: `hwnd` was verified by `IsWindow` and width/height are clamped positive.
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                0,
                rect.left,
                rect.top,
                rect.width().max(1),
                rect.height().max(1),
                flags,
            );
        }
    }

    pub(super) fn get_cursor_pos() -> Option<(i32, i32)> {
        let mut pt = RawPoint { x: 0, y: 0 };
        // SAFETY: `pt` is a stack-allocated Win32 `POINT` initialized to zero.
        let ok = unsafe { GetCursorPos(&mut pt) != 0 };
        ok.then_some((pt.x, pt.y))
    }

    pub(super) fn get_monitor_work_area(hwnd: usize) -> Option<WinRect> {
        if !is_valid_window(hwnd) {
            return None;
        }
        // SAFETY: `MonitorFromWindow` accepts valid `HWND` and `MonitorInfo` sets `cb_size` first.
        unsafe {
            let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            if mon == 0 {
                return None;
            }
            let mut info = MonitorInfo {
                cb_size: std::mem::size_of::<MonitorInfo>() as u32,
                rc_monitor: WinRect::default(),
                rc_work: WinRect::default(),
                dw_flags: 0,
            };
            if GetMonitorInfoW(mon, &mut info) == 0 {
                return None;
            }
            (info.rc_work.width() > 0 && info.rc_work.height() > 0).then_some(info.rc_work)
        }
    }

    pub(super) fn active_window_work_area() -> Option<WinRect> {
        // SAFETY: `GetActiveWindow` returns the thread's active `HWND` or zero.
        let active = unsafe { GetActiveWindow() };
        if let Some(work) = get_monitor_work_area(active) {
            return Some(work);
        }
        let hwnd = find_window_hwnd();
        if let Some(work) = get_monitor_work_area(hwnd) {
            return Some(work);
        }
        let mut primary_work = WinRect::default();
        // SAFETY: `primary_work` is a stack-allocated `RECT` passed to `SPI_GETWORKAREA`.
        let ok = unsafe {
            SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut primary_work as *mut WinRect, 0) != 0
        };
        (ok && primary_work.width() > 0 && primary_work.height() > 0).then_some(primary_work)
    }
}

/// Display name for a reaction sender inside a thread: group member name when
/// resolved, the sender id as-is when numeric/unknown, thread name otherwise.
fn resolve_reactor_name(thread: &Thread, sender_id: &str) -> String {
    if sender_id.trim().is_empty() {
        return thread.name.clone();
    }
    if let Some(member) = thread
        .presentation
        .members
        .iter()
        .find(|m| m.id == sender_id && !m.name.trim().is_empty())
    {
        return member.name.clone();
    }
    // 1-1 threads carry the peer name on the thread itself.
    if !thread.is_group && !thread.name.trim().is_empty() {
        return thread.name.clone();
    }
    sender_id.to_string()
}
/// Find the message a reaction targets: ID match first (`message_id`, then
/// `client_message_id`), timestamp only as fallback (#1745). Timestamp-first
/// could attribute a reaction to an outgoing message in an earlier thread
/// when two threads share a timestamp.
fn find_reaction_target<'a>(
    messages: &'a [ChatMessage],
    ev: &crate::reactions::ReactionEvent,
) -> Option<&'a ChatMessage> {
    if !ev.message_id.is_empty() {
        if let Some(m) = messages.iter().find(|m| m.id == ev.message_id) {
            return Some(m);
        }
    }
    if !ev.client_message_id.is_empty() {
        if let Some(m) = messages
            .iter()
            .find(|m| m.client_message_id == ev.client_message_id)
        {
            return Some(m);
        }
    }
    if ev.ts > 0 {
        return messages.iter().find(|m| m.ts == ev.ts);
    }
    None
}

pub enum SavedItemsMutation {
    None,
    Save {
        msg_id: String,
        thread_id: String,
        created_at: i64,
    },
    Unsave {
        msg_id: String,
    },
    SetNoteDue {
        msg_id: String,
        thread_id: String,
        note: String,
        due_at: i64,
    },
}

pub enum ScheduledMutation {
    None,
    Create {
        thread_id: String,
        thread_name: String,
        is_group: bool,
        text: String,
        deliver_at: i64,
        now_ts: i64,
    },
    Update {
        id: i64,
        text: String,
        deliver_at: i64,
        now_ts: i64,
    },
    Cancel {
        id: i64,
        send_now: Option<(String, String, bool)>,
    },
}

pub(super) struct ScheduledSyncOutcome {
    pub(super) items: Vec<crate::scheduler::ScheduledMessage>,
    pub(super) toast: Option<String>,
    pub(super) clear_composer: bool,
    pub(super) mutation_succeeded: bool,
    pub(super) error: Option<String>,
    pub(super) send_now: Option<(String, String, bool)>,
}

pub(super) fn execute_scheduled_mutation(
    db_path: &str,
    mutation: ScheduledMutation,
) -> ScheduledSyncOutcome {
    let mut toast = None;
    let mut clear_composer = false;
    let mut mutation_succeeded = true;
    let mut error = None;
    let mut send_now = None;
    match mutation {
        ScheduledMutation::None => {}
        ScheduledMutation::Create {
            thread_id,
            thread_name,
            is_group,
            text,
            deliver_at,
            now_ts,
        } => {
            match crate::scheduler::schedule_message(
                db_path,
                &thread_id,
                &thread_name,
                is_group,
                &text,
                deliver_at,
                now_ts,
            ) {
                Ok(_) => {
                    clear_composer = true;
                    let formatted_time = crate::scheduler::format_schedule_time(deliver_at);
                    toast = Some(if crate::i18n::is_english() {
                        format!("✅ Scheduled message to {thread_name} for {formatted_time}")
                    } else {
                        format!("✅ Đã hẹn giờ gửi tới {thread_name} lúc {formatted_time}")
                    });
                }
                Err(e) => {
                    mutation_succeeded = false;
                    let msg = if crate::i18n::is_english() {
                        format!("Failed to schedule message: {e}")
                    } else {
                        format!("Lỗi đặt lịch hẹn giờ: {e}")
                    };
                    toast = Some(format!("⚠️ {msg}"));
                    error = Some(msg);
                }
            }
        }
        ScheduledMutation::Update {
            id,
            text,
            deliver_at,
            now_ts,
        } => {
            match crate::scheduler::update_scheduled_message_at(
                db_path, id, &text, deliver_at, now_ts,
            ) {
                Ok(true) => {
                    clear_composer = true;
                    let formatted_time = crate::scheduler::format_schedule_time(deliver_at);
                    toast = Some(if crate::i18n::is_english() {
                        format!("✅ Updated scheduled send time to {formatted_time}")
                    } else {
                        format!("✅ Đã cập nhật lịch gửi lúc {formatted_time}")
                    });
                }
                Ok(false) => {
                    mutation_succeeded = false;
                    let msg = crate::i18n::tr(
                        "Không thể cập nhật: tin nhắn đang gửi hoặc không còn trong hàng đợi.",
                        "Could not update: message is already sending or no longer in queue.",
                    )
                    .to_string();
                    toast = Some(format!("⚠️ {msg}"));
                    error = Some(msg);
                }
                Err(e) => {
                    mutation_succeeded = false;
                    let msg = if crate::i18n::is_english() {
                        format!("Failed to update scheduled message: {e}")
                    } else {
                        format!("Lỗi cập nhật lịch hẹn: {e}")
                    };
                    toast = Some(format!("⚠️ {msg}"));
                    error = Some(msg);
                }
            }
        }
        ScheduledMutation::Cancel { id, send_now: sn } => {
            if let Err(e) = crate::scheduler::cancel_scheduled_message(db_path, id) {
                mutation_succeeded = false;
                let msg = format!("{e}");
                toast = Some(format!("⚠️ {msg}"));
                error = Some(msg);
            } else {
                toast = Some(if sn.is_some() {
                    crate::i18n::tr(
                        "Đang gửi ngay tin nhắn hẹn giờ…",
                        "Sending scheduled message now…",
                    )
                    .to_string()
                } else {
                    crate::i18n::tr(
                        "Đã hủy tin nhắn hẹn giờ",
                        "Scheduled message cancelled",
                    )
                    .to_string()
                });
                send_now = sn;
            }
        }
    }
    let items = crate::scheduler::list_pending_scheduled(db_path, None).unwrap_or_default();
    ScheduledSyncOutcome {
        items,
        toast,
        clear_composer,
        mutation_succeeded,
        error,
        send_now,
    }
}

pub(super) fn run_sidebar_db_search_sync(
    uin: &str,
    query: &str,
) -> Vec<crate::store::StoredMessage> {
    if uin.is_empty() || query.trim().is_empty() {
        return Vec::new();
    }
    let db = crate::store::db_path_for_account(uin);
    let pq = crate::store::parse_search_query(query);
    crate::store::MessageStore::open_no_migrate(&db)
        .and_then(|st| st.search_messages_advanced(&pq, 25))
        .unwrap_or_default()
}

pub(super) fn write_group_llm_privacy_sync(
    uin: &str,
    thread_id: &str,
    allow: bool,
) -> Result<(), String> {
    let db = crate::store::db_path_for_account(uin);
    let mut st = crate::store::MessageStore::open(&db).map_err(|e| e.to_string())?;
    let val = if allow { "true" } else { "false" };
    st.thread_kv_set(thread_id, crate::thread_script::PRIVACY_KEY, val)
        .map_err(|e| e.to_string())?;
    let _ = st.push_script_log(
        thread_id,
        "privacy",
        "info",
        &format!("GUI set llm_read_attachments={allow}"),
    );
    Ok(())
}

fn evict_one_doc_cache_entry(
    map: &mut HashMap<String, String>,
    keep_a: &str,
    keep_b: Option<&str>,
) {
    if let Some(evict_key) = map
        .keys()
        .find(|k| k.as_str() != keep_a && Some(k.as_str()) != keep_b)
        .cloned()
    {
        map.remove(&evict_key);
    }
}

pub enum GuiEvent {
    /// Terminal response for a Settings authorization action.
    NotificationAuthorization {
        request_id: u64,
        result: Result<
            crate::native_notifications::AuthorizationStatus,
            crate::native_notifications::NotificationError,
        >,
    },
    QrReady {
        qr_login: QrLogin,
        qr_image: egui::ColorImage,
    },
    QrScanned {
        name: String,
    },
    LoginSuccess {
        name: String,
        uin: String,
        send2me_id: String,
        avatar: Option<String>,
    },
    LoginFailed(String),
    ThreadsUpdated(Vec<Thread>),
    /// A batch received directly from a live message transport.
    LiveThreadsUpdated(Vec<Thread>),
    /// Hydrated historical messages loaded from SQLite/cloud; merged for display without firing live triggers.
    HistoryThreadsLoaded {
        threads: Vec<Thread>,
        account_uin: String,
    },
    /// The Windows settings worker completed the queued write.
    #[cfg(windows)]
    SettingsSaveFailed,
    /// The Windows settings worker finished processing queued writes before exit.
    #[cfg(windows)]
    SettingsFlushed,
    MessageSent {
        account_uin: String,
        client_message_id: String,
        thread_id: String,
        text: String,
        mentions: Vec<crate::chat::OutgoingMention>,
        msg_id: String,
        op_id: u64,
        draft_revision: Option<u64>,
    },
    StickerSent {
        account_uin: String,
        client_message_id: String,
        thread_id: String,
        msg_id: String,
        sticker_id: u64,
        cate_id: u64,
        sticker_type: u32,
        op_id: u64,
    },
    AttachmentSent {
        account_uin: String,
        thread_id: String,
        msg: ChatMessage,
        op_id: u64,
        draft_revision: Option<u64>,
    },
    /// Files resolved by a picker, paste or drop, ready to join the originating composer queue.
    AttachmentsPrepared {
        account_uin: String,
        thread_id: String,
        op_id: u64,
        batch: attachments::PreparedBatch,
    },
    DraftsAndRemindersLoaded {
        account_uin: String,
        drafts: Vec<crate::store::DraftEntry>,
        reminders: Vec<crate::store::ReminderItem>,
    },
    MessageEditsLoaded {
        account_uin: String,
        msg_id: String,
        records: Vec<crate::store::MessageEditRecord>,
    },
    GroupWatchUpdated {
        account_uin: String,
        thread_id: String,
        keywords: Vec<String>,
        clear_input: bool,
        error: Option<String>,
    },
    StickerImageReady {
        key: String,
        image: egui::ColorImage,
    },
    StickerImageFailed {
        key: String,
        permanent: bool,
    },
    ZInstantCardLoaded {
        msg_id: String,
        card: crate::chat::OaRichCard,
    },
    StickerStoreLoaded(Vec<crate::chat::StickerPackInfo>),
    StickerPackItemsLoaded {
        cate_id: u64,
        name: String,
        items: Vec<crate::chat::StickerItem>,
    },
    StickerSearchResults {
        request_id: u64,
        keyword: String,
        result: Result<Vec<crate::chat::StickerItem>, String>,
    },
    StickerSuggestKeywordsLoaded(Vec<String>),
    ComposerStickerSuggestions {
        keyword: String,
        items: Vec<crate::chat::StickerItem>,
    },
    LinkPreviewReady(crate::chat::LinkMetadata),
    MessageTranslated {
        thread_id: String,
        msg_id: String,
        text: String,
        /// Generation lúc request được gửi; stale completion bị bỏ qua.
        generation: u64,
    },
    GroupMembersLoaded {
        group_id: String,
        members: Vec<crate::chat::SidebarMember>,
    },
    PhoneLookupSuccess {
        request_id: u64,
        result: crate::chat::PhoneLookupResult,
    },
    PhoneLookupFailed {
        request_id: u64,
        error: String,
    },
    FriendStatusChecked {
        user_id: String,
        status: crate::chat::FriendshipStatus,
        online: Option<(bool, String)>,
        is_oa: bool,
    },
    QuoteSent {
        account_uin: String,
        client_message_id: String,
        thread_id: String,
        text: String,
        mentions: Vec<crate::chat::OutgoingMention>,
        msg_id: String,
        quoted: ChatMessage,
        op_id: u64,
        draft_revision: Option<u64>,
    },
    Reacted {
        thread_id: String,
        msg_id: String,
        ts: i64,
        reaction: String,
    },
    ReactionEventsReceived(Vec<crate::reactions::ReactionEvent>),
    MessageDeleted {
        thread_id: String,
        msg_id: String,
        ts: i64,
    },
    MessageRecalled {
        thread_id: String,
        msg_id: String,
        ts: i64,
    },
    /// Sửa tin xong (WaveA3): tin cũ đã recall + tin mới đã gửi.
    /// GUI: thay text cũ = text mới, gắn `edited`, lưu bản cũ vào SQLite.
    MessageEdited {
        account_uin: String,
        thread_id: String,
        old_msg_id: String,
        old_text: String,
        new_text: String,
        new_msg_id: String,
        new_ts: i64,
        op_id: u64,
        draft_revision: Option<u64>,
    },
    /// Tin nhắn tự xoá đã hết hạn (worker sweep 2s) — apply text biến mất vào GUI.
    VanishExpired {
        thread_id: String,
        expired_ids: Vec<String>,
    },
    /// Worker đã persist vanish xong — apply `VanishSetting` vào thread RAM.
    VanishSettingChanged {
        thread_id: String,
        duration_sec: i64,
        started_at_sec: i64,
    },
    ForwardFinished {
        target_name: String,
        error: Option<String>,
    },
    ScreenshotCaptured {
        account_uin: String,
        thread_id: String,
        op_id: u64,
        path: std::path::PathBuf,
        width: u32,
        height: u32,
        image: egui::ColorImage,
    },
    TypingEventsReceived(Vec<crate::chat::TypingEvent>),
    SeenEventsReceived(Vec<crate::chat::SeenEvent>),
    SendFailed {
        account_uin: String,
        thread_id: String,
        client_message_id: Option<String>,
        op_id: u64,
        draft_revision: Option<u64>,
        text: String,
        error: String,
        retry: Option<compose_state::FailedRetryPayload>,
    },
    SessionExpired(String),
    /// The server could not be reached: the session is intact, show it and retry (#21).
    SessionUnreachable(String),
    /// `zalo_history.db` + `threads_cache.json` were removed on request (#21).
    LocalDataWiped,
    CallStateChanged(String),
    CallParticipantsUpdated {
        active_uids: Vec<u32>,
        pending_uids: Vec<u32>,
    },
    IncomingCall {
        call_id: i64,
        caller_id: String,
        caller_name: String,
        is_video: bool,
        is_group: bool,
    },
    CallRejected {
        code: i64,
        reason: String,
    },
    StatusUpdate(String),
    RefreshFinished {
        threads: usize,
        messages: usize,
        errors: Vec<String>,
        manual: bool,
    },
    ScheduledListUpdated,
    ScheduledItemsSynced {
        account_uin: String,
        items: Vec<crate::scheduler::ScheduledMessage>,
        notify_auto_sent: bool,
        toast: Option<String>,
        clear_composer: bool,
        mutation_succeeded: bool,
        error: Option<String>,
        send_now: Option<(String, String, bool)>,
    },
    SavedAccountDeleted {
        uin: String,
        error: Option<String>,
        accounts: Vec<crate::account_manager::AccountProfile>,
        signed_out_active: bool,
    },
    SavedItemsSynced {
        account_uin: String,
        items: Vec<crate::store::SavedItem>,
        due_items: Vec<crate::store::SavedItem>,
    },
    SyncFinished {
        added: usize,
        errors: Vec<String>,
        cancelled: bool,
    },
    UpdateCheckFinished {
        result: Result<UpdateCheckResult, String>,
        silent: bool,
    },
    UpdateDownloadStatus {
        downloading: bool,
        message: String,
    },
    UpdateDownloadProgress {
        downloaded: u64,
        total: u64,
    },
    UpdateAppliedAndRestarting(String),
    SocialProfileLoaded(Result<crate::feed::SocialUserProfile, String>),
    SocialAvatarsLoaded(Result<Vec<crate::feed::FeedMedia>, String>),
    SocialTimelineLoaded(
        Result<
            (
                Vec<crate::feed::SocialUserProfile>,
                Vec<crate::feed::FeedItem>,
            ),
            String,
        >,
    ),
    MuteSnapshotSynced(HashMap<String, i64>),
    PinnedSnapshotSynced(Vec<String>),
    MuteEventsReceived(Vec<crate::chat::MuteControlEvent>),
    PhoneSyncProgress {
        progress: f32,
        status: String,
    },
    PhoneSyncFinished {
        threads: Vec<Thread>,
        added: usize,
        active_threads: usize,
        cancelled: bool,
        error: Option<String>,
        /// Why the phone (Sync V2) step could not start, captured by the worker for this run.
        phone_error: Option<String>,
        phone_confirmed: bool,
        phone_imported: usize,
        warnings: Vec<String>,
        manual: bool,
    },
    /// Result of pinning/unpinning a single chat message through the group-board API.
    MessagePinResult {
        thread_id: String,
        msg_id: String,
        pin: bool,
        topic_id: String,
        error: Option<String>,
    },
    /// Detail of one group poll, or why it could not be read.
    PollDetailLoaded {
        poll_id: String,
        result: Result<crate::poll::PollDetail, String>,
    },
    /// Outcome of `WorkerCmd::VotePoll`: the reply's options, or the error.
    PollVoted {
        poll_id: String,
        result: Result<Vec<crate::poll::PollOption>, String>,
    },
    /// Server-side pinned board items for one conversation.
    BoardPinsUpdated {
        thread_id: String,
        topics: Vec<crate::chat::BoardTopic>,
        error: Option<String>,
    },
    ProxyUpdated(Result<Option<String>, String>),
    FileDownloaded {
        msg_id: String,
        open_after: bool,
        res: Result<(String, String), String>,
    },
    /// Answer to `WorkerCmd::SaveMedia`; `result` is `(file_name, full_path)`.
    MediaSaved {
        url: String,
        result: Result<(String, String), String>,
    },
    /// Worker đã tải + trích text xem trước tài liệu (session-only).
    DocPreviewReady {
        msg_id: String,
        text: String,
    },
    /// Worker báo lỗi xem trước tài liệu (quá lớn / định dạng cũ / lỗi mạng).
    DocPreviewFailed {
        msg_id: String,
        err: String,
    },
    LoggedOut,
    HistoryReachedStart {
        thread_id: String,
        account_uin: String,
    },
    /// Worker finished a `LoadGroupHistory` request; `completed` is false on retryable error/drop.
    HistoryLoadFinished {
        thread_id: String,
        account_uin: String,
        completed: bool,
    },
    /// Account-scoped status bar update emitted by history loading tasks.
    HistoryStatusUpdate {
        text: String,
        account_uin: String,
    },
    /// Feedback toast + status message from targeted media stub hydration.
    MediaStubHydrationFeedback {
        account_uin: String,
        message: String,
    },
    /// An account that is signed in but not shown received new messages.
    BackgroundAccountActivity(crate::background_accounts::BackgroundActivity),
    AccountSwitched {
        uin: String,
        send2me_id: String,
        name: String,
        avatar: Option<String>,
        threads: Vec<Thread>,
    },
    /// Worker thread đã nạp xong note + watch của 1 nhóm (DB off UI thread).
    /// `note: None` = DB lỗi → disable editor, hiện retry.
    GroupNoteLoaded {
        thread_id: String,
        uin: String,
        note: Option<String>,
        watch: Vec<String>,
        llm_privacy_allowed: bool,
        error: Option<String>,
    },
    /// Kết quả auto-save note (debounce) từ worker thread.
    GroupNoteSaved {
        thread_id: String,
        saved_at_label: String,
        error: Option<String>,
    },
    /// Worker thread đã tính xong stats nhóm (DB + RAM snapshot).
    GroupStatsReady {
        thread_id: String,
        uin: String,
        stats: crate::group_stats::GroupStats,
    },
    /// 1..n reminder tới giờ (worker tick claim) → toast + click nhảy tới tin (WaveA1).
    ReminderDue(Vec<crate::store::ReminderItem>),
    /// Danh sách reminder thay đổi (thêm/xoá) → refresh modal (WaveA1).

    ReminderListUpdated,
    /// Script per-thread chạy xong → toast output (worker tick / on_message / chạy thử).
    ScriptToast { thread_id: String, message: String },
    /// Kết quả rời nhóm gửi từ worker thread
    GroupLeft {
        group_id: String,
        success: bool,
        error: Option<String>,
    },
    /// Log script của thread đang mở thay đổi → drawer Scripts refresh.
    ScriptLogsUpdated { thread_id: String },
    /// Kết quả tóm tắt nhóm chạy off-UI-thread (`INV-3`).
    GroupSummaryReady { message: String },
    /// Danh sách script của thread đã nạp từ SQLite off-UI-thread (`INV-3`).
    ThreadScriptsLoaded {
        thread_id: String,
        scripts: Vec<crate::thread_script::ThreadScript>,
        logs: Vec<crate::thread_script::ScriptLog>,
    },
    /// Kết quả lưu / xoá / bật-tắt script trong SQLite off-UI-thread (`INV-3`).
    ThreadScriptSaved {
        thread_id: String,
        close_editor: bool,
        ok: bool,
        toast: Option<String>,
        logs: Option<Vec<crate::thread_script::ScriptLog>>,
    },
    /// Kết quả chạy thử script Rhai off-UI-thread (`INV-3`).
    ThreadScriptRunResult {
        thread_id: String,
        output: String,
        outbox: Vec<crate::thread_script::OutboxMsg>,
        toasts: Vec<String>,
        is_group: bool,
        logs: Vec<crate::thread_script::ScriptLog>,
    },
    /// Worker detected an OS sleep/hibernate wall-clock jump exceeding the threshold.
    SystemWakeDetected { jump_secs: i64 },
    /// Periodic 5-second watchdog heartbeat emitted only when idle auto-lock is active.
    LockWatchdogTick,
    /// Worker completed credential wipe and session teardown after forgot-passcode sign-out.
    ForgotLockSignedOut,
    /// Result of background playback video download into local cache.
    VideoDownloadFinished {
        url: String,
        result: Result<std::path::PathBuf, String>,
    },
    /// Result of background native folder picker for download directory.
    DownloadDirPicked(Result<Option<std::path::PathBuf>, String>),
    /// Result of background folder pick and storage root relocation.
    StorageRootRelocated(Result<Option<std::path::PathBuf>, String>),
    /// Result of background history import from file or folder.
    HistoryImportFinished {
        db_path: String,
        result: Result<Option<crate::store::ImportReport>, String>,
    },
    /// Result of background migration from an official Zalo PC installation.
    ZaloPcMigrationFinished {
        db_path: String,
        result: Result<crate::store::ZaloPcMigrationReport, String>,
    },
    SidebarMessageHitsReady {
        uin: String,
        query: String,
        hits: Vec<crate::store::StoredMessage>,
    },
    /// Non-blocking status toast dispatched from background threads (e.g. async media save).
    StatusToast(String),
    /// Confirmed friend IDs loaded from Zalo's `get_friends` API for `account_uin`.
    FriendsLoaded {
        account_uin: String,
        friend_ids: Vec<String>,
    },
    GroupLlmPrivacySaved {
        uin: String,
        thread_id: String,
        allow: bool,
        error: Option<String>,
    },
}

/// Summary shown when phone sync ends. `phone_error` explains why the phone step
/// could not start (e.g. Zalo PC missing) while the Cloud/group phases still ran.
#[allow(clippy::too_many_arguments)]
fn phone_sync_completion_message(
    added: usize,
    active_threads: usize,
    cancelled: bool,
    error: Option<&str>,
    phone_error: Option<&str>,
    phone_confirmed: bool,
    phone_imported: usize,
    warnings: &[String],
    en: bool,
) -> String {
    if let Some(err) = error {
        return if en {
            format!("⚠️ Sync failed: {err}")
        } else {
            format!("⚠️ Đồng bộ thất bại: {err}")
        };
    }
    if en {
        let prefix = if cancelled {
            "Stopped"
        } else if !warnings.is_empty() {
            "Sync incomplete"
        } else {
            "Completed"
        };
        let phone_note = match phone_error {
            Some(err) => format!("Could not sync from phone: {err}"),
            None if phone_imported > 0 => format!("Imported {phone_imported} message(s) from phone."),
            None if phone_confirmed => "Phone sync completed.".to_string(),
            None => "Phone history has not been imported into the app.".to_string(),
        };
        let warning_note = warnings
            .first()
            .map(|first| format!(" · {} fetch error(s) (e.g. {first})", warnings.len()))
            .unwrap_or_default();
        return format!(
            "{prefix}: {added} new message(s) from Cloud/Groups ({active_threads} chats). {phone_note}{warning_note}"
        );
    }
    let prefix = if cancelled {
        "Đã dừng"
    } else if !warnings.is_empty() {
        "Đồng bộ chưa đầy đủ"
    } else {
        "Đã hoàn tất"
    };
    let phone_note = match phone_error {
        Some(err) => format!("Không đồng bộ được từ điện thoại: {err}"),
        None if phone_imported > 0 => format!("Đã nhập {phone_imported} tin nhắn từ điện thoại."),
        None if phone_confirmed => "Đã hoàn tất đồng bộ từ điện thoại.".to_string(),
        None => "Lịch sử điện thoại chưa được tải vào ứng dụng.".to_string(),
    };
    let warning_note = warnings
        .first()
        .map(|first| format!(" · {} lỗi tải dữ liệu (vd. {first})", warnings.len()))
        .unwrap_or_default();
    format!("{prefix} yêu cầu: {added} tin mới từ Cloud/Nhóm ({active_threads} hội thoại). {phone_note}{warning_note}")
}

#[derive(Debug, Clone)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_title: String,
    pub release_notes: String,
    pub html_url: String,
    pub download_url: Option<String>,
    pub asset_name: Option<String>,
    pub asset_size: u64,
    pub expected_sha256: Option<String>,
    pub published_at: String,
}

/// Compare semantic versions (`"v0.0.2"` > `"0.0.1"`).
pub(crate) fn default_quick_reply_items() -> Vec<String> {
    vec![
        "Anh/em đang bận chút, lát gọi lại nhé!".into(),
        "Đang trong cuộc họp, nhắn tin giúp mình nhé.".into(),
        "Hiện không tiện nghe máy, có việc gì gấp không ạ?".into(),
        "Đang ngoài đường ồn quá, lát về mình gọi lại nha.".into(),
    ]
}

/// Compare semantic versions (`"v0.0.2"` > `"0.0.1"`).
pub fn is_newer_semver(remote: &str, current: &str) -> bool {
    crate::updater::is_newer_semver(remote, current)
}

/// Query GitHub Releases API (`/repos/ctdoteam1110/ctdozlite/releases/latest`) for updates.
pub async fn check_github_release_cli() -> Result<UpdateCheckResult, String> {
    updater_worker::fetch_github_latest_release().await
}

const MAX_LINK_METADATA_CACHE: usize = 1000;
const MAX_GROUP_MEMBERS_CACHE: usize = 500;
const MAX_SCRIPT_LOGS_CACHE: usize = 500;
const MAX_POLLS_CACHE: usize = 1000;
const MAX_USER_ONLINE_CACHE: usize = 2000;
const MAX_EDIT_HISTORY_CACHE: usize = 500;

/// Evict entries other than `keep_key` down to ~75% of `max_entries` whenever adding `keep_key`
/// (if absent) or retaining existing entries would exceed `max_entries`.
fn prune_cache_map<V>(map: &mut HashMap<String, V>, keep_key: &str, max_entries: usize) {
    if max_entries == 0 {
        map.clear();
        return;
    }
    let needs_slot = usize::from(!map.contains_key(keep_key));
    if map.len().saturating_add(needs_slot) <= max_entries {
        return;
    }
    let target = (max_entries * 3 / 4).min(max_entries.saturating_sub(needs_slot));
    let to_remove = map.len().saturating_sub(target);
    let mut removed = 0usize;
    map.retain(|k, _| {
        if removed < to_remove && k != keep_key {
            removed += 1;
            false
        } else {
            true
        }
    });
}

/// Insert `(key, value)` into `map` while bounding its entry count to at most `max_entries`.
fn bounded_cache_insert<V>(
    map: &mut HashMap<String, V>,
    key: String,
    value: V,
    max_entries: usize,
) {
    if max_entries == 0 {
        map.clear();
        return;
    }
    prune_cache_map(map, &key, max_entries);
    map.insert(key, value);
}

#[derive(Debug, Clone)]
struct ActiveCallOverlay {
    partner_id: String,
    partner_name: String,
    is_video: bool,
    is_group: bool,
    state_label: String,
    started_at: std::time::Instant,
    mic_muted: bool,
    cam_enabled: bool,
    is_incoming_ringing: bool,
    error_code: Option<i64>,
    error_reason: Option<String>,
    speaker_view: bool,
    pinned_tile_idx: usize,
    call_page: usize,
    members_popover_open: bool,
    invite_search_query: String,
    quick_reply_popover_open: bool,
    pub(super) group_active_uids: Vec<u32>,
    pub(super) group_pending_uids: Vec<u32>,
}

impl ActiveCallOverlay {
    /// Creates an active call overlay state with consistent defaults across call entry points.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        partner_id: String,
        partner_name: String,
        is_video: bool,
        is_group: bool,
        state_label: String,
        cam_enabled: bool,
        is_incoming_ringing: bool,
    ) -> Self {
        Self {
            partner_id,
            partner_name,
            is_video,
            is_group,
            state_label,
            started_at: std::time::Instant::now(),
            mic_muted: false,
            cam_enabled,
            is_incoming_ringing,
            error_code: None,
            error_reason: None,
            speaker_view: false,
            pinned_tile_idx: 0,
            call_page: 0,
            members_popover_open: false,
            invite_search_query: String::new(),
            quick_reply_popover_open: false,
            group_active_uids: Vec::new(),
            group_pending_uids: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
struct ImageViewerModal {
    tex_key: String,
    hd_tex_key: Option<String>,
    sr_tex_key: Option<String>,
    full_url: String,
    title: String,
    sender: String,
    time: String,
    zoom: f32,
    pan: Vec2,
    /// Every photo of the open conversation, oldest first, for prev/next browsing.
    /// Filled lazily by the viewer on its first frame (empty = not built yet).
    gallery: Vec<GalleryPhoto>,
    /// Position of the shown photo in `gallery`.
    gallery_index: usize,
}

/// One photo the image viewer can step to.
#[derive(Debug, Clone)]
struct GalleryPhoto {
    tex_key: String,
    thumb_url: String,
    full_url: String,
    title: String,
    sender: String,
    time: String,
}

#[derive(Debug, Clone)]
pub(crate) struct VideoPlayerModal {
    pub url: String,
    pub title: String,
    pub sender: String,
    pub time: String,
    pub thumb_key: Option<String>,
    pub is_downloaded: bool,
    pub is_downloading: bool,
    pub play_on_download: bool,
    pub cached_path: Option<std::path::PathBuf>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FeedModalTab {
    Profile,
    Avatars,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ContactsSubTab {
    Friends,
    Groups,
    FriendRequests,
    GroupInvites,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    General,
    Account,
    Privacy,
    Sync,
    DataStorage,
    Appearance,
    Notifications,
    Messages,
    Utilities,
    Update,
}
fn settings_default_true() -> bool {
    true
}

/// Rule lọc của 1 Chat Folder (WaveA3, Telegram-style).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct ChatFolder {
    /// Tên hiển thị (duy nhất, trim).
    pub name: String,
    /// Lọc theo nhãn phân loại (thread_labels). Rỗng = mọi nhãn.
    pub labels: Vec<String>,
    /// Chỉ thread 1-1 (cá nhân).
    pub only_direct: bool,
    /// Chỉ nhóm.
    pub only_groups: bool,
    /// Chỉ thread có tin chưa đọc.
    pub only_unread: bool,
    /// Gán tay theo thread id (chuột phải → thêm/bỏ).
    pub thread_ids: Vec<String>,
}

impl ChatFolder {
    /// `true` khi folder không có rule nào (hiện tất cả như tab Tất cả).
    pub fn is_empty_rule(&self) -> bool {
        self.labels.is_empty()
            && self.thread_ids.is_empty()
            && !self.only_direct
            && !self.only_groups
            && !self.only_unread
    }

    pub(crate) fn matches_label(
        &self,
        thread_id: &str,
        labels: &HashMap<String, String>,
    ) -> bool {
        if self.labels.is_empty() {
            return true;
        }
        labels
            .get(thread_id)
            .is_some_and(|l| self.labels.iter().any(|x| x == l))
    }
}

/// Active inline message edit session (recalls original message then sends replacement).
#[derive(Debug, Clone)]
pub struct EditingMessage {
    pub thread_id: String,
    pub is_group: bool,
    pub msg_id: String,
    pub msg_ts: i64,
    pub old_text: String,
    pub draft: String,
}
/// Display mode for the floating notification bubble near the system tray.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TrayBubbleMode {
    /// Rich corner chat bubble with sender name, message preview, and quick reply.
    #[default]
    Full,
    /// Compact single-line count notice ("Có n tin nhắn mới") without message content.
    Simple,
    /// Disable the tray notification bubble completely so it never overlaps other windows.
    Off,
}

impl TrayBubbleMode {
    /// Vietnamese option title shown in the Notifications settings panel.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Full => "Bong bóng chat đầy đủ",
            Self::Simple => "Thông báo đơn giản (Có n tin nhắn mới)",
            Self::Off => "Tắt bong bóng ở khay hệ thống",
        }
    }

    /// Vietnamese description explaining how the mode behaves.
    pub(crate) fn description(self) -> &'static str {
        match self {
            Self::Full => {
                "Hiển thị bong bóng xem trước người gửi, nội dung tin nhắn và trả lời nhanh"
            }
            Self::Simple => {
                "Chỉ hiển thị thông báo gọn nhẹ dạng \"Có n tin nhắn mới\", ẩn nội dung tin nhắn"
            }
            Self::Off => {
                "Không hiển thị bong bóng nổi ở khay hệ thống để tránh đè lên các màn hình khác"
            }
        }
    }
}

/// Format the simple count-only tray notification text ("Có n tin nhắn mới").
pub(crate) fn format_simple_tray_notification(unread_total: usize) -> String {
    format_simple_tray_notification_i18n(unread_total, false)
}

fn format_simple_tray_notification_i18n(unread_total: usize, en: bool) -> String {
    let count = unread_total.max(1);
    if en {
        if count == 1 {
            "1 new message".into()
        } else {
            format!("{count} new messages")
        }
    } else {
        format!("Có {count} tin nhắn mới")
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct AppSettings {
    show_all_contacts: bool,
    language: String,
    close_to_tray: bool,
    #[serde(default)]
    auto_start_hidden: bool,
    remember_login: bool,
    download_dir: String,
    #[serde(default)]
    pub(crate) storage_root: String,
    /// Mã ngôn ngữ đích cho dịch tin nhắn (vi/en/zh/ja/ko...). Mặc định vi.
    translate_target: String,
    show_online_status: bool,
    show_seen_status: bool,
    block_typing: bool,
    block_delivered: bool,
    block_seen: bool,
    pub(crate) theme_mode: String, // "light" | "dark" | "system"
    pub(crate) font_family: String,
    pub(crate) font_scale: f32,
    #[serde(default = "default_scroll_speed")]
    pub(crate) scroll_speed: f32,
    #[serde(default = "settings_default_true")]
    pub(crate) animations_enabled: bool,
    #[serde(default = "settings_default_animation_speed")]
    pub(crate) animation_speed: f32,
    pub(crate) custom_primary_color: Option<String>,
    pub(crate) custom_accent_color: Option<String>,
    pub(crate) custom_bubble_out_bg: Option<String>,
    pub(crate) custom_bubble_in_bg: Option<String>,
    enable_notifications: bool,
    play_notification_sound: bool,
    #[serde(default)]
    pub(crate) tray_bubble_mode: TrayBubbleMode,
    quick_messages_enabled: bool,
    quick_reply_enabled: bool,
    quick_reply_items: Vec<String>,
    #[serde(skip)]
    quick_reply_draft: String,
    hidden_chat_pin_enabled: bool,
    #[serde(default)]
    pub(super) hidden_chat_pin_salt: String,
    #[serde(default)]
    pub(super) hidden_chat_pin_hash: String,
    excel_paste_mode: String, // "image" | "text" | "ask"
    #[serde(default = "settings_default_true")]
    render_markdown: bool,
    #[serde(default = "settings_default_true")]
    zalo_single_star_bold: bool,
    double_click_to_reply: bool,
    show_typing_indicator: bool,
    send_message_key: String, // "enter" | "cmd_enter"
    suggest_stickers_while_typing: bool,
    suggest_mentions: bool,
    enable_sticker_keyword_search: bool,
    selected_mic_device: String,
    selected_camera_device: String,
    mic_gain_percent: u32,
    // 8. Quản lý hội thoại (Context menu: Ghim, Phân loại, Tắt thông báo, Ẩn)
    pinned_threads: Vec<String>,
    muted_threads: HashMap<String, i64>,
    hidden_threads: HashSet<String>,
    /// Nhãn phân loại thread (WaveA3 gán tay chuột phải). Sibling đang dùng nhưng thiếu khai báo.
    #[serde(default)]
    thread_labels: HashMap<String, String>,
    #[serde(default)]
    chat_folders: Vec<ChatFolder>,
    /// Folder đang active ("" = Tất cả). Lưu cùng settings.
    #[serde(default)]
    active_chat_folder: String,
    auto_check_updates: bool,
    skipped_update_version: String,
    proxy_url: String,
    multi_profile_name: String,
    /// LLM endpoint (OpenAI-compatible). Trống = resolve từ opencode.json / Ollama local.
    #[serde(default)]
    llm_base_url: String,
    #[serde(default)]
    llm_api_key: String,
    #[serde(default)]
    llm_model: String,
    #[serde(default)]
    pub send_hd_images: bool,
    info_drawer_open: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        let default_dl = std::env::var("USERPROFILE")
            .ok()
            .map(|p| format!(r"{p}\Downloads\Zalo Received Files"))
            .or_else(|| {
                std::env::var("HOME")
                    .ok()
                    .map(|h| format!("{h}/Downloads/Zalo Received Files"))
            })
            .unwrap_or_else(|| "Downloads/Zalo Received Files".into());
        Self {
            show_all_contacts: false,
            language: "Tiếng Việt".into(),
            close_to_tray: true,
            auto_start_hidden: false,
            remember_login: true,
            download_dir: default_dl,
            storage_root: String::new(),
            translate_target: "vi".into(),
            show_online_status: true,
            show_seen_status: true,
            block_typing: false,
            block_delivered: false,
            block_seen: false,
            theme_mode: "dark".into(),
            font_family: "default".into(),
            font_scale: 1.0,
            scroll_speed: default_scroll_speed(),
            animations_enabled: true,
            animation_speed: 1.0,
            custom_primary_color: None,
            custom_accent_color: None,
            custom_bubble_out_bg: None,
            custom_bubble_in_bg: None,
            enable_notifications: true,
            play_notification_sound: true,
            tray_bubble_mode: TrayBubbleMode::Full,
            quick_messages_enabled: true,
            quick_reply_enabled: true,
            quick_reply_items: default_quick_reply_items(),
            quick_reply_draft: String::new(),
            hidden_chat_pin_enabled: false,
            hidden_chat_pin_salt: String::new(),
            hidden_chat_pin_hash: String::new(),
            excel_paste_mode: "ask".into(),
            render_markdown: true,
            zalo_single_star_bold: true,
            double_click_to_reply: true,
            show_typing_indicator: true,
            send_message_key: "enter".into(),
            suggest_stickers_while_typing: true,
            suggest_mentions: true,
            enable_sticker_keyword_search: true,
            selected_mic_device: String::new(),
            selected_camera_device: String::new(),
            mic_gain_percent: 100,
            pinned_threads: Vec::new(),
            muted_threads: HashMap::new(),
            hidden_threads: HashSet::new(),
            thread_labels: HashMap::new(),
            chat_folders: Vec::new(),
            active_chat_folder: String::new(),
            auto_check_updates: true,
            skipped_update_version: String::new(),
            proxy_url: String::new(),
            multi_profile_name: "acc2".into(),
            llm_base_url: String::new(),
            llm_api_key: String::new(),
            llm_model: String::new(),
            send_hd_images: false,
            info_drawer_open: false,
        }
    }
}

impl AppSettings {
    pub(crate) fn normalized_font_scale(&self) -> f32 {
        if self.font_scale.is_nan() || self.font_scale.is_infinite() || self.font_scale <= 0.0 {
            1.0
        } else {
            self.font_scale.clamp(0.5, 3.0)
        }
    }

    pub(crate) fn normalized_animation_speed(&self) -> f32 {
        if !self.animation_speed.is_finite() || self.animation_speed <= 0.0 {
            1.0
        } else {
            self.animation_speed.clamp(0.5, 2.0)
        }
    }

    pub(crate) fn normalized_scroll_speed(&self) -> f32 {
        if !self.scroll_speed.is_finite() || self.scroll_speed <= 0.0 {
            default_scroll_speed()
        } else {
            self.scroll_speed.clamp(0.5, 4.0)
        }
    }

    pub(super) fn has_hidden_chat_pin(&self) -> bool {
        crate::app_lock::hidden_chat_requires_pin(
            self.hidden_chat_pin_enabled,
            &self.hidden_chat_pin_salt,
            &self.hidden_chat_pin_hash,
        )
    }

    pub(crate) fn normalize_muted_threads_at(&mut self, now_unix: i64) {
        crate::unread::normalize_muted_threads(&mut self.muted_threads, now_unix);
    }

    fn load() -> Self {
        let mut settings = std::fs::read_to_string("app_settings.json")
            .ok()
            .and_then(|s| serde_json::from_str::<Self>(&s).ok())
            .unwrap_or_default();
        settings.show_seen_status = !settings.block_seen;
        settings.normalize_muted_threads_at(crate::login::unix_now() as i64);
        crate::storage_manager::set_storage_root(&settings.storage_root);
        crate::session::set_remember_login(settings.remember_login);
        crate::i18n::set_english(crate::gui::theme::is_english(&settings.language));
        settings
    }

    fn save(&self) {
        crate::i18n::set_english(crate::gui::theme::is_english(&self.language));
        if let Ok(json) = serde_json::to_string_pretty(self) {
            #[cfg(windows)]
            worker::save_app_settings(json);
            #[cfg(not(windows))]
            let _ = crate::data_dir::write_private_atomic(
                std::path::Path::new("app_settings.json"),
                json.as_bytes(),
            );
        }
    }
}

/// A loaded-message jump stays bound to its conversation and exact reference.
struct QuoteJump {
    thread_id: String,
    reference: String,
    fallback_index: Option<usize>,
    highlight_until: std::time::Instant,
    scroll_pending: bool,
}

impl QuoteJump {
    fn target_index(&self, thread_id: &str, messages: &[ChatMessage]) -> Option<usize> {
        if self.thread_id != thread_id || std::time::Instant::now() >= self.highlight_until {
            return None;
        }
        if !self.reference.is_empty() {
            if let Some(idx) =
                crate::message_navigation::unique_reference_index(messages, &self.reference)
            {
                return Some(idx);
            }
        }
        self.fallback_index.filter(|&i| i < messages.len())
    }
}

/// Bubbles rendered per step in the chat view; "Tải thêm tin nhắn cũ" adds another step.
const CHAT_RENDER_STEP: usize = 150;

/// Worker → GUI channel that wakes the UI on every send. The GUI no longer repaints on a
/// 1.2 s timer, so an event sent without a repaint would sit unseen until the next mouse move.
#[derive(Clone)]
pub struct GuiTx {
    tx: Sender<GuiEvent>,
    ctx: egui::Context,
}

impl GuiTx {
    pub fn new(tx: Sender<GuiEvent>, ctx: egui::Context) -> Self {
        Self { tx, ctx }
    }

    /// Same contract as `Sender::send` (callers already `let _ =` it), plus the wake-up.
    #[allow(clippy::result_large_err)]
    pub fn send(&self, ev: GuiEvent) -> Result<(), std::sync::mpsc::SendError<GuiEvent>> {
        let res = self.tx.send(ev);
        self.ctx.request_repaint();
        res
    }
}

#[derive(Clone)]
pub(crate) struct IncomingPopupState {
    pub(crate) thread_id: String,
    pub(crate) sender_name: String,
    pub(crate) preview_text: String,
    pub(crate) avatar_url: Option<String>,
    pub(crate) is_group: bool,
    pub(crate) unread_total: usize,
    pub(crate) created_at: std::time::Instant,
    pub(crate) reply_draft: String,
    #[cfg(target_os = "windows")]
    pub(crate) frameless_synced: bool,
}

impl IncomingPopupState {
    pub(crate) fn new(
        thread_id: String,
        sender_name: String,
        preview_text: String,
        avatar_url: Option<String>,
        is_group: bool,
        unread_total: usize,
    ) -> Self {
        Self {
            thread_id,
            sender_name,
            preview_text,
            avatar_url,
            is_group,
            unread_total: unread_total.max(1),
            created_at: std::time::Instant::now(),
            reply_draft: String::new(),
            #[cfg(target_os = "windows")]
            frameless_synced: false,
        }
    }
}

/// Message search hits for the sidebar: (thread_idx, msg_id, sender, text, is_outgoing).
pub(crate) type MsgHits = Vec<(usize, String, String, String, bool)>;

/// Active passcode management workflow inside the Settings -> Security panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum AppLockSettingsAction {
    #[default]
    Idle,
    Enabling,
    Changing,
    Disabling,
}

/// Ephemeral UI state for the passcode lock screen, activity tracking, and settings drafts.
pub(super) struct AppLockUiState {
    pub(super) unlock_input: String,
    pub(super) unlock_error: Option<String>,
    pub(super) focus_requested: bool,
    pub(super) confirm_forgot_open: bool,
    pub(super) corrupted_config: bool,
    pub(super) settings_action: AppLockSettingsAction,
    pub(super) draft_mode: crate::app_lock::PasscodeMode,
    pub(super) draft_current: String,
    pub(super) draft_new: String,
    pub(super) draft_confirm: String,
    pub(super) settings_error: Option<String>,
    pub(super) last_activity_ui_time: f64,
    pub(super) last_frame_wall_unix: i64,
    pub(super) last_frame_ui_time: f64,
}

impl Default for AppLockUiState {
    fn default() -> Self {
        Self {
            unlock_input: String::new(),
            unlock_error: None,
            focus_requested: false,
            confirm_forgot_open: false,
            corrupted_config: false,
            settings_action: AppLockSettingsAction::Idle,
            draft_mode: crate::app_lock::PasscodeMode::Pin4,
            draft_current: String::new(),
            draft_new: String::new(),
            draft_confirm: String::new(),
            settings_error: None,
            last_activity_ui_time: 0.0,
            last_frame_wall_unix: crate::login::unix_now(),
            last_frame_ui_time: 0.0,
        }
    }
}

impl AppLockUiState {
    /// Reset Settings -> Privacy passcode form drafts and inline validation error.
    pub(super) fn reset_settings_drafts(&mut self) {
        self.settings_action = AppLockSettingsAction::Idle;
        self.draft_current.clear();
        self.draft_new.clear();
        self.draft_confirm.clear();
        self.settings_error = None;
    }

    /// Scrub ephemeral unlock inputs, forgot-passcode confirmation, and plaintext settings drafts on lock.
    pub(super) fn clear_sensitive_on_lock(&mut self) {
        self.unlock_input.clear();
        self.unlock_error = None;
        self.confirm_forgot_open = false;
        self.focus_requested = true;
        self.reset_settings_drafts();
    }
}

/// Compute effective window focus, always treating a locked window as unfocused.
fn combine_effective_focus(os_focused: bool, app_locked: bool) -> bool {
    os_focused && !app_locked
}

/// Decide whether a lock trigger may lock the app given persisted config, lock state, and credentials.
fn should_trigger_lock_with_creds(
    cfg: &crate::app_lock::AppLockConfig,
    app_locked: bool,
    has_creds: bool,
) -> bool {
    !app_locked && cfg.enabled && has_creds
}

/// Refresh `last_activity_ui_time` when user input is observed in the current frame.
fn record_activity_if_input(last_activity_ui_time: &mut f64, now_ui: f64, has_user_input: bool) {
    if has_user_input {
        *last_activity_ui_time = now_ui;
    }
}

/// Format sender title and truncated 96-char preview for an incoming chat alert.
fn format_incoming_notification_text(
    thread_name: &str,
    is_group: bool,
    sender_raw: &str,
    text_raw: &str,
) -> (String, String) {
    let sender_label = if is_group && !sender_raw.is_empty() {
        format!("{sender_raw} · {thread_name}")
    } else {
        thread_name.to_string()
    };
    let preview_raw = text_raw.trim();
    let preview_short = if preview_raw.chars().count() > 96 {
        let s: String = preview_raw.chars().take(96).collect();
        format!("{s}…")
    } else if preview_raw.is_empty() {
        "[ Đính kèm / Nhãn dán ]".to_string()
    } else {
        preview_raw.to_string()
    };
    (sender_label, preview_short)
}

/// Apply lock-screen notification masking to `(title, body, avatar_url)` when active.
fn mask_chat_notification_payload(
    should_mask: bool,
    title: &str,
    body: &str,
    avt_url: Option<String>,
    unread_count: usize,
) -> (String, String, Option<String>) {
    let (masked_title, masked_body) = crate::app_lock::mask_notification_content(
        should_mask,
        should_mask,
        title,
        body,
        unread_count,
    );
    let masked_avt = if should_mask { None } else { avt_url };
    (masked_title, masked_body, masked_avt)
}

/// Format `status_msg` for an incoming VoIP call, hiding caller identity while locked.
fn incoming_call_status_text(
    app_locked: bool,
    resolved_name: &str,
    is_video: bool,
    en: bool,
) -> String {
    if app_locked {
        tr(
            en,
            "📲 Cuộc gọi đến — mở khoá để xem & trả lời",
            "📲 Incoming call — unlock to view & answer",
        )
        .to_string()
    } else if en {
        format!(
            "📲 Incoming {} call from {resolved_name}…",
            if is_video { "video" } else { "voice" }
        )
    } else {
        format!(
            "📲 Cuộc gọi {} đến từ {resolved_name}…",
            if is_video { "video" } else { "thoại" }
        )
    }
}

/// Decide whether the signed-in display name may appear in the custom title bar.
fn title_bar_shows_user_name(
    compact_title_bar: bool,
    is_logged_in: bool,
    app_locked: bool,
    user_name: &str,
) -> bool {
    !compact_title_bar && is_logged_in && !app_locked && !user_name.is_empty()
}

/// Decide whether the "Xem lịch sử đã lưu" button may appear in the custom title bar.
fn title_bar_shows_saved_history_btn(
    app_locked: bool,
    is_logged_in: bool,
    has_threads: bool,
) -> bool {
    !app_locked && !is_logged_in && has_threads
}

/// Decide whether the update status pill may appear in the custom title bar.
fn title_bar_shows_update_pill(
    app_locked: bool,
    has_update: bool,
    compact_title_bar: bool,
) -> bool {
    !app_locked && has_update && !compact_title_bar
}

/// Decide whether the Quick-Lock button appears in the custom title bar.
fn title_bar_shows_lock_button(
    app_locked: bool,
    has_session_or_saved_creds: bool,
    _enabled: bool,
) -> bool {
    !app_locked && has_session_or_saved_creds
}

/// Return whether standard floating toast overlays may render (suppressed while locked).
pub(super) fn toast_overlay_allows_standard_toast(app_locked: bool) -> bool {
    !app_locked
}

/// Mask toast text and scrub file-reveal metadata while lock-screen notification hiding is active.
fn prepare_toast_payload(
    app_locked: bool,
    hide_notifications_when_locked: bool,
    raw: String,
    reveal_path: Option<String>,
    en: bool,
) -> (String, Option<String>) {
    let masked = crate::app_lock::mask_toast_text(
        app_locked,
        hide_notifications_when_locked,
        tr(en, "Thông báo mới", "New notification"),
        raw,
    );
    let safe_reveal = if app_locked && hide_notifications_when_locked {
        None
    } else {
        reveal_path
    };
    (masked, safe_reveal)
}

/// Return true only when an active call overlay represents a live call (not a closed error dialog).
fn is_live_active_call(call: Option<&ActiveCallOverlay>) -> bool {
    call.is_some_and(|c| c.error_reason.is_none())
}

/// Build OS reaction notification `(title, body)` payloads, collapsing into one masked banner
/// when lock-screen notification hiding is active.
#[cfg(not(target_os = "windows"))]
fn reaction_os_notify_payloads(
    mask_notifications: bool,
    masked_reactions: &[(String, String, Option<String>, bool, String)],
) -> Vec<(String, String)> {
    if masked_reactions.is_empty() {
        return Vec::new();
    }
    if mask_notifications {
        vec![crate::app_lock::mask_notification_content(
            true,
            true,
            "",
            "",
            masked_reactions.len(),
        )]
    } else {
        masked_reactions
            .iter()
            .map(|(_, title, _, _, body)| (title.clone(), body.clone()))
            .collect()
    }
}

/// Right-side top-edge width reserved for title-bar control buttons in frameless resize hit-testing.
fn title_bar_controls_reserve_width(shows_lock_btn: bool) -> f32 {
    if shows_lock_btn {
        216.0
    } else {
        180.0
    }
}

#[derive(Clone, Debug)]
pub(super) struct MentionProfileSheet {
    pub uid: String,
    pub name: String,
    pub avatar: Option<String>,
    pub role_label: String,
    pub role_kind: String,
    pub is_group_context: bool,
}

pub struct ZaloGuiApp {
    dark_mode: bool,
    theme_dirty: bool,
    cached_palette: ThemePalette,

    is_logged_in: bool,
    user_name: String,
    user_uin: String,
    user_send2me_id: String,
    user_avatar: Option<String>,
    syncing_history: bool,
    /// UIN tài khoản đang dùng trước khi bấm "Thêm tài khoản mới" (#103):
    /// login screen hiện nút quay lại, Hủy → SwitchAccount về uin này.
    pub(crate) pending_add_account_uin: Option<String>,
    /// New incoming messages per inactive account, shown as badges in the account menu.
    pub(crate) background_unread: HashMap<String, usize>,
    /// Saved accounts listed in the account menu; refreshed when the menu opens so the
    /// directory scan stays off the per-frame path.
    pub(crate) account_menu_accounts: Vec<crate::account_manager::AccountProfile>,
    /// Cached flag indicating saved session credentials exist on disk, avoiding per-frame scans.
    has_saved_credentials_cached: bool,

    login_tab: LoginTab,
    phone_input: String,
    password_input: String,
    show_password: bool,
    login_in_progress: bool,
    login_status_msg: String,
    password_login_status: compose_state::PasswordLoginStatus,

    qr_texture: Option<TextureHandle>,
    qr_status: String,
    qr_ui_state: compose_state::QrUiState,

    threads: Vec<Thread>,
    /// Event ledger for reaction counts (see `reactions::ReactionInbox`).
    reaction_inbox: crate::reactions::ReactionInbox,
    selected_thread_index: usize,
    thread_filter: ThreadFilter,
    search_query: String,
    input_message: String,
    status_msg: String,
    /// Active voice recording bound to the originating `(account_uin, thread_id)` destination.
    pub(crate) voice_recorder: Option<(compose_state::RecordingDestination, crate::audio::VoiceRecorder)>,

    replying_to: Option<ChatMessage>,
    forward_msg: Option<ChatMessage>,
    forward_filter: String,
    forward_tab: u8,
    forward_category: Option<String>,
    forward_selected_ids: Vec<String>,
    forward_note: String,
    mention_profile_sheet: Option<MentionProfileSheet>,
    /// (thread id, message id) whose reaction list is open.
    reactions_dialog: Option<(String, String)>,
    /// Selected reaction type tab in that dialog (None = all).
    reactions_tab: Option<i32>,
    filter_starred_only: bool,
    pub(crate) typing_map: HashMap<String, (String, std::time::Instant)>,
    active_call: Option<ActiveCallOverlay>,
    image_viewer: Option<ImageViewerModal>,
    pub(crate) video_player: Option<VideoPlayerModal>,

    info_drawer_open: bool,
    sidebar_collapsed: bool,
    last_sidebar_rail: bool,
    /// Sidebar list cache (query, filter, len, fingerprint, selected, indices, msg_hits, at).
    /// Avoids re-filter+sort (~1300 threads) every repaint (#135).
    thread_list_cache: crate::gui::workspace::ThreadListCache,
    sidebar_db_search_query: String,
    sidebar_db_search_hits: Vec<crate::store::StoredMessage>,
    sidebar_db_search_inflight: Option<String>,
    /// LLM connection test result (transient, not persisted).
    llm_test_result: Option<String>,
    llm_test_pending: bool,
    profile_menu_open: bool,
    /// "Xoá dữ liệu tin nhắn cục bộ" is pending confirmation (#21).
    wipe_confirm_open: bool,
    /// "Đăng xuất" is pending confirmation (#130).
    pub(crate) logout_confirm_open: bool,
    toast_notice: Option<(String, std::time::Instant)>,
    /// Saved file shown by the current toast's "Mở thư mục" button, if any.
    toast_reveal_path: Option<String>,
    /// Rich corner notification popup for incoming messages
    incoming_popup: Option<IncomingPopupState>,
    phone_modal_open: bool,
    phone_modal_input: String,
    phone_lookup_gate: compose_state::AsyncRequestGate,
    phone_lookup_loading: bool,
    phone_lookup_result: Option<crate::chat::PhoneLookupResult>,
    phone_lookup_error: Option<String>,
    in_chat_search_open: bool,
    in_chat_search_query: String,
    in_chat_search_focus_pending: bool,
    in_chat_search_hit_pos: usize,
    in_chat_search_last_query: String,
    search_return_banner: Option<compose_state::SearchReturnState>,
    /// Picker chọn thời gian tin nhắn tự xoá ở thread header (local-only).
    vanish_picker_open: bool,
    // Sticker picker & image cache state
    sticker_picker_open: bool,
    sticker_tab: StickerTab,
    sticker_textures: HashMap<String, TextureHandle>,
    texture_lru: crate::media_resources::ResourceLru,
    last_frame_textures: HashSet<String>,
    loading_stickers: HashSet<String>,
    /// Tracks sticker/avatar/thumb URLs that failed to download: `(attempts, last_failed_at)`.
    failed_stickers: HashMap<String, (u8, std::time::Instant)>,
    /// Decoded non-call textures queued for bounded per-frame GPU upload.
    pending_texture_uploads: VecDeque<(String, egui::ColorImage)>,
    emoji_textures: HashMap<String, TextureHandle>,
    app_logo_texture: Option<TextureHandle>,
    sticker_store_packs: Vec<crate::chat::StickerPackInfo>,
    sticker_store_loading: bool,
    sticker_store_attempted: bool,
    sticker_store_filter: String,
    sticker_pack_items: HashMap<u64, Vec<crate::chat::StickerItem>>,
    loading_sticker_packs: HashSet<u64>,
    failed_sticker_packs: HashSet<u64>,
    pinned_sticker_packs: Vec<(u64, String)>,
    sticker_search_query: String,
    sticker_search_gate: compose_state::AsyncRequestGate,
    sticker_search_results: Vec<crate::chat::StickerItem>,
    sticker_search_error: Option<String>,
    sticker_search_loading: bool,
    last_sticker_search_dispatched: String,
    last_sticker_search_edit_at: std::time::Instant,
    sticker_suggest_keywords: HashSet<String>,
    composer_sticker_cache: HashMap<String, Vec<crate::chat::StickerItem>>,
    composer_sticker_loading: HashSet<String>,
    dismissed_sticker_suggest_for: String,
    last_composer_text: String,
    last_composer_edit_at: std::time::Instant,
    composer_sticker_selected: Option<usize>,
    composer_mention_selected: usize,
    composer_mention_targets: Vec<crate::chat::MentionTarget>,
    dismissed_mention_suggest_for: String,
    composer_focus_pending: bool,
    /// Recipient-bound coordinator for per-thread drafts, prep queues, edits, and retry payloads.
    pub(crate) compose: compose_state::ComposeCoordinator,
    /// Maps retried `op_id` back to the failed bubble's prior `client_message_id` for in-place reconciliation.
    pending_retry_cids: HashMap<u64, String>,
    unread_counts: HashMap<String, usize>,
    reaction_unread_counts: HashMap<String, usize>,
    /// Message IDs that have already triggered an unread bump/notification in this session (#146).
    notified_msg_ids: HashSet<String>,
    /// `(uin, banner progress)`: persisted so replayed reactions do not re-banner.
    reaction_banner_mark: (String, crate::reactions::BannerMark),
    link_metadata_cache: HashMap<String, crate::chat::LinkMetadata>,
    loading_link_previews: HashSet<String>,
    /// Tin đang chờ dịch (translate_request_key) → disable menu Dịch.
    translate_pending: HashSet<String>,
    /// Generation mới nhất của mỗi request dịch → bỏ stale completion.
    translate_generation: HashMap<String, u64>,
    dismissed_link_preview_for: String,
    friend_status_map: HashMap<String, crate::chat::FriendshipStatus>,
    pub(super) friend_ids: HashSet<String>,
    pub(super) friends_loaded: bool,
    pub(super) strangers_drawer_open: bool,
    probed_stranger_ids: HashSet<String>,
    checking_friend_status: HashSet<String>,
    group_members_map: HashMap<String, Vec<crate::chat::SidebarMember>>,
    fetching_group_members: HashSet<String>,
    group_member_search: String,
    /// Group Workspace: ghi chú đang sửa theo thread (thread_id → text).
    group_note_drafts: HashMap<String, String>,
    /// Thread đã nạp ghi chú từ SQLite (tránh đọc lại mỗi frame).
    group_note_loaded: HashSet<String>,
    /// Cached per-thread attachment reading opt-in for LLM/workspace UI.
    group_llm_privacy: HashMap<String, bool>,
    /// Lần sửa ghi chú cuối (thread_id → instant) để auto-save debounce ~1s.
    /// Giữ pending khi save fail → tick sau thử lại (không mất draft).
    group_note_edited_at: HashMap<String, std::time::Instant>,
    /// Mốc save fail gần nhất (thread_id → instant): debounce retry, tránh spam DB.
    group_note_save_retry_at: HashMap<String, std::time::Instant>,
    /// Trạng thái lưu ghi chú hiển thị dưới editor ("Đã lưu HH:MM" / "Đang lưu…").
    group_note_saved_label: HashMap<String, String>,
    /// Từ khóa mới đang nhập trong ô theo dõi (theo thread).
    group_watch_inputs: HashMap<String, String>,
    /// Cache keyword DB để render list (thread_id → keywords).
    group_watch_cache: HashMap<String, Vec<String>>,
    /// Stats nhóm đang hiển thị (thread_id → (fetched_at, stats)).
    group_stats_cache: HashMap<String, (std::time::Instant, crate::group_stats::GroupStats)>,
    /// Nhóm đang nạp note/watch async (tránh spawn trùng mỗi frame).
    group_note_loading: HashSet<String>,
    /// Nhóm nạp note/watch lỗi DB (thread_id → message): editor disable + nút thử lại.
    group_note_load_error: HashMap<String, String>,
    /// Nhóm đang tính stats async (tránh spawn trùng mỗi frame).
    group_stats_loading: HashSet<String>,
    /// Toast tóm tắt nhóm chờ hiển thị sau khi vẽ xong workspace (tránh borrow ui).
    group_summary_pending: Option<String>,
    /// Nhảy tới tin khớp chờ thực hiện sau khi vẽ xong workspace.
    group_jump_pending: Option<(String, String)>,
    /// Scripts per-thread: tab drawer (0 = list, 1 = editor), script đang sửa, draft code.
    script_tab: usize,
    script_list_cache: HashMap<String, Vec<crate::thread_script::ThreadScript>>,
    script_logs_cache: HashMap<String, Vec<crate::thread_script::ScriptLog>>,
    script_loading_threads: HashSet<String>,
    script_editing_id: Option<i64>,
    script_name_draft: String,
    script_trigger_draft: String,
    script_arg_draft: String,
    script_code_draft: String,
    script_output: String,
    /// Pending confirmation before permanently deleting a thread (`(idx, tid, name, is_group, last_msg_id)`).
    pending_delete_thread: Option<(usize, String, String, bool, String)>,
    /// Pending confirmation before leaving a group (`(idx, group_id, group_name)`).
    pub(crate) pending_leave_group: Option<(usize, String, String)>,
    /// Group poll cards (session-only), keyed by poll id.
    polls: HashMap<String, PollCardState>,
    /// Xem trước tài liệu (session-only): msg_id → text đã trích.
    doc_previews: HashMap<String, String>,
    /// msg_id đang tải xem trước (tránh gửi trùng mỗi frame).
    doc_preview_loading: HashSet<String>,
    /// Media URLs being saved to Downloads, so repeated clicks do not save duplicates.
    saving_media: HashSet<String>,
    /// msg_id xem trước lỗi (msg_id → message): hiện lỗi + cho thử lại.
    doc_preview_errors: HashMap<String, String>,
    /// Popup xem đầy đủ text tài liệu (msg_id, file_name, text).
    doc_viewer: Option<(String, String, String)>,
    user_online_map: HashMap<String, (bool, String)>,
    allow_quit: bool,
    #[cfg(windows)]
    windows_tray: Option<windows_tray::Tray>,
    #[cfg(windows)]
    windows_quit_deadline_secs: Option<f64>,
    #[cfg(windows)]
    windows_quit_ready: bool,
    startup_hide_state: StartupHideState,
    #[cfg(windows)]
    startup_orig_ex_style: Option<isize>,
    settings_modal_open: bool,
    settings_tab: SettingsTab,
    storage_media_expanded: bool,
    notification_authorization: crate::native_notifications::AuthorizationState,
    settings: AppSettings,
    update_checking: bool,
    update_downloading: bool,
    update_progress: Option<(u64, u64)>,
    update_status: String,
    update_info: Option<UpdateCheckResult>,
    update_modal_open: bool,
    update_banner_dismissed: bool,
    last_notified_update_version: Option<String>,
    dev_mode: bool,
    dev_panel_open: bool,
    dev_tab: DevTab,
    selected_log: Option<LogEntry>,
    scanner_findings: Vec<ScanFinding>,
    feed_modal_open: bool,
    feed_modal_tab: FeedModalTab,
    feed_target_uid: String,
    feed_loading_profile: bool,
    feed_profile: Option<crate::feed::SocialUserProfile>,
    feed_profile_error: Option<String>,
    feed_loading_avatars: bool,
    feed_avatars: Vec<crate::feed::FeedMedia>,
    feed_avatars_error: Option<String>,
    feed_loading_timeline: bool,
    feed_timeline_error: Option<String>,
    feed_items: Vec<crate::feed::FeedItem>,
    feed_friend_profiles: Vec<crate::feed::SocialUserProfile>,
    feed_search_query: String,
    feed_pkt_owner_id: String,
    feed_pkt_viewer_id: String,
    feed_pkt_tab: u32,
    feed_pkt_page: u32,
    feed_pkt_count: u32,
    contacts_view_open: bool,
    contacts_sub_tab: ContactsSubTab,
    contacts_search_query: String,
    contacts_sort_order: compose_state::ContactsSortOrder,
    contacts_filter: compose_state::ContactsPresenceFilter,
    schedule_editor: compose_state::ScheduleEditorState,
    delete_account_confirm: compose_state::DeleteAccountConfirmState,
    preferred_sidebar_w: f32,
    narrow_pane_showing_chat: bool,
    sidebar_search_focus_pending: bool,
    scheduled_items: Vec<crate::scheduler::ScheduledMessage>,
    phone_sync_progress: f32,
    phone_sync_status: String,
    /// Hộp "Đã lưu" toàn cục (WaveA2): modal + cache + draft ghi chú/hạn.
    pub(crate) saved_modal_open: bool,
    pub(crate) saved_items: Vec<crate::store::SavedItem>,
    pub(crate) saved_note_drafts: std::collections::HashMap<String, String>,
    pub(crate) saved_due_drafts: std::collections::HashMap<String, String>,
    /// Nháp composer theo hội thoại (WaveA1): thread_id → text. Persist SQLite bảng `drafts`.
    draft_map: HashMap<String, String>,
    /// reply_to đang treo theo hội thoại (WaveA1): thread_id → msg_id được trả lời.
    draft_reply_map: HashMap<String, String>,
    /// Thread đang có nháp (cache từ `list_draft_threads`, để vẽ badge "nháp") (WaveA1).
    draft_threads: HashSet<String>,
    /// Modal quản lý reminder + cache list (WaveA1).
    reminder_modal_open: bool,
    reminder_items: Vec<crate::store::ReminderItem>,
    /// Reminder tới giờ chờ click nhảy tới tin (toast click → QuoteJump) (WaveA1).
    reminder_due_pending: Vec<crate::store::ReminderItem>,
    /// Tin đang chọn nhắc (picker nhanh: thread_id, msg_id, preview) (WaveA1).
    remind_pick_msg: Option<(String, String, String)>,
    remind_custom_open: bool,
    remind_custom_input: String,
    /// Tin đang sửa (WaveA3): None = không sửa; Some = editor mở với text cũ.
    pub(crate) editing_message: Option<EditingMessage>,
    /// Lịch sử bản cũ đã nạp (msg_id → records) để vẽ modal (WaveA3).
    pub(crate) edit_history_cache: HashMap<String, Vec<crate::store::MessageEditRecord>>,
    /// Modal lịch sử sửa đang mở (msg_id, text hiện tại) (WaveA3).
    pub(crate) edit_history_open: Option<(String, String)>,
    /// Modal quản lý Chat Folders (WaveA3).
    pub(crate) folder_modal_open: bool,
    last_typing_sent_at: Option<(String, std::time::Instant)>,
    last_synced_icon_unread: Option<usize>,
    /// System-tray icon with an unread dot; `None` when the tray thread could not start.
    #[cfg(target_os = "linux")]
    tray: Option<tray::TrayHandle>,
    event_rx: Receiver<GuiEvent>,
    event_tx: Sender<GuiEvent>,
    /// (thread id, number of newest bubbles rendered) — see `CHAT_RENDER_STEP`.
    chat_render_window: (String, usize),
    quote_jump: Option<QuoteJump>,
    /// Twemoji textures painted over emoji glyphs at the end of each frame.
    color_emoji: color_emoji::ColorEmoji,
    ime_active: bool,
    ime_just_committed: bool,
    ime_is_cjk: bool,
    history_reached_start: HashSet<String>,
    /// Threads whose initial auto-hydration completed successfully; prevents repeated SQLite/HTTP work on 1-1 DMs.
    hydrated_threads: HashSet<String>,
    /// Threads with an in-flight auto-hydration request awaiting worker completion.
    hydrating_threads: HashSet<String>,
    /// Threads whose vanish timer was explicitly disabled by the user in this session;
    /// prevents stale in-flight history snapshots from re-enabling the timer during merge.
    vanish_user_disabled: HashSet<String>,
    force_scroll_to_bottom: bool,
    #[cfg(target_os = "windows")]
    win_hwnd: usize,
    #[cfg(target_os = "windows")]
    win_maximized: bool,
    #[cfg(target_os = "windows")]
    win_restore_rect: Option<WinRect>,
    #[cfg(target_os = "windows")]
    win_resize_drag: Option<WinResizeDrag>,
    #[cfg(target_os = "windows")]
    pub(super) win_post_notify_action: WinPostNotifyAction,
    /// Persisted application lock configuration loaded from `app_lock.json`.
    pub(super) app_lock_config: crate::app_lock::AppLockConfig,
    /// Whether the lock screen gate currently hides workspace and login content.
    pub(super) app_locked: bool,
    /// Ephemeral UI state for passcode entry, activity tracking, and settings drafts.
    pub(super) app_lock_ui: AppLockUiState,
    pub(super) unlocked_hidden_threads: HashSet<String>,
    pub(super) hidden_pin_modal: Option<HiddenPinModalState>,
    pub(super) hidden_pin_search_cache: (String, bool),
    pub(super) zalo_pc_detection: Option<crate::store::ZaloPcDetection>,
    pub(super) zalo_pc_copy_files: bool,
    pub(super) zalo_pc_migrating: bool,
    pub(super) zalo_pc_migrate_status: String,
    smooth_wheel: SmoothWheelState,
    pub(super) group_sender_gen: u64,
    pub(super) group_sender_cache: GroupSenderCache,
    pub(super) chat_row_heights: ChatRowHeightCache,
}

#[derive(Default, Clone, Debug)]
pub(super) struct SmoothWheelState {
    pending: Vec2,
    last_step_time: Option<f64>,
    last_cursor_pos: Option<Pos2>,
}

impl SmoothWheelState {
    pub(super) fn reset(&mut self) {
        self.pending = Vec2::ZERO;
        self.last_step_time = None;
    }

    pub(super) fn process_raw_input(
        &mut self,
        raw_input: &mut egui::RawInput,
        scroll_scale: f32,
        animations_enabled: bool,
    ) -> bool {
        if !animations_enabled {
            self.reset();
            if (scroll_scale - 1.0).abs() > f32::EPSILON {
                for event in &mut raw_input.events {
                    if let egui::Event::MouseWheel { delta, .. } = event {
                        *delta *= scroll_scale;
                    }
                }
            }
            return false;
        }

        let mut latest_cursor = self.last_cursor_pos;
        for event in &raw_input.events {
            if let egui::Event::PointerMoved(p) = event {
                latest_cursor = Some(*p);
            }
        }
        if let (Some(prev), Some(curr)) = (self.last_cursor_pos, latest_cursor) {
            if prev.distance_sq(curr) > 64.0 * 64.0 {
                self.pending = Vec2::ZERO;
            }
        }
        self.last_cursor_pos = latest_cursor;

        let mut modifiers_for_emit = egui::Modifiers::NONE;
        for event in &mut raw_input.events {
            if let egui::Event::MouseWheel {
                unit,
                delta,
                modifiers,
            } = event
            {
                if modifiers.ctrl || modifiers.command || modifiers.alt {
                    self.reset();
                    continue;
                }
                modifiers_for_emit = *modifiers;
                match *unit {
                    egui::MouseWheelUnit::Point => {
                        *delta *= scroll_scale;
                    }
                    egui::MouseWheelUnit::Line => {
                        let target = *delta * (44.0 * scroll_scale);
                        if (self.pending.x * target.x) < 0.0 {
                            self.pending.x = 0.0;
                        }
                        if (self.pending.y * target.y) < 0.0 {
                            self.pending.y = 0.0;
                        }
                        self.pending += target;
                        *delta = Vec2::ZERO;
                    }
                    egui::MouseWheelUnit::Page => {
                        let target = *delta * (320.0 * scroll_scale);
                        if (self.pending.x * target.x) < 0.0 {
                            self.pending.x = 0.0;
                        }
                        if (self.pending.y * target.y) < 0.0 {
                            self.pending.y = 0.0;
                        }
                        self.pending += target;
                        *delta = Vec2::ZERO;
                    }
                }
            }
        }

        raw_input.events.retain(|ev| {
            !matches!(ev, egui::Event::MouseWheel { delta, .. } if *delta == Vec2::ZERO)
        });

        if self.pending.length_sq() < 0.16 {
            self.reset();
            return false;
        }

        let dt = match (raw_input.time, self.last_step_time) {
            (Some(now), Some(prev)) if now > prev => ((now - prev) as f32).clamp(1.0 / 360.0, 0.05),
            _ => 1.0 / 240.0,
        };
        self.last_step_time = raw_input.time;
        let factor = 1.0 - (-28.0_f32 * dt).exp();
        let step = if self.pending.length_sq() < 0.64 {
            self.pending
        } else {
            self.pending * factor
        };
        self.pending -= step;
        if step != Vec2::ZERO {
            raw_input.events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: step,
                modifiers: modifiers_for_emit,
            });
        }
        if self.pending.length_sq() < 0.16 {
            self.reset();
            false
        } else {
            true
        }
    }
}

#[derive(Default)]
pub(super) struct GroupSenderCache {
    pub(super) gen: u64,
    pub(super) thread_id: String,
    pub(super) avatar_by_key: std::sync::Arc<HashMap<String, String>>,
    pub(super) name_by_uid: std::sync::Arc<HashMap<String, String>>,
}

#[derive(Default)]
pub(super) struct ChatRowHeightCache {
    pub(super) thread_id: String,
    pub(super) msg_count: usize,
    pub(super) width_bucket: u32,
    pub(super) ppp_bits: u32,
    pub(super) font_family: String,
    pub(super) dark_mode: bool,
    pub(super) md_flags: u8,
    pub(super) entries: HashMap<usize, (u64, f32)>,
}

#[derive(Clone, Debug)]
pub(super) enum HiddenPinAction {
    Setup,
    Change,
    Disable,
    ResetAll,
    UnlockThread {
        idx: usize,
        thread_id: String,
        is_group: bool,
    },
    UnhideThread {
        thread_id: String,
        is_group: bool,
    },
}

#[derive(Clone, Debug)]
pub(super) struct HiddenPinModalState {
    pub(super) action: HiddenPinAction,
    pub(super) current_pin: String,
    pub(super) new_pin: String,
    pub(super) confirm_pin: String,
    pub(super) error: Option<String>,
    pub(super) focus_pending: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum LoginTab {
    QrCode,
    Password,
}

#[derive(Debug, PartialEq, Eq)]
enum DevTab {
    Logs,
    Scanner,
    CryptoState,
    FeedPacket,
}

/// Every user-visible string in `threads` (names + message bodies), for font coverage checks.
fn thread_texts(threads: &[Thread]) -> impl Iterator<Item = &str> {
    threads.iter().flat_map(|t| {
        std::iter::once(t.name.as_str()).chain(t.messages.iter().map(|m| m.text.as_str()))
    })
}

/// Coordinates hiding the root window immediately after `eframe`'s first-frame `set_visible(true)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StartupHideState {
    Inactive,
    AwaitFirstPresent,
    ReadyToPark { retries: u8 },
}

impl StartupHideState {
    const MAX_TRAY_RETRIES: u8 = 15;

    fn is_active(self) -> bool {
        !matches!(self, Self::Inactive)
    }

    fn advance_first_frame(&mut self) -> bool {
        if matches!(*self, Self::AwaitFirstPresent) {
            *self = Self::ReadyToPark { retries: 0 };
            true
        } else {
            false
        }
    }

    fn record_retry_or_exhaust(&mut self) -> bool {
        match *self {
            Self::ReadyToPark { retries } if retries < Self::MAX_TRAY_RETRIES => {
                *self = Self::ReadyToPark {
                    retries: retries + 1,
                };
                true
            }
            _ => {
                *self = Self::Inactive;
                false
            }
        }
    }
}

impl ZaloGuiApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        mut session: Session,
        dev_mode: bool,
        initial_threads: Vec<Thread>,
        start_hidden: bool,
    ) -> Self {
        let mut loaded_settings = AppSettings::load();
        loaded_settings.auto_start_hidden = crate::autostart::is_enabled();
        if loaded_settings.auto_start_hidden {
            let _ = crate::autostart::refresh_if_stale();
        }
        setup_custom_fonts_with_choice(&cc.egui_ctx, &loaded_settings.font_family);
        let safe_scale = loaded_settings.normalized_font_scale();
        cc.egui_ctx.set_zoom_factor(safe_scale);
        if session.proxy_url.is_none() && !loaded_settings.proxy_url.trim().is_empty() {
            let _ = session.set_proxy(Some(&loaded_settings.proxy_url));
        } else if let Some(ref p) = session.proxy_url {
            if loaded_settings.proxy_url.trim().is_empty() {
                loaded_settings.proxy_url = p.clone();
            }
        }
        crate::media::set_selected_mic_device(&loaded_settings.selected_mic_device);
        crate::media::set_selected_camera_device(&loaded_settings.selected_camera_device);
        crate::media::set_mic_gain_percent(loaded_settings.mic_gain_percent);
        crate::session::set_privacy_blocker(
            loaded_settings.block_typing,
            loaded_settings.block_delivered,
            loaded_settings.block_seen,
        );
        let dark_mode = resolve_dark_mode(&loaded_settings.theme_mode, &cc.egui_ctx);
        let mut initial_palette = ThemePalette::load_with_custom_override(dark_mode);
        initial_palette.apply_custom_colors(
            loaded_settings.custom_primary_color.as_deref(),
            loaded_settings.custom_accent_color.as_deref(),
            loaded_settings.custom_bubble_out_bg.as_deref(),
            loaded_settings.custom_bubble_in_bg.as_deref(),
        );
        initial_palette.apply_to_ctx_with_anim(
            &cc.egui_ctx,
            loaded_settings.animations_enabled,
            loaded_settings.normalized_animation_speed(),
        );

        let (tx, rx) = channel();

        // A session the server already refused is not "logged in": jump straight to the
        // login prompt instead of re-testing it (#21).
        let is_logged_in = session.login.is_some() && !session.is_expired_marked();
        let (user_name, user_uin, user_send2me_id, user_avatar) = session
            .login
            .as_ref()
            .map(|l| {
                (
                    l.display_name.clone(),
                    l.uin.clone(),
                    l.send2me_id.clone(),
                    if l.avatar.is_empty() {
                        None
                    } else {
                        Some(l.avatar.clone())
                    },
                )
            })
            .unwrap_or_default();

        // Media written from the first frame on must land in this account's cache.
        crate::account_manager::set_active_uin(&user_uin);

        // main() already read threads_cache.json and hydrated it from SQLite; reading, merging,
        // hydrating and rewriting the cache again here doubled startup I/O.
        let mut threads = initial_threads;
        crate::chat::migrate_legacy_cloud_thread(&mut threads, &user_send2me_id);
        let now_ts = crate::login::unix_now() as i64;
        crate::unread::reconcile_muted_threads_with_threads(
            &mut loaded_settings.muted_threads,
            &threads,
            now_ts,
        );
        for t in threads.iter_mut() {
            crate::unread::apply_muted_settings_to_thread(
                &loaded_settings.muted_threads,
                t,
                now_ts,
            );
        }
        crate::chat::deduplicate_threads(&mut threads, None);
        if let Ok(mut watch) = VANISH_THREADS.lock() {
            watch.clear();
            watch.extend(
                threads
                    .iter()
                    .filter(|t| t.vanish.as_ref().is_some_and(|v| v.enabled()))
                    .map(|t| t.id.clone()),
            );
        }
        let (initial_friend_ids, initial_friends_loaded) =
            match crate::chat::load_friend_ids_cache_for(&user_uin) {
                Some(ids) => (ids.into_iter().collect::<HashSet<String>>(), true),
                None => (HashSet::new(), false),
            };
        let empty_status_map = HashMap::new();
        let selected_thread_index = threads
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                !loaded_settings.hidden_threads.contains(&t.id)
                    && !t.presentation.hidden
                    && !crate::chat::is_oa_thread(t)
                    && !crate::chat::is_stranger_thread(
                        t,
                        &initial_friend_ids,
                        initial_friends_loaded,
                        &user_uin,
                        &empty_status_map,
                    )
            })
            .max_by_key(|(_, t)| t.messages.last().map(|m| m.ts).unwrap_or(0))
            .or_else(|| {
                threads
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| {
                        !loaded_settings.hidden_threads.contains(&t.id) && !t.presentation.hidden
                    })
                    .max_by_key(|(_, t)| t.messages.last().map(|m| m.ts).unwrap_or(0))
            })
            .or_else(|| {
                threads
                    .iter()
                    .enumerate()
                    .max_by_key(|(_, t)| t.messages.last().map(|m| m.ts).unwrap_or(0))
            })
            .map(|(idx, _)| idx)
            .unwrap_or(0);
        let cfg_res = crate::app_lock::AppLockConfig::load_default();
        let has_creds = crate::account_manager::has_any_saved_credentials();
        let initial_saved_accounts = crate::account_manager::list_saved_accounts(&user_uin);
        let (start_locked, corrupted) =
            crate::app_lock::should_lock_on_startup(&cfg_res, has_creds);
        let app_lock_config = cfg_res.ok().flatten().unwrap_or_default();
        worker::set_idle_lock_timeout_secs(if app_lock_config.enabled {
            app_lock_config.idle_timeout_secs
        } else {
            0
        });

        let initial_en = crate::gui::theme::is_english(&loaded_settings.language);
        crate::i18n::set_english(initial_en);
        #[cfg(target_os = "windows")]
        let (initial_win_hwnd, initial_startup_ex_style) = {
            let hwnd = win32_frameless::find_window_hwnd();
            let _ = win32_frameless::install_frameless_subclass(hwnd);
            let orig_ex = if start_hidden {
                win32_frameless::begin_startup_stealth(hwnd)
            } else {
                None
            };
            (hwnd, orig_ex)
        };
        let app = Self {
            dark_mode,
            theme_dirty: false,
            cached_palette: initial_palette,
            is_logged_in,
            user_name,
            user_uin,
            user_send2me_id,
            user_avatar,
            syncing_history: false,
            pending_add_account_uin: None,
            background_unread: HashMap::new(),
            account_menu_accounts: initial_saved_accounts,
            has_saved_credentials_cached: has_creds,
            login_tab: LoginTab::QrCode,
            phone_input: String::new(),
            password_input: String::new(),
            show_password: false,
            login_in_progress: false,
            login_status_msg: String::new(),
            password_login_status: compose_state::PasswordLoginStatus::Idle,
            qr_texture: None,
            qr_status: tr(
                initial_en,
                "Đang tạo mã QR đăng nhập…",
                "Generating login QR code…",
            )
            .into(),
            qr_ui_state: compose_state::QrUiState::Loading,
            threads,
            reaction_inbox: crate::reactions::ReactionInbox::default(),

            selected_thread_index,            thread_filter: ThreadFilter::All,
            search_query: String::new(),
            input_message: String::new(),
            voice_recorder: None,
            replying_to: None,
            forward_msg: None,
            forward_filter: String::new(),
            forward_tab: 0,
            forward_category: None,
            forward_selected_ids: Vec::new(),
            forward_note: String::new(),
            mention_profile_sheet: None,
            reactions_dialog: None,
            reactions_tab: None,
            filter_starred_only: false,
            typing_map: HashMap::new(),
            active_call: None,
            image_viewer: None,
            video_player: None,
            status_msg: tr(initial_en, "Trực tuyến · Sẵn sàng", "Online · Ready").into(),
            info_drawer_open: loaded_settings.info_drawer_open,
            sidebar_collapsed: false,
            last_sidebar_rail: false,
            thread_list_cache: None,
            sidebar_db_search_query: String::new(),
            sidebar_db_search_hits: Vec::new(),
            sidebar_db_search_inflight: None,
            llm_test_result: None,
            llm_test_pending: false,
            profile_menu_open: false,
            wipe_confirm_open: false,
            logout_confirm_open: false,
            toast_notice: None,
            toast_reveal_path: None,
            incoming_popup: None,
            phone_modal_open: false,
            phone_modal_input: String::new(),
            phone_lookup_gate: compose_state::AsyncRequestGate::default(),
            phone_lookup_loading: false,
            phone_lookup_result: None,
            phone_lookup_error: None,
            in_chat_search_open: false,
            in_chat_search_query: String::new(),
            in_chat_search_focus_pending: false,
            in_chat_search_hit_pos: 0,
            in_chat_search_last_query: String::new(),
            search_return_banner: None,
            vanish_picker_open: false,
            sticker_picker_open: false,
            sticker_tab: StickerTab::Popular,
            sticker_textures: HashMap::new(),
            texture_lru: crate::media_resources::ResourceLru::new(64 * 1024 * 1024),
            last_frame_textures: HashSet::new(),
            loading_stickers: HashSet::new(),
            failed_stickers: HashMap::new(),
            pending_texture_uploads: VecDeque::new(),
            emoji_textures: load_default_emoji_textures(&cc.egui_ctx),
            app_logo_texture: load_app_logo_texture(&cc.egui_ctx),
            sticker_store_packs: Vec::new(),
            sticker_store_loading: false,
            sticker_store_attempted: false,
            sticker_store_filter: String::new(),
            sticker_pack_items: FEATURED_PACK_TABS
                .iter()
                .filter_map(|&(cid, _)| builtin_pack_stickers(cid).map(|items| (cid, items)))
                .collect(),
            loading_sticker_packs: HashSet::new(),
            failed_sticker_packs: HashSet::new(),
            pinned_sticker_packs: FEATURED_PACK_TABS
                .iter()
                .map(|&(cid, title)| (cid, title.to_string()))
                .collect(),
            sticker_search_query: String::new(),
            sticker_search_gate: compose_state::AsyncRequestGate::default(),
            sticker_search_results: Vec::new(),
            sticker_search_error: None,
            sticker_search_loading: false,
            last_sticker_search_dispatched: String::new(),
            last_sticker_search_edit_at: std::time::Instant::now(),
            sticker_suggest_keywords: HashSet::new(),
            composer_sticker_cache: HashMap::new(),
            composer_sticker_loading: HashSet::new(),
            dismissed_sticker_suggest_for: String::new(),
            last_composer_text: String::new(),
            last_composer_edit_at: std::time::Instant::now(),
            composer_sticker_selected: None,
            composer_mention_selected: 0,
            composer_mention_targets: Vec::new(),
            dismissed_mention_suggest_for: String::new(),
            composer_focus_pending: false,
            compose: compose_state::ComposeCoordinator::default(),
            pending_retry_cids: HashMap::new(),
            unread_counts: HashMap::new(),
            reaction_unread_counts: HashMap::new(),
            notified_msg_ids: HashSet::new(),
            reaction_banner_mark: (String::new(), Default::default()),
            link_metadata_cache: HashMap::new(),
            loading_link_previews: HashSet::new(),
            translate_pending: HashSet::new(),
            translate_generation: HashMap::new(),
            dismissed_link_preview_for: String::new(),
            friend_status_map: HashMap::new(),
            friend_ids: initial_friend_ids,
            friends_loaded: initial_friends_loaded,
            strangers_drawer_open: false,
            probed_stranger_ids: HashSet::new(),
            checking_friend_status: HashSet::new(),
            group_members_map: HashMap::new(),
            fetching_group_members: HashSet::new(),
            group_member_search: String::new(),
            group_note_drafts: HashMap::new(),
            group_note_loaded: HashSet::new(),
            group_llm_privacy: HashMap::new(),
            group_note_edited_at: HashMap::new(),
            group_note_save_retry_at: HashMap::new(),
            group_note_saved_label: HashMap::new(),
            group_watch_inputs: HashMap::new(),
            group_watch_cache: HashMap::new(),
            group_stats_cache: HashMap::new(),
            group_note_loading: HashSet::new(),
            group_note_load_error: HashMap::new(),
            group_stats_loading: HashSet::new(),
            group_summary_pending: None,
            group_jump_pending: None,
            script_tab: 0,
            script_list_cache: HashMap::new(),
            script_logs_cache: HashMap::new(),
            script_loading_threads: HashSet::new(),
            script_editing_id: None,
            script_name_draft: String::new(),
            script_trigger_draft: "manual".to_string(),
            script_arg_draft: String::new(),
            script_code_draft: String::new(),
            script_output: String::new(),
            pending_delete_thread: None,
            pending_leave_group: None,
            polls: HashMap::new(),
            doc_previews: HashMap::new(),
            doc_preview_loading: HashSet::new(),
            saving_media: HashSet::new(),
            doc_preview_errors: HashMap::new(),
            doc_viewer: None,
            user_online_map: HashMap::new(),
            allow_quit: false,
            #[cfg(windows)]
            windows_tray: None,
            #[cfg(windows)]
            windows_quit_deadline_secs: None,
            #[cfg(windows)]
            windows_quit_ready: false,
            startup_hide_state: if start_hidden {
                StartupHideState::AwaitFirstPresent
            } else {
                StartupHideState::Inactive
            },
            #[cfg(windows)]
            startup_orig_ex_style: initial_startup_ex_style,
            settings_modal_open: false,
            settings_tab: SettingsTab::General,
            storage_media_expanded: false,
            notification_authorization: Default::default(),
            settings: loaded_settings,
            update_checking: false,
            update_downloading: false,
            update_progress: None,
            update_status: String::new(),
            update_info: None,
            update_modal_open: false,
            update_banner_dismissed: false,
            last_notified_update_version: None,
            dev_mode,
            dev_panel_open: false,
            dev_tab: DevTab::Logs,
            selected_log: None,
            scanner_findings: Vec::new(),
            feed_modal_open: false,
            feed_modal_tab: FeedModalTab::Profile,
            feed_target_uid: String::new(),
            feed_loading_profile: false,
            feed_profile: None,
            feed_profile_error: None,
            feed_loading_avatars: false,
            feed_avatars: Vec::new(),
            feed_avatars_error: None,
            feed_loading_timeline: false,
            feed_timeline_error: None,
            feed_items: Vec::new(),
            feed_friend_profiles: Vec::new(),
            feed_search_query: String::new(),
            feed_pkt_owner_id: String::new(),
            feed_pkt_viewer_id: String::new(),
            feed_pkt_tab: 0,
            feed_pkt_page: 1,
            feed_pkt_count: 20,
            contacts_view_open: false,
            contacts_sub_tab: ContactsSubTab::Friends,
            contacts_search_query: String::new(),
            contacts_sort_order: compose_state::ContactsSortOrder::NameAsc,
            contacts_filter: compose_state::ContactsPresenceFilter::All,
            schedule_editor: compose_state::ScheduleEditorState::default(),
            delete_account_confirm: compose_state::DeleteAccountConfirmState::default(),
            preferred_sidebar_w: 300.0,
            narrow_pane_showing_chat: true,
            sidebar_search_focus_pending: false,
            scheduled_items: Vec::new(),
            phone_sync_progress: 0.0,
            phone_sync_status: String::new(),
            saved_modal_open: false,
            saved_items: Vec::new(),
            saved_note_drafts: std::collections::HashMap::new(),
            saved_due_drafts: std::collections::HashMap::new(),
            draft_map: HashMap::new(),
            draft_reply_map: HashMap::new(),
            draft_threads: HashSet::new(),
            reminder_modal_open: false,
            reminder_items: Vec::new(),
            reminder_due_pending: Vec::new(),
            remind_pick_msg: None,
            remind_custom_open: false,
            remind_custom_input: String::new(),
            editing_message: None,
            edit_history_cache: HashMap::new(),
            edit_history_open: None,
            folder_modal_open: false,
            last_typing_sent_at: None,
            last_synced_icon_unread: None,
            #[cfg(target_os = "linux")]
            tray: tray::spawn(cc.egui_ctx.clone()),
            event_rx: rx,
            event_tx: tx.clone(),
            chat_render_window: (String::new(), CHAT_RENDER_STEP),
            quote_jump: None,
            color_emoji: Default::default(),
            ime_active: false,
            ime_just_committed: false,
            ime_is_cjk: false,
            history_reached_start: HashSet::new(),
            hydrated_threads: HashSet::new(),
            hydrating_threads: HashSet::new(),
            vanish_user_disabled: HashSet::new(),
            force_scroll_to_bottom: false,
            #[cfg(target_os = "windows")]
            win_hwnd: initial_win_hwnd,
            #[cfg(target_os = "windows")]
            win_maximized: false,
            #[cfg(target_os = "windows")]
            win_restore_rect: None,
            #[cfg(target_os = "windows")]
            win_resize_drag: None,
            #[cfg(target_os = "windows")]
            win_post_notify_action: WinPostNotifyAction::None,
            app_lock_config,
            app_locked: start_locked,
            app_lock_ui: AppLockUiState {
                focus_requested: start_locked && !start_hidden,
                corrupted_config: corrupted,
                ..Default::default()
            },
            unlocked_hidden_threads: HashSet::new(),
            hidden_pin_modal: None,
            hidden_pin_search_cache: (String::new(), false),
            zalo_pc_detection: None,
            zalo_pc_copy_files: true,
            zalo_pc_migrating: false,
            zalo_pc_migrate_status: String::new(),
            smooth_wheel: SmoothWheelState::default(),
            group_sender_gen: 1,
            group_sender_cache: GroupSenderCache::default(),
            chat_row_heights: ChatRowHeightCache::default(),
        };
        let mut app = app;
        let _ = app.reload_custom_sticker_packs();

        // Clean up any leftover `.old` executable from a previous in-place self-update
        if let Ok(exe_path) = std::env::current_exe() {
            let old_path = exe_path.with_extension("exe.old");
            let _ = std::fs::remove_file(&old_path);
            let old_unix = exe_path.with_extension("old");
            let _ = std::fs::remove_file(&old_unix);
        }

        app.publish_known_threads();
        let gui_tx = GuiTx {
            tx,
            ctx: cc.egui_ctx.clone(),
        };
        #[cfg(windows)]
        worker::start_settings_writer(&gui_tx);
        spawn_session_worker(session, gui_tx, cc.egui_ctx.clone());
        ensure_cjk_font(&cc.egui_ctx, thread_texts(&app.threads));

        if let Some(wtx) = WORKER_TX.get() {
            if is_logged_in {
                let _ = wtx.send(WorkerCmd::RefreshThreads);
                app.refresh_scheduled_items();
                app.refresh_draft_reminder_cache();
            } else {
                let _ = wtx.send(WorkerCmd::RequestQr);
            }
            let _ = wtx.send(WorkerCmd::CheckForUpdates { silent: true });
        }
        if start_hidden {
            cc.egui_ctx.request_repaint();
        }
        app
    }
}

/// Apply an authoritative server mute snapshot to `muted_threads` and all open threads,
/// matching group and DM ID prefixes consistently.
pub(crate) fn apply_mute_snapshot_to_state(
    muted_threads: &mut HashMap<String, i64>,
    threads: &mut [Thread],
    mut mute_map: HashMap<String, i64>,
    now_ts: i64,
) {
    crate::unread::normalize_muted_threads(&mut mute_map, now_ts);
    *muted_threads = mute_map;
    for t in threads {
        if let Some(until) =
            crate::unread::active_mute_until(muted_threads, &t.id, t.is_group, now_ts)
        {
            t.presentation.muted = true;
            t.unread.muted = true;
            t.unread.muted_until = (until > 0).then_some(until);
        } else {
            t.presentation.muted = false;
            t.unread.muted = false;
            t.unread.muted_until = None;
        }
        t.unread.settings_fresh = true;
        t.unread.fresh = true;
    }
}

/// Apply real-time mute/unmute control events to `muted_threads` and matching threads.
pub(crate) fn apply_mute_events_to_state(
    muted_threads: &mut HashMap<String, i64>,
    threads: &mut [Thread],
    events: Vec<crate::chat::MuteControlEvent>,
) -> bool {
    let mut changed = false;
    for ev in events {
        if ev.muted {
            let until_val = ev
                .settings_until
                .unwrap_or_else(|| ev.muted_until.unwrap_or(-1));
            crate::unread::set_muted_thread(muted_threads, &ev.thread_id, ev.is_group, until_val);
        } else {
            crate::unread::clear_muted_thread(muted_threads, &ev.thread_id, ev.is_group);
        }
        for t in threads.iter_mut().filter(|t| {
            t.is_group == ev.is_group
                && crate::unread::mute_key_matches(&ev.thread_id, &t.id, t.is_group)
        }) {
            t.presentation.muted = ev.muted;
            t.unread.muted = ev.muted;
            t.unread.muted_until = ev.muted_until;
            t.unread.settings_fresh = true;
            t.unread.fresh = true;
        }
        changed = true;
    }
    changed
}

/// Maximum retries after an initial sticker/image download failure (1 initial + 2 retries = 3 attempts).
const MAX_STICKER_FETCH_ATTEMPTS: u8 = 3;
/// Cooldown window before retrying a failed sticker/image download.
const STICKER_RETRY_COOLDOWN: Duration = Duration::from_secs(30);

/// Returns `true` when `key` has not exceeded retry limits and its cooldown elapsed.
pub(crate) fn can_attempt_sticker_fetch(
    failures: &HashMap<String, (u8, std::time::Instant)>,
    key: &str,
    now: std::time::Instant,
) -> bool {
    match failures.get(key) {
        None => true,
        Some(&(attempts, last_fail)) => {
            attempts < MAX_STICKER_FETCH_ATTEMPTS
                && now.saturating_duration_since(last_fail) >= STICKER_RETRY_COOLDOWN
        }
    }
}

/// Canonical cache key for photo/link thumbnails so `.jxl` and `.jpg` variants share one texture and cache file.
pub(crate) fn thumb_cache_key(url: &str) -> String {
    let canonical = crate::store::jxl_to_jpg_url(url);
    format!("thumb_{}", crate::crypto::md5_hex(&canonical))
}

/// Returns `true` when `key` has reached `MAX_STICKER_FETCH_ATTEMPTS`.
pub(crate) fn is_sticker_fetch_exhausted(
    failures: &HashMap<String, (u8, std::time::Instant)>,
    key: &str,
) -> bool {
    failures
        .get(key)
        .is_some_and(|&(attempts, _)| attempts >= MAX_STICKER_FETCH_ATTEMPTS)
}

/// Records a sticker/image fetch failure with timestamp and capped attempt count.
pub(crate) fn record_sticker_fetch_failure(
    failures: &mut HashMap<String, (u8, std::time::Instant)>,
    key: &str,
    now: std::time::Instant,
) {
    let entry = failures.entry(key.to_string()).or_insert((0, now));
    entry.0 = entry.0.saturating_add(1);
    entry.1 = now;
}

/// Maximum decoded non-call textures uploaded per frame so bulk arrivals never hitch the UI thread.
pub(crate) const MAX_TEXTURE_UPLOADS_PER_FRAME: usize = 12;

/// Returns `true` when `key` belongs to live call video/audio-overlay frames uploaded immediately.
pub(crate) fn is_call_texture_key(key: &str) -> bool {
    key.starts_with("call_")
}

/// Handles a failed download, marking `permanent` failures exhausted immediately.
pub(crate) fn handle_sticker_fetch_failure_ex(
    loading: &mut HashSet<String>,
    failures: &mut HashMap<String, (u8, std::time::Instant)>,
    key: &str,
    now: std::time::Instant,
    permanent: bool,
) -> bool {
    if is_call_texture_key(key) {
        loading.remove(key);
        return key.starts_with("call_remote_video");
    }
    if permanent {
        failures.insert(key.to_string(), (MAX_STICKER_FETCH_ATTEMPTS, now));
        return false;
    }
    record_sticker_fetch_failure(failures, key, now);
    false
}

/// Releases cooled non-call failed keys from `loading` when retries remain, leaving exhausted keys blocked.
pub(crate) fn release_cooled_failed_stickers_with_elapsed<F>(
    loading: &mut HashSet<String>,
    failures: &HashMap<String, (u8, std::time::Instant)>,
    mut elapsed_fn: F,
) where
    F: FnMut(std::time::Instant) -> Duration,
{
    loading.retain(|key| match failures.get(key.as_str()) {
        None => true,
        Some(&(attempts, last_fail)) => {
            attempts >= MAX_STICKER_FETCH_ATTEMPTS || elapsed_fn(last_fail) < STICKER_RETRY_COOLDOWN
        }
    });
}

/// Enqueues a decoded texture upload, replacing any stale queued payload for the same `key`.
pub(crate) fn push_pending_texture_upload<T>(
    queue: &mut VecDeque<(String, T)>,
    key: String,
    payload: T,
) {
    if let Some((_, existing)) = queue.iter_mut().find(|(k, _)| k == &key) {
        *existing = payload;
        return;
    }
    queue.push_back((key, payload));
}

/// Drains at most `limit` queued uploads and returns whether additional items remain queued.
pub(crate) fn take_pending_upload_batch<T>(
    queue: &mut VecDeque<(String, T)>,
    limit: usize,
) -> (Vec<(String, T)>, bool) {
    let take_n = queue.len().min(limit);
    let mut batch = Vec::with_capacity(take_n);
    for _ in 0..take_n {
        if let Some(item) = queue.pop_front() {
            batch.push(item);
        }
    }
    (batch, !queue.is_empty())
}

/// Stores an uploaded texture in the cache and marks it live for the current frame before LRU eviction.
pub(super) fn install_uploaded_texture<T>(
    textures: &mut HashMap<String, T>,
    texture_lru: &mut crate::media_resources::ResourceLru,
    last_frame_textures: &mut HashSet<String>,
    loading_stickers: &mut HashSet<String>,
    key: String,
    tex: T,
    bytes: u64,
    protect_call_frame: bool,
) {
    loading_stickers.remove(&key);
    last_frame_textures.insert(key.clone());
    insert_texture_with_lru(
        textures,
        texture_lru,
        last_frame_textures,
        key,
        tex,
        bytes,
        protect_call_frame,
    );
}

thread_local! {
    static FRAME_TOUCHED_TEXTURES: std::cell::RefCell<HashSet<String>> =
        std::cell::RefCell::new(HashSet::new());
}

pub(crate) fn mark_texture_used(key: &str) {
    FRAME_TOUCHED_TEXTURES.with(|cell| {
        if let Ok(mut set) = cell.try_borrow_mut() {
            set.insert(key.to_owned());
        }
    });
}

fn drain_frame_touched_textures() -> HashSet<String> {
    FRAME_TOUCHED_TEXTURES.with(|cell| {
        cell.try_borrow_mut()
            .map(|mut set| std::mem::take(&mut *set))
            .unwrap_or_default()
    })
}

pub(super) const CALL_REMOTE_VIDEO_KEYS: [&str; 6] = [
    "call_remote_video",
    "call_remote_video_1",
    "call_remote_video_2",
    "call_remote_video_3",
    "call_remote_video_4",
    "call_remote_video_5",
];

/// Inserts or replaces a texture in both `textures` and `texture_lru`, protecting active call
/// video frames from same-batch eviction before their first paint in `render_call_overlay`.
pub(super) fn insert_texture_with_lru<T>(
    textures: &mut HashMap<String, T>,
    texture_lru: &mut crate::media_resources::ResourceLru,
    last_frame_textures: &mut HashSet<String>,
    key: String,
    tex: T,
    bytes: u64,
    protect_call_frame: bool,
) {
    textures.insert(key.clone(), tex);
    if protect_call_frame && key.starts_with("call_") {
        mark_texture_used(&key);
        last_frame_textures.insert(key.clone());
    }
    for evicted_key in texture_lru.insert_protecting(key, bytes, last_frame_textures) {
        textures.remove(&evicted_key);
    }
}

/// Removes a cached texture from `textures`, `texture_lru`, and `last_frame_textures`.
pub(super) fn remove_cached_texture<T>(
    textures: &mut HashMap<String, T>,
    texture_lru: &mut crate::media_resources::ResourceLru,
    last_frame_textures: &mut HashSet<String>,
    key: &str,
) {
    textures.remove(key);
    texture_lru.remove(key);
    last_frame_textures.remove(key);
}

/// Clears remote call video textures (and local preview when `include_local` is true) from
/// both `textures` and `texture_lru` so stale frame byte counts do not leak across calls.
pub(super) fn clear_call_video_textures<T>(
    textures: &mut HashMap<String, T>,
    texture_lru: &mut crate::media_resources::ResourceLru,
    last_frame_textures: &mut HashSet<String>,
    include_local: bool,
) {
    for key in CALL_REMOTE_VIDEO_KEYS {
        remove_cached_texture(textures, texture_lru, last_frame_textures, key);
    }
    if include_local {
        remove_cached_texture(textures, texture_lru, last_frame_textures, "call_local_video");
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CameraReadiness {
    Ready,
    MissingFfmpeg,
    NoCameraDevice,
}

/// Evaluates whether local camera capture is ready given FFmpeg availability and camera list.
pub(super) fn evaluate_camera_readiness(ffmpeg_ok: bool, cams: &[String]) -> CameraReadiness {
    if !ffmpeg_ok {
        CameraReadiness::MissingFfmpeg
    } else if cams.is_empty() {
        CameraReadiness::NoCameraDevice
    } else {
        CameraReadiness::Ready
    }
}

/// Computes the next `cam_enabled` state on camera toggle and returns the failure reason when
/// enabling is blocked locally so callers skip redundant `SetCallMediaState(false)` signaling.
pub(super) fn next_camera_toggle_state(
    current_enabled: bool,
    readiness: CameraReadiness,
) -> (bool, Option<CameraReadiness>) {
    if current_enabled {
        (false, None)
    } else if readiness == CameraReadiness::Ready {
        (true, None)
    } else {
        (false, Some(readiness))
    }
}

/// Computes initial `cam_enabled` for an incoming call without blocking the UI event loop.
pub(super) fn incoming_initial_cam_enabled(
    is_video: bool,
    ffmpeg_ok: bool,
    cams: &[String],
    scanning: bool,
) -> bool {
    is_video && ffmpeg_ok && (scanning || !cams.is_empty())
}

/// Formats the call toolbar camera label without masking an empty camera list as an active default.
pub(super) fn format_call_camera_label<'a>(
    selected_camera: &'a str,
    cams: &'a [String],
    scanning: bool,
) -> &'a str {
    if !selected_camera.is_empty() {
        selected_camera
    } else if let Some(first) = cams.first() {
        first.as_str()
    } else if scanning {
        "Đang quét…"
    } else {
        "Không có camera"
    }
}

pub(crate) fn enqueue_fetch_cmd(
    loading_stickers: &mut HashSet<String>,
    failed_stickers: &HashMap<String, (u8, std::time::Instant)>,
    key: String,
    cmd: WorkerCmd,
) {
    if loading_stickers.contains(&key)
        || !can_attempt_sticker_fetch(failed_stickers, &key, std::time::Instant::now())
    {
        return;
    }
    loading_stickers.insert(key);
    if let Some(tx) = WORKER_TX.get() {
        let _ = tx.send(cmd);
    }
}

/// Queues a worker download for a sticker/avatar/thumbnail without borrowing the full `ZaloGuiApp`.
pub(crate) fn queue_sticker_fetch(
    sticker_textures: &HashMap<String, TextureHandle>,
    loading_stickers: &mut HashSet<String>,
    failed_stickers: &HashMap<String, (u8, std::time::Instant)>,
    key: String,
    url: String,
) {
    if sticker_textures.contains_key(&key) {
        mark_texture_used(&key);
        return;
    }
    if url.is_empty() {
        return;
    }
    enqueue_fetch_cmd(
        loading_stickers,
        failed_stickers,
        key.clone(),
        WorkerCmd::FetchStickerImage { key, url },
    );
}

/// Queues background hydration of a ZInstant PC HTML OA card without borrowing `ZaloGuiApp`.
pub(crate) fn queue_zinstant_fetch(
    loading_stickers: &mut HashSet<String>,
    failed_stickers: &HashMap<String, (u8, std::time::Instant)>,
    msg_id: String,
    url: String,
    base_card: crate::chat::OaRichCard,
) {
    if msg_id.is_empty() || url.is_empty() {
        return;
    }
    let key = format!("zinst_{msg_id}");
    enqueue_fetch_cmd(
        loading_stickers,
        failed_stickers,
        key,
        WorkerCmd::FetchZInstantCard {
            msg_id,
            url,
            base_card,
        },
    );
}

/// Emit a masked or unmasked corner popup and OS banner without borrowing `self.threads`.
#[allow(clippy::too_many_arguments)]
fn push_thread_chat_notification(
    thread: &Thread,
    sender_raw: &str,
    text_raw: &str,
    unread_count: usize,
    should_mask: bool,
    tray_bubble_mode: TrayBubbleMode,
    sticker_textures: &HashMap<String, TextureHandle>,
    loading_stickers: &mut HashSet<String>,
    failed_stickers: &HashMap<String, (u8, std::time::Instant)>,
    incoming_popup: &mut Option<IncomingPopupState>,
    chat_banners: &mut Vec<(String, String)>,
) {
    match tray_bubble_mode {
        TrayBubbleMode::Off => {
            *incoming_popup = None;
        }
        TrayBubbleMode::Simple => {
            let simple_body = format_simple_tray_notification(unread_count);
            *incoming_popup = Some(IncomingPopupState::new(
                thread.id.clone(),
                "ctdozlite".to_string(),
                simple_body.clone(),
                None,
                thread.is_group,
                unread_count,
            ));
            chat_banners.push(("ctdozlite".to_string(), simple_body));
        }
        TrayBubbleMode::Full => {
            let (sender_label, preview_short) = format_incoming_notification_text(
                &thread.name,
                thread.is_group,
                sender_raw,
                text_raw,
            );
            let raw_avt = thread.avatar.clone().filter(|u| !u.trim().is_empty());
            let (title, body, avt_url) = mask_chat_notification_payload(
                should_mask,
                &sender_label,
                &preview_short,
                raw_avt,
                unread_count,
            );
            if let Some(ref url) = avt_url {
                let tex_key = thumb_cache_key(url);
                queue_sticker_fetch(
                    sticker_textures,
                    loading_stickers,
                    failed_stickers,
                    tex_key,
                    url.clone(),
                );
            }
            *incoming_popup = Some(IncomingPopupState::new(
                thread.id.clone(),
                title.clone(),
                body.clone(),
                avt_url,
                thread.is_group,
                unread_count,
            ));
            chat_banners.push((title, body));
        }
    }
}

impl ZaloGuiApp {
    /// Checks FFmpeg availability and discovered camera devices, displaying a distinct toast
    /// when FFmpeg is absent versus when no local camera device is detected.
    pub(super) fn probe_local_camera_readiness(&mut self, call_start: bool) -> CameraReadiness {
        let en = self.is_en();
        let ff_ok = crate::media::is_ffmpeg_available();
        if !ff_ok {
            let msg = if call_start {
                tr(
                    en,
                    "⚠️ Không tìm thấy ffmpeg để bật Camera (cài bằng: winget install Gyan.FFmpeg hoặc đặt FFMPEG_PATH)",
                    "⚠️ FFmpeg not found for camera (install via: winget install Gyan.FFmpeg or set FFMPEG_PATH)",
                )
            } else {
                tr(
                    en,
                    "⚠️ Cần cài đặt ffmpeg để bật Camera (winget install Gyan.FFmpeg hoặc đặt FFMPEG_PATH)",
                    "⚠️ FFmpeg is required to enable camera (winget install Gyan.FFmpeg or set FFMPEG_PATH)",
                )
            };
            self.show_toast(msg);
            return CameraReadiness::MissingFfmpeg;
        }
        let (_, cams) = crate::media::list_media_devices(false);
        let readiness = evaluate_camera_readiness(true, &cams);
        if readiness == CameraReadiness::NoCameraDevice {
            let _ = crate::media::list_media_devices_nonblocking(true);
            let msg = if call_start {
                tr(
                    en,
                    "⚠️ Không phát hiện thiết bị Camera trên máy — đang gọi không hình",
                    "⚠️ No camera device detected — continuing with audio only",
                )
            } else {
                tr(
                    en,
                    "⚠️ Không tìm thấy thiết bị Camera nào trên máy (kiểm tra kết nối hoặc bấm Quét lại)",
                    "⚠️ No camera device found (check connection or click Rescan)",
                )
            };
            self.show_toast(msg);
        }
        readiness
    }

    /// Initializes the call overlay and dispatches `WorkerCmd::StartCall` with consistent
    /// camera readiness checks across header buttons and call-again bubble actions.
    pub(super) fn start_outgoing_call(
        &mut self,
        partner_id: String,
        partner_name: String,
        is_video: bool,
        is_group: bool,
        state_label: String,
    ) {
        let can_cam = if is_video {
            self.probe_local_camera_readiness(true) == CameraReadiness::Ready
        } else {
            false
        };
        self.active_call = Some(ActiveCallOverlay::new(
            partner_id.clone(),
            partner_name.clone(),
            is_video,
            is_group,
            state_label,
            can_cam,
            false,
        ));
        if let Some(tx) = WORKER_TX.get() {
            let _ = tx.send(WorkerCmd::StartCall {
                partner_id,
                partner_name,
                partner_avatar: None,
                is_video,
                is_group,
            });
        }
    }

    /// Ask the worker to save a photo/video into the OS Downloads folder, ignoring repeat
    /// clicks while the same URL is still being saved.
    pub(super) fn save_media(&mut self, url: String, file_name: String) {
        if !self.saving_media.insert(url.clone()) {
            let msg = self.t("⏳ Đang tải, vui lòng chờ…", "⏳ Downloading, please wait…").to_string();
            self.show_toast(msg);
            return;
        }
        let msg = self
            .t("⏳ Đang tải về thư mục Downloads…", "⏳ Saving to Downloads…")
            .to_string();
        self.show_toast(msg);
        if let Some(tx) = WORKER_TX.get() {
            let _ = tx.send(WorkerCmd::SaveMedia { url, file_name });
        }
    }

    /// Queues a worker download for a sticker/avatar/thumbnail once retry backoff allows it.
    pub(super) fn request_sticker_image(&mut self, key: String, url: String) {
        queue_sticker_fetch(
            &self.sticker_textures,
            &mut self.loading_stickers,
            &self.failed_stickers,
            key,
            url,
        );
    }

    pub(super) fn refresh_cached_palette(&mut self) {
        let mut pal = ThemePalette::load_with_custom_override(self.dark_mode);
        pal.apply_custom_colors(
            self.settings.custom_primary_color.as_deref(),
            self.settings.custom_accent_color.as_deref(),
            self.settings.custom_bubble_out_bg.as_deref(),
            self.settings.custom_bubble_in_bg.as_deref(),
        );
        self.cached_palette = pal;
    }

    fn palette(&self) -> ThemePalette {
        self.cached_palette
    }

    pub(super) fn is_en(&self) -> bool {
        crate::gui::theme::is_english(&self.settings.language)
    }

    pub(super) fn t<'a>(&self, vi: &'a str, en_text: &'a str) -> &'a str {
        crate::gui::theme::tr(self.is_en(), vi, en_text)
    }

    fn queue_stranger_status_probes(&mut self, priority_ids: Option<&HashSet<String>>) {
        if !self.is_logged_in || !self.friends_loaded {
            return;
        }
        let in_flight_room =
            MAX_STRANGER_PROBES_IN_FLIGHT.saturating_sub(self.checking_friend_status.len());
        let account_room = if priority_ids.is_some() {
            in_flight_room
        } else {
            MAX_STRANGER_PROBES_PER_ACCOUNT.saturating_sub(self.probed_stranger_ids.len())
        };
        let batch_limit = MAX_STRANGER_PROBES_PER_BATCH
            .min(in_flight_room)
            .min(account_room);
        if batch_limit == 0 {
            return;
        }
        let probe_state = StrangerProbeState {
            friend_ids: &self.friend_ids,
            my_uin: &self.user_uin,
            status_map: &self.friend_status_map,
            checking: &self.checking_friend_status,
            probed: &self.probed_stranger_ids,
        };
        let to_probe =
            select_stranger_probe_ids(&self.threads, &probe_state, priority_ids, batch_limit);
        if to_probe.is_empty() {
            return;
        }
        if let Some(tx) = WORKER_TX.get() {
            for uid in to_probe {
                self.probed_stranger_ids.insert(uid.clone());
                self.checking_friend_status.insert(uid.clone());
                let _ = tx.send(WorkerCmd::CheckFriendStatus { user_id: uid });
            }
        }
    }

    pub(super) fn anim_bool(&self, ctx: &egui::Context, id: egui::Id, value: bool, base_secs: f32) -> f32 {
        crate::gui::theme::animate_bool_scaled(
            ctx,
            id,
            value,
            base_secs,
            self.settings.animations_enabled,
            self.settings.normalized_animation_speed(),
        )
    }

    pub(super) fn reload_custom_sticker_packs(&mut self) -> usize {
        let packs = load_custom_sticker_packs();
        let count = packs.len();
        for p in packs {
            if !self
                .pinned_sticker_packs
                .iter()
                .any(|(cid, _)| *cid == p.cate_id)
            {
                self.pinned_sticker_packs.push((p.cate_id, p.name.clone()));
            }
            if let Some(items) = builtin_pack_stickers(p.cate_id) {
                self.sticker_pack_items.insert(p.cate_id, items);
            }
        }
        count
    }

    pub(super) fn request_scheduled_items_sync(
        &mut self,
        notify_auto_sent: bool,
        mutation: ScheduledMutation,
    ) {
        if self.user_uin.is_empty() {
            return;
        }
        if let Some(tx) = WORKER_TX.get() {
            let _ = tx.send(WorkerCmd::SyncScheduledItems {
                uin: self.user_uin.clone(),
                notify_auto_sent,
                mutation,
            });
        } else {
            let db = crate::store::db_path_for_account(&self.user_uin);
            let prev_cnt = self.scheduled_items.len();
            let outcome = execute_scheduled_mutation(&db, mutation);
            self.scheduled_items = outcome.items;
            self.schedule_editor.on_sync_outcome(
                outcome.mutation_succeeded,
                outcome.clear_composer,
                outcome.error.as_deref(),
            );
            let _ = prev_cnt;
            if let Some(msg) = outcome.toast {
                self.show_toast(msg);
            }
            if notify_auto_sent && self.scheduled_items.len() < prev_cnt {
                if self.settings.enable_notifications && self.settings.play_notification_sound {
                    crate::media::play_notification_chime();
                }
                let msg = self
                    .t(
                        "⏰ Đã gửi tự động tin nhắn hẹn giờ / nhắc hẹn",
                        "⏰ Auto-sent scheduled message / reminder",
                    )
                    .to_string();
                self.show_toast(msg);
            }
        }
    }

    pub(super) fn refresh_scheduled_items(&mut self) {
        self.request_scheduled_items_sync(false, ScheduledMutation::None);
    }
    /// Tải lại hộp Đã lưu từ DB acc hiện tại (WaveA2).
    pub(super) fn request_saved_items_sync(
        &mut self,
        claim_due: bool,
        mutation: SavedItemsMutation,
    ) {
        if self.user_uin.is_empty() {
            return;
        }
        if let Some(tx) = WORKER_TX.get() {
            let _ = tx.send(WorkerCmd::SyncSavedItems {
                uin: self.user_uin.clone(),
                claim_due,
                mutation,
            });
        } else if !claim_due && matches!(mutation, SavedItemsMutation::None) {
            let db = crate::store::db_path_for_account(&self.user_uin);
            self.saved_items = crate::store::MessageStore::open_no_migrate(&db)
                .map(|st| st.list_saved_items())
                .unwrap_or_default();
        }
    }

    pub(super) fn refresh_saved_items(&mut self) {
        self.request_saved_items_sync(false, SavedItemsMutation::None);
    }
    /// Return `true` when `thread` is this account's My Cloud conversation by explicit metadata or `send2me_id`.
    pub(super) fn is_thread_cloud(&self, thread: &Thread) -> bool {
        crate::chat::is_cloud_thread(thread, &self.user_send2me_id)
    }

    /// Unified pinned predicate shared by the sidebar list, counter, context menu, and info drawer.
    pub(super) fn is_thread_pinned(&self, thread: &Thread) -> bool {
        self.is_thread_cloud(thread)
            || thread.presentation.pinned
            || self.settings.pinned_threads.contains(&thread.id)
            || crate::chat::is_pinned_in_list(
                &thread.id,
                thread.is_group,
                &self.settings.pinned_threads,
            )
    }

    /// Resolve the destination thread ID for **My Cloud**, or `Unavailable` when missing.
    pub(super) fn cloud_destination(&self) -> crate::chat::CloudDestination {
        crate::chat::resolve_cloud_destination(&self.threads, &self.user_send2me_id)
    }

    /// Single deduplicated action to trigger a conversation history sync with progress state.
    pub(super) fn trigger_thread_history_sync(&mut self, thread_id: &str, is_group: bool, have: usize) {
        if self.hydrating_threads.contains(thread_id) {
            return;
        }
        self.history_reached_start.remove(thread_id);
        self.hydrated_threads.remove(thread_id);
        self.hydrating_threads.insert(thread_id.to_string());
        if let Some(tx) = WORKER_TX.get() {
            let _ = tx.send(WorkerCmd::RefreshThreads);
            let _ = tx.send(WorkerCmd::LoadGroupHistory {
                group_id: thread_id.to_string(),
                is_group,
                have,
                user_initiated: true,
            });
        }
        let en = self.is_en();
        self.show_toast(tr(
            en,
            "⏳ Đang đồng bộ dữ liệu hội thoại…",
            "⏳ Syncing conversation history…",
        ));
    }

    /// Build a `(account_uin, thread_id)` coordinator key for `thread_id`.
    pub(super) fn compose_key_for(&self, thread_id: &str) -> compose_state::ComposeKey {
        compose_state::ComposeKey::new(&self.user_uin, thread_id)
    }

    /// Pending attachment slices for the active `(user_uin, selected_thread)` key.
    pub(super) fn active_attachments(&self) -> &[attachments::PendingAttachment] {
        let Some(tid) = self.threads.get(self.selected_thread_index).map(|t| t.id.as_str()) else {
            return &[];
        };
        if self.user_uin.is_empty() || tid.is_empty() {
            return &[];
        }
        let key = self.compose_key_for(tid);
        self.compose.attachments_for(&key)
    }

    /// Mutable pending attachments vector for `thread_id` under the current account.
    pub(super) fn attachments_for_thread_mut(
        &mut self,
        thread_id: &str,
    ) -> &mut Vec<attachments::PendingAttachment> {
        let key = self.compose_key_for(thread_id);
        self.compose.attachments_for_mut(&key)
    }

    /// Take all pending attachments queued on `thread_id` under the current account.
    pub(super) fn take_attachments_for_thread(
        &mut self,
        thread_id: &str,
    ) -> Vec<attachments::PendingAttachment> {
        let key = self.compose_key_for(thread_id);
        self.compose.take_attachments_for(&key)
    }

    /// Synchronize active composer text / reply / edit into `ComposeCoordinator` and return `(key, text, reply_ref, revision)`.
    pub(super) fn sync_active_composer_for_thread(
        &mut self,
        thread_id: &str,
    ) -> Option<(compose_state::ComposeKey, String, String, u64)> {
        if self.user_uin.is_empty() || thread_id.is_empty() {
            return None;
        }
        let key = self.compose_key_for(thread_id);
        if let Some(em) = self.editing_message.clone() {
            if em.thread_id == thread_id {
                let draft_text = em.draft.clone();
                let reply_msg = self.replying_to.clone();
                let reply_ref = reply_msg.as_ref().map(|m| m.id.clone()).unwrap_or_default();
                self.compose
                    .set_edit_session(&key, Some((em, self.input_message.clone())));
                let rev = self
                    .compose
                    .set_draft(&key, draft_text.clone(), reply_msg, reply_ref.clone());
                self.sync_legacy_draft_maps(&key);
                return Some((key, draft_text, reply_ref, rev));
            }
        }
        let text = self.input_message.clone();
        let reply_msg = self.replying_to.clone();
        let reply_ref = reply_msg.as_ref().map(|m| m.id.clone()).unwrap_or_default();
        self.compose.set_edit_session(&key, None);
        self.compose
            .set_draft_mentions(&key, self.composer_mention_targets.clone());
        let rev = self
            .compose
            .set_draft(&key, text.clone(), reply_msg, reply_ref.clone());
        self.sync_legacy_draft_maps(&key);
        Some((key, text, reply_ref, rev))
    }

    /// Keep sidebar draft badge & legacy draft lookup maps aligned with `ComposeCoordinator`.
    fn sync_legacy_draft_maps(&mut self, key: &compose_state::ComposeKey) {
        if key.account_uin != self.user_uin {
            return;
        }
        let tid = &key.thread_id;
        let text = self.compose.draft_text(key).map(str::to_string);
        let rid = self.compose.draft_reply_id(key).map(str::to_string);
        if let Some(t) = text.filter(|s| !s.trim().is_empty()) {
            self.draft_map.insert(tid.clone(), t);
        } else {
            self.draft_map.remove(tid);
        }
        if let Some(r) = rid.filter(|s| !s.trim().is_empty()) {
            self.draft_reply_map.insert(tid.clone(), r);
        } else {
            self.draft_reply_map.remove(tid);
        }
        if self.draft_map.contains_key(tid) || self.draft_reply_map.contains_key(tid) {
            self.draft_threads.insert(tid.clone());
        } else {
            self.draft_threads.remove(tid);
        }
    }

    /// Mark an outgoing send failure inline on the originating thread and store its retry payload.
    pub(super) fn upsert_failed_outgoing_bubble(
        &mut self,
        account_uin: &str,
        thread_id: &str,
        client_message_id: String,
        op_id: u64,
        text: &str,
        error: &str,
        retry: Option<compose_state::FailedRetryPayload>,
    ) {
        let prev_cid = self.pending_retry_cids.remove(&op_id);
        let match_cid = prev_cid.as_deref().unwrap_or(client_message_id.as_str());
        if account_uin == self.user_uin {
            if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
                if let Some(existing) = t.messages.iter_mut().find(|m| {
                    m.is_outgoing
                        && (!match_cid.is_empty() && m.client_message_id == match_cid)
                }) {
                    existing.client_message_id = client_message_id.clone();
                    existing.delivery = crate::message_model::DeliveryState::Failed;
                    if let Some(compose_state::FailedRetryPayload::EditCommit { new_text, .. }) =
                        retry.as_ref()
                    {
                        existing.text = new_text.clone();
                    }
                } else {
                    let (kind, display_text, local_path, file_size, reply_to_id, reply_to_sender, reply_to_text) =
                        match retry.as_ref() {
                            Some(compose_state::FailedRetryPayload::Quote { text, quoted, .. }) => (
                                crate::message_model::MessageKind::Text,
                                text.clone(),
                                None,
                                None,
                                Some(quoted.id.clone()),
                                Some(quoted.sender.clone()),
                                Some(crate::chat::quote_preview_text(quoted)),
                            ),
                            Some(compose_state::FailedRetryPayload::Attachment {
                                path,
                                caption,
                                ..
                            }) => {
                                let fname = path
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("file");
                                let kind = if attachments::is_image_path(path) {
                                    crate::message_model::MessageKind::Photo
                                } else if attachments::is_video_path(path) {
                                    crate::message_model::MessageKind::Video
                                } else {
                                    crate::message_model::MessageKind::File
                                };
                                let label = if caption.trim().is_empty() {
                                    fname.to_string()
                                } else {
                                    format!("{fname} — {caption}")
                                };
                                (
                                    kind,
                                    label,
                                    Some(path.display().to_string()),
                                    std::fs::metadata(path).ok().map(|m| m.len()),
                                    None,
                                    None,
                                    None,
                                )
                            }
                            Some(compose_state::FailedRetryPayload::VoiceFile {
                                duration_secs,
                                ..
                            })
                            | Some(compose_state::FailedRetryPayload::VoicePcm {
                                duration_secs,
                                ..
                            }) => (
                                crate::message_model::MessageKind::Voice,
                                format!("[Tin nhắn thoại {duration_secs}s]"),
                                None,
                                None,
                                None,
                                None,
                                None,
                            ),
                            Some(compose_state::FailedRetryPayload::EditCommit {
                                new_text, ..
                            }) => (
                                crate::message_model::MessageKind::Text,
                                new_text.clone(),
                                None,
                                None,
                                None,
                                None,
                                None,
                            ),
                            _ => (
                                crate::message_model::MessageKind::Text,
                                text.to_string(),
                                None,
                                None,
                                None,
                                None,
                                None,
                            ),
                        };
                    let mut failed_msg = ChatMessage {
                        id: format!("out_{client_message_id}"),
                        client_message_id: client_message_id.clone(),
                        sender: "Tôi".into(),
                        text: display_text,
                        time: crate::ui::clock(),
                        is_outgoing: true,
                        ts: (crate::login::unix_now() * 1000) as i64,
                        delivery: crate::message_model::DeliveryState::Failed,
                        kind,
                        local_path,
                        file_size,
                        reply_to_id,
                        reply_to_sender,
                        reply_to_text,
                        ..Default::default()
                    };
                    if let Some(targets) = retry.as_ref().and_then(|r| match r {
                        compose_state::FailedRetryPayload::Text { mentions, .. }
                        | compose_state::FailedRetryPayload::Quote { mentions, .. }
                        | compose_state::FailedRetryPayload::Attachment { mentions, .. } => {
                            Some(mentions.as_slice())
                        }
                        _ => None,
                    }) {
                        crate::chat::apply_mention_targets_to_message(&mut failed_msg, targets);
                    }
                    t.messages.push(failed_msg);
                }
            }
        }
        if let Some(payload) = retry {
            let is_group = self
                .threads
                .iter()
                .find(|t| t.id == thread_id)
                .is_some_and(|t| t.is_group);
            self.compose.record_failed(compose_state::FailedComposeItem {
                key: compose_state::ComposeKey::new(account_uin, thread_id),
                is_group,
                client_message_id,
                error: error.to_string(),
                payload,
            });
        }
    }

    /// Retry a previously failed bubble in place strictly toward its originating `(account_uin, thread_id)`.
    pub(super) fn retry_failed_compose_item(
        &mut self,
        thread_id: &str,
        is_group: bool,
        client_message_id: &str,
    ) {
        let Some(item) = self.compose.take_failed(client_message_id) else {
            return;
        };
        if item.key.account_uin != self.user_uin || item.key.thread_id != thread_id {
            self.compose.record_failed(item);
            return;
        }
        if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
            if let Some(m) = t
                .messages
                .iter_mut()
                .find(|m| m.is_outgoing && m.client_message_id == client_message_id)
            {
                m.delivery = crate::message_model::DeliveryState::Pending;
            }
        }
        let op_id = self.compose.alloc_op_id();
        self.pending_retry_cids
            .insert(op_id, client_message_id.to_string());
        let Some(tx) = WORKER_TX.get() else {
            let _ = self.pending_retry_cids.remove(&op_id);
            let err = self
                .t("Worker chưa sẵn sàng để gửi lại", "Worker is not ready to retry")
                .to_string();
            self.upsert_failed_outgoing_bubble(
                &item.key.account_uin,
                &item.key.thread_id,
                client_message_id.to_string(),
                0,
                "",
                &err,
                Some(item.payload),
            );
            return;
        };
        let account_uin = item.key.account_uin.clone();
        let to_id = item.key.thread_id.clone();
        match item.payload {
            compose_state::FailedRetryPayload::Text { text, mentions } => {
                let _ = tx.send(WorkerCmd::SendMessage {
                    account_uin,
                    to_id,
                    text,
                    mentions,
                    is_group,
                    op_id,
                    draft_revision: None,
                });
            }
            compose_state::FailedRetryPayload::Quote {
                text,
                quoted,
                mentions,
            } => {
                let _ = tx.send(WorkerCmd::SendQuote {
                    account_uin,
                    to_id,
                    text,
                    mentions,
                    quoted,
                    is_group,
                    op_id,
                    draft_revision: None,
                });
            }
            compose_state::FailedRetryPayload::Attachment {
                path,
                caption,
                hd,
                album_layout,
                mentions,
            } => {
                let _ = tx.send(WorkerCmd::RetryAttachment {
                    account_uin,
                    to_id,
                    is_group,
                    path,
                    caption,
                    hd,
                    album_layout,
                    mentions,
                    op_id,
                });
            }
            compose_state::FailedRetryPayload::VoiceFile {
                voice_path,
                voice_dir,
                mime,
                duration_secs,
            } => {
                let _ = tx.send(WorkerCmd::SendVoice {
                    account_uin,
                    to_id,
                    is_group,
                    voice_path,
                    voice_dir,
                    mime,
                    duration_secs,
                    op_id,
                });
            }
            compose_state::FailedRetryPayload::VoicePcm {
                samples,
                duration_secs,
            } => {
                let _ = tx.send(WorkerCmd::SendVoicePcm {
                    account_uin,
                    to_id,
                    is_group,
                    samples,
                    duration_secs,
                    op_id,
                });
            }
            compose_state::FailedRetryPayload::EditCommit { old_msg, new_text } => {
                let _ = tx.send(WorkerCmd::EditMessageCommit {
                    account_uin,
                    to_id,
                    is_group,
                    old_msg,
                    new_text,
                    op_id,
                    draft_revision: None,
                });
            }
        }
        let msg = self
            .t("⏳ Đang thử gửi lại…", "⏳ Retrying message…")
            .to_string();
        self.show_toast(msg);
    }

    /// Move a failed bubble back into the composer for editing and discard the failed bubble.
    pub(super) fn edit_failed_compose_item(
        &mut self,
        thread_id: &str,
        is_group: bool,
        client_message_id: &str,
    ) {
        let Some(item) = self.compose.take_failed(client_message_id) else {
            return;
        };
        if item.key.account_uin != self.user_uin || item.key.thread_id != thread_id {
            self.compose.record_failed(item);
            return;
        }
        if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
            t.messages.retain(|m| {
                !(m.is_outgoing
                    && m.delivery == crate::message_model::DeliveryState::Failed
                    && m.client_message_id == client_message_id)
            });
        }
        match item.payload {
            compose_state::FailedRetryPayload::Text { text, mentions } => {
                self.editing_message = None;
                self.replying_to = None;
                self.input_message = text;
                self.composer_mention_targets = mentions;
            }
            compose_state::FailedRetryPayload::Quote {
                text,
                quoted,
                mentions,
            } => {
                self.editing_message = None;
                self.replying_to = Some(quoted);
                self.input_message = text;
                self.composer_mention_targets = mentions;
            }
            compose_state::FailedRetryPayload::EditCommit { old_msg, new_text } => {
                let saved_draft = std::mem::take(&mut self.input_message);
                self.input_message = new_text;
                self.editing_message = Some(EditingMessage {
                    thread_id: thread_id.to_string(),
                    is_group,
                    msg_id: old_msg.id.clone(),
                    msg_ts: old_msg.ts,
                    old_text: old_msg.text.clone(),
                    draft: saved_draft,
                });
            }
            other => {
                other.cleanup_temp_files();
            }
        }
        let _ = self.sync_active_composer_for_thread(thread_id);
        self.composer_focus_pending = true;
    }

    /// Discard a failed bubble from the timeline and delete any owned temporary voice files.
    pub(super) fn discard_failed_compose_item(&mut self, thread_id: &str, client_message_id: &str) {
        self.compose.discard_failed(client_message_id);
        if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
            t.messages.retain(|m| {
                !(m.is_outgoing
                    && m.delivery == crate::message_model::DeliveryState::Failed
                    && m.client_message_id == client_message_id)
            });
        }
    }

    /// Unified entrypoint for opening conversation index `new_index` from list clicks, search, contacts,
    /// modals, or post-deletion fallback while preserving draft/edit/attachment isolation.
    pub(super) fn open_conversation_index(
        &mut self,
        new_index: usize,
        opts: compose_state::OpenConversationOpts,
    ) {
        if new_index >= self.threads.len() {
            return;
        }
        self.narrow_pane_showing_chat = true;
        if opts.dismiss_overlays {
            self.contacts_view_open = false;
            self.feed_modal_open = false;
            self.saved_modal_open = false;
            self.phone_modal_open = false;
            self.phone_lookup_gate.cancel();
            self.phone_lookup_loading = false;
        }
        if opts.reset_filter_to_all {
            self.thread_filter = ThreadFilter::All;
        }
        self.switch_thread_with_draft(new_index);
        if let Some(q) = opts.open_search_query {
            self.in_chat_search_open = true;
            self.in_chat_search_focus_pending = true;
            self.in_chat_search_query = q;
            self.in_chat_search_last_query.clear();
            self.search_return_banner = None;
        }
        if let Some(mid) = opts.jump_to_msg_id {
            let tid = self.threads[new_index].id.clone();
            let has_msg = self.threads[new_index]
                .messages
                .iter()
                .any(|m| crate::message_navigation::message_matches_reference(m, &mid));
            if has_msg {
                self.filter_starred_only = false;
                self.in_chat_search_open = false;
                self.in_chat_search_query.clear();
                self.search_return_banner = None;
                self.trigger_quote_jump(&tid, mid, None, 4);
            } else {
                let msg = self
                    .t(
                        "Chưa tải tin nhắn gốc — hãy tải thêm lịch sử rồi thử lại.",
                        "Original message not loaded — load more history and try again.",
                    )
                    .to_string();
                self.show_toast(msg);
            }
        }
        if opts.open_schedule {
            self.open_schedule_modal_for_current_thread(None);
        }
    }

    /// Unified entrypoint for opening or creating a conversation by ID while isolating drafts and
    /// hydrating its vanish policy off the UI thread.
    pub(super) fn open_conversation_by_id(
        &mut self,
        tid: &str,
        fallback_thread: Option<Thread>,
        opts: compose_state::OpenConversationOpts,
    ) -> bool {
        if let Some(idx) = self.threads.iter().position(|t| t.id == tid) {
            self.open_conversation_index(idx, opts);
            return true;
        }
        let Some(thread) = fallback_thread else {
            return false;
        };
        let load_vanish = thread.vanish.is_none() && !self.user_uin.is_empty();
        self.threads.insert(0, thread);
        self.open_conversation_index(0, opts);
        self.persist_threads_async();
        if load_vanish {
            if let Some(wtx) = WORKER_TX.get() {
                let _ = wtx.send(WorkerCmd::LoadThreadVanish {
                    uin: self.user_uin.clone(),
                    thread_id: tid.to_string(),
                });
            }
        }
        true
    }

    /// Persist active conversation draft on the ordered background SQLite writer.
    pub(super) fn save_current_draft(&mut self) {
        let old_tid = match self.threads.get(self.selected_thread_index) {
            Some(t) => t.id.clone(),
            None => return,
        };
        let Some((_key, text, reply_ref, _rev)) = self.sync_active_composer_for_thread(&old_tid)
        else {
            return;
        };
        let uin = self.user_uin.clone();
        let updated_at = crate::login::unix_now() as i64;
        if let Some(wtx) = WORKER_TX.get() {
            let _ = wtx.send(WorkerCmd::SaveDraft {
                uin,
                thread_id: old_tid,
                text,
                reply_ref,
                updated_at,
            });
        }
    }

    /// Load a thread's saved draft, reply target, and any in-progress edit into the active composer.
    pub(super) fn load_draft_for(&mut self, thread_id: &str) {
        if self.user_uin.is_empty() || thread_id.is_empty() {
            self.editing_message = None;
            self.replying_to = None;
            self.input_message.clear();
            self.composer_mention_targets.clear();
            return;
        }
        let key = self.compose_key_for(thread_id);
        if let Some((em, edit_text)) = self.compose.take_edit_session(&key) {
            self.editing_message = Some(em);
            self.input_message = edit_text;
            self.composer_mention_targets.clear();
        } else {
            self.editing_message = None;
            if let Some(text) = self.compose.draft_text(&key) {
                self.input_message = text.to_string();
            } else if let Some(text) = self.draft_map.get(thread_id).cloned() {
                self.input_message = text;
            } else {
                self.input_message.clear();
            }
            self.composer_mention_targets = self.compose.draft_mentions(&key);
        }
        if let Some(reply_msg) = self.compose.draft_reply(&key).cloned() {
            self.replying_to = Some(reply_msg);
        } else {
            let ref_id = self
                .compose
                .draft_reply_id(&key)
                .map(str::to_string)
                .or_else(|| self.draft_reply_map.get(thread_id).cloned());
            if let Some(ref_id) = ref_id {
                let found = self
                    .threads
                    .iter()
                    .find(|t| t.id == thread_id)
                    .and_then(|t| t.messages.iter().find(|m| m.id == ref_id).cloned());
                self.replying_to = found;
            } else {
                self.replying_to = None;
            }
        }
        self.dismissed_sticker_suggest_for.clear();
        self.composer_sticker_selected = None;
        self.composer_focus_pending = false;
    }

    /// Switch to `new_index` while preserving current thread draft/edit/attachments cleanly.
    pub(super) fn switch_thread_with_draft(&mut self, new_index: usize) {
        if new_index >= self.threads.len() {
            return;
        }
        self.narrow_pane_showing_chat = true;
        let old_tid = self
            .threads
            .get(self.selected_thread_index)
            .map(|t| t.id.clone())
            .unwrap_or_default();
        let new_tid = self.threads[new_index].id.clone();
        if old_tid == new_tid {
            self.selected_thread_index = new_index;
            return;
        }
        if !old_tid.is_empty() {
            self.save_current_draft();
            self.editing_message = None;
        }
        self.selected_thread_index = new_index;
        self.load_draft_for(&new_tid);
        self.filter_starred_only = false;
        self.force_scroll_to_bottom = true;
        self.chat_render_window = (new_tid, CHAT_RENDER_STEP);
        self.smooth_wheel.reset();
    }

    /// Hydrate draft badges and reminder items asynchronously on the ordered background actor.
    pub(super) fn refresh_draft_reminder_cache(&mut self) {
        if self.user_uin.is_empty() {
            self.draft_threads.clear();
            self.reminder_items.clear();
            return;
        }
        if let Some(wtx) = WORKER_TX.get() {
            let _ = wtx.send(WorkerCmd::RefreshDraftsAndReminders {
                uin: self.user_uin.clone(),
            });
        }
    }

    pub(super) fn trigger_quote_jump(
        &mut self,
        thread_id: &str,
        reference: String,
        fallback_index: Option<usize>,
        secs: u64,
    ) {
        self.quote_jump = Some(QuoteJump {
            thread_id: thread_id.to_string(),
            reference,
            fallback_index,
            highlight_until: std::time::Instant::now() + std::time::Duration::from_secs(secs),
            scroll_pending: true,
        });
    }

    pub(super) fn set_qr_loading(&mut self, status: String) {
        self.qr_texture = None;
        self.qr_ui_state = compose_state::QrUiState::Loading;
        self.qr_status = status;
    }

    pub(super) fn toggle_thread_pin(&mut self, tid: String, is_group: bool, pin: bool) {
        let en = self.is_en();
        if pin {
            if !self.settings.pinned_threads.contains(&tid) {
                self.settings.pinned_threads.push(tid.clone());
            }
            self.show_toast(tr(en, "📌 Đã ghim hội thoại", "📌 Conversation pinned"));
        } else {
            self.settings.pinned_threads.retain(|x| x != &tid);
            self.show_toast(tr(en, "Đã bỏ ghim hội thoại", "Conversation unpinned"));
        }
        if let Some(th) = self.threads.iter_mut().find(|t| t.id == tid) {
            th.presentation.pinned = pin;
        }
        self.settings.save();
        self.persist_threads_async();
        if let Some(tx) = WORKER_TX.get() {
            let _ = tx.send(WorkerCmd::PinThread {
                thread_id: tid,
                is_group,
                pin,
            });
        }
    }

    /// Jump to a reminder's message via the unified conversation opener.
    pub(super) fn jump_to_reminder(&mut self, thread_id: &str, msg_id: &str) {
        let Some(idx) = self.threads.iter().position(|t| t.id == thread_id) else {
            let msg = self
                .t(
                    "Hội thoại của tin nhắc không còn trong danh sách",
                    "The reminder's conversation is no longer in the list",
                )
                .to_string();
            self.show_toast(msg);
            return;
        };
        self.reminder_due_pending
            .retain(|r| !(r.thread_id == thread_id && r.msg_id == msg_id));
        self.open_conversation_index(
            idx,
            compose_state::OpenConversationOpts {
                jump_to_msg_id: Some(msg_id.to_string()),
                ..Default::default()
            },
        );
    }

    /// Hand the worker's poll timer the thread ids/names it maps incoming messages onto.
    fn publish_known_threads(&self) {
        if let Ok(mut known) = KNOWN_THREADS.lock() {
            *known = self
                .threads
                .iter()
                .map(|t| (t.id.clone(), t.name.clone(), t.is_group))
                .collect();
        }
    }
    /// Rebuild `VANISH_THREADS` from the current RAM threads (gui.rs:875).
    /// Called after account switch / hydrate / ThreadsUpdated replace, and to
    /// clear on logout / wipe. Keep in `gui.rs` (not worker) so GUI and sweep
    /// always agree on the watched set.
    fn refresh_vanish_watch(&self) {
        if let Ok(mut watch) = VANISH_THREADS.lock() {
            watch.clear();
            watch.extend(
                self.threads
                    .iter()
                    .filter(|t| t.vanish.as_ref().is_some_and(|v| v.enabled()))
                    .map(|t| t.id.clone()),
            );
        }
    }

    /// Re-read the pinned board of the open thread, throttled.
    ///
    /// Parked for now: `friendboard/list` rejects the request shapes we can build (error 114), so
    /// polling only produced a toast on every thread switch. The read-back will come from the
    /// socket control events (`pin_message` / `unpin_topic`) instead.
    fn maybe_refresh_board_pins(&mut self) {}

    fn persist_threads_async(&self) {
        self.publish_known_threads();
        if self.user_uin.is_empty() {
            return;
        }
        let snapshot = self.threads.clone();
        if let Some(wtx) = WORKER_TX.get() {
            let _ = wtx.send(WorkerCmd::PersistThreads {
                uin: self.user_uin.clone(),
                threads: snapshot,
            });
        }
    }
    /// Chạy script on_message/on_keyword cho các tin mới (worker thread, không block UI).
    /// Chỉ script đúng thread + đúng trigger mới chạy; outbox drain qua WorkerCmd::SendMessage.
    fn run_message_scripts(
        db: &str,
        _uin: &str,
        thread_id: &str,
        snapshot: &[Thread],
        fresh: &[ChatMessage],
        tx: &std::sync::mpsc::Sender<GuiEvent>,
    ) {
        let store = match crate::store::MessageStore::open_no_migrate(db) {
            Ok(s) => s,
            Err(_) => return,
        };
        let scripts = store.list_thread_scripts(thread_id);
        if scripts.is_empty() {
            return;
        }
        for s in scripts.iter().filter(|s| s.enabled) {
            let kind = crate::thread_script::parse_trigger(&s.trigger, &s.trigger_arg);
            for m in fresh {
                if !crate::thread_script::trigger_fires_on_message(&kind, &m.text) {
                    continue;
                }
                let ev = crate::thread_script::ScriptEvent::message(&m.text, &m.sender);
                match crate::thread_script::run_script(db, snapshot, thread_id, s, &ev) {
                    Ok(out) => {
                        for o in out.outbox {
                            if let Some(wtx) = WORKER_TX.get() {
                                // Tái dùng SendMessage có sẵn; is_group suy từ snapshot.
                                let is_group = snapshot
                                    .iter()
                                    .find(|t| t.id == o.thread_id)
                                    .map(|t| t.is_group)
                                    .unwrap_or(false);
                                let _ = wtx.send(WorkerCmd::SendMessage {
                                    account_uin: _uin.to_string(),
                                    to_id: o.thread_id.clone(),
                                    text: o.text.clone(),
                                    mentions: Vec::new(),
                                    is_group,
                                    op_id: 0,
                                    draft_revision: None,
                                });
                            }
                        }
                        for t in out.toasts {
                            let _ = tx.send(GuiEvent::ScriptToast {
                                thread_id: thread_id.to_string(),
                                message: t,
                            });
                        }
                        if !out.output.is_empty() {
                            let _ = tx.send(GuiEvent::ScriptToast {
                                thread_id: thread_id.to_string(),
                                message: format!("⚙️ {}: {}", s.name, out.output),
                            });
                        }
                        let _ = tx.send(GuiEvent::ScriptLogsUpdated {
                            thread_id: thread_id.to_string(),
                        });
                    }
                    Err(e) => {
                        crate::thread_script::persist_error_log(db, thread_id, &s.name, &e.to_string());
                        let _ = tx.send(GuiEvent::ScriptLogsUpdated {
                            thread_id: thread_id.to_string(),
                        });
                    }
                }
            }
        }
    }


    /// Lưu ngay mọi ghi chú nhóm đang treo debounce (không chờ đủ ~1s).
    /// Gọi khi đổi nhóm / nhận merge / đóng drawer, để không mất chữ đã gõ.
    /// Chạy đồng bộ trên UI thread: 1 UPDATE SQLite nhỏ, rẻ như autosave.
    fn flush_group_note_pending(&mut self) {
        if self.group_note_edited_at.is_empty() || self.user_uin.is_empty() {
            return;
        }
        let ids: Vec<String> = self.group_note_edited_at.keys().cloned().collect();
        let updated_at = chrono::Local::now().timestamp();
        let en = self.is_en();
        if let Some(wtx) = WORKER_TX.get() {
            for tid in ids {
                let draft = self.group_note_drafts.get(&tid).cloned().unwrap_or_default();
                let _ = wtx.send(WorkerCmd::SaveGroupNote {
                    uin: self.user_uin.clone(),
                    thread_id: tid.clone(),
                    draft,
                    updated_at,
                    en,
                });
                self.group_note_edited_at.remove(&tid);
            }
        }
    }

    /// Activate the application lock screen and close transient modals, popovers, and viewers.
    pub(super) fn lock_now(&mut self, ctx: &egui::Context) {
        self.app_locked = true;
        self.incoming_popup = None;
        self.toast_notice = None;
        self.toast_reveal_path = None;
        self.settings_modal_open = false;
        self.contacts_view_open = false;
        self.feed_modal_open = false;
        self.saved_modal_open = false;
        self.profile_menu_open = false;
        self.wipe_confirm_open = false;
        self.logout_confirm_open = false;
        self.phone_modal_open = false;
        self.phone_lookup_gate.cancel();
        self.phone_lookup_loading = false;
        self.sticker_search_gate.cancel();
        self.sticker_search_loading = false;
        self.schedule_editor.close();
        self.reminder_modal_open = false;
        self.remind_custom_open = false;
        self.folder_modal_open = false;
        self.update_modal_open = false;
        self.dev_panel_open = false;
        self.image_viewer = None;
        self.video_player = None;
        self.doc_viewer = None;
        self.forward_msg = None;
        self.forward_selected_ids.clear();
        self.forward_note.clear();
        self.reactions_dialog = None;
        self.pending_delete_thread = None;
        self.pending_leave_group = None;
        if let Some(em) = self.editing_message.take() {
            let tid = em.thread_id.clone();
            if !self.user_uin.is_empty() && !tid.is_empty() {
                let key = self.compose_key_for(&tid);
                self.compose
                    .set_edit_session(&key, Some((em.clone(), self.input_message.clone())));
            }
            self.input_message = em.draft;
        }
        self.edit_history_open = None;
        self.remind_pick_msg = None;
        self.vanish_picker_open = false;
        self.sticker_picker_open = false;
        self.in_chat_search_open = false;
        self.unlocked_hidden_threads.clear();
        self.hidden_pin_modal = None;
        self.hidden_pin_search_cache = (String::new(), false);
        self.app_lock_ui.clear_sensitive_on_lock();
        ctx.request_repaint();
    }

    pub(super) fn is_thread_hidden(&self, tid: &str, presentation_hidden: bool) -> bool {
        self.settings.hidden_threads.contains(tid) || presentation_hidden
    }

    pub(super) fn is_thread_hidden_locked(
        &self,
        tid: &str,
        presentation_hidden: bool,
    ) -> bool {
        self.settings.has_hidden_chat_pin()
            && self.is_thread_hidden(tid, presentation_hidden)
            && !self.unlocked_hidden_threads.contains(tid)
    }

    pub(super) fn open_hidden_pin_modal(&mut self, action: HiddenPinAction) {
        self.hidden_pin_modal = Some(HiddenPinModalState {
            action,
            current_pin: String::new(),
            new_pin: String::new(),
            confirm_pin: String::new(),
            error: None,
            focus_pending: true,
        });
    }

    pub(super) fn apply_hide_thread(&mut self, tid: String, is_group: bool, hide: bool) {
        if hide {
            self.settings.hidden_threads.insert(tid.clone());
            self.unlocked_hidden_threads.remove(&tid);
            if self.settings.has_hidden_chat_pin() {
                let msg = self
                    .t(
                        "🙈 Đã ẩn trò chuyện (nhập mã PIN vào ô Tìm kiếm để mở lại)",
                        "🙈 Chat hidden (enter PIN in Search to reveal)",
                    )
                    .to_string();
                self.show_toast(msg);
            } else {
                let msg = self
                    .t(
                        "🙈 Đã ẩn trò chuyện (gõ tên vào ô Tìm kiếm để mở lại)",
                        "🙈 Chat hidden (type its name in Search to reveal)",
                    )
                    .to_string();
                self.show_toast(msg);
            }
        } else {
            self.settings.hidden_threads.remove(&tid);
            self.unlocked_hidden_threads.remove(&tid);
            let msg = self.t("Đã bỏ ẩn trò chuyện", "Chat unhidden").to_string();
            self.show_toast(msg);
        }
        if let Some(th) = self.threads.iter_mut().find(|t| t.id == tid) {
            th.presentation.hidden = hide;
        }
        if hide {
            let cur_is_tid = self
                .threads
                .get(self.selected_thread_index)
                .is_some_and(|t| t.id == tid);
            if cur_is_tid {
                if let Some(next_idx) = self.threads.iter().position(|t| {
                    t.id != tid && !self.settings.hidden_threads.contains(&t.id) && !t.presentation.hidden
                }) {
                    self.switch_thread_with_draft(next_idx);
                }
            }
        }
        self.thread_list_cache = None;
        self.settings.save();
        self.persist_threads_async();
        if let Some(tx) = WORKER_TX.get() {
            let _ = tx.send(WorkerCmd::HideThread {
                thread_id: tid,
                is_group,
                hide,
            });
        }
    }

    pub(super) fn check_search_query_matches_hidden_pin(&mut self, query: &str) -> bool {
        if !self.settings.has_hidden_chat_pin() {
            return false;
        }
        if query.len() != 4 || !query.chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
        if self.hidden_pin_search_cache.0 != query {
            let matched = crate::app_lock::verify_hidden_pin_digest(
                query,
                &self.settings.hidden_chat_pin_salt,
                &self.settings.hidden_chat_pin_hash,
            );
            self.hidden_pin_search_cache = (query.to_string(), matched);
        }
        self.hidden_pin_search_cache.1
    }

    /// Evaluate in-memory lock preconditions before checking saved credentials on disk.
    fn try_trigger_lock(&mut self, ctx: &egui::Context) -> bool {
        if self.app_locked || !self.app_lock_config.enabled {
            return false;
        }
        let has_creds = crate::account_manager::has_any_saved_credentials();
        if should_trigger_lock_with_creds(&self.app_lock_config, self.app_locked, has_creds) {
            self.lock_now(ctx);
            true
        } else {
            false
        }
    }

    /// Return whether the window is effectively focused (always false while locked).
    pub(super) fn effective_window_focused(&self, ctx: &egui::Context) -> bool {
        combine_effective_focus(ctx.input(|i| i.focused), self.app_locked)
    }

    /// Return whether notification previews and toast text must be masked while locked.
    pub(super) fn should_mask_notifications(&self) -> bool {
        self.app_locked && self.app_lock_config.hide_notifications_when_locked
    }

    /// Return `(title, body, avatar_url)` masked according to `self.should_mask_notifications()`.
    fn mask_notification_payload(
        &self,
        title: &str,
        body: &str,
        avt_url: Option<String>,
        unread_count: usize,
    ) -> (String, String, Option<String>) {
        mask_chat_notification_payload(
            self.should_mask_notifications(),
            title,
            body,
            avt_url,
            unread_count,
        )
    }

    /// Mask a transient toast message when lock-screen notification hiding is active.
    fn mask_toast_if_locked(&self, fallback: &str, text: String) -> String {
        crate::app_lock::mask_toast_text(
            self.app_locked,
            self.app_lock_config.hide_notifications_when_locked,
            fallback,
            text,
        )
    }

    /// Clear account-scoped in-memory lookup caches and their companion loading sets.
    fn clear_account_ram_caches(&mut self) {
        self.link_metadata_cache.clear();
        self.loading_link_previews.clear();
        self.group_members_map.clear();
        self.fetching_group_members.clear();
        self.script_logs_cache.clear();
        self.script_loading_threads.clear();
        self.polls.clear();
        self.user_online_map.clear();
        self.edit_history_cache.clear();
        self.edit_history_open = None;
        self.friend_ids.clear();
        self.friends_loaded = false;
        self.strangers_drawer_open = false;
        self.friend_status_map.clear();
        self.checking_friend_status.clear();
        self.probed_stranger_ids.clear();
        self.thread_list_cache = None;
    }

    /// Reset UI session state shared across normal logout and forgot-passcode sign-out.
    fn reset_session_ui_after_logout(&mut self) {
        if let Some((_, rec)) = self.voice_recorder.take() {
            rec.cancel();
        }
        self.compose.clear_all();
        self.pending_retry_cids.clear();
        self.draft_map.clear();
        self.draft_reply_map.clear();
        self.draft_threads.clear();
        self.input_message.clear();
        self.replying_to = None;
        self.editing_message = None;
        self.is_logged_in = false;
        self.user_name.clear();
        self.user_uin.clear();
        self.user_send2me_id.clear();
        self.syncing_history = false;
        self.user_avatar = None;
        crate::account_manager::set_active_uin("");
        self.background_unread.clear();
        self.threads.clear();
        self.unread_counts.clear();
        self.reaction_unread_counts.clear();
        self.notified_msg_ids.clear();
        if let Ok(mut watch) = VANISH_THREADS.lock() {
            watch.clear();
        }
        self.selected_thread_index = 0;
        self.unlocked_hidden_threads.clear();
        self.hidden_pin_modal = None;
        self.hidden_pin_search_cache = (String::new(), false);
        self.password_login_status = compose_state::PasswordLoginStatus::Idle;
        self.set_qr_loading(
            self.t("Đang xin mã QR mới…", "Requesting a new QR code…")
                .into(),
        );
        self.status_msg = self.t("Đã đăng xuất", "Signed out").into();
        // Đăng xuất → cache nhóm không còn giá trị.
        self.group_note_drafts.clear();
        self.group_note_loaded.clear();
        self.group_llm_privacy.clear();
        self.group_note_edited_at.clear();
        self.group_note_save_retry_at.clear();
        self.group_note_saved_label.clear();
        self.group_watch_inputs.clear();
        self.group_watch_cache.clear();
        self.group_stats_cache.clear();
        self.script_list_cache.clear();
        self.script_editing_id = None;
        self.script_output.clear();
        self.group_note_loading.clear();
        self.group_note_load_error.clear();
        self.group_stats_loading.clear();
        self.group_summary_pending = None;
        self.group_jump_pending = None;
        self.saved_items.clear();
        self.scheduled_items.clear();
        self.sidebar_db_search_query.clear();
        self.sidebar_db_search_hits.clear();
        self.sidebar_db_search_inflight = None;
        self.doc_previews.clear();
        self.doc_preview_loading.clear();
        self.doc_preview_errors.clear();
        self.doc_viewer = None;
        self.clear_account_ram_caches();
        self.clear_pending_texture_uploads();
        self.incoming_popup = None;
        self.reaction_inbox = crate::reactions::ReactionInbox::default();
        self.zalo_pc_detection = None;
        self.zalo_pc_migrating = false;
        self.zalo_pc_migrate_status.clear();
        self.smooth_wheel.reset();
        self.group_sender_gen = self.group_sender_gen.wrapping_add(1);
        self.group_sender_cache = GroupSenderCache::default();
        self.chat_row_heights = ChatRowHeightCache::default();
        messages::invalidate_local_attachment_cache();
        self.publish_known_threads();
    }

    /// Clear active thread's unread badge and advance its read-point when focused (#146).
    fn mark_active_thread_read_if_focused(&mut self, ctx: &egui::Context) {
        if !self.effective_window_focused(ctx) {
            return;
        }
        let Some((tid, hidden)) = self
            .threads
            .get(self.selected_thread_index)
            .map(|t| (t.id.clone(), t.presentation.hidden))
        else {
            return;
        };
        if self.is_thread_hidden_locked(&tid, hidden) {
            return;
        }
        let Some(t) = self.threads.get_mut(self.selected_thread_index) else {
            return;
        };
        let had_unread = self.unread_counts.remove(&tid).is_some();
        let had_react = self.reaction_unread_counts.remove(&tid).is_some();
        if !had_unread && !had_react {
            return;
        }
        for m in &t.messages {
            if !m.id.is_empty() {
                self.notified_msg_ids.insert(m.id.clone());
            }
        }
        if let Some(mid) = advance_thread_read_point(t) {
            if !self.user_uin.is_empty() {
                if let Some(wtx) = WORKER_TX.get() {
                    let _ = wtx.send(WorkerCmd::MarkThreadRead {
                        uin: self.user_uin.clone(),
                        thread_id: tid,
                        msg_id: mid,
                    });
                }
            }
        }
        let total_unread: usize = self.unread_counts.values().sum();
        let title = if total_unread > 0 {
            format!("({total_unread}) ctdozlite")
        } else {
            "ctdozlite".to_string()
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
    }

    /// Drops any pending non-call texture uploads and unblocks their keys in `loading_stickers`.
    fn clear_pending_texture_uploads(&mut self) {
        while let Some((key, _)) = self.pending_texture_uploads.pop_front() {
            self.loading_stickers.remove(&key);
        }
    }

    /// Uploads a decoded image to GPU memory and protects it in `last_frame_textures` until rendered.
    fn upload_decoded_texture(&mut self, ctx: &egui::Context, key: String, image: egui::ColorImage) {
        let options = if is_call_texture_key(&key) {
            TextureOptions::LINEAR
        } else {
            TextureOptions {
                mipmap_mode: Some(egui::TextureFilter::Linear),
                ..TextureOptions::LINEAR
            }
        };
        let bytes = (image.size[0] as u64)
            .saturating_mul(image.size[1] as u64)
            .saturating_mul(4);
        let tex = ctx.load_texture(&key, image, options);
        install_uploaded_texture(
            &mut self.sticker_textures,
            &mut self.texture_lru,
            &mut self.last_frame_textures,
            &mut self.loading_stickers,
            key,
            tex,
            bytes,
            self.active_call.is_some(),
        );
    }

    /// Uploads at most `MAX_TEXTURE_UPLOADS_PER_FRAME` pending textures and schedules another frame if more wait.
    fn drain_pending_texture_uploads(&mut self, ctx: &egui::Context) {
        if self.pending_texture_uploads.is_empty() {
            return;
        }
        let (batch, has_more) = take_pending_upload_batch(
            &mut self.pending_texture_uploads,
            MAX_TEXTURE_UPLOADS_PER_FRAME,
        );
        for (key, image) in batch {
            self.upload_decoded_texture(ctx, key, image);
        }
        if has_more {
            ctx.request_repaint();
        }
    }

    fn check_events(&mut self, ctx: &egui::Context) {
        #[cfg(windows)]
        if self.windows_quit_ready {
            return;
        }
        release_cooled_failed_stickers_with_elapsed(
            &mut self.loading_stickers,
            &self.failed_stickers,
            |last_fail| last_fail.elapsed(),
        );
        while let Ok(event) = self.event_rx.try_recv() {
            #[cfg(windows)]
            if self.windows_quit_deadline_secs.is_some()
                && !matches!(&event, GuiEvent::SettingsSaveFailed | GuiEvent::SettingsFlushed)
            {
                continue;
            }
            let live_delivery = matches!(&event, GuiEvent::LiveThreadsUpdated(_));
            let is_history_delivery = matches!(&event, GuiEvent::HistoryThreadsLoaded { .. });
            if let GuiEvent::HistoryThreadsLoaded { account_uin, .. } = &event {
                if !account_uin.is_empty()
                    && !self.user_uin.is_empty()
                    && account_uin != &self.user_uin
                {
                    continue;
                }
            }
            let en = self.is_en();
            match event {
                GuiEvent::NotificationAuthorization { request_id, result } => {
                    self.notification_authorization.finish(request_id, result);
                }
                GuiEvent::QrReady { qr_image, .. } => {
                    self.qr_texture =
                        Some(ctx.load_texture("qr_code_tex", qr_image, TextureOptions::NEAREST));
                    self.qr_ui_state = compose_state::QrUiState::Ready;
                    self.qr_status = tr(
                        en,
                        "Mở ứng dụng Zalo trên điện thoại và quét mã QR",
                        "Open Zalo on your phone and scan the QR code",
                    )
                    .into();
                    self.login_in_progress = false;
                }
                GuiEvent::QrScanned { name } => {
                    self.qr_ui_state = compose_state::QrUiState::Scanned { name: name.clone() };
                    self.qr_status = if en {
                        format!("Scanned by {name} — Tap 'Log in' on your phone…")
                    } else {
                        format!("Đã quét bởi {name} — Vui lòng bấm 'Đăng nhập' trên điện thoại…")
                    };
                }
                GuiEvent::LoginSuccess { name, uin, send2me_id, avatar } => {
                    // Đổi acc: flush note pending của acc cũ TRƯỚC khi đổi identity,
                    // rồi clear cache workspace để acc mới không thấy/đè state cũ.
                    if self.user_uin != uin {
                        if let Some(prev_tid) =
                            self.threads.get(self.selected_thread_index).map(|t| t.id.clone())
                        {
                            if !prev_tid.is_empty() && !self.user_uin.is_empty() {
                                self.save_current_draft();
                            }
                        }
                        self.flush_group_note_pending();
                        if !self.user_uin.is_empty() {
                            self.compose.clear_account(&self.user_uin);
                        }
                        self.pending_retry_cids.clear();
                        self.editing_message = None;
                        self.replying_to = None;
                        self.input_message.clear();
                        self.group_note_drafts.clear();
                        self.group_note_loaded.clear();
                        self.group_llm_privacy.clear();
                        self.group_note_edited_at.clear();
                        self.group_note_save_retry_at.clear();
                        self.group_note_saved_label.clear();
                        self.group_watch_inputs.clear();
                        self.group_watch_cache.clear();
                        self.group_stats_cache.clear();
                        self.script_list_cache.clear();
                        self.script_editing_id = None;
                        self.script_output.clear();
                        self.group_note_loading.clear();
                        self.group_note_load_error.clear();
                        self.group_stats_loading.clear();
                        self.group_summary_pending = None;
                        self.group_jump_pending = None;
                        self.clear_pending_texture_uploads();
                    }
                    // Refresh (đã login ĐÚNG cùng tài khoản) thì merge, KHÔNG clear —
                    // đổi sang tài khoản khác PHẢI clear sạch state cũ (#119).
                    let is_refresh = self.is_logged_in && self.user_uin == uin;
                    self.is_logged_in = true;
                    self.has_saved_credentials_cached = true;
                    self.pending_add_account_uin = None;
                    self.user_name = name;
                    self.user_uin = uin;
                    self.user_send2me_id = send2me_id;
                    self.syncing_history = false;
                    crate::account_manager::set_active_uin(&self.user_uin);
                    self.background_unread.remove(&self.user_uin);
                    if avatar.is_some() {
                        self.user_avatar = avatar;
                    }
                    if !is_refresh {
                        self.threads.clear();
                        self.unread_counts.clear();
                        self.reaction_unread_counts.clear();
                        self.notified_msg_ids.clear();
                        self.history_reached_start.clear();
                        self.hydrated_threads.clear();
                        self.hydrating_threads.clear();
                        self.vanish_user_disabled.clear();
                        self.draft_map.clear();
                        self.draft_reply_map.clear();
                        self.draft_threads.clear();
                        self.reminder_items.clear();
                        self.reminder_due_pending.clear();
                        self.incoming_popup = None;
                        self.reaction_inbox = crate::reactions::ReactionInbox::default();
                        self.doc_previews.clear();
                        self.doc_preview_loading.clear();
                        self.doc_preview_errors.clear();
                        self.doc_viewer = None;
                        self.clear_account_ram_caches();
                        self.sidebar_db_search_query.clear();
                        self.sidebar_db_search_hits.clear();
                        self.sidebar_db_search_inflight = None;
                        self.selected_thread_index = 0;
                        self.refresh_scheduled_items();
                        self.refresh_saved_items();
                        self.refresh_draft_reminder_cache();
                        self.publish_known_threads();
                    }
                    self.login_in_progress = false;
                    self.composer_sticker_cache.retain(|_, v| !v.is_empty());
                    self.refresh_account_menu_accounts();
                    self.status_msg = tr(
                        en,
                        "Trực tuyến · Đồng bộ thời gian thực",
                        "Online · Real-time sync",
                    )
                    .into();
                    if !self.app_locked {
                        self.app_lock_ui.last_activity_ui_time = ctx.input(|i| i.time);
                    }
                }
                GuiEvent::LoginFailed(err) => {
                    self.login_in_progress = false;
                    self.login_status_msg = if en {
                        format!("Sign-in failed: {err}")
                    } else {
                        format!("Lỗi đăng nhập: {err}")
                    };
                    self.password_login_status =
                        compose_state::PasswordLoginStatus::Error(self.login_status_msg.clone());
                    self.qr_texture = None;
                    self.qr_ui_state = compose_state::QrUiState::Error {
                        message: err.clone(),
                    };
                    self.qr_status = format!("⚠️ {err}");
                }
                #[cfg(windows)]
                GuiEvent::SettingsSaveFailed => self.show_toast(tr(
                    en,
                    "Không thể lưu cài đặt.",
                    "Could not save settings.",
                )),
                #[cfg(windows)]
                GuiEvent::SettingsFlushed => {
                    self.finish_windows_quit(ctx);
                    break;
                }
                GuiEvent::ThreadsUpdated(updates)
                | GuiEvent::LiveThreadsUpdated(updates)
                | GuiEvent::HistoryThreadsLoaded {
                    threads: updates, ..
                } => {
                    let parked = self.is_parked_in_windows_tray();
                    let parked_live = parked && live_delivery;
                    if !parked {
                        ensure_cjk_font(ctx, thread_texts(&updates));
                    }
                    if self.is_logged_in && !updates.is_empty() {
                        self.flush_group_note_pending();
                        let prev_selected = self.threads.get(self.selected_thread_index).cloned();
                        let live_ids: HashSet<String> = self
                            .threads
                            .iter()
                            .chain(updates.iter())
                            .filter(|u| !u.id.is_empty() && u.id != "0")
                            .map(|u| u.id.clone())
                            .collect();
                        let update_ids: HashSet<String> = updates
                            .iter()
                            .filter(|u| !u.id.is_empty() && u.id != "0")
                            .map(|u| u.id.clone())
                            .collect();

                        let active_tid = prev_selected
                            .as_ref()
                            .map(|t| t.id.clone())
                            .unwrap_or_default();
                        let is_focused = !parked && self.effective_window_focused(ctx);
                        let mask_notifications = self.should_mask_notifications();
                        let mut new_incoming_alert = false;
                        let mut unread_changed = false;
                        let mut chat_banners: Vec<(String, String)> = Vec::new();
                        let mut watch_toasts: Vec<String> = Vec::new();
                        let mut script_msg_pending: Vec<(String, Vec<ChatMessage>)> = Vec::new();
                        let now_ts = crate::login::unix_now() as i64;
                        for mut nt in updates {
                            let settings_muted_until = crate::unread::active_mute_until(
                                &self.settings.muted_threads,
                                &nt.id,
                                nt.is_group,
                                now_ts,
                            );
                            let incoming_settings_fresh = nt.unread.settings_fresh;
                            crate::unread::apply_muted_settings_to_thread(
                                &self.settings.muted_threads,
                                &mut nt,
                                now_ts,
                            );
                            if let Some(existing) = self.threads.iter_mut().find(|t| t.id == nt.id)
                            {
                                let is_thread_muted = crate::unread::is_thread_muted(
                                    &self.settings.muted_threads,
                                    existing,
                                    now_ts,
                                ) || crate::unread::is_thread_muted(
                                    &self.settings.muted_threads,
                                    &nt,
                                    now_ts,
                                );
                                let was_empty = existing.messages.is_empty();
                                let old_len = existing.messages.len();
                                let old_max_ts = existing
                                    .messages
                                    .iter()
                                    .map(|m| m.ts)
                                    .max()
                                    .unwrap_or(0);
                                let old_ids: std::collections::HashSet<String> = existing
                                    .messages
                                    .iter()
                                    .filter(|m| !m.id.is_empty())
                                    .map(|m| m.id.clone())
                                    .collect();
                                let seen = existing.unread.last_seen_id.as_deref().unwrap_or("");
                                #[cfg(windows)]
                                if parked_live
                                    && !is_thread_muted
                                    && self.settings.enable_notifications
                                {
                                    if let Some(tray) = &mut self.windows_tray {
                                        new_incoming_alert |= tray.record_message_alerts(
                                            &self.user_uin,
                                            &nt.id,
                                            &nt.messages,
                                            seen,
                                        );
                                    }
                                }
                                let live_unread = parked_live.then(|| {
                                    nt.messages
                                        .iter()
                                        .filter(|m| {
                                            tray_unread_message(m, seen)
                                                && (seen.is_empty() || !old_ids.contains(&m.id))
                                        })
                                        .map(|m| (m.id.clone(), m.sender.clone(), m.text.clone()))
                                        .collect::<Vec<_>>()
                                });
                                let mut nt = nt;
                                if is_history_delivery
                                    && self.vanish_user_disabled.contains(&existing.id)
                                {
                                    nt.vanish = None;
                                }
                                crate::chat::merge_thread_into(existing, nt, true);
                                if let Some(until) = settings_muted_until {
                                    existing.presentation.muted = true;
                                    existing.unread.muted = true;
                                    existing.unread.muted_until = (until > 0).then_some(until);
                                } else if incoming_settings_fresh {
                                    existing.presentation.muted = existing.unread.is_muted_at(now_ts);
                                } else if existing.unread.muted_until.is_some_and(|u| u <= now_ts) {
                                    existing.presentation.muted = false;
                                    existing.unread.muted = false;
                                    existing.unread.muted_until = None;
                                }
                                if was_empty
                                    && existing.unread.last_seen_id.is_none()
                                    && !parked_live
                                {
                                    if !parked {
                                        let _ = advance_thread_read_point(existing);
                                    }
                                } else {
                                    let seen = existing.unread.last_seen_id.as_deref().unwrap_or("");
                                    let fresh_unread_ids = live_unread.unwrap_or_else(|| {
                                        collect_fresh_incoming_unread(
                                            &existing.messages,
                                            seen,
                                            &old_ids,
                                            old_max_ts,
                                        )
                                        .into_iter()
                                        .map(|m| (m.id.clone(), m.sender.clone(), m.text.clone()))
                                        .collect()
                                    });
                                    if !fresh_unread_ids.is_empty() {
                                        if self.notified_msg_ids.len() > 8192 {
                                            self.notified_msg_ids.clear();
                                        }
                                        if existing.id == active_tid && is_focused {
                                            for (mid, _, _) in &fresh_unread_ids {
                                                self.notified_msg_ids.insert(mid.clone());
                                            }
                                            self.unread_counts.remove(&existing.id);
                                            if let Some(mid) = advance_thread_read_point(existing) {
                                                if !self.user_uin.is_empty() {
                                                    if let Some(wtx) = WORKER_TX.get() {
                                                        let _ = wtx.send(WorkerCmd::MarkThreadRead {
                                                            uin: self.user_uin.clone(),
                                                            thread_id: existing.id.clone(),
                                                            msg_id: mid,
                                                        });
                                                    }
                                                }
                                            }
                                        } else {
                                            let notify_items: Vec<(String, String, String)> =
                                                fresh_unread_ids
                                                    .into_iter()
                                                    .filter(|(mid, _, _)| {
                                                        self.notified_msg_ids.insert(mid.clone())
                                                    })
                                                    .collect();
                                            let inc_cnt = notify_items.len();
                                            if inc_cnt > 0 {
                                                unread_changed = true;
                                                *self
                                                    .unread_counts
                                                    .entry(existing.id.clone())
                                                    .or_insert(0) += inc_cnt;
                                                if !is_thread_muted
                                                    && !parked
                                                    && !is_history_delivery
                                                {
                                                    new_incoming_alert = true;
                                                    if let Some((_, sender_raw, text_raw)) =
                                                        notify_items.last()
                                                    {
                                                        let unread_for_thread = self
                                                            .unread_counts
                                                            .get(&existing.id)
                                                            .copied()
                                                            .unwrap_or(1);
                                                        let existing_hidden_locked =
                                                            crate::app_lock::hidden_chat_requires_pin(
                                                                self.settings.hidden_chat_pin_enabled,
                                                                &self.settings.hidden_chat_pin_salt,
                                                                &self.settings.hidden_chat_pin_hash,
                                                            ) && (self.settings.hidden_threads.contains(&existing.id)
                                                                || existing.presentation.hidden)
                                                                && !self.unlocked_hidden_threads.contains(&existing.id);
                                                        push_thread_chat_notification(
                                                            existing,
                                                            sender_raw,
                                                            text_raw,
                                                            unread_for_thread,
                                                            mask_notifications
                                                                || existing_hidden_locked,
                                                            self.settings.tray_bubble_mode,
                                                            &self.sticker_textures,
                                                            &mut self.loading_stickers,
                                                            &self.failed_stickers,
                                                            &mut self.incoming_popup,
                                                            &mut chat_banners,
                                                        );
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                let added = existing.messages.len().saturating_sub(old_len);
                                if added > 0 {
                                    // Group Workspace: tin mới khớp từ khóa → toast ưu tiên.
                                    // Chỉ tin live (id chưa từng thấy) mới match — history
                                    // load (LoadGroupHistory merge) không bắn toast trùng.
                                    // Tôn trọng mute thread + toggle notifications; không cộng
                                    // unread riêng cho watch (tin đã có unread thread).
                                    if !is_history_delivery && existing.is_group {
                                        let fresh: Vec<&ChatMessage> = existing
                                            .messages
                                            .iter()
                                            .filter(|m| {
                                                !m.is_outgoing
                                                    && (m.id.is_empty() || !old_ids.contains(&m.id))
                                            })
                                            .collect();
                                        if !fresh.is_empty() {
                                            let hits =
                                                crate::group_watch::match_new_messages(
                                                    &self.user_uin,
                                                    &existing.id,
                                                    &fresh,
                                                );
                                            if !hits.is_empty()
                                                && !is_thread_muted
                                                && self.settings.enable_notifications
                                            {
                                                for h in hits {
                                                    watch_toasts.push(format!(
                                                        "🔔 [{}] {}: {}",
                                                        h.keyword, h.sender, h.preview
                                                    ));
                                                }
                                            }
                                        }
                                    }
                                    // Script per-thread trigger on_message/on_keyword: gom vào hàng đợi
                                    // (tránh borrow self.threads trong iter_mut), chạy sau merge.
                                    // Exclude hydrated history so opening an older chat never fires live scripts.
                                    if !is_history_delivery {
                                        let fresh_msgs: Vec<ChatMessage> = existing
                                            .messages
                                            .iter()
                                            .filter(|m| {
                                                !m.is_outgoing
                                                    && (m.id.is_empty() || !old_ids.contains(&m.id))
                                            })
                                            .cloned()
                                            .collect();
                                        if !fresh_msgs.is_empty() {
                                            script_msg_pending.push((
                                                existing.id.clone(),
                                                fresh_msgs,
                                            ));
                                        }
                                    }
                                    if existing.id == self.chat_render_window.0 {
                                        self.chat_render_window.1 += added;
                                    }
                                }
                            } else if let Some(existing) = self.threads.iter_mut().find(|t| {
                                !update_ids.contains(&t.id)
                                    && crate::chat::threads_represent_same_contact(t, &nt)
                            }) {
                                let mut nt = nt;
                                if is_history_delivery
                                    && self.vanish_user_disabled.contains(&existing.id)
                                {
                                    nt.vanish = None;
                                }
                                crate::chat::merge_thread_into(existing, nt, true);
                                if let Some(until) = settings_muted_until {
                                    existing.presentation.muted = true;
                                    existing.unread.muted = true;
                                    existing.unread.muted_until = (until > 0).then_some(until);
                                } else if incoming_settings_fresh {
                                    existing.presentation.muted = existing.unread.is_muted_at(now_ts);
                                } else if existing.unread.muted_until.is_some_and(|u| u <= now_ts) {
                                    existing.presentation.muted = false;
                                    existing.unread.muted = false;
                                    existing.unread.muted_until = None;
                                }
                            } else if !nt.id.is_empty() && nt.id != "0" {
                                // Brand-new thread chưa có read-point (#1445): đây là lần
                                // đầu thấy thread (history load hoặc poll đầu), KHÔNG
                                // đếm toàn bộ history thành unread và không banner tin cũ.
                                // Lựa chọn: seed read-point = tin mới nhất rồi đếm 0 —
                                // lần đầu mở app không báo ồ ạt, tin mới sau đó (WS
                                // event / poll batch tiếp theo) mới đếm qua nhánh
                                // merge ở trên. Đơn giản và đúng vì mọi tin trong
                                // batch đầu đều là history, không phải tin mới.
                                let is_thread_muted = crate::unread::is_thread_muted(
                                    &self.settings.muted_threads,
                                    &nt,
                                    now_ts,
                                );
                                let seen = nt.unread.last_seen_id.as_deref().unwrap_or("");
                                #[cfg(windows)]
                                if parked_live
                                    && !is_thread_muted
                                    && self.settings.enable_notifications
                                {
                                    if let Some(tray) = &mut self.windows_tray {
                                        new_incoming_alert |= tray.record_message_alerts(
                                            &self.user_uin,
                                            &nt.id,
                                            &nt.messages,
                                            seen,
                                        );
                                    }
                                }
                                if seen.is_empty() && !parked_live {
                                    if !parked {
                                        let _ = advance_thread_read_point(&mut nt);
                                    }
                                    self.threads.push(nt);
                                    continue;
                                }
                                let unseen_items: Vec<(String, String, String)> = nt
                                    .messages
                                    .iter()
                                    .filter(|m| {
                                        !m.is_outgoing
                                            && m.kind != crate::message_model::MessageKind::System
                                            && m.unread_policy.counts_unread()
                                            && (seen.is_empty()
                                                || crate::unread::compare_ids(&m.id, seen)
                                                    == Some(std::cmp::Ordering::Greater))
                                            && (!parked_live || !m.id.is_empty())
                                            && (m.id.is_empty()
                                                || self.notified_msg_ids.insert(m.id.clone()))
                                    })
                                    .map(|m| (m.id.clone(), m.sender.clone(), m.text.clone()))
                                    .collect();
                                let inc_cnt = unseen_items.len();
                                if inc_cnt > 0 && (nt.id != active_tid || !is_focused) {
                                    unread_changed = true;
                                    *self.unread_counts.entry(nt.id.clone()).or_insert(0) +=
                                        inc_cnt;
                                }
                                if !parked
                                    && !is_thread_muted
                                    && inc_cnt > 0
                                    && (nt.id != active_tid || !is_focused)
                                {
                                    new_incoming_alert = true;
                                    if let Some((_, sender_raw, text_raw)) =
                                        unseen_items.last()
                                    {
                                        let nt_hidden_locked = self.is_thread_hidden_locked(
                                            &nt.id,
                                            nt.presentation.hidden,
                                        );
                                        push_thread_chat_notification(
                                            &nt,
                                            sender_raw,
                                            text_raw,
                                            inc_cnt,
                                            mask_notifications || nt_hidden_locked,
                                            self.settings.tray_bubble_mode,
                                            &self.sticker_textures,
                                            &mut self.loading_stickers,
                                            &self.failed_stickers,
                                            &mut self.incoming_popup,
                                            &mut chat_banners,
                                        );
                                    }
                                }
                                self.threads.push(nt);
                            }
                        }
                        // Group Workspace: bắn toast khớp keyword sau merge (ưu tiên, sau cùng thắng).
                        if mask_notifications {
                            if let Some(first) = watch_toasts.into_iter().next() {
                                self.show_toast(self.mask_toast_if_locked(
                                    tr(en, "🔔 Bạn có thông báo mới", "🔔 You have a new notification"),
                                    first,
                                ));
                            }
                        } else {
                            for toast in watch_toasts {
                                self.show_toast(toast);
                            }
                        }
                        let notify = new_incoming_alert && self.settings.enable_notifications;
                        self.group_sender_gen = self.group_sender_gen.wrapping_add(1);
                        if notify {
                            if self.settings.play_notification_sound {
                                crate::media::play_notification_chime();
                            }
                            #[cfg(not(target_os = "windows"))]
                            crate::os_notify::notify_chat_batch(&chat_banners);
                            #[cfg(target_os = "windows")]
                            self.notify_windows_tray();
                            ctx.request_repaint();
                            if !is_focused && !parked {
                                ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                                    egui::UserAttentionType::Informational,
                                ));
                            }
                        }
                        if notify || (parked && unread_changed) {
                            let total_unread: usize = self.unread_counts.values().sum();
                            let title = if total_unread > 0 {
                                format!("({total_unread}) ctdozlite")
                            } else {
                                "ctdozlite".to_string()
                            };
                            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
                        }
                        crate::chat::migrate_legacy_cloud_thread(&mut self.threads, &self.user_send2me_id);
                        crate::chat::deduplicate_threads(&mut self.threads, Some(&live_ids));
                        // Restore selected thread by exact `id` first so contacts sharing the
                        // same Zalo display name never jump to each other's chat window (#63).
                        if let Some(prev) = prev_selected {
                            if let Some(idx) = self.threads.iter().position(|t| t.id == prev.id) {
                                self.selected_thread_index = idx;
                            } else if let Some(idx) = self
                                .threads
                                .iter()
                                .position(|t| crate::chat::threads_represent_same_contact(t, &prev))
                            {
                                self.selected_thread_index = idx;
                            }
                        }
                        if self.selected_thread_index >= self.threads.len() {
                            self.selected_thread_index = self.threads.len().saturating_sub(1);
                        }
                        // A merge may bring a stale history total; the event ledger is authoritative.
                        if !self.reaction_inbox.is_empty() {
                            for t in self.threads.iter_mut() {
                                self.reaction_inbox.apply_to(&mut t.messages);
                            }
                        }
                        self.refresh_vanish_watch();
                        if !is_history_delivery {
                            self.persist_threads_async();
                        }
                        // Script on_message/on_keyword: gate rẻ theo DB rồi chạy trên RAM snapshot.
                        if !script_msg_pending.is_empty() {
                            let db = crate::store::db_path_for_account(&self.user_uin);
                            let gated: Vec<(String, Vec<ChatMessage>)> =
                                crate::store::MessageStore::open_no_migrate(&db)
                                    .map(|s| {
                                        script_msg_pending
                                            .into_iter()
                                            .filter(|(tid, _)| s.thread_has_message_scripts(tid))
                                            .collect()
                                    })
                                    .unwrap_or_default();
                            if !gated.is_empty() {
                                let snapshot = self.threads.clone();
                                let tx = self.event_tx.clone();
                                let uin = self.user_uin.clone();
                                std::thread::spawn(move || {
                                    for (tid, fresh) in &gated {
                                        Self::run_message_scripts(
                                            &db, &uin, tid, &snapshot, fresh, &tx,
                                        );
                                    }
                                });
                            }
                        }
                        // A pin/unpin from another device arrives only as an event message, so the
                        // board has to be re-read before the banner/chips can match the server.
                        self.maybe_refresh_board_pins();
                        if !is_history_delivery {
                            let prio = if live_delivery { Some(&update_ids) } else { None };
                            self.queue_stranger_status_probes(prio);
                        }
                    }
                    self.status_msg = if self.is_en() {
                        format!("Online · Updated {}", crate::ui::clock())
                    } else {
                        format!("Trực tuyến · Cập nhật {}", crate::ui::clock())
                    };
                }
                GuiEvent::SessionExpired(reason) => {
                    let was_logged_in = self.is_logged_in;
                    self.is_logged_in = false;
                    self.password_login_status = compose_state::PasswordLoginStatus::Idle;
                    if was_logged_in || self.qr_texture.is_none() {
                        self.qr_texture = None;
                        self.qr_ui_state = compose_state::QrUiState::Expired {
                            reason: reason.clone(),
                        };
                        self.qr_status = if en {
                            format!("{reason} — Scan the QR code below to reconnect.")
                        } else {
                            format!("{reason} — Quét mã QR bên dưới để khôi phục phiên trực tuyến.")
                        };
                    }
                    self.status_msg = if en {
                        format!("{reason} (Local message history is preserved)")
                    } else {
                        format!("{reason} (Lịch sử tin nhắn vẫn được bảo toàn)")
                    };
                }
                GuiEvent::SessionUnreachable(reason) => {
                    // Only the network failed: stay logged in, keep the thread list, and
                    // let the next poll retry (#21).
                    self.status_msg = if en {
                        format!("⚠️ {reason} — retrying…")
                    } else {
                        format!("⚠️ {reason} — đang thử lại…")
                    };
                }
                GuiEvent::LocalDataWiped => {
                    self.compose.clear_account(&self.user_uin);
                    self.pending_retry_cids.clear();
                    self.threads.clear();
                    self.unread_counts.clear();
                    self.reaction_unread_counts.clear();
                    self.notified_msg_ids.clear();
                    self.doc_previews.clear();
                    self.doc_preview_loading.clear();
                    self.doc_preview_errors.clear();
                    self.doc_viewer = None;
                    self.clear_account_ram_caches();
                    self.sidebar_db_search_query.clear();
                    self.sidebar_db_search_hits.clear();
                    self.sidebar_db_search_inflight = None;
                    self.selected_thread_index = 0;
                    // Sweep không còn gì để quét — clear để đổi acc sau không quét nhầm (#875).
                    if let Ok(mut watch) = VANISH_THREADS.lock() {
                        watch.clear();
                    }
                    // Group Workspace cache theo DB cũ → xoá cùng.
                    self.group_note_drafts.clear();
                    self.group_note_loaded.clear();
                    self.group_llm_privacy.clear();
                    self.group_note_edited_at.clear();
                    self.group_note_save_retry_at.clear();
                    self.group_note_saved_label.clear();
                    self.group_watch_inputs.clear();
                    self.group_watch_cache.clear();
                    self.group_stats_cache.clear();
                    self.script_list_cache.clear();
                    self.script_editing_id = None;
                    self.script_output.clear();
                    self.group_note_loading.clear();
                    self.group_note_load_error.clear();
                    self.group_stats_loading.clear();
                    self.group_summary_pending = None;
                    self.group_jump_pending = None;
                    self.refresh_account_menu_accounts();
                }
                GuiEvent::BackgroundAccountActivity(activity) => {
                    self.handle_background_account_activity(activity);
                }
                GuiEvent::LoggedOut => {
                    self.reset_session_ui_after_logout();
                    self.refresh_account_menu_accounts();
                }
                GuiEvent::AccountSwitched {
                    uin,
                    send2me_id,
                    name,
                    avatar,
                    threads,
                } => {
                    self.flush_group_note_pending();
                    if let Some(prev_tid) =
                        self.threads.get(self.selected_thread_index).map(|t| t.id.clone())
                    {
                        if !prev_tid.is_empty() && !self.user_uin.is_empty() {
                            let _ = self.sync_active_composer_for_thread(&prev_tid);
                        }
                    }
                    self.pending_retry_cids.clear();
                    self.editing_message = None;
                    self.is_logged_in = true;
                    self.has_saved_credentials_cached = true;
                    self.pending_add_account_uin = None;
                    self.user_uin = uin;
                    self.user_send2me_id = send2me_id;
                    self.syncing_history = false;
                    crate::account_manager::set_active_uin(&self.user_uin);
                    self.background_unread.remove(&self.user_uin);
                    // Counts were keyed by the previous account's threads. Rebuild them
                    // from the read-points so messages stored while this account was in
                    // the background still show as unread.
                    self.reaction_unread_counts.clear();
                    self.notified_msg_ids.clear();
                    self.unread_counts = unread_counts_from_read_points(&threads);
                    self.user_name = name.clone();
                    self.user_avatar = avatar;
                    self.threads = threads;
                    // Acc mới mang vanish policy riêng — rebuild watch để sweep
                    // thread khôi phục từ SQLite, không giữ watch của acc cũ (#875).
                    self.refresh_vanish_watch();
                    self.selected_thread_index = 0;
                    self.status_msg = if en {
                        format!("Switched to account {name}")
                    } else {
                        format!("Đã chuyển sang tài khoản {name}")
                    };
                    self.history_reached_start.clear();
                    self.hydrated_threads.clear();
                    self.hydrating_threads.clear();
                    self.vanish_user_disabled.clear();
                    self.zalo_pc_detection = None;
                    self.zalo_pc_migrating = false;
                    self.zalo_pc_migrate_status.clear();
                    self.smooth_wheel.reset();
                    self.group_sender_gen = self.group_sender_gen.wrapping_add(1);
                    self.group_sender_cache = GroupSenderCache::default();
                    self.chat_row_heights = ChatRowHeightCache::default();
                    messages::invalidate_local_attachment_cache();
                    // Group Workspace cache theo tài khoản cũ → xoá để nạp lại từ DB mới.
                    self.group_note_drafts.clear();
                    self.group_note_loaded.clear();
                    self.group_llm_privacy.clear();
                    self.group_note_edited_at.clear();
                    self.group_note_save_retry_at.clear();
                    self.group_note_saved_label.clear();
                    self.group_watch_inputs.clear();
                    self.group_watch_cache.clear();
                    self.group_stats_cache.clear();
                    self.script_list_cache.clear();
                    self.script_editing_id = None;
                    self.script_output.clear();
                    self.group_note_loading.clear();
                    self.group_note_load_error.clear();
                    self.group_stats_loading.clear();
                    self.group_summary_pending = None;
                    self.group_jump_pending = None;
                    // Nháp + reminder theo acc cũ → xoá để nạp lại từ DB mới.
                    self.draft_map.clear();
                    self.draft_reply_map.clear();
                    self.draft_threads.clear();
                    self.reminder_items.clear();
                    self.reminder_due_pending.clear();
                    self.remind_pick_msg = None;
                    self.remind_custom_open = false;
                    self.remind_custom_input.clear();
                    self.input_message.clear();
                    self.replying_to = None;
                    self.incoming_popup = None;
                    self.reaction_inbox = crate::reactions::ReactionInbox::default();
                    self.doc_previews.clear();
                    self.doc_preview_loading.clear();
                    self.doc_preview_errors.clear();
                    self.doc_viewer = None;
                    self.clear_account_ram_caches();
                    self.sidebar_db_search_query.clear();
                    self.sidebar_db_search_hits.clear();
                    self.sidebar_db_search_inflight = None;
                    self.refresh_account_menu_accounts();
                    self.refresh_scheduled_items();
                    self.refresh_saved_items();
                    self.refresh_draft_reminder_cache();
                    if let Some(first_tid) = self.threads.first().map(|t| t.id.clone()) {
                        self.load_draft_for(&first_tid);
                    }
                    self.publish_known_threads();
                    if let Some(tx) = WORKER_TX.get() {
                        let _ = tx.send(WorkerCmd::RefreshThreads);
                    }
                    if !self.app_locked {
                        self.app_lock_ui.last_activity_ui_time = ctx.input(|i| i.time);
                    }
                }
                GuiEvent::MessageSent {
                    account_uin,
                    client_message_id,
                    thread_id,
                    text,
                    mentions,
                    msg_id,
                    op_id,
                    draft_revision,
                } => {
                    if !account_uin.is_empty() && account_uin != self.user_uin {
                        return;
                    }
                    let old_retry_cid = self.pending_retry_cids.remove(&op_id);
                    if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
                        if let Some(ref old_cid) = old_retry_cid {
                            t.messages
                                .retain(|m| !(m.is_outgoing && m.client_message_id == *old_cid));
                        }
                        t.preview = text.clone();
                        let now = crate::ui::clock();
                        t.time = now.clone();
                        let final_id = if msg_id.is_empty() {
                            format!("out_{client_message_id}")
                        } else {
                            msg_id
                        };
                        let mut out_msg = ChatMessage {
                            id: final_id,
                            client_message_id,
                            sender: "Tôi".into(),
                            text,
                            time: now,
                            is_outgoing: true,
                            ts: (crate::login::unix_now() * 1000) as i64,
                            ..Default::default()
                        };
                        crate::chat::apply_outgoing_mentions_to_message(&mut out_msg, &mentions);
                        merge_sent_message(t, out_msg);
                        self.persist_threads_async();
                    }
                    let key = self.compose_key_for(&thread_id);
                    if self
                        .compose
                        .clear_draft_if_matching(&key, draft_revision)
                        .is_some()
                    {
                        self.sync_legacy_draft_maps(&key);
                        if !self.user_uin.is_empty() {
                            if let Some(wtx) = WORKER_TX.get() {
                                let _ = wtx.send(WorkerCmd::DeleteDraft {
                                    uin: self.user_uin.clone(),
                                    thread_id: thread_id.clone(),
                                });
                            }
                        }
                    }
                    self.status_msg = if en {
                        format!("Message sent at {}", crate::ui::clock())
                    } else {
                        format!("Đã gửi tin nhắn lúc {}", crate::ui::clock())
                    };
                }
                GuiEvent::StickerSent {
                    account_uin,
                    client_message_id,
                    thread_id,
                    msg_id,
                    sticker_id,
                    cate_id,
                    sticker_type,
                    op_id: _,
                } => {
                    if !account_uin.is_empty() && account_uin != self.user_uin {
                        return;
                    }
                    if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
                        t.preview = "[Nhãn dán]".into();
                        let now = crate::ui::clock();
                        t.time = now.clone();
                        let final_id = if msg_id.is_empty() {
                            format!("out_{client_message_id}")
                        } else {
                            msg_id
                        };
                        merge_sent_message(
                            t,
                            ChatMessage {
                                id: final_id,
                                client_message_id,
                                sender: "Tôi".into(),
                                text: "[Nhãn dán]".into(),
                                time: now,
                                is_outgoing: true,
                                ts: (crate::login::unix_now() * 1000) as i64,
                                sticker_id: Some(sticker_id),
                                sticker_cate_id: Some(cate_id),
                                sticker_type: Some(sticker_type),
                                ..Default::default()
                            },
                        );
                        self.persist_threads_async();
                    }
                    self.status_msg = if en {
                        format!("Sticker sent at {}", crate::ui::clock())
                    } else {
                        format!("Đã gửi nhãn dán lúc {}", crate::ui::clock())
                    };
                }
                GuiEvent::AttachmentSent {
                    account_uin,
                    thread_id,
                    msg,
                    op_id,
                    draft_revision,
                } => {
                    if !account_uin.is_empty() && account_uin != self.user_uin {
                        return;
                    }
                    let is_pending =
                        msg.delivery == crate::message_model::DeliveryState::Pending;
                    let old_retry_cid = if is_pending {
                        None
                    } else {
                        self.pending_retry_cids.remove(&op_id)
                    };
                    if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
                        if let Some(ref old_cid) = old_retry_cid {
                            t.messages
                                .retain(|m| !(m.is_outgoing && m.client_message_id == *old_cid));
                        }
                        t.preview = msg.text.clone();
                        t.time = msg.time.clone();
                        if is_pending {
                            crate::chat::merge_thread_into(
                                t,
                                crate::chat::Thread {
                                    messages: vec![msg],
                                    ..Default::default()
                                },
                                false,
                            );
                        } else {
                            merge_sent_message(t, msg);
                            self.persist_threads_async();
                        }
                    }
                    if !is_pending {
                        let key = self.compose_key_for(&thread_id);
                        if self
                            .compose
                            .clear_draft_if_matching(&key, draft_revision)
                            .is_some()
                        {
                            self.sync_legacy_draft_maps(&key);
                            if !self.user_uin.is_empty() {
                                if let Some(wtx) = WORKER_TX.get() {
                                    let _ = wtx.send(WorkerCmd::DeleteDraft {
                                        uin: self.user_uin.clone(),
                                        thread_id: thread_id.clone(),
                                    });
                                }
                            }
                        }
                    }
                    messages::invalidate_local_attachment_cache();
                    self.status_msg = if is_pending {
                        tr(
                            en,
                            "⏳ Đang tải lên tập tin đính kèm…",
                            "⏳ Uploading attachment…",
                        )
                        .to_string()
                    } else if en {
                        format!("Attachment sent at {}", crate::ui::clock())
                    } else {
                        format!("Đã gửi đính kèm lúc {}", crate::ui::clock())
                    };
                }
                GuiEvent::QuoteSent {
                    account_uin,
                    client_message_id,
                    thread_id,
                    text,
                    mentions,
                    msg_id,
                    quoted,
                    op_id,
                    draft_revision,
                } => {
                    if !account_uin.is_empty() && account_uin != self.user_uin {
                        return;
                    }
                    let old_retry_cid = self.pending_retry_cids.remove(&op_id);
                    if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
                        if let Some(ref old_cid) = old_retry_cid {
                            t.messages
                                .retain(|m| !(m.is_outgoing && m.client_message_id == *old_cid));
                        }
                        t.preview = text.clone();
                        let now = crate::ui::clock();
                        t.time = now.clone();
                        let final_id = if msg_id.is_empty() {
                            format!("out_{client_message_id}")
                        } else {
                            msg_id
                        };
                        let reply_to_thumb = quoted
                            .link_thumb
                            .clone()
                            .filter(|u| !u.is_empty())
                            .or_else(|| {
                                quoted
                                    .link_url
                                    .clone()
                                    .filter(|u| crate::chat::is_zalo_photo_cdn_url(u))
                            });
                        let reply_to_text = {
                            let preview = crate::chat::quote_preview_text(&quoted);
                            if preview.trim().is_empty() {
                                Some(quoted.text.clone())
                            } else {
                                Some(preview)
                            }
                        };
                        let mut out_msg = ChatMessage {
                            id: final_id,
                            client_message_id,
                            sender: "Tôi".into(),
                            text,
                            time: now,
                            is_outgoing: true,
                            ts: (crate::login::unix_now() * 1000) as i64,
                            reply_to_id: Some(quoted.id.clone()),
                            reply_to_sender: Some(quoted.sender.clone()),
                            reply_to_text,
                            reply_to_thumb,
                            ..Default::default()
                        };
                        crate::chat::apply_outgoing_mentions_to_message(&mut out_msg, &mentions);
                        merge_sent_message(t, out_msg);
                        self.persist_threads_async();
                    }
                    let key = self.compose_key_for(&thread_id);
                    if self
                        .compose
                        .clear_draft_if_matching(&key, draft_revision)
                        .is_some()
                    {
                        self.sync_legacy_draft_maps(&key);
                        if !self.user_uin.is_empty() {
                            if let Some(wtx) = WORKER_TX.get() {
                                let _ = wtx.send(WorkerCmd::DeleteDraft {
                                    uin: self.user_uin.clone(),
                                    thread_id: thread_id.clone(),
                                });
                            }
                        }
                    }
                    self.status_msg = if en {
                        format!("Reply sent at {}", crate::ui::clock())
                    } else {
                        format!("Đã gửi trả lời lúc {}", crate::ui::clock())
                    };
                }
                GuiEvent::Reacted {
                    thread_id,
                    msg_id,
                    ts,
                    reaction,
                } => {
                    if crate::chat::is_clear_reaction(&reaction) {
                        let now_ms = crate::login::unix_now();
                        let mut target_client_id = String::new();
                        if let Some(t) = self.threads.iter().find(|t| t.id == thread_id) {
                            if let Some(m) = t.messages.iter().find(|m| {
                                (!msg_id.is_empty() && m.id == msg_id)
                                    || (ts > 0 && m.ts == ts)
                            }) {
                                target_client_id = m.client_message_id.clone();
                            }
                        }
                        let mut clear_evs = vec![crate::reactions::ReactionEvent {
                            message_id: msg_id.clone(),
                            client_message_id: target_client_id.clone(),
                            thread_id: thread_id.clone(),
                            sender_id: "0".into(),
                            r_type: -1,
                            ts: now_ms,
                            ..Default::default()
                        }];
                        if !self.user_uin.is_empty() && self.user_uin != "0" {
                            clear_evs.push(crate::reactions::ReactionEvent {
                                message_id: msg_id.clone(),
                                client_message_id: target_client_id,
                                thread_id: thread_id.clone(),
                                sender_id: self.user_uin.clone(),
                                r_type: -1,
                                ts: now_ms,
                                ..Default::default()
                            });
                        }
                        self.reaction_inbox.record_new(&clear_evs);
                        let mut changed = false;
                        if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
                            changed |= self.reaction_inbox.apply_to(&mut t.messages);
                            for m in t.messages.iter_mut() {
                                if (!msg_id.is_empty() && m.id == msg_id)
                                    || (ts > 0 && m.ts == ts)
                                {
                                    for ev in &clear_evs {
                                        changed |= m.apply_reaction(ev);
                                    }
                                }
                            }
                        }
                        if changed {
                            self.persist_threads_async();
                        }
                        self.status_msg =
                            tr(en, "Đã thu hồi cảm xúc", "Reaction removed").into();
                    } else {
                        // Counts come only from the `chat.reaction` echo (ReactionEventsReceived);
                        // adding here as well double-counted every click.
                        self.status_msg = tr(en, "Đã thả cảm xúc", "Reaction added").into();
                    }
                }
                GuiEvent::ReactionEventsReceived(events) => {
                    // Count/banner ONLY newly accepted events (replays ignored) and
                    // only onto MY OWN messages (peer→peer reactions excluded).
                    // Target lookup is ID-first, timestamp-fallback (#1745); the
                    // per-thread unread loop additionally requires `is_outgoing`
                    // like the banner gate (#1812), and both loops iterate the
                    // accepted subset so repeats never double-count (#473, #1773).
                    let total = events.len();
                    let pending_before = self.reaction_inbox.pending_len();
                    let accepted = self.reaction_inbox.record_new(&events);
                    let mut changed = false;
                    for t in self.threads.iter_mut() {
                        changed |= self.reaction_inbox.apply_to(&mut t.messages);
                    }
                    crate::reactions::trace_batch(
                        total,
                        total.saturating_sub(
                            self.reaction_inbox
                                .pending_len()
                                .saturating_sub(pending_before),
                        ),
                        usize::from(changed),
                        &[],
                    );
                    if changed {
                        self.persist_threads_async();
                    }
                    // Reaction banners for peer reactions onto MY OWN messages
                    // (gate: skip own/removal/historical; respect mute + master toggle).
                    let mut reaction_banners: Vec<(String, String, Option<String>, bool, String)> =
                        Vec::new();
                    let my_uid = self.user_uin.clone();
                    let reactions_notify_on = self.settings.enable_notifications;
                    let reactions_sound_on =
                        self.settings.enable_notifications && self.settings.play_notification_sound;
                    let now_ts_react = crate::login::unix_now();
                    if self.reaction_banner_mark.0 != self.user_uin {
                        self.reaction_banner_mark = (
                            self.user_uin.clone(),
                            crate::reactions::load_banner_mark(&self.user_uin),
                        );
                    }
                    let banner_state = self.reaction_banner_mark.1.clone();
                    for ev in &accepted {
                        if ev.r_type < 0 || ev.historical || banner_state.is_done(ev) {
                            continue;
                        }
                        if ev.sender_id.is_empty() || ev.sender_id == my_uid {
                            continue;
                        }
                        for t in &self.threads {
                            let muted = crate::unread::is_thread_muted(
                                &self.settings.muted_threads,
                                t,
                                now_ts_react,
                            );
                            if muted || !reactions_notify_on {
                                continue;
                            }
                            let hit = find_reaction_target(&t.messages, ev);
                            let Some(m) = hit else { continue };
                            if !m.is_outgoing {
                                continue;
                            }
                            let reactor = resolve_reactor_name(t, &ev.sender_id);
                            let body = crate::os_notify::reaction_banner_body(
                                &reactor,
                                &ev.emoji,
                                &m.text,
                            );
                            reaction_banners.push((
                                t.id.clone(),
                                t.name.clone(),
                                t.avatar.clone().filter(|u| !u.trim().is_empty()),
                                t.is_group,
                                body,
                            ));
                            break;
                        }
                    }
                    // Per-thread reaction unread counts (in-memory only; summaries persist).
                    // Gate mirrors the banner block + focus/active-thread skip.
                    let active_tid_now = self
                        .threads
                        .get(self.selected_thread_index)
                        .map(|t| t.id.clone())
                        .unwrap_or_default();
                    let is_focused_now =
                        !self.is_parked_in_windows_tray() && self.effective_window_focused(ctx);
                    let my_uid_count = self.user_uin.clone();
                    for ev in &accepted {
                        if ev.r_type < 0 || ev.historical || banner_state.is_done(ev) {
                            continue;
                        }
                        if ev.sender_id.is_empty() || ev.sender_id == my_uid_count {
                            continue;
                        }
                        let mut hit_target: Option<(String, bool, bool)> = None;
                        for t in &self.threads {
                            let Some(m) = find_reaction_target(&t.messages, ev) else {
                                continue;
                            };
                            if !m.is_outgoing {
                                continue;
                            }
                            let tid_val = if !ev.thread_id.is_empty() {
                                ev.thread_id.clone()
                            } else {
                                t.id.clone()
                            };
                            let t_muted = crate::unread::is_thread_muted(
                                &self.settings.muted_threads,
                                t,
                                now_ts_react,
                            );
                            hit_target = Some((tid_val, t.is_group, t_muted));
                            break;
                        }
                        let Some((tid, hit_is_group, hit_thread_muted)) = hit_target else {
                            continue;
                        };
                        let is_muted = hit_thread_muted
                            || crate::unread::active_mute_until(
                                &self.settings.muted_threads,
                                &tid,
                                hit_is_group,
                                now_ts_react,
                            )
                            .is_some();
                        if is_muted {
                            continue;
                        }
                        if tid == active_tid_now && is_focused_now {
                            continue;
                        }
                        *self.reaction_unread_counts.entry(tid).or_insert(0) += 1;
                    }
                    // A peer reaction whose target message is not loaded yet got no banner
                    // decision: keep it pending so a later replay can still banner it.
                    let mut next_state = banner_state.clone();
                    for ev in &accepted {
                        let Some(seq) = crate::reactions::banner_seq(ev) else {
                            continue;
                        };
                        if banner_state.is_done(ev) {
                            continue;
                        }
                        let needs_target = !(ev.r_type < 0
                            || ev.historical
                            || ev.sender_id.is_empty()
                            || ev.sender_id == my_uid);
                        let resolved = !needs_target
                            || self
                                .threads
                                .iter()
                                .any(|t| find_reaction_target(&t.messages, ev).is_some());
                        next_state.record(seq, resolved);
                    }
                    if next_state != banner_state {
                        self.reaction_banner_mark.1 = next_state.clone();
                        let uin = self.user_uin.clone();
                        let generation = crate::reactions::next_banner_save_generation();
                        std::thread::spawn(move || {
                            crate::reactions::save_banner_mark(&uin, &next_state, generation)
                        });
                    }
                    if !reaction_banners.is_empty() && reactions_notify_on {
                        #[cfg(windows)]
                        if self.is_parked_in_windows_tray() {
                            if reactions_sound_on {
                                crate::media::play_notification_chime();
                            }
                            self.notify_windows_tray_with_body(tr(
                                en,
                                "Bạn có lượt bày tỏ cảm xúc mới",
                                "You have a new reaction",
                            ));
                            continue;
                        }
                        let masked_reactions: Vec<(String, String, Option<String>, bool, String)> =
                            reaction_banners
                                .into_iter()
                                .map(|(tid, title, avt, is_grp, body)| {
                                    let (m_title, m_body, m_avt) =
                                        self.mask_notification_payload(&title, &body, avt, 1);
                                    (tid, m_title, m_avt, is_grp, m_body)
                                })
                                .collect();
                        match self.settings.tray_bubble_mode {
                            TrayBubbleMode::Off => {}
                            TrayBubbleMode::Simple => {
                                let simple_body =
                                    format_simple_tray_notification_i18n(masked_reactions.len(), en);
                                #[cfg(target_os = "windows")]
                                if let Some((tid, _, _, is_grp, _)) = masked_reactions.last() {
                                    self.incoming_popup = Some(IncomingPopupState::new(
                                        tid.clone(),
                                        "ctdozlite".to_string(),
                                        simple_body.clone(),
                                        None,
                                        *is_grp,
                                        masked_reactions.len(),
                                    ));
                                    ctx.request_repaint();
                                }
                                #[cfg(not(target_os = "windows"))]
                                crate::os_notify::notify("ctdozlite", &simple_body);
                            }
                            TrayBubbleMode::Full => {
                                #[cfg(target_os = "windows")]
                                if let Some((tid, title, avt, is_grp, body)) =
                                    masked_reactions.last().cloned()
                                {
                                    self.incoming_popup = Some(IncomingPopupState::new(
                                        tid, title, body, avt, is_grp, 1,
                                    ));
                                    ctx.request_repaint();
                                }
                                #[cfg(not(target_os = "windows"))]
                                for (title, body) in reaction_os_notify_payloads(
                                    self.should_mask_notifications(),
                                    &masked_reactions,
                                ) {
                                    crate::os_notify::notify(&title, &body);
                                }
                            }
                        }
                        if reactions_sound_on {
                            #[cfg(target_os = "windows")]
                            crate::media::play_notification_chime();
                            #[cfg(not(target_os = "windows"))]
                            crate::os_notify::play_notification_sound();
                        }
                    }
                }
                GuiEvent::MessageDeleted {
                    thread_id,
                    msg_id,
                    ts,
                } => {
                    if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
                        t.messages.retain(|m| {
                            !((!msg_id.is_empty() && m.id == msg_id)
                                || (msg_id.is_empty() && m.ts == ts))
                        });
                        if let Some(last) = t.messages.last() {
                            t.preview = last.text.clone();
                        }
                        self.persist_threads_async();
                    }
                    self.status_msg = tr(
                        en,
                        "Đã xóa tin nhắn ở phía bạn",
                        "Message deleted for you",
                    )
                    .into();
                }
                GuiEvent::MessageRecalled {
                    thread_id,
                    msg_id,
                    ts,
                } => {
                    let mut recalled_outgoing = false;
                    if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
                        if let Some(m) = t.messages.iter_mut().find(|m| {
                            (!msg_id.is_empty() && m.id == msg_id)
                                || (msg_id.is_empty() && m.ts == ts)
                        }) {
                            if m.is_outgoing {
                                recalled_outgoing = true;
                                m.text = "[Tin nhắn đã thu hồi]".into();
                                m.link_url = None;
                                m.link_thumb = None;
                                m.photo_original_url = None;
                                m.link_title = None;
                                m.link_desc = None;
                                m.link_src = None;
                                m.sticker_id = None;
                                m.sticker_cate_id = None;
                                m.sticker_type = None;
                                m.oa_card = None;
                                m.media_group = None;
                                m.kind = crate::message_model::MessageKind::Text;
                            } else if !m.text.starts_with("[Đã thu hồi]") {
                                if m.text.trim().is_empty() {
                                    m.text = "[Tin nhắn đã thu hồi]".into();
                                } else {
                                    m.text = format!("[Đã thu hồi] {}", m.text);
                                }
                            }
                        }
                        if let Some(last) = t.messages.last() {
                            t.preview = if last.text.trim() == "[Tin nhắn đã thu hồi]" {
                                "Tin nhắn đã được thu hồi".into()
                            } else {
                                last.text.clone()
                            };
                        }
                        self.persist_threads_async();
                    }
                    if recalled_outgoing {
                        if !self.user_uin.is_empty() {
                            if let Some(wtx) = WORKER_TX.get() {
                                let _ = wtx.send(WorkerCmd::MarkOutgoingRecalled {
                                    uin: self.user_uin.clone(),
                                    thread_id: thread_id.clone(),
                                    msg_id: msg_id.clone(),
                                    ts,
                                });
                            }
                        }
                        let msg = tr(
                            en,
                            "Đã thu hồi tin nhắn với mọi người",
                            "Message recalled for everyone",
                        );
                        self.status_msg = msg.into();
                        self.show_toast(msg);
                    } else {
                        self.status_msg = tr(
                            en,
                            "Có tin nhắn vừa bị thu hồi (đã lưu lại)",
                            "A message was recalled (preserved locally)",
                        )
                        .into();
                    }
                }
                GuiEvent::MessageEdited {
                    account_uin,
                    thread_id,
                    old_msg_id,
                    old_text,
                    new_text,
                    new_msg_id,
                    new_ts,
                    op_id,
                    draft_revision: _,
                } => {
                    if !account_uin.is_empty() && account_uin != self.user_uin {
                        return;
                    }
                    let old_retry_cid = self.pending_retry_cids.remove(&op_id);
                    if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
                        if let Some(ref old_cid) = old_retry_cid {
                            t.messages.retain(|m| {
                                !(m.is_outgoing
                                    && m.client_message_id == *old_cid
                                    && m.id != old_msg_id)
                            });
                        }
                        if let Some(m) = t.messages.iter_mut().find(|m| {
                            (!old_msg_id.is_empty() && m.id == old_msg_id)
                                || (old_msg_id.is_empty() && m.ts == new_ts)
                        }) {
                            m.text = new_text.clone();
                            m.edited = true;
                            m.id = new_msg_id.clone();
                            m.ts = new_ts;
                            m.delivery = crate::message_model::DeliveryState::ServerAccepted;
                        }
                        if let Some(last) = t.messages.last() {
                            t.preview = last.text.clone();
                        }
                        self.persist_threads_async();
                    }
                    if !self.user_uin.is_empty() {
                        if let Some(wtx) = WORKER_TX.get() {
                            let _ = wtx.send(WorkerCmd::SaveMessageEdit {
                                uin: self.user_uin.clone(),
                                old_msg_id,
                                thread_id,
                                old_text,
                                edited_at: new_ts,
                            });
                        }
                    }
                    self.status_msg = if en {
                        format!("Message edited at {}", crate::ui::clock())
                    } else {
                        format!("Đã sửa tin nhắn lúc {}", crate::ui::clock())
                    };
                }
                GuiEvent::VanishSettingChanged {
                    thread_id,
                    duration_sec,
                    started_at_sec,
                } => {
                    if duration_sec > 0 {
                        self.vanish_user_disabled.remove(&thread_id);
                    } else {
                        self.vanish_user_disabled.insert(thread_id.clone());
                    }
                    if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
                        if duration_sec > 0 {
                            t.vanish = Some(crate::chat::VanishSetting {
                                duration_sec,
                                started_at_sec,
                            });
                        } else {
                            t.vanish = None;
                        }
                    }
                    if let Ok(mut watch) = VANISH_THREADS.lock() {
                        watch.retain(|id| *id != thread_id);
                        if duration_sec > 0 {
                            watch.push(thread_id);
                        }
                    }
                    if duration_sec > 0 {
                        self.status_msg = tr(
                            en,
                            "⏳ Đã bật tin nhắn tự xoá cho hội thoại này",
                            "⏳ Disappearing messages enabled for this chat",
                        )
                        .into();
                    } else {
                        self.status_msg = tr(
                            en,
                            "Đã tắt tin nhắn tự xoá",
                            "Disappearing messages turned off",
                        )
                        .into();
                    }
                }
                GuiEvent::VanishExpired {
                    thread_id,
                    expired_ids,
                } => {
                    if !expired_ids.is_empty() {
                        if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
                            let mut flipped = false;
                            for m in t.messages.iter_mut() {
                                if expired_ids.contains(&m.id) {
                                    // `apply_vanish_expiry` clears link/sticker metadata
                                    // so `StoredMessage::from` yields empty raw_json +
                                    // tombstone text; `upsert_message` then overwrites
                                    // the SQLite row (non-empty tombstone marker) instead
                                    // of skipping it — the sweep ignores tombstones and
                                    // restart never restores original content (#1908).
                                    flipped |= crate::chat::apply_vanish_expiry(m);
                                }
                            }
                            if flipped {
                                if let Some(last) = t.messages.last() {
                                    t.preview = last.text.clone();
                                }
                                self.persist_threads_async();
                            }
                        }
                    }
                }
                GuiEvent::ForwardFinished { target_name, error } => match error {
                    None => {
                        let msg = if en {
                            format!("Forwarded to {target_name}")
                        } else {
                            format!("Đã chuyển tiếp tới {target_name}")
                        };
                        self.show_toast(msg.clone());
                        self.status_msg = msg;
                    }
                    Some(err) => {
                        let msg = if en {
                            format!("Failed to forward to {target_name}: {err}")
                        } else {
                            format!("Chuyển tiếp tới {target_name} thất bại: {err}")
                        };
                        self.show_toast(msg);
                        self.status_msg = if en {
                            format!("Forward failed: {err}")
                        } else {
                            format!("Chuyển tiếp thất bại: {err}")
                        };
                    }
                },
                GuiEvent::ScreenshotCaptured {
                    account_uin,
                    thread_id,
                    op_id,
                    path,
                    width,
                    height,
                    image,
                } => {
                    self.queue_decoded_image_for(ctx, &account_uin, &thread_id, op_id, path, width, height, image);
                    self.status_msg = if en {
                        format!("Screenshot captured ({width}×{height} px)")
                    } else {
                        format!("Đã chụp ảnh màn hình ({width}×{height} px)")
                    };
                }
                GuiEvent::AttachmentsPrepared {
                    account_uin,
                    thread_id,
                    op_id,
                    batch,
                } => {
                    self.queue_attachments_for(
                        ctx,
                        &account_uin,
                        &thread_id,
                        op_id,
                        batch.items,
                        batch.truncated,
                    );
                }
                GuiEvent::DraftsAndRemindersLoaded {
                    account_uin,
                    drafts,
                    reminders,
                } => {
                    if account_uin != self.user_uin {
                        return;
                    }
                    self.reminder_items = reminders;
                    self.compose.hydrate_persisted_drafts(&account_uin, drafts);
                    self.draft_threads = self.compose.draft_thread_ids(&account_uin);
                    for tid in self.draft_threads.clone() {
                        let key = self.compose_key_for(&tid);
                        if let Some(t) = self.compose.draft_text(&key) {
                            self.draft_map.insert(tid.clone(), t.to_string());
                        }
                        if let Some(r) = self.compose.draft_reply_id(&key) {
                            self.draft_reply_map.insert(tid.clone(), r.to_string());
                        }
                    }
                    let active_tid = self
                        .threads
                        .get(self.selected_thread_index)
                        .map(|t| t.id.clone())
                        .unwrap_or_default();
                    if !active_tid.is_empty()
                        && self.input_message.is_empty()
                        && self.replying_to.is_none()
                        && self.editing_message.is_none()
                    {
                        self.load_draft_for(&active_tid);
                    }
                }
                GuiEvent::MessageEditsLoaded {
                    account_uin,
                    msg_id,
                    records,
                } => {
                    if account_uin == self.user_uin {
                        bounded_cache_insert(
                            &mut self.edit_history_cache,
                            msg_id,
                            records,
                            MAX_EDIT_HISTORY_CACHE,
                        );
                    }
                }
                GuiEvent::GroupWatchUpdated {
                    account_uin,
                    thread_id,
                    keywords,
                    clear_input,
                    error,
                } => {
                    if account_uin == self.user_uin {
                        self.group_watch_cache.insert(thread_id.clone(), keywords);
                        if clear_input {
                            self.group_watch_inputs.remove(&thread_id);
                        }
                        if let Some(err) = error {
                            self.show_toast(err);
                        }
                    }
                }
                GuiEvent::TypingEventsReceived(evs) => {
                    for ev in evs {
                        if ev.is_typing {
                            let name = if let Some(t) =
                                self.threads.iter().find(|t| t.id == ev.thread_id)
                            {
                                if t.is_group {
                                    self.group_members_map
                                        .get(&t.id)
                                        .and_then(|members| members.iter().find(|m| m.id == ev.uid))
                                        .map(|m| m.name.clone())
                                        .unwrap_or_else(|| {
                                            if ev.uid.is_empty() {
                                                tr(en, "Thành viên", "Member").to_string()
                                            } else if en {
                                                format!("User {}", ev.uid)
                                            } else {
                                                format!("Người dùng {}", ev.uid)
                                            }
                                        })
                                } else {
                                    t.name.clone()
                                }
                            } else {
                                tr(en, "Đối phương", "Contact").to_string()
                            };
                            self.typing_map.insert(
                                ev.thread_id,
                                (
                                    name,
                                    std::time::Instant::now() + std::time::Duration::from_secs(6),
                                ),
                            );
                        } else {
                            self.typing_map.remove(&ev.thread_id);
                        }
                    }
                    ctx.request_repaint();
                }
                GuiEvent::SeenEventsReceived(evs) => {
                    for ev in evs {
                        if let Some(t) = self.threads.iter_mut().find(|t| t.id == ev.thread_id) {
                            for m in t.messages.iter_mut().filter(|m| m.is_outgoing) {
                                if ev.seen_ts == 0 || m.ts <= ev.seen_ts * 1000 + 5000 {
                                    m.delivery = crate::message_model::DeliveryState::Read;
                                }
                            }
                        }
                    }
                    ctx.request_repaint();
                }
                GuiEvent::StickerImageReady { key, image } => {
                    self.failed_stickers.remove(&key);
                    if is_call_texture_key(&key) {
                        self.upload_decoded_texture(ctx, key, image);
                    } else {
                        push_pending_texture_upload(&mut self.pending_texture_uploads, key, image);
                    }
                }
                GuiEvent::StickerImageFailed { key, permanent } => {
                    if handle_sticker_fetch_failure_ex(
                        &mut self.loading_stickers,
                        &mut self.failed_stickers,
                        &key,
                        std::time::Instant::now(),
                        permanent,
                    ) {
                        remove_cached_texture(
                            &mut self.sticker_textures,
                            &mut self.texture_lru,
                            &mut self.last_frame_textures,
                            &key,
                        );
                        ctx.request_repaint();
                    }
                }
                GuiEvent::ZInstantCardLoaded { msg_id, card } => {
                    let key = format!("zinst_{msg_id}");
                    self.loading_stickers.remove(&key);
                    self.failed_stickers.remove(&key);
                    for thread in &mut self.threads {
                        for m in &mut thread.messages {
                            if m.id == msg_id {
                                m.oa_card = Some(card.clone());
                            }
                        }
                    }
                    ctx.request_repaint();
                }
                GuiEvent::StickerStoreLoaded(packs) => {
                    self.sticker_store_loading = false;
                    self.sticker_store_attempted = true;
                    let count = packs.len();
                    self.sticker_store_packs = packs;
                    if count > 0 {
                        self.status_msg = if en {
                            format!("Loaded Zalo Sticker Store ({count} packs)")
                        } else {
                            format!("Đã tải Kho Nhãn Dán Zalo ({count} bộ nhãn)")
                        };
                    } else {
                        self.status_msg = tr(
                            en,
                            "Chưa tải được Kho Nhãn Dán Zalo (thử bấm Tải lại kho)",
                            "Could not load Zalo Sticker Store (try Reload store)",
                        )
                        .into();
                    }
                }
                GuiEvent::StickerPackItemsLoaded {
                    cate_id,
                    name,
                    items,
                } => {
                    self.loading_sticker_packs.remove(&cate_id);
                    let count = items.len();
                    if items.is_empty() {
                        self.failed_sticker_packs.insert(cate_id);
                        self.status_msg = if en {
                            format!("Could not load sticker pack \"{name}\"")
                        } else {
                            format!("Chưa tải được bộ nhãn \"{name}\"")
                        };
                    } else {
                        self.failed_sticker_packs.remove(&cate_id);
                        if !self
                            .pinned_sticker_packs
                            .iter()
                            .any(|(id, _)| *id == cate_id)
                        {
                            self.pinned_sticker_packs.insert(0, (cate_id, name.clone()));
                        }
                        self.sticker_pack_items.insert(cate_id, items);
                        self.status_msg = if en {
                            format!("Opened pack \"{name}\" ({count} stickers)")
                        } else {
                            format!("Đã mở bộ nhãn \"{name}\" ({count} nhãn dán)")
                        };
                    }
                }
                GuiEvent::StickerSearchResults {
                    request_id,
                    keyword,
                    result,
                } => {
                    if !self.sticker_search_gate.accept(request_id) {
                        continue;
                    }
                    self.sticker_search_loading = false;
                    match result {
                        Ok(items) => {
                            let count = items.len();
                            self.sticker_search_error = None;
                            self.sticker_search_results = items;
                            self.status_msg = if en {
                                format!("Found {count} stickers for \"{keyword}\"")
                            } else {
                                format!("Tìm thấy {count} nhãn dán cho từ khóa \"{keyword}\"")
                            };
                        }
                        Err(err) => {
                            self.sticker_search_results.clear();
                            self.sticker_search_error = Some(err.clone());
                            self.status_msg = if en {
                                format!("Sticker search failed for \"{keyword}\": {err}")
                            } else {
                                format!("Không tìm được nhãn dán cho \"{keyword}\": {err}")
                            };
                        }
                    }
                }
                GuiEvent::StickerSuggestKeywordsLoaded(kws) => {
                    for k in kws {
                        self.sticker_suggest_keywords.insert(k);
                    }
                }
                GuiEvent::ComposerStickerSuggestions { keyword, items } => {
                    self.composer_sticker_loading.remove(&keyword);
                    self.composer_sticker_cache.insert(keyword, items);
                }
                GuiEvent::LinkPreviewReady(meta) => {
                    self.loading_link_previews.remove(&meta.url);
                    if !meta.thumb.is_empty() {
                        let key = thumb_cache_key(&meta.thumb);
                        self.request_sticker_image(key, meta.thumb.clone());
                    }
                    let mut updated_any = false;
                    for t in &mut self.threads {
                        for m in &mut t.messages {
                            let matches_url = m.link_url.as_deref() == Some(meta.url.as_str())
                                || crate::chat::extract_first_url(&m.text).as_deref()
                                    == Some(meta.url.as_str());
                            if matches_url {
                                if m.link_url.is_none() {
                                    m.link_url = Some(meta.url.clone());
                                    updated_any = true;
                                }
                                if (m.link_title.is_none()
                                    || m.link_title.as_deref() == Some(meta.url.as_str()))
                                    && !meta.title.is_empty()
                                {
                                    m.link_title = Some(meta.title.clone());
                                    updated_any = true;
                                }
                                if m.link_desc.is_none() && !meta.desc.is_empty() {
                                    m.link_desc = Some(meta.desc.clone());
                                    updated_any = true;
                                }
                                let old_thumb_expired = m
                                    .link_thumb
                                    .as_deref()
                                    .map(|th| {
                                        th.is_empty()
                                            || (th.contains("zpcloud.zdn.vn")
                                                && !self.sticker_textures.contains_key(&thumb_cache_key(th)))
                                    })
                                    .unwrap_or(true);
                                if old_thumb_expired && !meta.thumb.is_empty() {
                                    m.link_thumb = Some(meta.thumb.clone());
                                    updated_any = true;
                                }
                                if m.link_src.is_none() && !meta.src.is_empty() {
                                    m.link_src = Some(meta.src.clone());
                                    updated_any = true;
                                }
                            }
                        }
                    }
                    bounded_cache_insert(
                        &mut self.link_metadata_cache,
                        meta.url.clone(),
                        meta,
                        MAX_LINK_METADATA_CACHE,
                    );
                    if updated_any {
                        self.persist_threads_async();
                    }
                }
                GuiEvent::MessageTranslated {
                    thread_id,
                    msg_id,
                    text,
                    generation,
                } => {
                    let key = crate::chat::translate_request_key(&thread_id, &msg_id);
                    // Bỏ completion cũ (user đã bấm Dịch lại với target khác).
                    if self.translate_generation.get(&key).copied().unwrap_or(0) != generation {
                        return;
                    }
                    self.translate_generation.remove(&key);
                    self.translate_pending.remove(&key);
                    if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
                        if let Some(m) = t
                            .messages
                            .iter_mut()
                            .find(|m| crate::message_navigation::message_matches_reference(m, &msg_id))
                        {
                            // Từ chối kết quả tới sau khi tin đã vanish.
                            if crate::chat::is_vanished_message(m) {
                                return;
                            }
                            m.translation = Some(text);
                        }
                    }
                }
                GuiEvent::GroupMembersLoaded { group_id, members } => {
                    self.fetching_group_members.remove(&group_id);
                    for m in &members {
                        if let Some(ref ava_url) = m.avatar {
                            if ava_url.starts_with("http")
                                && !ava_url.ends_with("/default")
                                && !ava_url.contains("default_avatar")
                                && !ava_url.contains("avatar_default")
                            {
                                let file_or_base =
                                    crate::chat::avatar_file_key(Some(ava_url.as_str()))
                                        .unwrap_or_else(|| {
                                            ava_url.split('?').next().unwrap_or(ava_url).to_string()
                                        });
                                let key = format!("avt_{}", crate::crypto::md5_hex(&file_or_base));
                                self.request_sticker_image(key, ava_url.clone());
                            }
                        }
                    }
                    if let Some(t) = self.threads.iter_mut().find(|th| th.id == group_id) {
                        t.presentation.members = members.clone();
                        t.presentation.member_count = Some(members.len() as u64);
                    }
                    self.group_sender_gen = self.group_sender_gen.wrapping_add(1);
                    bounded_cache_insert(
                        &mut self.group_members_map,
                        group_id,
                        members,
                        MAX_GROUP_MEMBERS_CACHE,
                    );
                }
                GuiEvent::FriendStatusChecked {
                    user_id,
                    status,
                    online,
                    is_oa,
                } => {
                    self.checking_friend_status.remove(&user_id);
                    if is_oa {
                        let mut marked_any = false;
                        for t in &mut self.threads {
                            if t.id == user_id {
                                if t.presentation.is_oa != Some(true) {
                                    t.presentation.is_oa = Some(true);
                                    marked_any = true;
                                }
                            }
                        }
                        self.friend_ids.remove(&user_id);
                        self.friend_status_map.remove(&user_id);
                        if marked_any {
                            self.persist_threads_async();
                        }
                    } else {
                        match status {
                            crate::chat::FriendshipStatus::Friend => {
                                self.friend_ids.insert(user_id.clone());
                            }
                            crate::chat::FriendshipStatus::Stranger
                            | crate::chat::FriendshipStatus::OutgoingPending
                            | crate::chat::FriendshipStatus::IncomingPending => {
                                self.friend_ids.remove(&user_id);
                            }
                            crate::chat::FriendshipStatus::Unknown => {}
                        }
                        self.friend_status_map.insert(user_id.clone(), status);
                        if let Some(onl) = online {
                            bounded_cache_insert(
                                &mut self.user_online_map,
                                user_id.clone(),
                                onl,
                                MAX_USER_ONLINE_CACHE,
                            );
                        }
                        if let Some(ref mut prof) = self.phone_lookup_result {
                            if prof.user_id == user_id {
                                prof.friendship = status;
                            }
                        }
                    }
                    self.thread_list_cache = None;
                }
                GuiEvent::PhoneLookupSuccess { request_id, result } => {
                    if !self.phone_modal_open || !self.phone_lookup_gate.accept(request_id) {
                        continue;
                    }
                    self.phone_lookup_loading = false;
                    self.phone_lookup_error = None;
                    let msg = if self.is_en() {
                        format!("Account found: {}", result.display_name)
                    } else {
                        format!("Đã tìm thấy tài khoản: {}", result.display_name)
                    };
                    self.show_toast(msg);
                    match result.friendship {
                        crate::chat::FriendshipStatus::Friend => {
                            self.friend_ids.insert(result.user_id.clone());
                        }
                        crate::chat::FriendshipStatus::Stranger
                        | crate::chat::FriendshipStatus::OutgoingPending
                        | crate::chat::FriendshipStatus::IncomingPending => {
                            self.friend_ids.remove(&result.user_id);
                        }
                        crate::chat::FriendshipStatus::Unknown => {}
                    }
                    self.friend_status_map
                        .insert(result.user_id.clone(), result.friendship);
                    self.thread_list_cache = None;
                    self.phone_lookup_result = Some(result);
                }
                GuiEvent::PhoneLookupFailed { request_id, error } => {
                    if !self.phone_modal_open || !self.phone_lookup_gate.accept(request_id) {
                        continue;
                    }
                    self.phone_lookup_loading = false;
                    self.phone_lookup_result = None;
                    self.phone_lookup_error = Some(error);
                }
                GuiEvent::SendFailed {
                    account_uin,
                    thread_id,
                    client_message_id,
                    op_id,
                    draft_revision: _,
                    text,
                    error,
                    retry,
                } => {
                    let cid = client_message_id.unwrap_or_else(|| format!("failed_{op_id}"));
                    self.upsert_failed_outgoing_bubble(
                        &account_uin,
                        &thread_id,
                        cid,
                        op_id,
                        &text,
                        &error,
                        retry,
                    );
                    let msg = if en {
                        format!("Failed to send: {error}")
                    } else {
                        format!("Không gửi được: {error}")
                    };
                    self.status_msg = msg.clone();
                    self.show_toast(format!("⚠️ {msg}"));
                }
                GuiEvent::CallParticipantsUpdated {
                    active_uids,
                    pending_uids,
                } => {
                    if let Some(ref mut call) = self.active_call {
                        call.group_active_uids = active_uids;
                        call.group_pending_uids = pending_uids;
                    }
                }
                GuiEvent::CallStateChanged(state) => {
                    if state == "free" {
                        // Keep modal open if there is a rejection reason so the user can read it
                        let has_error = self
                            .active_call
                            .as_ref()
                            .and_then(|c| c.error_reason.as_ref())
                            .is_some();
                        clear_call_video_textures(
                            &mut self.sticker_textures,
                            &mut self.texture_lru,
                            &mut self.last_frame_textures,
                            true,
                        );
                        if !has_error {
                            self.active_call = None;
                        }
                    } else if let Some(ref mut call) = self.active_call {
                        let was_connected =
                            call.state_label == "Đang trong cuộc gọi (Pure-Rust VoIP)";
                        if state == "incall" || state == "connected" {
                            call.is_incoming_ringing = false;
                        }
                        if call.error_reason.is_none() {
                            call.state_label = match state.as_str() {
                                "calling" | "ringing" => "Đang đổ chuông…".into(),
                                "incoming_ringing" => "Cuộc gọi đến đang đổ chuông…".into(),
                                "connecting" => "Đang kết nối luồng âm thanh/video…".into(),
                                "incall" | "connected" => {
                                    "Đang trong cuộc gọi (Pure-Rust VoIP)".into()
                                }
                                _ => format!("Đang kết nối ({state})…"),
                            };
                        }
                        if (state == "incall" || state == "connected")
                            && !was_connected
                            && call.is_video
                            && !call.cam_enabled
                        {
                            if let Some(tx) = WORKER_TX.get() {
                                let _ = tx.send(WorkerCmd::SetCallMediaState {
                                    is_on_mic: !call.mic_muted,
                                    is_on_cam: false,
                                });
                            }
                        }
                    }
                }
                GuiEvent::IncomingCall {
                    call_id: _,
                    caller_id,
                    caller_name,
                    is_video,
                    is_group,
                } => {
                    #[cfg(windows)]
                    self.restore_windows_tray(ctx);
                    let resolved_name = self
                        .threads
                        .iter()
                        .find(|t| t.id == caller_id)
                        .map(|t| t.name.clone())
                        .unwrap_or(caller_name);
                    self.status_msg =
                        incoming_call_status_text(self.app_locked, &resolved_name, is_video, en);
                    let cam_enabled = if is_video && crate::media::is_ffmpeg_available() {
                        let (_, cams, scanning) =
                            crate::media::list_media_devices_nonblocking(false);
                        incoming_initial_cam_enabled(true, true, &cams, scanning)
                    } else {
                        false
                    };
                    self.active_call = Some(ActiveCallOverlay::new(
                        caller_id,
                        resolved_name,
                        is_video,
                        is_group,
                        "Cuộc gọi đến đang đổ chuông…".into(),
                        cam_enabled,
                        true,
                    ));
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                        egui::UserAttentionType::Critical,
                    ));
                }
                GuiEvent::CallRejected { code, reason } => {
                    self.status_msg = if en {
                        format!("⚠️ Call rejected (code {code}): {reason}")
                    } else {
                        format!("⚠️ Từ chối cuộc gọi (mã {code}): {reason}")
                    };
                    if let Some(ref mut call) = self.active_call {
                        call.state_label = "Không thể thực hiện cuộc gọi".into();
                        call.error_code = Some(code);
                        call.error_reason = Some(reason);
                    }
                }
                GuiEvent::StatusUpdate(msg) => {
                    self.status_msg = msg;
                }
                GuiEvent::ScriptToast { message, .. } => {
                    self.show_toast(self.mask_toast_if_locked(
                        tr(en, "Thông báo mới", "New notification"),
                        message,
                    ));
                }
                GuiEvent::GroupLeft { group_id: _, success, error } => {
                    if success {
                        self.show_toast(tr(
                            en,
                            "Đã rời nhóm thành công",
                            "Left the group",
                        ));
                    } else if let Some(err) = error {
                        self.show_toast(if en {
                            format!("Failed to leave group: {err}")
                        } else {
                            format!("Rời nhóm thất bại: {err}")
                        });
                    }
                }
                GuiEvent::ScriptLogsUpdated { .. } => {
                    // Drawer Scripts đọc log trực tiếp từ DB khi render nên chỉ cần repaint.
                    ctx.request_repaint();
                }
                GuiEvent::HistoryReachedStart {
                    thread_id,
                    account_uin,
                } => {
                    if !account_uin.is_empty()
                        && !self.user_uin.is_empty()
                        && account_uin != self.user_uin
                    {
                        continue;
                    }
                    self.history_reached_start.insert(thread_id);
                    self.show_toast(tr(
                        en,
                        "Đã hiển thị toàn bộ lịch sử tin nhắn của cuộc trò chuyện này",
                        "Reached the beginning of this conversation's history",
                    ));
                }
                GuiEvent::HistoryLoadFinished {
                    thread_id,
                    account_uin,
                    completed,
                } => {
                    if !account_uin.is_empty()
                        && !self.user_uin.is_empty()
                        && account_uin != self.user_uin
                    {
                        continue;
                    }
                    self.hydrating_threads.remove(&thread_id);
                    if completed {
                        self.hydrated_threads.insert(thread_id);
                    }
                }
                GuiEvent::HistoryStatusUpdate { text, account_uin } => {
                    if !account_uin.is_empty()
                        && !self.user_uin.is_empty()
                        && account_uin != self.user_uin
                    {
                        continue;
                    }
                    self.status_msg = text;
                }
                GuiEvent::MediaStubHydrationFeedback {
                    account_uin,
                    message,
                } => {
                    if !account_uin.is_empty()
                        && !self.user_uin.is_empty()
                        && account_uin != self.user_uin
                    {
                        continue;
                    }
                    self.status_msg = message.clone();
                    self.show_toast(message);
                }
                GuiEvent::GroupNoteLoaded {
                    thread_id,
                    uin,
                    note,
                    watch,
                    llm_privacy_allowed,
                    error,
                } => {
                    self.group_note_loading.remove(&thread_id);
                    // Stale (đổi acc trước khi worker trả) → bỏ, không đè cache acc mới.
                    if uin != self.user_uin {
                        return;
                    }
                    match note {
                        Some(n) => {
                            // Không đè draft user đang gõ: chỉ nạp khi chưa ai sửa.
                            if !self.group_note_edited_at.contains_key(&thread_id)
                                && !self.group_note_drafts.contains_key(&thread_id)
                            {
                                self.group_note_drafts.insert(thread_id.clone(), n);
                            }
                            self.group_watch_cache.insert(thread_id.clone(), watch);
                            self.group_llm_privacy
                                .insert(thread_id.clone(), llm_privacy_allowed);
                            self.group_note_loaded.insert(thread_id.clone());
                            self.group_note_load_error.remove(&thread_id);
                        }
                        None => {
                            self.group_note_load_error.insert(
                                thread_id.clone(),
                                error.unwrap_or_else(|| {
                                    tr(en, "Không mở được DB", "Could not open database")
                                        .to_string()
                                }),
                            );
                        }
                    }
                }
                GuiEvent::GroupNoteSaved { thread_id, saved_at_label, error } => {
                    match error {
                        None => {
                            self.group_note_saved_label.insert(thread_id.clone(), saved_at_label);
                            // Thành công mới clear pending; fail giữ lại để tick sau retry.
                            self.group_note_edited_at.remove(&thread_id);
                            self.group_note_save_retry_at.remove(&thread_id);
                        }
                        Some(e) => {
                            self.group_note_saved_label.insert(
                                thread_id.clone(),
                                tr(en, "Lưu thất bại, sẽ thử lại", "Save failed, will retry")
                                    .to_string(),
                            );
                            // Giữ group_note_edited_at (pending) + đánh dấu mốc retry.
                            self.group_note_save_retry_at
                                .insert(thread_id.clone(), std::time::Instant::now());
                            let _ = e;
                        }
                    }
                }
                GuiEvent::GroupStatsReady { thread_id, uin, stats } => {
                    self.group_stats_loading.remove(&thread_id);
                    if uin != self.user_uin {
                        return;
                    }
                    self.group_stats_cache
                        .insert(thread_id, (std::time::Instant::now(), stats));
                }
                GuiEvent::RefreshFinished {
                    threads,
                    messages,
                    errors,
                    manual,
                } => {
                    let msg = if errors.is_empty() {
                        if en {
                            format!("✅ Refreshed {threads} conversations ({messages} messages)")
                        } else {
                            format!("✅ Đã làm mới {threads} hội thoại ({messages} tin nhắn)")
                        }
                    } else if en {
                        format!(
                            "⚠️ Refreshed {threads} conversations · {} error(s) (e.g. {})",
                            errors.len(),
                            errors[0]
                        )
                    } else {
                        format!(
                            "⚠️ Làm mới {threads} hội thoại · {} lỗi (vd. {})",
                            errors.len(),
                            errors[0]
                        )
                    };
                    self.status_msg = msg.clone();
                    if manual {
                        self.show_toast(msg);
                    }
                }
                GuiEvent::SavedAccountDeleted {
                    uin,
                    error,
                    accounts,
                    signed_out_active,
                } => {
                    let deleted_name = if self.delete_account_confirm.uin == uin {
                        self.delete_account_confirm.display_name.clone()
                    } else {
                        uin.clone()
                    };
                    self.delete_account_confirm
                        .finish_result(&uin, error.clone());
                    self.account_menu_accounts = accounts;
                    self.has_saved_credentials_cached = self.is_logged_in
                        || !self.account_menu_accounts.is_empty()
                        || crate::account_manager::has_any_saved_credentials();
                    if let Some(err) = error {
                        let msg = if self.is_en() {
                            format!(
                                "⚠️ Failed to delete local account data for {deleted_name}: {err}"
                            )
                        } else {
                            format!(
                                "⚠️ Không thể xóa dữ liệu tài khoản {deleted_name}: {err}"
                            )
                        };
                        self.status_msg = msg.clone();
                        self.show_toast(msg);
                    } else {
                        self.background_unread.remove(&uin);
                        self.compose.clear_account(&uin);
                        if signed_out_active {
                            self.settings_modal_open = false;
                        }
                        let msg = if self.is_en() {
                            format!(
                                "✅ Deleted local saved account data for {deleted_name} on this device"
                            )
                        } else {
                            format!(
                                "✅ Đã xóa dữ liệu tài khoản {deleted_name} trên thiết bị này"
                            )
                        };
                        self.status_msg = msg.clone();
                        self.show_toast(msg);
                    }
                    return;
                }
                GuiEvent::ScheduledListUpdated => {
                    self.request_scheduled_items_sync(true, ScheduledMutation::None);
                }
                GuiEvent::ScheduledItemsSynced {
                    account_uin,
                    items,
                    notify_auto_sent,
                    toast,
                    clear_composer,
                    mutation_succeeded,
                    error,
                    send_now,
                } => {
                    if account_uin != self.user_uin {
                        return;
                    }
                    let prev_cnt = self.scheduled_items.len();
                    self.scheduled_items = items;
                    self.schedule_editor.on_sync_outcome(
                        mutation_succeeded,
                        clear_composer,
                        error.as_deref(),
                    );
                    if let Some(msg) = toast {
                        self.show_toast(msg);
                    }
                    if let Some((to_id, text, is_group)) = send_now {
                        if let Some(tx) = WORKER_TX.get() {
                            let _ = tx.send(WorkerCmd::SendMessage {
                                account_uin: self.user_uin.clone(),
                                to_id,
                                text,
                                mentions: Vec::new(),
                                is_group,
                                op_id: 0,
                                draft_revision: None,
                            });
                        }
                    }
                    if notify_auto_sent && self.scheduled_items.len() < prev_cnt {
                        if self.settings.enable_notifications
                            && self.settings.play_notification_sound
                        {
                            crate::media::play_notification_chime();
                        }
                        self.show_toast(tr(
                            en,
                            "⏰ Đã gửi tự động tin nhắn hẹn giờ / nhắc hẹn",
                            "⏰ Auto-sent scheduled message / reminder",
                        ));
                    }
                }
                GuiEvent::SavedItemsSynced {
                    account_uin,
                    items,
                    due_items,
                } => {
                    if account_uin == self.user_uin {
                        self.saved_items = items;
                        for s in due_items {
                            let when = crate::scheduler::format_schedule_time(s.due_at);
                            let snippet = s.text.chars().take(60).collect::<String>();
                            self.show_toast(if en {
                                format!("⏰ Saved item due ({when}): {snippet}")
                            } else {
                                format!("⏰ Đã lưu tới hạn ({when}): {snippet}")
                            });
                        }
                    }
                }
                GuiEvent::ReminderDue(items) => {
                    if items.is_empty() {
                        return;
                    }
                    if self.settings.enable_notifications && self.settings.play_notification_sound {
                        crate::media::play_notification_chime();
                    }
                    for r in &items {
                        if !self.reminder_due_pending.iter().any(|p| {
                            p.thread_id == r.thread_id && p.msg_id == r.msg_id && p.due_at == r.due_at
                        }) {
                            self.reminder_due_pending.push(r.clone());
                        }
                    }
                    self.refresh_draft_reminder_cache();
                    let first = &items[0];
                    let preview: String = first.text_preview.chars().take(80).collect();
                    let extra = if items.len() > 1 {
                        if en {
                            format!(" (+{} more)", items.len() - 1)
                        } else {
                            format!(" (+{} nhắc khác)", items.len() - 1)
                        }
                    } else {
                        String::new()
                    };
                    let raw_toast = if en {
                        format!("⏰ Reminder: {preview}{extra} — click here to view")
                    } else {
                        format!("⏰ Nhắc tin: {preview}{extra} — bấm vào đây để xem")
                    };
                    self.show_toast(self.mask_toast_if_locked(
                        tr(en, "⏰ Bạn có nhắc hẹn đến hạn", "⏰ You have a due reminder"),
                        raw_toast,
                    ));
                }
                GuiEvent::ReminderListUpdated => {
                    self.refresh_draft_reminder_cache();
                }
                GuiEvent::SyncFinished {
                    added,
                    errors,
                    cancelled,
                } => {
                    self.syncing_history = false;
                    if added > 0 {
                        self.history_reached_start.clear();
                        self.hydrated_threads.clear();
                        self.hydrating_threads.clear();
                    }
                    let mut msg = if !cancelled && added == 0 && errors.is_empty() {
                        let total_have: usize = self
                            .threads
                            .iter()
                            .filter(|t| t.is_group || self.is_thread_cloud(t))
                            .map(|t| t.messages.len())
                            .sum();
                        if en {
                            format!(
                                "Sync complete: already have all {total_have} latest Group/Cloud messages (0 older on server)"
                            )
                        } else {
                            format!(
                                "Đồng bộ xong: đã có đầy đủ {total_have} tin nhắn Nhóm/Cloud mới nhất (0 tin cũ hơn trên máy chủ)"
                            )
                        }
                    } else if en {
                        let head = if cancelled { "Sync stopped" } else { "Sync complete" };
                        format!("{head}: saved {added} older message(s)")
                    } else {
                        let head = if cancelled {
                            "Đã dừng đồng bộ"
                        } else {
                            "Đồng bộ xong"
                        };
                        format!("{head}: lưu thêm {added} tin cũ")
                    };
                    if let Some(first) = errors.first() {
                        if en {
                            msg.push_str(&format!(" · {} error(s) (e.g. {first})", errors.len()));
                        } else {
                            msg.push_str(&format!(" · {} lỗi (vd. {first})", errors.len()));
                        }
                    }
                    self.status_msg = msg.clone();
                    self.show_toast(msg);
                }
                GuiEvent::UpdateCheckFinished { result, silent } => {
                    self.update_checking = false;
                    match result {
                        Ok(info) => {
                            if info.has_update {
                                let msg = if en {
                                    format!(
                                        "🚀 New update v{} available on GitHub (current: v{})",
                                        info.latest_version, info.current_version
                                    )
                                } else {
                                    format!(
                                        "🚀 Có bản cập nhật mới v{} trên GitHub (hiện tại: v{})",
                                        info.latest_version, info.current_version
                                    )
                                };
                                self.update_status = msg.clone();
                                let is_skipped = silent
                                    && !self.settings.skipped_update_version.is_empty()
                                    && self.settings.skipped_update_version == info.latest_version;
                                let already_notified = self.last_notified_update_version.as_deref()
                                    == Some(info.latest_version.as_str());
                                if !is_skipped {
                                    self.show_toast(msg);
                                    if !already_notified || !silent {
                                        self.last_notified_update_version =
                                            Some(info.latest_version.clone());
                                        self.update_modal_open = true;
                                        self.update_banner_dismissed = false;
                                        if self.settings.enable_notifications {
                                            crate::updater::notify_os_new_update(
                                                &info.latest_version,
                                                &info.current_version,
                                                &info.release_title,
                                            );
                                        }
                                    }
                                }
                            } else {
                                self.update_status = if en {
                                    format!("✅ You are on the latest version (v{})", info.current_version)
                                } else {
                                    format!(
                                        "✅ Bạn đang sử dụng phiên bản mới nhất (v{})",
                                        info.current_version
                                    )
                                };
                                if !silent {
                                    self.show_toast(&self.update_status.clone());
                                }
                            }
                            self.update_info = Some(info);
                        }
                        Err(e) => {
                            self.update_status = if en {
                                format!("⚠️ Could not check for updates: {e}")
                            } else {
                                format!("⚠️ Không kiểm tra được cập nhật: {e}")
                            };
                            if !silent {
                                self.show_toast(&self.update_status.clone());
                            }
                        }
                    }
                }
                GuiEvent::UpdateDownloadStatus {
                    downloading,
                    message,
                } => {
                    self.update_downloading = downloading;
                    if !downloading {
                        self.update_progress = None;
                    }
                    self.update_status = message.clone();
                    self.show_toast(message);
                }
                GuiEvent::UpdateDownloadProgress { downloaded, total } => {
                    self.update_downloading = true;
                    self.update_progress = Some((downloaded, total));
                }
                GuiEvent::UpdateAppliedAndRestarting(ver) => {
                    let _ = crate::single_instance::release_active_guard();
                    self.update_downloading = false;
                    self.show_toast(if en {
                        format!("✅ Updated to v{ver} — Restarting…")
                    } else {
                        format!("✅ Đã cập nhật lên v{ver} — Đang khởi động lại…")
                    });
                    self.allow_quit = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                GuiEvent::SocialProfileLoaded(res) => {
                    self.feed_loading_profile = false;
                    match res {
                        Ok(prof) => {
                            self.feed_profile = Some(prof);
                            self.feed_profile_error = None;
                        }
                        Err(e) => {
                            self.feed_profile_error = Some(e);
                        }
                    }
                }
                GuiEvent::SocialAvatarsLoaded(res) => {
                    self.feed_loading_avatars = false;
                    match res {
                        Ok(photos) => {
                            self.feed_avatars = photos;
                            self.feed_avatars_error = None;
                        }
                        Err(e) => {
                            self.feed_avatars_error = Some(e);
                        }
                    }
                }
                GuiEvent::SocialTimelineLoaded(res) => {
                    self.feed_loading_timeline = false;
                    match res {
                        Ok((profiles, items)) => {
                            self.feed_friend_profiles = profiles;
                            self.feed_items = items;
                            self.feed_timeline_error = None;
                        }
                        Err(e) => {
                            self.feed_timeline_error = Some(e);
                        }
                    }
                }
                GuiEvent::MuteSnapshotSynced(mute_map) => {
                    let now_ts = crate::login::unix_now() as i64;
                    apply_mute_snapshot_to_state(
                        &mut self.settings.muted_threads,
                        &mut self.threads,
                        mute_map,
                        now_ts,
                    );
                    self.settings.save();
                    self.persist_threads_async();
                }
                GuiEvent::PinnedSnapshotSynced(pinned_ids) => {
                    for pid in &pinned_ids {
                        let clean = pid
                            .trim_start_matches("group_")
                            .trim_start_matches('g')
                            .trim_start_matches('G')
                            .trim_start_matches('u')
                            .trim_start_matches('U')
                            .trim()
                            .to_string();
                        if !clean.is_empty() && !self.settings.pinned_threads.contains(&clean) {
                            self.settings.pinned_threads.push(clean);
                        }
                    }
                    crate::chat::apply_pinned_threads(&mut self.threads, &pinned_ids);
                    self.settings.save();
                    self.persist_threads_async();
                }
                GuiEvent::MuteEventsReceived(events) => {
                    if apply_mute_events_to_state(
                        &mut self.settings.muted_threads,
                        &mut self.threads,
                        events,
                    ) {
                        self.settings.save();
                        self.persist_threads_async();
                    }
                }
                GuiEvent::PhoneSyncProgress { progress, status } => {
                    let changed = self.phone_sync_status != status;
                    self.phone_sync_progress = progress;
                    self.phone_sync_status = status.clone();
                    self.status_msg = status.clone();
                    if changed
                        && !self.settings_modal_open
                        && (status.starts_with("⚠️")
                            || status.starts_with("🎉")
                            || status.starts_with("📲 Đã gửi yêu cầu")
                            || status.starts_with("📲 Sent sync request")
                            || status.starts_with("📲 Đang chờ bạn bấm")
                            || status.starts_with("📲 Waiting for you to tap")
                            || status.starts_with("📲 Điện thoại đã xác nhận")
                            || status.starts_with("📲 Phone confirmed"))
                    {
                        self.show_toast(status);
                    }
                }
                GuiEvent::PhoneSyncFinished {
                    threads,
                    added,
                    active_threads,
                    cancelled,
                    error,
                    phone_error,
                    phone_confirmed,
                    phone_imported,
                    warnings,
                    manual,
                } => {
                    self.phone_sync_progress = 0.0;
                    if added > 0 || !threads.is_empty() {
                        self.history_reached_start.clear();
                        self.hydrated_threads.clear();
                        self.hydrating_threads.clear();
                    }
                    if !threads.is_empty() {
                        for nt in threads {
                            let is_pinned = nt.presentation.pinned
                                || self.settings.pinned_threads.contains(&nt.id)
                                || crate::chat::is_pinned_in_list(
                                    &nt.id,
                                    nt.is_group,
                                    &self.settings.pinned_threads,
                                );
                            if is_pinned {
                                let clean = nt
                                    .id
                                    .trim_start_matches("group_")
                                    .trim_start_matches('g')
                                    .trim_start_matches('G')
                                    .trim_start_matches('u')
                                    .trim_start_matches('U')
                                    .trim()
                                    .to_string();
                                if !clean.is_empty()
                                    && !self.settings.pinned_threads.contains(&clean)
                                {
                                    self.settings.pinned_threads.push(clean);
                                }
                            }
                            if let Some(existing) = self.threads.iter_mut().find(|t| t.id == nt.id)
                            {
                                crate::chat::merge_thread_into(existing, nt, true);
                                if is_pinned {
                                    existing.presentation.pinned = true;
                                }
                            } else if !nt.id.is_empty() && nt.id != "0" {
                                self.threads.push(nt);
                            }
                        }
                        self.settings.save();
                        self.persist_threads_async();
                    }
                    if manual {
                        let msg = phone_sync_completion_message(
                            added,
                            active_threads,
                            cancelled,
                            error.as_deref(),
                            phone_error.as_deref(),
                            phone_confirmed,
                            phone_imported,
                            &warnings,
                            en,
                        );
                        self.phone_sync_status = msg.clone();
                        self.status_msg = msg.clone();
                        self.show_toast(msg);
                    } else if phone_imported > 0 {
                        let msg = if en {
                            format!("🔄 Auto-synced {phone_imported} message(s) from your phone.")
                        } else {
                            format!("🔄 Đã tự động đồng bộ {phone_imported} tin nhắn từ điện thoại.")
                        };
                        self.phone_sync_status = msg.clone();
                        self.status_msg = msg.clone();
                        self.show_toast(msg);
                    } else if added > 0 {
                        let msg = if en {
                            format!("🔄 Auto-updated {added} new message(s) ({active_threads} chats).")
                        } else {
                            format!("🔄 Đã tự cập nhật {added} tin nhắn mới ({active_threads} hội thoại).")
                        };
                        self.status_msg = msg;
                    } else if let Some(err) = error.as_deref() {
                        self.status_msg = if en {
                            format!("⚠️ Auto-sync error: {err}")
                        } else {
                            format!("⚠️ Lỗi tự đồng bộ: {err}")
                        };
                    } else {
                        self.status_msg = if en {
                            format!("Online · Updated {}", crate::ui::clock())
                        } else {
                            format!("Trực tuyến · Cập nhật {}", crate::ui::clock())
                        };
                    }
                }
                GuiEvent::MessagePinResult {
                    thread_id,
                    msg_id,
                    pin,
                    topic_id,
                    error,
                } => {
                    if let Some(err) = error {
                        // The server refused the board call: roll the optimistic flip back.
                        if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
                            if let Some(m) = t.messages.iter_mut().find(|m| m.id == msg_id) {
                                m.is_pinned = !pin;
                                if !pin {
                                    m.board_topic_id.clear();
                                }
                            }
                        }
                        let msg = if en {
                            format!("⚠️ Could not pin message: {err}")
                        } else {
                            format!("⚠️ Không ghim được tin nhắn: {err}")
                        };
                        self.status_msg = msg.clone();
                        self.show_toast(msg);
                    } else if !topic_id.is_empty() {
                        if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
                            if let Some(m) = t.messages.iter_mut().find(|m| m.id == msg_id) {
                                m.board_topic_id = topic_id;
                            }
                        }
                        self.persist_threads_async();
                    }
                }
                GuiEvent::PollDetailLoaded { poll_id, result } => {
                    prune_cache_map(&mut self.polls, &poll_id, MAX_POLLS_CACHE);
                    let st = self.polls.entry(poll_id).or_default();
                    st.loading = false;
                    match result {
                        Ok(detail) => {
                            st.detail = Some(detail);
                            st.error = None;
                        }
                        // A failed refresh keeps the last good detail on screen.
                        Err(e) if st.detail.is_none() => st.error = Some(e),
                        Err(_) => {}
                    }
                }
                GuiEvent::PollVoted { poll_id, result } => {
                    prune_cache_map(&mut self.polls, &poll_id, MAX_POLLS_CACHE);
                    let st = self.polls.entry(poll_id).or_default();
                    st.voting = false;
                    let toast = match result {
                        Ok(options) => {
                            st.draft = None;
                            if let Some(d) = st.detail.as_mut() {
                                d.apply_vote_reply(options);
                            }
                            // The worker re-reads the poll right after a vote.
                            st.loading = true;
                            tr(en, "Đã lưu bình chọn", "Vote saved").to_string()
                        }
                        Err(e) => {
                            if en {
                                format!("Error submitting vote: {e}")
                            } else {
                                format!("Có lỗi xảy ra trong quá trình bình chọn: {e}")
                            }
                        }
                    };
                    self.show_toast(toast);
                }
                GuiEvent::BoardPinsUpdated {
                    thread_id,
                    topics,
                    error,
                } => {
                    if let Some(_err) = error {
                        // Board read-back is parked (the list API rejects every shape we can build),
                        // so stay completely silent: a toast on each thread switch is unacceptable.
                    } else {
                        // The server is authoritative: match each topic back to its bubble and drop
                        // stale local pin flags inside this thread.
                        let pinned_ids: Vec<String> =
                            topics.iter().map(|t| t.id.clone()).collect();
                        if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
                            let mut changed = false;
                            for m in t.messages.iter_mut() {
                                let mut found: Option<&crate::chat::BoardTopic> = None;
                                for topic in &topics {
                                    if topic.msg_ids.iter().any(|id| {
                                        id == &m.id
                                            || (!m.client_message_id.is_empty()
                                                && id == &m.client_message_id)
                                    }) {
                                        found = Some(topic);
                                        break;
                                    }
                                }
                                match found {
                                    Some(topic) => {
                                        if !m.is_pinned || m.board_topic_id != topic.id {
                                            m.is_pinned = true;
                                            m.board_topic_id = topic.id.clone();
                                            changed = true;
                                        }
                                    }
                                    None => {
                                        if m.is_pinned && !pinned_ids.contains(&m.board_topic_id) {
                                            m.is_pinned = false;
                                            m.board_topic_id.clear();
                                            changed = true;
                                        }
                                    }
                                }
                            }
                            if changed {
                                self.persist_threads_async();
                            }
                        }
                    }
                }
                GuiEvent::ProxyUpdated(res) => match res {
                    Ok(Some(url)) => {
                        let redacted = crate::session::redact_proxy_url(&url);
                        self.settings.proxy_url = url;
                        self.settings.save();
                        let msg = if en {
                            format!("🌐 Proxy applied: {redacted}")
                        } else {
                            format!("🌐 Đã áp dụng Proxy: {redacted}")
                        };
                        self.status_msg = msg.clone();
                        self.show_toast(msg);
                    }
                    Ok(None) => {
                        self.settings.proxy_url.clear();
                        self.settings.save();
                        let msg = tr(
                            en,
                            "🌐 Đã tắt Proxy (kết nối trực tiếp)",
                            "🌐 Proxy disabled (direct connection)",
                        )
                        .to_string();
                        self.status_msg = msg.clone();
                        self.show_toast(msg);
                    }
                    Err(e) => {
                        let msg = if en {
                            format!("⚠️ Proxy configuration error: {e}")
                        } else {
                            format!("⚠️ Lỗi cấu hình Proxy: {e}")
                        };
                        self.status_msg = msg.clone();
                        self.show_toast(msg);
                    }
                },
                GuiEvent::FileDownloaded {
                    msg_id,
                    open_after,
                    res,
                } => match res {
                    Ok((fname, path)) => {
                        if !msg_id.is_empty() {
                            let mut updated = false;
                            for t in &mut self.threads {
                                for m in &mut t.messages {
                                    if m.id == msg_id {
                                        m.local_path = Some(path.clone());
                                        updated = true;
                                    }
                                }
                            }
                            if updated {
                                self.persist_threads_async();
                            }
                        }
                        messages::invalidate_local_attachment_cache();
                        if open_after {
                            match open_local_media_file(std::path::Path::new(&path)) {
                                Ok(()) => {
                                    self.status_msg = if en {
                                        format!("Opened \"{fname}\"")
                                    } else {
                                        format!("Đã mở \"{fname}\"")
                                    };
                                }
                                Err(e) => {
                                    self.show_toast_with_reveal(
                                        if en {
                                            format!("⚠️ {e} — Downloaded to {path}")
                                        } else {
                                            format!("⚠️ {e} — Đã tải về tại {path}")
                                        },
                                        path,
                                    );
                                }
                            }
                        } else {
                            self.show_toast_with_reveal(
                                if en {
                                    format!("✅ Saved file \"{fname}\" to {path}")
                                } else {
                                    format!("✅ Đã lưu tập tin \"{fname}\" tại {path}")
                                },
                                path,
                            );
                        }
                    }
                    Err(e) => {
                        let msg = if en {
                            format!("⚠️ Failed to save file: {e}")
                        } else {
                            format!("⚠️ Lỗi lưu tập tin: {e}")
                        };
                        self.status_msg = msg.clone();
                        self.show_toast(msg);
                    }
                },
                GuiEvent::MediaSaved { url, result } => {
                    self.saving_media.remove(&url);
                    messages::invalidate_local_attachment_cache();
                    // No file-manager pop-up here: Downloads is usually large and slow to open,
                    // and the user stays in the chat; the toast carries the path instead.
                    match result {
                        Ok((fname, path)) => self.show_toast_with_reveal(
                            if en {
                                format!("✅ Saved \"{fname}\" to Downloads")
                            } else {
                                format!("✅ Đã lưu \"{fname}\" vào thư mục Downloads")
                            },
                            path,
                        ),
                        Err(e) => self.show_toast(if en {
                            format!("⚠️ Download failed: {e}")
                        } else {
                            format!("⚠️ Lỗi tải về: {e}")
                        }),
                    }
                }
                GuiEvent::DocPreviewReady { msg_id, text } => {
                    self.doc_preview_loading.remove(&msg_id);
                    self.doc_preview_errors.remove(&msg_id);
                    if self.doc_previews.len() >= 64 && !self.doc_previews.contains_key(&msg_id) {
                        let open_id = self.doc_viewer.as_ref().map(|(id, _, _)| id.as_str());
                        evict_one_doc_cache_entry(&mut self.doc_previews, &msg_id, open_id);
                    }
                    self.doc_previews.insert(msg_id, text);
                }
                GuiEvent::DocPreviewFailed { msg_id, err } => {
                    self.doc_preview_loading.remove(&msg_id);
                    if self.doc_preview_errors.len() >= 64
                        && !self.doc_preview_errors.contains_key(&msg_id)
                    {
                        let open_id = self.doc_viewer.as_ref().map(|(id, _, _)| id.as_str());
                        evict_one_doc_cache_entry(&mut self.doc_preview_errors, &msg_id, open_id);
                    }
                    self.doc_preview_errors.insert(msg_id, err);
                }
                GuiEvent::GroupSummaryReady { message } => {
                    self.show_toast(message);
                }
                GuiEvent::ThreadScriptsLoaded {
                    thread_id,
                    scripts,
                    logs,
                } => {
                    self.script_loading_threads.remove(&thread_id);
                    self.script_list_cache.insert(thread_id.clone(), scripts);
                    bounded_cache_insert(
                        &mut self.script_logs_cache,
                        thread_id,
                        logs,
                        MAX_SCRIPT_LOGS_CACHE,
                    );
                }
                GuiEvent::ThreadScriptSaved {
                    thread_id,
                    close_editor,
                    ok,
                    toast,
                    logs,
                } => {
                    self.script_loading_threads.remove(&thread_id);
                    self.script_list_cache.remove(&thread_id);
                    if let Some(updated_logs) = logs {
                        bounded_cache_insert(
                            &mut self.script_logs_cache,
                            thread_id,
                            updated_logs,
                            MAX_SCRIPT_LOGS_CACHE,
                        );
                    }
                    if ok && close_editor {
                        self.script_tab = 0;
                        self.script_editing_id = None;
                    }
                    if let Some(msg) = toast {
                        self.show_toast(msg);
                    }
                }
                GuiEvent::ThreadScriptRunResult {
                    thread_id,
                    output,
                    outbox,
                    toasts,
                    is_group,
                    logs,
                } => {
                    for o in &outbox {
                        if let Some(wtx) = WORKER_TX.get() {
                            let _ = wtx.send(WorkerCmd::SendMessage {
                                account_uin: self.user_uin.clone(),
                                to_id: o.thread_id.clone(),
                                text: o.text.clone(),
                                mentions: Vec::new(),
                                is_group,
                                op_id: 0,
                                draft_revision: None,
                            });
                        }
                    }
                    for t in toasts {
                        self.show_toast(t);
                    }
                    self.script_output = output;
                    bounded_cache_insert(
                        &mut self.script_logs_cache,
                        thread_id,
                        logs,
                        MAX_SCRIPT_LOGS_CACHE,
                    );
                }
                GuiEvent::SystemWakeDetected { .. } => {
                    if self.app_lock_config.lock_on_sleep {
                        self.try_trigger_lock(ctx);
                    }
                }
                GuiEvent::LockWatchdogTick => {
                    let now_ui = ctx.input(|i| i.time);
                    if !self.app_locked
                        && self.app_lock_config.enabled
                        && crate::app_lock::is_idle_expired(
                            self.app_lock_ui.last_activity_ui_time,
                            now_ui,
                            self.app_lock_config.idle_timeout_secs,
                            is_live_active_call(self.active_call.as_ref()),
                        )
                    {
                        self.try_trigger_lock(ctx);
                    }
                }
                GuiEvent::ForgotLockSignedOut => {
                    self.reset_session_ui_after_logout();
                    self.pending_add_account_uin = None;
                    self.login_in_progress = false;
                    self.account_menu_accounts.clear();
                    self.has_saved_credentials_cached = false;
                    self.active_call = None;
                    self.app_lock_config = crate::app_lock::AppLockConfig::default();
                    self.app_locked = false;
                    let now_ui = ctx.input(|i| i.time);
                    self.app_lock_ui = AppLockUiState {
                        last_activity_ui_time: now_ui,
                        last_frame_ui_time: now_ui,
                        ..Default::default()
                    };
                    worker::set_idle_lock_timeout_secs(0);
                    if let Some(tx) = WORKER_TX.get() {
                        let _ = tx.send(WorkerCmd::RequestQr);
                    }
                }
                GuiEvent::VideoDownloadFinished { url, result } => {
                    let mut toast_msg: Option<String> = None;
                    match result {
                        Ok(path) => {
                            messages::invalidate_local_attachment_cache();
                            let mut should_play = false;
                            if let Some(v) =
                                self.video_player.as_mut().filter(|v| v.url == url)
                            {
                                v.cached_path = Some(path.clone());
                                v.is_downloaded = true;
                                v.is_downloading = false;
                                if v.play_on_download {
                                    v.play_on_download = false;
                                    should_play = true;
                                }
                            }
                            if should_play {
                                match messages::open_local_media_file(&path) {
                                    Ok(()) => {
                                        toast_msg = Some(
                                            tr(en, "🎬 Đang phát video…", "🎬 Playing video…")
                                                .to_string(),
                                        );
                                    }
                                    Err(e) => {
                                        toast_msg = Some(format!("⚠️ {e}"));
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            if let Some(v) =
                                self.video_player.as_mut().filter(|v| v.url == url)
                            {
                                v.is_downloading = false;
                                v.play_on_download = false;
                            }
                            toast_msg = Some(if en {
                                format!("⚠️ Failed to download video: {e}")
                            } else {
                                format!("⚠️ Lỗi tải video: {e}")
                            });
                        }
                    }
                    if let Some(msg) = toast_msg {
                        self.show_toast(msg);
                    }
                }
                GuiEvent::DownloadDirPicked(res) => match res {
                    Ok(Some(dir_path)) => {
                        self.settings.download_dir = dir_path.display().to_string();
                        self.settings.save();
                        self.show_toast(if en {
                            format!("Download folder changed: {}", self.settings.download_dir)
                        } else {
                            format!("Đã đổi thư mục lưu file: {}", self.settings.download_dir)
                        });
                    }
                    Ok(None) => {}
                    Err(e) => self.show_toast(format!("⚠️ {e}")),
                },
                GuiEvent::StorageRootRelocated(res) => match res {
                    Ok(Some(dir_path)) => {
                        self.settings.storage_root = dir_path.display().to_string();
                        self.settings.save();
                        crate::storage_manager::trigger_scan();
                        messages::invalidate_local_attachment_cache();
                        self.show_toast(if en {
                            format!("✅ Moved storage location to: {}", dir_path.display())
                        } else {
                            format!("✅ Đã chuyển vị trí lưu trữ sang: {}", dir_path.display())
                        });
                    }
                    Ok(None) => {}
                    Err(e) => self.show_toast(format!("⚠️ {e}")),
                },
                GuiEvent::HistoryImportFinished { db_path, result } => match result {
                    Ok(Some(rep)) => {
                        crate::store::load_history_into_threads(
                            &db_path,
                            &mut self.threads,
                            crate::store::MessageStore::PRELOAD_MSGS,
                        );
                        self.persist_threads_async();
                        self.group_sender_gen = self.group_sender_gen.wrapping_add(1);
                        self.chat_row_heights = ChatRowHeightCache::default();
                        messages::invalidate_local_attachment_cache();
                        if rep.messages_imported == 0 && rep.encrypted_dbs_skipped > 0 {
                            self.show_toast(if en {
                                format!(
                                    "⚠ Zalo PC data is OS-key encrypted ({} DB skipped). Use \"Sync Groups & Cloud\" to fetch from server.",
                                    rep.encrypted_dbs_skipped
                                )
                            } else {
                                format!(
                                    "⚠ Dữ liệu Zalo PC đang mã hóa theo khóa hệ điều hành ({} DB bỏ qua). Hãy dùng \"Đồng bộ Nhóm & Cloud\" để tải tin từ máy chủ.",
                                    rep.encrypted_dbs_skipped
                                )
                            });
                        } else if !rep.other_account_uins_found.is_empty() && rep.messages_imported == 0 {
                            let others = rep.other_account_uins_found.join(", ");
                            self.show_toast(if en {
                                format!(
                                    "ℹ Folder only contains data for other account(s) ({others}); skipped to avoid mixing."
                                )
                            } else {
                                format!(
                                    "ℹ Thư mục chỉ chứa dữ liệu tài khoản khác ({others}), không trộn vào tài khoản hiện tại."
                                )
                            });
                        } else {
                            self.show_toast(if en {
                                format!(
                                    "✅ Imported {} messages from {} conversations into {db_path}",
                                    rep.messages_imported, rep.threads_imported
                                )
                            } else {
                                format!(
                                    "✅ Đã nhập {} tin nhắn từ {} hội thoại vào {db_path}",
                                    rep.messages_imported, rep.threads_imported
                                )
                            });
                        }
                    }
                    Ok(None) => {}
                    Err(e) => self.show_toast(if en {
                        format!("⚠️ History import failed: {e}")
                    } else {
                        format!("⚠️ Lỗi nhập lịch sử: {e}")
                    }),
                },
                GuiEvent::ZaloPcMigrationFinished { db_path, result } => {
                    self.zalo_pc_migrating = false;
                    self.zalo_pc_detection = None;
                    match result {
                        Ok(rep) => {
                            crate::store::load_history_into_threads(
                                &db_path,
                                &mut self.threads,
                                crate::store::MessageStore::PRELOAD_MSGS,
                            );
                            self.persist_threads_async();
                            crate::storage_manager::trigger_scan();
                            self.group_sender_gen = self.group_sender_gen.wrapping_add(1);
                            self.chat_row_heights = ChatRowHeightCache::default();
                            messages::invalidate_local_attachment_cache();

                            let summary = if let Some(ref err) = rep.history_error {
                                let files = rep.media_files_copied;
                                let wasm_label = if rep.wasm_cached_path.is_some() {
                                    "/WASM"
                                } else {
                                    ""
                                };
                                if en {
                                    format!(
                                        "⚠ Partial migration: {files} files{wasm_label} migrated, but chat history DB failed ({err}) — close Zalo PC and retry."
                                    )
                                } else {
                                    format!(
                                        "⚠ Chuyển dữ liệu một phần: đã chép {files} tệp{wasm_label} nhưng lỗi nhập CSDL tin nhắn ({err}) — hãy thoát hẳn Zalo PC rồi thử lại."
                                    )
                                }
                            } else if rep.import.messages_imported == 0
                                && rep.import.encrypted_dbs_skipped > 0
                            {
                                let wasm_note = if rep.wasm_cached_path.is_some() {
                                    tr(en, " và bộ giải mã WASM", " and WASM decoder")
                                } else {
                                    ""
                                };
                                if en {
                                    format!(
                                        "⚠ Zalo PC chat DB is encrypted ({} DB skipped). Copied {} media file(s){wasm_note}. Click \"Start sync\" above to load history from phone.",
                                        rep.import.encrypted_dbs_skipped,
                                        rep.media_files_copied,
                                    )
                                } else {
                                    format!(
                                        "⚠ DB chat Zalo PC đang mã hóa ({} DB bỏ qua). Đã chuyển {} tệp phương tiện{wasm_note}. Hãy bấm \"Bắt đầu đồng bộ\" ở trên để tải toàn bộ lịch sử từ điện thoại.",
                                        rep.import.encrypted_dbs_skipped,
                                        rep.media_files_copied,
                                    )
                                }
                            } else if rep.import.messages_imported == 0
                                && !rep.import.other_account_uins_found.is_empty()
                            {
                                let others = rep.import.other_account_uins_found.join(", ");
                                let wasm_note = if rep.wasm_cached_path.is_some() {
                                    tr(en, " và lưu WASM cục bộ", " and cached WASM locally")
                                } else {
                                    ""
                                };
                                if en {
                                    format!(
                                        "ℹ Zalo PC data belongs to other account(s) ({others}); skipped to avoid mixing. Copied {} media file(s) ({} duplicates skipped){wasm_note}.",
                                        rep.media_files_copied,
                                        rep.media_files_skipped,
                                    )
                                } else {
                                    format!(
                                        "ℹ Dữ liệu Zalo PC thuộc tài khoản khác ({others}), không trộn vào tài khoản hiện tại. Đã chuyển {} tệp phương tiện ({} trùng bỏ qua){wasm_note}.",
                                        rep.media_files_copied,
                                        rep.media_files_skipped,
                                    )
                                }
                            } else {
                                let wasm_note = if rep.wasm_cached_path.is_some() {
                                    tr(en, " và lưu WASM cục bộ", " and cached WASM locally")
                                } else {
                                    ""
                                };
                                if en {
                                    format!(
                                        "✓ Migrated {} messages ({} conversations), copied {} media file(s) ({} duplicates skipped){wasm_note}.",
                                        rep.import.messages_imported,
                                        rep.import.threads_imported,
                                        rep.media_files_copied,
                                        rep.media_files_skipped,
                                    )
                                } else {
                                    format!(
                                        "✓ Đã chuyển {} tin nhắn ({} hội thoại), chép {} tệp đa phương tiện ({} trùng bỏ qua){wasm_note}.",
                                        rep.import.messages_imported,
                                        rep.import.threads_imported,
                                        rep.media_files_copied,
                                        rep.media_files_skipped,
                                    )
                                }
                            };
                            self.zalo_pc_migrate_status = summary.clone();
                            self.show_toast(summary);
                        }
                        Err(e) => {
                            let err_msg = if en {
                                format!("⚠ Zalo PC migration failed: {e}")
                            } else {
                                format!("⚠ Lỗi di chuyển từ Zalo PC: {e}")
                            };
                            self.zalo_pc_migrate_status = err_msg.clone();
                            self.show_toast(err_msg);
                        }
                    }
                },
                GuiEvent::SidebarMessageHitsReady { uin, query, hits } => {
                    if self.sidebar_db_search_inflight.as_deref() == Some(query.as_str()) {
                        self.sidebar_db_search_inflight = None;
                    }
                    if uin == self.user_uin && self.search_query.trim() == query.as_str() {
                        self.sidebar_db_search_query = query;
                        self.sidebar_db_search_hits = hits;
                        self.thread_list_cache = None;
                    }
                }
                GuiEvent::StatusToast(message) => {
                    let fallback = self.t("Thông báo mới", "New notification").to_string();
                    self.show_toast(self.mask_toast_if_locked(&fallback, message));
                }
                GuiEvent::FriendsLoaded {
                    account_uin,
                    friend_ids,
                } => {
                    if !account_uin.is_empty()
                        && !self.user_uin.is_empty()
                        && account_uin != self.user_uin
                    {
                        continue;
                    }
                    let was_loaded = self.friends_loaded;
                    self.friend_ids = friend_ids.into_iter().collect();
                    self.friends_loaded = true;
                    if !was_loaded
                        && self.thread_filter != ThreadFilter::Strangers
                        && self.thread_filter != ThreadFilter::Oa
                    {
                        let cur_hidden_category =
                            self.threads.get(self.selected_thread_index).is_some_and(|t| {
                                crate::chat::is_oa_thread(t)
                                    || crate::chat::is_stranger_thread(
                                        t,
                                        &self.friend_ids,
                                        true,
                                        &self.user_uin,
                                        &self.friend_status_map,
                                    )
                            });
                        if cur_hidden_category {
                            if let Some((idx, _)) = self
                                .threads
                                .iter()
                                .enumerate()
                                .filter(|(_, t)| {
                                    !self.is_thread_hidden(&t.id, t.presentation.hidden)
                                        && !crate::chat::is_oa_thread(t)
                                        && !crate::chat::is_stranger_thread(
                                            t,
                                            &self.friend_ids,
                                            true,
                                            &self.user_uin,
                                            &self.friend_status_map,
                                        )
                                })
                                .max_by_key(|(_, t)| t.messages.last().map(|m| m.ts).unwrap_or(0))
                            {
                                self.open_conversation_index(idx, Default::default());
                            }
                        }
                    }
                    self.thread_list_cache = None;
                    self.queue_stranger_status_probes(None);
                }
                GuiEvent::GroupLlmPrivacySaved {
                    uin,
                    thread_id,
                    allow,
                    error,
                } => {
                    if uin != self.user_uin {
                        return;
                    }
                    match error {
                        None => {
                            self.group_llm_privacy.insert(thread_id, allow);
                        }
                        Some(e) => {
                            self.show_toast(if en {
                                format!("Failed to save privacy setting: {e}")
                            } else {
                                format!("Lỗi lưu quyền riêng tư: {e}")
                            });
                        }
                    }
                }
            }
        }
    }
}

const MAX_STRANGER_PROBES_PER_BATCH: usize = 6;
const MAX_STRANGER_PROBES_IN_FLIGHT: usize = 12;
const MAX_STRANGER_PROBES_PER_ACCOUNT: usize = 48;

struct StrangerProbeState<'a> {
    friend_ids: &'a HashSet<String>,
    my_uin: &'a str,
    status_map: &'a HashMap<String, crate::chat::FriendshipStatus>,
    checking: &'a HashSet<String>,
    probed: &'a HashSet<String>,
}

/// Select up to `batch_limit` uncached non-friend 1-1 thread IDs to probe via
/// `WorkerCmd::CheckFriendStatus`, skipping groups, My Cloud, confirmed OAs, and friends.
fn select_stranger_probe_ids(
    threads: &[Thread],
    state: &StrangerProbeState<'_>,
    priority_ids: Option<&HashSet<String>>,
    batch_limit: usize,
) -> Vec<String> {
    if batch_limit == 0 {
        return Vec::new();
    }
    let mut candidates: Vec<(bool, i64, &str)> = threads
        .iter()
        .filter(|t| {
            !t.is_group
                && !t.id.is_empty()
                && t.id != "0"
                && t.id != state.my_uin
                && !crate::chat::is_oa_thread(t)
                && !crate::chat::is_cloud_thread(t, "")
                && !state.friend_ids.contains(&t.id)
                && !state.status_map.contains_key(&t.id)
                && !state.checking.contains(&t.id)
                && !state.probed.contains(&t.id)
        })
        .filter_map(|t| {
            let is_priority = priority_ids.is_some_and(|set| set.contains(&t.id));
            if !is_priority && t.messages.is_empty() {
                return None;
            }
            let last_ts = t.messages.last().map(|m| m.ts).unwrap_or(0);
            Some((is_priority, last_ts, t.id.as_str()))
        })
        .collect();
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    candidates
        .into_iter()
        .take(batch_limit)
        .map(|(_, _, id)| id.to_string())
        .collect()
}

/// Format Windows `explorer.exe` `/select,"<path>"` raw argument so commas and spaces work safely.
#[cfg(any(target_os = "windows", test))]
fn format_windows_explorer_select_arg(path: &str) -> Option<String> {
    if path.contains(['"', '\0', '\r', '\n']) {
        return None;
    }
    let mut clean = path.trim().replace('/', "\\");
    while clean.len() > 3 && clean.ends_with('\\') {
        clean.pop();
    }
    if clean.is_empty() {
        return None;
    }
    Some(format!("/select,\"{clean}\""))
}

/// Hiện file trong trình quản lý file của OS (Finder/Explorer/xdg-open cha).
/// Fire-and-forget: lỗi mở bị bỏ qua, không bao giờ panic UI (#102).
fn reveal_in_file_manager(path: &str) {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").args(["-R", path]).spawn();
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        if let Some(arg) = format_windows_explorer_select_arg(path) {
            let _ = std::process::Command::new("explorer")
                .raw_arg(arg)
                .spawn();
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        // Ask the file manager to open the folder with the file selected
        // (`org.freedesktop.FileManager1`, Nautilus/Dolphin/Nemo); fall back to opening the
        // parent folder. Runs on its own thread because `gdbus` is waited on.
        let path = path.to_string();
        let _ = std::thread::Builder::new()
            .name("reveal-file".into())
            .spawn(move || {
                let uri = file_uri(&path);
                let shown = std::process::Command::new("gdbus")
                    .args([
                        "call",
                        "--session",
                        "--dest",
                        "org.freedesktop.FileManager1",
                        "--object-path",
                        "/org/freedesktop/FileManager1",
                        "--method",
                        "org.freedesktop.FileManager1.ShowItems",
                        &format!("['{uri}']"),
                        "",
                    ])
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .is_ok_and(|s| s.success());
                if !shown {
                    let parent = std::path::Path::new(&path)
                        .parent()
                        .map(|p| p.as_os_str().to_owned())
                        .unwrap_or_else(|| ".".into());
                    let _ = std::process::Command::new("xdg-open").arg(parent).spawn();
                }
            });
    }
}

/// `file://` URI for an absolute path, percent-encoding everything outside the RFC 3986
/// unreserved set (and `'`, which would break the GVariant string literal).
#[cfg_attr(any(target_os = "windows", target_os = "macos"), allow(dead_code))]
fn file_uri(path: &str) -> String {
    let mut out = String::from("file://");
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

// Lightweight Background Session Worker (2-thread Tokio pool, off-UI disk I/O)

// Main eframe::App Implementation

impl eframe::App for ZaloGuiApp {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        let scroll_scale = self.settings.normalized_scroll_speed();
        if self.smooth_wheel.process_raw_input(
            raw_input,
            scroll_scale,
            self.settings.animations_enabled,
        ) {
            ctx.request_repaint();
        }
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        crate::i18n::set_english(self.is_en());
        messages::set_ui_frame_time(ctx.input(|i| i.time));
        self.update_frame(ctx, frame);
        if !ctx.will_discard() && !self.is_parked_in_windows_tray() {
            self.color_emoji.paint(ctx);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if !self.allow_quit {
            use std::io::Write;
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open("crash.log")
            {
                let _ = writeln!(
                    f,
                    "[{ts}] UNEXPECTED_EXIT: eframe on_exit called while allow_quit=false"
                );
            }
        }
        #[cfg(windows)]
        {
            win32_frameless::clear_startup_stealth_guard(self.win_hwnd);
            drop(self.windows_tray.take());
        }
        #[cfg(not(windows))]
        self.settings.save();
        if !self.settings.remember_login {
            crate::session::set_remember_login(false);
        }
        std::process::exit(0);
    }
}

impl ZaloGuiApp {
    fn update_frame(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        #[cfg(windows)]
        self.update_windows_close(ctx);
        if !self.is_parked_in_windows_tray() && !self.startup_hide_state.is_active() {
            self.ensure_windows_frameless_subclass(ctx);
            self.process_win_post_notify_action(ctx);
        }

        #[cfg(not(windows))]
        {
            if crate::single_instance::take_show_request() && self.startup_hide_state.is_active() {
                self.startup_hide_state = StartupHideState::Inactive;
            }
            if self.startup_hide_state.advance_first_frame() {
                ctx.request_repaint();
                return;
            }
            if matches!(self.startup_hide_state, StartupHideState::ReadyToPark { .. }) {
                self.startup_hide_state = StartupHideState::Inactive;
                #[cfg(target_os = "macos")]
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                #[cfg(target_os = "linux")]
                {
                    if self.tray.is_some() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                    } else {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                    }
                }
                return;
            }
            let quit_now = ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::Q))
                || self.take_tray_quit_request();
            if quit_now {
                self.allow_quit = true;
            }
            let close_requested = ctx.input(|i| i.viewport().close_requested());
            if close_requested && !self.allow_quit && self.hides_to_tray() {
                self.try_trigger_lock(ctx);
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                #[cfg(target_os = "macos")]
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                #[cfg(not(target_os = "macos"))]
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            } else if quit_now || close_requested {
                self.allow_quit = true;
                if let Some(tx) = WORKER_TX.get() {
                    let _ = tx.send(WorkerCmd::EndCall);
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        #[cfg(target_os = "linux")]
        if let Some(tray) = self.tray.as_mut() {
            tray.set_unread(self.unread_counts.values().sum());
            tray.set_english(self.is_en());
        }
        if !self.app_locked
            && self.app_lock_config.enabled
            && ctx.input(|i| {
                (i.modifiers.ctrl || (cfg!(target_os = "macos") && i.modifiers.command))
                    && !i.modifiers.shift
                    && !i.modifiers.alt
                    && i.key_pressed(Key::L)
            })
        {
            self.try_trigger_lock(ctx);
        }
        if !self.app_locked
            && ctx.input(|i| {
                (i.modifiers.ctrl || i.modifiers.command)
                    && i.modifiers.shift
                    && i.key_pressed(Key::P)
            })
        {
            self.settings_modal_open = true;
            self.settings_tab = SettingsTab::Privacy;
            self.refresh_account_menu_accounts();
        }
        if self.settings.theme_mode == "system" {
            let os_dark = resolve_dark_mode("system", ctx);
            if os_dark != self.dark_mode {
                self.dark_mode = os_dark;
                self.theme_dirty = true;
            }
        }
        let expected_egui_theme = if self.dark_mode {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        };
        if ctx.theme() != expected_egui_theme
            || ctx.style().visuals.dark_mode != self.dark_mode
        {
            self.theme_dirty = true;
        }
        if self.theme_dirty {
            self.refresh_cached_palette();
            self.cached_palette.apply_to_ctx_with_anim(
                ctx,
                self.settings.animations_enabled,
                self.settings.normalized_animation_speed(),
            );
            self.theme_dirty = false;
        }

        let (now_ui, has_user_input) = ctx.input(|i| {
            let active = !i.events.is_empty()
                || i.pointer.any_pressed()
                || i.pointer.any_released()
                || i.pointer.delta() != Vec2::ZERO;
            (i.time, active)
        });
        record_activity_if_input(
            &mut self.app_lock_ui.last_activity_ui_time,
            now_ui,
            has_user_input,
        );

        self.check_events(ctx);
        let parked = self.is_parked_in_windows_tray();
        if !parked {
            self.drain_pending_texture_uploads(ctx);
        }

        let now_wall = crate::login::unix_now();
        let wall_delta = now_wall.saturating_sub(self.app_lock_ui.last_frame_wall_unix);
        let ui_delta = (now_ui - self.app_lock_ui.last_frame_ui_time).max(0.0);
        self.app_lock_ui.last_frame_wall_unix = now_wall;
        self.app_lock_ui.last_frame_ui_time = now_ui;

        if !self.app_locked && self.app_lock_config.enabled {
            let sleep_jumped = self.app_lock_config.lock_on_sleep
                && wall_delta >= crate::app_lock::SLEEP_JUMP_THRESHOLD_SECS
                && (wall_delta as f64 - ui_delta) >= 30.0;
            let idle_expired = crate::app_lock::is_idle_expired(
                self.app_lock_ui.last_activity_ui_time,
                now_ui,
                self.app_lock_config.idle_timeout_secs,
                is_live_active_call(self.active_call.as_ref()),
            );
            if sleep_jumped || idle_expired {
                self.try_trigger_lock(ctx);
            }
        }

        #[cfg(windows)]
        if parked || self.startup_hide_state.is_active() || self.allow_quit {
            return;
        }

        let scr_check = ctx.screen_rect();
        if scr_check.width() < 64.0 || scr_check.height() < 64.0 {
            if self.incoming_popup.is_some() && self.settings.enable_notifications {
                let pal = self.cached_palette.clone();
                self.render_toast_overlay(ctx, &pal);
            }
            return;
        }

        self.ime_just_committed = false;
        ctx.input_mut(|i| {
            let mut ime_commit_in_frame = false;
            let mut ime_space_commit = false;

            #[cfg(target_os = "macos")]
            let space_is_down = {
                #[link(name = "CoreGraphics", kind = "framework")]
                extern "C" {
                    fn CGEventSourceKeyState(state_id: i32, key: u16) -> bool;
                }
                // state_id = 0 (kCGEventSourceStateCombinedSessionState), key = 49 (kVK_Space)
                unsafe { CGEventSourceKeyState(0, 49) }
            };
            #[cfg(not(target_os = "macos"))]
            let space_is_down = false;

            let space_in_events = i.events.iter().any(|e| match e {
                egui::Event::Key {
                    key: Key::Space,
                    pressed: true,
                    ..
                } => true,
                egui::Event::Text(s) if s == " " => true,
                _ => false,
            }) || i.key_down(Key::Space);

            // Check whether Enter, non-space punctuation/navigation, or a mouse click
            // occurred in the same frame so we only auto-append a trailing space when
            // Spacebar triggered the macOS Vietnamese Telex IME commit (#71).
            let enter_pressed = i.events.iter().any(|e| {
                matches!(
                    e,
                    egui::Event::Key {
                        key: Key::Enter,
                        pressed: true,
                        ..
                    }
                )
            });
            let non_space_trigger = i.events.iter().any(|e| match e {
                egui::Event::Text(s) => s != " ",
                egui::Event::Key {
                    key, pressed: true, ..
                } => !matches!(key, Key::Space | Key::Backspace),
                _ => false,
            });
            let mouse_clicked =
                i.pointer.any_pressed() || i.pointer.any_released() || i.pointer.any_click();
            let space_pressed = space_is_down || space_in_events;
            let mut was_composing = self.ime_active;

            for event in &mut i.events {
                match event {
                    egui::Event::Ime(egui::ImeEvent::Enabled) => {
                        self.ime_active = true;
                        was_composing = true;
                    }
                    egui::Event::Ime(egui::ImeEvent::Preedit(text)) => {
                        self.ime_active = !text.is_empty();
                        self.ime_is_cjk = text.chars().any(crate::gui::theme::is_cjk);
                        if !text.is_empty() {
                            was_composing = true;
                        }
                    }
                    egui::Event::Ime(egui::ImeEvent::Commit(ref mut text)) => {
                        let commit_is_cjk = text.chars().any(crate::gui::theme::is_cjk);
                        self.ime_is_cjk = commit_is_cjk;
                        let inferred_macos_space_commit = cfg!(target_os = "macos")
                            && was_composing
                            && !enter_pressed
                            && !non_space_trigger
                            && !mouse_clicked;
                        if (space_pressed || inferred_macos_space_commit)
                            && !text.is_empty()
                            && !commit_is_cjk
                        {
                            if !text.ends_with(' ') {
                                text.push(' ');
                            }
                            ime_space_commit = true;
                        }
                        self.ime_active = false;
                        self.ime_just_committed = true;
                        ime_commit_in_frame = true;
                    }
                    egui::Event::Ime(egui::ImeEvent::Disabled) => {
                        self.ime_active = false;
                        self.ime_is_cjk = false;
                    }
                    _ => {}
                }
            }

            if ime_space_commit {
                // Prevent duplicate space insertion if winit also forwarded a Space event in the same frame.
                i.events.retain(|e| {
                    !matches!(e, egui::Event::Text(s) if s == " ")
                        && !matches!(
                            e,
                            egui::Event::Key {
                                key: Key::Space,
                                pressed: true,
                                ..
                            }
                        )
                });
            }

            if self.ime_is_cjk && (self.ime_active || ime_commit_in_frame) {
                // Suppress Enter key events during CJK IME composition/commit so pressing Enter
                // to accept an IME candidate does not blur TextEdit or send prematurely (#71).
                i.events.retain(|e| {
                    !matches!(
                        e,
                        egui::Event::Key {
                            key: Key::Enter,
                            ..
                        }
                    )
                });
            }
        });

        // No timer repaint: the worker owns the poll timer and every GuiTx send wakes the UI.

        let pal = self.palette();

        self.handle_frameless_resize(ctx);
        self.render_custom_title_bar(ctx, &pal);
        if !self.app_locked && self.dev_mode && self.dev_panel_open {
            egui::TopBottomPanel::bottom("dev_inspector")
                .resizable(true)
                .default_height(250.0)
                .show(ctx, |ui| {
                    let en = self.is_en();
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(tr(
                            en,
                            "Trình kiểm tra Dev & Giao thức",
                            "Dev & Protocol Inspector",
                        ));
                        ui.separator();
                        ui.selectable_value(
                            &mut self.dev_tab,
                            DevTab::Logs,
                            tr(en, "Lưu lượng mạng (Logs)", "Network traffic (Logs)"),
                        );
                        ui.selectable_value(
                            &mut self.dev_tab,
                            DevTab::Scanner,
                            tr(en, "Quét lỗi hệ thống (Scanner)", "Issue scanner"),
                        );
                        ui.selectable_value(
                            &mut self.dev_tab,
                            DevTab::CryptoState,
                            tr(en, "Trạng thái Crypto & Keys", "Crypto & Keys state"),
                        );
                        ui.selectable_value(
                            &mut self.dev_tab,
                            DevTab::FeedPacket,
                            tr(en, "Giao thức Feed (50001)", "Feed Protocol (50001)"),
                        );
                        ui.separator();
                        if ui.button(tr(en, "Làm mới quét", "Refresh scan")).clicked() {
                            self.scanner_findings = logger::scan_logs();
                        }
                        if ui.button(tr(en, "Xóa log", "Clear logs")).clicked() {
                            logger::clear_entries();
                            self.selected_log = None;
                            self.scanner_findings.clear();
                        }
                    });
                    ui.separator();

                    match self.dev_tab {
                        DevTab::Logs => self.render_dev_logs(ui),
                        DevTab::Scanner => self.render_dev_scanner(ui),
                        DevTab::CryptoState => self.render_dev_crypto(ui),
                        DevTab::FeedPacket => self.render_dev_feed_packet(ui, &pal),
                    }
                });
        }

        if self.app_locked {
            self.render_lock_screen(ctx, &pal);
            if self.incoming_popup.is_some() && self.settings.enable_notifications {
                self.render_toast_overlay(ctx, &pal);
            }
        } else if !self.is_logged_in {
            egui::CentralPanel::default()
                .frame(egui::Frame::none().fill(pal.bg_chat_canvas))
                .show(ctx, |ui| {
                    self.render_login_screen(ui, &pal);
                });
            #[cfg(windows)]
            self.render_toast_overlay(ctx, &pal);
        } else {
            self.mark_active_thread_read_if_focused(ctx);
            self.render_app_lock_setup_modal(ctx, &pal);
            self.render_chat_workspace(ctx, &pal);
        }

        // Auto-notification modal for new GitHub Releases (works on both Login & Chat screens)
        if !self.app_locked {
            self.render_update_notification_modal(ctx, &pal);
            self.render_delete_account_confirm_modal(ctx, &pal);
        }

        if !self.is_window_maximized(ctx) {
            let screen = ctx.screen_rect();
            ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                Id::new("window_border_overlay"),
            ))
            .rect_stroke(
                screen.shrink(0.5),
                Rounding::ZERO,
                Stroke::new(1.0_f32, pal.border),
            );
        }
        let touched = drain_frame_touched_textures();
        for k in &touched {
            self.texture_lru.touch(k);
        }
        self.last_frame_textures = touched;
    }
}


impl ZaloGuiApp {
    fn resize_cursor_for(dir: egui::ResizeDirection) -> CursorIcon {
        match dir {
            egui::ResizeDirection::NorthWest | egui::ResizeDirection::SouthEast => {
                CursorIcon::ResizeNwSe
            }
            egui::ResizeDirection::NorthEast | egui::ResizeDirection::SouthWest => {
                CursorIcon::ResizeNeSw
            }
            egui::ResizeDirection::West | egui::ResizeDirection::East => {
                CursorIcon::ResizeHorizontal
            }
            egui::ResizeDirection::North | egui::ResizeDirection::South => {
                CursorIcon::ResizeVertical
            }
        }
    }

    #[cfg(target_os = "windows")]
    fn resolve_windows_hwnd(&mut self) -> usize {
        if !win32_frameless::is_valid_window(self.win_hwnd) {
            self.win_hwnd = win32_frameless::find_window_hwnd();
        }
        self.win_hwnd
    }

    fn ensure_windows_frameless_subclass(&mut self, ctx: &egui::Context) {
        #[cfg(target_os = "windows")]
        {
            let hwnd = self.resolve_windows_hwnd();
            if hwnd != 0 {
                let (newly_subclassed, style_changed) =
                    win32_frameless::install_frameless_subclass(hwnd);
                if newly_subclassed || style_changed {
                    ctx.request_repaint();
                }
            }
        }
        #[cfg(not(target_os = "windows"))]
        let _ = ctx;
    }

    fn process_win_post_notify_action(&mut self, ctx: &egui::Context) {
        #[cfg(target_os = "windows")]
        {
            if self.incoming_popup.is_some() {
                return;
            }
            match self.win_post_notify_action.step() {
                WinPostNotifyStep::Idle => {}
                WinPostNotifyStep::WaitFrame { unminimize_now } => {
                    if unminimize_now {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    }
                    ctx.request_repaint();
                }
                WinPostNotifyStep::RefreshWglOnly => {
                    let hwnd = self.resolve_windows_hwnd();
                    if hwnd != 0 {
                        let _ = win32_frameless::refresh_wgl_swap_interval_for(hwnd);
                    }
                }
                WinPostNotifyStep::ActivateAndRefresh => {
                    let hwnd = self.resolve_windows_hwnd();
                    if hwnd != 0 {
                        let is_fg = win32_frameless::restore_and_focus_window(hwnd);
                        let _ = win32_frameless::refresh_wgl_swap_interval_for(hwnd);
                        if !is_fg {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                        }
                    } else {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    }
                    ctx.request_repaint();
                }
            }
        }
        #[cfg(not(target_os = "windows"))]
        let _ = ctx;
    }

    fn is_window_maximized(&self, ctx: &egui::Context) -> bool {
        #[cfg(target_os = "windows")]
        if self.win_maximized {
            return true;
        }
        ctx.input(|i| i.viewport().maximized.unwrap_or(false))
    }

    fn toggle_maximize(&mut self, ctx: &egui::Context) {
        #[cfg(target_os = "windows")]
        {
            let hwnd = self.resolve_windows_hwnd();
            if hwnd != 0 {
                if !self.win_maximized {
                    self.win_restore_rect = win32_frameless::get_window_rect(hwnd);
                    if let Some(work) = win32_frameless::get_monitor_work_area(hwnd) {
                        win32_frameless::set_window_rect(hwnd, work, true);
                        self.win_maximized = true;
                        ctx.request_repaint();
                        return;
                    }
                } else {
                    let target = self.win_restore_rect.take().unwrap_or_else(|| {
                        let ppp = ctx.pixels_per_point().max(1.0);
                        let w = (1000.0 * ppp).round() as i32;
                        let h = (640.0 * ppp).round() as i32;
                        if let Some(work) = win32_frameless::get_monitor_work_area(hwnd) {
                            let left = work.left + (work.width() - w).max(0) / 2;
                            let top = work.top + (work.height() - h).max(0) / 2;
                            WinRect {
                                left,
                                top,
                                right: left + w,
                                bottom: top + h,
                            }
                        } else {
                            WinRect {
                                left: 80,
                                top: 80,
                                right: 80 + w,
                                bottom: 80 + h,
                            }
                        }
                    });
                    win32_frameless::set_window_rect(hwnd, target, true);
                    self.win_maximized = false;
                    ctx.request_repaint();
                    return;
                }
            }
        }
        let is_max = self.is_window_maximized(ctx);
        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!is_max));
    }

    pub(super) fn expand_window_from_narrow(&mut self, ctx: &egui::Context) {
        self.sidebar_collapsed = false;
        self.narrow_pane_showing_chat = true;
        #[cfg(target_os = "windows")]
        {
            let hwnd = self.resolve_windows_hwnd();
            if hwnd != 0 {
                if let Some(cur) = win32_frameless::get_window_rect(hwnd) {
                    let ppp = ctx.pixels_per_point().max(1.0);
                    let cur_logical =
                        Vec2::new(cur.width() as f32 / ppp, cur.height() as f32 / ppp);
                    let work = win32_frameless::get_monitor_work_area(hwnd);
                    let work_logical = work.map(|w| {
                        Vec2::new((w.right - w.left) as f32 / ppp, (w.bottom - w.top) as f32 / ppp)
                    });
                    let next_logical = crate::gui::layout::compute_expanded_window_size(
                        cur_logical,
                        ppp,
                        work_logical,
                    );
                    let target_w = (next_logical.x * ppp).round() as i32;
                    let target_h = (next_logical.y * ppp).round() as i32;
                    let mut next = WinRect {
                        left: cur.left,
                        top: cur.top,
                        right: cur.left + target_w.max(cur.width()),
                        bottom: cur.top + target_h.max(cur.height()),
                    };
                    if let Some(work) = work {
                        if next.right > work.right {
                            let shift = next.right - work.right;
                            next.left = (next.left - shift).max(work.left);
                            next.right = (next.left + target_w.max(cur.width())).min(work.right);
                        }
                        if next.bottom > work.bottom {
                            let shift = next.bottom - work.bottom;
                            next.top = (next.top - shift).max(work.top);
                            next.bottom = (next.top + target_h.max(cur.height())).min(work.bottom);
                        }
                    }
                    win32_frameless::set_window_rect(hwnd, next, false);
                    ctx.request_repaint();
                    return;
                }
            }
        }
        let cur_logical = ctx.screen_rect().size();
        let next_logical = crate::gui::layout::compute_expanded_window_size(
            cur_logical,
            ctx.pixels_per_point().max(1.0),
            None,
        );
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(next_logical));
        ctx.request_repaint();
    }

    fn restore_before_drag_if_maximized(&mut self, ctx: &egui::Context) {
        #[cfg(target_os = "windows")]
        if self.win_maximized {
            let hwnd = self.resolve_windows_hwnd();
            if hwnd != 0 {
                let ppp = ctx.pixels_per_point().max(1.0);
                let fallback_w = (1000.0 * ppp).round() as i32;
                let fallback_h = (640.0 * ppp).round() as i32;
                let min_w = (480.0 * ppp).round() as i32;
                let min_h = (360.0 * ppp).round() as i32;
                let prev = self.win_restore_rect.take();
                let rw = prev.map_or(fallback_w, |r| r.width()).max(min_w);
                let rh = prev.map_or(fallback_h, |r| r.height()).max(min_h);
                if let (Some((cx, cy)), Some(work)) = (
                    win32_frameless::get_cursor_pos(),
                    win32_frameless::get_monitor_work_area(hwnd),
                ) {
                    let frac =
                        ((cx - work.left) as f32 / work.width().max(1) as f32).clamp(0.05, 0.95);
                    let left = cx - (rw as f32 * frac).round() as i32;
                    let top = (cy - (16.0 * ppp).round() as i32).max(work.top);
                    win32_frameless::set_window_rect(
                        hwnd,
                        WinRect {
                            left,
                            top,
                            right: left + rw,
                            bottom: top + rh,
                        },
                        true,
                    );
                }
                self.win_maximized = false;
            }
        }
        #[cfg(not(target_os = "windows"))]
        let _ = ctx;
    }

    fn handle_frameless_resize(&mut self, ctx: &egui::Context) {
        if self.is_window_maximized(ctx) {
            #[cfg(target_os = "windows")]
            {
                self.win_resize_drag = None;
            }
            return;
        }

        #[cfg(target_os = "windows")]
        if let Some(mut drag) = self.win_resize_drag {
            if ctx.input(|i| i.pointer.primary_down()) {
                ctx.set_cursor_icon(Self::resize_cursor_for(drag.dir));
                let hwnd = self.resolve_windows_hwnd();
                if hwnd != 0 {
                    if let Some((cx, cy)) = win32_frameless::get_cursor_pos() {
                        let ppp = ctx.pixels_per_point().max(1.0);
                        let min_w = (480.0 * ppp).round() as i32;
                        let min_h = (360.0 * ppp).round() as i32;
                        let target = compute_resized_rect(
                            drag.start_rect,
                            drag.dir,
                            cx.saturating_sub(drag.start_cursor_x),
                            cy.saturating_sub(drag.start_cursor_y),
                            min_w,
                            min_h,
                        );
                        if target != drag.last_rect {
                            win32_frameless::set_window_rect(hwnd, target, false);
                            drag.last_rect = target;
                            self.win_resize_drag = Some(drag);
                        }
                    }
                }
                ctx.request_repaint();
                return;
            }
            self.win_resize_drag = None;
        }

        let screen = ctx.screen_rect();
        let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
            return;
        };
        // Keep the top-right window control buttons (Close / Max / Min / Theme / Lock)
        // clickable even right up to the top-right corner of the frameless window.
        let reserve_w = title_bar_controls_reserve_width(title_bar_shows_lock_button(
            self.app_locked,
            self.is_logged_in || self.has_saved_credentials_cached,
            self.app_lock_config.enabled,
        ));
        if pos.y < screen.top() + 34.0 && pos.x >= screen.right() - reserve_w {
            return;
        }
        let border = 5.0_f32;
        let corner = 9.0_f32;
        let left = (pos.x - screen.left()).abs() <= border;
        let right = (screen.right() - pos.x).abs() <= border;
        let top = (pos.y - screen.top()).abs() <= border;
        let bottom = (screen.bottom() - pos.y).abs() <= border;

        let left_c = (pos.x - screen.left()).abs() <= corner;
        let right_c = (screen.right() - pos.x).abs() <= corner;
        let top_c = (pos.y - screen.top()).abs() <= corner;
        let bottom_c = (screen.bottom() - pos.y).abs() <= corner;

        let dir = if top_c && left_c && (top || left) {
            Some(egui::ResizeDirection::NorthWest)
        } else if top_c && right_c && (top || right) {
            Some(egui::ResizeDirection::NorthEast)
        } else if bottom_c && left_c && (bottom || left) {
            Some(egui::ResizeDirection::SouthWest)
        } else if bottom_c && right_c && (bottom || right) {
            Some(egui::ResizeDirection::SouthEast)
        } else if left {
            Some(egui::ResizeDirection::West)
        } else if right {
            Some(egui::ResizeDirection::East)
        } else if top {
            Some(egui::ResizeDirection::North)
        } else if bottom {
            Some(egui::ResizeDirection::South)
        } else {
            None
        };

        if let Some(dir) = dir {
            ctx.set_cursor_icon(Self::resize_cursor_for(dir));
            if ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Primary)) {
                #[cfg(target_os = "windows")]
                {
                    let hwnd = self.resolve_windows_hwnd();
                    if let (Some((cx, cy)), Some(rect)) = (
                        win32_frameless::get_cursor_pos(),
                        win32_frameless::get_window_rect(hwnd),
                    ) {
                        self.win_resize_drag = Some(WinResizeDrag {
                            dir,
                            start_cursor_x: cx,
                            start_cursor_y: cy,
                            start_rect: rect,
                            last_rect: rect,
                        });
                        ctx.request_repaint();
                        return;
                    }
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
            }
        }
    }

    fn render_custom_title_bar(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        let is_maximized = self.is_window_maximized(ctx);
        let mut toggle_max_requested = false;
        let mut drag_started = false;
        #[cfg(target_os = "windows")]
        let resizing_now = self.win_resize_drag.is_some();
        #[cfg(not(target_os = "windows"))]
        let resizing_now = false;
        let total_unread: usize = self.unread_counts.values().sum();
        if self.last_synced_icon_unread != Some(total_unread) {
            self.last_synced_icon_unread = Some(total_unread);
            if let Some(icon) = crate::gui::theme::load_app_icon_with_badge(total_unread) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Icon(Some(std::sync::Arc::new(icon))));
            }
        }

        egui::TopBottomPanel::top("custom_title_bar")
            .exact_height(32.0)
            .frame(
                egui::Frame::none()
                    .fill(pal.bg_app)
                    .inner_margin(Margin {
                        left: 12.0,
                        right: 0.0,
                        top: 0.0,
                        bottom: 0.0,
                    })
                    .stroke(Stroke::new(1.0_f32, pal.border)),
            )
            .show(ctx, |ui| {
                let bar_rect = ui.max_rect();
                let mut buttons_left_x = bar_rect.right();

                ui.horizontal_centered(|ui| {
                    let (logo_rect, _) =
                        ui.allocate_exact_size(Vec2::new(20.0, 20.0), Sense::hover());
                    if let Some(tex) = &self.app_logo_texture {
                        ui.painter().image(
                            tex.id(),
                            logo_rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    } else {
                        ui.painter()
                            .rect_filled(logo_rect, Rounding::same(5.0), pal.primary);
                    }

                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("ctdozlite")
                            .color(pal.text_primary)
                            .size(13.5)
                            .strong(),
                    );

                    let compact_title_bar = bar_rect.width() < 560.0;
                    if !compact_title_bar {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                                .color(pal.text_muted)
                                .size(11.0),
                        );
                    }

                    if title_bar_shows_user_name(
                        compact_title_bar,
                        self.is_logged_in,
                        self.app_locked,
                        &self.user_name,
                    ) {
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format!("·  {}", truncate_chars(&self.user_name, 18)))
                                .color(pal.text_muted)
                                .size(12.0),
                        );
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;

                        let (close_rect, close_resp) =
                            ui.allocate_exact_size(Vec2::new(46.0, 32.0), Sense::click());
                        if close_resp.hovered() {
                            ui.painter().rect_filled(
                                close_rect,
                                Rounding::ZERO,
                                Color32::from_rgb(232, 17, 35),
                            );
                        }
                        let close_fg = if close_resp.hovered() {
                            Color32::WHITE
                        } else {
                            pal.text_secondary
                        };
                        let cc = close_rect.center();
                        let d = 4.6_f32;
                        ui.painter().line_segment(
                            [Pos2::new(cc.x - d, cc.y - d), Pos2::new(cc.x + d, cc.y + d)],
                            Stroke::new(1.4_f32, close_fg),
                        );
                        ui.painter().line_segment(
                            [Pos2::new(cc.x + d, cc.y - d), Pos2::new(cc.x - d, cc.y + d)],
                            Stroke::new(1.4_f32, close_fg),
                        );
                        let en = self.is_en();
                        let to_tray = self.hides_to_tray();
                        let close_resp = close_resp.on_hover_text(if to_tray {
                            tr(
                                en,
                                "Ẩn xuống khay hệ thống (thoát: menu icon khay hoặc Ctrl+Q)",
                                "Hide to system tray (quit via tray menu or Ctrl+Q)",
                            )
                        } else {
                            tr(en, "Đóng ứng dụng (Ctrl+Q)", "Quit application (Ctrl+Q)")
                        });
                        if close_resp.clicked() {
                            #[cfg(windows)]
                            {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                ctx.request_repaint();
                            }
                            #[cfg(not(windows))]
                            if to_tray {
                                self.try_trigger_lock(ctx);
                                #[cfg(target_os = "macos")]
                                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                                #[cfg(not(target_os = "macos"))]
                                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                            } else {
                                self.allow_quit = true;
                                if let Some(tx) = WORKER_TX.get() {
                                    let _ = tx.send(WorkerCmd::EndCall);
                                }
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        }

                        let (max_rect, max_resp) =
                            ui.allocate_exact_size(Vec2::new(46.0, 32.0), Sense::click());
                        if max_resp.hovered() {
                            ui.painter()
                                .rect_filled(max_rect, Rounding::ZERO, pal.bg_hover);
                        }
                        let max_fg = if max_resp.hovered() {
                            pal.text_primary
                        } else {
                            pal.text_secondary
                        };
                        let mc = max_rect.center();
                        if is_maximized {
                            let back = Rect::from_center_size(
                                Pos2::new(mc.x + 1.2, mc.y - 1.2),
                                Vec2::splat(7.8),
                            );
                            let front = Rect::from_center_size(
                                Pos2::new(mc.x - 1.2, mc.y + 1.2),
                                Vec2::splat(7.8),
                            );
                            ui.painter()
                                .rect_stroke(back, Rounding::same(1.0), Stroke::new(1.25_f32, max_fg));
                            ui.painter().rect_filled(
                                front,
                                Rounding::same(1.0),
                                if max_resp.hovered() {
                                    pal.bg_hover
                                } else {
                                    pal.bg_app
                                },
                            );
                            ui.painter()
                                .rect_stroke(front, Rounding::same(1.0), Stroke::new(1.25_f32, max_fg));
                        } else {
                            let sq = Rect::from_center_size(mc, Vec2::splat(9.5));
                            ui.painter()
                                .rect_stroke(sq, Rounding::same(1.2), Stroke::new(1.3_f32, max_fg));
                        }
                        if max_resp
                            .on_hover_text(if is_maximized {
                                tr(en, "Khôi phục kích thước", "Restore window")
                            } else {
                                tr(en, "Phóng to toàn màn hình", "Maximize")
                            })
                            .clicked()
                        {
                            toggle_max_requested = true;
                        }

                        let (min_rect, min_resp) =
                            ui.allocate_exact_size(Vec2::new(46.0, 32.0), Sense::click());
                        if min_resp.hovered() {
                            ui.painter()
                                .rect_filled(min_rect, Rounding::ZERO, pal.bg_hover);
                        }
                        let min_fg = if min_resp.hovered() {
                            pal.text_primary
                        } else {
                            pal.text_secondary
                        };
                        let mnc = min_rect.center();
                        ui.painter().line_segment(
                            [Pos2::new(mnc.x - 5.0, mnc.y), Pos2::new(mnc.x + 5.0, mnc.y)],
                            Stroke::new(1.4_f32, min_fg),
                        );
                        if min_resp
                            .on_hover_text(tr(en, "Thu nhỏ", "Minimize"))
                            .clicked()
                        {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }

                        let (th_rect, th_resp) =
                            ui.allocate_exact_size(Vec2::new(36.0, 32.0), Sense::click());
                        if th_resp.hovered() {
                            ui.painter()
                                .rect_filled(th_rect, Rounding::ZERO, pal.bg_hover);
                        }
                        let th_icon = if self.dark_mode {
                            lucide::SUN
                        } else {
                            lucide::MOON
                        };
                        ui.painter().text(
                            th_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            th_icon,
                            FontId::proportional(13.5),
                            if th_resp.hovered() {
                                pal.text_primary
                            } else {
                                pal.text_muted
                            },
                        );
                        if th_resp
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(tr(
                                en,
                                "Chuyển đổi giao diện Sáng / Tối",
                                "Toggle Light / Dark theme",
                            ))
                            .clicked()
                        {
                            self.dark_mode = !self.dark_mode;
                            self.settings.theme_mode = if self.dark_mode {
                                "dark".to_string()
                            } else {
                                "light".to_string()
                            };
                            let _ = self.settings.save();
                            self.theme_dirty = true;
                        }

                        buttons_left_x = th_rect.left();

                        if title_bar_shows_lock_button(
                            self.app_locked,
                            self.is_logged_in || self.has_saved_credentials_cached,
                            self.app_lock_config.enabled,
                        ) {
                            let (lock_rect, lock_resp) =
                                ui.allocate_exact_size(Vec2::new(36.0, 32.0), Sense::click());
                            if lock_resp.hovered() {
                                ui.painter()
                                    .rect_filled(lock_rect, Rounding::ZERO, pal.bg_hover);
                            }
                            let (lock_color, lock_tip) = if self.app_lock_config.enabled {
                                (
                                    if lock_resp.hovered() {
                                        pal.primary_hover
                                    } else {
                                        pal.primary
                                    },
                                    if cfg!(target_os = "macos") {
                                        tr(en, "Khoá ứng dụng (Cmd+L)", "Lock app (Cmd+L)")
                                    } else {
                                        tr(en, "Khoá ứng dụng (Ctrl+L)", "Lock app (Ctrl+L)")
                                    },
                                )
                            } else {
                                (
                                    if lock_resp.hovered() {
                                        pal.text_primary
                                    } else {
                                        pal.text_muted
                                    },
                                    tr(
                                        en,
                                        "Thiết lập khoá ứng dụng (App Lock)",
                                        "Set up App Lock",
                                    ),
                                )
                            };
                            ui.painter().text(
                                lock_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                lucide::LOCK,
                                FontId::proportional(13.5),
                                lock_color,
                            );
                            if lock_resp
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(lock_tip)
                                .clicked()
                            {
                                if self.app_lock_config.enabled {
                                    self.refresh_saved_credentials_cache();
                                    if self.is_logged_in || self.has_saved_credentials_cached {
                                        self.lock_now(ctx);
                                    }
                                } else if self.is_logged_in {
                                    self.open_app_lock_setup_modal(ctx);
                                } else {
                                    self.show_toast(tr(
                                        en,
                                        "Đăng nhập để thiết lập Khoá ứng dụng",
                                        "Sign in to set up App Lock",
                                    ));
                                }
                            }
                            buttons_left_x = lock_rect.left();
                        }

                        if !self.app_locked {
                            if let Some(ref upd) = self.update_info {
                                if title_bar_shows_update_pill(
                                    self.app_locked,
                                    upd.has_update,
                                    compact_title_bar,
                                ) {
                                    ui.add_space(6.0);
                                    let badge_txt = if self.update_downloading {
                                        let (dl, tot) = self.update_progress.unwrap_or((0, 0));
                                        if tot > 0 {
                                            let pct = ((dl as f64 / tot as f64) * 100.0).clamp(0.0, 100.0);
                                            if en {
                                                format!("{} Updating {pct:.0}%", lucide::REFRESH)
                                            } else {
                                                format!("{} Đang cập nhật {pct:.0}%", lucide::REFRESH)
                                            }
                                        } else {
                                            format!(
                                                "{} {}",
                                                lucide::REFRESH,
                                                tr(en, "Đang tải cập nhật…", "Downloading update…")
                                            )
                                        }
                                    } else if en {
                                        format!("{} Update v{}", lucide::SPARKLES, upd.latest_version)
                                    } else {
                                        format!("{} Cập nhật mới v{}", lucide::SPARKLES, upd.latest_version)
                                    };
                                    let upd_pill = egui::Button::new(
                                        RichText::new(badge_txt)
                                            .size(11.2)
                                            .color(pal.primary_fg)
                                            .strong(),
                                    )
                                    .fill(pal.primary)
                                    .rounding(Rounding::same(5.0));
                                    let r = ui
                                        .add(upd_pill)
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(if en {
                                            format!(
                                                "Version v{} is available on GitHub Releases — Click for details & auto-update",
                                                upd.latest_version
                                            )
                                        } else {
                                            format!(
                                                "Đã có phiên bản v{} trên GitHub Releases — Bấm để xem chi tiết & cập nhật tự động",
                                                upd.latest_version
                                            )
                                        });
                                    buttons_left_x = r.rect.left() - 8.0;
                                    if r.clicked() {
                                        self.update_modal_open = true;
                                        self.update_banner_dismissed = false;
                                    }
                                }
                            }
                        }

                        if title_bar_shows_saved_history_btn(
                            self.app_locked,
                            self.is_logged_in,
                            !self.threads.is_empty(),
                        ) {
                            ui.add_space(8.0);
                            let hist_btn = egui::Button::new(
                                RichText::new(tr(en, "Xem lịch sử đã lưu", "View saved history"))
                                    .size(11.5)
                                    .color(pal.primary_hover)
                                    .strong(),
                            )
                            .fill(pal.soft_tint(pal.primary))
                            .stroke(Stroke::new(1.0_f32, pal.soft_stroke(pal.primary)))
                            .rounding(Rounding::same(5.0));
                            let r = ui
                                .add(hist_btn)
                                .on_hover_cursor(CursorIcon::PointingHand);
                            buttons_left_x = r.rect.left() - 8.0;
                            if r.clicked() {
                                self.is_logged_in = true;
                            }
                        }
                    });
                });

                // 3. Interactive drag / double-click region covering everything left of the control buttons
                let drag_rect = Rect::from_min_max(
                    bar_rect.min,
                    Pos2::new((buttons_left_x - 2.0).max(bar_rect.left() + 40.0), bar_rect.max.y),
                );
                let drag_resp = ui.interact(
                    drag_rect,
                    Id::new("custom_title_bar_drag"),
                    Sense::click_and_drag(),
                );
                if !resizing_now && drag_resp.double_clicked() {
                    toggle_max_requested = true;
                } else if !resizing_now && drag_resp.drag_started_by(egui::PointerButton::Primary) {
                    drag_started = true;
                }
            });

        if toggle_max_requested {
            self.toggle_maximize(ctx);
        } else if drag_started {
            self.restore_before_drag_if_maximized(ctx);
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
    }

    fn render_login_screen(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        egui::ScrollArea::vertical()
            .id_salt("login_screen_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    let avail_h = ui.available_height();
                    ui.add_space((avail_h * 0.05).max(16.0));
                    if let Some(tex) = &self.app_logo_texture {
                        ui.image((tex.id(), Vec2::new(64.0, 64.0)));
                        ui.add_space(10.0);
                    }
                    let en = self.is_en();
                    let adding_account = self.pending_add_account_uin.is_some();
                    ui.label(
                        RichText::new(if adding_account {
                            tr(en, "Thêm tài khoản Zalo", "Add Zalo account")
                        } else {
                            tr(en, "Đăng nhập Zalo", "Sign in to Zalo")
                        })
                        .font(FontId::new(24.0, crate::gui::theme::font_family_semibold()))
                        .color(pal.primary),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(if adding_account {
                            tr(
                                en,
                                "Đăng nhập thêm một tài khoản — tài khoản hiện tại vẫn được giữ nguyên",
                                "Sign in to another account — your current account stays signed in",
                            )
                        } else {
                            tr(
                                en,
                                "Khởi chạy nhẹ, bảo mật và đồng bộ tin nhắn thời gian thực",
                                "Lightweight, secure, with real-time message sync",
                            )
                        })
                        .color(pal.text_secondary)
                        .size(13.5),
                    );
                    ui.add_space(18.0);

                    let card_w = (ui.available_width() - 32.0).clamp(240.0, 360.0);
                    let qr_box_side = (card_w - 8.0).min(268.0);
                    let qr_img_side = (qr_box_side - 28.0).max(160.0);
                    let pad_x = if card_w < 300.0 { 16.0 } else { 28.0 };

                    egui::Frame::none()
                        .fill(pal.bg_elevated)
                        .rounding(Rounding::same(16.0))
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .inner_margin(Margin::symmetric(pad_x, 24.0))
                        .show(ui, |ui| {
                            ui.set_width(card_w);
                            ui.vertical_centered(|ui| {
                                // Segmented Tab Switcher with smooth animated sliding pill
                                egui::Frame::none()
                                    .fill(pal.bg_input_track)
                                    .rounding(Rounding::same(11.0))
                                    .inner_margin(Margin::same(4.0))
                                    .show(ui, |ui| {
                                        let slide_t = self.anim_bool(
                                            ui.ctx(),
                                            Id::new("login_tab_slide"),
                                            self.login_tab == LoginTab::Password,
                                            0.16,
                                        );
                                        let track_w = ui.available_width();
                                        let tab_w = ((track_w - 4.0) / 2.0).max(80.0);
                                        let (track_rect, _) = ui.allocate_exact_size(
                                            Vec2::new(track_w, 34.0),
                                            Sense::hover(),
                                        );
                                        let left_rect = Rect::from_min_size(
                                            track_rect.min,
                                            Vec2::new(tab_w, 34.0),
                                        );
                                        let right_rect = Rect::from_min_size(
                                            Pos2::new(track_rect.right() - tab_w, track_rect.top()),
                                            Vec2::new(tab_w, 34.0),
                                        );
                                        let pill_x = egui::lerp(left_rect.left()..=right_rect.left(), slide_t);
                                        let pill_rect = Rect::from_min_size(
                                            Pos2::new(pill_x, track_rect.top()),
                                            Vec2::new(tab_w, 34.0),
                                        );
                                        ui.painter().rect_filled(
                                            pill_rect,
                                            Rounding::same(8.0),
                                            pal.primary,
                                        );

                                        for (rect, tab, id_key, title) in [
                                            (left_rect, LoginTab::QrCode, 0u8, tr(en, "Quét mã QR", "QR Code")),
                                            (right_rect, LoginTab::Password, 1u8, tr(en, "Số điện thoại", "Phone number")),
                                        ] {
                                            let resp = ui
                                                .interact(
                                                    rect,
                                                    Id::new(("login_tab_btn", id_key)),
                                                    Sense::click(),
                                                )
                                                .on_hover_cursor(CursorIcon::PointingHand);
                                            let active = self.login_tab == tab;
                                            let label_col = if active {
                                                pal.primary_fg
                                            } else if resp.hovered() {
                                                pal.text_primary
                                            } else {
                                                pal.text_secondary
                                            };
                                            ui.painter().text(
                                                rect.center(),
                                                egui::Align2::CENTER_CENTER,
                                                title,
                                                FontId::new(13.0, crate::gui::theme::font_family_semibold()),
                                                label_col,
                                            );
                                            let (_, tab_act) = crate::gui::theme::a11y_tab(
                                                ui,
                                                resp,
                                                title,
                                                active,
                                                true,
                                                pal,
                                                Rounding::same(8.0),
                                            );
                                            if tab_act {
                                                self.login_tab = tab;
                                            }
                                        }
                                    });

                                ui.add_space(18.0);

                                match self.login_tab {
                                    LoginTab::QrCode => {
                                        if self.qr_ui_state.should_show_qr_image() {
                                            if let Some(tex) = &self.qr_texture {
                                                egui::Frame::none()
                                                    .fill(Color32::WHITE)
                                                    .rounding(Rounding::same(12.0))
                                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                                    .inner_margin(Margin::same(14.0))
                                                    .show(ui, |ui| {
                                                        ui.image((tex.id(), Vec2::splat(qr_img_side)));
                                                    });
                                            }
                                        } else {
                                            let (rect, _) = ui.allocate_exact_size(
                                                Vec2::splat(qr_box_side),
                                                Sense::hover(),
                                            );
                                            ui.painter().rect_filled(
                                                rect,
                                                Rounding::same(12.0),
                                                pal.bg_input,
                                            );
                                            let stroke_col = match self.qr_ui_state {
                                                compose_state::QrUiState::Error { .. }
                                                | compose_state::QrUiState::Expired { .. } => {
                                                    pal.soft_stroke(pal.danger)
                                                }
                                                _ => pal.border,
                                            };
                                            ui.painter().rect_stroke(
                                                rect,
                                                Rounding::same(12.0),
                                                Stroke::new(1.0_f32, stroke_col),
                                            );
                                            let placeholder_txt = match &self.qr_ui_state {
                                                compose_state::QrUiState::Error { .. } => tr(
                                                    en,
                                                    "Không thể tải mã QR\nBấm nút bên dưới để thử lại",
                                                    "QR unavailable\nClick below to retry",
                                                ),
                                                compose_state::QrUiState::Expired { .. } => tr(
                                                    en,
                                                    "Mã QR đã hết hạn\nBấm nút bên dưới để tạo mới",
                                                    "QR expired\nClick below to refresh",
                                                ),
                                                _ => tr(en, "Đang tải mã QR…", "Loading QR code…"),
                                            };
                                            ui.painter().text(
                                                rect.center(),
                                                egui::Align2::CENTER_CENTER,
                                                placeholder_txt,
                                                FontId::proportional(13.5),
                                                pal.text_secondary,
                                            );
                                        }

                                        ui.add_space(14.0);
                                        let qr_is_alert = matches!(
                                            self.qr_ui_state,
                                            compose_state::QrUiState::Error { .. }
                                                | compose_state::QrUiState::Expired { .. }
                                        );
                                        crate::gui::theme::a11y_live_region(
                                            ui,
                                            Id::new("login_qr_status_live"),
                                            &self.qr_status,
                                            qr_is_alert,
                                        );
                                        ui.label(
                                            RichText::new(&self.qr_status)
                                                .color(if qr_is_alert {
                                                    pal.danger_text
                                                } else {
                                                    pal.text_primary
                                                })
                                                .size(13.5),
                                        );
                                        ui.add_space(12.0);

                                        let refresh_lbl = tr(
                                            en,
                                            "Tạo / Làm mới mã QR",
                                            "Generate / Refresh QR",
                                        );
                                        let refresh_btn = egui::Button::new(
                                            RichText::new(refresh_lbl)
                                                .size(13.5)
                                                .color(pal.primary_fg)
                                                .strong(),
                                        )
                                        .fill(pal.primary)
                                        .rounding(Rounding::same(8.0))
                                        .min_size(Vec2::new(card_w.min(220.0), 36.0));

                                        let refresh_resp = ui
                                            .add_enabled(!self.login_in_progress, refresh_btn)
                                            .on_hover_cursor(CursorIcon::PointingHand);
                                        let (_, refresh_act) = crate::gui::theme::a11y_button(
                                            ui,
                                            refresh_resp,
                                            refresh_lbl,
                                            !self.login_in_progress,
                                            pal,
                                            Rounding::same(8.0),
                                            true,
                                        );
                                        if refresh_act {
                                            self.login_in_progress = true;
                                            self.set_qr_loading(
                                                tr(
                                                    en,
                                                    "Đang xin mã QR…",
                                                    "Requesting QR code…",
                                                )
                                                .into(),
                                            );
                                            if let Some(tx) = WORKER_TX.get() {
                                                let _ = tx.send(WorkerCmd::RequestQr);
                                            }
                                        }
                                    }
                                    LoginTab::Password => {
                                        let phone_id = Id::new("login_phone_input");
                                        let pass_id = Id::new("login_password_input");
                                        let phone_focused = ui.memory(|m| m.has_focus(phone_id));
                                        let pass_focused = ui.memory(|m| m.has_focus(pass_id));
                                        let enter_pressed =
                                            ui.input(|i| i.key_pressed(Key::Enter));
                                        let ime_busy = self.ime_active || self.ime_just_committed;

                                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                            ui.label(
                                                RichText::new(tr(en, "Số điện thoại", "Phone number"))
                                                    .font(FontId::new(13.0, crate::gui::theme::font_family_semibold()))
                                                    .color(pal.text_secondary),
                                            );
                                            ui.add_space(4.0);
                                            crate::gui::theme::styled_input_frame(pal, phone_focused).show(ui, |ui| {
                                                let ph_te = ui.add_sized(
                                                    [ui.available_width(), 22.0],
                                                    egui::TextEdit::singleline(&mut self.phone_input)
                                                        .id(phone_id)
                                                        .frame(false)
                                                        .hint_text(tr(en, "Ví dụ: 0912345678", "e.g. 0912345678")),
                                                );
                                                ph_te.widget_info(|| {
                                                    egui::WidgetInfo::labeled(
                                                        egui::WidgetType::TextEdit,
                                                        true,
                                                        tr(en, "Số điện thoại", "Phone number"),
                                                    )
                                                });
                                            });
                                            ui.add_space(12.0);

                                            ui.label(
                                                RichText::new(tr(en, "Mật khẩu", "Password"))
                                                    .font(FontId::new(13.0, crate::gui::theme::font_family_semibold()))
                                                    .color(pal.text_secondary),
                                            );
                                            ui.add_space(4.0);
                                            crate::gui::theme::styled_input_frame(pal, pass_focused).show(ui, |ui| {
                                                ui.horizontal(|ui| {
                                                    let input_w = (ui.available_width() - 52.0).max(80.0);
                                                    let pw_te = ui.add_sized(
                                                        [input_w, 22.0],
                                                        egui::TextEdit::singleline(&mut self.password_input)
                                                            .id(pass_id)
                                                            .frame(false)
                                                            .password(!self.show_password)
                                                            .hint_text(tr(en, "Nhập mật khẩu Zalo", "Enter Zalo password")),
                                                    );
                                                    pw_te.widget_info(|| {
                                                        egui::WidgetInfo::labeled(
                                                            egui::WidgetType::TextEdit,
                                                            true,
                                                            tr(en, "Mật khẩu", "Password"),
                                                        )
                                                    });
                                                    let eye_short = if self.show_password {
                                                        tr(en, "Ẩn", "Hide")
                                                    } else {
                                                        tr(en, "Hiện", "Show")
                                                    };
                                                    let eye_lbl = if self.show_password {
                                                        tr(en, "Ẩn mật khẩu", "Hide password")
                                                    } else {
                                                        tr(en, "Hiện mật khẩu", "Show password")
                                                    };
                                                    let eye_btn = egui::Button::new(
                                                        RichText::new(eye_short)
                                                            .size(11.5)
                                                            .color(pal.text_secondary),
                                                    )
                                                    .fill(pal.bg_elevated)
                                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                                    .rounding(Rounding::same(6.0))
                                                    .min_size(Vec2::new(44.0, 28.0));
                                                    let eye_resp = ui
                                                        .add(eye_btn)
                                                        .on_hover_cursor(CursorIcon::PointingHand)
                                                        .on_hover_text(eye_lbl);
                                                    let (_, eye_act) = crate::gui::theme::a11y_toggle(
                                                        ui,
                                                        eye_resp,
                                                        eye_lbl,
                                                        self.show_password,
                                                        true,
                                                        pal,
                                                        Rounding::same(6.0),
                                                        false,
                                                    );
                                                    if eye_act {
                                                        self.show_password = !self.show_password;
                                                    }
                                                });
                                            });
                                            ui.add_space(16.0);

                                            match &self.password_login_status {
                                                compose_state::PasswordLoginStatus::Connecting(msg) => {
                                                    crate::gui::theme::a11y_live_region(
                                                        ui,
                                                        Id::new("login_status_live"),
                                                        msg,
                                                        false,
                                                    );
                                                    ui.label(
                                                        RichText::new(msg)
                                                            .color(pal.text_secondary)
                                                            .size(12.5),
                                                    );
                                                    ui.add_space(8.0);
                                                }
                                                compose_state::PasswordLoginStatus::Error(err) => {
                                                    crate::gui::theme::a11y_live_region(
                                                        ui,
                                                        Id::new("login_status_live"),
                                                        err,
                                                        true,
                                                    );
                                                    ui.label(
                                                        RichText::new(err)
                                                            .color(pal.danger_text)
                                                            .size(12.5),
                                                    );
                                                    ui.add_space(8.0);
                                                }
                                                compose_state::PasswordLoginStatus::Idle => {}
                                            }
                                        });

                                        // Render primary submit button in centered layout so its label never shifts left.
                                        let submit_lbl = tr(en, "Đăng nhập", "Sign in");
                                        let btn = egui::Button::new(
                                            RichText::new(submit_lbl)
                                                .color(pal.primary_fg)
                                                .size(14.0)
                                                .strong(),
                                        )
                                        .fill(pal.primary)
                                        .rounding(Rounding::same(8.0))
                                        .min_size(Vec2::new(ui.available_width(), 38.0));

                                        let submit_resp = ui
                                            .add_enabled(!self.login_in_progress, btn)
                                            .on_hover_cursor(CursorIcon::PointingHand);
                                        let (_, submit_act) = crate::gui::theme::a11y_button(
                                            ui,
                                            submit_resp,
                                            submit_lbl,
                                            !self.login_in_progress,
                                            pal,
                                            Rounding::same(8.0),
                                            true,
                                        );
                                        let enter_submit = compose_state::should_submit_password_on_enter(
                                            phone_focused || pass_focused,
                                            enter_pressed,
                                            ime_busy,
                                            self.login_in_progress,
                                        );
                                        if submit_act || enter_submit {
                                            match compose_state::validate_password_login_inputs(
                                                &self.phone_input,
                                                &self.password_input,
                                                en,
                                            ) {
                                                Ok(()) => {
                                                    let connecting_msg = tr(
                                                        en,
                                                        "Đang kết nối…",
                                                        "Connecting…",
                                                    )
                                                    .to_string();
                                                    self.login_in_progress = true;
                                                    self.login_status_msg.clear();
                                                    self.password_login_status =
                                                        compose_state::PasswordLoginStatus::Connecting(
                                                            connecting_msg,
                                                        );
                                                    if let Some(tx) = WORKER_TX.get() {
                                                        let _ = tx.send(WorkerCmd::LoginPassword {
                                                            phone: self.phone_input.trim().to_string(),
                                                            pass: self.password_input.clone(),
                                                        });
                                                    }
                                                }
                                                Err(val_err) => {
                                                    self.login_status_msg = val_err.clone();
                                                    self.password_login_status =
                                                        compose_state::PasswordLoginStatus::Error(
                                                            val_err,
                                                        );
                                                }
                                            }
                                        }
                                    }
                                }
                            });
                        });

                    // Leaving the add-account flow restores the previous account (#103).
                    if adding_account {
                        ui.add_space(12.0);
                        let back_lbl = tr(en, "Thoát thêm tài khoản", "Cancel add account");
                        let back = egui::Button::new(
                            RichText::new(format!("{}  {back_lbl}", lucide::X))
                                .size(13.0)
                                .color(pal.primary),
                        )
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::new(1.0_f32, pal.primary.linear_multiply(0.5)))
                        .rounding(Rounding::same(8.0))
                        .min_size(Vec2::new(card_w.min(280.0), 34.0));
                        let back_resp = ui
                            .add(back)
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(tr(
                                en,
                                "Quay lại giao diện chính với tài khoản đang dùng",
                                "Return to the main view with your current account",
                            ));
                        let (_, back_act) = crate::gui::theme::a11y_button(
                            ui,
                            back_resp,
                            back_lbl,
                            true,
                            pal,
                            Rounding::same(8.0),
                            false,
                        );
                        if back_act {
                            self.exit_add_account();
                        }
                    }

                    // Danh sách tài khoản đã lưu trên thiết bị để đăng nhập lại 1-click (#80, #130).
                    self.render_saved_accounts_on_login(ui, pal);
                    ui.add_space(20.0);
                });
            });
    }

    /// Raise OS banners and the menu badge for messages received by an inactive account.
    fn handle_background_account_activity(
        &mut self,
        activity: crate::background_accounts::BackgroundActivity,
    ) {
        // The listener of an account that just became active may still flush one event.
        if activity.uin == self.user_uin {
            return;
        }
        // Mute state is evaluated by the listener from that account's own thread list;
        // `settings.muted_threads` describes the active account and must not apply here.
        let unread = activity.incoming.max(1);
        let banners: Vec<(String, String)> = activity
            .banners
            .iter()
            .map(|b| {
                let raw_title = format!("{} → {}", b.title, activity.account_name);
                let (title, body, _) =
                    self.mask_notification_payload(&raw_title, &b.body, None, unread);
                (title, body)
            })
            .collect();
        if banners.is_empty() {
            return;
        }
        *self
            .background_unread
            .entry(activity.uin.clone())
            .or_insert(0) += unread;
        if self.settings.enable_notifications {
            if self.settings.play_notification_sound {
                crate::media::play_notification_chime();
            }
            match self.settings.tray_bubble_mode {
                TrayBubbleMode::Off => {}
                TrayBubbleMode::Simple => {
                    let total_unread = self.unread_counts.values().sum::<usize>()
                        + self.background_unread.values().sum::<usize>();
                    let simple_body =
                        format_simple_tray_notification_i18n(total_unread, self.is_en());
                    #[cfg(target_os = "windows")]
                    if self.is_parked_in_windows_tray() {
                        self.notify_windows_tray_with_count(
                            self.t("Bạn có tin nhắn mới", "You have new messages"),
                            total_unread,
                        );
                        return;
                    }
                    #[cfg(target_os = "windows")]
                    {
                        self.incoming_popup = Some(IncomingPopupState::new(
                            String::new(),
                            "ctdozlite".to_string(),
                            simple_body,
                            None,
                            false,
                            total_unread,
                        ));
                    }
                    #[cfg(not(target_os = "windows"))]
                    crate::os_notify::notify("ctdozlite", &simple_body);
                }
                TrayBubbleMode::Full => {
                    #[cfg(target_os = "windows")]
                    if self.is_parked_in_windows_tray() {
                        self.notify_windows_tray();
                        return;
                    }
                    #[cfg(target_os = "windows")]
                    if let Some((title, body)) = banners.last().cloned() {
                        self.incoming_popup = Some(IncomingPopupState::new(
                            String::new(),
                            title,
                            body,
                            None,
                            false,
                            activity.incoming,
                        ));
                    }
                    #[cfg(not(target_os = "windows"))]
                    crate::os_notify::notify_chat_batch(&banners);
                }
            }
        }
    }

    /// Refresh the cached saved-credentials flag without running disk checks per frame.
    pub(crate) fn refresh_saved_credentials_cache(&mut self) {
        self.has_saved_credentials_cached =
            self.is_logged_in || crate::account_manager::has_any_saved_credentials();
    }

    /// Reload the saved accounts shown in the account menu.
    pub(crate) fn refresh_account_menu_accounts(&mut self) {
        self.account_menu_accounts = crate::account_manager::list_saved_accounts(&self.user_uin);
        self.has_saved_credentials_cached = self.is_logged_in
            || !self.account_menu_accounts.is_empty()
            || crate::account_manager::has_any_saved_credentials();
    }

    /// Open the isolated schedule modal for the active conversation without touching `input_message`.
    pub(super) fn open_schedule_modal_for_current_thread(&mut self, seed_text: Option<&str>) {
        if let Some(t) = self.threads.get(self.selected_thread_index) {
            let id = t.id.clone();
            let name = t.name.clone();
            let is_group = t.is_group;
            self.schedule_editor
                .open_for_thread(&id, &name, is_group, seed_text);
        } else {
            self.schedule_editor.open = true;
            self.schedule_editor.inline_error = None;
        }
        self.request_scheduled_items_sync(false, ScheduledMutation::None);
    }

    /// Open the shared confirmation dialog before deleting saved local account data.
    pub(super) fn request_delete_saved_account(
        &mut self,
        acc: &crate::account_manager::AccountProfile,
    ) {
        self.delete_account_confirm
            .request_open(&acc.uin, &acc.display_name, &acc.subtitle());
    }

    /// Execute confirmed local saved-account deletion on the worker without UI-thread I/O.
    pub(super) fn submit_delete_saved_account(&mut self) {
        let Some(uin) = self.delete_account_confirm.begin_submit() else {
            return;
        };
        if let Some(tx) = WORKER_TX.get() {
            let _ = tx.send(WorkerCmd::DeleteSavedAccount { target_uin: uin });
            return;
        }
        let err = crate::account_manager::delete_saved_account(&uin)
            .err()
            .map(|e| e.to_string());
        self.delete_account_confirm.finish_result(&uin, err.clone());
        self.refresh_account_menu_accounts();
        if let Some(msg) = err {
            self.show_toast(format!("⚠️ {msg}"));
        } else {
            self.background_unread.remove(&uin);
            self.compose.clear_account(&uin);
        }
    }

    /// Switch the UI to another saved account without scanning a QR code again.
    pub(crate) fn switch_to_saved_account(&mut self, target_uin: String) {
        // Pending notes belong to the current account's database; flush before the switch.
        self.flush_group_note_pending();
        self.status_msg = self
            .t("Đang chuyển tài khoản…", "Switching account…")
            .into();
        if let Some(tx) = WORKER_TX.get() {
            let _ = tx.send(WorkerCmd::SwitchAccount { target_uin });
        }
    }

    /// Open the login screen to sign in one more account while keeping the current one.
    pub(crate) fn begin_add_account(&mut self) {
        if let Some(prev_tid) =
            self.threads.get(self.selected_thread_index).map(|t| t.id.clone())
        {
            if !prev_tid.is_empty() && !self.user_uin.is_empty() {
                self.save_current_draft();
            }
        }
        self.flush_group_note_pending();
        if let Err(e) = crate::account_manager::save_current_account_snapshot(&self.user_uin) {
            // Without a snapshot the current account could not be restored afterwards.
            let msg = if self.is_en() {
                format!("⚠️ Could not save current session: {e}")
            } else {
                format!("⚠️ Không lưu được phiên hiện tại: {e}")
            };
            self.show_toast(msg);
            self.pending_add_account_uin = None;
            return;
        }
        self.has_saved_credentials_cached = true;
        // Remember the current account so "Thoát thêm tài khoản" can return to it. No
        // Logout is sent (#103): `RequestQr` signs the worker session out in memory only,
        // and the saved snapshot keeps the account listening in the background.
        if !self.user_uin.is_empty() {
            self.pending_add_account_uin = Some(self.user_uin.clone());
        }
        self.editing_message = None;
        self.replying_to = None;
        self.input_message.clear();
        self.draft_map.clear();
        self.draft_reply_map.clear();
        self.draft_threads.clear();
        self.pending_retry_cids.clear();
        self.is_logged_in = false;
        self.user_name.clear();
        self.user_uin.clear();
        self.user_send2me_id.clear();
        self.syncing_history = false;
        crate::account_manager::set_active_uin("");
        self.doc_previews.clear();
        self.doc_preview_loading.clear();
        self.doc_preview_errors.clear();
        self.doc_viewer = None;
        self.clear_account_ram_caches();
        self.refresh_account_menu_accounts();
        self.threads.clear();
        self.selected_thread_index = 0;
        self.clear_pending_texture_uploads();
        self.login_tab = LoginTab::QrCode;
        self.login_in_progress = true;
        self.login_status_msg.clear();
        self.password_login_status = compose_state::PasswordLoginStatus::Idle;
        self.phone_input.clear();
        self.password_input.clear();
        self.set_qr_loading(
            self.t("Đang xin mã QR mới…", "Requesting a new QR code…")
                .into(),
        );
        self.status_msg = self
            .t(
                "Đang xin mã QR đăng nhập tài khoản mới…",
                "Requesting QR code for new account…",
            )
            .into();
        if let Some(tx) = WORKER_TX.get() {
            let _ = tx.send(WorkerCmd::RequestQr);
        }
    }

    /// Leave the add-account login screen and return to the account used before.
    fn exit_add_account(&mut self) {
        let Some(prev_uin) = self.pending_add_account_uin.take() else {
            return;
        };
        self.login_in_progress = false;
        self.login_status_msg.clear();
        self.password_input.clear();
        self.status_msg = self
            .t("Đã thoát thêm tài khoản", "Exited add-account flow")
            .into();
        if let Some(tx) = WORKER_TX.get() {
            let _ = tx.send(WorkerCmd::SwitchAccount {
                target_uin: prev_uin,
            });
        }
    }

    fn show_toast(&mut self, msg: impl Into<String>) {
        let raw = msg.into();
        let mask = self.should_mask_notifications();
        let (text, _) = prepare_toast_payload(
            self.app_locked,
            self.app_lock_config.hide_notifications_when_locked,
            raw.clone(),
            None,
            self.is_en(),
        );
        if !mask {
            self.status_msg = raw;
        }
        self.toast_notice = Some((text, std::time::Instant::now()));
        self.toast_reveal_path = None;
    }

    /// Toast with an "Mở thư mục" button that reveals `path` in the OS file manager.
    fn show_toast_with_reveal(&mut self, msg: impl Into<String>, path: String) {
        let (_, reveal) = prepare_toast_payload(
            self.app_locked,
            self.app_lock_config.hide_notifications_when_locked,
            String::new(),
            Some(path),
            self.is_en(),
        );
        self.show_toast(msg);
        self.toast_reveal_path = reveal;
    }

    /// Append prepared files strictly to the originating `(account_uin, thread_id)` queue,
    /// skipping duplicates and anything past the cap, then toast a summary.
    fn queue_attachments_for(
        &mut self,
        ctx: &egui::Context,
        account_uin: &str,
        thread_id: &str,
        op_id: u64,
        items: Vec<attachments::PreparedAttachment>,
        truncated: usize,
    ) {
        if account_uin != self.user_uin {
            return;
        }
        let outcome = if op_id != 0 {
            self.compose
                .complete_prep_with_ctx(ctx, op_id, &self.user_uin, items, truncated)
        } else {
            let synth_op = self.compose.begin_prep_op(account_uin, thread_id);
            self.compose
                .complete_prep_with_ctx(ctx, synth_op, &self.user_uin, items, truncated)
        };
        let Some((target, added, rejected)) = outcome else {
            return;
        };
        let active_tid = self
            .threads
            .get(self.selected_thread_index)
            .map(|t| t.id.as_str())
            .unwrap_or("");
        if added > 0 && target.thread_id == active_tid {
            self.composer_focus_pending = true;
        }
        let en = self.is_en();
        let total = self.compose.attachments_for(&target).len();
        let msg = match (added, rejected) {
            (0, 0) => tr(
                en,
                "Không có tập tin mới để đính kèm",
                "No new files to attach",
            )
            .to_string(),
            (a, 0) if target.thread_id != active_tid => {
                let tname = self
                    .threads
                    .iter()
                    .find(|t| t.id == target.thread_id)
                    .map(|t| t.name.as_str())
                    .unwrap_or(&target.thread_id);
                if en {
                    format!("Added {a} file(s) to {tname} ({total} queued)")
                } else {
                    format!("Đã thêm {a} tệp vào {tname} ({total} đang chờ)")
                }
            }
            (a, 0) if en => format!("Added {a} file(s) ({total} queued) — press Enter to send"),
            (a, 0) => format!("Đã thêm {a} tệp ({total} đang chờ) — nhấn Enter để gửi"),
            (a, r) if en => format!(
                "Added {a} file(s), skipped {r} over the {}-file limit",
                attachments::MAX_PENDING_ATTACHMENTS
            ),
            (a, r) => format!(
                "Đã thêm {a} tệp, bỏ qua {r} tệp vì vượt giới hạn {} tệp",
                attachments::MAX_PENDING_ATTACHMENTS
            ),
        };
        self.show_toast(msg);
    }

    /// Queue whatever the clipboard holds for the active conversation: copied files first
    /// (decoded on the worker), otherwise a raw bitmap.
    fn paste_clipboard_attachments(&mut self, ctx: &egui::Context) -> bool {
        let Some(tid) = self
            .threads
            .get(self.selected_thread_index)
            .map(|t| t.id.clone())
        else {
            return false;
        };
        let uin = self.user_uin.clone();
        let files = attachments::read_clipboard_file_list();
        if !files.is_empty() {
            if let Some(tx) = WORKER_TX.get() {
                let op_id = self.compose.begin_prep_op(&uin, &tid);
                let _ = tx.send(WorkerCmd::PrepareAttachments {
                    paths: files,
                    account_uin: uin,
                    thread_id: tid,
                    op_id,
                });
            }
            return true;
        }
        match read_clipboard_image_to_png() {
            Some((path, w, h, image)) => {
                let op_id = self.compose.begin_prep_op(&uin, &tid);
                self.queue_decoded_image_for(ctx, &uin, &tid, op_id, path, w, h, image);
                true
            }
            None => false,
        }
    }

    /// Queue an already-decoded image strictly into `(account_uin, thread_id)`'s attachment queue.
    #[allow(clippy::too_many_arguments)]
    fn queue_decoded_image_for(
        &mut self,
        ctx: &egui::Context,
        account_uin: &str,
        thread_id: &str,
        op_id: u64,
        path: std::path::PathBuf,
        width: u32,
        height: u32,
        image: egui::ColorImage,
    ) {
        if account_uin != self.user_uin {
            return;
        }
        let target_op = if op_id != 0 {
            op_id
        } else {
            self.compose.begin_prep_op(account_uin, thread_id)
        };
        if let Some((target, added)) = self.compose.complete_decoded_image_with_ctx(
            ctx,
            target_op,
            &self.user_uin,
            path,
            width,
            height,
            image,
        ) {
            let active_tid = self
                .threads
                .get(self.selected_thread_index)
                .map(|t| t.id.as_str())
                .unwrap_or("");
            if added && target.thread_id == active_tid {
                self.composer_focus_pending = true;
            }
            let en = self.is_en();
            let total = self.compose.attachments_for(&target).len();
            if added {
                self.show_toast(if en {
                    format!("Added 1 file ({total} queued) — press Enter to send")
                } else {
                    format!("Đã thêm 1 tệp ({total} đang chờ) — nhấn Enter để gửi")
                });
            }
        }
    }
}

fn settings_default_animation_speed() -> f32 {
    1.0
}

fn default_scroll_speed() -> f32 {
    2.2
}

pub(super) fn resolve_dark_mode(theme_mode: &str, ctx: &egui::Context) -> bool {
    match theme_mode {
        "light" => false,
        "system" => {
            if let Some(sys) = ctx.input(|i| i.raw.system_theme) {
                sys == egui::Theme::Dark
            } else {
                #[cfg(target_os = "windows")]
                {
                    detect_windows_os_dark_mode().unwrap_or(true)
                }
                #[cfg(not(target_os = "windows"))]
                {
                    true
                }
            }
        }
        _ => true,
    }
}

#[cfg(target_os = "windows")]
fn detect_windows_os_dark_mode() -> Option<bool> {
    /// Query HKCU\...\Personalize\AppsUseLightTheme without extra crate deps (0 = dark, 1 = light).
    type Hkey = isize;
    const HKEY_CURRENT_USER: Hkey = -0x7FFF_FFFF_isize; // 0x80000001
    const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            hkey: Hkey,
            lpSubKey: *const u16,
            lpValue: *const u16,
            dwFlags: u32,
            pdwType: *mut u32,
            pvData: *mut core::ffi::c_void,
            pcbData: *mut u32,
        ) -> i32;
    }
    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }
    let subkey = to_wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let val_name = to_wide("AppsUseLightTheme");
    let mut val: u32 = 1;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    // SAFETY: Stack pointers (`val`, `size`) and null-terminated UTF-16 buffers stay valid across synchronous Win32 API call.
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            val_name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut val as *mut u32).cast(),
            &mut size,
        )
    };
    if rc == 0 {
        Some(val == 0)
    } else {
        None
    }
}

/// Advance a thread's local read-point monotonically using visible numeric IDs,
/// falling back to the last non-empty message ID when no numeric ID exists.
pub(crate) fn advance_thread_read_point(thread: &mut Thread) -> Option<String> {
    let before = thread.unread.last_seen_id.clone();
    thread.unread.read_visible(&thread.messages);
    if thread.unread.last_seen_id.is_none() {
        if let Some(last_id) = thread
            .messages
            .iter()
            .rev()
            .find_map(|m| (!m.id.is_empty()).then(|| m.id.clone()))
        {
            thread.unread.last_seen_id = Some(last_id);
        }
    }
    if thread.unread.last_seen_id.is_some() {
        thread.unread.last_seen_id.clone()
    } else {
        before
    }
}

/// Filter incoming unread messages added to an existing thread after `merge_thread_into`.
///
/// Ignores outgoing/system messages, messages already present before merge, older backfilled
/// messages (`ts < old_max_ts`), non-orderable IDs when a read-point exists, and anything
/// at or behind `seen` (#146).
fn collect_fresh_incoming_unread<'a>(
    messages: &'a [ChatMessage],
    seen: &str,
    old_ids: &HashSet<String>,
    old_max_ts: i64,
) -> Vec<&'a ChatMessage> {
    messages
        .iter()
        .filter(|m| {
            if m.is_outgoing
                || m.kind == crate::message_model::MessageKind::System
                || !m.unread_policy.counts_unread()
            {
                return false;
            }
            if m.id.is_empty() || old_ids.contains(&m.id) {
                return false;
            }
            if old_max_ts > 0 && m.ts < old_max_ts {
                return false;
            }
            if seen.is_empty() {
                old_max_ts > 0 && m.ts > old_max_ts
            } else {
                crate::unread::compare_ids(&m.id, seen) == Some(std::cmp::Ordering::Greater)
            }
        })
        .collect()
}

fn tray_unread_message(message: &ChatMessage, seen: &str) -> bool {
    !message.id.is_empty()
        && !message.is_outgoing
        && message.kind != crate::message_model::MessageKind::System
        && message.unread_policy.counts_unread()
        && (seen.is_empty()
            || crate::unread::compare_ids(&message.id, seen) == Some(std::cmp::Ordering::Greater))
}

/// Message alerts already requested during the current stay in the tray.
#[cfg(any(windows, test))]
#[derive(Default)]
struct TrayMessageAlerts {
    delivered: HashSet<(String, String, String)>,
}

#[cfg(any(windows, test))]
impl TrayMessageAlerts {
    fn record(
        &mut self,
        account: &str,
        thread: &str,
        messages: &[ChatMessage],
        seen: &str,
        since_ms: i64,
    ) -> bool {
        let mut should_alert = false;
        for message in messages.iter().filter(|message| {
            tray_unread_message(message, seen)
                && crate::clock::normalize_ts_ms(message.ts) >= since_ms
        }) {
            should_alert |= self.delivered.insert((
                account.to_owned(),
                thread.to_owned(),
                message.id.clone(),
            ));
        }
        should_alert
    }
}

/// Count incoming messages newer than each thread's read-point.
///
/// Threads without a read-point, and message ids that cannot be ordered against it,
/// count as read: a freshly loaded history must not light up as unread (#1445).
fn unread_counts_from_read_points(threads: &[Thread]) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    for thread in threads {
        let Some(seen) = thread.unread.last_seen_id.as_deref().filter(|s| !s.is_empty()) else {
            continue;
        };
        let unread = thread
            .messages
            .iter()
            .filter(|m| {
                !m.is_outgoing
                    && crate::unread::compare_ids(&m.id, seen)
                        == Some(std::cmp::Ordering::Greater)
            })
            .count();
        if unread > 0 {
            counts.insert(thread.id.clone(), unread);
        }
    }
    counts
}


#[cfg(any(windows, test))]
pub fn tray_notification_body(mask_notifications: bool, body: &str) -> &str {
    if mask_notifications {
        "Bạn có thông báo mới"
    } else {
        body
    }
}

impl ZaloGuiApp {
    #[cfg(windows)]
    fn notify_windows_tray(&self) {
        self.notify_windows_tray_with_body(self.t("Bạn có tin nhắn mới", "You have new messages"));
    }

    /// Show a Windows tray balloon while leaving sound preference to the application chime.
    #[cfg(windows)]
    fn notify_windows_tray_with_body(&self, body: &str) {
        self.notify_windows_tray_with_count(body, self.unread_counts.values().sum());
    }

    /// Show a Windows tray balloon with an explicit unread count for Simple mode.
    #[cfg(windows)]
    fn notify_windows_tray_with_count(&self, body: &str, unread_count: usize) {
        if self.settings.tray_bubble_mode == TrayBubbleMode::Off {
            return;
        }
        if let Some(tray) = &self.windows_tray {
            let en = self.is_en();
            let effective = if self.settings.tray_bubble_mode == TrayBubbleMode::Simple {
                format_simple_tray_notification_i18n(unread_count, en)
            } else if self.should_mask_notifications() {
                tr(en, "Bạn có thông báo mới", "You have a new notification").to_string()
            } else {
                tray_notification_body(false, body).to_string()
            };
            if !tray.notify(&effective) {
                eprintln!("Windows did not accept the tray notification");
            }
        }
    }

    fn is_parked_in_windows_tray(&self) -> bool {
        #[cfg(windows)]
        {
            self.windows_tray.is_some()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    #[cfg(windows)]
    fn restore_windows_tray(&mut self, ctx: &egui::Context) {
        if let Some(tray) = self.windows_tray.take() {
            tray.restore_window();
            let hwnd = self.resolve_windows_hwnd();
            let is_fg = hwnd != 0 && win32_frameless::restore_and_focus_window(hwnd);
            if self.app_locked {
                self.app_lock_ui.focus_requested = true;
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            if !is_fg {
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            self.win_post_notify_action.schedule(true);
            ctx.request_repaint();
            ensure_cjk_font(ctx, thread_texts(&self.threads));
        }
    }

    #[cfg(windows)]
    fn update_windows_close(&mut self, ctx: &egui::Context) {
        use windows_tray::Action;
        let action = self
            .windows_tray
            .as_ref()
            .and_then(windows_tray::Tray::take_action);
        match action {
            Some(Action::Open) if !self.allow_quit => self.restore_windows_tray(ctx),
            Some(Action::ExplorerRestarted)
                if !self.allow_quit
                    && !self.windows_tray.as_ref().is_some_and(windows_tray::Tray::register) =>
            {
                self.restore_windows_tray(ctx);
                let msg = self
                    .t(
                        "Không thể khôi phục biểu tượng khay hệ thống.",
                        "Could not restore system tray icon.",
                    )
                    .to_string();
                self.show_toast(msg);
            }
            _ => {}
        }
        if crate::single_instance::take_show_request()
            && !self.allow_quit
            && action != Some(Action::Quit)
        {
            if self.startup_hide_state.is_active() {
                let hwnd = self.resolve_windows_hwnd();
                let orig_ex = self.startup_orig_ex_style.take();
                self.startup_hide_state = StartupHideState::Inactive;
                win32_frameless::abort_startup_stealth(hwnd, orig_ex);
                let is_fg = hwnd != 0 && win32_frameless::restore_and_focus_window(hwnd);
                if self.app_locked {
                    self.app_lock_ui.focus_requested = true;
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                if !is_fg {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                self.win_post_notify_action.schedule(true);
                ctx.request_repaint();
            } else if self.windows_tray.is_some() {
                self.restore_windows_tray(ctx);
            } else {
                if self.app_locked {
                    self.app_lock_ui.focus_requested = true;
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
        }

        if self.startup_hide_state.advance_first_frame() {
            ctx.request_repaint();
            return;
        }
        if matches!(self.startup_hide_state, StartupHideState::ReadyToPark { .. }) {
            let hwnd = self.resolve_windows_hwnd();
            if self.windows_tray.is_some() || self.allow_quit {
                let orig_ex = self.startup_orig_ex_style.take();
                self.startup_hide_state = StartupHideState::Inactive;
                win32_frameless::abort_startup_stealth(hwnd, orig_ex);
            } else {
                win32_frameless::clear_startup_stealth_guard(hwnd);
                match windows_tray::Tray::new_with_ex_style(ctx, hwnd, self.startup_orig_ex_style) {
                    Ok(tray) => {
                        win32_frameless::set_window_cloaked(hwnd, false);
                        self.windows_tray = Some(tray);
                        self.startup_hide_state = StartupHideState::Inactive;
                        self.startup_orig_ex_style = None;
                        self.incoming_popup = None;
                        self.win_post_notify_action = WinPostNotifyAction::None;
                        self.try_trigger_lock(ctx);
                    }
                    Err(err) => {
                        if self.startup_hide_state.record_retry_or_exhaust() {
                            win32_frameless::rearm_startup_stealth_guard(hwnd);
                            ctx.request_repaint_after(Duration::from_millis(500));
                        } else {
                            crate::logger::log_error("gui::windows_tray", &err.to_string());
                            let orig_ex = self.startup_orig_ex_style.take();
                            win32_frameless::abort_startup_stealth(hwnd, orig_ex);
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }
                    }
                }
            }
        }

        let (close_requested, ctrl_q, now_ui) = ctx.input(|i| {
            (
                i.viewport().close_requested(),
                i.modifiers.ctrl && i.key_pressed(Key::Q),
                i.time,
            )
        });
        let quit = self.allow_quit || action == Some(Action::Quit) || ctrl_q;
        if close_requested && !self.windows_quit_ready {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        if !self.windows_quit_ready && (quit || close_requested) {
            match windows_close_action(quit, self.settings.close_to_tray, self.active_call.is_some())
            {
                WindowsCloseAction::Quit => self.begin_windows_quit(ctx),
                WindowsCloseAction::Minimize => {
                    self.try_trigger_lock(ctx);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
                WindowsCloseAction::Park if self.windows_tray.is_none() => {
                    let hwnd = self.resolve_windows_hwnd();
                    match windows_tray::Tray::new(ctx, hwnd) {
                        Ok(tray) => {
                            self.windows_tray = Some(tray);
                            self.incoming_popup = None;
                            self.win_post_notify_action = WinPostNotifyAction::None;
                            self.try_trigger_lock(ctx);
                        }
                        Err(err) => {
                            crate::logger::log_error("gui::windows_tray", &err.to_string());
                            eprintln!("Could not create Windows tray icon: {err}");
                            let msg = self
                                .t(
                                    "Không thể tạo biểu tượng khay hệ thống.",
                                    "Could not create system tray icon.",
                                )
                                .to_string();
                            self.show_toast(msg);
                        }
                    }
                }
                WindowsCloseAction::Park => {}
            }
        }
        if self
            .windows_quit_deadline_secs
            .is_some_and(|deadline| now_ui >= deadline)
        {
            self.finish_windows_quit(ctx);
        }
    }

    /// Begin Windows app shutdown with best-effort call cleanup and bounded settings flush.
    #[cfg(windows)]
    fn begin_windows_quit(&mut self, ctx: &egui::Context) {
        if self.windows_quit_deadline_secs.is_some() {
            return;
        }
        self.allow_quit = true;
        if let Some(tx) = WORKER_TX.get() {
            let _ = tx.send(WorkerCmd::EndCall);
        }
        self.settings.save();
        if worker::flush_app_settings() {
            let timeout_secs = 2.0_f64;
            let now_ui = ctx.input(|i| i.time);
            self.windows_quit_deadline_secs = Some(now_ui + timeout_secs);
            ctx.request_repaint_after(Duration::from_secs_f64(timeout_secs));
        } else {
            self.finish_windows_quit(ctx);
        }
    }

    #[cfg(windows)]
    fn finish_windows_quit(&mut self, ctx: &egui::Context) {
        self.windows_quit_deadline_secs = None;
        self.windows_quit_ready = true;
        if !self.settings.remember_login {
            crate::session::set_remember_login(false);
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        ctx.request_repaint();
    }

    /// Closing the window hides it to the tray (or macOS Dock) instead of quitting when enabled.
    fn hides_to_tray(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            // winit cannot hide a window on Wayland (set_visible is a no-op), so X must quit there.
            self.settings.close_to_tray
                && self.tray.is_some()
                && tray::host_online()
                && std::env::var_os("WAYLAND_DISPLAY").is_none()
        }
        #[cfg(windows)]
        {
            self.settings.close_to_tray && self.active_call.is_none()
        }
        #[cfg(target_os = "macos")]
        {
            self.settings.close_to_tray
        }
        #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
        {
            false
        }
    }

    /// A pending "Thoát" from the tray menu.
    #[cfg(not(windows))]
    fn take_tray_quit_request(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            tray::take_quit_request()
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }
}


#[cfg(any(windows, test))]
#[derive(Debug, PartialEq, Eq)]
pub enum WindowsCloseAction {
    Quit,
    Minimize,
    Park,
}

#[cfg(any(windows, test))]
pub fn windows_close_action(quit: bool, close_to_tray: bool, active_call: bool) -> WindowsCloseAction {
    if quit || !close_to_tray {
        WindowsCloseAction::Quit
    } else if active_call {
        WindowsCloseAction::Minimize
    } else {
        WindowsCloseAction::Park
    }
}

#[cfg(test)]
mod tray_bubble_tests {
    use super::*;

    #[test]
    fn tray_bubble_mode_serde_roundtrip() {
        for (mode, expected) in [
            (TrayBubbleMode::Full, "\"full\""),
            (TrayBubbleMode::Simple, "\"simple\""),
            (TrayBubbleMode::Off, "\"off\""),
        ] {
            let json = serde_json::to_string(&mode).unwrap();
            assert_eq!(json, expected);
            let parsed: TrayBubbleMode = serde_json::from_str(&json).unwrap();
            assert_eq!(parsed, mode);
        }
    }

    #[test]
    fn simple_tray_notification_formats_unread_count() {
        assert_eq!(format_simple_tray_notification(0), "Có 1 tin nhắn mới");
        assert_eq!(format_simple_tray_notification(1), "Có 1 tin nhắn mới");
        assert_eq!(format_simple_tray_notification(5), "Có 5 tin nhắn mới");
    }

    #[test]
    fn app_settings_tray_defaults_and_roundtrip() {
        let legacy: AppSettings = serde_json::from_str("{}").unwrap();
        assert!(legacy.close_to_tray);
        assert_eq!(legacy.tray_bubble_mode, TrayBubbleMode::Full);

        let custom = AppSettings {
            close_to_tray: false,
            tray_bubble_mode: TrayBubbleMode::Simple,
            ..AppSettings::default()
        };
        let raw = serde_json::to_string(&custom).unwrap();
        let parsed: AppSettings = serde_json::from_str(&raw).unwrap();
        assert!(!parsed.close_to_tray);
        assert_eq!(parsed.tray_bubble_mode, TrayBubbleMode::Simple);
    }

    #[test]
    fn push_thread_chat_notification_respects_tray_bubble_mode() {
        let thread = Thread {
            id: "thread-1".into(),
            name: "Alice".into(),
            ..Default::default()
        };
        let textures = HashMap::new();
        let mut loading = HashSet::new();
        let failed = HashMap::new();

        // Off mode suppresses popup and banner.
        let mut popup = None;
        let mut banners = Vec::new();
        push_thread_chat_notification(
            &thread,
            "Alice",
            "Secret text",
            3,
            false,
            TrayBubbleMode::Off,
            &textures,
            &mut loading,
            &failed,
            &mut popup,
            &mut banners,
        );
        assert!(popup.is_none());
        assert!(banners.is_empty());

        // Simple mode hides sender/content and reports only the count.
        let mut popup = None;
        let mut banners = Vec::new();
        push_thread_chat_notification(
            &thread,
            "Alice",
            "Secret text",
            3,
            false,
            TrayBubbleMode::Simple,
            &textures,
            &mut loading,
            &failed,
            &mut popup,
            &mut banners,
        );
        let p = popup.expect("simple mode should populate popup");
        assert_eq!(p.sender_name, "ctdozlite");
        assert_eq!(p.preview_text, "Có 3 tin nhắn mới");
        assert_eq!(
            banners,
            vec![("ctdozlite".to_string(), "Có 3 tin nhắn mới".to_string())]
        );

        // Full mode preserves sender and preview text.
        let mut popup = None;
        let mut banners = Vec::new();
        push_thread_chat_notification(
            &thread,
            "Alice",
            "Xin chào",
            2,
            false,
            TrayBubbleMode::Full,
            &textures,
            &mut loading,
            &failed,
            &mut popup,
            &mut banners,
        );
        let p = popup.expect("full mode should populate popup");
        assert_eq!(p.sender_name, "Alice");
        assert!(p.preview_text.contains("Xin chào"));
        assert_eq!(banners.len(), 1);
    }

    fn wheel_sum_for_hz(hz: usize) -> f32 {
        let mut st = SmoothWheelState::default();
        let dt = 1.0_f64 / (hz as f64);
        let mut t = 10.0_f64;
        let mut total_y = 0.0_f32;
        let mut raw = egui::RawInput {
            time: Some(t),
            events: vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: Vec2::new(0.0, 3.0),
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let mut keep = st.process_raw_input(&mut raw, 1.0, true);
        for ev in &raw.events {
            if let egui::Event::MouseWheel { unit, delta, .. } = ev {
                assert_eq!(*unit, egui::MouseWheelUnit::Point);
                total_y += delta.y;
            }
        }
        let mut frames = 0;
        while keep && frames < 1000 {
            t += dt;
            frames += 1;
            let mut next = egui::RawInput {
                time: Some(t),
                events: Vec::new(),
                ..Default::default()
            };
            keep = st.process_raw_input(&mut next, 1.0, true);
            for ev in &next.events {
                if let egui::Event::MouseWheel { unit, delta, .. } = ev {
                    assert_eq!(*unit, egui::MouseWheelUnit::Point);
                    total_y += delta.y;
                }
            }
        }
        assert!(!keep, "smooth wheel must settle to idle cleanly");
        total_y
    }

    #[test]
    fn smooth_wheel_conserves_distance_across_refresh_rates_and_cancels_on_reversal() {
        let d60 = wheel_sum_for_hz(60);
        let d240 = wheel_sum_for_hz(240);
        assert!((d60 - 132.0).abs() < 0.01, "60Hz total={d60}");
        assert!((d240 - 132.0).abs() < 0.01, "240Hz total={d240}");

        let mut st = SmoothWheelState::default();
        let mut up = egui::RawInput {
            time: Some(1.0),
            events: vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: Vec2::new(0.0, 3.0),
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        assert!(st.process_raw_input(&mut up, 1.0, true));

        let mut down = egui::RawInput {
            time: Some(1.004),
            events: vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: Vec2::new(0.0, -1.0),
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        st.process_raw_input(&mut down, 1.0, true);
        let step_y: f32 = down
            .events
            .iter()
            .filter_map(|e| match e {
                egui::Event::MouseWheel { delta, .. } => Some(delta.y),
                _ => None,
            })
            .sum();
        assert!(step_y < 0.0, "reversal must cancel opposite momentum immediately");
    }

    #[test]
    fn bounded_cache_insert_and_prune_enforce_caps_and_preserve_keep_key() {
        let mut map: HashMap<String, usize> = HashMap::new();
        for i in 0..25 {
            bounded_cache_insert(&mut map, format!("k{i}"), i, 8);
            assert!(map.len() <= 8, "cache exceeded cap after insert {i}");
        }
        assert_eq!(map.get("k24"), Some(&24));

        let prev_len = map.len();
        bounded_cache_insert(&mut map, "k24".into(), 999, 8);
        assert_eq!(map.len(), prev_len);
        assert_eq!(map.get("k24"), Some(&999));

        for i in 100..115 {
            map.insert(format!("overflow{i}"), i);
        }
        prune_cache_map(&mut map, "k24", 8);
        assert!(map.len() <= 8);
        assert_eq!(map.get("k24"), Some(&999));

        bounded_cache_insert(&mut map, "only".into(), 1, 1);
        assert_eq!(map.len(), 1);
        assert_eq!(map.get("only"), Some(&1));

        bounded_cache_insert(&mut map, "none".into(), 0, 0);
        assert!(map.is_empty());
    }

    #[test]
    fn windows_explorer_select_arg_quotes_commas_normalizes_slashes_and_rejects_unsafe() {
        assert_eq!(
            format_windows_explorer_select_arg(r"C:\Users\Alice\Downloads\a, b, c.pdf").as_deref(),
            Some(r#"/select,"C:\Users\Alice\Downloads\a, b, c.pdf""#)
        );
        assert_eq!(
            format_windows_explorer_select_arg("C:/dir,with,commas/photo.png").as_deref(),
            Some(r#"/select,"C:\dir,with,commas\photo.png""#)
        );
        assert_eq!(
            format_windows_explorer_select_arg(r"C:\folder,1\").as_deref(),
            Some(r#"/select,"C:\folder,1""#)
        );
        assert_eq!(
            format_windows_explorer_select_arg(r"C:\").as_deref(),
            Some(r#"/select,"C:\""#)
        );
        assert_eq!(format_windows_explorer_select_arg(""), None);
        assert_eq!(format_windows_explorer_select_arg("   "), None);
        assert_eq!(
            format_windows_explorer_select_arg(r#"C:\bad"quote\file.txt"#),
            None
        );
        assert_eq!(
            format_windows_explorer_select_arg("C:\\bad\0null\\file.txt"),
            None
        );
        assert_eq!(
            format_windows_explorer_select_arg("C:\\bad\nnewline\\file.txt"),
            None
        );
    }

    #[test]
    fn app_settings_send_hd_images_defaults_false_and_roundtrips() {
        let legacy: AppSettings = serde_json::from_str("{}").unwrap();
        assert!(!legacy.send_hd_images);

        let hd = AppSettings {
            send_hd_images: true,
            ..AppSettings::default()
        };
        let raw = serde_json::to_string(&hd).unwrap();
        let parsed: AppSettings = serde_json::from_str(&raw).unwrap();
        assert!(parsed.send_hd_images);
    }

    #[test]
    fn select_stranger_probe_ids_filters_and_prioritizes_bounded_batch() {
        let mk = |id: &str, name: &str, is_group: bool, ts: Option<i64>, is_oa: Option<bool>| {
            let mut t = Thread {
                id: id.into(),
                name: name.into(),
                is_group,
                ..Default::default()
            };
            t.presentation.is_oa = is_oa;
            if let Some(ts_val) = ts {
                t.messages.push(ChatMessage {
                    id: format!("m_{id}"),
                    ts: ts_val,
                    ..Default::default()
                });
            }
            t
        };
        let mut cloud_t = mk("cloud", "Cloud của tôi (Lưu trữ)", false, Some(950), None);
        cloud_t.presentation.is_cloud = true;
        let threads = vec![
            mk("self", "Me", false, Some(900), None),
            cloud_t,
            mk("grp", "Dev Group", true, Some(960), None),
            mk("oa1", "Zalo", false, Some(970), Some(true)),
            mk("fr1", "Friend", false, Some(980), None),
            mk("cached", "Known Stranger", false, Some(990), None),
            mk("inflight", "Checking", false, Some(995), None),
            mk("done", "Already Probed", false, Some(999), None),
            mk("empty_nonprio", "Idle", false, None, None),
            mk("s_old", "Old Stranger", false, Some(100), None),
            mk("s_new", "New Stranger", false, Some(500), None),
            mk("s_live_empty", "Live Ping", false, None, None),
        ];
        let friends: HashSet<String> = ["fr1".into()].into_iter().collect();
        let mut statuses = HashMap::new();
        statuses.insert("cached".into(), crate::chat::FriendshipStatus::Stranger);
        let checking: HashSet<String> = ["inflight".into()].into_iter().collect();
        let probed: HashSet<String> = ["done".into()].into_iter().collect();
        let prio: HashSet<String> = ["s_live_empty".into()].into_iter().collect();

        let probe_state = StrangerProbeState {
            friend_ids: &friends,
            my_uin: "self",
            status_map: &statuses,
            checking: &checking,
            probed: &probed,
        };
        let picked = select_stranger_probe_ids(&threads, &probe_state, Some(&prio), 2);
        assert_eq!(picked, vec!["s_live_empty", "s_new"]);
    }

    #[test]
    fn i18n_notification_and_call_helpers_support_english() {
        assert_eq!(format_simple_tray_notification_i18n(1, true), "1 new message");
        assert_eq!(format_simple_tray_notification_i18n(4, true), "4 new messages");
        assert_eq!(
            incoming_call_status_text(true, "Alice", false, true),
            "📲 Incoming call — unlock to view & answer"
        );
        assert_eq!(
            incoming_call_status_text(false, "Alice", true, true),
            "📲 Incoming video call from Alice…"
        );
    }

    #[test]
    fn win_post_notify_action_defers_activation_and_never_downgrades() {
        let mut action = WinPostNotifyAction::None;
        assert_eq!(action.step(), WinPostNotifyStep::Idle);

        action.schedule(false);
        assert_eq!(
            action.step(),
            WinPostNotifyStep::WaitFrame {
                unminimize_now: false
            }
        );
        assert_eq!(action.step(), WinPostNotifyStep::RefreshWglOnly);
        assert_eq!(action.step(), WinPostNotifyStep::Idle);

        action.schedule(true);
        action.schedule(false);
        assert_eq!(
            action.step(),
            WinPostNotifyStep::WaitFrame {
                unminimize_now: true
            }
        );
        assert_eq!(action.step(), WinPostNotifyStep::ActivateAndRefresh);
        assert_eq!(action.step(), WinPostNotifyStep::Idle);
    }

    #[test]
    fn wgl_proc_addr_validation_rejects_msdn_error_sentinels() {
        for sentinel in [0usize, 1, 2, 3, usize::MAX] {
            assert!(!is_valid_wgl_proc_addr(sentinel));
        }
        assert!(is_valid_wgl_proc_addr(0x7ff8_1234_5678usize));
    }

    #[test]
    fn app_settings_auto_start_hidden_defaults_false_and_roundtrips() {
        let legacy: AppSettings = serde_json::from_str("{}").unwrap();
        assert!(!legacy.auto_start_hidden);

        let enabled = AppSettings {
            auto_start_hidden: true,
            ..AppSettings::default()
        };
        let raw = serde_json::to_string(&enabled).unwrap();
        let parsed: AppSettings = serde_json::from_str(&raw).unwrap();
        assert!(parsed.auto_start_hidden);
    }

    #[test]
    fn startup_hide_state_waits_one_frame_and_bounds_tray_retries() {
        let mut state = StartupHideState::AwaitFirstPresent;
        assert!(state.is_active());
        assert!(state.advance_first_frame());
        assert_eq!(state, StartupHideState::ReadyToPark { retries: 0 });
        assert!(!state.advance_first_frame());

        for expected in 1..=StartupHideState::MAX_TRAY_RETRIES {
            assert!(state.record_retry_or_exhaust());
            assert_eq!(state, StartupHideState::ReadyToPark { retries: expected });
        }
        assert!(!state.record_retry_or_exhaust());
        assert_eq!(state, StartupHideState::Inactive);
        assert!(!state.is_active());
    }
}

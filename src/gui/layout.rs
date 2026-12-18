//! Pure responsive layout geometry helpers for ctdozlite desktop workspace.

use eframe::egui::{Pos2, Rect, Vec2};

pub const CHAT_READING_COLUMN_MAX_W: f32 = 840.0;
pub const SINGLE_PANE_MAX_W: f32 = 540.0;
pub const COMPACT_RAIL_MAX_W: f32 = 620.0;
pub const COMPACT_DRAWER_MAX_W: f32 = 880.0;
pub const MIN_CONVERSATION_WITH_DOCKED_DRAWER: f32 = 420.0;

#[derive(Debug, Clone, PartialEq)]
pub struct PaneAllocation {
    pub single_pane: bool,
    pub show_nav_rail: bool,
    pub nav_rail_w: f32,
    pub show_sidebar: bool,
    pub sidebar_is_rail: bool,
    pub sidebar_min_w: f32,
    pub sidebar_max_w: f32,
    pub sidebar_default_w: f32,
    pub show_conversation: bool,
    pub conversation_w: f32,
    pub drawer_w: f32,
    pub dock_info_drawer: bool,
    pub overlay_info_drawer: bool,
}

/// Computes drawer panel width bounded cleanly to the active viewport width.
pub fn compute_drawer_width(viewport_w: f32) -> f32 {
    let vw = if viewport_w.is_finite() {
        viewport_w.max(240.0)
    } else {
        1000.0
    };
    let raw = if vw < COMPACT_DRAWER_MAX_W {
        (vw * 0.85).clamp(240.0, 340.0)
    } else {
        (vw * 0.27).clamp(276.0, 340.0)
    };
    raw.min((vw - 16.0).max(200.0))
}

/// Returns `true` only when docking the info drawer leaves at least `420 px` for chat.
pub fn should_dock_info_drawer(remaining_after_sidebar: f32, drawer_w: f32) -> bool {
    remaining_after_sidebar.is_finite()
        && drawer_w.is_finite()
        && remaining_after_sidebar - drawer_w >= MIN_CONVERSATION_WITH_DOCKED_DRAWER
}

/// Allocates responsive panes from viewport width and preserves `preferred_sidebar_w`.
pub fn compute_pane_allocation(
    viewport_w: f32,
    preferred_sidebar_w: f32,
    sidebar_collapsed: bool,
    info_drawer_open: bool,
    narrow_showing_chat: bool,
) -> PaneAllocation {
    let vw = if viewport_w.is_finite() {
        viewport_w.max(300.0)
    } else {
        1000.0
    };
    let pref_sidebar = if preferred_sidebar_w.is_finite() {
        preferred_sidebar_w.clamp(200.0, 420.0)
    } else {
        300.0
    };
    let drawer_w = compute_drawer_width(vw);
    let single_pane = vw < SINGLE_PANE_MAX_W;
    if single_pane {
        let show_conversation = narrow_showing_chat;
        return PaneAllocation {
            single_pane: true,
            show_nav_rail: false,
            nav_rail_w: 0.0,
            show_sidebar: !show_conversation,
            sidebar_is_rail: false,
            sidebar_min_w: vw,
            sidebar_max_w: vw,
            sidebar_default_w: vw,
            show_conversation,
            conversation_w: if show_conversation { vw } else { 0.0 },
            drawer_w,
            dock_info_drawer: false,
            overlay_info_drawer: info_drawer_open && show_conversation,
        };
    }

    let is_compact_rail = vw < COMPACT_RAIL_MAX_W;
    let nav_rail_w = if is_compact_rail { 52.0 } else { 62.0 };
    let sidebar_is_rail = is_compact_rail || sidebar_collapsed;
    let (sidebar_min_w, sidebar_max_w, sidebar_default_w) = if sidebar_is_rail {
        (68.0, 68.0, 68.0)
    } else {
        let min_w = (vw * 0.25).clamp(200.0, 240.0);
        let max_w = (vw - nav_rail_w - 320.0).clamp(min_w, 420.0);
        let def_w = pref_sidebar.clamp(min_w, max_w);
        (min_w, max_w, def_w)
    };
    let remaining_after_sidebar = (vw - nav_rail_w - sidebar_default_w).max(0.0);
    let dock_info_drawer = info_drawer_open
        && vw >= COMPACT_DRAWER_MAX_W
        && should_dock_info_drawer(remaining_after_sidebar, drawer_w);
    let overlay_info_drawer = info_drawer_open && !dock_info_drawer;
    let conversation_w = if dock_info_drawer {
        (remaining_after_sidebar - drawer_w).max(0.0)
    } else {
        remaining_after_sidebar
    };

    PaneAllocation {
        single_pane: false,
        show_nav_rail: true,
        nav_rail_w,
        show_sidebar: true,
        sidebar_is_rail,
        sidebar_min_w,
        sidebar_max_w,
        sidebar_default_w,
        show_conversation: true,
        conversation_w,
        drawer_w,
        dock_info_drawer,
        overlay_info_drawer,
    }
}

/// Returns the bounded `<= 840 px` reading column width for messages and composer bars.
pub fn reading_column_width(avail_w: f32) -> f32 {
    if !avail_w.is_finite() || avail_w <= 0.0 {
        return CHAT_READING_COLUMN_MAX_W;
    }
    avail_w.min(CHAT_READING_COLUMN_MAX_W)
}

/// Centers a reading column up to `840 px` wide inside `avail`.
pub fn centered_reading_column_rect(avail: Rect) -> Rect {
    let col_w = reading_column_width(avail.width()).min(avail.width().max(1.0));
    let x_pad = ((avail.width() - col_w) * 0.5).max(0.0);
    Rect::from_min_max(
        Pos2::new(avail.left() + x_pad, avail.top()),
        Pos2::new(avail.left() + x_pad + col_w, avail.bottom()),
    )
}

/// Computes horizontal side padding needed to center a `<= 840 px` column inside `avail_w`.
pub fn reading_column_side_padding(avail_w: f32) -> f32 {
    if !avail_w.is_finite() || avail_w <= CHAT_READING_COLUMN_MAX_W {
        return 0.0;
    }
    ((avail_w - CHAT_READING_COLUMN_MAX_W) * 0.5).max(0.0)
}

/// Computes bounded height for the sticker picker drawer so stream + composer remain usable.
pub fn compute_sticker_picker_height(avail_h: f32) -> f32 {
    if !avail_h.is_finite() || avail_h <= 0.0 {
        return 160.0;
    }
    let ceiling = (avail_h - 140.0).max(96.0);
    (avail_h * 0.36).clamp(108.0, 240.0).min(ceiling).max(84.0)
}

/// Computes `(show_label, button_width)` for the composer submit button so label and width stay coupled.
pub fn compute_composer_send_metrics(
    chat_w: f32,
    is_edit_mode: bool,
    label: &str,
) -> (bool, f32) {
    let cw = if chat_w.is_finite() { chat_w } else { 600.0 };
    if is_edit_mode {
        let min_edit_w = if label.chars().count() >= 10 { 112.0 } else { 96.0 };
        return (true, min_edit_w);
    }
    if cw < 420.0 {
        (false, 38.0)
    } else {
        let w = if label.chars().count() >= 4 { 78.0 } else { 70.0 };
        (true, w)
    }
}

/// Returns how many leading toolbar buttons fit cleanly before an overflow `⋯` trigger is needed.
pub fn compute_toolbar_visible_count(
    avail_w: f32,
    btn_w: f32,
    gap: f32,
    total_buttons: usize,
) -> usize {
    if total_buttons == 0 {
        return 0;
    }
    let aw = if avail_w.is_finite() { avail_w.max(0.0) } else { 400.0 };
    let step = (btn_w + gap).max(1.0);
    let all_w = total_buttons as f32 * btn_w + (total_buttons.saturating_sub(1) as f32) * gap;
    if all_w <= aw + 0.5 {
        return total_buttons;
    }
    let reserve_overflow = btn_w + gap;
    let rem = (aw - reserve_overflow).max(0.0);
    let max_fit = total_buttons.saturating_sub(1).max(1) as f32;
    ((rem + gap) / step).floor().clamp(1.0, max_fit.max(1.0)) as usize
}

/// Computes `(max_bubble_width, max_text_width)` after deducting the incoming avatar gutter when needed.
pub fn compute_bubble_widths(avail_w: f32, is_outgoing: bool) -> (f32, f32) {
    let gutter = if is_outgoing { 4.0 } else { 36.0 };
    let usable = (avail_w - gutter - 8.0).max(96.0);
    let max_bubble = (usable * 0.74)
        .clamp(110.0_f32.min(usable), 540.0)
        .min(usable);
    let max_text = (max_bubble - 24.0).max(72.0_f32.min(max_bubble));
    (max_bubble, max_text)
}

/// Scales media to fit within `(max_w, max_h)` while preserving native aspect ratio and reporting if extreme ratios need crop.
pub fn fit_media_preserving_aspect(
    src: Vec2,
    max_w: f32,
    max_h: f32,
    min_click_dim: f32,
    allow_upscale: bool,
) -> (Vec2, bool) {
    let sw = src.x.max(1.0);
    let sh = src.y.max(1.0);
    let mw = max_w.max(24.0);
    let mh = max_h.max(24.0);

    let fit_scale = (mw / sw).min(mh / sh);
    let mut scale = if allow_upscale {
        fit_scale
    } else {
        fit_scale.min(1.0)
    };

    let min_side = (sw * scale).min(sh * scale);
    if min_side < min_click_dim {
        let lift = min_click_dim / min_side.max(0.01);
        let max_safe_scale = fit_scale;
        scale = (scale * lift).min(max_safe_scale);
    }

    let w = (sw * scale).round().clamp(1.0, mw.max(1.0));
    let h = (sh * scale).round().clamp(1.0, mh.max(1.0));
    let floor_dim = min_click_dim.min(mw).min(mh).min(48.0);
    if w < floor_dim {
        return (Vec2::new(floor_dim, h), true);
    }
    if h < floor_dim {
        return (Vec2::new(w, floor_dim), true);
    }
    (Vec2::new(w, h), false)
}

/// Computes exact pixels reserved on the right side of a sidebar row header (time, lock, pin, mute).
pub fn compute_thread_row_reserved_right(
    time_w: f32,
    is_pinned: bool,
    is_muted: bool,
    is_locked: bool,
) -> f32 {
    if !time_w.is_finite() || time_w <= 0.0 {
        return 14.0;
    }
    let lock_w = if is_locked { 16.0 } else { 0.0 };
    let pin_w = if is_pinned { 16.0 } else { 0.0 };
    let mute_w = if is_muted { 16.0 } else { 0.0 };
    9.0 + time_w + 10.0 + lock_w + pin_w + mute_w + 6.0
}

/// Pill width for an unread count including `"99+"`.
pub fn unread_badge_width(count: usize) -> f32 {
    if count == 0 {
        0.0
    } else if count > 99 {
        30.0
    } else if count >= 10 {
        24.0
    } else {
        18.0
    }
}

/// Pill width for a reaction unread badge including heart icon and `"99+"`.
pub fn reaction_badge_width(count: usize) -> f32 {
    if count == 0 {
        0.0
    } else if count > 99 {
        36.0
    } else if count >= 10 {
        29.0
    } else {
        24.0
    }
}

/// Total horizontal pixels reserved on line 2 of a thread row for unread, reaction, and draft pills.
pub fn compute_thread_preview_reserved_right(
    unread_count: usize,
    react_count: usize,
    has_draft: bool,
    draft_label_w: f32,
) -> f32 {
    let badge_w = unread_badge_width(unread_count);
    let react_w = reaction_badge_width(react_count);
    let gap_between = if badge_w > 0.0 && react_w > 0.0 { 6.0 } else { 0.0 };
    let draft_w = if has_draft {
        draft_label_w.max(36.0) + 18.0
    } else {
        0.0
    };
    badge_w + react_w + gap_between + draft_w + 14.0
}

/// Computes target logical window size for `expand_window_from_narrow`, clamped to monitor work area.
pub fn compute_expanded_window_size(
    current_logical: Vec2,
    pixels_per_point: f32,
    monitor_work_logical: Option<Vec2>,
) -> Vec2 {
    let ppp = if pixels_per_point.is_finite() {
        pixels_per_point.clamp(1.0, 4.0)
    } else {
        1.0
    };
    let mut target = Vec2::new(
        current_logical.x.max(1000.0),
        current_logical.y.max(640.0),
    );
    if let Some(max_w_h) = monitor_work_logical {
        let usable_w = (max_w_h.x / ppp.min(1.0)).max(320.0);
        let usable_h = (max_w_h.y / ppp.min(1.0)).max(240.0);
        target.x = target.x.min(usable_w);
        target.y = target.y.min(usable_h);
    }
    target
}

/// Computes responsive left rail width for Contacts/Feed; returns `None` when the viewport is
/// too narrow (`< 680px`) to keep a comfortable main pane side by side.
pub fn compute_social_rail_width(viewport_w: f32) -> Option<f32> {
    if !viewport_w.is_finite() || viewport_w < 680.0 {
        None
    } else {
        Some((viewport_w * 0.28).clamp(210.0, 290.0))
    }
}

/// Layout metrics for the Settings modal across desktop and narrow (<560px / <400px) windows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SettingsModalMetrics {
    pub win_w: f32,
    pub win_h: f32,
    pub sidebar_w: Option<f32>,
    pub pad_x: f32,
    pub content_w: f32,
    pub card_w: f32,
}

/// Compute responsive Settings modal geometry; collapses side nav to a stacked header below `560px`.
pub fn compute_settings_modal_metrics(screen_size: Vec2) -> SettingsModalMetrics {
    let sw = if screen_size.x.is_finite() && screen_size.x > 0.0 {
        screen_size.x
    } else {
        1000.0
    };
    let sh = if screen_size.y.is_finite() && screen_size.y > 0.0 {
        screen_size.y
    } else {
        700.0
    };
    let win_w = (sw * 0.90)
        .min((sw - 12.0).max(240.0))
        .clamp(240.0, 780.0);
    let win_h = (sh * 0.88)
        .min((sh - 12.0).max(240.0))
        .clamp(240.0, 600.0);
    if win_w < 560.0 {
        let pad_x = 10.0;
        let content_w = (win_w - pad_x * 2.0 - 8.0).max(180.0);
        let card_w = (content_w - 16.0).max(160.0);
        SettingsModalMetrics {
            win_w,
            win_h,
            sidebar_w: None,
            pad_x,
            content_w,
            card_w,
        }
    } else {
        let sidebar_w = 200.0;
        let pad_x = 24.0;
        let content_w = (win_w - sidebar_w - 20.0 - pad_x * 2.0).max(260.0);
        let inner_w = (content_w - 14.0).max(220.0);
        let card_w = (inner_w - 28.0).max(180.0);
        SettingsModalMetrics {
            win_w,
            win_h,
            sidebar_w: Some(sidebar_w),
            pad_x,
            content_w,
            card_w,
        }
    }
}

/// Computes a crisp, aspect-preserving viewer image rectangle anchored to physical pixels.
/// Never upscales images past native `1:1` physical pixel size when fitting at `user_zoom = 1.0`.
pub fn compute_viewer_image_rect(
    stage_center: Pos2,
    pan: Vec2,
    tex_px: [usize; 2],
    max_stage_w: f32,
    max_stage_h: f32,
    user_zoom: f32,
    pixels_per_point: f32,
) -> (Rect, f32, f32, f32) {
    let ppp = if pixels_per_point.is_finite() && pixels_per_point > 0.0 {
        pixels_per_point.max(0.5)
    } else {
        1.0
    };
    let tw_f = tex_px[0].max(1) as f32;
    let th_f = tex_px[1].max(1) as f32;
    let mw = if max_stage_w.is_finite() {
        max_stage_w.max(32.0)
    } else {
        800.0
    };
    let mh = if max_stage_h.is_finite() {
        max_stage_h.max(32.0)
    } else {
        600.0
    };
    let native_w = tw_f / ppp;
    let native_h = th_f / ppp;
    let fit_scale = (mw / native_w).min(mh / native_h).min(1.0);
    let safe_zoom = if user_zoom.is_finite() && user_zoom > 0.0 {
        user_zoom.clamp(0.1, 32.0)
    } else {
        1.0
    };
    let scale = fit_scale * safe_zoom;
    let raw_w = native_w * scale;
    let raw_h = native_h * scale;
    let min_long = 32.0 / ppp.max(1.0);
    let long = raw_w.max(raw_h);
    let (disp_w, disp_h) = if long < min_long && long > 0.0 {
        let lift = min_long / long;
        (raw_w * lift, raw_h * lift)
    } else {
        (raw_w, raw_h)
    };
    let snap_px = |v: f32| (v * ppp).round() / ppp;
    let snapped_w = snap_px(disp_w).max(1.0 / ppp);
    let snapped_h = snap_px(disp_h).max(1.0 / ppp);
    let raw_min_x = stage_center.x + pan.x - snapped_w * 0.5;
    let raw_min_y = stage_center.y + pan.y - snapped_h * 0.5;
    let img_min = Pos2::new(snap_px(raw_min_x), snap_px(raw_min_y));
    let rect = Rect::from_min_size(img_min, Vec2::new(snapped_w, snapped_h));
    (rect, fit_scale, disp_w, disp_h)
}

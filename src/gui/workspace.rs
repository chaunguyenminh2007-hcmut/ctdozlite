use super::*;
use crate::gui::theme::tr;

mod sidebar_list;
pub(crate) use sidebar_list::ThreadListCache;

/// Computes the vertical height reserved for the central chat message ScrollArea
/// so the composer toolbar and optional sticker picker remain visible on compact windows (e.g. 480x360).
pub(crate) fn compute_chat_stream_height(avail_h: f32, reserved_bottom_h: f32) -> f32 {
    if !avail_h.is_finite() || avail_h <= 0.0 {
        return 64.0;
    }
    // Never let the message ScrollArea claim more height than remains above the composer;
    // keep a small floor (48px) only when window is nearly degenerate.
    (avail_h - reserved_bottom_h).max(48.0)
}

/// Resolves right-drawer circle action #4 ("Quản lý nhóm" / "Đồng bộ lịch sử"):
/// returns `(next_ext_open, should_scroll_to_workspace, should_sync_history)`.
pub(crate) fn resolve_group_manage_click(is_group: bool, currently_open: bool) -> (bool, bool, bool) {
    if is_group {
        let next = !currently_open;
        (next, next, false)
    } else {
        (currently_open, false, true)
    }
}

/// Returns `Some(target_bottom_y)` when `chat_scroll` rendered at a stale offset while forced
/// or stuck to bottom, so the frame discards and re-renders aligned to the bottom.
pub(crate) fn compute_chat_scroll_resync(
    force_bottom: bool,
    jump_active: bool,
    rendered_offset_y: f32,
    post_offset_y: f32,
    content_h: f32,
    inner_h: f32,
) -> Option<f32> {
    if jump_active || !content_h.is_finite() || !inner_h.is_finite() {
        return None;
    }
    let max_offset = (content_h - inner_h).max(0.0);
    let rendered_stale = (rendered_offset_y - max_offset).abs() > 1.0;
    let stuck_at_bottom = (post_offset_y - max_offset).abs() <= 1.0;
    if (force_bottom && (rendered_stale || !stuck_at_bottom))
        || (stuck_at_bottom && rendered_stale)
    {
        Some(max_offset)
    } else {
        None
    }
}

/// Persists snapped bottom offset and requests an immediate multipass discard (or repaint fallback).
fn sync_chat_scroll_bottom_pass(
    ctx: &egui::Context,
    scroll_id: Id,
    target_y: f32,
    offset_x: f32,
) {
    let mut state = egui::scroll_area::State::load(ctx, scroll_id).unwrap_or_default();
    state.offset = Vec2::new(offset_x, target_y);
    state.store(ctx, scroll_id);
    ctx.request_discard("chat_scroll_bottom_sync");
    if !ctx.will_discard() {
        ctx.request_repaint();
    }
}

/// Computes the overlay/panel width for the conversation Info Drawer at a given viewport width.
pub(crate) fn compute_compact_drawer_width(screen_w: f32) -> f32 {
    if screen_w < 880.0 {
        (screen_w * 0.85).clamp(240.0, 340.0)
    } else {
        (screen_w * 0.27).clamp(276.0, 340.0)
    }
}

/// Computes exact width reserved for the Chat Header right action cluster accounting for
/// narrow-mode compaction and whether voice/video call buttons are shown.
pub(crate) fn compute_chat_header_actions_width_exact(
    is_group: bool,
    is_narrow_w: bool,
    show_calls: bool,
) -> f32 {
    if is_narrow_w {
        let btn = 30.0_f32;
        let gap = 2.0_f32;
        let count = 2usize + if show_calls { 2 } else { 0 };
        btn * (count as f32) + gap * ((count - 1) as f32) + 10.0
    } else {
        let btn = 34.0_f32;
        let gap = 4.0_f32;
        let vid_w = if is_group { 96.0 } else { btn };
        let items_w = btn /*drawer*/ + 8.0 /*divider*/ + btn /*vanish*/ + btn /*search*/
            + if show_calls { vid_w + btn /*audio*/ } else { 0.0 };
        let count = 4usize + if show_calls { 2 } else { 0 };
        items_w + gap * ((count - 1) as f32) + 10.0
    }
}

pub(super) fn fit_text_to_width(ui: &egui::Ui, text: &str, font: &FontId, max_w: f32) -> String {
    if max_w < 8.0 || text.is_empty() {
        return String::new();
    }
    let full_w = ui.fonts(|f| f.layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE).size().x);
    if full_w <= max_w {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let mut candidate: String = chars[..mid].iter().collect();
        candidate.push('…');
        let w = ui.fonts(|f| f.layout_no_wrap(candidate, font.clone(), Color32::WHITE).size().x);
        if w <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    if lo == 0 {
        return String::new();
    }
    let mut out: String = chars[..lo].iter().collect();
    out.push('…');
    out
}

/// Replaces only the active `@mention` token at or before `cursor_char` while preserving trailing text.
pub(crate) fn replace_active_mention_in_text(
    text: &str,
    cursor_char: Option<usize>,
    mention_name: &str,
) -> Option<(String, usize)> {
    let cursor_byte = match cursor_char {
        Some(ci) => text
            .char_indices()
            .nth(ci)
            .map(|(b, _)| b)
            .unwrap_or(text.len()),
        None => text.len(),
    };
    let head = &text[..cursor_byte];
    let (at_pos, _q) = extract_active_mention_query(head)?;
    let prefix = &text[..at_pos];
    let suffix = &text[cursor_byte..];
    let inserted = if suffix.starts_with(' ') {
        format!("@{mention_name}")
    } else {
        format!("@{mention_name} ")
    };
    let new_cursor_char = prefix.chars().count() + inserted.chars().count();
    let new_text = format!("{prefix}{inserted}{suffix}");
    Some((new_text, new_cursor_char))
}

/// Returns the localized thread display name without mutating stored protocol names.
pub(crate) fn display_thread_name(name: &str, en: bool) -> std::borrow::Cow<'_, str> {
    if !en {
        return std::borrow::Cow::Borrowed(name);
    }
    if name == "Cloud của tôi (Lưu trữ)" {
        std::borrow::Cow::Borrowed("My Cloud (Storage)")
    } else if name == "Cloud của tôi" {
        std::borrow::Cow::Borrowed("My Cloud")
    } else if let Some(rest) = name.strip_prefix("Cloud của tôi") {
        std::borrow::Cow::Owned(format!("My Cloud{rest}"))
    } else {
        std::borrow::Cow::Borrowed(name)
    }
}

/// Maps persisted Vietnamese thread label keys to localized display names.
pub(crate) fn localize_thread_label(label: &str, en: bool) -> &str {
    if !en {
        return label;
    }
    match label {
        "Khách hàng" => "Customer",
        "Gia đình" => "Family",
        "Công việc" => "Work",
        "Bạn bè" => "Friends",
        "Trả lời sau" => "Reply later",
        "Đồng nghiệp" => "Colleague",
        other => other,
    }
}

/// Localizes dynamic online status labels returned by the presence worker.
pub(crate) fn localize_online_label(label: &str, en: bool) -> std::borrow::Cow<'_, str> {
    if !en {
        return std::borrow::Cow::Borrowed(label);
    }
    let trimmed = label.trim();
    match trimmed {
        "Đang hoạt động" | "Đang trực tuyến" => std::borrow::Cow::Borrowed("Active now"),
        "Vừa mới truy cập" | "Vừa truy cập" => std::borrow::Cow::Borrowed("Just active"),
        "Ngoại tuyến" => std::borrow::Cow::Borrowed("Offline"),
        _ => {
            if let Some(rest) = trimmed
                .strip_prefix("Truy cập ")
                .or_else(|| trimmed.strip_prefix("Hoạt động "))
            {
                let en_rest = rest
                    .replace(" phút trước", " min ago")
                    .replace(" giờ trước", " hr ago")
                    .replace(" ngày trước", " d ago")
                    .replace(" giây trước", " sec ago")
                    .replace(" vừa xong", " just now");
                std::borrow::Cow::Owned(format!("Active {en_rest}"))
            } else {
                std::borrow::Cow::Borrowed(label)
            }
        }
    }
}

/// Localizes a sidebar conversation preview and outgoing prefix for display.
pub(crate) fn localize_sidebar_preview(preview: &str, last_outgoing: bool, en: bool) -> String {
    let trimmed_full = preview.trim();
    let (had_you_prefix, body_raw) = if let Some(rest) = trimmed_full.strip_prefix("Bạn: ") {
        (true, rest)
    } else if let Some(rest) = trimmed_full.strip_prefix("Bạn:") {
        (true, rest.trim_start())
    } else if let Some(rest) = trimmed_full.strip_prefix("You: ") {
        (true, rest)
    } else {
        (false, preview)
    };
    let is_out = last_outgoing || had_you_prefix;
    let body_trimmed = body_raw.trim();
    let clean_prev: std::borrow::Cow<'_, str> = if body_trimmed == "[Tin nhắn đã thu hồi]"
        || body_trimmed.starts_with("[Đã thu hồi]")
    {
        if is_out {
            std::borrow::Cow::Borrowed(crate::gui::theme::tr(
                en,
                "Tin nhắn đã được thu hồi",
                "Message recalled",
            ))
        } else {
            std::borrow::Cow::Borrowed(crate::gui::theme::tr(
                en,
                "[Tin nhắn đã thu hồi]",
                "[Message recalled]",
            ))
        }
    } else if crate::chat::is_device_local_image_uri(body_trimmed)
        || ((body_raw.starts_with("[Hình ảnh] ") || body_raw.starts_with("[Photo] "))
            && [".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp"]
                .iter()
                .any(|ext| body_raw.to_ascii_lowercase().ends_with(ext)))
    {
        std::borrow::Cow::Borrowed(crate::gui::theme::tr(en, "[Hình ảnh]", "[Photo]"))
    } else if en {
        let translated = translate_preview_token(body_trimmed);
        match translated {
            Some(t) => std::borrow::Cow::Owned(t),
            None => crate::chat::text_emoticons_to_emoji(body_raw),
        }
    } else {
        crate::chat::text_emoticons_to_emoji(body_raw)
    };
    if is_out {
        let prefix = crate::gui::theme::tr(en, "Bạn: ", "You: ");
        if clean_prev.starts_with(prefix) {
            clean_prev.into_owned()
        } else {
            format!("{prefix}{clean_prev}")
        }
    } else {
        clean_prev.into_owned()
    }
}

fn translate_preview_token(text: &str) -> Option<String> {
    const EXACT: &[(&str, &str)] = &[
        ("Tin nhắn đã được thu hồi", "Message recalled"),
        ("Đã xoá lịch sử trò chuyện", "Chat history cleared"),
        ("Bắt đầu cuộc trò chuyện", "Start a conversation"),
        ("Chưa có tin nhắn", "No messages yet"),
        ("Nhóm trò chuyện", "Group chat"),
    ];
    for (vi, en_s) in EXACT {
        if text == *vi {
            return Some((*en_s).to_string());
        }
    }
    const PREFIXES: &[(&str, &str)] = &[
        ("[Hình ảnh]", "[Photo]"),
        ("[Tập tin]", "[File]"),
        ("[Nhãn dán]", "[Sticker]"),
        ("[Tin nhắn thoại]", "[Voice message]"),
        ("[Ghi âm]", "[Voice message]"),
        ("[Gọi thoại]", "[Voice call]"),
        ("[Gọi video]", "[Video call]"),
        ("[Cuộc gọi nhỡ]", "[Missed call]"),
        ("[Cuộc gọi]", "[Call]"),
        ("[Vị trí]", "[Location]"),
        ("[Danh thiếp]", "[Contact]"),
        ("[Bình chọn]", "[Poll]"),
        ("[Thiệp]", "[Card]"),
        ("[Liên kết]", "[Link]"),
        ("[Ảnh động]", "[GIF]"),
        ("[Tin nhắn đã thu hồi]", "[Message recalled]"),
        ("[Tin nhắn tự xóa]", "[Disappearing message]"),
    ];
    for (vi_p, en_p) in PREFIXES {
        if text == *vi_p {
            return Some((*en_p).to_string());
        }
        if let Some(rest) = text.strip_prefix(vi_p) {
            if rest.starts_with(' ') || rest.starts_with(':') {
                let converted = crate::chat::text_emoticons_to_emoji(rest);
                return Some(format!("{en_p}{converted}"));
            }
        }
    }
    None
}

/// Compact pill toggle for HD image uploads, reused in the composer and pending strip.
fn render_hd_toggle_pill(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    active: bool,
    en: bool,
    height: f32,
) -> bool {
    let pill_w = 36.0;
    let h = height.max(crate::gui::theme::MIN_HIT_TARGET);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(pill_w, h), Sense::click());
    let rounding = Rounding::same(h * 0.5);
    let bg = if active {
        if resp.hovered() {
            pal.primary_hover
        } else {
            pal.primary
        }
    } else if resp.hovered() {
        pal.bg_hover
    } else {
        pal.bg_input
    };
    let fg = if active {
        pal.primary_fg
    } else if resp.hovered() {
        pal.text_primary
    } else {
        pal.text_muted
    };
    ui.painter().rect_filled(rect, rounding, bg);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "HD",
        FontId::proportional(10.5),
        fg,
    );
    let tooltip = if active {
        crate::gui::theme::tr(
            en,
            "Ảnh HD: gửi chất lượng gốc (đang bật)",
            "HD photo: send original quality (on)",
        )
    } else {
        crate::gui::theme::tr(
            en,
            "Ảnh HD: gửi chất lượng gốc (đang tắt)",
            "HD photo: send original quality (off)",
        )
    };
    let resp = resp
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tooltip);
    let (_, activated) = crate::gui::theme::a11y_toggle(
        ui,
        resp,
        tooltip,
        active,
        true,
        pal,
        rounding,
        active,
    );
    activated
}

impl ZaloGuiApp {
    /// Start loading the full-resolution texture the image viewer shows. Message bubbles and
    /// the media grid keep a 480 px copy; the `hd_` key keeps this one (and its disk cache) apart.
    pub(super) fn request_hd_texture(&mut self, full_url: &str) -> Option<String> {
        let lower_u = full_url.to_lowercase();
        let is_direct_img = crate::chat::is_zalo_photo_cdn_url(full_url)
            || (!lower_u.starts_with("http://") && !lower_u.starts_with("https://"));
        if full_url.is_empty() || !is_direct_img {
            return None;
        }
        let hk = format!("hd_{}", crate::crypto::md5_hex(full_url));
        self.request_sticker_image(hk.clone(), full_url.to_string());
        Some(hk)
    }

    pub(super) fn render_chat_workspace(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        let en = self.is_en();
        super::messages::set_ui_english(en);
        super::attachments::set_dialog_english(en);
        let screen_rect = ctx.screen_rect();
        let screen_w = screen_rect.width();
        let alloc = crate::gui::layout::compute_pane_allocation(
            screen_w,
            self.preferred_sidebar_w,
            self.sidebar_collapsed,
            self.info_drawer_open,
            self.narrow_pane_showing_chat,
        );
        let is_compact_w = !alloc.dock_info_drawer;
        let is_narrow_w = screen_w < crate::gui::layout::COMPACT_RAIL_MAX_W;
        let sidebar_is_rail = alloc.sidebar_is_rail;
        if self.last_sidebar_rail != sidebar_is_rail {
            self.last_sidebar_rail = sidebar_is_rail;
            ctx.request_repaint();
        }
        let left_rail_w = alloc.nav_rail_w;

        if alloc.show_nav_rail {
            egui::SidePanel::left("left_nav_rail")
            .resizable(false)
            .exact_width(left_rail_w)
            .frame(
                egui::Frame::none()
                    .fill(pal.bg_app)
                    .inner_margin(Margin::symmetric(if is_narrow_w { 4.0 } else { 8.0 }, 14.0))
                    .stroke(Stroke::new(1.0_f32, pal.border)),
            )
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    // User Avatar Button with Cutout Online Status Dot
                    let (av_rect, av_resp) =
                        ui.allocate_exact_size(Vec2::new(40.0, 40.0), Sense::click());
                    let user_disp = if self.user_name.is_empty() {
                        tr(en, "Người dùng Zalo", "Zalo user")
                    } else {
                        &self.user_name
                    };
                    paint_user_avatar(
                        ui.painter(),
                        av_rect.center(),
                        20.0,
                        user_disp,
                        false,
                        self.user_avatar.as_deref(),
                        &self.sticker_textures,
                        &mut self.loading_stickers,
                    );
                    if av_resp.hovered() || self.profile_menu_open {
                        ui.painter().circle_stroke(
                            av_rect.center(),
                            21.0,
                            Stroke::new(2.0_f32, pal.primary_hover),
                        );
                    }
                    if self.settings.show_online_status {
                        let dot_c = Pos2::new(av_rect.right() - 4.0, av_rect.bottom() - 4.0);
                        ui.painter().circle_filled(dot_c, 6.5, pal.bg_app);
                        ui.painter().circle_filled(dot_c, 4.5, pal.accent_online);
                    }

                    let av_tip = format!(
                        "{} ({})",
                        if self.user_name.is_empty() {
                            tr(en, "Tài khoản Zalo", "Zalo account")
                        } else {
                            &self.user_name
                        },
                        tr(
                            en,
                            "Đang trực tuyến — Bấm để mở menu tài khoản",
                            "Online — Click to open account menu",
                        )
                    );
                    let av_resp = av_resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(&av_tip);
                    let (_, av_activated) = crate::gui::theme::a11y_button(
                        ui,
                        av_resp,
                        &av_tip,
                        true,
                        pal,
                        Rounding::same(20.0),
                        false,
                    );
                    if av_activated {
                        self.profile_menu_open = !self.profile_menu_open;
                        if self.profile_menu_open {
                            self.refresh_account_menu_accounts();
                        }
                    }

                    ui.add_space(18.0);

                    let is_cloud_selected = !self.feed_modal_open
                        && !self.contacts_view_open
                        && self
                            .threads
                            .get(self.selected_thread_index)
                            .is_some_and(|t| self.is_thread_cloud(t));
                    // Navigation Icon 1: Tin nhắn (All / Active Chat)
                    let is_msg_nav = !self.feed_modal_open
                        && !self.contacts_view_open
                        && self.thread_filter == ThreadFilter::All
                        && !is_cloud_selected;
                    let (nav1_rect, nav1_resp) =
                        ui.allocate_exact_size(Vec2::new(42.0, 42.0), Sense::click());
                    if is_msg_nav {
                        ui.painter().rect_filled(
                            nav1_rect,
                            Rounding::same(11.0),
                            pal.primary.linear_multiply(0.18),
                        );
                        let pill = Rect::from_min_size(
                            Pos2::new(nav1_rect.left() - 6.0, nav1_rect.center().y - 10.0),
                            Vec2::new(3.5, 20.0),
                        );
                        ui.painter()
                            .rect_filled(pill, Rounding::same(2.0), pal.primary);
                    } else if nav1_resp.hovered() {
                        ui.painter()
                            .rect_filled(nav1_rect, Rounding::same(11.0), pal.bg_hover);
                    }
                    draw_icon_chat_nav(
                        ui.painter(),
                        nav1_rect.center(),
                        19.0,
                        if is_msg_nav {
                            pal.primary_hover
                        } else {
                            pal.text_secondary
                        },
                    );
                    let nav_unread: usize = self.unread_counts.values().sum();
                    if nav_unread > 0 {
                        let badge_txt = if nav_unread > 99 {
                            "99+".to_string()
                        } else {
                            nav_unread.to_string()
                        };
                        let bw = if badge_txt.len() >= 3 {
                            24.0
                        } else if badge_txt.len() == 2 {
                            19.0
                        } else {
                            15.0
                        };
                        let badge_rect = Rect::from_center_size(
                            Pos2::new(nav1_rect.right() - 6.0, nav1_rect.top() + 7.0),
                            Vec2::new(bw, 15.0),
                        );
                        ui.painter().rect_filled(
                            badge_rect,
                            Rounding::same(7.5),
                            pal.danger,
                        );
                        ui.painter().rect_stroke(
                            badge_rect,
                            Rounding::same(7.5),
                            Stroke::new(1.2_f32, pal.bg_app),
                        );
                        ui.painter().text(
                            badge_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            badge_txt,
                            FontId::proportional(9.8),
                            Color32::WHITE,
                        );
                    }
                    let nav1_lbl = if nav_unread > 0 {
                        if en {
                            format!("Messages ({nav_unread} unread)")
                        } else {
                            format!("Tin nhắn ({nav_unread} chưa đọc)")
                        }
                    } else {
                        tr(en, "Tin nhắn", "Messages").to_string()
                    };
                    let nav1_resp = nav1_resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(crate::gui::theme::tr(en, "Tin nhắn", "Messages"));
                    let (_, nav1_act) = crate::gui::theme::a11y_tab(
                        ui,
                        nav1_resp,
                        &nav1_lbl,
                        is_msg_nav,
                        true,
                        pal,
                        Rounding::same(11.0),
                    );
                    if nav1_act {
                        self.feed_modal_open = false;
                        self.contacts_view_open = false;
                        self.thread_filter = ThreadFilter::All;
                        self.strangers_drawer_open = false;
                        self.thread_list_cache = None;
                    }

                    ui.add_space(6.0);

                    // Navigation Icon 2: Danh bạ (Unified Friends + Groups + Invites matching Zalo PC)
                    let direct_cnt = self
                        .threads
                        .iter()
                        .filter(|t| !t.is_group && !self.is_thread_cloud(t))
                        .count();
                    let group_cnt = self.threads.iter().filter(|t| t.is_group).count();
                    let is_contacts_nav = !self.feed_modal_open && self.contacts_view_open;
                    let (nav2_rect, nav2_resp) =
                        ui.allocate_exact_size(Vec2::new(42.0, 42.0), Sense::click());
                    if is_contacts_nav {
                        ui.painter().rect_filled(
                            nav2_rect,
                            Rounding::same(11.0),
                            pal.primary.linear_multiply(0.18),
                        );
                        let pill = Rect::from_min_size(
                            Pos2::new(nav2_rect.left() - 6.0, nav2_rect.center().y - 10.0),
                            Vec2::new(3.5, 20.0),
                        );
                        ui.painter()
                            .rect_filled(pill, Rounding::same(2.0), pal.primary);
                    } else if nav2_resp.hovered() {
                        ui.painter()
                            .rect_filled(nav2_rect, Rounding::same(11.0), pal.bg_hover);
                    }
                    draw_icon_contacts(
                        ui.painter(),
                        nav2_rect.center(),
                        19.0,
                        if is_contacts_nav {
                            pal.primary_hover
                        } else {
                            pal.text_secondary
                        },
                    );
                    let nav2_lbl = if en {
                        format!("Contacts ({direct_cnt} direct · {group_cnt} groups)")
                    } else {
                        format!("Danh bạ ({direct_cnt} bạn bè · {group_cnt} nhóm)")
                    };
                    let nav2_resp = nav2_resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(&nav2_lbl);
                    let (_, nav2_act) = crate::gui::theme::a11y_tab(
                        ui,
                        nav2_resp,
                        &nav2_lbl,
                        is_contacts_nav,
                        true,
                        pal,
                        Rounding::same(11.0),
                    );
                    if nav2_act {
                        self.feed_modal_open = false;
                        self.contacts_view_open = !self.contacts_view_open;
                    }

                    ui.add_space(6.0);

                    // Navigation Icon 3: Cloud của tôi
                    let (nav3_rect, nav3_resp) =
                        ui.allocate_exact_size(Vec2::new(42.0, 42.0), Sense::click());
                    if is_cloud_selected {
                        ui.painter().rect_filled(
                            nav3_rect,
                            Rounding::same(11.0),
                            pal.primary.linear_multiply(0.18),
                        );
                        let pill = Rect::from_min_size(
                            Pos2::new(nav3_rect.left() - 6.0, nav3_rect.center().y - 10.0),
                            Vec2::new(3.5, 20.0),
                        );
                        ui.painter()
                            .rect_filled(pill, Rounding::same(2.0), pal.primary);
                    } else if nav3_resp.hovered() {
                        ui.painter()
                            .rect_filled(nav3_rect, Rounding::same(11.0), pal.bg_hover);
                    }
                    draw_icon_cloud(
                        ui.painter(),
                        nav3_rect.center(),
                        19.0,
                        if is_cloud_selected {
                            pal.primary_hover
                        } else {
                            pal.text_secondary
                        },
                    );
                    let nav3_lbl = tr(en, "Cloud của tôi", "My Cloud");
                    let nav3_resp = nav3_resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(nav3_lbl);
                    let (_, nav3_act) = crate::gui::theme::a11y_tab(
                        ui,
                        nav3_resp,
                        nav3_lbl,
                        is_cloud_selected,
                        true,
                        pal,
                        Rounding::same(11.0),
                    );
                    if nav3_act {
                        self.feed_modal_open = false;
                        self.contacts_view_open = false;
                        self.thread_filter = ThreadFilter::All;
                        match self.cloud_destination() {
                            crate::chat::CloudDestination::ThreadId(cid) => {
                                let cur_len = self
                                    .threads
                                    .iter()
                                    .find(|t| t.id == cid)
                                    .map(|t| t.messages.len())
                                    .unwrap_or(0);
                                let fallback = Thread {
                                    presentation: crate::chat::SidebarPresentation {
                                        is_cloud: true,
                                        pinned: true,
                                        is_oa: Some(false),
                                        ..Default::default()
                                    },
                                    unread: Default::default(),
                                    id: cid.clone(),
                                    name: "Cloud của tôi (Lưu trữ)".to_string(),
                                    preview: String::new(),
                                    time: crate::ui::clock(),
                                    avatar: None,
                                    is_group: false,
                                    messages: Vec::new(),
                                    vanish: None,
                                };
                                self.open_conversation_by_id(
                                    &cid,
                                    Some(fallback),
                                    crate::gui::compose_state::OpenConversationOpts {
                                        dismiss_overlays: true,
                                        reset_filter_to_all: true,
                                        ..Default::default()
                                    },
                                );
                                if let Some(tx) = WORKER_TX.get() {
                                    let _ = tx.send(WorkerCmd::LoadGroupHistory {
                                        group_id: cid,
                                        is_group: false,
                                        have: cur_len,
                                        user_initiated: false,
                                    });
                                }
                            }
                            crate::chat::CloudDestination::Unavailable => {
                                self.show_toast(tr(
                                    en,
                                    "⚠️ Cloud của tôi chưa sẵn sàng cho phiên này — hãy thử đồng bộ hoặc đăng nhập lại.",
                                    "⚠️ My Cloud is unavailable in this session — try refreshing or signing in again.",
                                ));
                            }
                        }
                    }

                    ui.add_space(6.0);

                    // Navigation Icon 4: Nhật ký (Social Feed & Profile)
                    let (nav4_rect, nav4_resp) =
                        ui.allocate_exact_size(Vec2::new(42.0, 42.0), Sense::click());
                    if self.feed_modal_open {
                        ui.painter().rect_filled(
                            nav4_rect,
                            Rounding::same(11.0),
                            pal.primary.linear_multiply(0.18),
                        );
                        let pill = Rect::from_min_size(
                            Pos2::new(nav4_rect.left() - 6.0, nav4_rect.center().y - 10.0),
                            Vec2::new(3.5, 20.0),
                        );
                        ui.painter()
                            .rect_filled(pill, Rounding::same(2.0), pal.primary);
                    } else if nav4_resp.hovered() {
                        ui.painter()
                            .rect_filled(nav4_rect, Rounding::same(11.0), pal.bg_hover);
                    }
                    draw_icon_feed(
                        ui.painter(),
                        nav4_rect.center(),
                        19.0,
                        if self.feed_modal_open {
                            pal.primary_hover
                        } else {
                            pal.text_secondary
                        },
                    );
                    let feed_tip = tr(
                        en,
                        "Tường nhà / Nhật ký bạn bè",
                        "Timeline / Friends feed",
                    );
                    let nav4_resp = nav4_resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(feed_tip);
                    let (_, nav4_act) = crate::gui::theme::a11y_tab(
                        ui,
                        nav4_resp,
                        feed_tip,
                        self.feed_modal_open,
                        true,
                        pal,
                        Rounding::same(11.0),
                    );
                    if nav4_act {
                        self.contacts_view_open = false;
                        self.feed_modal_open = true;
                        self.trigger_feed_timeline_load();
                    }

                    // Push bottom actions to the bottom of the Left Rail
                    let rem_h = (ui.available_height() - 100.0).max(12.0);
                    ui.add_space(rem_h);

                    // Bottom Action 1: Background Sync Indicator Icon
                    let (sync_rect, sync_resp) =
                        ui.allocate_exact_size(Vec2::new(40.0, 40.0), Sense::click());
                    if sync_resp.hovered() {
                        ui.painter()
                            .rect_filled(sync_rect, Rounding::same(10.0), pal.bg_hover);
                    }
                    draw_icon_refresh(
                        ui.painter(),
                        sync_rect.center(),
                        17.0,
                        if sync_resp.hovered() {
                            pal.accent_online
                        } else {
                            pal.text_secondary
                        },
                    );
                    ui.painter().circle_filled(
                        Pos2::new(sync_rect.right() - 9.0, sync_rect.top() + 9.0),
                        3.0,
                        pal.accent_online,
                    );
                    let sync_lbl = tr(
                        en,
                        "Đồng bộ tin nhắn từ điện thoại & Làm mới",
                        "Sync messages from phone & Refresh",
                    );
                    let sync_resp = sync_resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(format!(
                            "{} · {}",
                            tr(
                                en,
                                "📲 Đồng bộ tin nhắn từ điện thoại & Làm mới (Bấm để đồng bộ)",
                                "📲 Sync messages from phone & Refresh (Click to sync)",
                            ),
                            self.status_msg
                        ));
                    let (_, sync_act) = crate::gui::theme::a11y_button(
                        ui,
                        sync_resp,
                        sync_lbl,
                        true,
                        pal,
                        Rounding::same(10.0),
                        false,
                    );
                    if sync_act {
                        let already_prompting = crate::history_sync::PHONE_SYNC_RUNNING
                            .load(std::sync::atomic::Ordering::SeqCst)
                            && crate::history_sync::PHONE_SYNC_MANUAL_ACTIVE
                                .load(std::sync::atomic::Ordering::SeqCst);
                        if already_prompting {
                            self.show_toast(tr(
                                en,
                                "📲 Đang chờ điện thoại xác nhận đồng bộ — hãy mở Zalo trên điện thoại…",
                                "📲 Waiting for phone confirmation — check Zalo on your phone…",
                            ));
                        } else {
                            self.phone_sync_progress = 0.05;
                            let sync_msg = tr(
                                en,
                                "📲 Đang gửi yêu cầu đồng bộ tin nhắn tới điện thoại…",
                                "📲 Requesting message sync from phone…",
                            );
                            self.phone_sync_status = sync_msg.into();
                            let threads = self.threads.clone();
                            if let Some(tx) = WORKER_TX.get() {
                                let _ = tx.send(WorkerCmd::SyncPhoneMessages {
                                    threads,
                                    mode: crate::history_sync::PhoneSyncMode::ManualPhonePrompt,
                                });
                            }
                            self.show_toast(sync_msg);
                        }
                    }

                    ui.add_space(6.0);

                    // Bottom Action 2: Theme / Settings Icon
                    // Bottom Action 2: Settings Modal Button
                    let has_upd_badge = self
                        .update_info
                        .as_ref()
                        .map(|u| u.has_update)
                        .unwrap_or(false);
                    let (set_rect, set_resp) =
                        ui.allocate_exact_size(Vec2::new(40.0, 40.0), Sense::click());
                    if self.settings_modal_open {
                        ui.painter().rect_filled(
                            set_rect,
                            Rounding::same(10.0),
                            pal.primary.linear_multiply(0.18),
                        );
                    } else if set_resp.hovered() {
                        ui.painter()
                            .rect_filled(set_rect, Rounding::same(10.0), pal.bg_hover);
                    }
                    draw_icon_settings(
                        ui.painter(),
                        set_rect.center(),
                        17.5,
                        if self.settings_modal_open {
                            pal.primary_hover
                        } else if set_resp.hovered() {
                            pal.text_primary
                        } else {
                            pal.text_secondary
                        },
                    );
                    if has_upd_badge {
                        ui.painter().circle_filled(
                            Pos2::new(set_rect.right() - 8.0, set_rect.top() + 8.0),
                            4.2,
                            pal.accent_online,
                        );
                    }
                    let set_tip = if let Some(ref u) = self.update_info {
                        if u.has_update {
                            if en {
                                format!(
                                    "Zalo Settings (🚀 Update available v{})",
                                    u.latest_version
                                )
                            } else {
                                format!(
                                    "Cài đặt Zalo (🚀 Có bản cập nhật mới v{})",
                                    u.latest_version
                                )
                            }
                        } else {
                            format!(
                                "{} (v{})",
                                tr(en, "Cài đặt Zalo", "Zalo Settings"),
                                env!("CARGO_PKG_VERSION")
                            )
                        }
                    } else {
                        format!(
                            "{} (v{})",
                            tr(en, "Cài đặt Zalo", "Zalo Settings"),
                            env!("CARGO_PKG_VERSION")
                        )
                    };
                    let set_resp = set_resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(set_tip.clone());
                    let (_, set_act) = crate::gui::theme::a11y_toggle(
                        ui,
                        set_resp,
                        &set_tip,
                        self.settings_modal_open,
                        true,
                        pal,
                        Rounding::same(10.0),
                        false,
                    );
                    if set_act {
                        self.settings_modal_open = !self.settings_modal_open;
                        if self.settings_modal_open {
                            self.refresh_account_menu_accounts();
                            if has_upd_badge {
                                self.settings_tab = SettingsTab::Update;
                            }
                            let _ = crate::media::list_media_devices_nonblocking(false);
                            ctx.request_repaint();
                        }
                    }
                });
            });
        }

        if self.contacts_view_open {
            self.render_contacts_page(ctx, pal);
            self.render_profile_popover(ctx, pal);
            self.render_wipe_confirm(ctx, pal);
            self.render_logout_confirm(ctx, pal);
            self.render_toast_overlay(ctx, pal);
            self.render_forward_dialog(ctx, pal);
            self.render_mention_profile_sheet(ctx, pal);
            self.render_reactions_dialog(ctx, pal);
            self.render_call_overlay(ctx, pal);
            self.render_image_viewer_modal(ctx, pal);
            self.render_video_player_modal(ctx, pal);
            self.render_doc_viewer_modal(ctx, pal);
            self.render_phone_lookup_modal(ctx, pal);
            self.render_settings_modal(ctx, pal);
            self.render_hidden_pin_modal(ctx, pal);
            return;
        }
        if self.feed_modal_open {
            self.render_feed_page(ctx, pal);
            self.render_profile_popover(ctx, pal);
            self.render_wipe_confirm(ctx, pal);
            self.render_logout_confirm(ctx, pal);
            self.render_toast_overlay(ctx, pal);
            self.render_forward_dialog(ctx, pal);
            self.render_mention_profile_sheet(ctx, pal);
            self.render_reactions_dialog(ctx, pal);
            self.render_call_overlay(ctx, pal);
            self.render_image_viewer_modal(ctx, pal);
            self.render_video_player_modal(ctx, pal);
            self.render_doc_viewer_modal(ctx, pal);
            self.render_phone_lookup_modal(ctx, pal);
            self.render_settings_modal(ctx, pal);
            self.render_hidden_pin_modal(ctx, pal);
            return;
        }
        self.render_conversation_sidebar(ctx, pal, en, screen_w, sidebar_is_rail);
        if alloc.single_pane && !alloc.show_conversation {
            self.render_profile_popover(ctx, pal);
            self.render_wipe_confirm(ctx, pal);
            self.render_logout_confirm(ctx, pal);
            self.render_toast_overlay(ctx, pal);
            self.render_forward_dialog(ctx, pal);
            self.render_mention_profile_sheet(ctx, pal);
            self.render_reactions_dialog(ctx, pal);
            self.render_call_overlay(ctx, pal);
            self.render_image_viewer_modal(ctx, pal);
            self.render_video_player_modal(ctx, pal);
            self.render_doc_viewer_modal(ctx, pal);
            self.render_phone_lookup_modal(ctx, pal);
            self.render_settings_modal(ctx, pal);
            self.render_schedule_modal(ctx, pal);
            self.render_hidden_pin_modal(ctx, pal);
            return;
        }

        // Extract lightweight metadata for Header, Right Info Drawer, and Central Chat Stream
        let thread_meta = self.threads.get(self.selected_thread_index).map(|t| {
            (
                t.id.clone(),
                t.name.clone(),
                t.avatar.clone(),
                t.is_group,
                t.messages.len(),
                t.vanish.clone(),
            )
        });
        let selected_is_oa = self
            .threads
            .get(self.selected_thread_index)
            .and_then(|t| t.presentation.is_oa)
            == Some(true);
        let selected_is_hidden_locked = self
            .threads
            .get(self.selected_thread_index)
            .is_some_and(|t| self.is_thread_hidden_locked(&t.id, t.presentation.hidden));

        // 3. COLLAPSIBLE RIGHT CONVERSATION INFO DRAWER (Panel >= 880px, Animated Overlay < 880px)
        let mut open_chat_member: Option<crate::chat::SidebarMember> = None;
        let mut view_profile_member: Option<String> = None;
        if is_compact_w && self.info_drawer_open && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.info_drawer_open = false;
            ctx.memory_mut(|m| m.request_focus(Id::new("chat_header_drawer_btn")));
        }
        let drawer_slide_t = self.anim_bool(
            ctx,
            Id::new("info_drawer_slide"),
            self.info_drawer_open && is_compact_w,
            0.16,
        );
        let show_info_drawer = if is_compact_w {
            self.info_drawer_open || drawer_slide_t > 0.01
        } else {
            self.info_drawer_open
        };
        let drawer_w = compute_compact_drawer_width(screen_w);

        // Pre-load group workspace state (note + watch cache) khi chọn nhóm.
        // DB read/write + save chạy trên worker thread (spawn + GuiEvent),
        // không block UI. Save fail → giữ pending, tick sau thử lại.
        if show_info_drawer {
            if let Some((d_id, _, _, d_is_group, _, _)) = &thread_meta {
                if *d_is_group
                    && !self.group_note_loaded.contains(d_id)
                    && !self.group_note_loading.contains(d_id)
                    && !self.group_note_load_error.contains_key(d_id)
                {
                    self.group_note_loading.insert(d_id.clone());
                    let tid = d_id.clone();
                    let uin = self.user_uin.clone();
                    let tx = self.event_tx.clone();
                    std::thread::spawn(move || {
                        let db = crate::store::db_path_for_account(&uin);
                        match crate::store::MessageStore::open_no_migrate(&db) {
                            Ok(store) => {
                                let note = store.get_group_note(&tid);
                                let watch = store.list_group_watch(&tid);
                                let llm_privacy_allowed =
                                    crate::thread_script::privacy_allowed(&store, &tid);
                                let _ = tx.send(crate::gui::GuiEvent::GroupNoteLoaded {
                                    thread_id: tid,
                                    uin,
                                    note: Some(note),
                                    watch,
                                    llm_privacy_allowed,
                                    error: None,
                                });
                            }
                            Err(e) => {
                                let _ = tx.send(crate::gui::GuiEvent::GroupNoteLoaded {
                                    thread_id: tid,
                                    uin,
                                    note: None,
                                    watch: Vec::new(),
                                    llm_privacy_allowed: false,
                                    error: Some(e.to_string()),
                                });
                            }
                        }
                    });
                }
                if *d_is_group {
                    if let Some(edited) = self.group_note_edited_at.get(d_id).copied() {
                        // Debounce ~1s sau lần gõ cuối; sau fail chờ thêm ~3s mới retry.
                        let retry_ok = self
                            .group_note_save_retry_at
                            .get(d_id)
                            .is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(3));
                        if edited.elapsed() >= std::time::Duration::from_secs(1) && retry_ok {
                            self.group_note_edited_at
                                .insert(d_id.clone(), std::time::Instant::now());
                            self.group_note_save_retry_at.remove(d_id);
                            let tid = d_id.clone();
                            let uin = self.user_uin.clone();
                            let draft =
                                self.group_note_drafts.get(d_id).cloned().unwrap_or_default();
                            if let Some(wtx) = WORKER_TX.get() {
                                let _ = wtx.send(WorkerCmd::SaveGroupNote {
                                    uin,
                                    thread_id: tid,
                                    draft,
                                    updated_at: chrono::Local::now().timestamp(),
                                    en,
                                });
                            } else {
                                let _ = self.event_tx.send(crate::gui::GuiEvent::GroupNoteSaved {
                                    thread_id: tid,
                                    saved_at_label: String::new(),
                                    error: Some("Worker chưa sẵn sàng".to_string()),
                                });
                            }
                        }
                    }
                }
            }
        }

        if show_info_drawer {
            if let Some((ref d_id, ref d_name, ref d_ava, d_is_group, d_msg_count, ref d_vanish)) = thread_meta {
                let shared_photos: Vec<(String, String, String, String)> = self
                    .threads
                    .get(self.selected_thread_index)
                    .map(|t| {
                        t.messages
                            .iter()
                            .rev()
                            .filter_map(|m| {
                                let is_photo = is_zalo_photo_message(m)
                                    || m.link_src.as_deref() == Some("Hình ảnh Zalo")
                                    || crate::chat::is_photo_prefix_text(&m.text);
                                if is_sticker_message(m).is_some() {
                                    return None;
                                }
                                if !is_photo {
                                    return None;
                                }
                                let thumb = photo_primary_url(m)
                                    .or(m.link_thumb.as_deref())
                                    .or(m.link_url.as_deref())
                                    .filter(|u| !u.is_empty())?;
                                let full = photo_open_target(m, thumb);
                                let title = m
                                    .link_title
                                    .clone()
                                    .unwrap_or_else(|| {
                                        tr(en, "Hình ảnh đã chia sẻ", "Shared photo").into()
                                    });
                                Some((
                                    crate::gui::thumb_cache_key(thumb),
                                    thumb.to_string(),
                                    full,
                                    title,
                                ))
                            })
                            .take(40)
                            .collect()
                    })
                    .unwrap_or_default();

                // Extract shared Files / Videos from messages
                let shared_files: Vec<(
                    String,
                    String,
                    String,
                    Option<String>,
                    &'static str,
                    Color32,
                    String,
                    String,
                )> = self
                    .threads
                    .get(self.selected_thread_index)
                    .map(|t| {
                        t.messages
                            .iter()
                            .rev()
                            .filter_map(|m| {
                                if !is_zalo_file_or_video_message(m) {
                                    return None;
                                }
                                let url = m.link_url.as_deref().unwrap_or("").to_string();
                                let fname = crate::chat::resolve_attachment_file_name(
                                    m.link_title.as_deref(),
                                    m.text.trim(),
                                    &url,
                                );
                                let display_name = if fname.trim().is_empty() {
                                    m.link_title
                                        .clone()
                                        .filter(|s| !s.trim().is_empty())
                                        .unwrap_or_else(|| m.text.trim().to_string())
                                } else {
                                    fname
                                };
                                let local_path =
                                    super::messages::resolve_local_attachment_file(
                                        m,
                                        &display_name,
                                    )
                                    .map(|p| p.display().to_string());
                                let lower = display_name.to_ascii_lowercase();
                                let (badge, bcol, kind_lbl): (&'static str, Color32, &str) =
                                    if lower.ends_with(".doc") || lower.ends_with(".docx") {
                                        ("W", Color32::from_rgb(37, 99, 235), "Word")
                                    } else if lower.ends_with(".xls")
                                        || lower.ends_with(".xlsx")
                                        || lower.ends_with(".csv")
                                    {
                                        ("X", Color32::from_rgb(22, 163, 74), "Excel")
                                    } else if lower.ends_with(".ppt") || lower.ends_with(".pptx") {
                                        ("P", Color32::from_rgb(234, 88, 12), "PowerPoint")
                                    } else if lower.ends_with(".pdf") {
                                        ("PDF", Color32::from_rgb(220, 38, 38), "PDF")
                                    } else if lower.ends_with(".mp4")
                                        || lower.ends_with(".mov")
                                        || lower.ends_with(".mkv")
                                        || lower.ends_with(".webm")
                                        || m.link_src.as_deref() == Some("Video Zalo")
                                        || m.text.trim().starts_with("[Video]")
                                    {
                                        ("PLAY", Color32::from_rgb(124, 58, 237), "Video")
                                    } else if lower.ends_with(".zip")
                                        || lower.ends_with(".rar")
                                        || lower.ends_with(".7z")
                                    {
                                        ("ZIP", Color32::from_rgb(217, 119, 6), tr(en, "Nén", "Archive"))
                                    } else {
                                        (
                                            lucide::FILE_TEXT,
                                            Color32::from_rgb(100, 116, 139),
                                            tr(en, "Tập tin", "File"),
                                        )
                                    };
                                let sub_lbl = m
                                    .link_desc
                                    .as_deref()
                                    .filter(|s| !s.trim().is_empty() && s.len() < 24)
                                    .map(str::to_string)
                                    .unwrap_or_else(|| match m.file_size {
                                        Some(sz) => format!(
                                            "{kind_lbl} · {}",
                                            crate::chat::format_file_size(sz)
                                        ),
                                        None => kind_lbl.to_string(),
                                    });
                                Some((
                                    m.id.clone(),
                                    display_name,
                                    url,
                                    local_path,
                                    badge,
                                    bcol,
                                    sub_lbl,
                                    m.time.clone(),
                                ))
                            })
                            .take(30)
                            .collect()
                    })
                    .unwrap_or_default();

                let shared_links: Vec<(String, String, String, String)> = self
                    .threads
                    .get(self.selected_thread_index)
                    .map(|t| {
                        t.messages
                            .iter()
                            .rev()
                            .filter_map(|m| {
                                if is_sticker_message(m).is_some()
                                    || is_zalo_photo_message(m)
                                    || is_zalo_file_or_video_message(m)
                                {
                                    return None;
                                }
                                let raw_url = m
                                    .link_url
                                    .as_deref()
                                    .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
                                    .or_else(|| {
                                        let txt = m.text.trim();
                                        let pos = txt.find("https://").or_else(|| txt.find("http://"))?;
                                        let after = &txt[pos..];
                                        let end = after.find(char::is_whitespace).unwrap_or(after.len());
                                        Some(&after[..end])
                                    })?;
                                if crate::chat::is_zalo_photo_cdn_url(raw_url) {
                                    return None;
                                }
                                let domain = raw_url
                                    .split("://")
                                    .nth(1)
                                    .unwrap_or(raw_url)
                                    .split('/')
                                    .next()
                                    .unwrap_or("link")
                                    .trim_start_matches("www.")
                                    .to_string();
                                let title = m
                                    .link_title
                                    .as_deref()
                                    .filter(|s| !s.trim().is_empty())
                                    .unwrap_or(raw_url)
                                    .to_string();
                                Some((title, raw_url.to_string(), domain, m.time.clone()))
                            })
                            .take(30)
                            .collect()
                    })
                    .unwrap_or_default();

                let pinned_msgs: Vec<(String, String, String, String)> = self
                    .threads
                    .get(self.selected_thread_index)
                    .map(|t| {
                        t.messages
                            .iter()
                            .rev()
                            .filter(|m| m.is_pinned)
                            .map(|m| (m.id.clone(), m.sender.clone(), m.text.clone(), m.time.clone()))
                            .collect()
                    })
                    .unwrap_or_default();

                let drawer_thread_muted = self.threads.get(self.selected_thread_index).map(|t| {
                    (
                        t.presentation.muted,
                        t.unread.muted,
                        t.unread.muted_until,
                    )
                });

                let mut close_drawer_requested = false;
                let mut render_drawer_inner = |ui: &mut egui::Ui, close_req: &mut bool| {
                        let drawer_rect = ui.max_rect();
                        ui.set_clip_rect(drawer_rect);
                        ui.set_max_width(drawer_w);
                        // 0. Top Header ("Thông tin nhóm" / "Thông tin hội thoại") matching native Zalo
                        egui::Frame::none()
                            .fill(pal.bg_sidebar)
                            .inner_margin(Margin::symmetric(16.0, 13.0))
                            .show(ui, |ui| {
                                ui.set_width(drawer_w - 32.0);
                                ui.horizontal(|ui| {
                                    ui.add_space(22.0);
                                    let title_w = (ui.available_width() - 26.0).max(60.0);
                                    ui.allocate_ui_with_layout(
                                        Vec2::new(title_w, 22.0),
                                        Layout::centered_and_justified(egui::Direction::LeftToRight),
                                        |ui| {
                                            ui.label(
                                                RichText::new(if d_is_group {
                                                    tr(en, "Thông tin nhóm", "Group info")
                                                } else {
                                                    tr(
                                                        en,
                                                        "Thông tin hội thoại",
                                                        "Conversation info",
                                                    )
                                                })
                                                .size(14.5)
                                                .color(pal.text_primary)
                                                .strong(),
                                            );
                                        },
                                    );
                                    let close_btn = ui.add(
                                        egui::Button::new(
                                            RichText::new(lucide::X)
                                                .size(13.0)
                                                .color(pal.text_secondary),
                                        )
                                        .frame(false)
                                        .min_size(Vec2::new(22.0, 22.0)),
                                    );
                                    if close_btn
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(tr(en, "Đóng", "Close"))
                                        .clicked()
                                    {
                                        *close_req = true;
                                    }
                                });
                            });
                        ui.add(egui::Separator::default().spacing(1.0));

                        let d_is_cloud = self
                            .threads
                            .iter()
                            .find(|t| &t.id == d_id)
                            .is_some_and(|t| self.is_thread_cloud(t));
                        let d_is_pinned_now = self
                            .threads
                            .iter()
                            .find(|t| &t.id == d_id)
                            .is_some_and(|t| self.is_thread_pinned(t));
                        egui::ScrollArea::vertical()
                            .id_salt("info_drawer_scroll")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_max_width(drawer_w - 4.0);
                                ui.vertical_centered(|ui| {
                                    ui.add_space(16.0);
                                    let (av_rect, _) = ui
                                        .allocate_exact_size(Vec2::new(64.0, 64.0), Sense::hover());
                                    paint_thread_or_cloud_avatar(
                                        ui.painter(),
                                        av_rect.center(),
                                        32.0,
                                        d_name,
                                        d_is_group,
                                        d_is_cloud,
                                        d_ava.as_deref(),
                                        pal,
                                        &self.sticker_textures,
                                        &mut self.loading_stickers,
                                    );
                                    ui.add_space(10.0);

                                    // Name + Edit Alias Pencil button (like Zalo)
                                    let rename_open_id = Id::new(("drw_rename_open", d_id.as_str()));
                                    let rename_buf_id = Id::new(("drw_rename_buf", d_id.as_str()));
                                    let mut is_renaming: bool =
                                        ui.ctx().data(|d| d.get_temp(rename_open_id)).unwrap_or(false);

                                    ui.horizontal(|ui| {
                                        let d_disp_name = display_thread_name(d_name, en);
                                        let max_name_w = (drawer_w - 68.0).max(100.0);
                                        let approx_w = (d_disp_name.chars().count() as f32 * 7.8).min(max_name_w);
                                        let pad_left = ((drawer_w - approx_w - 34.0) * 0.5).max(12.0);
                                        ui.add_space(pad_left);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(truncate_chars(&d_disp_name, 26))
                                                    .size(15.0)
                                                    .color(pal.text_primary)
                                                    .strong(),
                                            )
                                            .truncate(),
                                        );
                                        let (edit_r, edit_resp) =
                                            ui.allocate_exact_size(Vec2::new(22.0, 22.0), Sense::click());
                                        ui.painter().circle_filled(
                                            edit_r.center(),
                                            11.0,
                                            if edit_resp.hovered() {
                                                pal.bg_hover
                                            } else {
                                                pal.bg_elevated
                                            },
                                        );
                                        draw_icon_pencil(
                                            ui.painter(),
                                            edit_r.center(),
                                            11.5,
                                            pal.text_secondary,
                                        );
                                        if edit_resp
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .on_hover_text(tr(
                                                en,
                                                "Đổi tên gợi nhớ",
                                                "Set nickname",
                                            ))
                                            .clicked()
                                        {
                                            is_renaming = !is_renaming;
                                            ui.ctx().data_mut(|d| {
                                                d.insert_temp(rename_open_id, is_renaming);
                                                if is_renaming {
                                                    d.insert_temp(rename_buf_id, d_name.clone());
                                                }
                                            });
                                        }
                                    });

                                    if is_renaming {
                                        ui.add_space(6.0);
                                        let mut buf: String = ui
                                            .ctx()
                                            .data(|d| d.get_temp(rename_buf_id))
                                            .unwrap_or_else(|| d_name.clone());
                                        ui.horizontal(|ui| {
                                            ui.add_space(16.0);
                                            let te = ui.add(
                                                egui::TextEdit::singleline(&mut buf)
                                                    .desired_width(drawer_w - 96.0)
                                                    .margin(Margin::symmetric(6.0, 4.0)),
                                            );
                                            let save_clicked = ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new(tr(en, "Lưu", "Save"))
                                                            .size(11.0)
                                                            .color(Color32::WHITE),
                                                    )
                                                    .fill(pal.primary)
                                                    .rounding(Rounding::same(6.0)),
                                                )
                                                .clicked();
                                            let enter = te.lost_focus()
                                                && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                            if save_clicked || enter {
                                                let trimmed = buf.trim().to_string();
                                                if !trimmed.is_empty() {
                                                    if let Some(th) =
                                                        self.threads.iter_mut().find(|t| &t.id == d_id)
                                                    {
                                                        th.name = trimmed.clone();
                                                        th.presentation.contact_name = true;
                                                    }
                                                    self.persist_threads_async();
                                                    self.show_toast(format!(
                                                        "{}: {trimmed}",
                                                        tr(
                                                            en,
                                                            "Đã cập nhật tên hội thoại",
                                                            "Conversation renamed",
                                                        )
                                                    ));
                                                }
                                                ui.ctx().data_mut(|d| d.insert_temp(rename_open_id, false));
                                            } else {
                                                ui.ctx().data_mut(|d| d.insert_temp(rename_buf_id, buf));
                                            }
                                        });
                                    }

                                    ui.add_space(2.0);
                                    let d_is_system = !d_is_group
                                        && !d_is_cloud
                                        && (selected_is_oa
                                            || crate::chat::is_system_or_oa_thread(d_id, &d_name));
                                    let d_is_self = !d_is_group
                                        && !d_is_cloud
                                        && !self.user_uin.is_empty()
                                        && d_id == &self.user_uin;
                                    let d_fr_status = if d_is_group || d_is_cloud || d_is_system || d_is_self {
                                        crate::chat::FriendshipStatus::Friend
                                    } else {
                                        self.friend_status_map
                                            .get(d_id)
                                            .copied()
                                            .unwrap_or(crate::chat::FriendshipStatus::Unknown)
                                    };
                                    let d_onl = self.user_online_map.get(d_id);
                                    let (sub_txt, sub_col): (String, Color32) = if d_is_group {
                                        (
                                            tr(en, "Nhóm đang hoạt động", "Active group").into(),
                                            pal.accent_online,
                                        )
                                    } else if d_is_cloud {
                                        (
                                            tr(
                                                en,
                                                "Lưu trữ đám mây cá nhân",
                                                "Personal cloud storage",
                                            )
                                            .into(),
                                            pal.primary_hover,
                                        )
                                    } else if d_is_system {
                                        (
                                            tr(
                                                en,
                                                "Tài khoản hệ thống · OA",
                                                "System account · OA",
                                            )
                                            .into(),
                                            pal.primary_hover,
                                        )
                                    } else if d_is_self {
                                        (
                                            tr(en, "Tài khoản của bạn", "Your account").into(),
                                            pal.primary_hover,
                                        )
                                    } else {
                                        match d_fr_status {
                                            crate::chat::FriendshipStatus::Friend => match d_onl {
                                                Some((true, lbl)) if !lbl.is_empty() => (
                                                    format!(
                                                        "{} {} · {}",
                                                        lucide::CHECK,
                                                        tr(en, "Đã kết bạn", "Friends"),
                                                        localize_online_label(lbl, en)
                                                    ),
                                                    pal.accent_online,
                                                ),
                                                Some((false, lbl)) if !lbl.is_empty() => (
                                                    format!(
                                                        "{} {} · {}",
                                                        lucide::CHECK,
                                                        tr(en, "Đã kết bạn", "Friends"),
                                                        localize_online_label(lbl, en)
                                                    ),
                                                    pal.text_secondary,
                                                ),
                                                _ => (
                                                    format!(
                                                        "{} {}",
                                                        lucide::CHECK,
                                                        tr(en, "Đã kết bạn", "Friends")
                                                    ),
                                                    pal.text_secondary,
                                                ),
                                            },
                                            crate::chat::FriendshipStatus::IncomingPending => (
                                                tr(
                                                    en,
                                                    "📩 Đã gửi lời mời kết bạn cho bạn",
                                                    "📩 Sent you a friend request",
                                                )
                                                .into(),
                                                pal.primary_hover,
                                            ),
                                            crate::chat::FriendshipStatus::OutgoingPending => (
                                                tr(
                                                    en,
                                                    "⏳ Đã gửi lời mời kết bạn",
                                                    "⏳ Friend request sent",
                                                )
                                                .into(),
                                                pal.warning,
                                            ),
                                            crate::chat::FriendshipStatus::Stranger => (
                                                tr(
                                                    en,
                                                    "Người lạ · Chưa kết bạn",
                                                    "Stranger · Not friends yet",
                                                )
                                                .into(),
                                                pal.stranger_fg(),
                                            ),
                                            crate::chat::FriendshipStatus::Unknown => (
                                                tr(
                                                    en,
                                                    "Đang kiểm tra kết bạn…",
                                                    "Checking friend status…",
                                                )
                                                .into(),
                                                pal.text_muted,
                                            ),
                                        }
                                    };
                                    ui.label(RichText::new(sub_txt).size(11.5).color(sub_col));

                                    ui.add_space(14.0);

                                    // 4 Circular Icon Action Buttons (matching native Zalo Desktop)
                                    let now_unix_drawer = crate::login::unix_now() as i64;
                                    let (d_pres_muted, d_unread_muted, d_unread_until) =
                                        drawer_thread_muted.unwrap_or((false, false, None));
                                    let is_muted = crate::unread::is_muted_state(
                                        &self.settings.muted_threads,
                                        d_id,
                                        d_is_group,
                                        d_pres_muted,
                                        d_unread_muted,
                                        d_unread_until,
                                        now_unix_drawer,
                                    );
                                    let is_pinned = d_is_pinned_now;
                                    let action_cnt = if d_is_group
                                        || (!d_is_cloud && !d_is_system && !d_is_self)
                                    {
                                        4.0
                                    } else {
                                        3.0
                                    };
                                    let col_w = ((drawer_w - 24.0) / action_cnt).max(58.0);

                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 0.0;
                                        ui.add_space(10.0);

                                        // Helper closure to draw 1 circular Zalo icon + 2-line caption
                                        let draw_circle_action =
                                            |ui: &mut egui::Ui,
                                             icon: &str,
                                             line1: &str,
                                             line2: &str,
                                             active: bool|
                                             -> egui::Response {
                                                let (rect, resp) = ui.allocate_exact_size(
                                                    Vec2::new(col_w, 68.0),
                                                    Sense::click(),
                                                );
                                                let c_pos = Pos2::new(rect.center().x, rect.top() + 18.0);
                                                let bg = if active {
                                                    pal.primary.linear_multiply(0.18)
                                                } else if resp.hovered() {
                                                    pal.bg_hover
                                                } else {
                                                    pal.bg_elevated
                                                };
                                                let fg = if active {
                                                    pal.primary_hover
                                                } else {
                                                    pal.text_primary
                                                };
                                                ui.painter().circle_filled(c_pos, 17.0, bg);
                                                ui.painter().text(
                                                    c_pos,
                                                    egui::Align2::CENTER_CENTER,
                                                    icon,
                                                    FontId::proportional(14.5),
                                                    fg,
                                                );
                                                ui.painter().text(
                                                    Pos2::new(rect.center().x, rect.top() + 44.0),
                                                    egui::Align2::CENTER_CENTER,
                                                    line1,
                                                    FontId::proportional(10.8),
                                                    pal.text_secondary,
                                                );
                                                ui.painter().text(
                                                    Pos2::new(rect.center().x, rect.top() + 57.0),
                                                    egui::Align2::CENTER_CENTER,
                                                    line2,
                                                    FontId::proportional(10.8),
                                                    pal.text_secondary,
                                                );
                                                resp.on_hover_cursor(CursorIcon::PointingHand)
                                            };

                                        if draw_circle_action(
                                            ui,
                                            lucide::BELL,
                                            if is_muted {
                                                tr(en, "Bật", "Unmute")
                                            } else {
                                                tr(en, "Tắt thông", "Mute")
                                            },
                                            if is_muted {
                                                tr(en, "thông báo", "alerts")
                                            } else {
                                                tr(en, "báo", "alerts")
                                            },
                                            is_muted,
                                        )
                                        .clicked()
                                        {
                                            let new_mute = !is_muted;
                                            let dur_sec = if new_mute { -1 } else { 0 };
                                            if new_mute {
                                                crate::unread::set_muted_thread(
                                                    &mut self.settings.muted_threads,
                                                    d_id,
                                                    d_is_group,
                                                    -1,
                                                );
                                            } else {
                                                crate::unread::clear_muted_thread(
                                                    &mut self.settings.muted_threads,
                                                    d_id,
                                                    d_is_group,
                                                );
                                            }
                                            for th in self.threads.iter_mut().filter(|t| {
                                                t.is_group == d_is_group
                                                    && crate::unread::mute_key_matches(
                                                        d_id,
                                                        &t.id,
                                                        d_is_group,
                                                    )
                                            }) {
                                                th.presentation.muted = new_mute;
                                                th.unread.muted = new_mute;
                                                th.unread.muted_until = None;
                                                th.unread.settings_fresh = true;
                                                th.unread.fresh = true;
                                            }
                                            self.settings.save();
                                            self.persist_threads_async();
                                            self.show_toast(if new_mute {
                                                tr(
                                                    en,
                                                    "🔕 Đã tắt thông báo hội thoại",
                                                    "🔕 Conversation muted",
                                                )
                                            } else {
                                                tr(
                                                    en,
                                                    "🔔 Đã bật lại thông báo hội thoại",
                                                    "🔔 Conversation unmuted",
                                                )
                                            });
                                            if let Some(tx) = WORKER_TX.get() {
                                                let _ = tx.send(WorkerCmd::MuteThread {
                                                    thread_id: d_id.clone(),
                                                    is_group: d_is_group,
                                                    duration_sec: dur_sec,
                                                    mute: new_mute,
                                                });
                                            }
                                        }

                                        if draw_circle_action(
                                            ui,
                                            lucide::PIN,
                                            if d_is_cloud {
                                                tr(en, "Đã ghim", "Pinned")
                                            } else if is_pinned {
                                                tr(en, "Bỏ ghim", "Unpin")
                                            } else {
                                                tr(en, "Ghim hội", "Pin")
                                            },
                                            if d_is_cloud {
                                                tr(en, "mặc định", "by default")
                                            } else if is_pinned {
                                                tr(en, "hội thoại", "chat")
                                            } else {
                                                tr(en, "thoại", "chat")
                                            },
                                            is_pinned,
                                        )
                                        .clicked()
                                        {
                                            if d_is_cloud {
                                                self.show_toast(tr(
                                                    en,
                                                    "Cloud của tôi luôn được ghim ở đầu danh sách",
                                                    "My Cloud is pinned to the top by default",
                                                ));
                                            } else {
                                                let new_pin = !is_pinned;
                                                if new_pin {
                                                    self.settings.pinned_threads.push(d_id.clone());
                                                } else {
                                                    self.settings.pinned_threads.retain(|x| x != d_id);
                                                }
                                                if let Some(th) =
                                                    self.threads.iter_mut().find(|t| &t.id == d_id)
                                                {
                                                    th.presentation.pinned = new_pin;
                                                }
                                                self.settings.save();
                                                self.persist_threads_async();
                                                self.show_toast(if new_pin {
                                                    tr(
                                                        en,
                                                        "📌 Đã ghim hội thoại",
                                                        "📌 Conversation pinned",
                                                    )
                                                } else {
                                                    tr(
                                                        en,
                                                        "Đã bỏ ghim hội thoại",
                                                        "Conversation unpinned",
                                                    )
                                                });
                                                if let Some(tx) = WORKER_TX.get() {
                                                    let _ = tx.send(WorkerCmd::PinThread {
                                                        thread_id: d_id.clone(),
                                                        is_group: d_is_group,
                                                        pin: new_pin,
                                                    });
                                                }
                                            }
                                        }

                                        if d_is_group {
                                            if draw_circle_action(
                                                ui,
                                                lucide::USERS,
                                                tr(en, "Thêm", "Add"),
                                                tr(en, "thành viên", "members"),
                                                false,
                                            )
                                            .clicked()
                                            {
                                                ui.ctx().data_mut(|d| {
                                                    d.insert_temp(
                                                        Id::new(("drw_sec_members", d_id.as_str())),
                                                        true,
                                                    );
                                                });
                                                if let Some(tx) = WORKER_TX.get() {
                                                    let _ = tx.send(WorkerCmd::FetchGroupMembers {
                                                        group_id: d_id.clone(),
                                                    });
                                                }
                                                self.fetching_group_members.insert(d_id.clone());
                                                self.show_toast(tr(
                                                    en,
                                                    "Đã mở danh sách thành viên nhóm",
                                                    "Opened group member list",
                                                ));
                                            }
                                        } else if !d_is_cloud
                                            && !d_is_system
                                            && !d_is_self
                                            && draw_circle_action(
                                                ui,
                                                lucide::NEWSPAPER,
                                                tr(en, "Xem hồ sơ", "Profile"),
                                                tr(en, "& Nhật ký", "& Feed"),
                                                false,
                                            )
                                            .clicked()
                                        {
                                            self.feed_modal_open = true;
                                            self.feed_modal_tab = FeedModalTab::Profile;
                                            self.feed_target_uid = d_id.clone();
                                            self.feed_loading_profile = true;
                                            self.feed_profile_error = None;
                                            self.trigger_feed_timeline_load();
                                            if let Some(tx) = WORKER_TX.get() {
                                                let _ = tx.send(WorkerCmd::FetchSocialProfile {
                                                    target_uid: d_id.clone(),
                                                });
                                            }
                                        }

                                        let ext_id = Id::new(("drw_sec_ext", d_id.as_str()));
                                        let ext_open: bool = d_is_group
                                            && ui.ctx().data(|d| d.get_temp(ext_id)).unwrap_or(false);
                                        let is_syncing_this = self.hydrating_threads.contains(d_id.as_str());
                                        if draw_circle_action(
                                            ui,
                                            if d_is_group { lucide::SETTINGS } else { lucide::REFRESH },
                                            if d_is_group {
                                                tr(en, "Quản lý", "Manage")
                                            } else if is_syncing_this {
                                                tr(en, "Đang", "Syncing")
                                            } else {
                                                tr(en, "Đồng bộ", "Sync")
                                            },
                                            if d_is_group {
                                                tr(en, "nhóm", "group")
                                            } else if is_syncing_this {
                                                tr(en, "đồng bộ…", "history…")
                                            } else {
                                                tr(en, "lịch sử", "history")
                                            },
                                            ext_open || (!d_is_group && is_syncing_this),
                                        )
                                        .clicked()
                                        {
                                            let (next_open, should_scroll, should_sync) =
                                                resolve_group_manage_click(d_is_group, ext_open);
                                            if d_is_group {
                                                let scroll_id =
                                                    Id::new(("drw_sec_ext_scroll", d_id.as_str()));
                                                ui.ctx().data_mut(|d| {
                                                    d.insert_temp(ext_id, next_open);
                                                    if should_scroll {
                                                        d.insert_temp(scroll_id, true);
                                                    } else {
                                                        d.remove::<bool>(scroll_id);
                                                    }
                                                });
                                                ctx.request_repaint();
                                            }
                                            if should_sync {
                                                self.trigger_thread_history_sync(
                                                    d_id,
                                                    d_is_group,
                                                    d_msg_count,
                                                );
                                            }
                                        }
                                    });

                                    ui.add_space(6.0);
                                    let pill_gap = 6.0_f32;
                                    let pill_pad = 14.0_f32;
                                    let pill_w =
                                        ((drawer_w - pill_pad * 2.0 - pill_gap) / 2.0).max(80.0);
                                    egui::Frame::none()
                                        .inner_margin(Margin::symmetric(pill_pad, 0.0))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = pill_gap;

                                                let star_active = self.filter_starred_only;
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            RichText::new(if star_active {
                                                                tr(en, "Hiện tất cả", "Show all")
                                                            } else {
                                                                tr(en, "Tin đánh dấu", "Starred")
                                                            })
                                                            .size(10.8)
                                                            .color(if star_active {
                                                                Color32::WHITE
                                                            } else {
                                                                pal.text_secondary
                                                            }),
                                                        )
                                                        .fill(if star_active {
                                                            pal.primary
                                                        } else {
                                                            pal.bg_elevated
                                                        })
                                                        .stroke(Stroke::new(1.0_f32, pal.border))
                                                        .rounding(Rounding::same(6.0))
                                                        .min_size(Vec2::new(pill_w, 25.0)),
                                                    )
                                                    .on_hover_cursor(CursorIcon::PointingHand)
                                                    .clicked()
                                                {
                                                    self.filter_starred_only = !self.filter_starred_only;
                                                }

                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            RichText::new(format!(
                                                                "{} {}",
                                                                lucide::STAR,
                                                                tr(en, "Đã lưu", "Saved")
                                                            ))
                                                                .size(10.8)
                                                                .color(pal.text_secondary),
                                                        )
                                                        .fill(pal.bg_elevated)
                                                        .stroke(Stroke::new(1.0_f32, pal.border))
                                                        .rounding(Rounding::same(6.0))
                                                        .min_size(Vec2::new(pill_w, 25.0)),
                                                    )
                                                    .on_hover_cursor(CursorIcon::PointingHand)
                                                    .clicked()
                                                {
                                                    self.request_saved_items_sync(
                                                        true,
                                                        crate::gui::SavedItemsMutation::None,
                                                    );
                                                }
                                            });
                                        });
                                    ui.add_space(12.0);
                                });

                        let (sep0_r, _) =
                            ui.allocate_exact_size(Vec2::new(drawer_w, 6.0), Sense::hover());
                        ui.painter().rect_filled(sep0_r, Rounding::ZERO, pal.bg_app);

                        if d_is_group {
                            let group_members = self
                                .group_members_map
                                .get(d_id)
                                .cloned()
                                .or_else(|| {
                                    self.threads
                                        .get(self.selected_thread_index)
                                        .map(|t| t.presentation.members.clone())
                                })
                                .unwrap_or_default();
                            let is_fetching = self.fetching_group_members.contains(d_id);
                            let sec_mem_id = Id::new(("drw_sec_members", d_id.as_str()));
                            let mut sec_mem_open: bool =
                                ui.ctx().data(|d| d.get_temp(sec_mem_id)).unwrap_or(true);

                            egui::Frame::none()
                                .inner_margin(Margin::symmetric(16.0, 12.0))
                                .show(ui, |ui| {
                                    let hdr_resp = ui
                                        .horizontal(|ui| {
                                            ui.label(
                                                RichText::new(tr(
                                                    en,
                                                    "Thành viên nhóm",
                                                    "Group members",
                                                ))
                                                    .size(13.0)
                                                    .color(pal.text_primary)
                                                    .strong(),
                                            );
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    ui.label(
                                                        RichText::new(if sec_mem_open {
                                                            lucide::CHEVRON_DOWN
                                                        } else {
                                                            lucide::CHEVRON_RIGHT
                                                        })
                                                        .size(13.0)
                                                        .color(pal.text_secondary),
                                                    );
                                                    let refresh_resp = ui
                                                        .add(
                                                            egui::Button::new(
                                                                RichText::new(lucide::REFRESH)
                                                                    .size(11.5)
                                                                    .color(pal.text_secondary),
                                                            )
                                                            .fill(Color32::TRANSPARENT)
                                                            .frame(false),
                                                        )
                                                        .on_hover_cursor(CursorIcon::PointingHand)
                                                        .on_hover_text(tr(
                                                            en,
                                                            "Tải lại danh sách thành viên",
                                                            "Reload member list",
                                                        ));
                                                    if refresh_resp.clicked() {
                                                        if let Some(tx) = WORKER_TX.get() {
                                                            let _ = tx.send(
                                                                WorkerCmd::FetchGroupMembers {
                                                                    group_id: d_id.clone(),
                                                                },
                                                            );
                                                        }
                                                        self.fetching_group_members
                                                            .insert(d_id.clone());
                                                    }
                                                },
                                            );
                                        })
                                        .response
                                        .interact(Sense::click());
                                    if hdr_resp.clicked() {
                                        sec_mem_open = !sec_mem_open;
                                        ui.ctx().data_mut(|d| d.insert_temp(sec_mem_id, sec_mem_open));
                                    }

                                    if sec_mem_open {
                                        ui.add_space(6.0);
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(lucide::USERS)
                                                    .size(13.5)
                                                    .color(pal.text_secondary),
                                            );
                                            ui.add_space(6.0);
                                            ui.label(
                                                RichText::new(if en {
                                                    let n = group_members.len();
                                                    let noun = if n == 1 { "member" } else { "members" };
                                                    format!("{n} {noun}")
                                                } else {
                                                    format!("{} thành viên", group_members.len())
                                                })
                                                .size(12.5)
                                                .color(pal.text_primary),
                                            );
                                        });
                                    ui.add_space(8.0);

                                    if is_fetching && group_members.is_empty() {
                                        ui.horizontal(|ui| {
                                            ui.spinner();
                                            ui.label(
                                                RichText::new(tr(
                                                    en,
                                                    "Đang tải danh sách thành viên…",
                                                    "Loading members…",
                                                ))
                                                    .size(11.5)
                                                    .color(pal.text_muted),
                                            );
                                        });
                                    } else if group_members.is_empty() {
                                        let load_btn = egui::Button::new(
                                            RichText::new(tr(
                                                en,
                                                "Tải danh sách thành viên",
                                                "Load members",
                                            ))
                                                .size(11.5)
                                                .color(pal.primary_hover),
                                        )
                                        .fill(pal.soft_tint(pal.primary))
                                        .stroke(Stroke::new(1.0_f32, pal.soft_stroke(pal.primary)))
                                        .rounding(Rounding::same(6.0));
                                        if ui.add(load_btn).clicked() {
                                            if let Some(tx) = WORKER_TX.get() {
                                                let _ = tx.send(WorkerCmd::FetchGroupMembers {
                                                    group_id: d_id.clone(),
                                                });
                                            }
                                            self.fetching_group_members.insert(d_id.clone());
                                        }
                                    } else {
                                        if group_members.len() > 5 {
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut self.group_member_search,
                                                )
                                                .hint_text(tr(
                                                    en,
                                                    "🔍 Tìm thành viên…",
                                                    "🔍 Search members…",
                                                ))
                                                .margin(Margin::symmetric(6.0, 3.0)),
                                            );
                                            ui.add_space(4.0);
                                        }

                                        let q = self.group_member_search.trim().to_lowercase();
                                        let filtered_members: Vec<&crate::chat::SidebarMember> =
                                            group_members
                                                .iter()
                                                .filter(|m| {
                                                    q.is_empty()
                                                        || m.name.to_lowercase().contains(&q)
                                                        || m.id.contains(&q)
                                                })
                                                .collect();

                                        egui::ScrollArea::vertical()
                                            .id_salt("info_drawer_members_scroll")
                                            .max_height(200.0)
                                            .auto_shrink([false, false])
                                            .show(ui, |ui| {
                                                ui.spacing_mut().item_spacing = Vec2::new(0.0, 5.0);
                                                for m in filtered_members {
                                                    ui.horizontal(|ui| {
                                                        let (av_r, _) = ui.allocate_exact_size(
                                                            Vec2::new(26.0, 26.0),
                                                            Sense::hover(),
                                                        );
                                                        paint_user_avatar(
                                                            ui.painter(),
                                                            av_r.center(),
                                                            13.0,
                                                            &m.name,
                                                            false,
                                                            m.avatar.as_deref(),
                                                            &self.sticker_textures,
                                                            &mut self.loading_stickers,
                                                        );

                                                        ui.add_space(4.0);
                                                        ui.vertical(|ui| {
                                                            ui.horizontal(|ui| {
                                                                ui.label(
                                                                    RichText::new(truncate_chars(
                                                                        &m.name, 16,
                                                                    ))
                                                                    .size(12.0)
                                                                    .color(pal.text_primary)
                                                                    .strong(),
                                                                );
                                                                if m.role == "creator" {
                                                                    ui.label(
                                                                        RichText::new(tr(
                                                                            en,
                                                                            "Trưởng nhóm",
                                                                            "Owner",
                                                                        ))
                                                                        .size(9.5)
                                                                        .color(Color32::from_rgb(
                                                                            245, 158, 11,
                                                                        )),
                                                                    );
                                                                } else if m.role == "admin" {
                                                                    ui.label(
                                                                        RichText::new(tr(
                                                                            en,
                                                                            "Phó nhóm",
                                                                            "Admin",
                                                                        ))
                                                                            .size(9.5)
                                                                            .color(
                                                                                pal.primary_hover,
                                                                            ),
                                                                    );
                                                                }
                                                            });
                                                        });

                                                        ui.with_layout(
                                                            Layout::right_to_left(Align::Center),
                                                            |ui| {
                                                                let chat_btn = ui
                                                                    .add(
                                                                        egui::Button::new(
                                                                            RichText::new(
                                                                                lucide::SEND,
                                                                            )
                                                                            .size(11.0)
                                                                            .color(
                                                                                pal.text_secondary,
                                                                            ),
                                                                        )
                                                                        .fill(Color32::TRANSPARENT)
                                                                        .frame(false),
                                                                    )
                                                                    .on_hover_cursor(
                                                                        CursorIcon::PointingHand,
                                                                    )
                                                                    .on_hover_text(tr(
                                                                        en,
                                                                        "Nhắn tin riêng",
                                                                        "Direct message",
                                                                    ));
                                                                if chat_btn.clicked() {
                                                                    open_chat_member =
                                                                        Some(m.clone());
                                                                }

                                                                let prof_btn = ui
                                                                    .add(
                                                                        egui::Button::new(
                                                                            RichText::new(
                                                                                lucide::USER,
                                                                            )
                                                                            .size(12.0)
                                                                            .color(
                                                                                pal.text_secondary,
                                                                            ),
                                                                        )
                                                                        .fill(Color32::TRANSPARENT)
                                                                        .frame(false),
                                                                    )
                                                                    .on_hover_cursor(
                                                                        CursorIcon::PointingHand,
                                                                    )
                                                                    .on_hover_text(tr(
                                                                        en,
                                                                        "Xem trang cá nhân",
                                                                        "View profile",
                                                                    ));
                                                                if prof_btn.clicked() {
                                                                    view_profile_member =
                                                                        Some(m.id.clone());
                                                                }
                                                            },
                                                        );
                                                    });
                                                }
                                            });
                                    }
                                    }
                                });

                            let (sep_m, _) =
                                ui.allocate_exact_size(Vec2::new(drawer_w, 6.0), Sense::hover());
                            ui.painter().rect_filled(sep_m, Rounding::ZERO, pal.bg_app);
                        }

                        // ── SECTION 2: Bảng tin nhóm / Bảng tin hội thoại (hidden on Cloud so Media/Files/Links lead) ──
                        if !d_is_cloud {
                            let sec_board_id = Id::new(("drw_sec_board", d_id.as_str()));
                            let mut sec_board_open: bool =
                                ui.ctx().data(|d| d.get_temp(sec_board_id)).unwrap_or(true);
                            let notes_expand_id = Id::new(("drw_board_notes", d_id.as_str()));
                            let mut notes_expanded: bool =
                                ui.ctx().data(|d| d.get_temp(notes_expand_id)).unwrap_or(false);

                            egui::Frame::none()
                                .inner_margin(Margin::symmetric(16.0, 12.0))
                                .show(ui, |ui| {
                                    let hdr_resp = ui
                                        .horizontal(|ui| {
                                            ui.label(
                                                RichText::new(if d_is_group {
                                                    tr(en, "Bảng tin nhóm", "Group board")
                                                } else {
                                                    tr(
                                                        en,
                                                        "Bảng tin hội thoại",
                                                        "Conversation board",
                                                    )
                                                })
                                                .size(13.0)
                                                .color(pal.text_primary)
                                                .strong(),
                                            );
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    ui.label(
                                                        RichText::new(if sec_board_open {
                                                            lucide::CHEVRON_DOWN
                                                        } else {
                                                            lucide::CHEVRON_RIGHT
                                                        })
                                                        .size(13.0)
                                                        .color(pal.text_secondary),
                                                    );
                                                },
                                            );
                                        })
                                        .response
                                        .interact(Sense::click());
                                    if hdr_resp.clicked() {
                                        sec_board_open = !sec_board_open;
                                        ui.ctx().data_mut(|d| d.insert_temp(sec_board_id, sec_board_open));
                                    }

                                    if sec_board_open {
                                        ui.add_space(8.0);
                                        // Row 1: Danh sách nhắc hẹn
                                        let rem_resp = ui
                                            .horizontal(|ui| {
                                                ui.label(
                                                    RichText::new("⏰")
                                                        .size(13.5)
                                                        .color(pal.text_secondary),
                                                );
                                                ui.add_space(6.0);
                                                ui.label(
                                                    RichText::new(tr(
                                                        en,
                                                        "Danh sách nhắc hẹn",
                                                        "Reminders",
                                                    ))
                                                        .size(12.3)
                                                        .color(pal.text_primary),
                                                );
                                            })
                                            .response
                                            .interact(Sense::click())
                                            .on_hover_cursor(CursorIcon::PointingHand);
                                        if rem_resp.clicked() {
                                            self.refresh_draft_reminder_cache();
                                            self.reminder_modal_open = true;
                                        }

                                        ui.add_space(8.0);
                                        // Row 2: Ghi chú, ghim, bình chọn
                                        let pin_note_resp = ui
                                            .horizontal(|ui| {
                                                ui.label(
                                                    RichText::new("📄")
                                                        .size(13.5)
                                                        .color(pal.text_secondary),
                                                );
                                                ui.add_space(6.0);
                                                ui.label(
                                                    RichText::new(if pinned_msgs.is_empty() {
                                                        tr(
                                                            en,
                                                            "Ghi chú, ghim, bình chọn",
                                                            "Notes, pins, polls",
                                                        )
                                                        .to_string()
                                                    } else if en {
                                                        format!(
                                                            "Notes, pins ({}), polls",
                                                            pinned_msgs.len()
                                                        )
                                                    } else {
                                                        format!(
                                                            "Ghi chú, ghim ({}), bình chọn",
                                                            pinned_msgs.len()
                                                        )
                                                    })
                                                    .size(12.3)
                                                    .color(pal.text_primary),
                                                );
                                            })
                                            .response
                                            .interact(Sense::click())
                                            .on_hover_cursor(CursorIcon::PointingHand);
                                        if pin_note_resp.clicked() {
                                            notes_expanded = !notes_expanded;
                                            ui.ctx()
                                                .data_mut(|d| d.insert_temp(notes_expand_id, notes_expanded));
                                        }

                                        if notes_expanded || !pinned_msgs.is_empty() {
                                            ui.add_space(6.0);
                                            for (pmid, psender, ptext, ptime) in pinned_msgs.iter().take(4) {
                                                let pbtn = egui::Button::new(
                                                    RichText::new(format!(
                                                        "📌 {} · {}\n{}",
                                                        truncate_chars(psender, 16),
                                                        ptime,
                                                        truncate_chars(ptext, 46)
                                                    ))
                                                    .size(11.0)
                                                    .color(pal.text_secondary),
                                                )
                                                .fill(pal.bg_elevated)
                                                .stroke(Stroke::new(1.0_f32, pal.border))
                                                .rounding(Rounding::same(6.0))
                                                .min_size(Vec2::new(ui.available_width(), 0.0))
                                                .wrap();
                                                if ui
                                                    .add(pbtn)
                                                    .on_hover_cursor(CursorIcon::PointingHand)
                                                    .on_hover_text(tr(
                                                        en,
                                                        "Nhảy tới tin nhắn đã ghim",
                                                        "Jump to pinned message",
                                                    ))
                                                    .clicked()
                                                {
                                                    self.group_jump_pending =
                                                        Some((d_id.clone(), pmid.clone()));
                                                }
                                            }
                                        }
                                    }
                                });

                            let (sep_b, _) =
                                ui.allocate_exact_size(Vec2::new(drawer_w, 6.0), Sense::hover());
                            ui.painter().rect_filled(sep_b, Rounding::ZERO, pal.bg_app);
                        }

                        // Group Workspace: ghi chú + thống kê + theo dõi (mặc định thu gọn dưới mục Bảng tin / Quản lý nhóm)
                        let ext_sec_open: bool = ui
                            .ctx()
                            .data(|d| d.get_temp(Id::new(("drw_sec_ext", d_id.as_str()))))
                            .unwrap_or(false)
                            || ui
                                .ctx()
                                .data(|d| d.get_temp(Id::new(("drw_board_notes", d_id.as_str()))))
                                .unwrap_or(false);
                        if d_is_group && ext_sec_open {
                            let ws_id = d_id.clone();
                            let load_err = self.group_note_load_error.get(&ws_id).cloned();
                            let draft = self
                                .group_note_drafts
                                .entry(ws_id.clone())
                                .or_default()
                                .clone();
                            let mut draft_new = draft.clone();
                            let saved_label = self
                                .group_note_saved_label
                                .get(&ws_id)
                                .cloned()
                                .unwrap_or_default();
                            let ws_resp = egui::Frame::none()
                                .inner_margin(Margin::symmetric(16.0, 14.0))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(tr(
                                                en,
                                                "Workspace nhóm",
                                                "Group workspace",
                                            ))
                                                .size(12.5)
                                                .color(pal.text_primary)
                                                .strong(),
                                        );
                                        // Privacy toggle: LLM đọc ảnh/file (mặc định TẮT).
                                        // Ghi DB trước, chỉ lật UI khi thành công —
                                        // fail mà vẫn hiện BẬT là mở toang quyền đọc.
                                        let stored = self
                                            .group_llm_privacy
                                            .get(&ws_id)
                                            .copied()
                                            .unwrap_or(false);
                                        let mut cur = stored;
                                        let tog = ui.checkbox(
                                            &mut cur,
                                            RichText::new(tr(
                                                en,
                                                "LLM đọc ảnh/file",
                                                "Allow LLM media",
                                            ))
                                            .size(10.5),
                                        );
                                        if tog.changed() {
                                            if let Some(tx) = WORKER_TX.get() {
                                                let _ = tx.send(WorkerCmd::SetGroupLlmPrivacy {
                                                    uin: self.user_uin.clone(),
                                                    thread_id: ws_id.clone(),
                                                    allow: cur,
                                                });
                                            } else {
                                                match crate::gui::write_group_llm_privacy_sync(
                                                    &self.user_uin,
                                                    &ws_id,
                                                    cur,
                                                ) {
                                                    Ok(()) => {
                                                        self.group_llm_privacy
                                                            .insert(ws_id.clone(), cur);
                                                    }
                                                    Err(e) => {
                                                        self.show_toast(format!(
                                                            "{}: {e}",
                                                            tr(
                                                                en,
                                                                "Lỗi lưu quyền riêng tư",
                                                                "Failed to save privacy setting",
                                                            )
                                                        ));
                                                    }
                                                }
                                            }
                                        }
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if !saved_label.is_empty() {
                                                    ui.label(
                                                        RichText::new(&saved_label)
                                                            .size(10.5)
                                                            .color(pal.text_muted),
                                                    );
                                                }
                                            },
                                        );
                                    });
                                    ui.add_space(6.0);
                                    // a. Ghi chú (multiline, auto-save debounce).
                                    // DB lỗi → disable editor + nút thử lại.
                            let note_resp: Option<egui::Response> = if load_err.is_some() {
                                ui.label(
                                    RichText::new(tr(
                                        en,
                                        "Không tải được ghi chú (lỗi DB).",
                                        "Could not load notes (DB error).",
                                    ))
                                        .size(11.0)
                                        .color(pal.text_muted),
                                );
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(tr(en, "Thử lại", "Retry"))
                                                .size(11.0)
                                                .color(pal.primary_hover),
                                        )
                                        .fill(pal.soft_tint(pal.primary))
                                        .stroke(Stroke::new(1.0_f32, pal.soft_stroke(pal.primary)))
                                        .rounding(Rounding::same(6.0)),
                                    )
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    self.group_note_load_error.remove(&ws_id);
                                    self.group_note_loading.remove(&ws_id);
                                    self.group_note_loaded.remove(&ws_id);
                                }
                                None
                            } else {
                                Some(ui.add(
                                    egui::TextEdit::multiline(&mut draft_new)
                                        .hint_text(tr(
                                            en,
                                            "Ghi chú riêng cho nhóm này…",
                                            "Private notes for this group…",
                                        ))
                                        .desired_rows(3)
                                        .desired_width(f32::INFINITY)
                                        .margin(Margin::symmetric(6.0, 4.0)),
                                ))
                            };
                            if let Some(resp) = note_resp {
                                if resp.changed() {
                                    self.group_note_drafts.insert(ws_id.clone(), draft_new);
                                    self.group_note_edited_at
                                        .insert(ws_id.clone(), std::time::Instant::now());
                                    self.group_note_saved_label.insert(
                                        ws_id.clone(),
                                        tr(en, "Đang nhập…", "Typing…").to_string(),
                                    );
                                }
                            }
                                    // b. Thống kê (tính từ DB + RAM, rẻ). Nút Làm mới buộc tính lại.
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(tr(en, "Thống kê", "Statistics"))
                                                .size(12.0)
                                                .color(pal.text_primary)
                                                .strong(),
                                        );
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                let rb = egui::Button::new(
                                                    RichText::new(tr(en, "Làm mới", "Refresh"))
                                                        .size(10.5)
                                                        .color(pal.text_secondary),
                                                )
                                                .fill(Color32::TRANSPARENT)
                                                .frame(false);
                                                if ui
                                                    .add(rb)
                                                    .on_hover_cursor(CursorIcon::PointingHand)
                                                    .on_hover_text(tr(
                                                        en,
                                                        "Tính lại thống kê",
                                                        "Recalculate statistics",
                                                    ))
                                                    .clicked()
                                                {
                                                    self.group_stats_cache.remove(&ws_id);
                                                }
                                            },
                                        );
                                    });
                                    // Cache 30s để không tính lại mỗi frame.
                                    // DB + tính toán chạy worker thread (spawn + GuiEvent).
                                    let stats_fresh = self
                                        .group_stats_cache
                                        .get(&ws_id)
                                        .is_some_and(|(at, _)| {
                                            at.elapsed() < std::time::Duration::from_secs(30)
                                        });
                                    if !stats_fresh && !self.group_stats_loading.contains(&ws_id) {
                                        self.group_stats_loading.insert(ws_id.clone());
                                        let tid = ws_id.clone();
                                        let uin = self.user_uin.clone();
                                        let thread_now = self
                                            .threads
                                            .iter()
                                            .find(|t| t.id == tid)
                                            .cloned();
                                        let tx = self.event_tx.clone();
                                        std::thread::spawn(move || {
                                            let db = crate::store::db_path_for_account(&uin);
                                            // DB authoritative của acc đang dùng; mở lỗi
                                            // → chỉ tính trên RAM snapshot.
                                            let store =
                                                crate::store::MessageStore::open_no_migrate(&db).ok();
                                            let st =
                                                crate::group_stats::compute_group_stats(
                                                    store.as_ref(),
                                                    thread_now.as_ref(),
                                                );
                                            let _ = tx.send(crate::gui::GuiEvent::GroupStatsReady {
                                                thread_id: tid,
                                                uin,
                                                stats: st,
                                            });
                                        });
                                    }
                                    if let Some((_, st)) =
                                        self.group_stats_cache.get(&ws_id)
                                    {
                                        ui.label(
                                            RichText::new(if en {
                                                format!(
                                                    "Total {} msgs · Last 7d {} msgs",
                                                    st.total, st.last_7d
                                                )
                                            } else {
                                                format!(
                                                    "Tổng {} tin · 7 ngày {} tin",
                                                    st.total, st.last_7d
                                                )
                                            })
                                            .size(11.0)
                                            .color(pal.text_secondary),
                                        );
                                        // Bar mini 7 ngày (rect vẽ tay, cũ → mới).
                                        let max_day = st.daily.iter().max().copied().unwrap_or(0);
                                        if max_day > 0 {
                                            let (bar_rect, _) = ui.allocate_exact_size(
                                                Vec2::new(ui.available_width(), 28.0),
                                                Sense::hover(),
                                            );
                                            let bw = (bar_rect.width() - 6.0 * 6.0) / 7.0;
                                            for (i, c) in st.daily.iter().enumerate() {
                                                let h = if max_day == 0 {
                                                    0.0
                                                } else {
                                                    (*c as f32 / max_day as f32) * 22.0
                                                };
                                                let x0 = bar_rect.left()
                                                    + i as f32 * (bw + 6.0);
                                                let r = Rect::from_min_size(
                                                    Pos2::new(x0, bar_rect.bottom() - h),
                                                    Vec2::new(bw, h.max(2.0)),
                                                );
                                                ui.painter().rect_filled(
                                                    r,
                                                    Rounding::same(3.0),
                                                    if i == 6 {
                                                        pal.primary
                                                    } else {
                                                        pal.primary.linear_multiply(0.45)
                                                    },
                                                );
                                            }
                                        }
                                        if !st.top_senders.is_empty() {
                                            ui.add_space(4.0);
                                            ui.label(
                                                RichText::new(tr(
                                                    en,
                                                    "Top người gửi",
                                                    "Top senders",
                                                ))
                                                    .size(11.0)
                                                    .color(pal.text_primary)
                                                    .strong(),
                                            );
                                            for (name, cnt) in st.top_senders.iter().take(5) {
                                                ui.horizontal(|ui| {
                                                    ui.label(
                                                        RichText::new(truncate_chars(name, 18))
                                                            .size(11.0)
                                                            .color(pal.text_secondary),
                                                    );
                                                    ui.with_layout(
                                                        Layout::right_to_left(Align::Center),
                                                        |ui| {
                                                            ui.label(
                                                                RichText::new(format!("{cnt}"))
                                                                    .size(11.0)
                                                                    .color(pal.primary_hover)
                                                                    .strong(),
                                                            );
                                                        },
                                                    );
                                                });
                                            }
                                        }
                                        ui.add_space(4.0);
                                        ui.label(
                                            RichText::new(if en {
                                                format!(
                                                    "Photos {} · Files {} · Links {} · Voice {}",
                                                    st.photos, st.files, st.links, st.voices
                                                )
                                            } else {
                                                format!(
                                                    "Ảnh {} · File {} · Link {} · Voice {}",
                                                    st.photos, st.files, st.links, st.voices
                                                )
                                            })
                                            .size(11.0)
                                            .color(pal.text_secondary),
                                        );
                                        let peak_txt = match st.peak_hour {
                                            Some(h) if en => format!(
                                                "Peak hour: {:02}:00 ({} msgs)",
                                                h, st.peak_hour_count
                                            ),
                                            Some(h) => format!(
                                                "Giờ sôi động: {:02}h ({} tin)",
                                                h, st.peak_hour_count
                                            ),
                                            None => tr(
                                                en,
                                                "Giờ sôi động: —",
                                                "Peak hour: —",
                                            )
                                            .to_string(),
                                        };
                                        ui.label(
                                            RichText::new(peak_txt)
                                                .size(11.0)
                                                .color(pal.text_secondary),
                                        );
                                    }
                                    ui.add_space(10.0);
                                    // c. Theo dõi từ khóa.
                                    ui.label(
                                        RichText::new(tr(
                                            en,
                                            "Theo dõi từ khóa",
                                            "Keyword alerts",
                                        ))
                                            .size(12.0)
                                            .color(pal.text_primary)
                                            .strong(),
                                    );
                                    ui.add_space(4.0);
                                    let mut watch_input = self
                                        .group_watch_inputs
                                        .get(&ws_id)
                                        .cloned()
                                        .unwrap_or_default();
                                    ui.horizontal(|ui| {
                                        let ie = egui::TextEdit::singleline(&mut watch_input)
                                            .hint_text(tr(
                                                en,
                                                "Thêm từ khóa, Enter để theo dõi…",
                                                "Add keyword, press Enter to watch…",
                                            ))
                                            .desired_width(ui.available_width() - 52.0)
                                            .margin(Margin::symmetric(6.0, 3.0));
                                        let iresp = ui.add(ie);
                                        let add_clicked = ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(lucide::PLUS)
                                                        .size(13.0)
                                                        .color(pal.primary_hover),
                                                )
                                                .fill(Color32::TRANSPARENT)
                                                .frame(false),
                                            )
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .clicked();
                                        let enter_pressed = iresp.lost_focus()
                                            && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                        if add_clicked || enter_pressed {
                                            let kw = watch_input.trim().to_string();
                                            if !kw.is_empty() {
                                                if let Some(wtx) = WORKER_TX.get() {
                                                    let _ = wtx.send(WorkerCmd::AddGroupWatch {
                                                        uin: self.user_uin.clone(),
                                                        thread_id: ws_id.clone(),
                                                        keyword: kw,
                                                        en,
                                                    });
                                                }
                                                iresp.request_focus();
                                            }
                                        }
                                    });
                                    self.group_watch_inputs.insert(ws_id.clone(), watch_input);
                                    // List keyword + nút xóa từng cái.
                                    let kws = self
                                        .group_watch_cache
                                        .get(&ws_id)
                                        .cloned()
                                        .unwrap_or_default();
                                    let mut removed_kw: Option<String> = None;
                                    for kw in &kws {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(format!("🔎 {kw}"))
                                                    .size(11.0)
                                                    .color(pal.text_secondary),
                                            );
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    if ui
                                                        .add(
                                                            egui::Button::new(
                                                                RichText::new(lucide::X)
                                                                    .size(10.5)
                                                                    .color(pal.text_muted),
                                                            )
                                                            .fill(Color32::TRANSPARENT)
                                                            .frame(false),
                                                        )
                                                        .on_hover_cursor(CursorIcon::PointingHand)
                                                        .on_hover_text(tr(
                                                            en,
                                                            "Bỏ theo dõi từ khóa",
                                                            "Unwatch keyword",
                                                        ))
                                                        .clicked()
                                                    {
                                                        removed_kw = Some(kw.clone());
                                                    }
                                                },
                                            );
                                        });
                                    }
                                    if let Some(kw) = removed_kw {
                                        if let Some(wtx) = WORKER_TX.get() {
                                            let _ = wtx.send(WorkerCmd::RemoveGroupWatch {
                                                uin: self.user_uin.clone(),
                                                thread_id: ws_id.clone(),
                                                keyword: kw,
                                            });
                                        }
                                    }
                                    // Tin khớp mới nhất (10 tin, click nhảy tới tin dùng QuoteJump).
                                    if !kws.is_empty() {
                                        ui.add_space(4.0);
                                        ui.label(
                                            RichText::new(tr(
                                                en,
                                                "Tin khớp mới nhất",
                                                "Latest matches",
                                            ))
                                                .size(11.0)
                                                .color(pal.text_primary)
                                                .strong(),
                                        );
                                        let lower_kws: Vec<String> =
                                            kws.iter().map(|k| k.to_lowercase()).collect();
                                        let hits: Vec<(String, String, String, String)> = self
                                            .threads
                                            .iter()
                                            .find(|t| t.id == ws_id)
                                            .map(|t| {
                                                t.messages
                                                    .iter()
                                                    .rev()
                                                    .filter(|m| {
                                                        let hay = m.text.to_lowercase();
                                                        !hay.is_empty()
                                                            && lower_kws.iter().any(|k| {
                                                                !k.is_empty() && hay.contains(k)
                                                            })
                                                    })
                                                    .take(10)
                                                    .map(|m| {
                                                        (
                                                            m.id.clone(),
                                                            m.sender.clone(),
                                                            m.time.clone(),
                                                            m.text.clone(),
                                                        )
                                                    })
                                                    .collect()
                                            })
                                            .unwrap_or_default();
                                        if hits.is_empty() {
                                            ui.label(
                                                RichText::new(tr(
                                                    en,
                                                    "Chưa có tin nào khớp từ khóa.",
                                                    "No messages match watched keywords yet.",
                                                ))
                                                    .size(11.0)
                                                    .color(pal.text_muted),
                                            );
                                        } else {
                                            for (mid, sender, mtime, mtext) in hits {
                                                let preview: String = if mtext.chars().count() > 48
                                                {
                                                    let s: String =
                                                        mtext.chars().take(48).collect();
                                                    format!("{s}…")
                                                } else {
                                                    mtext.clone()
                                                };
                                                let btn = egui::Button::new(
                                                    RichText::new(format!(
                                                        "{sender} · {mtime}\n{preview}"
                                                    ))
                                                    .size(11.0)
                                                    .color(pal.text_secondary),
                                                )
                                                .fill(pal.bg_elevated)
                                                .stroke(Stroke::new(1.0_f32, pal.border))
                                                .rounding(Rounding::same(6.0))
                                                .min_size(Vec2::new(ui.available_width(), 0.0))
                                                .wrap();
                                                if ui
                                                    .add(btn)
                                                    .on_hover_cursor(CursorIcon::PointingHand)
                                                    .on_hover_text(tr(
                                                        en,
                                                        "Nhảy tới tin nhắn",
                                                        "Jump to message",
                                                    ))
                                                    .clicked()
                                                {
                                                    self.group_jump_pending = Some((ws_id.clone(), mid));
                                                }
                                            }
                                        }
                                    }
                                    ui.add_space(10.0);
                                    let sum_btn = egui::Button::new(
                                        RichText::new(tr(
                                            en,
                                            "✨ Tóm tắt nhóm",
                                            "✨ Summarize group",
                                        ))
                                            .size(11.5)
                                            .color(pal.primary_hover),
                                    )
                                    .fill(pal.soft_tint(pal.primary))
                                    .stroke(Stroke::new(1.0_f32, pal.soft_stroke(pal.primary)))
                                    .rounding(Rounding::same(6.0))
                                    .min_size(Vec2::new(ui.available_width(), 28.0));
                                    if ui
                                        .add(sum_btn)
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        let uin = self.user_uin.clone();
                                        let threads_snap = self.threads.clone();
                                        let gid = ws_id.clone();
                                        let tx = self.event_tx.clone();
                                        let base_url = self.settings.llm_base_url.clone();
                                        let api_key = self.settings.llm_api_key.clone();
                                        let model = self.settings.llm_model.clone();
                                        let en = self.is_en();
                                        self.group_summary_pending = Some(
                                            tr(
                                                en,
                                                "⏳ Đang tổng hợp tóm tắt nhóm…",
                                                "⏳ Generating group summary…",
                                            )
                                            .to_string(),
                                        );
                                        std::thread::spawn(move || {
                                            let format_err = |e: &dyn std::fmt::Display| {
                                                if en {
                                                    format!("⚠ Could not summarize group: {e}")
                                                } else {
                                                    format!("⚠ Không thể tóm tắt nhóm: {e}")
                                                }
                                            };
                                            let db = crate::store::db_path_for_account(&uin);
                                            let msg = match crate::store::MessageStore::open_no_migrate(&db) {
                                                Ok(store) => {
                                                    let gctx = crate::group_llm::build_group_context(
                                                        &store,
                                                        &threads_snap,
                                                        &gid,
                                                    );
                                                    let provider = crate::llm::UnifiedProvider::from_settings(
                                                        &base_url,
                                                        &api_key,
                                                        &model,
                                                    );
                                                    match crate::group_llm::LlmProvider::summarize(
                                                        &provider, &gctx,
                                                    ) {
                                                        Ok(s) => s,
                                                        Err(e) => format_err(&e),
                                                    }
                                                }
                                                Err(e) => format_err(&e),
                                            };
                                            let _ = tx.send(crate::gui::GuiEvent::GroupSummaryReady {
                                                message: msg,
                                            });
                                        });
                                    }
                                });
                            let scroll_id = Id::new(("drw_sec_ext_scroll", d_id.as_str()));
                            if ui.ctx().data(|d| d.get_temp::<bool>(scroll_id)).unwrap_or(false) {
                                ui.ctx().data_mut(|d| d.remove::<bool>(scroll_id));
                                let focus_rect = Rect::from_min_size(
                                    ws_resp.response.rect.min,
                                    Vec2::new(
                                        ws_resp.response.rect.width(),
                                        ws_resp.response.rect.height().min(260.0),
                                    ),
                                );
                                ui.scroll_to_rect(focus_rect, Some(Align::Center));
                            }
                        }
                            if let Some(m) = self.group_summary_pending.take() {
                                self.show_toast(m);
                            }
                            if let Some((tid, reference)) = self.group_jump_pending.take() {
                                let index = self
                                    .threads
                                    .iter()
                                    .find(|t| t.id == tid)
                                    .and_then(|thread| {
                                        crate::message_navigation::unique_reference_index(
                                            &thread.messages,
                                            &reference,
                                        )
                                    });
                                if index.is_some() {
                                    self.filter_starred_only = false;
                                    self.in_chat_search_open = false;
                                    self.in_chat_search_query.clear();
                                    self.search_return_banner = None;
                                    self.trigger_quote_jump(&tid, reference, None, 3);
                                    ctx.request_repaint();
                                } else {
                                    self.show_toast(tr(
                                        en,
                                        "Chưa tải tin nhắn gốc — hãy tải thêm lịch sử rồi thử lại.",
                                        "Original message not loaded — load more history and try again.",
                                    ));
                                }
                            }

                        // ── SECTION 3: Ảnh/Video (4-column grid + "Xem tất cả" like native Zalo) ──
                        {
                            let sec_media_id = Id::new(("drw_sec_media", d_id.as_str()));
                            let mut sec_media_open: bool =
                                ui.ctx().data(|d| d.get_temp(sec_media_id)).unwrap_or(true);
                            let all_media_id = Id::new(("drw_all_media", d_id.as_str()));
                            let mut show_all_media: bool =
                                ui.ctx().data(|d| d.get_temp(all_media_id)).unwrap_or(false);

                            egui::Frame::none()
                                .inner_margin(Margin::symmetric(16.0, 12.0))
                                .show(ui, |ui| {
                                    let hdr_resp = ui
                                        .horizontal(|ui| {
                                            ui.label(
                                                RichText::new(tr(en, "Ảnh/Video", "Photos/Videos"))
                                                    .size(13.0)
                                                    .color(pal.text_primary)
                                                    .strong(),
                                            );
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    ui.label(
                                                        RichText::new(if sec_media_open {
                                                            lucide::CHEVRON_DOWN
                                                        } else {
                                                            lucide::CHEVRON_RIGHT
                                                        })
                                                        .size(13.0)
                                                        .color(pal.text_secondary),
                                                    );
                                                },
                                            );
                                        })
                                        .response
                                        .interact(Sense::click());
                                    if hdr_resp.clicked() {
                                        sec_media_open = !sec_media_open;
                                        ui.ctx().data_mut(|d| d.insert_temp(sec_media_id, sec_media_open));
                                    }

                                    if sec_media_open {
                                        ui.add_space(8.0);
                                        if shared_photos.is_empty() {
                                            ui.label(
                                                RichText::new(tr(
                                                    en,
                                                    "Chưa có Ảnh/Video được chia sẻ trong hội thoại này",
                                                    "No photos or videos shared in this conversation yet",
                                                ))
                                                    .size(11.5)
                                                    .color(pal.text_muted),
                                            );
                                        } else {
                                            let limit = if show_all_media { 40 } else { 8 };
                                            let gap = 6.0_f32;
                                            let cell_sz =
                                                ((drawer_w - 32.0 - gap * 3.0) / 4.0).floor().max(48.0);
                                            for chunk in shared_photos
                                                .iter()
                                                .take(limit)
                                                .collect::<Vec<_>>()
                                                .chunks(4)
                                            {
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = gap;
                                                    for (tkey, thumb_u, full_u, ptitle) in chunk {
                                                        queue_sticker_fetch(
                                                            &self.sticker_textures,
                                                            &mut self.loading_stickers,
                                                            &self.failed_stickers,
                                                            tkey.clone(),
                                                            thumb_u.clone(),
                                                        );
                                                        let (cell_r, cell_resp) = ui
                                                            .allocate_exact_size(
                                                                Vec2::splat(cell_sz),
                                                                Sense::click(),
                                                            );
                                                        ui.painter().rect_filled(
                                                            cell_r,
                                                            Rounding::same(6.0),
                                                            pal.bg_elevated,
                                                        );
                                                        if let Some(tex) =
                                                            self.sticker_textures.get(tkey)
                                                        {
                                                            crate::gui::mark_texture_used(tkey);
                                                            ui.painter().image(
                                                                tex.id(),
                                                                cell_r,
                                                                Rect::from_min_max(
                                                                    Pos2::ZERO,
                                                                    Pos2::new(1.0, 1.0),
                                                                ),
                                                                Color32::WHITE,
                                                            );
                                                        } else {
                                                            draw_icon_image(
                                                                ui.painter(),
                                                                cell_r.center(),
                                                                18.0,
                                                                pal.text_muted,
                                                            );
                                                        }
                                                        ui.painter().rect_stroke(
                                                            cell_r,
                                                            Rounding::same(6.0),
                                                            Stroke::new(
                                                                1.0_f32,
                                                                if cell_resp.hovered() {
                                                                    pal.primary
                                                                } else {
                                                                    pal.border
                                                                },
                                                            ),
                                                        );
                                                        if cell_resp
                                                            .on_hover_cursor(CursorIcon::PointingHand)
                                                            .on_hover_text(tr(
                                                                en,
                                                                "Xem ảnh phóng to",
                                                                "View full-size photo",
                                                            ))
                                                            .clicked()
                                                        {
                                                            self.image_viewer =
                                                                Some(ImageViewerModal {
                                                                    tex_key: tkey.clone(),
                                                                    hd_tex_key: self
                                                                        .request_hd_texture(full_u),
                                                                    sr_tex_key: None,
                                                                    full_url: full_u.clone(),
                                                                    title: ptitle.clone(),
                                                                    sender: d_name.clone(),
                                                                    time: String::new(),
                                                                    zoom: 1.0,
                                                                    pan: Vec2::ZERO,
                                                                    gallery: Vec::new(),
                                                                    gallery_index: 0,
                                                                });
                                                        }
                                                    }
                                                });
                                                ui.add_space(gap);
                                            }

                                            ui.add_space(4.0);
                                            let view_all_btn = egui::Button::new(
                                                RichText::new(if show_all_media {
                                                    tr(en, "Thu gọn", "Collapse")
                                                } else {
                                                    tr(en, "Xem tất cả", "View all")
                                                })
                                                .size(12.0)
                                                .color(pal.text_primary)
                                                .strong(),
                                            )
                                            .fill(pal.bg_elevated)
                                            .stroke(Stroke::new(1.0_f32, pal.border))
                                            .rounding(Rounding::same(6.0))
                                            .min_size(Vec2::new(drawer_w - 32.0, 30.0));
                                            if ui
                                                .add(view_all_btn)
                                                .on_hover_cursor(CursorIcon::PointingHand)
                                                .clicked()
                                            {
                                                show_all_media = !show_all_media;
                                                ui.ctx().data_mut(|d| {
                                                    d.insert_temp(all_media_id, show_all_media)
                                                });
                                            }
                                        }
                                    }
                                });

                            let (sep_media, _) =
                                ui.allocate_exact_size(Vec2::new(drawer_w, 6.0), Sense::hover());
                            ui.painter().rect_filled(sep_media, Rounding::ZERO, pal.bg_app);
                        }

                        // ── SECTION 4: File (Colored file badges + "Xem tất cả" like native Zalo) ──
                        {
                            let sec_file_id = Id::new(("drw_sec_file", d_id.as_str()));
                            let mut sec_file_open: bool =
                                ui.ctx().data(|d| d.get_temp(sec_file_id)).unwrap_or(true);
                            let all_file_id = Id::new(("drw_all_file", d_id.as_str()));
                            let mut show_all_files: bool =
                                ui.ctx().data(|d| d.get_temp(all_file_id)).unwrap_or(false);

                            egui::Frame::none()
                                .inner_margin(Margin::symmetric(16.0, 12.0))
                                .show(ui, |ui| {
                                    let hdr_resp = ui
                                        .horizontal(|ui| {
                                            ui.label(
                                                RichText::new(tr(en, "File", "Files"))
                                                    .size(13.0)
                                                    .color(pal.text_primary)
                                                    .strong(),
                                            );
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    ui.label(
                                                        RichText::new(if sec_file_open {
                                                            lucide::CHEVRON_DOWN
                                                        } else {
                                                            lucide::CHEVRON_RIGHT
                                                        })
                                                        .size(13.0)
                                                        .color(pal.text_secondary),
                                                    );
                                                },
                                            );
                                        })
                                        .response
                                        .interact(Sense::click());
                                    if hdr_resp.clicked() {
                                        sec_file_open = !sec_file_open;
                                        ui.ctx().data_mut(|d| d.insert_temp(sec_file_id, sec_file_open));
                                    }

                                    if sec_file_open {
                                        ui.add_space(8.0);
                                        if shared_files.is_empty() {
                                            ui.label(
                                                RichText::new(tr(
                                                    en,
                                                    "Chưa có File được chia sẻ trong hội thoại này",
                                                    "No files shared in this conversation yet",
                                                ))
                                                    .size(11.5)
                                                    .color(pal.text_muted),
                                            );
                                        } else {
                                            let limit = if show_all_files { 30 } else { 3 };
                                            for (fmid, fname, furl, flocal, badge, bcol, sub_lbl, ftime) in
                                                shared_files.iter().take(limit)
                                            {
                                                let row_resp = ui
                                                    .horizontal(|ui| {
                                                        let (icon_r, _) = ui.allocate_exact_size(
                                                            Vec2::new(36.0, 36.0),
                                                            Sense::hover(),
                                                        );
                                                        ui.painter().rect_filled(
                                                            icon_r,
                                                            Rounding::same(8.0),
                                                            *bcol,
                                                        );
                                                        if *badge == "PLAY" {
                                                            draw_icon_play(
                                                                ui.painter(),
                                                                icon_r.center(),
                                                                13.5,
                                                                Color32::WHITE,
                                                            );
                                                        } else {
                                                            ui.painter().text(
                                                                icon_r.center(),
                                                                egui::Align2::CENTER_CENTER,
                                                                *badge,
                                                                FontId::proportional(12.5),
                                                                Color32::WHITE,
                                                            );
                                                        }
                                                        ui.add_space(8.0);
                                                        let text_col_w =
                                                            (drawer_w - 32.0 - 46.0).max(100.0);
                                                        ui.allocate_ui_with_layout(
                                                            Vec2::new(text_col_w, 36.0),
                                                            Layout::top_down(Align::Min),
                                                            |ui| {
                                                                ui.spacing_mut().item_spacing.y = 2.0;
                                                                ui.add(
                                                                    egui::Label::new(
                                                                        RichText::new(truncate_chars(
                                                                            fname, 28,
                                                                        ))
                                                                        .size(12.2)
                                                                        .color(pal.text_primary)
                                                                        .strong(),
                                                                    )
                                                                    .truncate(),
                                                                );
                                                                ui.horizontal(|ui| {
                                                                    ui.label(
                                                                        RichText::new(sub_lbl)
                                                                            .size(10.8)
                                                                            .color(pal.text_muted),
                                                                    );
                                                                    let (clk_r, _) = ui.allocate_exact_size(
                                                                        Vec2::new(11.0, 11.0),
                                                                        Sense::hover(),
                                                                    );
                                                                    draw_icon_clock(
                                                                        ui.painter(),
                                                                        clk_r.center(),
                                                                        10.5,
                                                                        pal.text_muted,
                                                                    );
                                                                    ui.with_layout(
                                                                        Layout::right_to_left(
                                                                            Align::Center,
                                                                        ),
                                                                        |ui| {
                                                                            ui.label(
                                                                                RichText::new(ftime)
                                                                                    .size(10.8)
                                                                                    .color(
                                                                                        pal.text_muted,
                                                                                    ),
                                                                            );
                                                                        },
                                                                    );
                                                                });
                                                            },
                                                        );
                                                    })
                                                    .response
                                                    .interact(Sense::click())
                                                    .on_hover_cursor(CursorIcon::PointingHand)
                                                    .on_hover_text(format!(
                                                        "{}: {fname}",
                                                        tr(en, "Tải tập tin", "Download file")
                                                    ));
                                                if row_resp.clicked() {
                                                    if let Some(ref lp) = flocal {
                                                        if let Err(e) =
                                                            super::messages::open_local_media_file(
                                                                std::path::Path::new(lp),
                                                            )
                                                        {
                                                            self.show_toast(format!(
                                                                "⚠️ {e} — {}",
                                                                tr(
                                                                    en,
                                                                    "Đã mở thư mục chứa tệp",
                                                                    "Opened containing folder",
                                                                )
                                                            ));
                                                            super::reveal_in_file_manager(lp);
                                                        }
                                                    } else if !furl.is_empty() {
                                                        self.show_toast(if en {
                                                            format!("⏳ Downloading \"{fname}\"…")
                                                        } else {
                                                            format!("⏳ Đang tải tập tin \"{fname}\"…")
                                                        });
                                                        if let Some(tx) = WORKER_TX.get() {
                                                            let _ =
                                                                tx.send(WorkerCmd::DownloadFile {
                                                                    msg_id: fmid.clone(),
                                                                    url: furl.clone(),
                                                                    file_name: fname.clone(),
                                                                    download_dir: self
                                                                        .settings
                                                                        .download_dir
                                                                        .clone(),
                                                                    local_path: None,
                                                                    open_after: false,
                                                                });
                                                        }
                                                    } else {
                                                        self.show_toast(
                                                            tr(
                                                                en,
                                                                "Tập tin từ lịch sử cũ không còn đường dẫn tải",
                                                                "File from old history no longer has a download link",
                                                            )
                                                            .to_string(),
                                                        );
                                                    }
                                                }
                                                ui.add_space(6.0);
                                            }

                                            ui.add_space(2.0);
                                            let view_all_btn = egui::Button::new(
                                                RichText::new(if show_all_files {
                                                    tr(en, "Thu gọn", "Collapse")
                                                } else {
                                                    tr(en, "Xem tất cả", "View all")
                                                })
                                                .size(12.0)
                                                .color(pal.text_primary)
                                                .strong(),
                                            )
                                            .fill(pal.bg_elevated)
                                            .stroke(Stroke::new(1.0_f32, pal.border))
                                            .rounding(Rounding::same(6.0))
                                            .min_size(Vec2::new(drawer_w - 32.0, 30.0));
                                            if ui
                                                .add(view_all_btn)
                                                .on_hover_cursor(CursorIcon::PointingHand)
                                                .clicked()
                                            {
                                                show_all_files = !show_all_files;
                                                ui.ctx().data_mut(|d| {
                                                    d.insert_temp(all_file_id, show_all_files)
                                                });
                                            }
                                        }
                                    }
                                });

                            let (sep_f, _) =
                                ui.allocate_exact_size(Vec2::new(drawer_w, 6.0), Sense::hover());
                            ui.painter().rect_filled(sep_f, Rounding::ZERO, pal.bg_app);
                        }

                        // ── SECTION 5: Link (Title + blue domain + "Xem tất cả" like native Zalo) ──
                        {
                            let sec_link_id = Id::new(("drw_sec_link", d_id.as_str()));
                            let mut sec_link_open: bool =
                                ui.ctx().data(|d| d.get_temp(sec_link_id)).unwrap_or(true);
                            let all_link_id = Id::new(("drw_all_link", d_id.as_str()));
                            let mut show_all_links: bool =
                                ui.ctx().data(|d| d.get_temp(all_link_id)).unwrap_or(false);

                            egui::Frame::none()
                                .inner_margin(Margin::symmetric(16.0, 12.0))
                                .show(ui, |ui| {
                                    let hdr_resp = ui
                                        .horizontal(|ui| {
                                            ui.label(
                                                RichText::new(tr(en, "Link", "Links"))
                                                    .size(13.0)
                                                    .color(pal.text_primary)
                                                    .strong(),
                                            );
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    ui.label(
                                                        RichText::new(if sec_link_open {
                                                            lucide::CHEVRON_DOWN
                                                        } else {
                                                            lucide::CHEVRON_RIGHT
                                                        })
                                                        .size(13.0)
                                                        .color(pal.text_secondary),
                                                    );
                                                },
                                            );
                                        })
                                        .response
                                        .interact(Sense::click());
                                    if hdr_resp.clicked() {
                                        sec_link_open = !sec_link_open;
                                        ui.ctx().data_mut(|d| d.insert_temp(sec_link_id, sec_link_open));
                                    }

                                    if sec_link_open {
                                        ui.add_space(8.0);
                                        if shared_links.is_empty() {
                                            ui.label(
                                                RichText::new(tr(
                                                    en,
                                                    "Chưa có Link được chia sẻ trong hội thoại này",
                                                    "No links shared in this conversation yet",
                                                ))
                                                    .size(11.5)
                                                    .color(pal.text_muted),
                                            );
                                        } else {
                                            let limit = if show_all_links { 30 } else { 3 };
                                            for (ltitle, lurl, ldomain, ltime) in
                                                shared_links.iter().take(limit)
                                            {
                                                let row_resp = ui
                                                    .horizontal(|ui| {
                                                        let (icon_r, _) = ui.allocate_exact_size(
                                                            Vec2::new(36.0, 36.0),
                                                            Sense::hover(),
                                                        );
                                                        ui.painter().rect_filled(
                                                            icon_r,
                                                            Rounding::same(8.0),
                                                            pal.bg_elevated,
                                                        );
                                                        ui.painter().rect_stroke(
                                                            icon_r,
                                                            Rounding::same(8.0),
                                                            Stroke::new(1.0_f32, pal.border),
                                                        );
                                                        ui.painter().text(
                                                            icon_r.center(),
                                                            egui::Align2::CENTER_CENTER,
                                                            "🔗",
                                                            FontId::proportional(14.0),
                                                            pal.primary_hover,
                                                        );
                                                        ui.add_space(8.0);
                                                        let text_col_w =
                                                            (drawer_w - 32.0 - 46.0).max(100.0);
                                                        ui.allocate_ui_with_layout(
                                                            Vec2::new(text_col_w, 36.0),
                                                            Layout::top_down(Align::Min),
                                                            |ui| {
                                                                ui.spacing_mut().item_spacing.y = 2.0;
                                                                ui.add(
                                                                    egui::Label::new(
                                                                        RichText::new(truncate_chars(
                                                                            ltitle, 28,
                                                                        ))
                                                                        .size(12.2)
                                                                        .color(pal.text_primary)
                                                                        .strong(),
                                                                    )
                                                                    .truncate(),
                                                                );
                                                                ui.horizontal(|ui| {
                                                                    ui.label(
                                                                        RichText::new(truncate_chars(
                                                                            ldomain, 20,
                                                                        ))
                                                                        .size(11.0)
                                                                        .color(pal.primary_hover),
                                                                    );
                                                                    ui.with_layout(
                                                                        Layout::right_to_left(
                                                                            Align::Center,
                                                                        ),
                                                                        |ui| {
                                                                            ui.label(
                                                                                RichText::new(ltime)
                                                                                    .size(10.8)
                                                                                    .color(
                                                                                        pal.text_muted,
                                                                                    ),
                                                                            );
                                                                        },
                                                                    );
                                                                });
                                                            },
                                                        );
                                                    })
                                                    .response
                                                    .interact(Sense::click())
                                                    .on_hover_cursor(CursorIcon::PointingHand)
                                                    .on_hover_text(lurl);
                                                if row_resp.clicked() {
                                                    ui.ctx()
                                                        .open_url(egui::OpenUrl::new_tab(lurl));
                                                }
                                                ui.add_space(6.0);
                                            }

                                            ui.add_space(2.0);
                                            let view_all_btn = egui::Button::new(
                                                RichText::new(if show_all_links {
                                                    tr(en, "Thu gọn", "Collapse")
                                                } else {
                                                    tr(en, "Xem tất cả", "View all")
                                                })
                                                .size(12.0)
                                                .color(pal.text_primary)
                                                .strong(),
                                            )
                                            .fill(pal.bg_elevated)
                                            .stroke(Stroke::new(1.0_f32, pal.border))
                                            .rounding(Rounding::same(6.0))
                                            .min_size(Vec2::new(drawer_w - 32.0, 30.0));
                                            if ui
                                                .add(view_all_btn)
                                                .on_hover_cursor(CursorIcon::PointingHand)
                                                .clicked()
                                            {
                                                show_all_links = !show_all_links;
                                                ui.ctx().data_mut(|d| {
                                                    d.insert_temp(all_link_id, show_all_links)
                                                });
                                            }
                                        }
                                    }
                                });

                            let (sep_l, _) =
                                ui.allocate_exact_size(Vec2::new(drawer_w, 6.0), Sense::hover());
                            ui.painter().rect_filled(sep_l, Rounding::ZERO, pal.bg_app);
                        }

                        // ── SECTION 6: Thiết lập bảo mật (Tin nhắn tự xóa + Ẩn trò chuyện) ──
                        {
                            let sec_sec_id = Id::new(("drw_sec_security", d_id.as_str()));
                            let mut sec_sec_open: bool =
                                ui.ctx().data(|d| d.get_temp(sec_sec_id)).unwrap_or(true);
                            let is_hidden = self.settings.hidden_threads.contains(d_id);

                            egui::Frame::none()
                                .inner_margin(Margin::symmetric(16.0, 12.0))
                                .show(ui, |ui| {
                                    let hdr_resp = ui
                                        .horizontal(|ui| {
                                            ui.label(
                                                RichText::new(tr(
                                                    en,
                                                    "Thiết lập bảo mật",
                                                    "Privacy & security",
                                                ))
                                                    .size(13.0)
                                                    .color(pal.text_primary)
                                                    .strong(),
                                            );
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    ui.label(
                                                        RichText::new(if sec_sec_open {
                                                            lucide::CHEVRON_DOWN
                                                        } else {
                                                            lucide::CHEVRON_RIGHT
                                                        })
                                                        .size(13.0)
                                                        .color(pal.text_secondary),
                                                    );
                                                },
                                            );
                                        })
                                        .response
                                        .interact(Sense::click());
                                    if hdr_resp.clicked() {
                                        sec_sec_open = !sec_sec_open;
                                        ui.ctx().data_mut(|d| d.insert_temp(sec_sec_id, sec_sec_open));
                                    }

                                    if sec_sec_open {
                                        ui.add_space(8.0);
                                        // Row 1: Tin nhắn tự xóa
                                        let vanish_sub = match d_vanish {
                                            Some(v) if v.duration_sec > 0 && en => format!(
                                                "Enabled ({}s)",
                                                v.duration_sec
                                            ),
                                            Some(v) if v.duration_sec > 0 => format!(
                                                "Đang bật ({} giây)",
                                                v.duration_sec
                                            ),
                                            _ if d_is_group => tr(
                                                en,
                                                "Chỉ dành cho trưởng nhóm",
                                                "Group owner only",
                                            )
                                            .to_string(),
                                            _ => tr(en, "Không tự xóa", "Off").to_string(),
                                        };
                                        let v_resp = ui
                                            .horizontal(|ui| {
                                                ui.label(
                                                    RichText::new("⏱")
                                                        .size(14.0)
                                                        .color(pal.text_muted),
                                                );
                                                ui.add_space(8.0);
                                                ui.vertical(|ui| {
                                                    ui.spacing_mut().item_spacing.y = 1.0;
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "{} {}",
                                                            tr(
                                                                en,
                                                                "Tin nhắn tự xóa",
                                                                "Disappearing messages",
                                                            ),
                                                            lucide::INFO
                                                        ))
                                                        .size(12.2)
                                                        .color(pal.text_secondary),
                                                    );
                                                    ui.label(
                                                        RichText::new(vanish_sub)
                                                            .size(11.0)
                                                            .color(pal.text_muted),
                                                    );
                                                });
                                            })
                                            .response
                                            .interact(Sense::click())
                                            .on_hover_cursor(CursorIcon::PointingHand);
                                        if v_resp.clicked() {
                                            self.vanish_picker_open = !self.vanish_picker_open;
                                        }

                                        ui.add_space(10.0);
                                        // Row 2: Ẩn trò chuyện + Toggle Switch
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new("👁")
                                                    .size(13.5)
                                                    .color(pal.text_secondary),
                                            );
                                            ui.add_space(8.0);
                                            ui.label(
                                                RichText::new(tr(
                                                    en,
                                                    "Ẩn trò chuyện",
                                                    "Hide conversation",
                                                ))
                                                    .size(12.3)
                                                    .color(pal.text_primary),
                                            );
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    let (sw_r, sw_resp) = ui.allocate_exact_size(
                                                        Vec2::new(36.0, 20.0),
                                                        Sense::click(),
                                                    );
                                                    ui.painter().rect_filled(
                                                        sw_r,
                                                        Rounding::same(10.0),
                                                        if is_hidden {
                                                            pal.primary
                                                        } else {
                                                            pal.border
                                                        },
                                                    );
                                                    let knob_x = if is_hidden {
                                                        sw_r.right() - 10.0
                                                    } else {
                                                        sw_r.left() + 10.0
                                                    };
                                                    ui.painter().circle_filled(
                                                        Pos2::new(knob_x, sw_r.center().y),
                                                        7.5,
                                                        Color32::WHITE,
                                                    );
                                                    if sw_resp
                                                        .on_hover_cursor(CursorIcon::PointingHand)
                                                        .clicked()
                                                    {
                                                        let new_hide = !is_hidden;
                                                        if !new_hide
                                                            && self.is_thread_hidden_locked(
                                                                d_id, is_hidden,
                                                            )
                                                        {
                                                            self.open_hidden_pin_modal(
                                                                HiddenPinAction::UnhideThread {
                                                                    thread_id: d_id.clone(),
                                                                    is_group: d_is_group,
                                                                },
                                                            );
                                                        } else {
                                                            self.apply_hide_thread(
                                                                d_id.clone(),
                                                                d_is_group,
                                                                new_hide,
                                                            );
                                                        }
                                                    }
                                                },
                                            );
                                        });
                                    }
                                });

                            let (sep_s, _) =
                                ui.allocate_exact_size(Vec2::new(drawer_w, 6.0), Sense::hover());
                            ui.painter().rect_filled(sep_s, Rounding::ZERO, pal.bg_app);
                        }

                        if let Some((d_id2, _, _, _, _, _)) = &thread_meta {
                            let ws_id2 = d_id2.clone();
                            let sec_scr_id = Id::new(("drw_sec_script", ws_id2.as_str()));
                            let mut sec_scr_open: bool =
                                ui.ctx().data(|d| d.get_temp(sec_scr_id)).unwrap_or(false);
                            egui::Frame::none()
                                .inner_margin(Margin::symmetric(16.0, 12.0))
                                .show(ui, |ui| {
                                    let hdr_resp = ui
                                        .horizontal(|ui| {
                                            ui.label(
                                                RichText::new(tr(
                                                    en,
                                                    "Tự động hóa & Script",
                                                    "Automation & Scripts",
                                                ))
                                                    .size(13.0)
                                                    .color(pal.text_primary)
                                                    .strong(),
                                            );
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    ui.label(
                                                        RichText::new(if sec_scr_open {
                                                            lucide::CHEVRON_DOWN
                                                        } else {
                                                            lucide::CHEVRON_RIGHT
                                                        })
                                                        .size(13.0)
                                                        .color(pal.text_secondary),
                                                    );
                                                },
                                            );
                                        })
                                        .response
                                        .interact(Sense::click());
                                    if hdr_resp.clicked() {
                                        sec_scr_open = !sec_scr_open;
                                        ui.ctx().data_mut(|d| d.insert_temp(sec_scr_id, sec_scr_open));
                                    }
                                    if sec_scr_open {
                                        ui.add_space(8.0);
                                        self.render_script_tab(ui, pal, &ws_id2);
                                    }
                                });

                            let (sep_sc, _) =
                                ui.allocate_exact_size(Vec2::new(drawer_w, 6.0), Sense::hover());
                            ui.painter().rect_filled(sep_sc, Rounding::ZERO, pal.bg_app);
                        }

                        // ── SECTION 8: Báo xấu / Xoá lịch sử trò chuyện / Rời nhóm (Zalo style) ──
                        egui::Frame::none()
                            .inner_margin(Margin::symmetric(16.0, 12.0))
                            .show(ui, |ui| {
                                let danger_col = pal.danger_text;

                                let rep_resp = ui
                                    .horizontal(|ui| {
                                        let (warn_r, _) = ui.allocate_exact_size(
                                            Vec2::new(14.0, 14.0),
                                            Sense::hover(),
                                        );
                                        draw_icon_warning(
                                            ui.painter(),
                                            warn_r.center(),
                                            13.5,
                                            pal.text_secondary,
                                        );
                                        ui.add_space(8.0);
                                        ui.label(
                                            RichText::new(tr(en, "Báo xấu", "Report"))
                                                .size(12.5)
                                                .color(pal.text_primary),
                                        );
                                    })
                                    .response
                                    .interact(Sense::click())
                                    .on_hover_cursor(CursorIcon::PointingHand);
                                if rep_resp.clicked() {
                                    let disp = display_thread_name(d_name, en);
                                    self.show_toast(if en {
                                        format!("🚩 Reported conversation \"{disp}\" to Zalo")
                                    } else {
                                        format!("🚩 Đã gửi báo xấu hội thoại \"{disp}\" tới hệ thống Zalo")
                                    });
                                }

                                ui.add_space(10.0);
                                let del_resp = ui
                                    .horizontal(|ui| {
                                        ui.label(
                                            RichText::new(lucide::TRASH_2)
                                                .size(13.5)
                                                .color(danger_col),
                                        );
                                        ui.add_space(8.0);
                                        ui.label(
                                            RichText::new(tr(
                                                en,
                                                "Xoá lịch sử trò chuyện",
                                                "Clear chat history",
                                            ))
                                                .size(12.5)
                                                .color(danger_col),
                                        );
                                    })
                                    .response
                                    .interact(Sense::click())
                                    .on_hover_cursor(CursorIcon::PointingHand);
                                if del_resp.clicked() {
                                    if let Some(wtx) = WORKER_TX.get() {
                                        let _ = wtx.send(WorkerCmd::DeleteLocalThread {
                                            uin: self.user_uin.clone(),
                                            thread_id: d_id.clone(),
                                        });
                                    }
                                    if let Some(th) =
                                        self.threads.iter_mut().find(|t| &t.id == d_id)
                                    {
                                        th.messages.clear();
                                        th.preview = "Đã xoá lịch sử trò chuyện".to_string();
                                    }
                                    self.persist_threads_async();
                                    self.show_toast(tr(
                                        en,
                                        "🗑️ Đã xoá lịch sử trò chuyện",
                                        "🗑️ Chat history cleared",
                                    ));
                                }

                                if d_is_group {
                                    ui.add_space(10.0);
                                    let leave_resp = ui
                                        .horizontal(|ui| {
                                            ui.label(
                                                RichText::new(lucide::LOG_OUT)
                                                    .size(13.5)
                                                    .color(danger_col),
                                            );
                                            ui.add_space(8.0);
                                            ui.label(
                                                RichText::new(tr(en, "Rời nhóm", "Leave group"))
                                                    .size(12.5)
                                                    .color(danger_col),
                                            );
                                        })
                                        .response
                                        .interact(Sense::click())
                                        .on_hover_cursor(CursorIcon::PointingHand);
                                    if leave_resp.clicked() {
                                        self.pending_leave_group = Some((
                                            self.selected_thread_index,
                                            d_id.to_string(),
                                            d_name.to_string(),
                                        ));
                                    }
                                }
                            });

                        ui.add(egui::Separator::default().spacing(1.0));

                        egui::Frame::none()
                            .fill(pal.bg_app)
                            .inner_margin(Margin::symmetric(16.0, 12.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(tr(
                                            en,
                                            "Tổng số tin nhắn:",
                                            "Total messages:",
                                        ))
                                            .size(11.5)
                                            .color(pal.text_muted),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(
                                            RichText::new(if en {
                                                let noun = if d_msg_count == 1 {
                                                    "message"
                                                } else {
                                                    "messages"
                                                };
                                                format!("{d_msg_count} {noun}")
                                            } else {
                                                format!("{d_msg_count} tin nhắn")
                                            })
                                                .size(11.5)
                                                .color(pal.text_secondary)
                                                .strong(),
                                        );
                                    });
                                });
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(tr(
                                            en,
                                            "Mã định danh (ID):",
                                            "Conversation ID:",
                                        ))
                                            .size(11.5)
                                            .color(pal.text_muted),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let char_cnt = d_id.chars().count();
                                        let short_id = if char_cnt > 10 {
                                            let prefix: String = d_id.chars().take(4).collect();
                                            let suffix: String =
                                                d_id.chars().skip(char_cnt - 4).collect();
                                            format!("{prefix}...{suffix}")
                                        } else {
                                            d_id.clone()
                                        };
                                        let (id_rect, id_resp) = ui.allocate_exact_size(
                                            Vec2::new(98.0, 22.0),
                                            Sense::click(),
                                        );
                                        ui.painter().rect_filled(
                                            id_rect,
                                            Rounding::same(5.0),
                                            if id_resp.hovered() {
                                                pal.bg_hover
                                            } else {
                                                pal.bg_elevated
                                            },
                                        );
                                        ui.painter().text(
                                            Pos2::new(id_rect.left() + 7.0, id_rect.center().y),
                                            egui::Align2::LEFT_CENTER,
                                            short_id,
                                            FontId::monospace(10.5),
                                            pal.text_secondary,
                                        );
                                        draw_icon_copy(
                                            ui.painter(),
                                            Pos2::new(id_rect.right() - 10.0, id_rect.center().y),
                                            11.5,
                                            pal.text_secondary,
                                        );
                                        if id_resp
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .on_hover_text(format!(
                                                "{}: {d_id}",
                                                tr(en, "Sao chép ID", "Copy ID")
                                            ))
                                            .clicked()
                                        {
                                            ui.ctx().copy_text(d_id.clone());
                                            self.show_toast(tr(
                                                en,
                                                "Đã sao chép ID hội thoại vào bộ nhớ tạm",
                                                "Conversation ID copied to clipboard",
                                            ));
                                        }
                                    });
                                });
                            });
                        ui.add_space(18.0);
                            });
                };
                if is_compact_w {
                    let screen = ctx.screen_rect();
                    let top_offset = ctx.available_rect().top();
                    let avail_h = (screen.bottom() - top_offset).max(160.0);
                    let x_pos = egui::lerp(
                        (screen.right() + 12.0)..=(screen.right() - drawer_w),
                        drawer_slide_t,
                    );
                    let backdrop_alpha = (110.0 * drawer_slide_t).round() as u8;
                    if backdrop_alpha > 0 {
                        egui::Area::new(egui::Id::new("info_drawer_backdrop"))
                            .order(egui::Order::Middle)
                            .fixed_pos(Pos2::new(screen.left(), top_offset))
                            .show(ctx, |ui| {
                                let dim_rect = egui::Rect::from_min_size(
                                    Pos2::new(screen.left(), top_offset),
                                    Vec2::new((screen.width() - drawer_w * drawer_slide_t).max(0.0), avail_h),
                                );
                                ui.painter().rect_filled(
                                    dim_rect,
                                    0.0,
                                    Color32::from_black_alpha(backdrop_alpha),
                                );
                                if ui.allocate_rect(dim_rect, Sense::click()).clicked() {
                                    close_drawer_requested = true;
                                }
                            });
                    }
                    egui::Area::new(egui::Id::new("conversation_info_drawer_overlay"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(Pos2::new(x_pos, top_offset))
                        .show(ctx, |ui| {
                            egui::Frame::none()
                                .fill(pal.bg_sidebar)
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .shadow(egui::epaint::Shadow {
                                    offset: Vec2::new(-4.0, 2.0),
                                    blur: 14.0,
                                    spread: 0.0,
                                    color: Color32::from_black_alpha(64),
                                })
                                .show(ui, |ui| {
                                    ui.set_width(drawer_w);
                                    ui.set_min_height(avail_h);
                                    ui.set_max_height(avail_h);
                                    render_drawer_inner(ui, &mut close_drawer_requested);
                                });
                        });
                } else {
                    egui::SidePanel::right("conversation_info_drawer")
                        .resizable(false)
                        .exact_width(drawer_w)
                        .frame(
                            egui::Frame::none()
                                .fill(pal.bg_sidebar)
                                .stroke(Stroke::new(1.0_f32, pal.border)),
                        )
                        .show(ctx, |ui| {
                            render_drawer_inner(ui, &mut close_drawer_requested);
                        });
                }
                if close_drawer_requested {
                    self.info_drawer_open = false;
                    if !is_compact_w {
                        self.settings.info_drawer_open = false;
                        self.settings.save();
                    }
                }
            }
        }

        if let Some(m) = open_chat_member {
            let fallback = Thread {
                presentation: Default::default(),
                unread: Default::default(),
                id: m.id.clone(),
                name: m.name.clone(),
                preview: "Bắt đầu cuộc trò chuyện".to_string(),
                time: crate::ui::clock(),
                avatar: m.avatar.clone(),
                is_group: false,
                messages: Vec::new(),
                vanish: None,
            };
            self.open_conversation_by_id(&m.id, Some(fallback), Default::default());
            self.show_toast(if en {
                format!("Opened conversation with {}", m.name)
            } else {
                format!("Đã mở cuộc trò chuyện với {}", m.name)
            });
        }

        if let Some(uid) = view_profile_member {
            self.feed_modal_open = true;
            self.feed_modal_tab = FeedModalTab::Profile;
            self.feed_target_uid = uid.clone();
            self.feed_loading_profile = true;
            self.feed_profile_error = None;
            self.trigger_feed_timeline_load();
            if let Some(tx) = WORKER_TX.get() {
                let _ = tx.send(WorkerCmd::FetchSocialProfile { target_uid: uid });
            }
        }

        // 4. CENTRAL CHAT AREA (Clean Header, Messages Stream, Icon Toolbar)
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(pal.bg_chat_canvas))
            .show(ctx, |ui| {
                let central_rect = ui.max_rect();
                ui.set_clip_rect(central_rect);
                ui.set_max_width(central_rect.width());
                let header_narrow = central_rect.width() < 460.0;
                let header_compact = central_rect.width() < 560.0;
                if let Some((thread_id, thread_name, thread_avatar, is_group, _msg_count, thread_vanish)) =
                    thread_meta
                {
                    if selected_is_hidden_locked {
                        ui.vertical_centered(|ui| {
                            ui.add_space(110.0);
                            egui::Frame::none()
                                .fill(pal.bg_elevated)
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .rounding(Rounding::same(12.0))
                                .inner_margin(Margin::symmetric(24.0, 20.0))
                                .show(ui, |ui| {
                                    ui.set_max_width(320.0);
                                    ui.vertical_centered(|ui| {
                                        let (ic_r, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                                        ui.painter().circle_filled(ic_r.center(), 20.0, pal.soft_tint(pal.primary));
                                        draw_lucide_icon(ui.painter(), ic_r.center(), lucide::LOCK, 18.0, pal.primary_hover);
                                        ui.add_space(10.0);
                                        ui.label(
                                            RichText::new(tr(
                                                en,
                                                "Cuộc trò chuyện này đã được ẩn",
                                                "This conversation is hidden",
                                            ))
                                                .size(14.5)
                                                .color(pal.text_primary)
                                                .strong(),
                                        );
                                        ui.add_space(4.0);
                                        ui.label(
                                            RichText::new(tr(
                                                en,
                                                "Nhập mã PIN 4 số để mở khoá và xem nội dung.",
                                                "Enter your 4-digit PIN to unlock and view messages.",
                                            ))
                                                .size(12.2)
                                                .color(pal.text_secondary),
                                        );
                                        ui.add_space(14.0);
                                        let btn = egui::Button::new(
                                            RichText::new(tr(
                                                en,
                                                "Mở khoá bằng mã PIN",
                                                "Unlock with PIN",
                                            ))
                                                .size(12.8)
                                                .color(pal.primary_fg)
                                                .strong(),
                                        )
                                        .fill(pal.primary)
                                        .stroke(Stroke::NONE)
                                        .rounding(Rounding::same(7.0))
                                        .min_size(Vec2::new(170.0, 32.0));
                                        if ui.add(btn).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                            self.open_hidden_pin_modal(HiddenPinAction::UnlockThread {
                                                idx: self.selected_thread_index,
                                                thread_id: thread_id.clone(),
                                                is_group,
                                            });
                                        }
                                    });
                                });
                        });
                    } else {
                    let is_cloud_thread = self
                        .threads
                        .get(self.selected_thread_index)
                        .is_some_and(|t| self.is_thread_cloud(t));
                    let is_system_thread = !is_group
                        && !is_cloud_thread
                        && (selected_is_oa
                            || crate::chat::is_system_or_oa_thread(&thread_id, &thread_name));
                    let is_self_thread = !is_group
                        && !is_cloud_thread
                        && !self.user_uin.is_empty()
                        && thread_id == self.user_uin;
                    if !is_group
                        && !is_cloud_thread
                        && !is_system_thread
                        && !is_self_thread
                        && !self.friend_status_map.contains_key(&thread_id)
                        && self.checking_friend_status.insert(thread_id.clone())
                    {
                        if let Some(tx) = WORKER_TX.get() {
                            let _ = tx.send(WorkerCmd::CheckFriendStatus {
                                user_id: thread_id.clone(),
                            });
                        }
                    }
                    if is_group
                        && !self.group_members_map.contains_key(&thread_id)
                        && self.fetching_group_members.insert(thread_id.clone())
                    {
                        if let Some(tx) = WORKER_TX.get() {
                            let _ = tx.send(WorkerCmd::FetchGroupMembers {
                                group_id: thread_id.clone(),
                            });
                        }
                    }
                    let cur_friendship = if is_group || is_cloud_thread || is_system_thread || is_self_thread {
                        crate::chat::FriendshipStatus::Friend
                    } else {
                        self.friend_status_map
                            .get(&thread_id)
                            .copied()
                            .unwrap_or(crate::chat::FriendshipStatus::Unknown)
                    };
                    // 1. Clean Conversation Header Bar (No raw 19-digit ID, no bulky sync button)
                    egui::Frame::none()
                        .fill(pal.bg_sidebar)
                        .inner_margin(Margin::symmetric(if header_narrow { 10.0 } else { 18.0 }, 11.0))
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if alloc.single_pane {
                                    let (back_r, back_resp) =
                                        ui.allocate_exact_size(Vec2::new(32.0, 32.0), Sense::click());
                                    ui.painter().rect_filled(
                                        back_r,
                                        Rounding::same(8.0),
                                        if back_resp.hovered() {
                                            pal.bg_hover
                                        } else {
                                            pal.bg_input
                                        },
                                    );
                                    draw_lucide_icon(
                                        ui.painter(),
                                        back_r.center(),
                                        lucide::CHEVRON_LEFT,
                                        16.5,
                                        pal.text_primary,
                                    );
                                    let back_lbl = tr(
                                        en,
                                        "Quay lại danh sách hội thoại",
                                        "Back to conversations",
                                    );
                                    let back_resp = back_resp
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(back_lbl);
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
                                        self.narrow_pane_showing_chat = false;
                                    }
                                    ui.add_space(4.0);
                                }
                                // Header Avatar (40x40) with Cutout Online Dot
                                let (av_rect, _) =
                                    ui.allocate_exact_size(Vec2::new(40.0, 40.0), Sense::hover());
                                paint_thread_or_cloud_avatar(
                                    ui.painter(),
                                    av_rect.center(),
                                    20.0,
                                    &thread_name,
                                    is_group,
                                    is_cloud_thread,
                                    thread_avatar.as_deref(),
                                    pal,
                                    &self.sticker_textures,
                                    &mut self.loading_stickers,
                                );
                                let cur_onl = self.user_online_map.get(&thread_id);
                                if !is_group
                                    && cur_onl.map(|(onl, _)| *onl).unwrap_or(false)
                                {
                                    let dot_pos =
                                        Pos2::new(av_rect.right() - 4.0, av_rect.bottom() - 4.0);
                                    ui.painter().circle_filled(dot_pos, 6.2, pal.bg_sidebar);
                                    ui.painter().circle_filled(dot_pos, 4.2, pal.accent_online);
                                }
                                ui.add_space(6.0);
                                // Reserve room for the right-hand action cluster so the name/tag
                                // block can never be overlapped by the call buttons.
                                let show_calls = !is_cloud_thread && !is_system_thread && !is_self_thread;
                                let actions_w = compute_chat_header_actions_width_exact(is_group, header_narrow, show_calls);
                                let left_info_w =
                                    (ui.available_width() - actions_w).max(24.0);
                                ui.allocate_ui_with_layout(
                                    Vec2::new(left_info_w, 40.0),
                                    Layout::top_down(Align::Min),
                                    |ui| {
                                        ui.set_max_width(left_info_w);
                                        ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
                                        ui.spacing_mut().item_spacing.y = 2.0;
                                        ui.horizontal(|ui| {
                                            let name_max = if header_narrow { 24 } else if header_compact { 16 } else { 24 };
                                            let header_disp_name =
                                                display_thread_name(&thread_name, en);
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(truncate_chars(
                                                        &header_disp_name,
                                                        name_max,
                                                    ))
                                                    .size(15.0)
                                                    .color(pal.text_primary)
                                                    .strong(),
                                                )
                                                .truncate(),
                                            );
                                            if !header_compact && left_info_w > 170.0 {
                                                let (tag_lbl, tag_fg, tag_bg, tag_stroke) =
                                                    if is_cloud_thread {
                                                        (
                                                            tr(en, "Đám mây", "Cloud").to_string(),
                                                            pal.primary_hover,
                                                            pal.soft_tint(pal.primary),
                                                            pal.soft_stroke(pal.primary),
                                                        )
                                                    } else if is_system_thread {
                                                        (
                                                            tr(en, "Hệ thống", "System").to_string(),
                                                            pal.primary_hover,
                                                            pal.soft_tint(pal.primary),
                                                            pal.soft_stroke(pal.primary),
                                                        )
                                                    } else if is_self_thread {
                                                        (
                                                            tr(en, "Của bạn", "You").to_string(),
                                                            pal.primary_hover,
                                                            pal.soft_tint(pal.primary),
                                                            pal.soft_stroke(pal.primary),
                                                        )
                                                    } else if is_group {
                                                        (
                                                            tr(en, "Nhóm", "Group").to_string(),
                                                            pal.text_secondary,
                                                            pal.bg_elevated,
                                                            pal.border,
                                                        )
                                                    } else {
                                                        match cur_friendship {
                                                            crate::chat::FriendshipStatus::Friend => (
                                                                format!(
                                                                    "{} {}",
                                                                    lucide::CHECK,
                                                                    tr(en, "Bạn bè", "Friends")
                                                                ),
                                                                pal.accent_online,
                                                                pal.soft_tint(pal.accent_online),
                                                                pal.soft_stroke(pal.accent_online),
                                                            ),
                                                            crate::chat::FriendshipStatus::IncomingPending => (
                                                                tr(
                                                                    en,
                                                                    "Chờ đồng ý kết bạn",
                                                                    "Pending request",
                                                                )
                                                                .to_string(),
                                                                pal.primary_hover,
                                                                pal.soft_tint(pal.primary),
                                                                pal.soft_stroke(pal.primary),
                                                            ),
                                                            crate::chat::FriendshipStatus::OutgoingPending => (
                                                                tr(
                                                                    en,
                                                                    "Đã gửi lời mời",
                                                                    "Request sent",
                                                                )
                                                                .to_string(),
                                                                pal.warning,
                                                                pal.soft_tint(pal.warning),
                                                                pal.soft_stroke(pal.warning),
                                                            ),
                                                            crate::chat::FriendshipStatus::Stranger => {
                                                                let st_c = pal.stranger_fg();
                                                                (
                                                                    tr(en, "Người lạ", "Stranger")
                                                                        .to_string(),
                                                                    st_c,
                                                                    pal.soft_tint(Color32::from_rgb(249, 115, 22)),
                                                                    pal.soft_stroke(Color32::from_rgb(249, 115, 22)),
                                                                )
                                                            }
                                                            crate::chat::FriendshipStatus::Unknown => (
                                                                tr(
                                                                    en,
                                                                    "Đang kiểm tra…",
                                                                    "Checking…",
                                                                )
                                                                .to_string(),
                                                                pal.text_muted,
                                                                pal.bg_elevated,
                                                                pal.border,
                                                            ),
                                                        }
                                                    };
                                                egui::Frame::none()
                                                    .fill(tag_bg)
                                                    .stroke(Stroke::new(1.0_f32, tag_stroke))
                                                    .rounding(Rounding::same(4.0))
                                                    .inner_margin(Margin::symmetric(6.0, 1.5))
                                                    .show(ui, |ui| {
                                                        ui.label(
                                                            RichText::new(tag_lbl)
                                                                .size(10.2)
                                                                .color(tag_fg)
                                                                .strong(),
                                                        );
                                                    });
                                            }
                                        });
                                        let is_typing_now = self.settings.show_typing_indicator
                                            && self.typing_map.get(&thread_id)
                                                .map(|(_, until)| *until > std::time::Instant::now())
                                                .unwrap_or(false);
                                        let (sub_status_lbl, sub_status_col): (String, Color32) =
                                            if is_typing_now {
                                                let who = self.typing_map.get(&thread_id).map(|(w, _)| w.as_str()).unwrap_or("");
                                                let txt = if en {
                                                    if who.is_empty() {
                                                        "✍ Typing…".to_string()
                                                    } else {
                                                        format!("✍ {who} is typing…")
                                                    }
                                                } else {
                                                    let w = if who.is_empty() { "Đang" } else { who };
                                                    format!("✍ {w} đang soạn thảo…")
                                                };
                                                (txt, pal.primary)
                                            } else if is_group {
                                                let m_cnt = self.group_members_map.get(&thread_id)
                                                    .map(|m| m.len())
                                                    .or(self.threads.get(self.selected_thread_index).and_then(|t| t.presentation.member_count).map(|c| c as usize))
                                                    .unwrap_or(0);
                                                let txt = if m_cnt > 0 {
                                                    if en {
                                                        let noun = if m_cnt == 1 { "member" } else { "members" };
                                                        format!("👥 {m_cnt} {noun}")
                                                    } else {
                                                        format!("👥 {m_cnt} thành viên")
                                                    }
                                                } else if self.fetching_group_members.contains(&thread_id) {
                                                    tr(en, "👥 Đang tải thành viên…", "👥 Loading members…").into()
                                                } else {
                                                    tr(en, "Nhóm trò chuyện", "Group chat").into()
                                                };
                                                (txt, pal.primary_hover)
                                            } else if is_cloud_thread {
                                                (tr(en, "Lưu trữ đám mây cá nhân", "Personal cloud storage").into(), pal.text_secondary)
                                            } else if is_system_thread {
                                                (tr(en, "Tài khoản hệ thống · Official Account", "System account · Official Account").into(), pal.text_secondary)
                                            } else if is_self_thread {
                                                (tr(en, "Tin nhắn cá nhân", "Personal messages").into(), pal.text_secondary)
                                            } else {
                                                match cur_friendship {
                                                    crate::chat::FriendshipStatus::Friend => {
                                                        match cur_onl {
                                                            Some((true, lbl)) if !lbl.is_empty() => (
                                                                format!(
                                                                    "{} · {}",
                                                                    tr(en, "Đã kết bạn", "Friends"),
                                                                    localize_online_label(lbl, en)
                                                                ),
                                                                pal.accent_online,
                                                            ),
                                                            Some((false, lbl)) if !lbl.is_empty() => (
                                                                format!(
                                                                    "{} · {}",
                                                                    tr(en, "Đã kết bạn", "Friends"),
                                                                    localize_online_label(lbl, en)
                                                                ),
                                                                pal.text_secondary,
                                                            ),
                                                            _ => (
                                                                tr(en, "Đã kết bạn", "Friends").into(),
                                                                pal.text_secondary,
                                                            ),
                                                        }
                                                    }
                                                    crate::chat::FriendshipStatus::IncomingPending => (
                                                        tr(en, "Đã gửi lời mời kết bạn cho bạn", "Sent you a friend request").into(),
                                                        pal.primary_hover,
                                                    ),
                                                    crate::chat::FriendshipStatus::OutgoingPending => (
                                                        tr(en, "Đã gửi lời mời kết bạn · Chờ đồng ý", "Friend request sent · Pending").into(),
                                                        pal.warning,
                                                    ),
                                                    crate::chat::FriendshipStatus::Stranger => (
                                                        tr(en, "Người lạ · Chưa kết bạn trên Zalo", "Stranger · Not friends on Zalo").into(),
                                                        pal.stranger_fg(),
                                                    ),
                                                    crate::chat::FriendshipStatus::Unknown => {
                                                        match cur_onl {
                                                            Some((true, lbl)) if !lbl.is_empty() => (
                                                                localize_online_label(lbl, en).into_owned(),
                                                                pal.accent_online,
                                                            ),
                                                            Some((false, lbl)) if !lbl.is_empty() => (
                                                                localize_online_label(lbl, en).into_owned(),
                                                                pal.text_secondary,
                                                            ),
                                                            _ => (
                                                                tr(en, "Trò chuyện cá nhân", "Direct chat").into(),
                                                                pal.text_secondary,
                                                            ),
                                                        }
                                                    }
                                                }
                                            };
                                        let sub_resp = ui.add(
                                            egui::Label::new(
                                                RichText::new(sub_status_lbl)
                                                    .size(11.6)
                                                    .color(sub_status_col),
                                            )
                                            .truncate()
                                            .sense(if is_group { egui::Sense::click() } else { egui::Sense::hover() }),
                                        );
                                        if is_group {
                                            let sub_resp = sub_resp
                                                .on_hover_cursor(CursorIcon::PointingHand)
                                                .on_hover_text(tr(
                                                    en,
                                                    "Xem thông tin và thành viên nhóm",
                                                    "View group info and members",
                                                ));
                                            if sub_resp.clicked() {
                                                self.info_drawer_open = true;
                                                self.settings.info_drawer_open = true;
                                                self.settings.save();
                                            }
                                        }
                                    },
                                );

                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = if header_narrow { 2.0 } else { 4.0 };
                                    let btn_sz = if header_narrow { 30.0 } else { 34.0 };
                                    // Info Drawer Toggle Button (always accessible; opens overlay when docked leaves < 420px)
                                    let (drw_rect, _) = ui.allocate_exact_size(
                                        Vec2::new(btn_sz, btn_sz),
                                        Sense::hover(),
                                    );
                                    let drw_resp = ui.interact(
                                        drw_rect,
                                        Id::new("chat_header_drawer_btn"),
                                        Sense::click(),
                                    );
                                    ui.painter().rect_filled(
                                        drw_rect,
                                        Rounding::same(8.0),
                                        if self.info_drawer_open {
                                            pal.primary.linear_multiply(0.18)
                                        } else if drw_resp.hovered() {
                                            pal.bg_hover
                                        } else {
                                            Color32::TRANSPARENT
                                        },
                                    );
                                    draw_icon_drawer(
                                        ui.painter(),
                                        drw_rect.center(),
                                        17.0,
                                        if self.info_drawer_open {
                                            pal.primary_hover
                                        } else if drw_resp.hovered() {
                                            pal.text_primary
                                        } else {
                                            pal.text_secondary
                                        },
                                    );
                                    let drw_lbl = tr(
                                        en,
                                        "Thông tin hội thoại",
                                        "Conversation info",
                                    );
                                    let drw_resp = drw_resp
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(drw_lbl);
                                    let (_, drw_act) = crate::gui::theme::a11y_toggle(
                                        ui,
                                        drw_resp,
                                        drw_lbl,
                                        self.info_drawer_open,
                                        true,
                                        pal,
                                        Rounding::same(8.0),
                                        false,
                                    );
                                    if drw_act {
                                        self.info_drawer_open = !self.info_drawer_open;
                                        if !is_compact_w {
                                            self.settings.info_drawer_open = self.info_drawer_open;
                                            self.settings.save();
                                        }
                                    }

                                    if !header_narrow {
                                        let (div_r, _) = ui.allocate_exact_size(
                                            Vec2::new(8.0, 20.0),
                                            Sense::hover(),
                                        );
                                        ui.painter().line_segment(
                                            [div_r.center_top(), div_r.center_bottom()],
                                            Stroke::new(1.0_f32, pal.border),
                                        );
                                    }

                                    if !is_cloud_thread && !is_system_thread && !is_self_thread {
                                    let vid_btn_w = if is_group && !header_narrow { 96.0 } else { btn_sz };
                                    let (vid_rect, vid_resp) = ui.allocate_exact_size(
                                        Vec2::new(vid_btn_w, if header_narrow { btn_sz } else { 32.0 }),
                                        Sense::click(),
                                    );
                                    if is_group && !header_narrow {
                                        let bg = if vid_resp.hovered() {
                                            pal.primary.gamma_multiply(0.22)
                                        } else {
                                            pal.soft_tint(pal.primary)
                                        };
                                        ui.painter().rect_filled(
                                            vid_rect,
                                            Rounding::same(8.0),
                                            bg,
                                        );
                                        ui.painter().rect_stroke(
                                            vid_rect,
                                            Rounding::same(8.0),
                                            Stroke::new(1.0_f32, pal.soft_stroke(pal.primary)),
                                        );
                                        draw_icon_video(
                                            ui.painter(),
                                            Pos2::new(vid_rect.left() + 18.0, vid_rect.center().y),
                                            15.5,
                                            pal.primary_hover,
                                        );
                                        ui.painter().text(
                                            Pos2::new(vid_rect.left() + 31.0, vid_rect.center().y),
                                            egui::Align2::LEFT_CENTER,
                                            tr(en, "Họp Zavi", "Zavi Meet"),
                                            FontId::proportional(12.2),
                                            pal.primary_hover,
                                        );
                                    } else {
                                        if vid_resp.hovered() || is_group {
                                            ui.painter().rect_filled(
                                                vid_rect,
                                                Rounding::same(8.0),
                                                if is_group {
                                                    if vid_resp.hovered() {
                                                        pal.primary.gamma_multiply(0.22)
                                                    } else {
                                                        pal.soft_tint(pal.primary)
                                                    }
                                                } else {
                                                    pal.bg_hover
                                                },
                                            );
                                        }
                                        draw_icon_video(
                                            ui.painter(),
                                            vid_rect.center(),
                                            17.5,
                                            if is_group {
                                                pal.primary_hover
                                            } else if vid_resp.hovered() {
                                                pal.text_primary
                                            } else {
                                                pal.text_secondary
                                            },
                                        );
                                    }
                                    let vid_lbl = if is_group {
                                        tr(en, "Họp nhóm Zavi (Video)", "Zavi group meeting (Video)")
                                    } else {
                                        tr(en, "Gọi Video", "Video call")
                                    };
                                    let vid_resp = vid_resp
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(vid_lbl);
                                    let (_, vid_act) = crate::gui::theme::a11y_button(
                                        ui,
                                        vid_resp,
                                        vid_lbl,
                                        true,
                                        pal,
                                        Rounding::same(8.0),
                                        false,
                                    );
                                    if vid_act {
                                        self.start_outgoing_call(
                                            thread_id.clone(),
                                            thread_name.clone(),
                                            true,
                                            is_group,
                                            if is_group {
                                                tr(en, "Đang gọi nhóm Zavi…", "Starting Zavi group call…").into()
                                            } else {
                                                tr(en, "Đang kết nối cuộc gọi video…", "Connecting video call…").into()
                                            },
                                        );
                                    }

                                    let (aud_rect, aud_resp) = ui.allocate_exact_size(
                                        Vec2::new(btn_sz, btn_sz),
                                        Sense::click(),
                                    );
                                    if aud_resp.hovered() {
                                        ui.painter().rect_filled(
                                            aud_rect,
                                            Rounding::same(8.0),
                                            pal.bg_hover,
                                        );
                                    }
                                    draw_icon_phone(
                                        ui.painter(),
                                        aud_rect.center(),
                                        17.5,
                                        if aud_resp.hovered() {
                                            pal.text_primary
                                        } else {
                                            pal.text_secondary
                                        },
                                    );
                                    let aud_lbl = if is_group {
                                        tr(en, "Gọi thoại nhóm (Zavi)", "Group voice call (Zavi)")
                                    } else {
                                        tr(en, "Gọi thoại", "Voice call")
                                    };
                                    let aud_resp = aud_resp
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(aud_lbl);
                                    let (_, aud_act) = crate::gui::theme::a11y_button(
                                        ui,
                                        aud_resp,
                                        aud_lbl,
                                        true,
                                        pal,
                                        Rounding::same(8.0),
                                        false,
                                    );
                                    if aud_act {
                                        self.start_outgoing_call(
                                            thread_id.clone(),
                                            thread_name.clone(),
                                            false,
                                            is_group,
                                            if is_group {
                                                tr(en, "Đang gọi nhóm Zavi…", "Starting Zavi group call…").into()
                                            } else {
                                                tr(en, "Đang kết nối cuộc gọi thoại…", "Connecting voice call…").into()
                                            },
                                        );
                                    }
                                    }
                                    if !header_narrow {
                                    // Vanish toggle (tin nhắn tự xoá local-only) — vector clock icon
                                    let vanish_on =
                                        thread_vanish.as_ref().is_some_and(|v| v.enabled());
                                    let (vanish_rect, vanish_resp) = ui.allocate_exact_size(
                                        Vec2::new(btn_sz, btn_sz),
                                        Sense::click(),
                                    );
                                    if vanish_on || self.vanish_picker_open || vanish_resp.hovered() {
                                        ui.painter().rect_filled(
                                            vanish_rect,
                                            Rounding::same(8.0),
                                            if vanish_on || self.vanish_picker_open {
                                                pal.primary.linear_multiply(0.18)
                                            } else {
                                                pal.bg_hover
                                            },
                                        );
                                    }
                                    let vanish_col = if vanish_on {
                                        pal.primary_hover
                                    } else if vanish_resp.hovered() {
                                        pal.text_primary
                                    } else {
                                        pal.text_secondary
                                    };
                                    let vc = vanish_rect.center();
                                    ui.painter().circle_stroke(vc, 7.5, Stroke::new(1.6_f32, vanish_col));
                                    ui.painter().line_segment([vc, vc + Vec2::new(0.0, -4.0)], Stroke::new(1.6_f32, vanish_col));
                                    ui.painter().line_segment([vc, vc + Vec2::new(3.2, 2.0)], Stroke::new(1.6_f32, vanish_col));
                                    if vanish_on {
                                        ui.painter().circle_filled(
                                            Pos2::new(vanish_rect.right() - 7.0, vanish_rect.top() + 7.0),
                                            2.8,
                                            pal.primary,
                                        );
                                    }
                                    let vanish_pos =
                                        vanish_rect.left_bottom() + Vec2::new(-160.0, 6.0);
                                    let vanish_lbl = if vanish_on {
                                        tr(
                                            en,
                                            "Tin nhắn tự xoá đang BẬT — bấm để tắt/đổi thời gian",
                                            "Disappearing messages ON — click to change or disable",
                                        )
                                    } else {
                                        tr(
                                            en,
                                            "Bật tin nhắn tự xoá (chỉ ẩn phía bạn)",
                                            "Enable disappearing messages (hidden on your side only)",
                                        )
                                    };
                                    let vanish_resp = vanish_resp
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(vanish_lbl);
                                    let (_, vanish_act) = crate::gui::theme::a11y_toggle(
                                        ui,
                                        vanish_resp,
                                        vanish_lbl,
                                        vanish_on || self.vanish_picker_open,
                                        true,
                                        pal,
                                        Rounding::same(8.0),
                                        false,
                                    );
                                    if vanish_act {
                                        self.vanish_picker_open = !self.vanish_picker_open;
                                    }
                                    if self.vanish_picker_open {
                                        egui::Area::new(Id::new(("vanish_picker", &thread_id)))
                                            .order(egui::Order::Foreground)
                                            .fixed_pos(vanish_pos)
                                            .show(ctx, |ui| {
                                                egui::Frame::none()
                                                    .fill(pal.bg_elevated)
                                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                                    .rounding(Rounding::same(8.0))
                                                    .inner_margin(Margin::symmetric(8.0, 6.0))
                                                    .show(ui, |ui| {
                                                        ui.set_min_width(190.0);
                                                        ui.label(
                                                            RichText::new(tr(
                                                                en,
                                                                "Tin nhắn tự xoá",
                                                                "Disappearing messages",
                                                            ))
                                                                .size(12.5)
                                                                .color(pal.text_primary)
                                                                .strong(),
                                                        );
                                                        ui.label(
                                                            RichText::new(tr(
                                                                en,
                                                                "Chỉ ẩn phía bạn",
                                                                "Hidden on your side only",
                                                            ))
                                                                .size(11.0)
                                                                .color(pal.text_muted),
                                                        );
                                                        ui.add_space(4.0);
                                                        for (dur, label) in
                                                            crate::chat::VANISH_DURATIONS
                                                        {
                                                            let selected = vanish_on
                                                                && thread_vanish.as_ref().is_some_and(
                                                                    |v| v.duration_sec == dur,
                                                                );
                                                            let disp_label = if en {
                                                                match dur {
                                                                    3600 => "1 hour",
                                                                    86_400 => "1 day",
                                                                    604_800 => "7 days",
                                                                    1_209_600 => "14 days",
                                                                    _ => label,
                                                                }
                                                            } else {
                                                                label
                                                            };
                                                            let btn_txt = if selected {
                                                                format!("⏳ {disp_label}  {}", lucide::CHECK)
                                                            } else {
                                                                format!("      {disp_label}")
                                                            };
                                                            if ui
                                                                .add(
                                                                    egui::Button::new(
                                                                        RichText::new(btn_txt)
                                                                            .size(13.0)
                                                                            .color(pal.text_primary),
                                                                    )
                                                                    .frame(false)
                                                                    .min_size(Vec2::new(180.0, 28.0)),
                                                                )
                                                                .clicked()
                                                            {
                                                                self.vanish_user_disabled
                                                                    .remove(&thread_id);
                                                                if let Some(tx) = WORKER_TX.get() {
                                                                    let _ = tx.send(
                                                                        WorkerCmd::SetThreadVanish {
                                                                            thread_id:
                                                                                thread_id.clone(),
                                                                            duration_sec: dur,
                                                                        },
                                                                    );
                                                                }
                                                                self.vanish_picker_open = false;
                                                            }
                                                        }
                                                        if vanish_on
                                                            && ui
                                                                .add(
                                                                    egui::Button::new(
                                                                        RichText::new(tr(
                                                                            en,
                                                                            "Tắt tự xoá",
                                                                            "Turn off",
                                                                        ))
                                                                            .size(13.0)
                                                                            .color(Color32::from_rgb(
                                                                                239, 68, 68,
                                                                            )),
                                                                    )
                                                                    .frame(false)
                                                                    .min_size(Vec2::new(180.0, 28.0)),
                                                                )
                                                                .clicked()
                                                        {
                                                            self.vanish_user_disabled
                                                                .insert(thread_id.clone());
                                                            if let Some(tx) = WORKER_TX.get() {
                                                                let _ = tx.send(
                                                                    WorkerCmd::SetThreadVanish {
                                                                        thread_id: thread_id.clone(),
                                                                        duration_sec: 0,
                                                                    },
                                                                );
                                                            }
                                                            self.vanish_picker_open = false;
                                                        }
                                                    });
                                            });
                                    }
                                    }
                                    let (srch_rect, _) = ui.allocate_exact_size(
                                        Vec2::new(btn_sz, btn_sz),
                                        Sense::hover(),
                                    );
                                    let srch_resp = ui.interact(
                                        srch_rect,
                                        Id::new("chat_header_search_btn"),
                                        Sense::click(),
                                    );
                                    ui.painter().rect_filled(
                                        srch_rect,
                                        Rounding::same(8.0),
                                        if self.in_chat_search_open {
                                            pal.primary.linear_multiply(0.18)
                                        } else if srch_resp.hovered() {
                                            pal.bg_hover
                                        } else {
                                            Color32::TRANSPARENT
                                        },
                                    );
                                    draw_icon_search(
                                        ui.painter(),
                                        srch_rect.center(),
                                        16.5,
                                        if self.in_chat_search_open {
                                            pal.primary_hover
                                        } else if srch_resp.hovered() {
                                            pal.text_primary
                                        } else {
                                            pal.text_secondary
                                        },
                                    );
                                    let srch_lbl = tr(
                                        en,
                                        "Tìm kiếm tin nhắn trong hội thoại này (Ctrl+F)",
                                        "Search messages in this conversation (Ctrl+F)",
                                    );
                                    let srch_resp = srch_resp
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(srch_lbl);
                                    let (_, srch_act) = crate::gui::theme::a11y_toggle(
                                        ui,
                                        srch_resp,
                                        srch_lbl,
                                        self.in_chat_search_open,
                                        true,
                                        pal,
                                        Rounding::same(8.0),
                                        false,
                                    );
                                    if srch_act
                                        || ui.input(|i| {
                                            (i.modifiers.ctrl || i.modifiers.command)
                                                && i.key_pressed(Key::F)
                                        })
                                    {
                                        self.in_chat_search_open = !self.in_chat_search_open;
                                        if self.in_chat_search_open {
                                            self.in_chat_search_focus_pending = true;
                                        } else {
                                            self.in_chat_search_query.clear();
                                        }
                                    }
                                });
                            });
                        });
                    // 1a. Stranger / Pending Friend Request Banner (matching Zalo PC's top relationship bar)
                    if !is_group
                        && !is_cloud_thread
                        && !is_system_thread
                        && !is_self_thread
                        && matches!(
                            cur_friendship,
                            crate::chat::FriendshipStatus::Stranger
                                | crate::chat::FriendshipStatus::IncomingPending
                                | crate::chat::FriendshipStatus::OutgoingPending
                        )
                    {
                        egui::Frame::none()
                            .fill(pal.bg_elevated)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .inner_margin(Margin::symmetric(14.0, 7.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                                let draw_label = |ui: &mut egui::Ui| match cur_friendship {
                                    crate::chat::FriendshipStatus::IncomingPending => {
                                        let short_n = truncate_chars(&thread_name, 26);
                                        ui.label(
                                            RichText::new(if en {
                                                format!("{}  {short_n} sent you a friend request", lucide::USER_PLUS)
                                            } else {
                                                format!("{}  {short_n} đã gửi lời mời kết bạn cho bạn", lucide::USER_PLUS)
                                            })
                                            .size(12.2)
                                            .color(pal.primary_hover)
                                            .strong(),
                                        );
                                    }
                                    crate::chat::FriendshipStatus::OutgoingPending => {
                                        let short_n = truncate_chars(&thread_name, 24);
                                        ui.label(
                                            RichText::new(if en {
                                                format!("Friend request sent to {short_n} · Waiting for approval")
                                            } else {
                                                format!("Đã gửi lời mời kết bạn tới {short_n} · Đang chờ đồng ý")
                                            })
                                            .size(12.0)
                                            .color(pal.warning),
                                        );
                                    }
                                    crate::chat::FriendshipStatus::Stranger => {
                                        let short_n = truncate_chars(&thread_name, 26);
                                        ui.label(
                                            RichText::new(if en {
                                                format!("You and {short_n} are not friends on Zalo yet")
                                            } else {
                                                format!("Bạn và {short_n} chưa là bạn bè trên Zalo")
                                            })
                                            .size(12.0)
                                            .color(pal.text_secondary),
                                        );
                                    }
                                    _ => {}
                                };
                                let mut draw_buttons = |ui: &mut egui::Ui| match cur_friendship {
                                    crate::chat::FriendshipStatus::IncomingPending => {
                                        let acc_btn = egui::Button::new(
                                            RichText::new(format!(
                                                "{} {}",
                                                lucide::CHECK,
                                                tr(en, "Đồng ý kết bạn", "Accept request")
                                            ))
                                            .size(11.8)
                                            .color(Color32::WHITE)
                                            .strong(),
                                        )
                                        .fill(pal.accent_online)
                                        .rounding(Rounding::same(6.0))
                                        .min_size(Vec2::new(124.0, 28.0));
                                        if ui
                                            .add(acc_btn)
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .clicked()
                                        {
                                            if let Some(tx) = WORKER_TX.get() {
                                                let _ = tx.send(WorkerCmd::AcceptFriend {
                                                    user_id: thread_id.clone(),
                                                    user_name: thread_name.clone(),
                                                });
                                            }
                                        }

                                        let rej_btn = egui::Button::new(
                                            RichText::new(tr(en, "Từ chối", "Decline"))
                                                .size(11.5)
                                                .color(pal.text_secondary),
                                        )
                                        .fill(pal.bg_input)
                                        .stroke(Stroke::new(1.0_f32, pal.border))
                                        .rounding(Rounding::same(6.0))
                                        .min_size(Vec2::new(68.0, 28.0));
                                        if ui
                                            .add(rej_btn)
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .clicked()
                                        {
                                            if let Some(tx) = WORKER_TX.get() {
                                                let _ = tx.send(WorkerCmd::RejectFriend {
                                                    user_id: thread_id.clone(),
                                                    user_name: thread_name.clone(),
                                                });
                                            }
                                        }
                                    }
                                    crate::chat::FriendshipStatus::OutgoingPending => {
                                        let undo_btn = egui::Button::new(
                                            RichText::new(tr(en, "Hủy lời mời", "Cancel request"))
                                                .size(11.5)
                                                .color(pal.text_secondary),
                                        )
                                        .fill(pal.bg_input)
                                        .stroke(Stroke::new(1.0_f32, pal.border))
                                        .rounding(Rounding::same(6.0))
                                        .min_size(Vec2::new(86.0, 28.0));
                                        if ui
                                            .add(undo_btn)
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .clicked()
                                        {
                                            if let Some(tx) = WORKER_TX.get() {
                                                let _ = tx.send(WorkerCmd::UndoFriend {
                                                    user_id: thread_id.clone(),
                                                    user_name: thread_name.clone(),
                                                });
                                            }
                                        }
                                    }
                                    crate::chat::FriendshipStatus::Stranger => {
                                        let add_btn = egui::Button::new(
                                            RichText::new(format!(
                                                "{} {}",
                                                lucide::USER_PLUS,
                                                tr(en, "Kết bạn", "Add friend")
                                            ))
                                            .size(11.8)
                                            .color(pal.primary_fg)
                                            .strong(),
                                        )
                                        .fill(pal.primary)
                                        .rounding(Rounding::same(6.0))
                                        .min_size(Vec2::new(92.0, 26.0));
                                        if ui
                                            .add(add_btn)
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .clicked()
                                        {
                                            if let Some(tx) = WORKER_TX.get() {
                                                let _ = tx.send(WorkerCmd::AddFriend {
                                                    user_id: thread_id.clone(),
                                                    user_name: thread_name.clone(),
                                                });
                                            }
                                            self.show_toast(if en {
                                                format!("Friend request sent to {thread_name}")
                                            } else {
                                                format!("Đã gửi lời mời kết bạn tới {thread_name}")
                                            });
                                        }
                                    }
                                    _ => {}
                                };
                                if ui.available_width() >= 420.0 {
                                    ui.horizontal(|ui| {
                                        ui.set_width(ui.available_width());
                                        draw_label(ui);
                                        ui.with_layout(
                                            egui::Layout::right_to_left(Align::Center),
                                            |ui| {
                                                ui.horizontal(|ui| {
                                                    draw_buttons(ui);
                                                });
                                            },
                                        );
                                    });
                                } else {
                                    ui.horizontal_wrapped(|ui| {
                                        draw_label(ui);
                                        draw_buttons(ui);
                                    });
                                }
                            });
                    }
                    // 1b. Pinned Message Banner (hidden: parked until server sync is fully supported to avoid mock display)
                    let pinned_msg_info: Option<(usize, String, String)> = None;

                    let mut unpin_idx: Option<usize> = None;
                    if let Some((pidx, psender, ptext)) = pinned_msg_info {
                        egui::Frame::none()
                            .fill(pal.bg_elevated)
                            .stroke(Stroke::new(1.0_f32, pal.primary.linear_multiply(0.4)))
                            .inner_margin(Margin::symmetric(14.0, 7.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "{} {}:",
                                            lucide::PIN,
                                            tr(en, "Tin ghim", "Pinned")
                                        ))
                                            .size(12.5)
                                            .color(pal.primary)
                                            .strong(),
                                    );
                                    ui.label(
                                        RichText::new(format!("{psender}: {ptext}"))
                                            .size(12.5)
                                            .color(pal.text_primary),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let unpin_lbl = format!(
                                            "{} {}",
                                            tr(en, "Bỏ ghim", "Unpin"),
                                            lucide::X
                                        );
                                        if crate::gui::theme::a11y_compact_button(
                                            ui,
                                            unpin_lbl.as_str(),
                                            tr(en, "Bỏ ghim tin nhắn", "Unpin message"),
                                            crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                        )
                                        .clicked()
                                        {
                                            unpin_idx = Some(pidx);
                                        }
                                    });
                                });
                            });
                    }
                    if let Some(uidx) = unpin_idx {
                        if let Some(real) = self
                            .threads
                            .get_mut(self.selected_thread_index)
                            .and_then(|t| t.messages.get_mut(uidx))
                        {
                            real.is_pinned = false;
                        }
                        self.persist_threads_async();
                        self.status_msg = tr(en, "Đã bỏ ghim tin nhắn", "Message unpinned").into();
                    }

                    // 1c-0. GitHub Release Update Available Notification Banner
                    if let Some(upd) = self.update_info.clone() {
                        if upd.has_update
                            && !self.update_banner_dismissed
                            && self.settings.skipped_update_version != upd.latest_version
                        {
                            egui::Frame::none()
                                .fill(pal.accent_online.linear_multiply(0.14))
                                .stroke(Stroke::new(1.0_f32, pal.accent_online))
                                .inner_margin(Margin::symmetric(14.0, 6.0))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        let msg_txt = if self.update_downloading {
                                            let (dl, tot) = self.update_progress.unwrap_or((0, 0));
                                            if tot > 0 {
                                                let pct = ((dl as f64 / tot as f64) * 100.0)
                                                    .clamp(0.0, 100.0);
                                                if en {
                                                    format!(
                                                        "⏳ Downloading update v{} from GitHub ({pct:.0}%)…",
                                                        upd.latest_version
                                                    )
                                                } else {
                                                    format!(
                                                        "⏳ Đang tải bản cập nhật v{} từ GitHub ({pct:.0}%)…",
                                                        upd.latest_version
                                                    )
                                                }
                                            } else if en {
                                                format!(
                                                    "⏳ Downloading update v{} from GitHub…",
                                                    upd.latest_version
                                                )
                                            } else {
                                                format!(
                                                    "⏳ Đang tải bản cập nhật v{} từ GitHub…",
                                                    upd.latest_version
                                                )
                                            }
                                        } else if en {
                                            format!(
                                                "🚀 New release ctdozlite v{} available on GitHub Releases!",
                                                upd.latest_version
                                            )
                                        } else {
                                            format!(
                                                "🚀 Đã có bản cập nhật mới ctdozlite v{} trên GitHub Releases!",
                                                upd.latest_version
                                            )
                                        };
                                        let banner_lbl = ui.label(
                                            RichText::new(msg_txt)
                                                .size(12.0)
                                                .color(pal.accent_online)
                                                .strong(),
                                        );
                                        if !upd.release_notes.trim().is_empty() {
                                            banner_lbl.on_hover_text(upd.release_notes.trim());
                                        }
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if crate::gui::theme::a11y_compact_button(
                                                    ui,
                                                    lucide::X,
                                                    tr(
                                                        en,
                                                        "Ẩn thanh thông báo cập nhật",
                                                        "Dismiss update banner",
                                                    ),
                                                    crate::gui::theme::MIN_HIT_TARGET,
                                                )
                                                .on_hover_text(tr(
                                                    en,
                                                    "Ẩn thanh thông báo cập nhật",
                                                    "Dismiss update banner",
                                                ))
                                                .clicked()
                                                {
                                                    self.update_banner_dismissed = true;
                                                }
                                                let det_lbl = tr(en, "Chi tiết", "Details");
                                                if crate::gui::theme::a11y_compact_button(
                                                    ui,
                                                    det_lbl,
                                                    det_lbl,
                                                    crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                                )
                                                .clicked()
                                                {
                                                    self.update_modal_open = true;
                                                }
                                                if !self.update_downloading {
                                                    if let (Some(dl_url), Some(asset_name)) =
                                                        (upd.download_url.clone(), upd.asset_name.clone())
                                                    {
                                                        if ui
                                                            .add(
                                                                egui::Button::new(
                                                                    RichText::new(format!(
                                                                        "⬇ {} v{}",
                                                                        tr(en, "Cập nhật", "Update"),
                                                                        upd.latest_version
                                                                    ))
                                                                    .size(11.5)
                                                                    .color(Color32::WHITE)
                                                                    .strong(),
                                                                )
                                                                .fill(pal.accent_online)
                                                                .rounding(Rounding::same(5.0)),
                                                            )
                                                            .on_hover_cursor(
                                                                CursorIcon::PointingHand,
                                                            )
                                                            .clicked()
                                                        {
                                                            self.update_downloading = true;
                                                            self.update_progress =
                                                                Some((0, upd.asset_size));
                                                            self.update_modal_open = true;
                                                            if let Some(tx) = WORKER_TX.get() {
                                                                let _ = tx.send(
                                                                    WorkerCmd::DownloadAndApplyUpdate {
                                                                        download_url: dl_url,
                                                                        asset_name,
                                                                        target_version: upd
                                                                            .latest_version
                                                                            .clone(),
                                                                        expected_sha256: upd
                                                                            .expected_sha256
                                                                            .clone(),
                                                                    },
                                                                );
                                                            }
                                                        }
                                                    }
                                                }
                                            },
                                        );
                                    });
                                });
                        }
                    }

                    if self.filter_starred_only {
                        egui::Frame::none()
                            .fill(pal.soft_tint(pal.warning))
                            .stroke(Stroke::new(1.0_f32, pal.soft_stroke(pal.warning)))
                            .inner_margin(Margin::symmetric(14.0, 6.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "{} {}",
                                            lucide::STAR,
                                            tr(
                                                en,
                                                "Đang lọc tin nhắn đã đánh dấu sao",
                                                "Filtering starred messages",
                                            )
                                        ))
                                            .size(12.0)
                                            .color(pal.warning)
                                            .strong(),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let show_all_lbl = format!(
                                            "{} {}",
                                            tr(en, "Xem tất cả", "Show all"),
                                            lucide::X
                                        );
                                        if crate::gui::theme::a11y_compact_button(
                                            ui,
                                            show_all_lbl.as_str(),
                                            tr(en, "Xem tất cả tin nhắn", "Show all messages"),
                                            crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                        )
                                        .clicked()
                                        {
                                            self.filter_starred_only = false;
                                        }
                                    });
                                });
                            });
                    }

                    // 1d. In-Conversation Message Search Bar (`self.in_chat_search_open`)
                    if self.in_chat_search_open {
                        // Consume Escape so it does not also clear the attachment queue below.
                        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
                            self.in_chat_search_open = false;
                            self.in_chat_search_query.clear();
                            self.in_chat_search_last_query.clear();
                            self.in_chat_search_hit_pos = 0;
                            ctx.memory_mut(|m| m.request_focus(Id::new("chat_header_search_btn")));
                        }
                    }
                    if self.in_chat_search_open {
                        let q_low = self.in_chat_search_query.trim().to_lowercase();
                        let matched_indices = if q_low.is_empty() {
                            Vec::new()
                        } else {
                            self.threads
                                .get(self.selected_thread_index)
                                .map(|t| {
                                    super::compose_state::collect_matching_message_indices(
                                        &t.messages,
                                        self.filter_starred_only,
                                        &self.in_chat_search_query,
                                    )
                                })
                                .unwrap_or_default()
                        };
                        if self.in_chat_search_query != self.in_chat_search_last_query {
                            self.in_chat_search_last_query = self.in_chat_search_query.clone();
                            self.in_chat_search_hit_pos = matched_indices.len().saturating_sub(1);
                        } else if !matched_indices.is_empty()
                            && self.in_chat_search_hit_pos >= matched_indices.len()
                        {
                            self.in_chat_search_hit_pos = matched_indices.len() - 1;
                        } else if matched_indices.is_empty() {
                            self.in_chat_search_hit_pos = 0;
                        }
                        let match_cnt = matched_indices.len();
                        let mut nav_step: i8 = 0;
                        let mut open_context_hit = false;
                        egui::Frame::none()
                            .fill(pal.bg_sidebar)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .inner_margin(Margin::symmetric(18.0, 8.0))
                            .show(ui, |ui| {
                                let bar_avail_w = ui.available_width();
                                ui.set_width(bar_avail_w);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    let right_reserve = if q_low.is_empty() {
                                        86.0
                                    } else if match_cnt > 0 {
                                        320.0
                                    } else {
                                        174.0
                                    };
                                    let pill_w = (bar_avail_w - right_reserve).max(160.0);
                                    egui::Frame::none()
                                        .fill(pal.bg_input)
                                        .rounding(Rounding::same(8.0))
                                        .stroke(Stroke::new(
                                            1.0_f32,
                                            pal.primary.linear_multiply(0.65),
                                        ))
                                        .inner_margin(Margin::symmetric(10.0, 5.0))
                                        .show(ui, |ui| {
                                            let inner_w = (pill_w - 20.0).max(110.0);
                                            ui.set_width(inner_w);
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                let (ir, _) = ui.allocate_exact_size(
                                                    Vec2::new(15.0, 18.0),
                                                    Sense::hover(),
                                                );
                                                draw_icon_search(
                                                    ui.painter(),
                                                    ir.center(),
                                                    13.5,
                                                    pal.primary_hover,
                                                );
                                                let has_txt =
                                                    !self.in_chat_search_query.is_empty();
                                                let te_w = if has_txt {
                                                    (inner_w - 44.0).max(60.0)
                                                } else {
                                                    (inner_w - 22.0).max(80.0)
                                                };
                                                let te_resp = ui.add(
                                                    egui::TextEdit::singleline(
                                                        &mut self.in_chat_search_query,
                                                    )
                                                    .id(Id::new((
                                                        "in_chat_search_input",
                                                        &thread_id,
                                                    )))
                                                    .frame(false)
                                                    .clip_text(true)
                                                    .hint_text(tr(
                                                        en,
                                                        "Tìm tin nhắn trong hội thoại này...",
                                                        "Search messages in this conversation...",
                                                    ))
                                                    .desired_width(te_w),
                                                );
                                                if self.in_chat_search_focus_pending {
                                                    te_resp.request_focus();
                                                    self.in_chat_search_focus_pending = false;
                                                }
                                                if te_resp.has_focus()
                                                    && !matched_indices.is_empty()
                                                    && ui.input(|i| i.key_pressed(Key::Enter))
                                                {
                                                    nav_step = if ui.input(|i| i.modifiers.shift) {
                                                        -1
                                                    } else {
                                                        1
                                                    };
                                                }
                                                if has_txt {
                                                    let (clr_r, clr_resp) = ui
                                                        .allocate_exact_size(
                                                            Vec2::splat(20.0),
                                                            Sense::click(),
                                                        );
                                                    if clr_resp.hovered() {
                                                        ui.painter().circle_filled(
                                                            clr_r.center(),
                                                            9.0,
                                                            pal.bg_hover,
                                                        );
                                                    }
                                                    draw_lucide_icon(
                                                        ui.painter(),
                                                        clr_r.center(),
                                                        lucide::X,
                                                        11.5,
                                                        pal.text_muted,
                                                    );
                                                    let clr_tip = tr(
                                                        en,
                                                        "Xóa từ khóa",
                                                        "Clear keyword",
                                                    );
                                                    let (_, clr_act) = crate::gui::theme::a11y_button(
                                                        ui,
                                                        clr_resp
                                                            .on_hover_cursor(CursorIcon::PointingHand)
                                                            .on_hover_text(clr_tip),
                                                        clr_tip,
                                                        true,
                                                        pal,
                                                        Rounding::same(10.0),
                                                        false,
                                                    );
                                                    if clr_act {
                                                        self.in_chat_search_query.clear();
                                                        self.in_chat_search_last_query.clear();
                                                        self.in_chat_search_hit_pos = 0;
                                                    }
                                                }
                                            });
                                        });

                                    if !q_low.is_empty() {
                                        let (badge_accent, badge_fg) = if match_cnt > 0 {
                                            (pal.accent_online, pal.accent_online)
                                        } else {
                                            (pal.danger, pal.danger_text)
                                        };
                                        let count_txt = if match_cnt > 0 {
                                            format!("{}/{match_cnt}", self.in_chat_search_hit_pos + 1)
                                        } else if en {
                                            "0 results".to_string()
                                        } else {
                                            "0 kết quả".to_string()
                                        };
                                        crate::gui::theme::a11y_live_region(
                                            ui,
                                            Id::new("in_chat_search_count_live"),
                                            &count_txt,
                                            false,
                                        );
                                        egui::Frame::none()
                                            .fill(pal.soft_tint(badge_accent))
                                            .stroke(Stroke::new(1.0_f32, pal.soft_stroke(badge_accent)))
                                            .rounding(Rounding::same(6.0))
                                            .inner_margin(Margin::symmetric(8.0, 4.0))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new(count_txt)
                                                        .size(11.5)
                                                        .color(badge_fg)
                                                        .strong(),
                                                );
                                            });
                                        if match_cnt > 0 {
                                            if crate::gui::theme::a11y_compact_button(
                                                ui,
                                                "▲",
                                                tr(en, "Kết quả trước đó", "Previous match"),
                                                crate::gui::theme::MIN_HIT_TARGET,
                                            )
                                            .on_hover_text(tr(
                                                en,
                                                "Kết quả cũ hơn",
                                                "Previous (older) match",
                                            ))
                                            .clicked()
                                            {
                                                nav_step = -1;
                                            }
                                            if crate::gui::theme::a11y_compact_button(
                                                ui,
                                                "▼",
                                                tr(en, "Kết quả tiếp theo", "Next match"),
                                                crate::gui::theme::MIN_HIT_TARGET,
                                            )
                                            .on_hover_text(tr(
                                                en,
                                                "Kết quả mới hơn",
                                                "Next (newer) match",
                                            ))
                                            .clicked()
                                            {
                                                nav_step = 1;
                                            }
                                            if crate::gui::theme::a11y_compact_button(
                                                ui,
                                                tr(en, "Ngữ cảnh", "In context"),
                                                tr(
                                                    en,
                                                    "Mở tin nhắn này trong ngữ cảnh toàn hội thoại",
                                                    "Open this match in full conversation context",
                                                ),
                                                crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                            )
                                            .on_hover_text(tr(
                                                en,
                                                "Xem tin đang chọn trong toàn bộ hội thoại",
                                                "View selected match in full conversation",
                                            ))
                                            .clicked()
                                            {
                                                open_context_hit = true;
                                            }
                                        }
                                    }

                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let close_lbl = format!(
                                            "{} {}",
                                            lucide::X,
                                            tr(en, "Đóng", "Close")
                                        );
                                        if crate::gui::theme::a11y_compact_button(
                                            ui,
                                            close_lbl.as_str(),
                                            tr(en, "Đóng thanh tìm kiếm", "Close search bar"),
                                            crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                        )
                                        .on_hover_text(tr(
                                            en,
                                            "Đóng thanh tìm kiếm (Esc)",
                                            "Close search bar (Esc)",
                                        ))
                                        .clicked()
                                        {
                                            self.in_chat_search_open = false;
                                            self.in_chat_search_query.clear();
                                            self.in_chat_search_last_query.clear();
                                            self.in_chat_search_hit_pos = 0;
                                        }
                                    });
                                });
                            });
                        if nav_step != 0 && !matched_indices.is_empty() {
                            let n = matched_indices.len();
                            self.in_chat_search_hit_pos = if nav_step < 0 {
                                if self.in_chat_search_hit_pos == 0 {
                                    n - 1
                                } else {
                                    self.in_chat_search_hit_pos - 1
                                }
                            } else {
                                (self.in_chat_search_hit_pos + 1) % n
                            };
                            if let Some(&target_idx) = matched_indices.get(self.in_chat_search_hit_pos)
                            {
                                if let Some(m_ref) = self
                                    .threads
                                    .get(self.selected_thread_index)
                                    .and_then(|t| t.messages.get(target_idx))
                                    .map(super::compose_state::message_jump_reference)
                                {
                                    self.trigger_quote_jump(
                                        &thread_id,
                                        m_ref,
                                        Some(target_idx),
                                        3,
                                    );
                                    ctx.request_repaint();
                                }
                            }
                        }
                        if open_context_hit && !matched_indices.is_empty() {
                            if let Some(&target_idx) = matched_indices.get(self.in_chat_search_hit_pos)
                            {
                                if let Some(m_ref) = self
                                    .threads
                                    .get(self.selected_thread_index)
                                    .and_then(|t| t.messages.get(target_idx))
                                    .map(super::compose_state::message_jump_reference)
                                {
                                    self.search_return_banner =
                                        Some(super::compose_state::SearchReturnState {
                                            thread_id: thread_id.clone(),
                                            query: self.in_chat_search_query.clone(),
                                            starred_only: self.filter_starred_only,
                                            hit_pos: self.in_chat_search_hit_pos,
                                        });
                                    self.in_chat_search_open = false;
                                    self.in_chat_search_query.clear();
                                    self.in_chat_search_last_query.clear();
                                    self.filter_starred_only = false;
                                    self.trigger_quote_jump(
                                        &thread_id,
                                        m_ref,
                                        Some(target_idx),
                                        4,
                                    );
                                    ctx.request_repaint();
                                }
                            }
                        }
                    } else if self
                        .search_return_banner
                        .as_ref()
                        .is_some_and(|b| b.thread_id == thread_id)
                    {
                        let mut restore_search = false;
                        let mut dismiss_banner = false;
                        let query_preview = self
                            .search_return_banner
                            .as_ref()
                            .map(|b| b.query.clone())
                            .unwrap_or_default();
                        egui::Frame::none()
                            .fill(pal.soft_tint(pal.primary))
                            .stroke(Stroke::new(1.0_f32, pal.soft_stroke(pal.primary)))
                            .inner_margin(Margin::symmetric(14.0, 6.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(if en {
                                            format!("Viewing result for \"{query_preview}\" in full conversation")
                                        } else {
                                            format!("Đang xem kết quả \"{query_preview}\" trong toàn bộ hội thoại")
                                        })
                                        .size(12.0)
                                        .color(pal.primary_hover)
                                        .strong(),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if crate::gui::theme::a11y_compact_button(
                                            ui,
                                            lucide::X,
                                            tr(en, "Ẩn thanh quay lại tìm kiếm", "Dismiss return banner"),
                                            crate::gui::theme::MIN_HIT_TARGET,
                                        )
                                        .clicked()
                                        {
                                            dismiss_banner = true;
                                        }
                                        if crate::gui::theme::a11y_compact_button(
                                            ui,
                                            tr(en, "Quay lại tìm kiếm", "Back to search"),
                                            tr(en, "Quay lại kết quả tìm kiếm", "Back to search results"),
                                            crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                        )
                                        .clicked()
                                        {
                                            restore_search = true;
                                        }
                                    });
                                });
                            });
                        if restore_search {
                            if let Some(ret) = self.search_return_banner.take() {
                                self.in_chat_search_open = true;
                                self.in_chat_search_query = ret.query;
                                self.in_chat_search_last_query = self.in_chat_search_query.clone();
                                self.filter_starred_only = ret.starred_only;
                                self.in_chat_search_hit_pos = ret.hit_pos;
                            }
                        } else if dismiss_banner {
                            self.search_return_banner = None;
                        }
                    }

                    let posting_restricted = self.threads.get(self.selected_thread_index)
                        .is_some_and(|thread| thread.is_group && thread.presentation.posting_restricted == Some(true));

                    let composer_id = Id::new(("chat_composer_input", &thread_id));
                    let composer_cursor_char =
                        egui::TextEdit::load_state(ui.ctx(), composer_id)
                            .and_then(|st| st.cursor.char_range())
                            .map(|r| r.primary.index);
                    let mention_head = match composer_cursor_char {
                        Some(ci) => {
                            let b = self
                                .input_message
                                .char_indices()
                                .nth(ci)
                                .map(|(idx, _)| idx)
                                .unwrap_or(self.input_message.len());
                            &self.input_message[..b]
                        }
                        None => self.input_message.as_str(),
                    };
                    let active_mention_info = if is_group && self.settings.suggest_mentions {
                        extract_active_mention_query(mention_head)
                            .map(|(pos, q)| (pos, q.to_string()))
                    } else {
                        None
                    };
                    let mut mention_candidates: Vec<MentionCandidate> = Vec::new();
                    if let Some((_, ref query)) = active_mention_info {
                        if &self.dismissed_mention_suggest_for != query {
                            let q_trim = query.trim();
                            let q_fold = crate::chat::strip_vn_for_sticker_kw(q_trim);

                            if q_trim.is_empty()
                                || "all".contains(&q_fold)
                                || "tat ca".contains(&q_fold)
                                || "nhom".contains(&q_fold)
                            {
                                mention_candidates.push(MentionCandidate {
                                    id: crate::chat::ALL_MENTION_UID.to_string(),
                                    name: "All".to_string(),
                                    avatar: None,
                                    role: tr(
                                        en,
                                        "Nhắc cả nhóm (@All)",
                                        "Mention everyone (@All)",
                                    )
                                    .to_string(),
                                    is_all: true,
                                });
                            }

                            if let Some(members) = self.group_members_map.get(&thread_id) {
                                for m in members {
                                    if m.name.trim().is_empty() {
                                        continue;
                                    }
                                    if q_trim.is_empty() {
                                        mention_candidates.push(MentionCandidate {
                                            id: m.id.clone(),
                                            name: m.name.clone(),
                                            avatar: m.avatar.clone(),
                                            role: m.role.clone(),
                                            is_all: false,
                                        });
                                    } else {
                                        let m_fold = crate::chat::strip_vn_for_sticker_kw(&m.name);
                                        if m.name.to_lowercase().contains(&q_trim.to_lowercase())
                                            || m_fold.contains(&q_fold)
                                        {
                                            mention_candidates.push(MentionCandidate {
                                                id: m.id.clone(),
                                                name: m.name.clone(),
                                                avatar: m.avatar.clone(),
                                                role: m.role.clone(),
                                                is_all: false,
                                            });
                                        }
                                    }
                                }
                            } else if self.fetching_group_members.insert(thread_id.clone()) {
                                if let Some(tx) = WORKER_TX.get() {
                                    let _ = tx.send(WorkerCmd::FetchGroupMembers {
                                        group_id: thread_id.clone(),
                                    });
                                }
                            }
                        }
                    }

                    let contextual_stickers = if posting_restricted { Vec::new() } else { self.resolve_contextual_sticker_suggestions(ctx) };
                    let composer_link_preview = if posting_restricted {
                        None
                    } else {
                        self.resolve_composer_link_preview(ctx)
                    };
                    // Do NOT subtract `contextual_stickers` height from `picker_reserve`!
                    // The sticker strip is a true floating overlay (`egui::Area`) above the composer bar
                    // (matching Zalo PC's `PopoverIdentitiesDefine.STICKER_SUGGESTION`), so the message scroll
                    // area and composer input box never shift or lose IME focus while typing.
                    let has_typing_banner = self.settings.show_typing_indicator
                        && self
                            .typing_map
                            .get(&thread_id)
                            .is_some_and(|(_, until)| *until > std::time::Instant::now());
                    let has_sched_banner = self
                        .scheduled_items
                        .iter()
                        .any(|s| s.thread_id == thread_id);
                    let sticker_picker_t = self.anim_bool(
                        ctx,
                        Id::new("sticker_picker_anim"),
                        self.sticker_picker_open && !posting_restricted,
                        0.16,
                    );
                    let sticker_picker_h = if sticker_picker_t > 0.01 {
                        crate::gui::layout::compute_sticker_picker_height(screen_rect.height())
                            * sticker_picker_t
                    } else {
                        0.0
                    };
                    let picker_reserve = if posting_restricted {
                        0.0
                    } else {
                        sticker_picker_h
                            + (if self.replying_to.is_some() { 52.0 } else { 0.0 })
                            + (if self.editing_message.is_some() { 52.0 } else { 0.0 })
                            + (if self.voice_recorder.is_some() { 46.0 } else { 0.0 })
                            + (if has_typing_banner { 36.0 } else { 0.0 })
                            + (if self.active_attachments().is_empty() {
                                0.0
                            } else {
                                92.0
                            })
                            + (if has_sched_banner { 36.0 } else { 0.0 })
                    };
                    let mut pending_action: Option<(usize, BubbleAction)> = None;
                    let mut poll_actions: Vec<(String, PollCardAction)> = Vec::new();
                    let mut poll_fetches: Vec<(String, i64)> = Vec::new();
                    let mut load_older_clicked = false;
                    let mut custom_toast: Option<String> = None;
                    // each frame, so a 2 000-message group re-laid out 2 000 galleys per repaint.
                    // "Tải thêm tin nhắn cũ" widens the window before asking the server.
                    if self.chat_render_window.0 != thread_id {
                        self.chat_render_window = (thread_id.clone(), CHAT_RENDER_STEP);
                    }
                    let jump_index = self.quote_jump.as_ref().and_then(|jump| {
                        self.threads
                            .get(self.selected_thread_index)
                            .and_then(|thread| jump.target_index(&thread_id, &thread.messages))
                    });
                    if jump_index.is_none() {
                        self.quote_jump = None;
                    }
                    let jump_scroll_pending = self
                        .quote_jump
                        .as_ref()
                        .map(|jump| jump.scroll_pending)
                        .unwrap_or(false);
                    let mut jump_scrolled = false;
                    if let Some(index) = jump_index {
                        let count = self
                            .threads
                            .get(self.selected_thread_index)
                            .map(|thread| thread.messages.len())
                            .unwrap_or(0);
                        self.chat_render_window.1 = crate::message_navigation::render_limit_for_target(
                            self.chat_render_window.1,
                            count,
                            index,
                        );
                    }
                    let render_limit = self.chat_render_window.1;
                    let mut widen_window = false;
                    let (member_avatar_by_key, member_name_by_uid) = if is_group {
                        if self.group_sender_cache.thread_id != thread_id
                            || self.group_sender_cache.gen != self.group_sender_gen
                        {
                            let mut avas = HashMap::new();
                            let mut names = HashMap::new();
                            for th in self.threads.iter().filter(|th| !th.is_group) {
                                if let Some(ref ava) = th.avatar {
                                    if !ava.is_empty() {
                                        avas.insert(th.id.clone(), ava.clone());
                                        avas.insert(th.name.clone(), ava.clone());
                                    }
                                }
                                names.insert(th.id.clone(), th.name.clone());
                            }
                            let empty_vec = Vec::new();
                            let members =
                                self.group_members_map.get(&thread_id).unwrap_or_else(|| {
                                    self.threads
                                        .get(self.selected_thread_index)
                                        .map(|t| &t.presentation.members)
                                        .unwrap_or(&empty_vec)
                                });
                            for m in members {
                                if let Some(ref ava) = m.avatar {
                                    if !ava.is_empty() {
                                        avas.insert(m.id.clone(), ava.clone());
                                        avas.insert(m.name.clone(), ava.clone());
                                    }
                                }
                                if !m.name.is_empty() {
                                    names.insert(m.id.clone(), m.name.clone());
                                }
                            }
                            self.group_sender_cache.gen = self.group_sender_gen;
                            self.group_sender_cache.thread_id = thread_id.clone();
                            self.group_sender_cache.avatar_by_key = std::sync::Arc::new(avas);
                            self.group_sender_cache.name_by_uid = std::sync::Arc::new(names);
                        }
                        (
                            std::sync::Arc::clone(&self.group_sender_cache.avatar_by_key),
                            std::sync::Arc::clone(&self.group_sender_cache.name_by_uid),
                        )
                    } else {
                        (std::sync::Arc::default(), std::sync::Arc::default())
                    };
                    let approx_chars_per_line = ((ui.available_width() - 120.0).max(80.0) / 7.5).max(12.0) as usize;
                    let composer_lines = self
                        .input_message
                        .split('\n')
                        .map(|seg| seg.chars().count().div_ceil(approx_chars_per_line).max(1))
                        .sum::<usize>()
                        .clamp(1, 5);
                    let composer_extra_h = if posting_restricted { 0.0 } else { (composer_lines.saturating_sub(1) as f32) * 20.0 };
                    let base_composer_h = if posting_restricted { 64.0 } else { 108.0 };
                    let bottom_measure_id = Id::new(("chat_bottom_measured_h", &thread_id));
                    let bottom_pass_id = Id::new("chat_bottom_sync_passes");
                    let measured_bottom_h: Option<f32> =
                        ctx.data(|d| d.get_temp::<f32>(bottom_measure_id));
                    let reserved_bottom_h = measured_bottom_h.unwrap_or_else(|| {
                        base_composer_h + composer_extra_h + picker_reserve
                    });
                    let msg_area_height = compute_chat_stream_height(
                        ui.available_height(),
                        reserved_bottom_h,
                    );
                    let scroll_id = ui.make_persistent_id(Id::new(("chat_scroll", &thread_id)));
                    let rendered_offset_y = egui::scroll_area::State::load(ctx, scroll_id)
                        .map_or(0.0, |s| s.offset.y);
                    if jump_index.is_some() {
                        self.force_scroll_to_bottom = false;
                    }
                    let force_snap = self.force_scroll_to_bottom && jump_index.is_none();
                    let chat_scroll_out = egui::ScrollArea::vertical()
                        .id_salt(("chat_scroll", &thread_id))
                        .max_height(msg_area_height)
                        .auto_shrink([false, false])
                        .scroll_bar_visibility(
                            egui::scroll_area::ScrollBarVisibility::AlwaysVisible,
                        )
                        .animated(!force_snap)
                        .stick_to_bottom(jump_index.is_none())
                        .show(ui, |ui| {
                            let reading_pad =
                                crate::gui::layout::reading_column_side_padding(ui.available_width());
                            egui::Frame::none()
                                .inner_margin(Margin::symmetric(18.0 + reading_pad, 12.0))
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 0.0;
                                    if let Some(thread) =
                                        self.threads.get(self.selected_thread_index)
                                    {
                                        if thread.messages.is_empty() {
                                            ui.vertical_centered(|ui| {
                                                ui.add_space(60.0);
                                                ui.label(
                                                    RichText::new(tr(
                                                        en,
                                                        "Chưa có tin nhắn trong cuộc trò chuyện này.",
                                                        "No messages in this conversation yet.",
                                                    ))
                                                    .size(14.0)
                                                    .color(pal.text_muted),
                                                );
                                            });
                                        } else {
                                            let filter_active =
                                                self.in_chat_search_open || self.filter_starred_only;
                                            let has_more_in_memory =
                                                !filter_active && thread.messages.len() > render_limit;
                                            let reached_start = self.history_reached_start.contains(&thread_id);

                                            if reached_start && !has_more_in_memory {
                                                ui.vertical_centered(|ui| {
                                                    ui.add_space(8.0);
                                                    ui.label(
                                                        RichText::new(tr(
                                                            en,
                                                            "— Đây là tin nhắn đầu tiên của cuộc trò chuyện —",
                                                            "— Beginning of conversation —",
                                                        ))
                                                            .size(11.5)
                                                            .color(pal.text_muted),
                                                    );
                                                    ui.add_space(8.0);
                                                });
                                            } else {
                                                ui.vertical_centered(|ui| {
                                                    let hist_btn = egui::Button::new(
                                                        RichText::new(format!(
                                                            "{} {}",
                                                            lucide::REFRESH,
                                                            tr(
                                                                en,
                                                                "Tải thêm tin nhắn cũ",
                                                                "Load older messages",
                                                            )
                                                        ))
                                                        .size(11.5)
                                                        .color(pal.text_secondary),
                                                    )
                                                    .fill(pal.bg_elevated)
                                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                                    .rounding(Rounding::same(12.0));
                                                    let hist_resp = ui
                                                        .add(hist_btn)
                                                        .on_hover_cursor(CursorIcon::PointingHand)
                                                        .on_hover_text(tr(
                                                            en,
                                                            "Đồng bộ thêm lịch sử tin nhắn cũ từ máy chủ Zalo",
                                                            "Sync older message history from Zalo",
                                                        ));
                                                    let (_, hist_act) = crate::gui::theme::a11y_button(
                                                        ui,
                                                        hist_resp,
                                                        tr(en, "Tải thêm tin nhắn cũ", "Load older messages"),
                                                        true,
                                                        pal,
                                                        Rounding::same(12.0),
                                                        false,
                                                    );
                                                    if hist_act {
                                                        if has_more_in_memory {
                                                            widen_window = true;
                                                            let new_count = (render_limit + CHAT_RENDER_STEP).min(thread.messages.len());
                                                            custom_toast = Some(if en {
                                                                format!("Loaded more messages ({new_count}/{})", thread.messages.len())
                                                            } else {
                                                                format!("Đã hiển thị thêm tin nhắn cũ ({new_count}/{})", thread.messages.len())
                                                            });
                                                        } else {
                                                            if let Some(tx) = WORKER_TX.get() {
                                                                let _ = tx.send(
                                                                    WorkerCmd::LoadGroupHistory {
                                                                        group_id: thread_id.clone(),
                                                                        is_group,
                                                                        have: thread.messages.len(),
                                                                        user_initiated: true,
                                                                    },
                                                                );
                                                            }
                                                            load_older_clicked = true;
                                                        }
                                                    }
                                                    ui.add_space(6.0);
                                                });
                                            }
                                            let only_starred = self.filter_starred_only;
                                            let in_chat_q = if self.in_chat_search_open {
                                                self.in_chat_search_query.trim().to_lowercase()
                                            } else {
                                                String::new()
                                            };
                                            let in_chat_folded = fold_vn_search(&in_chat_q);
                                            let visible_indices: Vec<usize> = thread
                                                .messages
                                                .iter()
                                                .enumerate()
                                                .filter(|(_, m)| {
                                                    super::compose_state::message_matches_filters(
                                                        m,
                                                        only_starred,
                                                        &in_chat_q,
                                                        &in_chat_folded,
                                                    )
                                                })
                                                .map(|(i, _)| i)
                                                .collect();
                                            // Search and the starred filter still scan everything.
                                            let visible_indices: Vec<usize> =
                                                if only_starred || !in_chat_q.is_empty() {
                                                    visible_indices
                                                } else {
                                                    let skip = visible_indices
                                                        .len()
                                                        .saturating_sub(render_limit);
                                                    visible_indices[skip..].to_vec()
                                                };
                                            match super::compose_state::classify_filtered_empty_state(
                                                visible_indices.len(),
                                                !in_chat_q.is_empty(),
                                                only_starred,
                                                reached_start,
                                            ) {
                                                super::compose_state::FilteredEmptyKind::None => {}
                                                kind => {
                                                    let msg_txt = match kind {
                                                        super::compose_state::FilteredEmptyKind::NoStarredExhausted => tr(
                                                            en,
                                                            "Cuộc trò chuyện này chưa có tin nhắn gắn sao nào.",
                                                            "No starred messages in this conversation.",
                                                        )
                                                        .to_string(),
                                                        super::compose_state::FilteredEmptyKind::NoStarredInLoaded => tr(
                                                            en,
                                                            "Chưa thấy tin nhắn gắn sao nào trong lịch sử đã tải. Hãy nhấn \"Tải thêm tin nhắn cũ\" ở trên để kiểm tra thêm.",
                                                            "No starred messages in loaded history yet. Click \"Load older messages\" above to check earlier history.",
                                                        )
                                                        .to_string(),
                                                        super::compose_state::FilteredEmptyKind::NoSearchHitsExhausted => {
                                                            let q_disp = self.in_chat_search_query.trim();
                                                            if en {
                                                                format!("No messages matching \"{q_disp}\" in full conversation history.")
                                                            } else {
                                                                format!("Không tìm thấy tin nhắn nào khớp \"{q_disp}\" trong toàn bộ lịch sử.")
                                                            }
                                                        }
                                                        super::compose_state::FilteredEmptyKind::NoSearchHitsInLoaded => {
                                                            let q_disp = self.in_chat_search_query.trim();
                                                            if en {
                                                                format!("No matches for \"{q_disp}\" in loaded history. Click \"Load older messages\" above to search earlier history.")
                                                            } else {
                                                                format!("Chưa thấy kết quả cho \"{q_disp}\" trong phần đã tải. Nhấn \"Tải thêm tin nhắn cũ\" ở trên để tìm xa hơn.")
                                                            }
                                                        }
                                                        super::compose_state::FilteredEmptyKind::None => String::new(),
                                                    };
                                                    ui.vertical_centered(|ui| {
                                                        ui.add_space(56.0);
                                                        crate::gui::theme::a11y_live_region(
                                                            ui,
                                                            Id::new("filtered_empty_live"),
                                                            &msg_txt,
                                                            false,
                                                        );
                                                        ui.label(
                                                            RichText::new(msg_txt)
                                                                .size(13.5)
                                                                .color(pal.text_muted),
                                                        );
                                                    });
                                                }
                                            }
                                            let last_outgoing_idx = thread
                                                .messages
                                                .iter()
                                                .enumerate()
                                                .rev()
                                                .find(|(_, m)| {
                                                    m.is_outgoing && !is_system_notice_message(m)
                                                })
                                                .map(|(i, _)| i);
                                            let visible_msgs: Vec<&crate::chat::ChatMessage> = visible_indices
                                                .iter()
                                                .map(|&i| &thread.messages[i])
                                                .collect();
                                            let album_runs = album_run_lengths(&visible_msgs);
                                            // Each poll's card sits under its newest visible event
                                            // (Zalo Web `getLastMessagePoll`); index -> (poll id, question, ts).
                                            let mut poll_card_at: HashMap<usize, (String, String, i64)> =
                                                HashMap::new();
                                            if is_group {
                                                let mut newest: HashMap<String, (usize, String, i64)> =
                                                    HashMap::new();
                                                for &i in &visible_indices {
                                                    let m = &thread.messages[i];
                                                    if m.kind != crate::message_model::MessageKind::System {
                                                        continue;
                                                    }
                                                    if let Some(r) = crate::poll::poll_ref(m) {
                                                        let ts = crate::clock::normalize_ts_ms(m.ts);
                                                        let question = match newest.get(&r.poll_id) {
                                                            Some((_, q, _)) if r.question.is_empty() => q.clone(),
                                                            _ => r.question,
                                                        };
                                                        newest.insert(r.poll_id, (i, question, ts));
                                                    }
                                                }
                                                for (poll_id, (i, question, ts)) in newest {
                                                    let fetch = match self.polls.get(&poll_id) {
                                                        Some(st) => st.needs_fetch(ts),
                                                        None => true,
                                                    };
                                                    if fetch {
                                                        poll_fetches.push((poll_id.clone(), ts));
                                                    }
                                                    poll_card_at.insert(i, (poll_id, question, ts));
                                                }
                                            }

                                            let vanish_now_ms =
                                                crate::login::unix_now().saturating_mul(1000);
                                            let any_chat_modal_open = self.settings_modal_open
                                                || self.phone_modal_open
                                                || self.update_modal_open
                                                || self.feed_modal_open
                                                || self.schedule_editor.open
                                                || self.delete_account_confirm.open
                                                || self.saved_modal_open
                                                || self.reminder_modal_open
                                                || self.folder_modal_open
                                                || self.forward_msg.is_some()
                                                || self.mention_profile_sheet.is_some()
                                                || self.image_viewer.is_some()
                                                || self.video_player.is_some()
                                                || self.doc_viewer.is_some()
                                                || self.edit_history_open.is_some();
                                            ctx.data_mut(|d| {
                                                d.insert_temp(
                                                    Id::new("pref_double_click_to_reply"),
                                                    self.settings.double_click_to_reply,
                                                );
                                                d.insert_temp(
                                                    Id::new("chat_overlay_modal_open"),
                                                    any_chat_modal_open,
                                                );
                                            });
                                            let row_w = ui.available_width().max(1.0);
                                            let width_bucket = row_w.round() as u32;
                                            let msg_count = thread.messages.len();
                                            let ppp_bits = ctx.pixels_per_point().to_bits();
                                            let md_flags = (self.settings.render_markdown as u8)
                                                | ((self.settings.zalo_single_star_bold as u8) << 1);
                                            if self.chat_row_heights.thread_id != thread_id
                                                || self.chat_row_heights.msg_count != msg_count
                                                || self.chat_row_heights.width_bucket != width_bucket
                                                || self.chat_row_heights.ppp_bits != ppp_bits
                                                || self.chat_row_heights.font_family
                                                    != self.settings.font_family
                                                || self.chat_row_heights.dark_mode != pal.is_dark
                                                || self.chat_row_heights.md_flags != md_flags
                                                || self.chat_row_heights.entries.len() > 2000
                                            {
                                                self.chat_row_heights.thread_id = thread_id.clone();
                                                self.chat_row_heights.msg_count = msg_count;
                                                self.chat_row_heights.width_bucket = width_bucket;
                                                self.chat_row_heights.ppp_bits = ppp_bits;
                                                self.chat_row_heights.font_family =
                                                    self.settings.font_family.clone();
                                                self.chat_row_heights.dark_mode = pal.is_dark;
                                                self.chat_row_heights.md_flags = md_flags;
                                                self.chat_row_heights.entries.clear();
                                            }
                                            let clip_rect = ui.clip_rect();
                                            let visible_top_guard = clip_rect.top() - 480.0;
                                            let visible_bot_guard = clip_rect.bottom() + 480.0;
                                            let has_any_quote = visible_indices
                                                .iter()
                                                .any(|&i| thread.messages[i].reply_to_id.is_some());
                                            let mut quote_lookup: HashMap<String, usize> = HashMap::new();
                                            if has_any_quote {
                                                quote_lookup.reserve(thread.messages.len() * 2);
                                                let insert_ref_id =
                                                    |map: &mut HashMap<String, usize>, raw: &str, idx: usize| {
                                                        if !raw.trim().is_empty() && !raw.bytes().all(|b| b == b'0') {
                                                            map.entry(raw.to_string()).or_insert(idx);
                                                        }
                                                    };
                                                for (mi, m) in thread.messages.iter().enumerate() {
                                                    insert_ref_id(&mut quote_lookup, &m.id, mi);
                                                    insert_ref_id(&mut quote_lookup, &m.client_message_id, mi);
                                                    for v in [&m.wire_ref.server_id, &m.wire_ref.client_id]
                                                        .into_iter()
                                                        .flatten()
                                                    {
                                                        match v {
                                                            serde_json::Value::String(s) => {
                                                                insert_ref_id(&mut quote_lookup, s, mi);
                                                            }
                                                            serde_json::Value::Number(n)
                                                                if n.is_u64() || n.is_i64() =>
                                                            {
                                                                insert_ref_id(
                                                                    &mut quote_lookup,
                                                                    &n.to_string(),
                                                                    mi,
                                                                );
                                                            }
                                                            _ => {}
                                                        }
                                                    }
                                                }
                                            }
                                            for (pos, &idx) in visible_indices.iter().enumerate() {
                                                // Later photos of an album are drawn inside the first one's grid.
                                                let run_len = album_runs[pos];
                                                if run_len == 0 {
                                                    continue;
                                                }
                                                let album: Vec<(usize, &crate::chat::ChatMessage)> = if run_len >= 2 {
                                                    visible_indices[pos..pos + run_len]
                                                        .iter()
                                                        .map(|&i| (i, &thread.messages[i]))
                                                        .collect()
                                                } else {
                                                    Vec::new()
                                                };
                                                let msg = &thread.messages[idx];
                                                let prev_msg = pos
                                                    .checked_sub(1)
                                                    .and_then(|p| visible_indices.get(p))
                                                    .map(|&pi| &thread.messages[pi]);
                                                let next_msg = visible_indices
                                                    .get(pos + run_len)
                                                    .map(|&ni| &thread.messages[ni]);

                                                if should_show_time_divider(prev_msg, msg) {
                                                    if pos > 0 {
                                                        ui.add_space(10.0);
                                                    }
                                                    render_date_divider(ui, msg, pal);
                                                    ui.add_space(10.0);
                                                }

                                                let prev_same_sender = prev_msg
                                                    .map(|pm| same_message_cluster(pm, msg))
                                                    .unwrap_or(false);
                                                let next_same_sender = next_msg
                                                    .map(|nm| same_message_cluster(msg, nm))
                                                    .unwrap_or(false);
                                                let is_latest_outgoing = last_outgoing_idx
                                                    .is_some_and(|l| visible_indices[pos..pos + run_len].contains(&l));
                                                let s_id = if is_group {
                                                    crate::chat::sidebar_sender_id(msg).or_else(|| {
                                                        if msg.sender.chars().all(|c| c.is_ascii_digit()) {
                                                            Some(msg.sender.clone())
                                                        } else {
                                                            None
                                                        }
                                                    })
                                                } else {
                                                    None
                                                };
                                                let sender_ava_opt = if !is_group {
                                                    thread_avatar.as_deref()
                                                } else {
                                                    s_id.as_deref()
                                                        .and_then(|id| member_avatar_by_key.get(id))
                                                        .or_else(|| member_avatar_by_key.get(msg.sender.as_str()))
                                                        .map(|s| s.as_str())
                                                };
                                                let display_sender_fallback = if is_group {
                                                    s_id.as_deref()
                                                        .and_then(|id| member_name_by_uid.get(id))
                                                        .map(|s| s.as_str())
                                                        .unwrap_or(&thread_name)
                                                } else {
                                                    &thread_name
                                                };
                                                let quoted_target = msg
                                                    .reply_to_id
                                                    .as_deref()
                                                    .filter(|rid| !rid.trim().is_empty() && !rid.bytes().all(|b| b == b'0'))
                                                    .and_then(|rid| quote_lookup.get(rid))
                                                    .map(|&qi| &thread.messages[qi]);
                                                let translate_key = crate::chat::translate_request_key(&thread_id, &msg.id);
                                                let translate_pending = self.translate_pending.contains(&translate_key);
                                                let doc_preview = self.doc_previews.get(&msg.id).map(|s| s.as_str());
                                                let doc_preview_loading = self.doc_preview_loading.contains(&msg.id);
                                                let doc_preview_err = self.doc_preview_errors.get(&msg.id).map(|s| s.as_str());
                                                let vanish_rem = thread.vanish.as_ref().and_then(|v| {
                                                    let ts_ms = crate::clock::normalize_ts_ms(msg.ts);
                                                    v.remaining_ms(ts_ms, vanish_now_ms)
                                                });

                                                let is_system = is_system_notice_message(msg);
                                                let row_sig = {
                                                    use std::hash::{Hash, Hasher};
                                                    let mut h = std::collections::hash_map::DefaultHasher::new();
                                                    idx.hash(&mut h);
                                                    prev_same_sender.hash(&mut h);
                                                    next_same_sender.hash(&mut h);
                                                    is_latest_outgoing.hash(&mut h);
                                                    msg.id.hash(&mut h);
                                                    msg.client_message_id.hash(&mut h);
                                                    msg.text.hash(&mut h);
                                                    std::mem::discriminant(&msg.kind).hash(&mut h);
                                                    std::mem::discriminant(&msg.delivery).hash(&mut h);
                                                    msg.time.hash(&mut h);
                                                    msg.edited.hash(&mut h);
                                                    msg.media_size.hash(&mut h);
                                                    msg.photo_original_url.hash(&mut h);
                                                    msg.is_pinned.hash(&mut h);
                                                    msg.is_starred.hash(&mut h);
                                                    msg.sticker_id.hash(&mut h);
                                                    msg.sticker_cate_id.hash(&mut h);
                                                    msg.reactions.len().hash(&mut h);
                                                    msg.reaction_summaries.len().hash(&mut h);
                                                    msg.local_path.hash(&mut h);
                                                    msg.link_title.hash(&mut h);
                                                    msg.link_desc.hash(&mut h);
                                                    msg.link_thumb.hash(&mut h);
                                                    msg.link_url.hash(&mut h);
                                                    msg.reply_to_id.hash(&mut h);
                                                    quoted_target.map(|q| (&q.id, &q.text)).hash(&mut h);
                                                    display_sender_fallback.hash(&mut h);
                                                    self.failed_stickers.len().hash(&mut h);
                                                    sender_ava_opt
                                                        .is_some_and(|u| {
                                                            self.sticker_textures.contains_key(&format!(
                                                                "avt_{}",
                                                                crate::crypto::md5_hex(u)
                                                            ))
                                                        })
                                                        .hash(&mut h);
                                                    crate::gui::messages::photo_effective_url(
                                                        msg,
                                                        &self.failed_stickers,
                                                    )
                                                    .and_then(|u| {
                                                        self.sticker_textures
                                                            .get(&crate::gui::thumb_cache_key(u))
                                                    })
                                                    .map(|t| t.size())
                                                    .hash(&mut h);
                                                    msg.sticker_id
                                                        .and_then(|sid| {
                                                            let cate = msg.sticker_cate_id.unwrap_or(0);
                                                            let k = format!("stk_{cate}_{sid}");
                                                            self.sticker_textures.get(&k)
                                                        })
                                                        .map(|t| t.size())
                                                        .hash(&mut h);
                                                    msg.link_url
                                                        .as_deref()
                                                        .and_then(|u| {
                                                            let k = format!(
                                                                "vid_{}",
                                                                crate::crypto::md5_hex(u)
                                                            );
                                                            self.sticker_textures.get(&k)
                                                        })
                                                        .map(|t| t.size())
                                                        .hash(&mut h);
                                                    msg.link_thumb
                                                        .as_deref()
                                                        .or(msg.link_url.as_deref())
                                                        .is_some_and(|u| {
                                                            self.sticker_textures.contains_key(&crate::gui::thumb_cache_key(u))
                                                        })
                                                        .hash(&mut h);
                                                    doc_preview.is_some().hash(&mut h);
                                                    doc_preview_loading.hash(&mut h);
                                                    doc_preview_err.is_some().hash(&mut h);
                                                    msg.translation.is_some().hash(&mut h);
                                                    translate_pending.hash(&mut h);
                                                    h.finish()
                                                };
                                                let can_cull = !is_system
                                                    && run_len == 1
                                                    && !force_snap
                                                    && !jump_scroll_pending
                                                    && jump_index != Some(idx)
                                                    && vanish_rem.is_none()
                                                    && !poll_card_at.contains_key(&idx)
                                                    && pos + run_len < visible_indices.len().saturating_sub(2);
                                                let cur_top = ui.cursor().top();
                                                let culled_h = if can_cull {
                                                    self.chat_row_heights
                                                        .entries
                                                        .get(&idx)
                                                        .and_then(|&(sig, h)| (sig == row_sig && h > 0.0).then_some(h))
                                                        .filter(|&h| cur_top + h < visible_top_guard || cur_top > visible_bot_guard)
                                                } else {
                                                    None
                                                };
                                                if let Some(h) = culled_h {
                                                    let _ = ui.allocate_exact_size(Vec2::new(row_w, h), Sense::hover());
                                                    continue;
                                                }

                                                let loading_before = self.loading_stickers.len();
                                                let row = ui.scope(|ui| {
                                                    if is_system {
                                                        render_system_notice_pill(ui, msg, pal);
                                                        ui.add_space(6.0);
                                                        if let Some((poll_id, question, _)) = poll_card_at.get(&idx) {
                                                            if let Some(a) = render_poll_card(
                                                                ui,
                                                                question,
                                                                self.polls.get(poll_id),
                                                                &self.user_uin,
                                                                &member_name_by_uid,
                                                                pal,
                                                                vanish_now_ms,
                                                                en,
                                                            ) {
                                                                poll_actions.push((poll_id.clone(), a));
                                                            }
                                                            ui.add_space(10.0);
                                                        }
                                                        return;
                                                    }
                                                    if let Some(action) = render_chat_bubble(
                                                        ui,
                                                        msg,
                                                        prev_same_sender,
                                                        next_same_sender,
                                                        is_latest_outgoing,
                                                        is_group,
                                                        display_sender_fallback,
                                                        sender_ava_opt,
                                                        pal,
                                                        &self.sticker_textures,
                                                        &mut self.loading_stickers,
                                                        &self.failed_stickers,
                                                        &self.emoji_textures,
                                                        idx,
                                                        &album,
                                                        quoted_target,
                                                        vanish_rem,
                                                        translate_pending,
                                                        doc_preview,
                                                        doc_preview_loading,
                                                        doc_preview_err,
                                                        crate::gui::messages::MdOptions {
                                                            enabled: self.settings.render_markdown,
                                                            zalo_bold: self.settings.zalo_single_star_bold,
                                                        },
                                                    ) {
                                                        pending_action = Some((idx, action));
                                                    }
                                                    let has_badge = !msg.reactions.is_empty() || !msg.reaction_summaries.is_empty();
                                                    let is_card = msg.link_src.is_some()
                                                        || msg.link_title.is_some()
                                                        || msg.link_thumb.is_some()
                                                        || msg.oa_card.is_some()
                                                        || crate::gui::messages::is_zalo_photo_message(msg)
                                                        || crate::gui::messages::is_zalo_file_or_video_message(msg);
                                                    let space = if next_same_sender {
                                                        if has_badge || is_card {
                                                            10.0
                                                        } else {
                                                            6.0
                                                        }
                                                    } else {
                                                        16.0
                                                    };
                                                    ui.add_space(space);
                                                });
                                                if !is_system
                                                    && run_len == 1
                                                    && vanish_rem.is_none()
                                                    && self.loading_stickers.len() == loading_before
                                                    && row.response.rect.height() > 0.0
                                                {
                                                    self.chat_row_heights
                                                        .entries
                                                        .insert(idx, (row_sig, row.response.rect.height()));
                                                }
                                                if jump_index == Some(idx) {
                                                    render_quote_target(
                                                        ui,
                                                        row.response.rect,
                                                        jump_scroll_pending,
                                                        pal.primary,
                                                    );
                                                    jump_scrolled |= jump_scroll_pending;
                                                }
                                            }
                                            let _ = ui.allocate_exact_size(Vec2::new(1.0, 1.0), Sense::hover());
                                        }
                                    }
                                });
                        });

                    let max_scroll_offset = (chat_scroll_out.content_size.y
                        - chat_scroll_out.inner_rect.height())
                    .max(0.0);
                    let resync_y = compute_chat_scroll_resync(
                        force_snap,
                        jump_index.is_some(),
                        rendered_offset_y,
                        chat_scroll_out.state.offset.y,
                        chat_scroll_out.content_size.y,
                        chat_scroll_out.inner_rect.height(),
                    );
                    if force_snap {
                        self.force_scroll_to_bottom = false;
                    }
                    if let Some(target_y) = resync_y {
                        sync_chat_scroll_bottom_pass(
                            ctx,
                            chat_scroll_out.id,
                            target_y,
                            chat_scroll_out.state.offset.x,
                        );
                    }
                    let effective_offset_y = resync_y.unwrap_or(chat_scroll_out.state.offset.y);
                    let dist_from_bottom = (chat_scroll_out.content_size.y
                        - (effective_offset_y + chat_scroll_out.inner_rect.height()))
                        .max(0.0);
                    if dist_from_bottom > 180.0 {
                        let btn_size = 36.0;
                        let btn_pos = Pos2::new(
                            chat_scroll_out.inner_rect.right() - btn_size - 22.0,
                            chat_scroll_out.inner_rect.bottom() - btn_size - 16.0,
                        );
                        egui::Area::new(Id::new(("auto_scroll_btn", &thread_id)))
                            .order(egui::Order::Middle)
                            .fixed_pos(btn_pos)
                            .show(ctx, |ui| {
                                egui::Frame::none()
                                    .fill(pal.bg_elevated)
                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                    .rounding(Rounding::same(btn_size / 2.0))
                                    .shadow(egui::epaint::Shadow {
                                        offset: Vec2::new(0.0, 2.0),
                                        blur: 8.0,
                                        spread: 0.0,
                                        color: Color32::from_black_alpha(if pal.is_dark { 80 } else { 35 }),
                                    })
                                    .show(ui, |ui| {
                                        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(btn_size), Sense::click());
                                        if resp.hovered() {
                                            ui.painter().circle_filled(rect.center(), btn_size / 2.0, pal.bg_hover);
                                        }
                                        draw_lucide_icon(
                                            ui.painter(),
                                            rect.center(),
                                            lucide::CHEVRON_DOWN,
                                            16.0,
                                            if resp.hovered() { pal.primary_hover } else { pal.text_primary },
                                        );
                                        if resp
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .on_hover_text(tr(
                                                en,
                                                "Cuộn xuống tin nhắn mới nhất",
                                                "Scroll to latest message",
                                            ))
                                            .clicked()
                                        {
                                            self.force_scroll_to_bottom = true;
                                            let mut next_state = egui::scroll_area::State::default();
                                            next_state.offset = Vec2::new(
                                                chat_scroll_out.state.offset.x,
                                                max_scroll_offset,
                                            );
                                            next_state.store(ctx, chat_scroll_out.id);
                                            ui.ctx().request_repaint();
                                        }
                                    });
                            });
                    }
                    if jump_scrolled {
                        if let Some(jump) = &mut self.quote_jump {
                            jump.scroll_pending = false;
                        }
                    }
                    if widen_window {
                        self.chat_render_window.1 += CHAT_RENDER_STEP;
                    }
                    if (!poll_fetches.is_empty() || !poll_actions.is_empty())
                        && self.polls.len() >= MAX_POLLS_CACHE
                    {
                        let keep_poll = poll_actions
                            .first()
                            .map(|(id, _)| id.as_str())
                            .unwrap_or("");
                        prune_cache_map(&mut self.polls, keep_poll, MAX_POLLS_CACHE);
                    }
                    self.apply_poll_ui(poll_fetches, poll_actions);
                    if let Some(msg) = custom_toast {
                        self.show_toast(msg);
                    } else if load_older_clicked {
                        self.show_toast(tr(
                            en,
                            "Đang kiểm tra tin nhắn cũ từ máy chủ Zalo…",
                            "Checking older messages from Zalo…",
                        ));
                    }
                    if let Some((idx, action)) = pending_action {
                        // A tile inside an album row targets its own photo.
                        let (idx, action) = match action {
                            BubbleAction::AlbumMember { idx, action } => (idx, *action),
                            other => (idx, other),
                        };
                        let target = self
                            .threads
                            .get(self.selected_thread_index)
                            .and_then(|t| t.messages.get(idx))
                            .cloned();
                        if let Some(m) = target {
                            match action {
                                // Unwrapped above; albums never nest.
                                BubbleAction::AlbumMember { .. } => {}
                                BubbleAction::Reply => {
                                    if is_group && !m.is_outgoing {
                                        let sender_trimmed = m.sender.trim();
                                        let valid_sender = !sender_trimmed.is_empty()
                                            && sender_trimmed != "0"
                                            && sender_trimmed != "Tôi"
                                            && sender_trimmed != "Bạn"
                                            && !sender_trimmed.chars().all(|c| c.is_ascii_digit());
                                        let reply_name = if valid_sender {
                                            sender_trimmed.to_string()
                                        } else {
                                            let uid_opt = crate::chat::sidebar_sender_id(&m);
                                            uid_opt
                                                .and_then(|uid| {
                                                    self.group_members_map.get(&thread_id).and_then(|ms| {
                                                        ms.iter()
                                                            .find(|gm| gm.id == uid)
                                                            .map(|gm| gm.name.clone())
                                                    })
                                                })
                                                .unwrap_or_default()
                                        };
                                        if !reply_name.is_empty()
                                            && !self.input_message.contains(&format!("@{reply_name}"))
                                        {
                                            let rest = self.input_message.trim_start();
                                            self.input_message = if rest.is_empty() {
                                                format!("@{reply_name} ")
                                            } else {
                                                format!("@{reply_name} {rest}")
                                            };
                                        }
                                    }
                                    self.replying_to = Some(m);
                                    let _ = self.sync_active_composer_for_thread(&thread_id);
                                    self.composer_focus_pending = true;
                                }
                                BubbleAction::JumpToQuoted(reference) => {
                                    let index = self
                                        .threads
                                        .get(self.selected_thread_index)
                                        .and_then(|thread| {
                                            crate::message_navigation::unique_reference_index(&thread.messages, &reference)
                                        });
                                    if index.is_some() {
                                        self.filter_starred_only = false;
                                        self.in_chat_search_open = false;
                                        self.in_chat_search_query.clear();
                                        self.search_return_banner = None;
                                        self.trigger_quote_jump(&thread_id, reference, None, 3);
                                        ctx.request_repaint();
                                    } else {
                                        self.show_toast(tr(
                                            en,
                                            "Chưa có tin nhắn gốc đã tải với ID duy nhất. Hãy tải thêm lịch sử rồi thử lại.",
                                            "Original message not loaded with a unique ID. Load more history and try again.",
                                        ));
                                    }
                                }
                                BubbleAction::Forward => {
                                    self.forward_msg = Some(m);
                                    self.forward_filter.clear();
                                    self.forward_tab = 0;
                                    self.forward_category = None;
                                    self.forward_selected_ids.clear();
                                    self.forward_note.clear();
                                }
                                BubbleAction::ShowReactions => {
                                    self.reactions_dialog = Some((thread_id.clone(), m.id.clone()));
                                    self.reactions_tab = None;
                                }
                                BubbleAction::React(r) => {
                                    // The count is never edited locally: the server echoes our own
                                    // reaction back as a `chat.reaction` event, which is the only
                                    // thing that updates the ledger (deduplicated by event id).
                                    self.status_msg = if crate::chat::is_clear_reaction(r) {
                                        tr(en, "Đang bỏ thả cảm xúc…", "Removing reaction…").into()
                                    } else if en {
                                        format!("Sent reaction {r}")
                                    } else {
                                        format!("Đã gửi cảm xúc {r}")
                                    };
                                    if let Some(tx) = WORKER_TX.get() {
                                        let _ = tx.send(WorkerCmd::React {
                                            to_id: thread_id.clone(),
                                            is_group,
                                            msg: m,
                                            reaction: r.to_string(),
                                        });
                                    }
                                }
                                BubbleAction::TogglePin | BubbleAction::ToggleStar => {
                                    let mut pin_now = false;
                                    let mut topic_id = String::new();
                                    if let Some(real) = self
                                        .threads
                                        .get_mut(self.selected_thread_index)
                                        .and_then(|t| t.messages.get_mut(idx))
                                    {
                                        if action == BubbleAction::TogglePin {
                                            real.is_pinned = !real.is_pinned;
                                            pin_now = real.is_pinned;
                                            topic_id = real.board_topic_id.clone();
                                            self.status_msg = if real.is_pinned {
                                                tr(
                                                    en,
                                                    "Đang ghim tin nhắn lên bảng tin nhóm…",
                                                    "Pinning message to board…",
                                                )
                                                .into()
                                            } else {
                                                tr(
                                                    en,
                                                    "Đang bỏ ghim tin nhắn…",
                                                    "Unpinning message…",
                                                )
                                                .into()
                                            };
                                        } else {
                                            real.is_starred = !real.is_starred;
                                            let (tid2, mid2) = (thread_id.clone(), real.id.clone());
                                            let starred2 = real.is_starred;
                                            self.status_msg = if real.is_starred {
                                                tr(en, "Đã lưu tin nhắn", "Message saved").into()
                                            } else {
                                                tr(en, "Đã bỏ lưu tin nhắn", "Message unsaved")
                                                    .into()
                                            };
                                            // Đồng bộ 2 chiều star = saved (WaveA2).
                                            let now = std::time::SystemTime::now()
                                                .duration_since(std::time::UNIX_EPOCH)
                                                .map(|d| d.as_secs() as i64)
                                                .unwrap_or(0);
                                            let mutation = if starred2 {
                                                crate::gui::SavedItemsMutation::Save {
                                                    msg_id: mid2,
                                                    thread_id: tid2,
                                                    created_at: now,
                                                }
                                            } else {
                                                crate::gui::SavedItemsMutation::Unsave {
                                                    msg_id: mid2,
                                                }
                                            };
                                            self.request_saved_items_sync(false, mutation);
                                        }
                                    }
                                    // Remote pin goes through the group-board API; the local flag is
                                    // optimistic and rolled back by `GuiEvent::MessagePinResult`.
                                    if action == BubbleAction::TogglePin {
                                        if let Some(tx) = WORKER_TX.get() {
                                            let _ = tx.send(WorkerCmd::PinMessage {
                                                thread_id: thread_id.clone(),
                                                is_group,
                                                msg: m,
                                                pin: pin_now,
                                                topic_id,
                                            });
                                        }
                                    }
                                    self.persist_threads_async();
                                }
                                BubbleAction::EditMessage => {
                                    // Mở editor với text cũ; giữ draft trước đó trong `em.draft`.
                                    let now_ms = crate::login::unix_now() * 1000;
                                    if crate::chat::can_edit_message(&m, now_ms) {
                                        let saved_draft = self
                                            .editing_message
                                            .take()
                                            .map(|prev| prev.draft)
                                            .unwrap_or_else(|| std::mem::take(&mut self.input_message));
                                        self.input_message = m.text.clone();
                                        let em = EditingMessage {
                                            thread_id: thread_id.clone(),
                                            is_group,
                                            msg_id: m.id.clone(),
                                            msg_ts: m.ts,
                                            old_text: m.text.clone(),
                                            draft: saved_draft,
                                        };
                                        let key = self.compose_key_for(&thread_id);
                                        self.compose.set_edit_session(
                                            &key,
                                            Some((em.clone(), self.input_message.clone())),
                                        );
                                        self.editing_message = Some(em);
                                        self.composer_focus_pending = true;
                                    } else {
                                        self.show_toast(tr(
                                            en,
                                            "Chỉ sửa được tin text của bạn trong 15 phút",
                                            "You can only edit your own text messages within 15 minutes",
                                        ));
                                    }
                                }
                                BubbleAction::ShowEditHistory => {
                                    if let Some(wtx) = WORKER_TX.get() {
                                        let _ = wtx.send(WorkerCmd::LoadMessageEdits {
                                            uin: self.user_uin.clone(),
                                            msg_id: m.id.clone(),
                                        });
                                    }
                                    self.edit_history_open = Some((m.id.clone(), m.text.clone()));
                                }
                                BubbleAction::RemindMessage => {
                                    self.open_remind_picker(&thread_id, &m);
                                }
                                BubbleAction::ScheduleReminder => {
                                    let snippet = m.text.trim();
                                    let seed = if !snippet.is_empty() {
                                        format!("⏰ [{}] {snippet}", tr(en, "Nhắc hẹn", "Reminder"))
                                    } else {
                                        tr(
                                            en,
                                            "⏰ [Nhắc hẹn] Kiểm tra lại tin nhắn",
                                            "⏰ [Reminder] Check this message",
                                        )
                                        .into()
                                    };
                                    self.open_schedule_modal_for_current_thread(Some(seed.as_str()));
                                    self.show_toast(tr(
                                        en,
                                        "🕒 Chọn mốc thời gian để đặt nhắc hẹn",
                                        "🕒 Pick a time for the reminder",
                                    ));
                                }
                                BubbleAction::CallAgain { is_video } => {
                                    self.start_outgoing_call(
                                        thread_id.clone(),
                                        thread_name.clone(),
                                        is_video,
                                        is_group,
                                        if is_video {
                                            tr(en, "Đang kết nối cuộc gọi video…", "Connecting video call…").into()
                                        } else {
                                            tr(en, "Đang kết nối cuộc gọi thoại…", "Connecting voice call…").into()
                                        },
                                    );
                                }
                                BubbleAction::DeleteForMe => {
                                    if let Some(tx) = WORKER_TX.get() {
                                        let _ = tx.send(WorkerCmd::DeleteForMe {
                                            to_id: thread_id.clone(),
                                            is_group,
                                            msg: m,
                                        });
                                    }
                                }
                                BubbleAction::RecallForEveryone => {
                                    self.show_toast(tr(
                                        en,
                                        "Đang thu hồi tin nhắn…",
                                        "Recalling message…",
                                    ));
                                    if let Some(tx) = WORKER_TX.get() {
                                        let _ = tx.send(WorkerCmd::RecallMessage {
                                            to_id: thread_id.clone(),
                                            is_group,
                                            msg: m,
                                        });
                                    }
                                }
                                BubbleAction::OpenImagePopup {
                                    tex_key,
                                    full_url,
                                    title,
                                    sender,
                                    time,
                                } => {
                                    let hd_tex_key = self.request_hd_texture(&full_url);
                                    self.image_viewer = Some(ImageViewerModal {
                                        tex_key,
                                        hd_tex_key,
                                        sr_tex_key: None,
                                        full_url,
                                        title,
                                        sender,
                                        time,
                                        zoom: 1.0,
                                        pan: Vec2::ZERO,
                                        gallery: Vec::new(),
                                        gallery_index: 0,
                                    });
                                }
                                BubbleAction::OpenVideoPlayer {
                                    url,
                                    title,
                                    sender,
                                    time,
                                    thumb_key,
                                } => {
                                    let hash = crate::crypto::md5_hex(&url);
                                    let temp_path = crate::storage_manager::ensure_media_category_dir(
                                        &self.user_uin,
                                        crate::storage_manager::MediaCategory::Videos,
                                    )
                                    .join(format!("zlite_video_{hash}.mp4"));
                                    let is_cached =
                                        crate::gui::messages::cached_file_is_nonempty(&temp_path);
                                    let cached_path = if is_cached { Some(temp_path.clone()) } else { None };
                                    let can_download = !is_cached && crate::chat::is_safe_external_url(&url);

                                    self.video_player = Some(VideoPlayerModal {
                                        url: url.clone(),
                                        title,
                                        sender,
                                        time,
                                        thumb_key,
                                        is_downloaded: is_cached,
                                        is_downloading: can_download,
                                        play_on_download: can_download,
                                        cached_path,
                                    });

                                    if is_cached {
                                        if let Err(e) = open_local_media_file(&temp_path) {
                                            self.show_toast(format!("⚠️ {e}"));
                                        } else {
                                            self.show_toast(tr(
                                                en,
                                                "🎬 Đang phát video bằng Windows Media Player…",
                                                "🎬 Opening video in default player…",
                                            ));
                                        }
                                    } else if can_download {
                                        self.show_toast(tr(
                                            en,
                                            "⏳ Đang tải video để phát…",
                                            "⏳ Downloading video for playback…",
                                        ));
                                        if let Some(tx) = WORKER_TX.get() {
                                            let _ = tx.send(WorkerCmd::DownloadVideoForPlayback {
                                                url,
                                                target_path: temp_path,
                                            });
                                        } else if let Some(ref mut v) = self.video_player {
                                            v.is_downloading = false;
                                            v.play_on_download = false;
                                        }
                                    } else if !url.is_empty() {
                                        self.show_toast(tr(
                                            en,
                                            "⚠️ URL video không hợp lệ hoặc không an toàn",
                                            "⚠️ Invalid or unsafe video URL",
                                        ));
                                    }
                                }
                                BubbleAction::OpenFile {
                                    msg_id,
                                    url,
                                    file_name,
                                    local_path,
                                } => {
                                    if let Some(lp) = local_path
                                        .filter(|p| std::path::Path::new(p).is_file())
                                    {
                                        if let Err(e) = super::messages::open_local_media_file(
                                            std::path::Path::new(&lp),
                                        ) {
                                            self.show_toast(format!(
                                                "⚠️ {e} — {}",
                                                tr(
                                                    en,
                                                    "Đã mở thư mục chứa tệp",
                                                    "Opened containing folder",
                                                )
                                            ));
                                            super::reveal_in_file_manager(&lp);
                                        }
                                    } else if !url.is_empty() {
                                        self.show_toast(if en {
                                            format!("⏳ Downloading and opening \"{file_name}\"…")
                                        } else {
                                            format!("⏳ Đang tải và mở \"{file_name}\"…")
                                        });
                                        if let Some(tx) = WORKER_TX.get() {
                                            let _ = tx.send(WorkerCmd::DownloadFile {
                                                msg_id,
                                                url,
                                                file_name,
                                                download_dir: self.settings.download_dir.clone(),
                                                local_path: None,
                                                open_after: true,
                                            });
                                        }
                                    }
                                }
                                BubbleAction::DownloadFile {
                                    msg_id,
                                    url,
                                    file_name,
                                    local_path,
                                } => {
                                    self.show_toast(if en {
                                        format!("⏳ Saving file \"{file_name}\"…")
                                    } else {
                                        format!("⏳ Đang lưu tập tin \"{file_name}\"…")
                                    });
                                    if let Some(tx) = WORKER_TX.get() {
                                        let _ = tx.send(WorkerCmd::DownloadFile {
                                            msg_id,
                                            url,
                                            file_name,
                                            download_dir: self.settings.download_dir.clone(),
                                            local_path,
                                            open_after: false,
                                        });
                                    }
                                }
                                BubbleAction::RevealLocalFile { path } => {
                                    super::reveal_in_file_manager(&path);
                                }
                                BubbleAction::ShowToast(text) => {
                                    self.show_toast(text);
                                }
                                BubbleAction::SaveMedia { url, file_name } => {
                                    self.save_media(url, file_name);
                                }
                                BubbleAction::RetryMediaFetch { key, url } => {
                                    self.failed_stickers.remove(&key);
                                    self.loading_stickers.remove(&key);
                                    crate::gui::queue_sticker_fetch(
                                        &self.sticker_textures,
                                        &mut self.loading_stickers,
                                        &self.failed_stickers,
                                        key,
                                        url,
                                    );
                                    ctx.request_repaint();
                                }
                                BubbleAction::OpenMentionProfile { name } => {
                                    let sheet = self.resolve_mention_profile(
                                        &thread_id,
                                        is_group,
                                        &m,
                                        &name,
                                    );
                                    self.mention_profile_sheet = Some(sheet);
                                }
                                BubbleAction::FetchDocPreview {
                                    url,
                                    file_name,
                                    msg_id,
                                    local_path,
                                } => {
                                    /* Chặn gửi trùng khi user bấm liên tục. */
                                    if self.doc_preview_loading.insert(msg_id.clone()) {
                                        self.doc_preview_errors.remove(&msg_id);
                                        self.show_toast(if en {
                                            format!("⏳ Extracting preview for \"{file_name}\"…")
                                        } else {
                                            format!("⏳ Đang trích nội dung \"{file_name}\"…")
                                        });
                                        if let Some(tx) = WORKER_TX.get() {
                                            let _ = tx.send(WorkerCmd::FetchDocPreview {
                                                msg_id,
                                                url,
                                                file_name,
                                                local_path,
                                            });
                                        } else {
                                            self.doc_preview_loading.remove(&m.id);
                                        }
                                    }
                                }
                                BubbleAction::OpenDocViewer { msg_id, file_name } => {
                                    if let Some(text) = self.doc_previews.get(&msg_id).cloned() {
                                        self.doc_viewer =
                                            Some((msg_id, file_name, text));
                                    }
                                }
                                BubbleAction::PlayVoice { url, file_name, msg_id } => {
                                    self.show_toast(if en {
                                        format!("⏳ Loading voice message \"{file_name}\"…")
                                    } else {
                                        format!("⏳ Đang tải thoại \"{file_name}\"…")
                                    });
                                    if let Some(tx) = WORKER_TX.get() {
                                        let _ = tx.send(WorkerCmd::PlayVoiceAttachment {
                                            url,
                                            file_name,
                                            msg_id,
                                        });
                                    }
                                }
                                BubbleAction::HydrateThreadHistory => {
                                    self.show_toast(tr(
                                        en,
                                        "⏳ Đang tải dữ liệu ảnh/tệp từ máy chủ Zalo…",
                                        "⏳ Loading media details from Zalo…",
                                    ));
                                    if let Some(tx) = WORKER_TX.get() {
                                        let have = self
                                            .threads
                                            .get(self.selected_thread_index)
                                            .map_or(0, |t| t.messages.len());
                                        let _ = tx.send(WorkerCmd::HydrateMediaStubs {
                                            thread_id: thread_id.clone(),
                                            is_group,
                                            target_msg_id: Some(m.id.clone()),
                                            have,
                                            user_initiated: true,
                                        });
                                    }
                                }
                                BubbleAction::Translate => {
                                    // Đã dịch rồi → ẩn bản dịch.
                                    if m.translation.is_some() {
                                        if let Some(t) = self
                                            .threads
                                            .get_mut(self.selected_thread_index)
                                        {
                                            if let Some(mm) = t.messages.get_mut(idx) {
                                                mm.translation = None;
                                            }
                                        }
                                    }
                                }
                                BubbleAction::TranslateFrom(source) => {
                                    let key = crate::chat::translate_request_key(&thread_id, &m.id);
                                    // Guard: đang pending → không gửi trùng.
                                    if self.translate_pending.contains(&key) {
                                        self.show_toast(tr(
                                            en,
                                            "⏳ Đang dịch tin này…",
                                            "⏳ Already translating this message…",
                                        ));
                                    } else {
                                        let generation = self
                                            .translate_generation
                                            .get(&key)
                                            .copied()
                                            .unwrap_or(0)
                                            .wrapping_add(1);
                                        self.translate_generation.insert(key.clone(), generation);
                                        self.translate_pending.insert(key);
                                        self.show_toast(tr(
                                            en,
                                            "🌐 Đang dịch…",
                                            "🌐 Translating…",
                                        ));
                                        if let Some(tx) = WORKER_TX.get() {
                                            let _ = tx.send(WorkerCmd::TranslateMessage {
                                                thread_id: thread_id.clone(),
                                                msg_id: m.id.clone(),
                                                text: m.text.clone(),
                                                target_lang: self
                                                    .settings
                                                    .translate_target
                                                    .clone(),
                                                source_lang: source.to_string(),
                                                generation,
                                            });
                                        }
                                    }
                                }
                                BubbleAction::RetryFailed => {
                                    self.retry_failed_compose_item(
                                        &thread_id,
                                        is_group,
                                        &m.client_message_id,
                                    );
                                }
                                BubbleAction::EditFailed => {
                                    self.edit_failed_compose_item(
                                        &thread_id,
                                        is_group,
                                        &m.client_message_id,
                                    );
                                }
                                BubbleAction::DiscardFailed => {
                                    self.discard_failed_compose_item(
                                        &thread_id,
                                        &m.client_message_id,
                                    );
                                }
                            }
                        }
                    }

                    let bottom_area_start_y = ui.cursor().top();
                    if posting_restricted {
                        egui::Frame::none()
                            .fill(pal.bg_sidebar)
                            .inner_margin(Margin::symmetric(14.0, 18.0))
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .show(ui, |ui| {
                                ui.vertical_centered(|ui| {
                                    let notice = tr(
                                        en,
                                        "Chỉ trưởng/phó nhóm được gửi tin nhắn vào nhóm",
                                        "Only group owners and admins can send messages to this group",
                                    );
                                    ui.label(RichText::new(notice).color(pal.text_secondary).size(14.0));
                                });
                            });
                    } else {
                    // 3. Optional Sticker Picker Drawer (animated height coordination)
                    if sticker_picker_t > 0.01 {
                        self.render_sticker_picker(ui, &thread_id, is_group, pal);
                    }

                    // 3b. Reply banner (quoted message preview above the composer)
                    if self.replying_to.is_some() {
                        let mut cancel = false;
                        let reply_banner = self.replying_to.as_ref().map(|q| {
                            let who = if q.is_outgoing {
                                tr(en, "chính bạn", "yourself").to_string()
                            } else if !q.sender.is_empty() && q.sender != "0" {
                                q.sender.clone()
                            } else {
                                thread_name.clone()
                            };
                            let preview = crate::chat::quote_preview_text(q);
                            let preview = if preview.trim().is_empty() {
                                truncate_chars(&q.text, 100).into_owned()
                            } else {
                                truncate_chars(&preview, 100).into_owned()
                            };
                            let thumb_fetch = if let Some(u) =
                                crate::gui::messages::photo_effective_url(q, &self.failed_stickers)
                            {
                                Some((crate::gui::thumb_cache_key(u), u.to_string()))
                            } else if let Some((sid, cid)) =
                                crate::gui::messages::is_sticker_message(q)
                            {
                                q.sticker_image_url()
                                    .map(|u| (format!("stk_{cid}_{sid}"), u))
                            } else {
                                None
                            };
                            let is_sticker = q.sticker_id.is_some()
                                || q.kind == crate::message_model::MessageKind::Sticker;
                            let is_media = thumb_fetch.is_some()
                                || is_sticker
                                || crate::gui::messages::is_zalo_photo_message(q);
                            (who, preview, thumb_fetch, is_media, is_sticker)
                        });
                        if let Some((who, preview, thumb_fetch, is_media, is_sticker)) =
                            reply_banner
                        {
                            if let Some((ref tkey, ref turl)) = thumb_fetch {
                                crate::gui::queue_sticker_fetch(
                                    &self.sticker_textures,
                                    &mut self.loading_stickers,
                                    &self.failed_stickers,
                                    tkey.clone(),
                                    turl.clone(),
                                );
                            }
                            egui::Frame::none()
                                .fill(pal.bg_elevated)
                                .inner_margin(Margin::symmetric(14.0, 6.0))
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        if is_media {
                                            let thumb_tex = thumb_fetch.as_ref().and_then(|(k, _)| {
                                                self.sticker_textures.get(k).filter(|tex| {
                                                    let [tw, th] = tex.size();
                                                    tw > 2 && th > 2
                                                })
                                            });
                                            if let Some(tex) = thumb_tex {
                                                ui.add(
                                                    egui::Image::new(tex)
                                                        .fit_to_exact_size(Vec2::splat(34.0))
                                                        .maintain_aspect_ratio(false)
                                                        .rounding(Rounding::same(5.0)),
                                                );
                                            } else {
                                                let (br, _) = ui.allocate_exact_size(
                                                    Vec2::splat(34.0),
                                                    Sense::hover(),
                                                );
                                                ui.painter().rect_filled(
                                                    br,
                                                    Rounding::same(5.0),
                                                    pal.bg_hover,
                                                );
                                                ui.painter().rect_stroke(
                                                    br,
                                                    Rounding::same(5.0),
                                                    Stroke::new(1.0_f32, pal.border),
                                                );
                                                draw_lucide_icon(
                                                    ui.painter(),
                                                    br.center(),
                                                    if is_sticker {
                                                        lucide::SMILE
                                                    } else {
                                                        lucide::IMAGE
                                                    },
                                                    15.0,
                                                    pal.text_secondary,
                                                );
                                            }
                                            ui.add_space(4.0);
                                        }
                                        ui.vertical(|ui| {
                                            ui.label(
                                                RichText::new(if en {
                                                    format!("Replying to {who}")
                                                } else {
                                                    format!("Đang trả lời {who}")
                                                })
                                                    .size(12.0)
                                                    .color(pal.primary)
                                                    .strong(),
                                            );
                                            ui.label(
                                                RichText::new(preview)
                                                    .size(12.0)
                                                    .color(pal.text_muted),
                                            );
                                        });
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if crate::gui::theme::a11y_compact_button(
                                                    ui,
                                                    lucide::X,
                                                    tr(en, "Hủy trả lời", "Cancel reply"),
                                                    crate::gui::theme::MIN_HIT_TARGET,
                                                )
                                                .on_hover_text(tr(
                                                    en,
                                                    "Hủy trả lời",
                                                    "Cancel reply",
                                                ))
                                                .clicked()
                                                {
                                                    cancel = true;
                                                }
                                            },
                                        );
                                    });
                                });
                        }
                        if cancel {
                            self.replying_to = None;
                            let _ = self.sync_active_composer_for_thread(&thread_id);
                        }
                    }
                    if self.editing_message.is_some() {
                        let mut cancel_edit = false;
                        if let Some(em) = &self.editing_message {
                            let old_preview: String =
                                truncate_chars(&em.old_text, 100).into_owned();
                            egui::Frame::none()
                                .fill(pal.bg_elevated)
                                .inner_margin(Margin::symmetric(14.0, 6.0))
                                .stroke(Stroke::new(1.0_f32, pal.primary))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.vertical(|ui| {
                                            ui.horizontal(|ui| {
                                                let (pen_r, _) = ui.allocate_exact_size(
                                                    Vec2::new(12.0, 12.0),
                                                    Sense::hover(),
                                                );
                                                draw_icon_pencil(
                                                    ui.painter(),
                                                    pen_r.center(),
                                                    11.5,
                                                    pal.primary,
                                                );
                                                ui.label(
                                                    RichText::new(tr(
                                                        en,
                                                        "Đang sửa tin nhắn (Enter để lưu — bên kia sẽ thấy thu hồi + tin mới)",
                                                        "Editing message (Enter to save — recipient sees recall + new message)",
                                                    ))
                                                    .size(12.0)
                                                    .color(pal.primary)
                                                    .strong(),
                                                );
                                            });
                                            ui.label(
                                                RichText::new(old_preview)
                                                    .size(12.0)
                                                    .color(pal.text_muted),
                                            );
                                        });
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if crate::gui::theme::a11y_compact_button(
                                                    ui,
                                                    lucide::X,
                                                    tr(en, "Hủy sửa", "Cancel edit"),
                                                    crate::gui::theme::MIN_HIT_TARGET,
                                                )
                                                .on_hover_text(tr(en, "Hủy sửa", "Cancel edit"))
                                                .clicked()
                                                {
                                                    cancel_edit = true;
                                                }
                                            },
                                        );
                                    });
                                });
                        }
                        if cancel_edit || (mention_candidates.is_empty() && ui.input(|i| i.key_pressed(Key::Escape))) {
                            if let Some(em) = self.editing_message.take() {
                                self.input_message = em.draft;
                                let _ = self.sync_active_composer_for_thread(&thread_id);
                                self.composer_focus_pending = true;
                            }
                        }
                    }
                    if self.voice_recorder.is_some() {
                        let mut voice_cancel = false;
                        let mut voice_send = false;
                        let (elapsed_s, dest_label) = match self.voice_recorder.as_ref() {
                            Some((dest, rec)) => {
                                let label = if dest.thread_id != thread_id
                                    || dest.account_uin != self.user_uin
                                {
                                    Some(dest.thread_name.clone())
                                } else {
                                    None
                                };
                                (rec.elapsed().as_secs(), label)
                            }
                            None => (0, None),
                        };
                        let level = crate::media::mic_level_permille();
                        egui::Frame::none()
                            .fill(pal.danger.linear_multiply(0.1))
                            .inner_margin(Margin::symmetric(14.0, 6.0))
                            .rounding(Rounding::same(8.0))
                            .stroke(Stroke::new(1.0_f32, pal.danger.linear_multiply(0.4)))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("🔴")
                                            .size(14.0),
                                    );
                                    let rec_title = if let Some(ref target_name) = dest_label {
                                        if en {
                                            format!(
                                                "Recording for {} {:02}:{:02}",
                                                truncate_chars(target_name, 22),
                                                elapsed_s / 60,
                                                elapsed_s % 60
                                            )
                                        } else {
                                            format!(
                                                "Đang thu tới {} {:02}:{:02}",
                                                truncate_chars(target_name, 22),
                                                elapsed_s / 60,
                                                elapsed_s % 60
                                            )
                                        }
                                    } else {
                                        format!(
                                            "{} {:02}:{:02}",
                                            tr(en, "Đang thu", "Recording"),
                                            elapsed_s / 60,
                                            elapsed_s % 60
                                        )
                                    };
                                    ui.label(
                                        RichText::new(rec_title)
                                        .size(12.5)
                                        .color(pal.text_primary)
                                        .strong(),
                                    );
                                    let bars = (level / 125).min(8) as usize;
                                    let meter: String = (0..8)
                                        .map(|i| if i < bars { '▮' } else { '▯' })
                                        .collect();
                                    ui.label(
                                        RichText::new(meter)
                                            .size(12.0)
                                            .color(pal.danger),
                                    );
                                    ui.with_layout(
                                        Layout::right_to_left(Align::Center),
                                        |ui| {
                                            let send_lbl = if let Some(ref target_name) = dest_label {
                                                if en {
                                                    format!("Send to {}", truncate_chars(target_name, 16))
                                                } else {
                                                    format!("Gửi tới {}", truncate_chars(target_name, 16))
                                                }
                                            } else {
                                                tr(en, "Gửi thoại", "Send voice").to_string()
                                            };
                                            if ui
                                                .button(send_lbl)
                                                .on_hover_cursor(CursorIcon::PointingHand)
                                                .clicked()
                                            {
                                                voice_send = true;
                                            }
                                            if crate::gui::theme::a11y_compact_button(
                                                ui,
                                                lucide::X,
                                                tr(en, "Hủy ghi âm", "Cancel recording"),
                                                crate::gui::theme::MIN_HIT_TARGET,
                                            )
                                            .on_hover_text(tr(
                                                en,
                                                "Hủy ghi âm",
                                                "Cancel recording",
                                            ))
                                            .clicked()
                                            {
                                                voice_cancel = true;
                                            }
                                        },
                                    );
                                });
                            });
                        if voice_cancel {
                            if let Some((_, rec)) = self.voice_recorder.take() {
                                rec.cancel();
                            }
                            self.show_toast(tr(en, "Đã hủy ghi âm", "Recording cancelled"));
                        }
                        if voice_send {
                            self.finish_voice_recording();
                        }
                        ui.ctx().request_repaint_after(
                            std::time::Duration::from_millis(200),
                        );
                    }
                    // 3b-2. Live Typing Indicator Banner
                    if self.settings.show_typing_indicator {
                        if let Some((typing_who, until)) = self.typing_map.get(&thread_id) {
                            if *until > std::time::Instant::now() {
                                egui::Frame::none()
                                    .fill(pal.bg_elevated)
                                    .inner_margin(Margin::symmetric(14.0, 5.0))
                                    .rounding(Rounding::same(8.0))
                                    .stroke(Stroke::new(1.0_f32, pal.primary.linear_multiply(0.4)))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(if en {
                                                    format!("✍  {typing_who} is typing…")
                                                } else {
                                                    format!("✍  {typing_who} đang soạn thảo…")
                                                })
                                                    .size(12.5)
                                                    .italics()
                                                    .color(pal.primary),
                                            );
                                        });
                                    });
                                ui.add_space(3.0);
                                ctx.request_repaint_after(std::time::Duration::from_millis(500));
                            }
                        }
                    }
                    // 3c. Pending attachment strip (`Ctrl+V` / `Shift+Insert`, drag-and-drop, pickers)
                    if is_clipboard_paste_triggered(ctx) && self.paste_clipboard_attachments(ctx) {
                        // Swallow the text Paste event so the composer does not also receive a file path.
                        ctx.input_mut(|i| {
                            i.events.retain(|e| !matches!(e, egui::Event::Paste(_)));
                        });
                    }
                    if !self.active_attachments().is_empty() && ui.input(|i| i.key_pressed(Key::Escape)) {
                        self.attachments_for_thread_mut(&thread_id).clear();
                    }
                    if !self.active_attachments().is_empty() {
                        let mut remove_idx: Option<usize> = None;
                        let mut clear_all = false;
                        egui::Frame::none()
                            .fill(pal.bg_elevated)
                            .inner_margin(Margin::symmetric(14.0, 6.0))
                            .stroke(Stroke::new(1.0_f32, pal.primary.linear_multiply(0.55)))
                            .show(ui, |ui| {
                                let (has_queued_image, att_len) = {
                                    let att_slice = self.active_attachments();
                                    (super::attachments::queue_has_image(att_slice), att_slice.len())
                                };
                                ui.horizontal(|ui| {
                                    let att_hdr = if en {
                                        format!(
                                            "{} {} / {} attachments — type a caption and press Enter to send",
                                            lucide::PAPERCLIP,
                                            att_len,
                                            super::attachments::MAX_PENDING_ATTACHMENTS
                                        )
                                    } else {
                                        format!(
                                            "{} {} / {} tệp đính kèm — nhập chú thích rồi nhấn Enter để gửi",
                                            lucide::PAPERCLIP,
                                            att_len,
                                            super::attachments::MAX_PENDING_ATTACHMENTS
                                        )
                                    };
                                    ui.label(
                                        RichText::new(att_hdr)
                                            .size(12.0)
                                            .color(pal.primary)
                                            .strong(),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if crate::gui::theme::a11y_compact_button(
                                            ui,
                                            format!(
                                                "{} {}",
                                                lucide::X,
                                                crate::gui::theme::tr(
                                                    en,
                                                    "Hủy tất cả",
                                                    "Clear all"
                                                )
                                            ),
                                            crate::gui::theme::tr(
                                                en,
                                                "Bỏ toàn bộ tệp đang chờ",
                                                "Remove all pending files",
                                            ),
                                            crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                        )
                                        .on_hover_text(crate::gui::theme::tr(
                                            en,
                                            "Bỏ toàn bộ tệp đang chờ (Esc)",
                                            "Remove all pending files (Esc)",
                                        ))
                                        .clicked()
                                        {
                                            clear_all = true;
                                        }
                                        if has_queued_image
                                            && render_hd_toggle_pill(
                                                ui,
                                                pal,
                                                self.settings.send_hd_images,
                                                en,
                                                22.0,
                                            )
                                        {
                                            self.settings.send_hd_images =
                                                !self.settings.send_hd_images;
                                            self.settings.save();
                                            let msg = if self.settings.send_hd_images {
                                                crate::gui::theme::tr(
                                                    en,
                                                    "Đã bật gửi ảnh HD (chất lượng gốc)",
                                                    "HD photo enabled (original quality)",
                                                )
                                            } else {
                                                crate::gui::theme::tr(
                                                    en,
                                                    "Đã tắt gửi ảnh HD (chế độ thường)",
                                                    "HD photo disabled (standard quality)",
                                                )
                                            };
                                            self.show_toast(msg);
                                        }
                                    });
                                });
                                ui.add_space(4.0);
                                egui::ScrollArea::horizontal()
                                    .id_salt("pending_attachments_strip")
                                    .max_height(56.0)
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            for (idx, att) in self.active_attachments().iter().enumerate() {
                                                let (tile, tile_resp) = ui.allocate_exact_size(
                                                    Vec2::new(52.0, 52.0),
                                                    Sense::click(),
                                                );
                                                let fname = att
                                                    .path
                                                    .file_name()
                                                    .map(|n| n.to_string_lossy().into_owned())
                                                    .unwrap_or_default();
                                                match &att.thumb {
                                                    Some(tex) => {
                                                        egui::Image::new(tex)
                                                            .fit_to_exact_size(tile.size())
                                                            .rounding(Rounding::same(6.0))
                                                            .paint_at(ui, tile);
                                                    }
                                                    None => {
                                                        let is_vid = super::attachments::is_video_path(&att.path);
                                                        let tile_bg = if is_vid {
                                                            if pal.is_dark {
                                                                Color32::from_rgb(30, 58, 95)
                                                            } else {
                                                                Color32::from_rgb(232, 241, 255)
                                                            }
                                                        } else {
                                                            pal.bg_hover
                                                        };
                                                        let icon_glyph = if is_vid {
                                                            lucide::FILM
                                                        } else {
                                                            lucide::FILE_TEXT
                                                        };
                                                        let icon_col = if is_vid {
                                                            pal.primary
                                                        } else {
                                                            pal.text_secondary
                                                        };
                                                        ui.painter().rect_filled(tile, Rounding::same(6.0), tile_bg);
                                                        draw_lucide_icon(
                                                            ui.painter(),
                                                            tile.center() - Vec2::new(0.0, 7.0),
                                                            icon_glyph,
                                                            18.0,
                                                            icon_col,
                                                        );
                                                        let lbl = if is_vid {
                                                            "VIDEO".to_string()
                                                        } else {
                                                            att.path
                                                                .extension()
                                                                .map(|e| e.to_string_lossy().to_uppercase())
                                                                .unwrap_or_default()
                                                        };
                                                        ui.painter().text(
                                                            tile.center() + Vec2::new(0.0, 13.0),
                                                            egui::Align2::CENTER_CENTER,
                                                            truncate_chars(&lbl, 5),
                                                            egui::FontId::proportional(10.0),
                                                            icon_col,
                                                        );
                                                    }
                                                }
                                                if self.settings.send_hd_images
                                                    && super::attachments::is_image_path(&att.path)
                                                {
                                                    let hd_tag = Rect::from_min_size(
                                                        Pos2::new(
                                                            tile.right() - 21.0,
                                                            tile.bottom() - 14.0,
                                                        ),
                                                        Vec2::new(19.0, 12.0),
                                                    );
                                                    ui.painter().rect_filled(
                                                        hd_tag,
                                                        Rounding::same(6.0),
                                                        pal.primary,
                                                    );
                                                    ui.painter().text(
                                                        hd_tag.center(),
                                                        egui::Align2::CENTER_CENTER,
                                                        "HD",
                                                        FontId::proportional(7.5),
                                                        pal.primary_fg,
                                                    );
                                                }
                                                if tile_resp.hovered() {
                                                    let badge = tile.right_top() + Vec2::new(-8.0, 8.0);
                                                    ui.painter().circle_filled(badge, 7.0, pal.bg_sidebar);
                                                    draw_lucide_icon(ui.painter(), badge, lucide::X, 10.0, pal.text_primary);
                                                }
                                                let hover_text = match att.dims {
                                                    Some((w, h)) if en => format!("{fname} · {w}×{h} px — click to remove"),
                                                    Some((w, h)) => format!("{fname} · {w}×{h} px — bấm để bỏ"),
                                                    None if super::attachments::is_video_path(&att.path) && en => {
                                                        format!("{fname} (Send as Video) — click to remove")
                                                    }
                                                    None if super::attachments::is_video_path(&att.path) => {
                                                        format!("{fname} (Gửi dạng Video) — bấm để bỏ")
                                                    }
                                                    None if en => format!("{fname} — click to remove"),
                                                    None => format!("{fname} — bấm để bỏ"),
                                                };
                                                if tile_resp
                                                    .on_hover_cursor(CursorIcon::PointingHand)
                                                    .on_hover_text(hover_text)
                                                    .clicked()
                                                {
                                                    remove_idx = Some(idx);
                                                }
                                            }
                                        });
                                    });
                            });
                        if clear_all {
                            self.attachments_for_thread_mut(&thread_id).clear();
                        } else if let Some(idx) = remove_idx {
                            let q = self.attachments_for_thread_mut(&thread_id);
                            if idx < q.len() {
                                q.remove(idx);
                            }
                        }
                    }

                    let thread_sched: Vec<crate::scheduler::ScheduledMessage> = self
                        .scheduled_items
                        .iter()
                        .filter(|s| s.thread_id == thread_id)
                        .cloned()
                        .collect();
                    if let Some(next_sched) = thread_sched.first() {
                        let mut open_sched_mgr = false;
                        let mut cancel_sched_id: Option<i64> = None;
                        egui::Frame::none()
                            .fill(pal.bg_elevated)
                            .inner_margin(Margin::symmetric(14.0, 5.0))
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(if en {
                                            format!(
                                                "🕒 Scheduled ({}) · Next at {}: \"{}\"",
                                                thread_sched.len(),
                                                crate::scheduler::format_schedule_time(
                                                    next_sched.deliver_at
                                                ),
                                                truncate_chars(&next_sched.text, 36)
                                            )
                                        } else {
                                            format!(
                                                "🕒 Hẹn giờ gửi ({}) · Tiếp theo lúc {}: \"{}\"",
                                                thread_sched.len(),
                                                crate::scheduler::format_schedule_time(
                                                    next_sched.deliver_at
                                                ),
                                                truncate_chars(&next_sched.text, 36)
                                            )
                                        })
                                        .size(11.6)
                                        .color(pal.primary_hover)
                                        .strong(),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if crate::gui::theme::a11y_compact_button(
                                            ui,
                                            tr(en, "Hủy", "Cancel"),
                                            tr(en, "Hủy tin nhắn hẹn giờ", "Cancel scheduled message"),
                                            crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                        )
                                        .clicked()
                                        {
                                            cancel_sched_id = Some(next_sched.id);
                                        }
                                        if crate::gui::theme::a11y_compact_button(
                                            ui,
                                            tr(en, "Quản lý", "Manage"),
                                            tr(en, "Quản lý tin nhắn hẹn giờ", "Manage scheduled messages"),
                                            crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                        )
                                        .clicked()
                                        {
                                            open_sched_mgr = true;
                                        }
                                    });
                                });
                            });
                        if let Some(cid) = cancel_sched_id {
                            self.request_scheduled_items_sync(
                                false,
                                crate::gui::ScheduledMutation::Cancel {
                                    id: cid,
                                    send_now: None,
                                },
                            );
                        }
                        if open_sched_mgr {
                            self.open_schedule_modal_for_current_thread(None);
                        }
                    }

                    // 4. Bottom Message Composer Bar — Zalo PC 2-row style (Toolbar strip + Full-width Input & Send)
                    let comp_col_pad =
                        crate::gui::layout::reading_column_side_padding(ui.available_width());
                    let comp_outer_w =
                        crate::gui::layout::reading_column_width(ui.available_width());
                    let composer_frame = egui::Frame::none()
                        .fill(pal.bg_sidebar)
                        .outer_margin(Margin::symmetric(comp_col_pad, 0.0))
                        .inner_margin(Margin::symmetric(14.0, 10.0))
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .show(ui, |ui| {
                            let comp_inner_w = (comp_outer_w - 28.0).max(140.0);
                            ui.set_width(comp_inner_w);
                            ui.set_max_width(comp_inner_w);

                            let screen = ui.ctx().screen_rect();
                            let drop_split_y = (screen.bottom() - 135.0).max(screen.top() + 120.0);
                            let (has_hovered_files, hovered_has_video, drag_ptr, dropped) =
                                ui.ctx().input(|i| {
                                    let hov = !i.raw.hovered_files.is_empty();
                                    let has_vid = i.raw.hovered_files.iter().any(|hf| {
                                        hf.path
                                            .as_deref()
                                            .is_some_and(super::attachments::is_video_path)
                                    });
                                    let ptr = i.pointer.hover_pos().or(i.pointer.interact_pos());
                                    let drops: Vec<std::path::PathBuf> = i
                                        .raw
                                        .dropped_files
                                        .iter()
                                        .filter_map(|df| df.path.clone())
                                        .collect();
                                    (hov, has_vid, ptr, drops)
                                });

                            let live_drag_ptr: Option<Pos2> =
                                if has_hovered_files || !dropped.is_empty() {
                                    #[cfg(windows)]
                                    let win_pt =
                                        super::win32_frameless::get_cursor_pos().and_then(
                                            |(cx, cy)| {
                                                let ppp = ui.ctx().pixels_per_point().max(0.5);
                                                let inner =
                                                    ui.ctx().input(|i| i.viewport().inner_rect)?;
                                                Some(Pos2::new(
                                                    cx as f32 / ppp - inner.left(),
                                                    cy as f32 / ppp - inner.top(),
                                                ))
                                            },
                                        );
                                    #[cfg(not(windows))]
                                    let win_pt: Option<Pos2> = None;
                                    win_pt.or(drag_ptr)
                                } else {
                                    drag_ptr
                                };

                            if has_hovered_files {
                                ui.ctx().request_repaint();
                                let area_left = (screen.left() + 64.0).min(screen.right() - 120.0);
                                let area_top = screen.top() + 36.0;
                                let area_w = (screen.right() - area_left - 8.0).max(120.0);
                                let quick_h = (drop_split_y - area_top - 6.0).max(80.0);
                                let prev_h = (screen.bottom() - drop_split_y - 10.0).max(70.0);
                                let in_quick = live_drag_ptr.map_or(true, |p| p.y < drop_split_y);
                                let overlay_bg = if pal.is_dark {
                                    Color32::from_rgba_unmultiplied(24, 28, 35, 228)
                                } else {
                                    Color32::from_rgba_unmultiplied(244, 247, 252, 232)
                                };
                                let active_bg = if pal.is_dark {
                                    Color32::from_rgba_unmultiplied(30, 58, 95, 236)
                                } else {
                                    Color32::from_rgba_unmultiplied(228, 240, 255, 242)
                                };
                                egui::Area::new(Id::new("chat_drag_drop_overlay"))
                                    .order(egui::Order::Foreground)
                                    .fixed_pos(Pos2::new(area_left, area_top))
                                    .show(ui.ctx(), |ui| {
                                        ui.set_width(area_w);
                                        ui.spacing_mut().item_spacing = Vec2::new(0.0, 6.0);
                                        let quick_stroke = Stroke::new(
                                            1.5_f32,
                                            if in_quick { pal.primary } else { pal.border },
                                        );
                                        egui::Frame::none()
                                            .fill(if in_quick { active_bg } else { overlay_bg })
                                            .stroke(quick_stroke)
                                            .rounding(Rounding::same(10.0))
                                            .show(ui, |ui| {
                                                ui.set_min_size(Vec2::new(area_w, quick_h));
                                                ui.centered_and_justified(|ui| {
                                                    ui.vertical_centered(|ui| {
                                                        ui.add_space((quick_h * 0.38).max(16.0));
                                                        ui.label(
                                                            RichText::new(tr(
                                                                en,
                                                                "Gửi nhanh",
                                                                "Quick send",
                                                            ))
                                                                .size(16.0)
                                                                .color(pal.primary)
                                                                .strong(),
                                                        );
                                                        ui.add_space(4.0);
                                                        ui.label(
                                                            RichText::new(tr(
                                                                en,
                                                                "Thả Ảnh, Video hoặc File vào đây để gửi nhanh",
                                                                "Drop photos, videos, or files here to send right away",
                                                            ))
                                                            .size(13.0)
                                                            .color(pal.text_secondary),
                                                        );
                                                        if hovered_has_video {
                                                            ui.add_space(4.0);
                                                            ui.label(
                                                                RichText::new(tr(
                                                                    en,
                                                                    "Video sẽ được gửi dạng Video phát trực tiếp",
                                                                    "Videos will be sent as streamable videos",
                                                                ))
                                                                .size(12.0)
                                                                .color(pal.primary),
                                                            );
                                                        }
                                                    });
                                                });
                                            });
                                        let prev_stroke = Stroke::new(
                                            1.5_f32,
                                            if !in_quick { pal.primary } else { pal.border },
                                        );
                                        egui::Frame::none()
                                            .fill(if !in_quick { active_bg } else { overlay_bg })
                                            .stroke(prev_stroke)
                                            .rounding(Rounding::same(10.0))
                                            .show(ui, |ui| {
                                                ui.set_min_size(Vec2::new(area_w, prev_h));
                                                ui.centered_and_justified(|ui| {
                                                    ui.vertical_centered(|ui| {
                                                        ui.add_space((prev_h * 0.25).max(10.0));
                                                        ui.label(
                                                            RichText::new(tr(
                                                                en,
                                                                "Xem trước khi gửi",
                                                                "Preview before sending",
                                                            ))
                                                                .size(15.0)
                                                                .color(pal.text_primary)
                                                                .strong(),
                                                        );
                                                        ui.add_space(3.0);
                                                        ui.label(
                                                            RichText::new(tr(
                                                                en,
                                                                "Thả Ảnh, Video hoặc File vào đây để xem lại trước khi gửi",
                                                                "Drop photos, videos, or files here to review before sending",
                                                            ))
                                                            .size(12.5)
                                                            .color(pal.text_secondary),
                                                        );
                                                    });
                                                });
                                            });
                                    });
                            }

                            if !dropped.is_empty() {
                                let quick_send = live_drag_ptr.map_or(true, |p| p.y < drop_split_y);
                                if quick_send {
                                    let active_tid = self
                                        .threads
                                        .get(self.selected_thread_index)
                                        .map(|t| (t.id.clone(), t.is_group));
                                    if let (Some((tid, is_grp)), Some(tx)) =
                                        (active_tid, WORKER_TX.get())
                                    {
                                        let op_id = self.compose.alloc_op_id();
                                        let _ = tx.send(WorkerCmd::SendAttachments {
                                            account_uin: self.user_uin.clone(),
                                            to_id: tid,
                                            is_group: is_grp,
                                            paths: dropped,
                                            caption: String::new(),
                                            hd: self.settings.send_hd_images,
                                            mentions: Vec::new(),
                                            op_id,
                                            draft_revision: None,
                                        });
                                        self.show_toast(crate::gui::theme::tr(
                                            en,
                                            "Đang tải lên và gửi nhanh…",
                                            "Uploading and quick-sending…",
                                        ));
                                    }
                                } else if let Some(tx) = WORKER_TX.get() {
                                    let op_id = self.compose.begin_prep_op(&self.user_uin, &thread_id);
                                    let _ = tx.send(WorkerCmd::PrepareAttachments {
                                        paths: dropped,
                                        account_uin: self.user_uin.clone(),
                                        thread_id: thread_id.clone(),
                                        op_id,
                                    });
                                }
                            }

                            let is_ime_busy = self.ime_is_cjk && (self.ime_active || self.ime_just_committed);
                            let trigger_screenshot_hotkey = ui.input(|i| {
                                (i.modifiers.alt && i.key_pressed(Key::A))
                                    || ((i.modifiers.command || i.modifiers.ctrl) && i.modifiers.shift && i.key_pressed(Key::A))
                                    || ((i.modifiers.command || i.modifiers.ctrl) && i.modifiers.shift && i.key_pressed(Key::X))
                            });
                            if trigger_screenshot_hotkey {
                                if let Some(tx) = WORKER_TX.get() {
                                    let op_id = self.compose.begin_prep_op(&self.user_uin, &thread_id);
                                    let _ = tx.send(WorkerCmd::TriggerScreenshot {
                                        account_uin: self.user_uin.clone(),
                                        thread_id: thread_id.clone(),
                                        op_id,
                                    });
                                    self.show_toast(tr(
                                        en,
                                        "Đang bật chế độ chụp màn hình… Kéo chuột để chọn vùng cần chụp",
                                        "Starting screenshot capture… Drag to select a region",
                                    ));
                                }
                            }
                            let is_cmd_enter_mode = self.settings.send_message_key == "cmd_enter";
                            let composer_has_focus =
                                ui.memory(|m| m.has_focus(composer_id));
                            let mut mention_nav_delta: i32 = 0;
                            let mut mention_tab_pressed = false;
                            let mut mention_esc_pressed = false;
                            if !mention_candidates.is_empty() && composer_has_focus && !is_ime_busy {
                                ui.input_mut(|i| {
                                    let tab_mod = egui::Modifiers {
                                        shift: i.modifiers.shift,
                                        ..egui::Modifiers::NONE
                                    };
                                    if i.consume_key(tab_mod, Key::Tab) {
                                        mention_tab_pressed = true;
                                    }
                                    if i.consume_key(egui::Modifiers::NONE, Key::ArrowUp) {
                                        mention_nav_delta -= 1;
                                    }
                                    if i.consume_key(egui::Modifiers::NONE, Key::ArrowDown) {
                                        mention_nav_delta += 1;
                                    }
                                    if i.consume_key(egui::Modifiers::NONE, Key::Escape) {
                                        mention_esc_pressed = true;
                                    }
                                    i.events.retain(|ev| {
                                        !matches!(
                                            ev,
                                            egui::Event::Key {
                                                key: Key::Tab
                                                    | Key::ArrowUp
                                                    | Key::ArrowDown
                                                    | Key::Escape,
                                                pressed: true,
                                                ..
                                            }
                                        ) && !matches!(ev, egui::Event::Text(t) if mention_tab_pressed && t == "\t")
                                    });
                                });
                            }
                            let enter_accepts_mention = composer_has_focus
                                && !is_ime_busy
                                && !mention_candidates.is_empty()
                                && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift);
                            let (send_via_enter, insert_newline_via_enter) = if enter_accepts_mention {
                                (false, false)
                            } else {
                                ui.input(|i| {
                                    let ent = composer_has_focus
                                        && i.key_pressed(Key::Enter)
                                        && !is_ime_busy;
                                    let cmd_or_ctrl = i.modifiers.command || i.modifiers.ctrl;
                                    if is_cmd_enter_mode {
                                        (ent && cmd_or_ctrl, ent && !cmd_or_ctrl)
                                    } else {
                                        (ent && !i.modifiers.shift, ent && i.modifiers.shift)
                                    }
                                })
                            };
                            if send_via_enter || insert_newline_via_enter || enter_accepts_mention {
                                ui.input_mut(|i| {
                                    i.events.retain(|ev| {
                                        !matches!(
                                            ev,
                                            egui::Event::Key {
                                                key: Key::Enter,
                                                pressed: true,
                                                ..
                                            }
                                        ) && !matches!(
                                            ev,
                                            egui::Event::Text(t)
                                                if t == "\n" || t == "\r" || t == "\r\n"
                                        )
                                    });
                                });
                            }

                            // Row 1: Zalo PC Icon Toolbar Strip (adaptive overflow `⋯` on narrow widths)
                            let mut trig_img = false;
                            let mut trig_shot = false;
                            let mut trig_mic = false;
                            let mut trig_sched = false;
                            let mic_active = self.voice_recorder.is_some();
                            let visible_toolbar_count =
                                crate::gui::layout::compute_toolbar_visible_count(
                                    (comp_inner_w - 40.0).max(40.0),
                                    30.0,
                                    6.0,
                                    6,
                                );
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;

                                if visible_toolbar_count >= 1 {
                                    let (stk_rect, stk_resp) = ui.allocate_exact_size(
                                        Vec2::new(30.0, 28.0),
                                        Sense::click(),
                                    );
                                    if self.sticker_picker_open || stk_resp.hovered() {
                                        ui.painter().rect_filled(
                                            stk_rect,
                                            Rounding::same(6.0),
                                            pal.bg_hover,
                                        );
                                    }
                                    draw_icon_sticker(
                                        ui.painter(),
                                        stk_rect.center(),
                                        17.0,
                                        if self.sticker_picker_open || stk_resp.hovered() {
                                            Color32::from_rgb(251, 191, 36)
                                        } else {
                                            pal.text_secondary
                                        },
                                    );
                                    let stk_lbl = tr(en, "Nhãn dán (Sticker)", "Stickers");
                                    let stk_resp = stk_resp
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(stk_lbl);
                                    let (_, stk_act) = crate::gui::theme::a11y_toggle(
                                        ui,
                                        stk_resp,
                                        stk_lbl,
                                        self.sticker_picker_open,
                                        true,
                                        pal,
                                        Rounding::same(6.0),
                                        false,
                                    );
                                    if stk_act {
                                        self.sticker_picker_open = !self.sticker_picker_open;
                                    }
                                }

                                if visible_toolbar_count >= 2 {
                                    let (img_rect, img_resp) = ui.allocate_exact_size(
                                        Vec2::new(30.0, 28.0),
                                        Sense::click(),
                                    );
                                    if img_resp.hovered() {
                                        ui.painter().rect_filled(
                                            img_rect,
                                            Rounding::same(6.0),
                                            pal.bg_hover,
                                        );
                                    }
                                    draw_icon_image(
                                        ui.painter(),
                                        img_rect.center(),
                                        17.0,
                                        if img_resp.hovered() {
                                            pal.accent_online
                                        } else {
                                            pal.text_secondary
                                        },
                                    );
                                    let img_lbl = tr(
                                        en,
                                        "Gửi hình ảnh (chọn được nhiều ảnh)",
                                        "Send photos (multiple allowed)",
                                    );
                                    let img_resp = img_resp
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(img_lbl);
                                    let (_, img_act) = crate::gui::theme::a11y_button(
                                        ui,
                                        img_resp,
                                        img_lbl,
                                        true,
                                        pal,
                                        Rounding::same(6.0),
                                        false,
                                    );
                                    if img_act {
                                        trig_img = true;
                                    }

                                    if render_hd_toggle_pill(
                                        ui,
                                        pal,
                                        self.settings.send_hd_images,
                                        en,
                                        26.0,
                                    ) {
                                        self.settings.send_hd_images = !self.settings.send_hd_images;
                                        self.settings.save();
                                        let msg = if self.settings.send_hd_images {
                                            crate::gui::theme::tr(
                                                en,
                                                "Đã bật gửi ảnh HD (chất lượng gốc)",
                                                "HD photo enabled (original quality)",
                                            )
                                        } else {
                                            crate::gui::theme::tr(
                                                en,
                                                "Đã tắt gửi ảnh HD (chế độ thường)",
                                                "HD photo disabled (standard quality)",
                                            )
                                        };
                                        self.show_toast(msg);
                                    }
                                }

                                if visible_toolbar_count >= 3 {
                                    let (att_rect, att_resp) = ui.allocate_exact_size(
                                        Vec2::new(30.0, 28.0),
                                        Sense::click(),
                                    );
                                    if att_resp.hovered() {
                                        ui.painter().rect_filled(
                                            att_rect,
                                            Rounding::same(6.0),
                                            pal.bg_hover,
                                        );
                                    }
                                    draw_icon_attachment(
                                        ui.painter(),
                                        att_rect.center(),
                                        16.5,
                                        if att_resp.hovered() {
                                            pal.primary_hover
                                        } else {
                                            pal.text_secondary
                                        },
                                    );
                                    let attach_menu_id =
                                        ui.make_persistent_id("composer_attach_menu");
                                    let att_lbl = tr(
                                        en,
                                        "Đính kèm File / Thư mục",
                                        "Attach file / folder",
                                    );
                                    let att_resp = att_resp
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(att_lbl);
                                    let (att_resp, att_act) = crate::gui::theme::a11y_button(
                                        ui,
                                        att_resp,
                                        att_lbl,
                                        true,
                                        pal,
                                        Rounding::same(6.0),
                                        false,
                                    );
                                    if att_act {
                                        ui.memory_mut(|m| m.toggle_popup(attach_menu_id));
                                    }
                                    let mut pick_mode: Option<super::attachments::PickMode> = None;
                                    egui::popup::popup_above_or_below_widget(
                                        ui,
                                        attach_menu_id,
                                        &att_resp,
                                        egui::AboveOrBelow::Above,
                                        egui::PopupCloseBehavior::CloseOnClick,
                                        |ui| {
                                            ui.set_min_width(170.0);
                                            if ui
                                                .button(format!(
                                                    "{}  {}",
                                                    lucide::FILE_TEXT,
                                                    tr(en, "Chọn File", "Choose files")
                                                ))
                                                .clicked()
                                            {
                                                pick_mode =
                                                    Some(super::attachments::PickMode::Files);
                                            }
                                            if ui
                                                .button(format!(
                                                    "{}  {}",
                                                    lucide::FOLDER_OPEN,
                                                    tr(en, "Chọn Thư mục", "Choose folder")
                                                ))
                                                .clicked()
                                            {
                                                pick_mode =
                                                    Some(super::attachments::PickMode::Folder);
                                            }
                                        },
                                    );
                                    if let Some(mode) = pick_mode {
                                        if let Some(tx) = WORKER_TX.get() {
                                            let op_id = self
                                                .compose
                                                .begin_prep_op(&self.user_uin, &thread_id);
                                            let _ = tx.send(WorkerCmd::PickAttachments {
                                                mode,
                                                account_uin: self.user_uin.clone(),
                                                thread_id: thread_id.clone(),
                                                op_id,
                                            });
                                        }
                                    }
                                }

                                if visible_toolbar_count >= 4 {
                                    let (cam_rect, cam_resp) = ui.allocate_exact_size(
                                        Vec2::new(30.0, 28.0),
                                        Sense::click(),
                                    );
                                    if cam_resp.hovered() {
                                        ui.painter().rect_filled(
                                            cam_rect,
                                            Rounding::same(6.0),
                                            pal.bg_hover,
                                        );
                                    }
                                    draw_icon_camera(
                                        ui.painter(),
                                        cam_rect.center(),
                                        17.0,
                                        if cam_resp.hovered() {
                                            pal.primary_hover
                                        } else {
                                            pal.text_secondary
                                        },
                                    );
                                    let cam_lbl = tr(
                                        en,
                                        "Chụp ảnh màn hình (Alt+A hoặc click)",
                                        "Take screenshot (Alt+A or click)",
                                    );
                                    let cam_resp = cam_resp
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(cam_lbl);
                                    let (_, cam_act) = crate::gui::theme::a11y_button(
                                        ui,
                                        cam_resp,
                                        cam_lbl,
                                        true,
                                        pal,
                                        Rounding::same(6.0),
                                        false,
                                    );
                                    if cam_act {
                                        trig_shot = true;
                                    }
                                }

                                if visible_toolbar_count >= 5 {
                                    let (mic_rect, mic_resp) = ui.allocate_exact_size(
                                        Vec2::new(30.0, 28.0),
                                        Sense::click(),
                                    );
                                    if mic_resp.hovered() || mic_active {
                                        ui.painter().rect_filled(
                                            mic_rect,
                                            Rounding::same(6.0),
                                            if mic_active {
                                                pal.danger.linear_multiply(0.2)
                                            } else {
                                                pal.bg_hover
                                            },
                                        );
                                    }
                                    draw_icon_mic(
                                        ui.painter(),
                                        mic_rect.center(),
                                        17.0,
                                        if mic_active {
                                            pal.danger
                                        } else if mic_resp.hovered() {
                                            pal.primary_hover
                                        } else {
                                            pal.text_secondary
                                        },
                                    );
                                    let mic_lbl = if mic_active {
                                        tr(
                                            en,
                                            "Đang thu — bấm để dừng và gửi",
                                            "Recording — click to stop and send",
                                        )
                                    } else {
                                        tr(en, "Ghi âm tin nhắn thoại", "Record voice message")
                                    };
                                    let mic_resp = mic_resp
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(mic_lbl);
                                    let (_, mic_act) = crate::gui::theme::a11y_toggle(
                                        ui,
                                        mic_resp,
                                        mic_lbl,
                                        mic_active,
                                        true,
                                        pal,
                                        Rounding::same(6.0),
                                        false,
                                    );
                                    if mic_act {
                                        trig_mic = true;
                                    }
                                }

                                if visible_toolbar_count >= 6 {
                                    let (sched_rect, sched_resp) = ui.allocate_exact_size(
                                        Vec2::new(30.0, 28.0),
                                        Sense::click(),
                                    );
                                    if self.schedule_editor.open || sched_resp.hovered() {
                                        ui.painter().rect_filled(
                                            sched_rect,
                                            Rounding::same(6.0),
                                            pal.bg_hover,
                                        );
                                    }
                                    draw_icon_clock(
                                        ui.painter(),
                                        sched_rect.center(),
                                        16.5,
                                        if self.schedule_editor.open || sched_resp.hovered() {
                                            pal.primary_hover
                                        } else {
                                            pal.text_secondary
                                        },
                                    );
                                    let sched_lbl = tr(
                                        en,
                                        "Hẹn giờ gửi tin nhắn & Nhắc hẹn",
                                        "Schedule message & Reminders",
                                    );
                                    let sched_resp = sched_resp
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(sched_lbl);
                                    let (_, sched_act) = crate::gui::theme::a11y_toggle(
                                        ui,
                                        sched_resp,
                                        sched_lbl,
                                        self.schedule_editor.open,
                                        true,
                                        pal,
                                        Rounding::same(6.0),
                                        false,
                                    );
                                    if sched_act {
                                        trig_sched = true;
                                    }
                                }

                                if visible_toolbar_count < 6 {
                                    let overflow_id =
                                        ui.make_persistent_id("composer_toolbar_overflow");
                                    let (ov_rect, ov_resp) = ui.allocate_exact_size(
                                        Vec2::new(30.0, 28.0),
                                        Sense::click(),
                                    );
                                    if ov_resp.hovered() {
                                        ui.painter().rect_filled(
                                            ov_rect,
                                            Rounding::same(6.0),
                                            pal.bg_hover,
                                        );
                                    }
                                    let dot_col = if ov_resp.hovered() {
                                        pal.primary_hover
                                    } else {
                                        pal.text_secondary
                                    };
                                    for dx in [-4.5_f32, 0.0, 4.5] {
                                        ui.painter().circle_filled(
                                            ov_rect.center() + Vec2::new(dx, 0.0),
                                            1.5,
                                            dot_col,
                                        );
                                    }
                                    let ov_lbl = tr(en, "Công cụ khác", "More tools");
                                    let ov_resp = ov_resp
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(ov_lbl);
                                    let (ov_resp, ov_act) = crate::gui::theme::a11y_button(
                                        ui,
                                        ov_resp,
                                        ov_lbl,
                                        true,
                                        pal,
                                        Rounding::same(6.0),
                                        false,
                                    );
                                    if ov_act {
                                        ui.memory_mut(|m| m.toggle_popup(overflow_id));
                                    }
                                    egui::popup::popup_above_or_below_widget(
                                        ui,
                                        overflow_id,
                                        &ov_resp,
                                        egui::AboveOrBelow::Above,
                                        egui::PopupCloseBehavior::CloseOnClick,
                                        |ui| {
                                            ui.set_min_width(178.0);
                                            if visible_toolbar_count < 2
                                                && ui
                                                    .button(tr(en, "Gửi ảnh", "Send photos"))
                                                    .clicked()
                                            {
                                                trig_img = true;
                                            }
                                            if visible_toolbar_count < 3
                                                && ui
                                                    .button(tr(en, "Chọn File", "Attach file"))
                                                    .clicked()
                                            {
                                                if let Some(tx) = WORKER_TX.get() {
                                                    let op_id = self.compose.begin_prep_op(
                                                        &self.user_uin,
                                                        &thread_id,
                                                    );
                                                    let _ = tx.send(WorkerCmd::PickAttachments {
                                                        mode: super::attachments::PickMode::Files,
                                                        account_uin: self.user_uin.clone(),
                                                        thread_id: thread_id.clone(),
                                                        op_id,
                                                    });
                                                }
                                            }
                                            if visible_toolbar_count < 4
                                                && ui
                                                    .button(tr(en, "Chụp màn hình", "Screenshot"))
                                                    .clicked()
                                            {
                                                trig_shot = true;
                                            }
                                            if visible_toolbar_count < 5
                                                && ui
                                                    .button(if mic_active {
                                                        tr(en, "Dừng ghi âm", "Stop recording")
                                                    } else {
                                                        tr(en, "Ghi âm thoại", "Record voice")
                                                    })
                                                    .clicked()
                                            {
                                                trig_mic = true;
                                            }
                                            if visible_toolbar_count < 6
                                                && ui
                                                    .button(tr(en, "Hẹn giờ gửi", "Schedule send"))
                                                    .clicked()
                                            {
                                                trig_sched = true;
                                            }
                                        },
                                    );
                                }
                            });

                            if trig_img {
                                if let Some(tx) = WORKER_TX.get() {
                                    let op_id = self.compose.begin_prep_op(&self.user_uin, &thread_id);
                                    let _ = tx.send(WorkerCmd::PickAttachments {
                                        mode: super::attachments::PickMode::Images,
                                        account_uin: self.user_uin.clone(),
                                        thread_id: thread_id.clone(),
                                        op_id,
                                    });
                                }
                            }
                            if trig_shot {
                                if let Some(tx) = WORKER_TX.get() {
                                    let op_id = self.compose.begin_prep_op(&self.user_uin, &thread_id);
                                    let _ = tx.send(WorkerCmd::TriggerScreenshot {
                                        account_uin: self.user_uin.clone(),
                                        thread_id: thread_id.clone(),
                                        op_id,
                                    });
                                    self.show_toast(tr(
                                        en,
                                        "Đang bật chế độ chụp màn hình… Kéo chuột để chọn vùng cần chụp",
                                        "Starting screenshot capture… Drag to select a region",
                                    ));
                                }
                            }
                            if trig_mic {
                                if mic_active {
                                    self.finish_voice_recording();
                                } else {
                                    let disp = display_thread_name(&thread_name, en);
                                    self.toggle_voice_recording(&thread_id, is_group, &disp);
                                }
                            }
                            if trig_sched {
                                if self.schedule_editor.open {
                                    self.schedule_editor.close();
                                } else {
                                    self.open_schedule_modal_for_current_thread(None);
                                }
                            }

                            ui.add_space(8.0);

                            // Row 2: Full-width Input Box + Right-locked Send Button
                            egui::Frame::none()
                                .fill(pal.bg_input)
                                .rounding(Rounding::same(10.0))
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    if composer_has_focus {
                                        pal.primary
                                    } else {
                                        pal.border
                                    },
                                ))
                                .inner_margin(Margin::symmetric(12.0, 5.0))
                                .show(ui, |ui| {
                                    let row_inner_w = (comp_inner_w - 24.0).max(110.0);
                                    ui.set_width(row_inner_w);
                                    ui.set_max_width(row_inner_w);

                                    let mut send_clicked = false;
                                    let mut send_selected_sticker: Option<
                                        crate::chat::StickerItem,
                                    > = None;

                                    let response = ui
                                        .horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 8.0;

                                            let is_edit_mode = self
                                                .editing_message
                                                .as_ref()
                                                .is_some_and(|em| em.thread_id == thread_id);
                                            let send_lbl = if is_edit_mode {
                                                tr(en, "Lưu thay đổi", "Save changes")
                                            } else {
                                                tr(en, "Gửi", "Send")
                                            };
                                            let (send_show_label, send_btn_w) =
                                                crate::gui::layout::compute_composer_send_metrics(
                                                    comp_outer_w,
                                                    is_edit_mode,
                                                    send_lbl,
                                                );
                                            let input_w = (row_inner_w - send_btn_w - 16.0).max(60.0);
                                            let chars_per_row = (input_w / 7.5).max(12.0) as usize;
                                            let vis_lines = self
                                                .input_message
                                                .split('\n')
                                                .map(|seg| {
                                                    seg.chars().count().div_ceil(chars_per_row).max(1)
                                                })
                                                .sum::<usize>()
                                                .clamp(1, 5);
                                            let box_h = if vis_lines <= 1 {
                                                38.0
                                            } else {
                                                18.0 + (vis_lines as f32 * 20.0)
                                            };
                                            let comp_disp_name =
                                                display_thread_name(&thread_name, en);
                                            let hint_str = if en {
                                                if is_group {
                                                    format!(
                                                        "Type @, message {}",
                                                        truncate_chars(&comp_disp_name, 26)
                                                    )
                                                } else {
                                                    format!(
                                                        "Message {}",
                                                        truncate_chars(&comp_disp_name, 26)
                                                    )
                                                }
                                            } else if is_group {
                                                format!(
                                                    "Nhập @, tin nhắn tới {}",
                                                    truncate_chars(&comp_disp_name, 26)
                                                )
                                            } else {
                                                format!(
                                                    "Nhập tin nhắn tới {}",
                                                    truncate_chars(&comp_disp_name, 26)
                                                )
                                            };
                                            let hide_vi_preedit_sel = self.ime_active && !self.ime_is_cjk;
                                            let resp = ui.scope(|ui| {
                                                if hide_vi_preedit_sel {
                                                    ui.visuals_mut().selection.bg_fill = Color32::TRANSPARENT;
                                                    ui.visuals_mut().selection.stroke = Stroke::NONE;
                                                }
                                                if vis_lines <= 1 {
                                                ui.add(
                                                    egui::TextEdit::multiline(&mut self.input_message)
                                                        .id(composer_id)
                                                        .desired_rows(1)
                                                        .frame(false)
                                                        .hint_text(hint_str)
                                                        .margin(Margin::symmetric(4.0, 9.0))
                                                        .desired_width((input_w - 12.0).max(40.0)),
                                                )
                                            } else {
                                                ui.allocate_ui_with_layout(
                                                    Vec2::new(input_w, box_h),
                                                    Layout::top_down(Align::Min),
                                                    |ui| {
                                                        ui.set_min_size(Vec2::new(input_w, box_h));
                                                        ui.set_max_size(Vec2::new(input_w, box_h));
                                                        egui::ScrollArea::vertical()
                                                            .id_salt((
                                                                "composer_fixed_scroll",
                                                                &thread_id,
                                                            ))
                                                            .max_width(input_w)
                                                            .max_height(box_h)
                                                            .auto_shrink([false, false])
                                                            .stick_to_bottom(true)
                                                            .show(ui, |ui| {
                                                                ui.add(
                                                                    egui::TextEdit::multiline(
                                                                        &mut self.input_message,
                                                                    )
                                                                    .id(composer_id)
                                                                    .desired_rows(vis_lines)
                                                                    .frame(false)
                                                                    .hint_text(hint_str)
                                                                    .margin(Margin::symmetric(
                                                                        4.0,
                                                                        6.0,
                                                                    ))
                                                                    .desired_width(
                                                                        (input_w - 12.0).max(40.0),
                                                                    ),
                                                                )
                                                            })
                                                            .inner
                                                    },
                                                )
                                                .inner
                                            }
                                            }).inner;
                                            if resp.changed() {
                                                let _ = self.sync_active_composer_for_thread(&thread_id);
                                            }
                                            if resp.changed()
                                                && !self.input_message.trim().is_empty()
                                                && !self.settings.block_typing
                                            {
                                                let should_emit = self
                                                    .last_typing_sent_at
                                                    .as_ref()
                                                    .map(|(last_tid, t)| {
                                                        last_tid != &thread_id
                                                            || t.elapsed()
                                                                >= std::time::Duration::from_millis(
                                                                    3200,
                                                                )
                                                    })
                                                    .unwrap_or(true);
                                                if should_emit {
                                                    self.last_typing_sent_at = Some((
                                                        thread_id.clone(),
                                                        std::time::Instant::now(),
                                                    ));
                                                    if let Some(tx) = WORKER_TX.get() {
                                                        let _ = tx.send(WorkerCmd::SendTyping {
                                                            thread_id: thread_id.clone(),
                                                            is_group,
                                                        });
                                                    }
                                                }
                                            }

                                            // Right-locked Send Button (never overflows `row_inner_w`)
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    let can_send = !self
                                                        .input_message
                                                        .trim()
                                                        .is_empty()
                                                        || !self.active_attachments().is_empty();
                                                    let (send_rect, send_resp) = ui
                                                        .allocate_exact_size(
                                                            Vec2::new(send_btn_w, 32.0),
                                                            Sense::click(),
                                                        );
                                                    if send_resp.secondary_clicked() {
                                                        self.open_schedule_modal_for_current_thread(None);
                                                    }
                                                    let send_bg = if !can_send {
                                                        pal.primary.linear_multiply(0.42)
                                                    } else if send_resp.hovered() {
                                                        pal.primary_hover
                                                    } else {
                                                        pal.primary
                                                    };
                                                    ui.painter().rect_filled(
                                                        send_rect,
                                                        Rounding::same(16.0),
                                                        send_bg,
                                                    );
                                                    if is_edit_mode {
                                                        let lbl = if !send_show_label {
                                                            tr(en, "Lưu", "Save")
                                                        } else {
                                                            send_lbl
                                                        };
                                                        ui.painter().text(
                                                            send_rect.center(),
                                                            egui::Align2::CENTER_CENTER,
                                                            lbl,
                                                            FontId::proportional(12.5),
                                                            Color32::WHITE,
                                                        );
                                                    } else if send_show_label {
                                                        ui.painter().text(
                                                            Pos2::new(
                                                                send_rect.left()
                                                                    + if en { 11.0 } else { 14.0 },
                                                                send_rect.center().y,
                                                            ),
                                                            egui::Align2::LEFT_CENTER,
                                                            tr(en, "Gửi", "Send"),
                                                            FontId::proportional(13.0),
                                                            Color32::WHITE,
                                                        );
                                                        draw_icon_send(
                                                            ui.painter(),
                                                            Pos2::new(
                                                                send_rect.right() - 16.0,
                                                                send_rect.center().y,
                                                            ),
                                                            13.5,
                                                            Color32::WHITE,
                                                        );
                                                    } else {
                                                        draw_icon_send(
                                                            ui.painter(),
                                                            send_rect.center(),
                                                            15.5,
                                                            Color32::WHITE,
                                                        );
                                                    }
                                                    let send_resp = send_resp.on_hover_cursor(if can_send {
                                                        CursorIcon::PointingHand
                                                    } else {
                                                        CursorIcon::Default
                                                    });
                                                    let (_, send_act) = crate::gui::theme::a11y_button(
                                                        ui,
                                                        send_resp,
                                                        send_lbl,
                                                        can_send,
                                                        pal,
                                                        Rounding::same(16.0),
                                                        true,
                                                    );
                                                    send_clicked = send_act;
                                                },
                                            );
                                            resp
                                        })
                                        .inner;

                                    if is_ime_busy && response.lost_focus() {
                                        response.request_focus();
                                    }
                                    if insert_newline_via_enter
                                        && (response.has_focus() || response.lost_focus())
                                    {
                                        if let Some(mut st) =
                                            egui::TextEdit::load_state(ui.ctx(), composer_id)
                                        {
                                            let char_idx = st
                                                .cursor
                                                .char_range()
                                                .map(|r| r.primary.index)
                                                .unwrap_or_else(|| {
                                                    self.input_message.chars().count()
                                                });
                                            let byte_idx = self
                                                .input_message
                                                .char_indices()
                                                .nth(char_idx)
                                                .map(|(i, _)| i)
                                                .unwrap_or(self.input_message.len());
                                            self.input_message.insert(byte_idx, '\n');
                                            let next_c = egui::text::CCursor::new(char_idx + 1);
                                            st.cursor.set_char_range(Some(
                                                egui::text::CCursorRange::one(next_c),
                                            ));
                                            st.store(ui.ctx(), composer_id);
                                        } else {
                                            self.input_message.push('\n');
                                        }
                                        response.request_focus();
                                    }
                                    if response.changed() {
                                        ensure_cjk_font(
                                            ui.ctx(),
                                            std::iter::once(self.input_message.as_str()),
                                        );
                                    }
                                    if self.composer_focus_pending {
                                        response.request_focus();
                                        self.composer_focus_pending = false;
                                    }
                                    response.context_menu(|ui| {
                                        style_context_menu(ui, pal, 234.0);
                                        if context_menu_item(
                                            ui,
                                            Some(lucide::IMAGE),
                                            tr(
                                                en,
                                                "Dán ảnh / tệp từ Clipboard (Ctrl+V)",
                                                "Paste image / file from clipboard (Ctrl+V)",
                                            ),
                                            pal,
                                            false,
                                        )
                                        .clicked()
                                        {
                                            ui.close_menu();
                                            if !self.paste_clipboard_attachments(ctx) {
                                                self.show_toast(tr(
                                                    en,
                                                    "Không tìm thấy hình ảnh hoặc tệp nào trong Clipboard",
                                                    "No image or file found in clipboard",
                                                ));
                                            }
                                        }
                                    });

                                    let mut chosen_mention: Option<MentionCandidate> = None;
                                    if !mention_candidates.is_empty()
                                        && (response.has_focus()
                                            || mention_tab_pressed
                                            || enter_accepts_mention
                                            || mention_nav_delta != 0
                                            || mention_esc_pressed)
                                    {
                                        let len = mention_candidates.len();
                                        if self.composer_mention_selected >= len {
                                            self.composer_mention_selected = 0;
                                        }
                                        if mention_nav_delta < 0 {
                                            self.composer_mention_selected =
                                                (self.composer_mention_selected + len - 1) % len;
                                        } else if mention_nav_delta > 0 {
                                            self.composer_mention_selected =
                                                (self.composer_mention_selected + 1) % len;
                                        } else if mention_esc_pressed {
                                            if let Some((_, ref q)) = active_mention_info {
                                                self.dismissed_mention_suggest_for = q.clone();
                                            }
                                        } else if mention_tab_pressed || enter_accepts_mention {
                                            chosen_mention = mention_candidates
                                                .get(self.composer_mention_selected)
                                                .cloned();
                                        }
                                    } else if !contextual_stickers.is_empty() && response.has_focus() {
                                        let len = contextual_stickers.len();
                                        if ui.input(|i| i.key_pressed(Key::ArrowUp)) {
                                            self.composer_sticker_selected = Some(0);
                                        } else if let Some(sel) = self.composer_sticker_selected {
                                            if ui.input(|i| i.key_pressed(Key::ArrowRight)) {
                                                self.composer_sticker_selected =
                                                    Some((sel + 1) % len);
                                            } else if ui.input(|i| i.key_pressed(Key::ArrowLeft)) {
                                                self.composer_sticker_selected =
                                                    Some((sel + len - 1) % len);
                                            } else if ui.input(|i| i.key_pressed(Key::ArrowDown)) {
                                                self.composer_sticker_selected = None;
                                            }
                                        }
                                    } else {
                                        self.composer_sticker_selected = None;
                                    }

                                    if let Some(cand) = chosen_mention.take() {
                                        if self.apply_chosen_mention(
                                            ui.ctx(),
                                            composer_id,
                                            &thread_id,
                                            composer_cursor_char,
                                            cand,
                                        ) {
                                            response.request_focus();
                                        }
                                    }

                                    let is_ime_busy = self.ime_is_cjk && (self.ime_active || self.ime_just_committed);
                                    if is_ime_busy && response.lost_focus() {
                                        response.request_focus();
                                    }

                                    let enter_pressed = !enter_accepts_mention
                                        && !mention_tab_pressed
                                        && (response.lost_focus() || response.has_focus())
                                        && send_via_enter
                                        && !is_ime_busy;
                                    if enter_pressed {
                                        if let Some(sel) = self.composer_sticker_selected {
                                            if let Some(st) = contextual_stickers.get(sel) {
                                                send_selected_sticker = Some(st.clone());
                                            }
                                        }
                                    }
                                    let can_send = !self.input_message.trim().is_empty()
                                        || !self.active_attachments().is_empty();

                                    if let Some(chosen) = send_selected_sticker {
                                        self.input_message.clear();
                                        self.composer_mention_targets.clear();
                                        self.dismissed_sticker_suggest_for.clear();
                                        self.composer_sticker_selected = None;
                                        response.request_focus();
                                        if let Some(tx) = WORKER_TX.get() {
                                            let op_id = self.compose.alloc_op_id();
                                            let _ = tx.send(WorkerCmd::SendSticker {
                                                account_uin: self.user_uin.clone(),
                                                to_id: thread_id.clone(),
                                                sticker_id: chosen.sticker_id,
                                                cate_id: chosen.cate_id,
                                                sticker_type: chosen.sticker_type,
                                                is_group,
                                                op_id,
                                            });
                                        }
                                    } else if (send_clicked || enter_pressed)
                                        && !self.active_attachments().is_empty()
                                    {
                                        let sent_rev = self
                                            .sync_active_composer_for_thread(&thread_id)
                                            .map(|(_, _, _, rev)| rev);
                                        let paths: Vec<std::path::PathBuf> = self
                                            .take_attachments_for_thread(&thread_id)
                                            .into_iter()
                                            .map(|a| a.path)
                                            .collect();
                                        let cap = self.input_message.trim().to_string();
                                        let send_mentions =
                                            self.take_composer_mentions_for_send(&cap, is_group);
                                        self.input_message.clear();
                                        self.dismissed_sticker_suggest_for.clear();
                                        self.composer_sticker_selected = None;
                                        self.draft_map.remove(&thread_id);
                                        self.draft_reply_map.remove(&thread_id);
                                        self.draft_threads.remove(&thread_id);
                                        response.request_focus();
                                        if let Some(tx) = WORKER_TX.get() {
                                            let op_id = self.compose.alloc_op_id();
                                            let _ = tx.send(WorkerCmd::SendAttachments {
                                                account_uin: self.user_uin.clone(),
                                                to_id: thread_id.clone(),
                                                is_group,
                                                paths,
                                                caption: cap,
                                                hd: self.settings.send_hd_images,
                                                mentions: send_mentions,
                                                op_id,
                                                draft_revision: sent_rev,
                                            });
                                        }
                                    } else if (send_clicked || enter_pressed) && can_send {
                                        if let Some(em) = self.editing_message.take() {
                                            if em.thread_id == thread_id {
                                                match crate::gui::compose_state::evaluate_edit_submit(
                                                    &em.old_text,
                                                    &self.input_message,
                                                ) {
                                                    crate::gui::compose_state::EditSubmitDecision::NoopIdentical => {
                                                        self.input_message = em.draft;
                                                        let _ = self.sync_active_composer_for_thread(&thread_id);
                                                        self.show_toast(tr(
                                                            en,
                                                            "Nội dung không thay đổi",
                                                            "No changes made",
                                                        ));
                                                        response.request_focus();
                                                    }
                                                    crate::gui::compose_state::EditSubmitDecision::Empty => {
                                                        self.editing_message = Some(em);
                                                        response.request_focus();
                                                    }
                                                    crate::gui::compose_state::EditSubmitDecision::Commit { new_text } => {
                                                        self.input_message = em.draft;
                                                        let _ = self.sync_active_composer_for_thread(&thread_id);
                                                        response.request_focus();
                                                        let old_msg = self
                                                            .threads
                                                            .iter()
                                                            .find(|t| t.id == em.thread_id)
                                                            .and_then(|t| {
                                                                t.messages.iter().find(|m| m.id == em.msg_id)
                                                            })
                                                            .cloned()
                                                            .unwrap_or(crate::chat::ChatMessage {
                                                                id: em.msg_id.clone(),
                                                                text: em.old_text.clone(),
                                                                ts: em.msg_ts,
                                                                is_outgoing: true,
                                                                ..Default::default()
                                                            });
                                                        if let Some(tx) = WORKER_TX.get() {
                                                            let op_id = self.compose.alloc_op_id();
                                                            let _ = tx.send(WorkerCmd::EditMessageCommit {
                                                                account_uin: self.user_uin.clone(),
                                                                to_id: thread_id.clone(),
                                                                is_group: em.is_group,
                                                                old_msg,
                                                                new_text,
                                                                op_id,
                                                                draft_revision: None,
                                                            });
                                                            self.show_toast(tr(
                                                                en,
                                                                "⏳ Đang lưu sửa đổi… (bên kia thấy thu hồi + tin mới)",
                                                                "⏳ Saving edit… (recipient sees recall + new message)",
                                                            ));
                                                        }
                                                    }
                                                }
                                            }
                                        } else {
                                            let sent_rev = self
                                                .sync_active_composer_for_thread(&thread_id)
                                                .map(|(_, _, _, rev)| rev);
                                            let text = self.input_message.trim().to_string();
                                            let send_mentions = self
                                                .take_composer_mentions_for_send(&text, is_group);
                                            self.input_message.clear();
                                            self.dismissed_sticker_suggest_for.clear();
                                            self.composer_sticker_selected = None;
                                            response.request_focus();
                                            let quoted = self.replying_to.take();
                                            self.draft_map.remove(&thread_id);
                                            self.draft_reply_map.remove(&thread_id);
                                            self.draft_threads.remove(&thread_id);
                                            if let Some(tx) = WORKER_TX.get() {
                                                let op_id = self.compose.alloc_op_id();
                                                if let Some(quoted) = quoted {
                                                    let _ = tx.send(WorkerCmd::SendQuote {
                                                        account_uin: self.user_uin.clone(),
                                                        to_id: thread_id.clone(),
                                                        text,
                                                        mentions: send_mentions,
                                                        quoted,
                                                        is_group,
                                                        op_id,
                                                        draft_revision: sent_rev,
                                                    });
                                                } else {
                                                    let _ = tx.send(WorkerCmd::SendMessage {
                                                        account_uin: self.user_uin.clone(),
                                                        to_id: thread_id.clone(),
                                                        text,
                                                        mentions: send_mentions,
                                                        is_group,
                                                        op_id,
                                                        draft_revision: sent_rev,
                                                    });
                                                }
                                            }
                                        }
                                    } else if enter_pressed {
                                        response.request_focus();
                                    }
                                });
                        });
                    let actual_bottom_h = (ui.cursor().top() - bottom_area_start_y).max(60.0);
                    let bottom_pass: u8 =
                        ctx.data(|d| d.get_temp::<u8>(bottom_pass_id)).unwrap_or(0);
                    if (actual_bottom_h - reserved_bottom_h).abs() > 2.0
                        && !ctx.will_discard()
                        && bottom_pass < 2
                    {
                        ctx.data_mut(|d| {
                            d.insert_temp(bottom_measure_id, actual_bottom_h);
                            d.insert_temp(bottom_pass_id, bottom_pass + 1);
                        });
                        ctx.request_discard("chat_composer_bottom_height");
                    } else {
                        ctx.data_mut(|d| {
                            d.insert_temp(bottom_measure_id, actual_bottom_h);
                            d.insert_temp(bottom_pass_id, 0u8);
                        });
                    }

                    // 4a. Floating Mention Suggestion Popover (`egui::Area`, rendered AFTER composer bar)
                    let mut click_chosen_mention = None;
                    if !mention_candidates.is_empty() {
                        if let Some(chosen) = self.render_mention_suggestion_popover(
                            ctx,
                            composer_frame.response.rect,
                            &mention_candidates,
                            self.composer_mention_selected,
                            pal,
                        ) {
                            click_chosen_mention = Some(chosen);
                        }
                    } else if !contextual_stickers.is_empty() && !self.sticker_picker_open {
                        self.render_contextual_sticker_popover(
                            ctx,
                            composer_frame.response.rect,
                            &contextual_stickers,
                            &thread_id,
                            is_group,
                            pal,
                        );
                    }
                    if let Some(ref link_meta) = composer_link_preview {
                        if mention_candidates.is_empty()
                            && contextual_stickers.is_empty()
                            && !self.sticker_picker_open
                        {
                            self.render_composer_link_preview_popover(
                                ctx,
                                composer_frame.response.rect,
                                link_meta,
                                pal,
                            );
                        }
                    }
                    if let Some(cand) = click_chosen_mention {
                        let _ = self.apply_chosen_mention(
                            ui.ctx(),
                            composer_id,
                            &thread_id,
                            composer_cursor_char,
                            cand,
                        );
                    }
                    }
                    }
                } else {
                    ui.vertical_centered(|ui| {
                        ui.add_space(120.0);
                        ui.label(
                            RichText::new(tr(
                                en,
                                "Chọn một hội thoại bên trái để bắt đầu trò chuyện",
                                "Select a conversation on the left to start chatting",
                            ))
                                .size(15.0)
                                .color(pal.text_muted),
                        );
                    });
                }
            });

        self.render_profile_popover(ctx, pal);
        self.render_wipe_confirm(ctx, pal);
        self.render_logout_confirm(ctx, pal);
        self.render_toast_overlay(ctx, pal);
        self.render_forward_dialog(ctx, pal);
        self.render_mention_profile_sheet(ctx, pal);
        self.render_reactions_dialog(ctx, pal);
        self.render_call_overlay(ctx, pal);
        self.render_image_viewer_modal(ctx, pal);
        self.render_video_player_modal(ctx, pal);
        self.render_doc_viewer_modal(ctx, pal);
        self.render_phone_lookup_modal(ctx, pal);
        self.render_schedule_modal(ctx, pal);
        self.render_saved_modal(ctx, pal);
        self.render_reminder_ui(ctx, pal);
        self.render_edit_history_modal(ctx, pal);
        self.render_folder_modal(ctx, pal);
        self.render_settings_modal(ctx, pal);
        self.render_hidden_pin_modal(ctx, pal);

        if let Some((del_idx, del_tid, del_name, del_is_group, del_last_id)) =
            self.pending_delete_thread.clone()
        {
            let mut close_confirm = false;
            let mut confirmed_delete = false;
            let max_mw = (ctx.screen_rect().width() - 32.0).clamp(260.0, 380.0);
            let del_disp_name = display_thread_name(&del_name, en).into_owned();
            egui::Window::new(tr(
                en,
                "Xác nhận xoá hội thoại",
                "Delete conversation",
            ))
                .id(egui::Id::new("confirm_delete_thread_modal"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .fixed_size(Vec2::new(max_mw, 0.0))
                .frame(
                    egui::Frame::none()
                        .fill(pal.bg_elevated)
                        .rounding(Rounding::same(12.0))
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .inner_margin(Margin::same(18.0)),
                )
                .show(ctx, |ui| {
                    ui.label(
                        RichText::new(if en {
                            format!(
                                "Delete conversation with \"{}\"?",
                                truncate_chars(&del_disp_name, 36)
                            )
                        } else {
                            format!(
                                "Xoá cuộc trò chuyện với \"{}\"?",
                                truncate_chars(&del_disp_name, 36)
                            )
                        })
                        .size(14.0)
                        .color(pal.text_primary)
                        .strong(),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(tr(
                            en,
                            "Toàn bộ tin nhắn cục bộ trong cuộc trò chuyện này sẽ bị xoá và không thể hoàn tác.",
                            "All local messages in this conversation will be deleted and cannot be undone.",
                        ))
                        .size(12.5)
                        .color(pal.text_secondary),
                    );
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(tr(en, "Huỷ", "Cancel")).color(pal.text_primary),
                                )
                                    .fill(pal.bg_input)
                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                    .rounding(Rounding::same(8.0))
                                    .min_size(Vec2::new(88.0, 32.0)),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            close_confirm = true;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(tr(
                                            en,
                                            "Xoá vĩnh viễn",
                                            "Delete permanently",
                                        ))
                                            .color(Color32::WHITE)
                                            .strong(),
                                    )
                                    .fill(pal.danger)
                                    .rounding(Rounding::same(8.0))
                                    .min_size(Vec2::new(118.0, 32.0)),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                confirmed_delete = true;
                                close_confirm = true;
                            }
                        });
                    });
                });
            if confirmed_delete {
                if let Some(wtx) = WORKER_TX.get() {
                    let _ = wtx.send(WorkerCmd::DeleteLocalThread {
                        uin: self.user_uin.clone(),
                        thread_id: del_tid.clone(),
                    });
                }
                let del_key = self.compose_key_for(&del_tid);
                self.compose.set_edit_session(&del_key, None);
                self.compose.take_attachments_for(&del_key);
                if self.threads.get(self.selected_thread_index).map(|t| t.id.as_str()) == Some(&del_tid) {
                    self.input_message.clear();
                    self.replying_to = None;
                    self.editing_message = None;
                }
                if let Some(pos) = self.threads.iter().position(|t| t.id == del_tid).or_else(|| {
                    if del_idx < self.threads.len() {
                        Some(del_idx)
                    } else {
                        None
                    }
                }) {
                    self.threads.remove(pos);
                    if self.selected_thread_index >= self.threads.len() && !self.threads.is_empty()
                    {
                        self.open_conversation_index(self.threads.len() - 1, Default::default());
                    } else if let Some(tid_now) =
                        self.threads.get(self.selected_thread_index).map(|t| t.id.clone())
                    {
                        self.load_draft_for(&tid_now);
                    }
                }
                if let Some(tx) = WORKER_TX.get() {
                    let _ = tx.send(WorkerCmd::DeleteThread {
                        thread_id: del_tid,
                        is_group: del_is_group,
                        last_cli_msg_id: del_last_id,
                    });
                }
                self.persist_threads_async();
                self.show_toast(if en {
                    format!("Deleted conversation \"{del_disp_name}\"")
                } else {
                    format!("Đã xoá hội thoại \"{del_disp_name}\"")
                });
            }
            if close_confirm || ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.pending_delete_thread = None;
            }
        }

        if let Some((del_idx, del_tid, del_name)) = self.pending_leave_group.clone() {
            let mut close_confirm = false;
            let mut confirmed_leave = false;
            let silent_id = egui::Id::new("silent_leave_group_checkbox");
            let mut silent = ctx.data(|d| d.get_temp::<bool>(silent_id).unwrap_or(false));

            let max_mw = (ctx.screen_rect().width() - 32.0).clamp(260.0, 390.0);
            egui::Window::new(tr(en, "Xác nhận rời nhóm", "Leave group"))
                .id(egui::Id::new("confirm_leave_group_modal"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .fixed_size(Vec2::new(max_mw, 0.0))
                .frame(
                    egui::Frame::none()
                        .fill(pal.bg_elevated)
                        .rounding(Rounding::same(12.0))
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .inner_margin(Margin::same(18.0)),
                )
                .show(ctx, |ui| {
                    ui.label(
                        RichText::new(if en {
                            format!("Leave group \"{}\"?", truncate_chars(&del_name, 36))
                        } else {
                            format!("Rời nhóm \"{}\"?", truncate_chars(&del_name, 36))
                        })
                        .size(14.0)
                        .color(pal.text_primary)
                        .strong(),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(tr(
                            en,
                            "Bạn sẽ không thể đọc hoặc gửi tin nhắn trong nhóm này nữa trừ khi được mời lại.",
                            "You will no longer be able to read or send messages in this group unless re-invited.",
                        ))
                        .size(12.5)
                        .color(pal.text_secondary),
                    );
                    ui.add_space(10.0);
                    if ui
                        .checkbox(
                            &mut silent,
                            tr(
                                en,
                                "Rời nhóm trong im lặng (không báo thành viên)",
                                "Leave silently (do not notify members)",
                            ),
                        )
                        .changed()
                    {
                        ui.ctx().data_mut(|d| d.insert_temp(silent_id, silent));
                    }
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(tr(en, "Huỷ", "Cancel")).color(pal.text_primary),
                                )
                                    .fill(pal.bg_input)
                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                    .rounding(Rounding::same(8.0))
                                    .min_size(Vec2::new(88.0, 32.0)),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            close_confirm = true;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(tr(en, "Rời nhóm", "Leave group"))
                                            .color(Color32::WHITE)
                                            .strong(),
                                    )
                                    .fill(pal.danger)
                                    .rounding(Rounding::same(8.0))
                                    .min_size(Vec2::new(104.0, 32.0)),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                confirmed_leave = true;
                                close_confirm = true;
                            }
                        });
                    });
                });
            if confirmed_leave {
                if let Some(wtx) = WORKER_TX.get() {
                    let _ = wtx.send(WorkerCmd::DeleteLocalThread {
                        uin: self.user_uin.clone(),
                        thread_id: del_tid.clone(),
                    });
                }
                let del_key = self.compose_key_for(&del_tid);
                self.compose.set_edit_session(&del_key, None);
                self.compose.take_attachments_for(&del_key);
                if self.threads.get(self.selected_thread_index).map(|t| t.id.as_str()) == Some(&del_tid) {
                    self.input_message.clear();
                    self.replying_to = None;
                    self.editing_message = None;
                }
                if let Some(pos) = self.threads.iter().position(|t| t.id == del_tid).or_else(|| {
                    if del_idx < self.threads.len() {
                        Some(del_idx)
                    } else {
                        None
                    }
                }) {
                    self.threads.remove(pos);
                    if self.selected_thread_index >= self.threads.len() && !self.threads.is_empty() {
                        self.open_conversation_index(self.threads.len() - 1, Default::default());
                    } else if let Some(tid_now) =
                        self.threads.get(self.selected_thread_index).map(|t| t.id.clone())
                    {
                        self.load_draft_for(&tid_now);
                    }
                }
                if let Some(tx) = WORKER_TX.get() {
                    let _ = tx.send(WorkerCmd::LeaveGroup {
                        group_id: del_tid.clone(),
                        silent,
                    });
                }
                self.persist_threads_async();
                self.show_toast(if en {
                    format!("Leaving group \"{del_name}\"…")
                } else {
                    format!("Đang rời nhóm \"{del_name}\"…")
                });
            }
            if close_confirm || ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.pending_leave_group = None;
            }
        }
    }
    /// Tab Scripts trong drawer hội thoại: list script + editor + panel log/output.
    fn render_script_tab(&mut self, ui: &mut egui::Ui, pal: &ThemePalette, thread_id: &str) {
        let en = self.is_en();
        let tid = thread_id.to_string();
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("⚙️ Scripts")
                    .size(12.5)
                    .color(pal.text_primary)
                    .strong(),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let list_btn = egui::Button::new(
                    RichText::new(tr(en, "Danh sách", "List")).size(10.5).color(if self.script_tab == 0 {
                        pal.primary_hover
                    } else {
                        pal.text_muted
                    }),
                )
                .fill(Color32::TRANSPARENT)
                .frame(false);
                if ui
                    .add(list_btn)
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    self.script_tab = 0;
                    self.script_editing_id = None;
                }
                ui.label(RichText::new("·").size(10.5).color(pal.text_muted));
                let edit_btn = egui::Button::new(
                    RichText::new(format!("{} {}", lucide::PLUS, tr(en, "Mới", "New"))).size(10.5).color(if self.script_tab == 1 {
                        pal.primary_hover
                    } else {
                        pal.text_muted
                    }),
                )
                .fill(Color32::TRANSPARENT)
                .frame(false);
                if ui
                    .add(edit_btn)
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(tr(en, "Soạn script mới", "Create new script"))
                    .clicked()
                {
                    self.script_tab = 1;
                    self.script_editing_id = None;
                    self.script_name_draft.clear();
                    self.script_trigger_draft = "manual".to_string();
                    self.script_arg_draft.clear();
                    self.script_code_draft.clear();
                }
            });
        });
        ui.add_space(4.0);
        if self.script_tab == 1 {
            self.render_script_editor(ui, pal, &tid);
            return;
        }
        // ── List scripts của thread (nạp off-UI-thread qua GuiEvent, cache theo thread) ──
        if !self.script_list_cache.contains_key(&tid) && !self.script_loading_threads.contains(&tid) {
            self.script_loading_threads.insert(tid.clone());
            let tid_bg = tid.clone();
            let uin_bg = self.user_uin.clone();
            let tx_bg = self.event_tx.clone();
            std::thread::spawn(move || {
                let db = crate::store::db_path_for_account(&uin_bg);
                let (scripts, logs) = crate::store::MessageStore::open_no_migrate(&db)
                    .map(|s| (s.list_thread_scripts(&tid_bg), s.list_script_logs(&tid_bg, 30)))
                    .unwrap_or_default();
                let _ = tx_bg.send(crate::gui::GuiEvent::ThreadScriptsLoaded {
                    thread_id: tid_bg,
                    scripts,
                    logs,
                });
            });
        }
        let scripts = self.script_list_cache.get(&tid).cloned().unwrap_or_default();
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!("{} script", scripts.len()))
                    .size(11.0)
                    .color(pal.text_muted),
            );
            for (tpl_id, tpl_label, _, _) in crate::thread_script::builtin_templates() {
                let b = egui::Button::new(
                    RichText::new(tpl_label).size(10.0).color(pal.primary_hover),
                )
                .fill(pal.soft_tint(pal.primary))
                .stroke(Stroke::new(1.0_f32, pal.soft_stroke(pal.primary)))
                .rounding(Rounding::same(6.0));
                if ui
                    .add(b)
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(if en {
                        format!("Create script from template {tpl_id}")
                    } else {
                        format!("Tạo script từ mẫu {tpl_id}")
                    })
                    .clicked()
                {
                    if let Some((code, trig)) =
                        crate::thread_script::builtin_template_code(tpl_id)
                    {
                        let name = tpl_label.to_string();
                        let tid_bg = tid.clone();
                        let uin_bg = self.user_uin.clone();
                        let tx_bg = self.event_tx.clone();
                        let code_bg = code.to_string();
                        let trig_str = trig.to_string();
                        let label_bg = tpl_label.to_string();
                        std::thread::spawn(move || {
                            let db = crate::store::db_path_for_account(&uin_bg);
                            let (trig_main, trig_arg) =
                                if let Some(mins) = trig_str.strip_prefix("on_interval_") {
                                    ("on_interval".to_string(), mins.to_string())
                                } else {
                                    (trig_str, String::new())
                                };
                            let ok = crate::store::MessageStore::open(&db)
                                .and_then(|mut store| {
                                    store.save_thread_script(
                                        &tid_bg, &name, &code_bg, &trig_main, &trig_arg, true,
                                    )
                                })
                                .map(|id| id > 0)
                                .unwrap_or(false);
                            let _ = tx_bg.send(crate::gui::GuiEvent::ThreadScriptSaved {
                                thread_id: tid_bg,
                                close_editor: false,
                                ok,
                                toast: Some(if ok {
                                    if en {
                                        format!("Created script from template {label_bg}")
                                    } else {
                                        format!("Đã tạo script từ mẫu {label_bg}")
                                    }
                                } else {
                                    tr(
                                        en,
                                        "⚠️ Tạo script thất bại (lỗi DB)",
                                        "⚠️ Failed to create script (DB error)",
                                    )
                                    .to_string()
                                }),
                                logs: None,
                            });
                        });
                    }
                }
            }
        });
        ui.add_space(4.0);
        if self.script_loading_threads.contains(&tid) && scripts.is_empty() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    RichText::new(tr(en, "Đang tải script…", "Loading scripts…"))
                        .size(11.0)
                        .color(pal.text_muted),
                );
            });
        } else if scripts.is_empty() {
            ui.label(
                RichText::new(if en {
                    format!(
                        "No scripts yet. Click {} New or pick a template above.",
                        lucide::PLUS
                    )
                } else {
                    format!(
                        "Chưa có script. Bấm {} Mới hoặc chọn 1 mẫu ở trên.",
                        lucide::PLUS
                    )
                })
                .size(11.0)
                .color(pal.text_muted),
            );
        }
        let mut toggle_req: Option<(i64, bool)> = None;
        let mut edit_req: Option<crate::thread_script::ThreadScript> = None;
        let mut del_req: Option<i64> = None;
        let mut run_req: Option<crate::thread_script::ThreadScript> = None;
        for s in &scripts {
            ui.horizontal(|ui| {
                // Toggle bật/tắt.
                let mut on = s.enabled;
                if ui.checkbox(&mut on, "").changed() {
                    toggle_req = Some((s.id, on));
                }
                let name_txt = if s.enabled {
                    RichText::new(&s.name).size(11.0).color(pal.text_primary).strong()
                } else {
                    RichText::new(&s.name).size(11.0).color(pal.text_muted)
                };
                ui.label(name_txt);
                ui.label(
                    RichText::new(format!("· {}", s.trigger))
                        .size(10.0)
                        .color(pal.text_muted),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(lucide::X).size(10.5).color(pal.text_muted),
                            )
                            .fill(Color32::TRANSPARENT)
                            .frame(false),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(tr(en, "Xóa script", "Delete script"))
                        .clicked()
                    {
                        del_req = Some(s.id);
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(tr(en, "▶ Chạy thử", "▶ Test run"))
                                    .size(10.0)
                                    .color(pal.primary_hover),
                            )
                            .fill(Color32::TRANSPARENT)
                            .frame(false),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(tr(
                            en,
                            "Chạy ngay + hiện output",
                            "Run now and show output",
                        ))
                        .clicked()
                    {
                        run_req = Some(s.clone());
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(tr(en, "Sửa", "Edit"))
                                    .size(10.0)
                                    .color(pal.primary_hover),
                            )
                            .fill(Color32::TRANSPARENT)
                            .frame(false),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        edit_req = Some(s.clone());
                    }
                });
            });
        }
        if let Some((id, on)) = toggle_req {
            let tid_bg = tid.clone();
            let uin_bg = self.user_uin.clone();
            let tx_bg = self.event_tx.clone();
            std::thread::spawn(move || {
                let db = crate::store::db_path_for_account(&uin_bg);
                let ok = crate::store::MessageStore::open(&db)
                    .and_then(|mut store| store.set_thread_script_enabled(id, on))
                    .is_ok();
                let _ = tx_bg.send(crate::gui::GuiEvent::ThreadScriptSaved {
                    thread_id: tid_bg,
                    close_editor: false,
                    ok,
                    toast: None,
                    logs: None,
                });
            });
        }
        if let Some(s) = edit_req {
            self.script_tab = 1;
            self.script_editing_id = Some(s.id);
            self.script_name_draft = s.name;
            self.script_trigger_draft = s.trigger;
            self.script_arg_draft = s.trigger_arg;
            self.script_code_draft = s.code;
            self.script_output.clear();
        }
        if let Some(id) = del_req {
            let tid_bg = tid.clone();
            let uin_bg = self.user_uin.clone();
            let tx_bg = self.event_tx.clone();
            std::thread::spawn(move || {
                let db = crate::store::db_path_for_account(&uin_bg);
                let ok = crate::store::MessageStore::open(&db)
                    .and_then(|mut store| store.delete_thread_script(id, &tid_bg))
                    .is_ok();
                let _ = tx_bg.send(crate::gui::GuiEvent::ThreadScriptSaved {
                    thread_id: tid_bg,
                    close_editor: false,
                    ok,
                    toast: Some(if ok {
                        tr(en, "Đã xóa script", "Script deleted").to_string()
                    } else {
                        tr(en, "⚠️ Xóa script thất bại", "⚠️ Failed to delete script").to_string()
                    }),
                    logs: None,
                });
            });
        }
        if let Some(s) = run_req {
            let uin_bg = self.user_uin.clone();
            let snapshot = self.threads.clone();
            let tid_bg = tid.clone();
            let tx_bg = self.event_tx.clone();
            self.script_output =
                tr(en, "⏳ Đang chạy thử script…", "⏳ Running test script…").to_string();
            std::thread::spawn(move || {
                let db = crate::store::db_path_for_account(&uin_bg);
                let ev = crate::thread_script::ScriptEvent::test();
                let (output, outbox, toasts, is_group) =
                    match crate::thread_script::run_script(&db, &snapshot, &tid_bg, &s, &ev) {
                        Ok(out) => {
                            let is_group = snapshot
                                .iter()
                                .find(|t| t.id == tid_bg)
                                .map(|t| t.is_group)
                                .unwrap_or(false);
                            let mut shown = out.output.clone();
                            if !out.outbox.is_empty() {
                                shown.push_str(&if en {
                                    format!("\n📤 {} message(s) queued", out.outbox.len())
                                } else {
                                    format!("\n📤 {} tin đã xếp hàng gửi", out.outbox.len())
                                });
                            }
                            if shown.trim().is_empty() {
                                shown = tr(
                                    en,
                                    "(chạy xong, không có output)",
                                    "(finished with no output)",
                                )
                                .to_string();
                            }
                            (shown, out.outbox, out.toasts, is_group)
                        }
                        Err(e) => {
                            crate::thread_script::persist_error_log(
                                &db,
                                &tid_bg,
                                &s.name,
                                &e.to_string(),
                            );
                            (format!("❌ {e}"), Vec::new(), Vec::new(), false)
                        }
                    };
                let logs = crate::store::MessageStore::open_no_migrate(&db)
                    .map(|st| st.list_script_logs(&tid_bg, 30))
                    .unwrap_or_default();
                let _ = tx_bg.send(crate::gui::GuiEvent::ThreadScriptRunResult {
                    thread_id: tid_bg,
                    output,
                    outbox,
                    toasts,
                    is_group,
                    logs,
                });
            });
        }
        if !self.script_output.trim().is_empty() {
            ui.add_space(6.0);
            ui.label(
                RichText::new("Output").size(11.0).color(pal.text_primary).strong(),
            );
            ui.label(
                RichText::new(self.script_output.clone())
                    .size(11.0)
                    .color(pal.text_secondary),
            );
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(tr(en, "Log chạy", "Run log"))
                    .size(11.0)
                    .color(pal.text_primary)
                    .strong(),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(tr(en, "Xóa log", "Clear log"))
                                .size(10.0)
                                .color(pal.text_muted),
                        )
                        .fill(Color32::TRANSPARENT)
                        .frame(false),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    let tid_bg = tid.clone();
                    let uin_bg = self.user_uin.clone();
                    let tx_bg = self.event_tx.clone();
                    std::thread::spawn(move || {
                        let db = crate::store::db_path_for_account(&uin_bg);
                        let ok = crate::store::MessageStore::open(&db)
                            .and_then(|mut store| store.clear_script_logs(&tid_bg))
                            .is_ok();
                        let _ = tx_bg.send(crate::gui::GuiEvent::ThreadScriptSaved {
                            thread_id: tid_bg,
                            close_editor: false,
                            ok,
                            toast: Some(
                                tr(en, "Đã xóa log script", "Script log cleared").to_string(),
                            ),
                            logs: Some(Vec::new()),
                        });
                    });
                }
            });
        });
        let logs = self.script_logs_cache.get(&tid).cloned().unwrap_or_default();
        if logs.is_empty() {
            ui.label(
                RichText::new(tr(en, "Chưa có log.", "No logs yet."))
                    .size(11.0)
                    .color(pal.text_muted),
            );
        } else {
            for l in logs.iter().take(30) {
                let icon = if l.level == "error" { "❌" } else { "·" };
                let line = format!("{} [{}] {}", icon, l.name, l.msg);
                let preview: String = line.chars().take(120).collect();
                ui.label(
                    RichText::new(preview).size(10.5).color(if l.level == "error" {
                        Color32::from_rgb(200, 90, 90)
                    } else {
                        pal.text_muted
                    }),
                );
            }
        }
    }

    /// Editor soạn script: tên + trigger + code + nút Lưu/Chạy thử/Xóa.
    fn render_script_editor(&mut self, ui: &mut egui::Ui, pal: &ThemePalette, thread_id: &str) {
        let en = self.is_en();
        let tid = thread_id.to_string();
        ui.label(
            RichText::new(if self.script_editing_id.is_some() {
                tr(en, "Sửa script", "Edit script")
            } else {
                tr(en, "Script mới", "New script")
            })
            .size(12.0)
            .color(pal.text_primary)
            .strong(),
        );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(tr(en, "Tên", "Name"))
                    .size(11.0)
                    .color(pal.text_secondary),
            );
            ui.add(
                egui::TextEdit::singleline(&mut self.script_name_draft)
                    .hint_text(tr(en, "vd. tổng-hợp-ngày", "e.g. daily-summary"))
                    .desired_width(ui.available_width())
                    .margin(Margin::symmetric(6.0, 3.0)),
            );
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("Trigger").size(11.0).color(pal.text_secondary));
            egui::ComboBox::from_id_salt("script_trigger_combo")
                .selected_text(self.script_trigger_draft.clone())
                .show_ui(ui, |ui| {
                    for opt in ["manual", "on_message", "on_interval", "on_keyword"] {
                        ui.selectable_value(
                            &mut self.script_trigger_draft,
                            opt.to_string(),
                            opt,
                        );
                    }
                });
            if self.script_trigger_draft == "on_interval"
                || self.script_trigger_draft == "on_keyword"
            {
                ui.add(
                    egui::TextEdit::singleline(&mut self.script_arg_draft)
                        .hint_text(if self.script_trigger_draft == "on_interval" {
                            tr(en, "phút (vd. 60)", "minutes (e.g. 60)")
                        } else {
                            tr(en, "từ khóa (vd. deadline)", "keyword (e.g. deadline)")
                        })
                        .desired_width(90.0)
                        .margin(Margin::symmetric(6.0, 3.0)),
                );
            }
        });
        if self.script_trigger_draft.starts_with("on_interval_") {
            ui.label(
                RichText::new(tr(
                    en,
                    "Gợi ý: dùng Trigger = on_interval + ô phút bên cạnh.",
                    "Tip: use Trigger = on_interval + the minutes box next to it.",
                ))
                    .size(10.0)
                    .color(pal.text_muted),
            );
        }
        ui.add_space(4.0);
        let code_resp = ui.add(
            egui::TextEdit::multiline(&mut self.script_code_draft)
                .hint_text("// rhai: get_messages(thread_id, 50), thread_stats(thread_id), kv_get/kv_set, send_queued(thread_id, text), toast(msg), log(msg)")
                .desired_rows(12)
                .desired_width(f32::INFINITY)
                .code_editor()
                .margin(Margin::symmetric(6.0, 4.0)),
        );
        let _ = code_resp;
        ui.add_space(4.0);
        let mut save_req = false;
        let mut test_req = false;
        ui.horizontal(|ui| {
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(tr(en, "💾 Lưu", "💾 Save"))
                            .size(11.0)
                            .color(pal.primary_hover),
                    )
                    .fill(pal.soft_tint(pal.primary))
                    .stroke(Stroke::new(1.0_f32, pal.soft_stroke(pal.primary)))
                    .rounding(Rounding::same(6.0)),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                save_req = true;
            }
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(tr(en, "▶ Chạy thử", "▶ Test run"))
                            .size(11.0)
                            .color(pal.primary_hover),
                    )
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .rounding(Rounding::same(6.0)),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                test_req = true;
            }
            if self.script_editing_id.is_some()
                && ui
                    .add(
                        egui::Button::new(
                            RichText::new(format!("{} {}", lucide::X, tr(en, "Xóa", "Delete")))
                                .size(11.0)
                                .color(pal.text_muted),
                        )
                        .fill(Color32::TRANSPARENT)
                        .frame(false),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
            {
                if let Some(id) = self.script_editing_id {
                    let tid_bg = tid.clone();
                    let uin_bg = self.user_uin.clone();
                    let tx_bg = self.event_tx.clone();
                    std::thread::spawn(move || {
                        let db = crate::store::db_path_for_account(&uin_bg);
                        let ok = crate::store::MessageStore::open(&db)
                            .and_then(|mut store| store.delete_thread_script(id, &tid_bg))
                            .is_ok();
                        let _ = tx_bg.send(crate::gui::GuiEvent::ThreadScriptSaved {
                            thread_id: tid_bg,
                            close_editor: true,
                            ok,
                            toast: Some(
                                tr(en, "Đã xóa script", "Script deleted").to_string(),
                            ),
                            logs: None,
                        });
                    });
                } else {
                    self.script_tab = 0;
                    self.script_editing_id = None;
                }
            }
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(tr(en, "← Danh sách", "← List"))
                            .size(11.0)
                            .color(pal.text_muted),
                    )
                    .fill(Color32::TRANSPARENT)
                    .frame(false),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                self.script_tab = 0;
                self.script_editing_id = None;
            }
        });
        if save_req {
            if self.script_name_draft.trim().is_empty() {
                self.show_toast(tr(
                    en,
                    "⚠️ Nhập tên script trước khi lưu",
                    "⚠️ Enter a script name before saving",
                ));
            } else if self.script_code_draft.trim().is_empty() {
                self.show_toast(tr(
                    en,
                    "⚠️ Script rỗng — chưa lưu",
                    "⚠️ Script is empty — not saved",
                ));
            } else {
                let uin_bg = self.user_uin.clone();
                let tid_bg = tid.clone();
                let edit_id = self.script_editing_id;
                let s_name = self.script_name_draft.clone();
                let s_code = self.script_code_draft.clone();
                let s_trig = self.script_trigger_draft.clone();
                let s_arg = self.script_arg_draft.clone();
                let tx_bg = self.event_tx.clone();
                std::thread::spawn(move || {
                    let db = crate::store::db_path_for_account(&uin_bg);
                    let ok = crate::store::MessageStore::open(&db)
                        .map(|mut store| {
                            if let Some(id) = edit_id {
                                store
                                    .update_thread_script(
                                        id, &tid_bg, &s_name, &s_code, &s_trig, &s_arg, true,
                                    )
                                    .unwrap_or(false)
                            } else {
                                store
                                    .save_thread_script(
                                        &tid_bg, &s_name, &s_code, &s_trig, &s_arg, true,
                                    )
                                    .map(|new_id| new_id > 0)
                                    .unwrap_or(false)
                            }
                        })
                        .unwrap_or(false);
                    let _ = tx_bg.send(crate::gui::GuiEvent::ThreadScriptSaved {
                        thread_id: tid_bg,
                        close_editor: ok,
                        ok,
                        toast: Some(if ok {
                            tr(en, "Đã lưu script", "Script saved").to_string()
                        } else {
                            tr(
                                en,
                                "⚠️ Lưu thất bại (lỗi DB)",
                                "⚠️ Failed to save (DB error)",
                            )
                            .to_string()
                        }),
                        logs: None,
                    });
                });
            }
        }
        if test_req {
            let uin_bg = self.user_uin.clone();
            let snapshot = self.threads.clone();
            let tid_bg = tid.clone();
            let tx_bg = self.event_tx.clone();
            let probe = crate::thread_script::ThreadScript {
                id: self.script_editing_id.unwrap_or(0),
                thread_id: tid.clone(),
                name: if self.script_name_draft.trim().is_empty() {
                    tr(en, "chạy-thử", "test-run").to_string()
                } else {
                    self.script_name_draft.clone()
                },
                code: self.script_code_draft.clone(),
                trigger: self.script_trigger_draft.clone(),
                trigger_arg: self.script_arg_draft.clone(),
                enabled: true,
                created_at: 0,
                updated_at: 0,
            };
            self.script_output =
                tr(en, "⏳ Đang chạy thử script…", "⏳ Running test script…").to_string();
            std::thread::spawn(move || {
                let db = crate::store::db_path_for_account(&uin_bg);
                let ev = crate::thread_script::ScriptEvent::test();
                let (output, outbox, toasts, is_group) =
                    match crate::thread_script::run_script(&db, &snapshot, &tid_bg, &probe, &ev) {
                        Ok(out) => {
                            let is_group = snapshot
                                .iter()
                                .find(|t| t.id == tid_bg)
                                .map(|t| t.is_group)
                                .unwrap_or(false);
                            let mut shown = out.output.clone();
                            if !out.outbox.is_empty() {
                                shown.push_str(&if en {
                                    format!("\n📤 {} message(s) queued", out.outbox.len())
                                } else {
                                    format!("\n📤 {} tin đã xếp hàng gửi", out.outbox.len())
                                });
                            }
                            if shown.trim().is_empty() {
                                shown = tr(
                                    en,
                                    "(chạy xong, không có output)",
                                    "(finished with no output)",
                                )
                                .to_string();
                            }
                            (shown, out.outbox, out.toasts, is_group)
                        }
                        Err(e) => {
                            crate::thread_script::persist_error_log(
                                &db,
                                &tid_bg,
                                &probe.name,
                                &e.to_string(),
                            );
                            (format!("❌ {e}"), Vec::new(), Vec::new(), false)
                        }
                    };
                let logs = crate::store::MessageStore::open_no_migrate(&db)
                    .map(|st| st.list_script_logs(&tid_bg, 30))
                    .unwrap_or_default();
                let _ = tx_bg.send(crate::gui::GuiEvent::ThreadScriptRunResult {
                    thread_id: tid_bg,
                    output,
                    outbox,
                    toasts,
                    is_group,
                    logs,
                });
            });
        }
        if !self.script_output.trim().is_empty() {
            ui.add_space(6.0);
            ui.label(
                RichText::new("Output").size(11.0).color(pal.text_primary).strong(),
            );
            ui.label(
                RichText::new(self.script_output.clone())
                    .size(11.0)
                    .color(pal.text_secondary),
            );
        }
    }

}

/// Highlight the exact resolved row and optionally center it in the message viewport.
fn render_quote_target(ui: &egui::Ui, rect: egui::Rect, scroll_pending: bool, color: Color32) {
    ui.painter().rect_stroke(
        rect.expand(2.0),
        Rounding::same(8.0),
        Stroke::new(2.0_f32, color),
    );
    if scroll_pending {
        ui.scroll_to_rect(rect, Some(Align::Center));
    }
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(100));
}


#[derive(Debug, Clone)]
pub(crate) struct MentionCandidate {
    pub id: String,
    pub name: String,
    pub avatar: Option<String>,
    pub role: String,
    pub is_all: bool,
}

pub(crate) fn extract_active_mention_query(text: &str) -> Option<(usize, &str)> {
    let at_idx = text.rfind('@')?;
    if at_idx > 0 {
        let prev_char = text[..at_idx].chars().next_back()?;
        if !prev_char.is_whitespace()
            && !matches!(prev_char, '(' | '[' | '{' | '"' | '\'' | '<' | '`')
        {
            return None;
        }
    }
    let after = &text[at_idx + 1..];
    if after.contains('\n') || after.contains('\r') || after.contains(';') {
        return None;
    }
    if after.split_whitespace().count() > 3 {
        return None;
    }
    Some((at_idx, after))
}

impl ZaloGuiApp {
    /// Drain tracked mention targets matching `text` before dispatching an outbound group send.
    pub(super) fn take_composer_mentions_for_send(
        &mut self,
        text: &str,
        is_group: bool,
    ) -> Vec<crate::chat::MentionTarget> {
        let taken = std::mem::take(&mut self.composer_mention_targets);
        if !is_group || taken.is_empty() || !text.contains('@') {
            return Vec::new();
        }
        let resolved = crate::chat::resolve_outgoing_mentions(text, &taken);
        if resolved.is_empty() {
            Vec::new()
        } else {
            taken
        }
    }

    /// Replace the active `@query` under the composer cursor with `cand` and record its UID.
    pub(super) fn apply_chosen_mention(
        &mut self,
        ctx: &egui::Context,
        composer_id: Id,
        thread_id: &str,
        fallback_cursor_char: Option<usize>,
        cand: MentionCandidate,
    ) -> bool {
        let live_cursor_char = egui::TextEdit::load_state(ctx, composer_id)
            .and_then(|st| st.cursor.char_range())
            .map(|r| r.primary.index)
            .or(fallback_cursor_char);
        let Some((new_text, new_cursor_char)) =
            replace_active_mention_in_text(&self.input_message, live_cursor_char, &cand.name)
        else {
            return false;
        };
        self.input_message = new_text;
        if !cand.id.trim().is_empty() && !cand.name.trim().is_empty() {
            let exists = self
                .composer_mention_targets
                .iter()
                .any(|m| m.uid == cand.id && m.name == cand.name);
            if !exists {
                self.composer_mention_targets.push(crate::chat::MentionTarget {
                    uid: cand.id,
                    name: cand.name,
                });
            }
        }
        if let Some(mut st) = egui::TextEdit::load_state(ctx, composer_id) {
            let cc = egui::text::CCursor::new(new_cursor_char);
            st.cursor
                .set_char_range(Some(egui::text::CCursorRange::one(cc)));
            st.store(ctx, composer_id);
        }
        self.composer_mention_selected = 0;
        self.dismissed_mention_suggest_for.clear();
        self.composer_focus_pending = true;
        ctx.memory_mut(|m| m.request_focus(composer_id));
        let _ = self.sync_active_composer_for_thread(thread_id);
        true
    }

    /// Start microphone recording bound strictly to `(self.user_uin, thread_id)`.
    pub(super) fn toggle_voice_recording(&mut self, thread_id: &str, is_group: bool, thread_name: &str) {
        if self.voice_recorder.is_some() {
            return;
        }
        let en = self.is_en();
        let dest = crate::gui::compose_state::RecordingDestination {
            account_uin: self.user_uin.clone(),
            thread_id: thread_id.to_string(),
            is_group,
            thread_name: thread_name.to_string(),
        };
        match crate::audio::VoiceRecorder::start() {
            Ok(rec) => {
                self.voice_recorder = Some((dest, rec));
                self.show_toast(tr(
                    en,
                    "🔴 Đang thu — bấm Gửi thoại để gửi, X để hủy",
                    "🔴 Recording — click Send voice to send, X to cancel",
                ));
            }
            Err(e) => {
                self.show_toast(format!(
                    "{}: {e}",
                    tr(en, "Không thu được", "Could not start recording")
                ));
            }
        }
    }

    /// Stop recording, capture raw 16 kHz PCM without blocking the UI thread, and offload
    /// AAC/MP3 encoding + upload to the worker bound to `RecordingDestination`.
    pub(super) fn finish_voice_recording(&mut self) {
        let Some((dest, rec)) = self.voice_recorder.take() else {
            return;
        };
        let en = self.is_en();
        match rec.stop_pcm() {
            Ok(pcm) => {
                self.show_toast(if en {
                    format!(
                        "⏳ Sending voice message to {} ({}s)…",
                        dest.thread_name, pcm.duration_secs
                    )
                } else {
                    format!(
                        "⏳ Đang gửi thoại tới {} ({}s)…",
                        dest.thread_name, pcm.duration_secs
                    )
                });
                let op_id = self.compose.alloc_op_id();
                match WORKER_TX.get() {
                    Some(tx) => {
                        if tx
                            .send(WorkerCmd::SendVoicePcm {
                                account_uin: dest.account_uin,
                                to_id: dest.thread_id,
                                is_group: dest.is_group,
                                samples: pcm.samples,
                                duration_secs: pcm.duration_secs,
                                op_id,
                            })
                            .is_err()
                        {
                            self.show_toast(tr(
                                en,
                                "Không gửi được thoại: kênh worker đã đóng",
                                "Could not send voice message: worker channel closed",
                            ));
                        }
                    }
                    None => {
                        self.show_toast(tr(
                            en,
                            "Không gửi được thoại: worker chưa sẵn sàng",
                            "Could not send voice message: worker not ready",
                        ));
                    }
                }
            }
            Err(e) => {
                self.show_toast(if en {
                    format!("Could not stop voice recording: {e}")
                } else {
                    format!("Chưa gửi được tin nhắn thoại: {e}")
                });
            }
        }
    }

    pub(super) fn render_mention_suggestion_popover(
        &mut self,
        ctx: &egui::Context,
        composer_rect: Rect,
        candidates: &[MentionCandidate],
        selected_idx: usize,
        pal: &ThemePalette,
    ) -> Option<MentionCandidate> {
        if candidates.is_empty() {
            return None;
        }
        let en = self.is_en();

        let max_visible = 6;
        let item_h = 36.0_f32;
        let header_h = 28.0_f32;
        let footer_h = 24.0_f32;
        let visible_items = candidates.len().min(max_visible);
        let content_h = (visible_items as f32 * item_h) + header_h + footer_h + 16.0;
        let raw_comp_w = composer_rect.width();
        let popover_w = if raw_comp_w.is_finite() {
            raw_comp_w.clamp(280.0, 380.0_f32.max(280.0))
        } else {
            320.0
        };
        let pos = Pos2::new(
            composer_rect.left() + 8.0,
            (composer_rect.top() - content_h - 4.0).max(48.0),
        );

        let mut chosen = None;

        egui::Area::new(Id::new("zalo_composer_mention_popover"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(if pal.is_dark {
                        Color32::from_rgb(33, 37, 43)
                    } else {
                        Color32::WHITE
                    })
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .rounding(Rounding::same(10.0))
                    .shadow(egui::epaint::Shadow {
                        offset: Vec2::new(0.0, -4.0),
                        blur: 16.0,
                        spread: 0.0,
                        color: Color32::from_black_alpha(if pal.is_dark { 120 } else { 35 }),
                    })
                    .inner_margin(Margin::symmetric(10.0, 8.0))
                    .show(ui, |ui| {
                        ui.set_width(popover_w - 20.0);

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(tr(
                                    en,
                                    "👥  NHẮC ĐẾN THÀNH VIÊN (@mention)",
                                    "👥  MENTION MEMBER (@mention)",
                                ))
                                    .size(11.0)
                                    .color(pal.primary)
                                    .strong(),
                            );
                        });
                        ui.add_space(4.0);
                        ui.separator();
                        ui.add_space(2.0);

                        let scroll_max_h = (visible_items as f32 * item_h) + 2.0;
                        egui::ScrollArea::vertical()
                            .id_salt("mention_candidates_scroll")
                            .max_height(scroll_max_h)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                for (idx, cand) in candidates.iter().enumerate() {
                                    let is_sel = idx == selected_idx;
                                    let (row_rect, row_resp) = ui.allocate_exact_size(
                                        Vec2::new(ui.available_width(), item_h),
                                        Sense::click(),
                                    );

                                    if is_sel || row_resp.hovered() {
                                        ui.painter().rect_filled(
                                            row_rect,
                                            Rounding::same(6.0),
                                            if is_sel {
                                                pal.bg_selected
                                            } else {
                                                pal.bg_hover
                                            },
                                        );
                                    }

                                    let ava_center =
                                        Pos2::new(row_rect.left() + 18.0, row_rect.center().y);
                                    if cand.is_all {
                                        ui.painter().circle_filled(ava_center, 12.0, pal.primary);
                                        ui.painter().text(
                                            ava_center,
                                            egui::Align2::CENTER_CENTER,
                                            "@",
                                            FontId::proportional(12.0),
                                            Color32::WHITE,
                                        );
                                    } else {
                                        paint_user_avatar(
                                            ui.painter(),
                                            ava_center,
                                            12.0,
                                            &cand.name,
                                            false,
                                            cand.avatar.as_deref(),
                                            &self.sticker_textures,
                                            &mut self.loading_stickers,
                                        );
                                    }

                                    let name_left = row_rect.left() + 38.0;
                                    let name_text = if cand.is_all {
                                        "@All".to_string()
                                    } else {
                                        truncate_chars(&cand.name, 24).to_string()
                                    };
                                    ui.painter().text(
                                        Pos2::new(name_left, row_rect.center().y),
                                        egui::Align2::LEFT_CENTER,
                                        name_text,
                                        FontId::proportional(13.0),
                                        if is_sel {
                                            pal.primary
                                        } else {
                                            pal.text_primary
                                        },
                                    );

                                    if !cand.role.is_empty() {
                                        let role_str = match cand.role.as_str() {
                                            "creator" | "Trưởng nhóm" => {
                                                tr(en, "Trưởng nhóm", "Owner")
                                            }
                                            "admin" | "Phó nhóm" => tr(en, "Phó nhóm", "Admin"),
                                            other => other,
                                        };
                                        let role_col = match cand.role.as_str() {
                                            "creator" | "Trưởng nhóm" => {
                                                Color32::from_rgb(234, 179, 8)
                                            }
                                            "admin" | "Phó nhóm" => pal.primary,
                                            _ => pal.text_muted,
                                        };
                                        ui.painter().text(
                                            Pos2::new(row_rect.right() - 8.0, row_rect.center().y),
                                            egui::Align2::RIGHT_CENTER,
                                            role_str,
                                            FontId::proportional(11.0),
                                            role_col,
                                        );
                                    }

                                    if row_resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
                                    {
                                        chosen = Some(cand.clone());
                                    }
                                }
                            });

                        ui.add_space(4.0);
                        ui.separator();
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(tr(
                                en,
                                "↑↓ duyệt · Enter/Tab chèn · Esc huỷ",
                                "↑↓ navigate · Enter/Tab insert · Esc cancel",
                            ))
                                .size(10.5)
                                .color(pal.text_muted),
                        );
                    });
            });

        chosen
    }

    fn resolve_mention_profile(
        &self,
        thread_id: &str,
        is_group: bool,
        msg: &ChatMessage,
        mention_name: &str,
    ) -> MentionProfileSheet {
        let clean_name = mention_name.trim().trim_start_matches('@').trim();
        let mut uid = String::new();
        let mut name = clean_name.to_string();
        let mut avatar: Option<String> = None;
        let mut role_kind = String::new();

        let raw_mentions = msg.wire_ref.fields.get("mentions").or_else(|| {
            msg.history_source
                .as_ref()
                .and_then(|s| s.pointer("/meta/mentionsList"))
        });
        if let Some(raw) = raw_mentions {
            let parsed_vec: Option<Vec<serde_json::Value>> = match raw {
                serde_json::Value::Array(a) => Some(a.clone()),
                serde_json::Value::String(s) => serde_json::from_str(s).ok(),
                _ => None,
            };
            if let Some(list) = parsed_vec {
                let utf16: Vec<u16> = msg.text.encode_utf16().collect();
                let stripped_caption = crate::chat::strip_photo_prefix_tag(&msg.text);
                let alt_utf16: Option<Vec<u16>> = (stripped_caption != msg.text)
                    .then(|| stripped_caption.encode_utf16().collect());
                let matches_name = |buf: &[u16], p: usize, l: usize| -> bool {
                    buf.get(p..p.saturating_add(l))
                        .and_then(|slice| String::from_utf16(slice).ok())
                        .is_some_and(|sub| {
                            sub.trim()
                                .trim_start_matches('@')
                                .trim()
                                .eq_ignore_ascii_case(clean_name)
                        })
                };
                for item in list {
                    let item_uid = item
                        .get("uid")
                        .or_else(|| item.get("userId"))
                        .and_then(|v| {
                            v.as_str()
                                .map(str::to_string)
                                .or_else(|| v.as_u64().map(|n| n.to_string()))
                        })
                        .unwrap_or_default();
                    if item_uid.is_empty() {
                        continue;
                    }
                    let pos = item
                        .get("pos")
                        .and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
                        .map(|n| n as usize);
                    let len = item
                        .get("len")
                        .and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
                        .map(|n| n as usize);
                    if let (Some(p), Some(l)) = (pos, len) {
                        if matches_name(&utf16, p, l)
                            || alt_utf16.as_deref().is_some_and(|b| matches_name(b, p, l))
                        {
                            uid = item_uid;
                            break;
                        }
                    }
                }
            }
        }

        if uid.is_empty() {
            for (k, v) in &msg.resolved_mention_uids {
                let k_clean = k.trim().trim_start_matches('@').trim();
                if k_clean.eq_ignore_ascii_case(clean_name) && !v.is_empty() {
                    uid = v.clone();
                    break;
                }
            }
        }

        if let Some(members) = self.group_members_map.get(thread_id) {
            let found = if !uid.is_empty() {
                members.iter().find(|m| m.id == uid)
            } else {
                members
                    .iter()
                    .find(|m| m.name.trim().eq_ignore_ascii_case(clean_name))
            };
            if let Some(gm) = found {
                if uid.is_empty() {
                    uid = gm.id.clone();
                }
                if !gm.name.trim().is_empty() {
                    name = gm.name.trim().to_string();
                }
                if avatar.is_none() {
                    avatar = gm.avatar.clone().filter(|a| !a.is_empty());
                }
                role_kind = gm.role.clone();
            }
        }

        if let Some(thread) = self.threads.iter().find(|t| t.id == thread_id) {
            let members = &thread.presentation.members;
            let found = if !uid.is_empty() {
                members.iter().find(|m| m.id == uid)
            } else {
                members
                    .iter()
                    .find(|m| m.name.trim().eq_ignore_ascii_case(clean_name))
            };
            if let Some(gm) = found {
                if uid.is_empty() {
                    uid = gm.id.clone();
                }
                if avatar.is_none() {
                    avatar = gm.avatar.clone().filter(|a| !a.is_empty());
                }
                if role_kind.is_empty() {
                    role_kind = gm.role.clone();
                }
            }

            if uid.is_empty() && msg.sender.trim().eq_ignore_ascii_case(clean_name) {
                if msg.is_outgoing {
                    uid = self.user_uin.clone();
                } else if let Some(sid) = crate::chat::sidebar_sender_id(msg) {
                    uid = sid;
                }
            }

            if uid.is_empty()
                && msg
                    .reply_to_sender
                    .as_deref()
                    .is_some_and(|s| s.trim().eq_ignore_ascii_case(clean_name))
            {
                if let Some(rid) = msg.reply_to_id.as_deref() {
                    if let Some(q) = thread.messages.iter().find(|candidate| {
                        crate::message_navigation::message_matches_reference(candidate, rid)
                    }) {
                        if q.is_outgoing {
                            uid = self.user_uin.clone();
                        } else if let Some(sid) = crate::chat::sidebar_sender_id(q) {
                            uid = sid;
                        }
                    }
                }
            }
        }

        if let Some(th) = self.threads.iter().find(|th| {
            !th.is_group
                && ((!uid.is_empty() && th.id == uid)
                    || (uid.is_empty() && th.name.trim().eq_ignore_ascii_case(clean_name)))
        }) {
            if uid.is_empty() {
                uid = th.id.clone();
            }
            if avatar.is_none() {
                avatar = th.avatar.clone().filter(|a| !a.is_empty());
            }
        }

        if let Some(fp) = self.feed_friend_profiles.iter().find(|fp| {
            (!uid.is_empty() && fp.uid == uid)
                || (uid.is_empty()
                    && (fp.display_name.trim().eq_ignore_ascii_case(clean_name)
                        || fp.zalo_name.trim().eq_ignore_ascii_case(clean_name)))
        }) {
            if uid.is_empty() {
                uid = fp.uid.clone();
            }
            if avatar.is_none() && !fp.avatar_url.is_empty() {
                avatar = Some(fp.avatar_url.clone());
            }
        }

        if (!self.user_uin.is_empty() && uid == self.user_uin)
            || (uid.is_empty()
                && !self.user_name.is_empty()
                && self.user_name.trim().eq_ignore_ascii_case(clean_name))
        {
            if uid.is_empty() {
                uid = self.user_uin.clone();
            }
            if avatar.is_none() {
                avatar = self.user_avatar.clone();
            }
        }

        let is_friend = !uid.is_empty()
            && self
                .friend_status_map
                .get(&uid)
                .is_some_and(|st| *st == crate::chat::FriendshipStatus::Friend);

        let en = self.is_en();
        let role_label = match role_kind.as_str() {
            "creator" | "Trưởng nhóm" => tr(en, "Trưởng nhóm", "Owner").to_string(),
            "admin" | "Phó nhóm" => tr(en, "Phó nhóm", "Admin").to_string(),
            "member" => tr(en, "Thành viên nhóm", "Group member").to_string(),
            _ if !uid.is_empty() && uid == self.user_uin => {
                tr(en, "Tài khoản của bạn", "Your account").to_string()
            }
            _ if is_friend => tr(en, "Bạn bè", "Friend").to_string(),
            _ if is_group => tr(en, "Thành viên nhóm", "Group member").to_string(),
            _ => tr(en, "Người dùng Zalo", "Zalo user").to_string(),
        };

        MentionProfileSheet {
            uid,
            name,
            avatar,
            role_label,
            role_kind,
            is_group_context: is_group,
        }
    }

    // ── Chat Folders (WaveA3) ─────────────────────────────────────
    /// `true` khi thread lọt qua rule của folder đang active ("": mọi thread).
    pub(super) fn thread_passes_active_folder(&self, t: &crate::chat::Thread) -> bool {
        let name = self.settings.active_chat_folder.trim();
        if name.is_empty() {
            return true;
        }
        let Some(f) = self.settings.chat_folders.iter().find(|f| f.name == name) else {
            return true;
        };
        self.thread_matches_folder(t, f)
    }

    /// Rule match thuần (test được): label/direct/group/unread/thread_ids.
    /// Rỗng rule (`is_empty_rule`) = mọi thread.
    pub(super) fn thread_matches_folder(
        &self,
        t: &crate::chat::Thread,
        f: &crate::gui::ChatFolder,
    ) -> bool {
        if f.is_empty_rule() {
            return true;
        }
        if !f.thread_ids.is_empty() && f.thread_ids.iter().any(|id| id == &t.id) {
            return true;
        }
        if f.only_direct && t.is_group {
            return false;
        }
        if f.only_groups && !t.is_group {
            return false;
        }
        if f.only_unread && self.unread_counts.get(&t.id).copied().unwrap_or(0) == 0 {
            return false;
        }
        if !f.matches_label(&t.id, &self.settings.thread_labels) {
            return false;
        }
        // Có ít nhất 1 rule loại trừ pass → lọt.
        f.only_direct || f.only_groups || f.only_unread || !f.labels.is_empty()
    }

    /// Tổng unread của mọi thread lọt folder (badge trên tab).
    pub(super) fn folder_unread_count(&self, f: &crate::gui::ChatFolder) -> usize {
        self.threads
            .iter()
            .filter(|t| self.thread_matches_folder(t, f))
            .map(|t| self.unread_counts.get(&t.id).copied().unwrap_or(0))
            .sum()
    }

    /// 1 chip tab folder: tên + badge unread. Trả `true` khi được bấm.
    pub(super) fn folder_tab_chip(
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        name: &str,
        unread: usize,
        active: bool,
    ) -> bool {
        let label = if unread > 0 {
            format!("{name} ({unread})")
        } else {
            name.to_string()
        };
        let (rect, resp) = ui.allocate_exact_size(
            Vec2::new(
                ui.fonts(|f| {
                    f.layout_no_wrap(
                        label.clone(),
                        FontId::proportional(12.0),
                        pal.text_primary,
                    )
                    .size()
                    .x
                }) + 20.0,
                24.0,
            ),
            Sense::click(),
        );
        let bg = if active {
            pal.soft_tint(pal.primary)
        } else if resp.hovered() {
            pal.bg_hover
        } else {
            pal.bg_input
        };
        ui.painter().rect_filled(rect, Rounding::same(12.0), bg);
        if active {
            ui.painter().rect_stroke(
                rect,
                Rounding::same(12.0),
                Stroke::new(1.0_f32, pal.soft_stroke(pal.primary)),
            );
        }
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            FontId::proportional(12.0),
            if active {
                pal.primary_hover
            } else {
                pal.text_secondary
            },
        );
        resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
    }
    // ── Message reminders (WaveA1) ──────────────────────────────────
    /// Mở picker nhanh sau menu "Nhắc tôi về tin này".
    pub(super) fn open_remind_picker(&mut self, thread_id: &str, m: &crate::chat::ChatMessage) {
        let preview: String = m.text.chars().take(140).collect();
        let preview = if preview.trim().is_empty() {
            self.t("[Tin nhắn không có text]", "[Non-text message]")
                .to_string()
        } else {
            preview
        };
        self.remind_pick_msg = Some((thread_id.to_string(), m.id.clone(), preview));
        self.remind_custom_open = false;
        self.remind_custom_input.clear();
        self.refresh_draft_reminder_cache();
    }

    /// Lưu 1 reminder vào SQLite (gọi từ picker/modal). Trả `Ok(())` hoặc message lỗi.
    pub(super) fn save_reminder_at(&mut self, due_at: i64) -> Result<(), String> {
        let en = self.is_en();
        let (thread_id, msg_id, preview) = match self.remind_pick_msg.clone() {
            Some(v) => v,
            None => {
                return Err(
                    tr(en, "Chưa chọn tin nhắn để nhắc", "No message selected to remind").into(),
                );
            }
        };
        let now_sec = crate::login::unix_now() as i64;
        let db = crate::store::db_path_for_account(&self.user_uin);
        match crate::store::MessageStore::open(&db) {
            Ok(mut st) => match st.add_reminder(&thread_id, &msg_id, due_at, &preview, now_sec) {
                Ok(_) => {
                    self.remind_pick_msg = None;
                    self.remind_custom_open = false;
                    self.remind_custom_input.clear();
                    self.refresh_draft_reminder_cache();
                    self.show_toast(format!(
                        "{} {}",
                        tr(en, "⏰ Sẽ nhắc lại lúc", "⏰ Will remind at"),
                        crate::scheduler::format_reminder_time(due_at, now_sec)
                    ));
                    Ok(())
                }
                Err(e) => Err(e.to_string()),
            },
            Err(e) => Err(e.to_string()),
        }
    }

    /// Render picker nhanh + modal quản lý reminder. Gọi cuối `render_chat_workspace`.
    pub(super) fn render_reminder_ui(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        let en = self.is_en();
        if !self.reminder_due_pending.is_empty() {
            let items = self.reminder_due_pending.clone();
            let first = &items[0];
            let preview: String = first.text_preview.chars().take(90).collect();
            let extra = if items.len() > 1 {
                if en {
                    format!(" (+{} more)", items.len() - 1)
                } else {
                    format!(" (+{} nhắc khác)", items.len() - 1)
                }
            } else {
                String::new()
            };
            let screen = ctx.screen_rect();
            egui::Area::new(egui::Id::new("reminder_due_banner"))
                .order(egui::Order::Foreground)
                .fixed_pos(Pos2::new(
                    (screen.right() - 360.0).max(80.0),
                    screen.bottom() - 92.0,
                ))
                .show(ctx, |ui| {
                    egui::Frame::none()
                        .fill(pal.bg_elevated)
                        .stroke(Stroke::new(1.0_f32, pal.primary))
                        .rounding(Rounding::same(10.0))
                        .inner_margin(Margin::symmetric(12.0, 8.0))
                        .show(ui, |ui| {
                            ui.set_min_width(320.0);
                            ui.label(
                                RichText::new(format!(
                                    "{}: {preview}{extra}",
                                    tr(en, "⏰ Nhắc tin", "⏰ Reminder")
                                ))
                                    .size(12.5)
                                    .color(pal.text_primary)
                                    .strong(),
                            );
                            ui.horizontal(|ui| {
                                let jump_label = if items.len() > 1 {
                                    if en {
                                        format!("View now ({})", items.len())
                                    } else {
                                        format!("Xem ngay ({} nhắc)", items.len())
                                    }
                                } else {
                                    tr(en, "Xem ngay", "View now").to_string()
                                };
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(jump_label)
                                                .size(12.0)
                                                .color(Color32::WHITE),
                                        )
                                        .fill(pal.primary)
                                        .rounding(Rounding::same(6.0)),
                                    )
                                    .clicked()
                                {
                                    let (tid, mid) =
                                        (first.thread_id.clone(), first.msg_id.clone());
                                    self.jump_to_reminder(&tid, &mid);
                                }
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(tr(en, "Để sau", "Later"))
                                                .size(12.0)
                                                .color(pal.text_secondary),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    self.reminder_due_pending.clear();
                                }
                            });
                        });
                });
        }
        let mut save_at: Option<i64> = None;
        let mut save_err: Option<String> = None;
        let now_sec = crate::login::unix_now() as i64;
        if let Some((tid, mid, preview)) = self.remind_pick_msg.clone() {
            egui::Window::new(tr(
                en,
                "⏰ Nhắc tôi về tin này",
                "⏰ Remind me about this message",
            ))
                .id(egui::Id::new("remind_picker"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.set_min_width(300.0);
                    ui.label(
                        RichText::new(format!("“{}”", preview.chars().take(80).collect::<String>()))
                            .size(12.5)
                            .color(pal.text_primary)
                            .italics(),
                    );
                    ui.add_space(6.0);
                    let quick: [(&str, i64); 4] = [
                        (tr(en, "+15 phút", "+15 min"), now_sec + 15 * 60),
                        (tr(en, "+1 giờ", "+1 hour"), now_sec + 3600),
                        (
                            tr(en, "Tối nay (21:00)", "Tonight (21:00)"),
                            crate::scheduler::parse_custom_schedule_input("21:00", now_sec)
                                .unwrap_or(now_sec + 3 * 3600),
                        ),
                        (
                            tr(en, "Mai 8h", "Tomorrow 08:00"),
                            crate::scheduler::parse_custom_schedule_input(
                                "08:00",
                                now_sec + 86_400,
                            )
                            .unwrap_or(now_sec + 12 * 3600),
                        ),
                    ];
                    for (label, ts) in quick {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(format!(
                                        "{label} · {}",
                                        crate::scheduler::format_schedule_time(ts)
                                    ))
                                    .size(13.0)
                                    .color(pal.text_primary),
                                )
                                .min_size(Vec2::new(290.0, 28.0)),
                            )
                            .clicked()
                        {
                            save_at = Some(ts);
                        }
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(tr(en, "Tuỳ chọn:", "Custom:"))
                                .size(12.5)
                                .color(pal.text_secondary),
                        );
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut self.remind_custom_input)
                                .hint_text("08:00, +30m, 31/12 09:30…")
                                .desired_width(170.0),
                        );
                        let commit = resp.lost_focus()
                            && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if ui.button(tr(en, "Lưu", "Save")).clicked() || commit {
                            match crate::scheduler::parse_custom_schedule_input(
                                &self.remind_custom_input,
                                now_sec,
                            ) {
                                Ok(ts) => save_at = Some(ts),
                                Err(e) => save_err = Some(e),
                            }
                        }
                    });
                    if let Some(e) = save_err.clone() {
                        ui.label(RichText::new(e).size(12.0).color(Color32::from_rgb(239, 68, 68)));
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui
                            .button(tr(en, "Danh sách nhắc", "Reminders"))
                            .clicked()
                        {
                            self.reminder_modal_open = true;
                        }
                        if ui.button(tr(en, "Đóng", "Close")).clicked() {
                            self.remind_pick_msg = None;
                            self.remind_custom_open = false;
                        }
                    });
                    let _ = (tid, mid);
                });
        }
        if let Some(ts) = save_at {
            if let Err(e) = self.save_reminder_at(ts) {
                self.show_toast(format!("⚠️ {e}"));
            }
            let _ = ctx;
        }
        if self.reminder_modal_open {
            let mut close = false;
            let mut jump: Option<(String, String)> = None;
            let mut del: Option<i64> = None;
            let now_lbl = crate::login::unix_now() as i64;
            egui::Window::new(format!(
                "{} ({})",
                tr(en, "⏰ Tin cần nhắc", "⏰ Reminders"),
                self.reminder_items.len()
            ))
                .id(egui::Id::new("reminder_list_modal"))
                .collapsible(false)
                .resizable(true)
                .min_size(Vec2::new(380.0, 200.0))
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    if self.reminder_items.is_empty() {
                        ui.label(
                            RichText::new(tr(
                                en,
                                "Chưa có tin nào được nhắc. Chuột phải vào tin → “Nhắc tôi về tin này”.",
                                "No reminders yet. Right-click a message → “Remind me about this message”.",
                            ))
                                .size(12.5)
                                .color(pal.text_secondary),
                        );
                    } else {
                        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                            for r in self.reminder_items.clone() {
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.set_min_width(230.0);
                                        let pv: String =
                                            r.text_preview.chars().take(60).collect();
                                        ui.label(
                                            RichText::new(if pv.is_empty() {
                                                tr(en, "(không có text)", "(no text)").to_string()
                                            } else {
                                                pv
                                            })
                                            .size(12.5)
                                            .color(pal.text_primary)
                                            .strong(),
                                        );
                                        ui.label(
                                            RichText::new(crate::scheduler::format_reminder_time(
                                                r.due_at, now_lbl,
                                            ))
                                            .size(11.5)
                                            .color(pal.text_secondary),
                                        );
                                    });
                                    let view_rem_lbl = format!("{} {}", tr(en, "Xem nhắc hẹn", "View reminder"), r.text_preview);
                                    if crate::gui::theme::a11y_compact_button(
                                        ui,
                                        tr(en, "Xem", "View"),
                                        &view_rem_lbl,
                                        crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                    )
                                    .clicked()
                                    {
                                        jump = Some((r.thread_id.clone(), r.msg_id.clone()));
                                    }
                                    let del_rem_lbl = format!("{} {}", tr(en, "Xóa nhắc hẹn", "Delete reminder"), r.text_preview);
                                    if crate::gui::theme::a11y_compact_button(
                                        ui,
                                        tr(en, "🗑 Xoá", "🗑 Delete"),
                                        &del_rem_lbl,
                                        crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                    )
                                    .clicked()
                                    {
                                        del = Some(r.id);
                                    }
                                });
                                ui.separator();
                            }
                        });
                    }
                    ui.add_space(4.0);
                    if ui.button(tr(en, "Đóng", "Close")).clicked() {
                        close = true;
                    }
                });
            if let Some((tid, mid)) = jump {
                self.reminder_modal_open = false;
                self.jump_to_reminder(&tid, &mid);
            }
            if let Some(id) = del {
                let db = crate::store::db_path_for_account(&self.user_uin);
                if let Ok(mut st) = crate::store::MessageStore::open(&db) {
                    let _ = st.delete_reminder(id);
                }
                self.refresh_draft_reminder_cache();
            }
            if close {
                self.reminder_modal_open = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_thread_name_localizes_cloud_without_mutating_others() {
        assert_eq!(display_thread_name("Cloud của tôi", false), "Cloud của tôi");
        assert_eq!(display_thread_name("Cloud của tôi", true), "My Cloud");
        assert_eq!(
            display_thread_name("Cloud của tôi (Lưu trữ)", true),
            "My Cloud (Storage)"
        );
        assert_eq!(display_thread_name("Zalo Video", true), "Zalo Video");
    }

    #[test]
    fn localize_sidebar_preview_handles_you_prefix_recall_and_media() {
        assert_eq!(localize_sidebar_preview("xin chào", true, false), "Bạn: xin chào");
        assert_eq!(localize_sidebar_preview("xin chào", true, true), "You: xin chào");
        assert_eq!(localize_sidebar_preview("Bạn: ok", false, true), "You: ok");
        assert_eq!(
            localize_sidebar_preview("[Tin nhắn đã thu hồi]", false, true),
            "[Message recalled]"
        );
        assert_eq!(
            localize_sidebar_preview("[Tin nhắn đã thu hồi]", true, true),
            "You: Message recalled"
        );
        assert_eq!(
            localize_sidebar_preview("[Hình ảnh] cat.png", false, true),
            "[Photo]"
        );
        assert_eq!(
            localize_sidebar_preview("[Tập tin] spec.pdf", false, true),
            "[File] spec.pdf"
        );
    }

    #[test]
    fn localize_thread_label_and_online_status_cover_known_values() {
        assert_eq!(localize_thread_label("Khách hàng", false), "Khách hàng");
        assert_eq!(localize_thread_label("Khách hàng", true), "Customer");
        assert_eq!(localize_thread_label("Đồng nghiệp", true), "Colleague");
        assert_eq!(localize_online_label("Đang hoạt động", true), "Active now");
        assert_eq!(
            localize_online_label("Truy cập 5 phút trước", true),
            "Active 5 min ago"
        );
    }

    #[test]
    fn replace_active_mention_preserves_unicode_prefix_and_trailing_text() {
        let raw = "tí nữa ai đọc phần nào v a @le hôm nay";
        let cursor = Some("tí nữa ai đọc phần nào v a @le".chars().count());
        let expected_cursor = "tí nữa ai đọc phần nào v a @Lê Nguyên Khang".chars().count();
        assert_eq!(
            replace_active_mention_in_text(raw, cursor, "Lê Nguyên Khang"),
            Some((
                "tí nữa ai đọc phần nào v a @Lê Nguyên Khang hôm nay".to_string(),
                expected_cursor,
            ))
        );
        assert_eq!(
            extract_active_mention_query("mail@example.com"),
            None
        );
    }
}

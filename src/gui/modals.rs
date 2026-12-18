use super::theme::tr;
use super::*;

mod settings_tabs;

fn tray_bubble_mode_label(mode: super::TrayBubbleMode, en: bool) -> &'static str {
    if !en {
        return mode.label();
    }
    match mode {
        super::TrayBubbleMode::Full => "Full chat bubble",
        super::TrayBubbleMode::Simple => "Simple notice (\"n new messages\")",
        super::TrayBubbleMode::Off => "Disable system tray bubble",
    }
}

fn tray_bubble_mode_description(mode: super::TrayBubbleMode, en: bool) -> &'static str {
    if !en {
        return mode.description();
    }
    match mode {
        super::TrayBubbleMode::Full => {
            "Show a floating bubble previewing the sender, message content, and quick reply"
        }
        super::TrayBubbleMode::Simple => {
            "Show only a compact \"n new messages\" notice and hide message content"
        }
        super::TrayBubbleMode::Off => {
            "Do not display floating tray bubbles so other windows are never overlapped"
        }
    }
}

fn media_category_label(cat: crate::storage_manager::MediaCategory, en: bool) -> &'static str {
    if !en {
        return cat.label_vi();
    }
    match cat {
        crate::storage_manager::MediaCategory::Photos => "Photos",
        crate::storage_manager::MediaCategory::Videos => "Videos",
        crate::storage_manager::MediaCategory::Files => "Files",
        crate::storage_manager::MediaCategory::Voices => "Voice messages",
    }
}

fn forward_category_label(key: &str, en: bool) -> &str {
    if !en {
        return key;
    }
    match key {
        "Khách hàng" => "Customers",
        "Gia đình" => "Family",
        "Công việc" => "Work",
        "Bạn bè" => "Friends",
        "Trả lời sau" => "Reply later",
        "Đồng nghiệp" => "Colleagues",
        _ => key,
    }
}

fn localize_member_role_label(label: &str, en: bool) -> &str {
    if !en {
        return label;
    }
    match label {
        "Trưởng nhóm" => "Group owner",
        "Phó nhóm" => "Admin",
        "Thành viên" => "Member",
        "Bạn" => "You",
        _ => label,
    }
}

fn settings_btn_fill_secondary(pal: &ThemePalette) -> Color32 {
    if pal.is_dark {
        pal.bg_hover
    } else {
        Color32::from_rgb(241, 245, 249)
    }
}

const SETTINGS_MODAL_RADIUS: f32 = 12.0;
const SETTINGS_MODAL_BORDER_WIDTH: f32 = 1.2;

/// Outer container frame for Settings; the border stroke is painted last so flush child panes cannot clip rounded corners.
fn settings_modal_frame(pal: &ThemePalette) -> egui::Frame {
    egui::Frame::none()
        .fill(pal.bg_chat_canvas)
        .stroke(Stroke::NONE)
        .rounding(Rounding::same(SETTINGS_MODAL_RADIUS))
        .shadow(egui::epaint::Shadow {
            offset: Vec2::new(0.0, 14.0),
            blur: 40.0,
            spread: 6.0,
            color: Color32::from_black_alpha(160),
        })
        .inner_margin(Margin::ZERO)
}

/// Left sidebar frame for Settings matching the outer left corner radii.
fn settings_modal_sidebar_frame(pal: &ThemePalette) -> egui::Frame {
    egui::Frame::none()
        .fill(pal.bg_sidebar)
        .rounding(Rounding {
            nw: SETTINGS_MODAL_RADIUS,
            ne: 0.0,
            sw: SETTINGS_MODAL_RADIUS,
            se: 0.0,
        })
        .inner_margin(Margin::symmetric(10.0, 16.0))
}

/// Right content frame for Settings relying on the parent modal fill for clean right rounded corners.
fn settings_modal_content_frame(content_pad_x: f32) -> egui::Frame {
    egui::Frame::none().inner_margin(Margin::symmetric(content_pad_x, 16.0))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ToastTone {
    Info,
    Success,
    Warning,
    Danger,
    Progress,
}

/// Classify a toast notice prefix into a semantic tone and stripped message without duplicate emoji glyphs.
pub(super) fn classify_toast_visual(raw: &str) -> (ToastTone, &str) {
    let trimmed = raw.trim();
    let strip_prefix_ws = |p: &str| {
        let rest = trimmed
            .strip_prefix(p)?
            .trim_start_matches('\u{fe0f}')
            .trim_start();
        Some(if rest.is_empty() { trimmed } else { rest })
    };
    if let Some(rest) = strip_prefix_ws("⚠️").or_else(|| strip_prefix_ws("⚠")) {
        return (ToastTone::Warning, rest);
    }
    if let Some(rest) = strip_prefix_ws("❌") {
        return (ToastTone::Danger, rest);
    }
    if trimmed.starts_with("Lỗi ")
        || trimmed.starts_with("Lỗi:")
        || trimmed.starts_with("Error ")
        || trimmed.starts_with("Error:")
    {
        return (ToastTone::Danger, trimmed);
    }
    if let Some(rest) = strip_prefix_ws("✅") {
        return (ToastTone::Success, rest);
    }
    if let Some(rest) = strip_prefix_ws("⏳") {
        return (ToastTone::Progress, rest);
    }
    (ToastTone::Info, trimmed)
}

/// Render the bottom-right floating toast card with an inset rounded accent pill and top stroke border.
pub(super) fn show_floating_toast_notice(
    ctx: &egui::Context,
    pal: &ThemePalette,
    raw_text: &str,
    slide: f32,
    screen: Rect,
    has_reveal_button: bool,
) -> (egui::Response, Rect, bool) {
    show_floating_toast_notice_i18n(ctx, pal, raw_text, slide, screen, has_reveal_button, false)
}

fn show_floating_toast_notice_i18n(
    ctx: &egui::Context,
    pal: &ThemePalette,
    raw_text: &str,
    slide: f32,
    screen: Rect,
    has_reveal_button: bool,
    en: bool,
) -> (egui::Response, Rect, bool) {
    let (tone, display_text) = classify_toast_visual(raw_text);
    let accent_col = match tone {
        ToastTone::Warning => pal.warning,
        ToastTone::Danger => pal.danger_text,
        ToastTone::Success => pal.accent_online,
        ToastTone::Progress | ToastTone::Info => pal.primary,
    };
    let toast_w = (screen.width() - 28.0).clamp(180.0, 340.0);
    let slide_y = (1.0 - slide.clamp(0.0, 1.0)) * 14.0;
    let bottom_gap = if has_reveal_button { 92.0 } else { 54.0 };
    let mut reveal_clicked = false;
    let mut card_rect = Rect::NOTHING;

    let area = egui::Area::new(Id::new("floating_toast_notice"))
        .order(egui::Order::Tooltip)
        .fixed_pos(Pos2::new(
            (screen.right() - toast_w - 14.0).max(screen.left() + 14.0),
            (screen.bottom() - bottom_gap + slide_y).max(screen.top() + 14.0),
        ))
        .interactable(has_reveal_button)
        .show(ctx, |ui| {
            crate::gui::theme::a11y_live_region(
                ui,
                Id::new("floating_toast_live_region"),
                display_text,
                matches!(tone, ToastTone::Danger | ToastTone::Warning),
            );
            let frame_resp = egui::Frame::none()
                .fill(pal.bg_elevated)
                .stroke(Stroke::NONE)
                .rounding(Rounding::same(10.0))
                .shadow(egui::epaint::Shadow {
                    offset: Vec2::new(0.0, 4.0),
                    blur: 12.0,
                    spread: 0.0,
                    color: Color32::from_black_alpha(if pal.is_dark { 110 } else { 28 }),
                })
                .inner_margin(Margin {
                    left: 16.0,
                    right: 14.0,
                    top: 9.0,
                    bottom: 9.0,
                })
                .show(ui, |ui| {
                    ui.set_max_width((toast_w - 30.0).max(120.0));
                    ui.horizontal(|ui| {
                        let icon_box = match tone {
                            ToastTone::Info => Vec2::splat(10.0),
                            _ => Vec2::splat(15.0),
                        };
                        let (icon_rect, _) = ui.allocate_exact_size(icon_box, Sense::hover());
                        match tone {
                            ToastTone::Warning => draw_icon_warning(
                                ui.painter(),
                                icon_rect.center(),
                                13.5,
                                pal.warning,
                            ),
                            ToastTone::Danger => draw_lucide_icon(
                                ui.painter(),
                                icon_rect.center(),
                                lucide::BAN,
                                13.0,
                                pal.danger_text,
                            ),
                            ToastTone::Success => draw_lucide_icon(
                                ui.painter(),
                                icon_rect.center(),
                                lucide::CHECK,
                                13.5,
                                pal.accent_online,
                            ),
                            ToastTone::Progress => draw_icon_clock(
                                ui.painter(),
                                icon_rect.center(),
                                13.0,
                                pal.primary_hover,
                            ),
                            ToastTone::Info => {
                                ui.painter().circle_filled(
                                    icon_rect.center(),
                                    4.0,
                                    pal.accent_online,
                                );
                            }
                        }
                        ui.add(
                            egui::Label::new(
                                RichText::new(display_text)
                                    .size(12.0)
                                    .color(pal.text_primary)
                                    .strong(),
                            )
                            .wrap(),
                        );
                    });
                    if has_reveal_button {
                        ui.add_space(6.0);
                        let btn = egui::Button::new(
                            RichText::new(format!(
                                "{} {}",
                                lucide::FOLDER_OPEN,
                                tr(en, "Mở thư mục", "Open folder")
                            ))
                            .size(11.8)
                            .color(pal.text_primary),
                        )
                        .fill(pal.bg_app)
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .rounding(Rounding::same(6.0))
                        .min_size(Vec2::new(96.0, 26.0));
                        reveal_clicked = ui
                            .add(btn)
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(tr(
                                en,
                                "Mở thư mục chứa tập tin vừa lưu",
                                "Open folder containing the saved file",
                            ))
                            .clicked();
                    }
                });
            card_rect = frame_resp.response.rect;
            let bar_top = card_rect.top() + 8.0;
            let bar_bot = (card_rect.bottom() - 8.0).max(bar_top + 4.0);
            let bar_rect = Rect::from_min_max(
                Pos2::new(card_rect.left() + 6.0, bar_top),
                Pos2::new(card_rect.left() + 9.0, bar_bot),
            );
            ui.painter()
                .rect_filled(bar_rect, Rounding::same(1.5), accent_col);
            paint_rounded_frame_border(
                ui,
                card_rect,
                Rounding::same(10.0),
                Stroke::new(1.0_f32, pal.border),
            );
        });
    (area.response, card_rect, reveal_clicked)
}

/// Paints a rounded border on top of child widgets using an expanded clip rect so the outer stroke half is preserved.
fn paint_rounded_frame_border(
    ui: &egui::Ui,
    rect: Rect,
    rounding: Rounding,
    stroke: Stroke,
) {
    let clip = rect
        .expand(stroke.width + 1.0)
        .intersect(ui.ctx().screen_rect());
    ui.painter()
        .with_clip_rect(clip)
        .rect_stroke(rect, rounding, stroke);
}

/// Rounds only the bottom hover corners when highlighting the final row of a bottom-flush sheet card.
fn sheet_row_hover_rounding(radius: f32, is_last: bool) -> Rounding {
    if is_last {
        Rounding {
            nw: 0.0,
            ne: 0.0,
            sw: radius,
            se: radius,
        }
    } else {
        Rounding::ZERO
    }
}

fn settings_btn_primary(
    ui: &mut egui::Ui,
    label: impl Into<String>,
    pal: &ThemePalette,
) -> egui::Response {
    let btn = egui::Button::new(
        RichText::new(label.into())
            .size(12.5)
            .color(pal.primary_fg)
            .strong(),
    )
    .fill(pal.primary)
    .stroke(Stroke::NONE)
    .rounding(Rounding::same(7.0))
    .wrap_mode(egui::TextWrapMode::Extend)
    .min_size(Vec2::new(0.0, 30.0));
    ui.add(btn).on_hover_cursor(CursorIcon::PointingHand)
}

fn settings_btn_secondary(
    ui: &mut egui::Ui,
    label: impl Into<String>,
    pal: &ThemePalette,
) -> egui::Response {
    let btn = egui::Button::new(
        RichText::new(label.into())
            .size(12.5)
            .color(pal.text_primary),
    )
    .fill(settings_btn_fill_secondary(pal))
    .stroke(Stroke::new(1.0_f32, pal.border))
    .rounding(Rounding::same(7.0))
    .wrap_mode(egui::TextWrapMode::Extend)
    .min_size(Vec2::new(0.0, 30.0));
    ui.add(btn).on_hover_cursor(CursorIcon::PointingHand)
}

fn settings_btn_danger(
    ui: &mut egui::Ui,
    label: impl Into<String>,
    pal: &ThemePalette,
) -> egui::Response {
    let btn = egui::Button::new(
        RichText::new(label.into())
            .size(12.5)
            .color(pal.danger_text)
            .strong(),
    )
    .fill(pal.soft_tint(pal.danger))
    .stroke(Stroke::new(1.0_f32, pal.soft_stroke(pal.danger)))
    .rounding(Rounding::same(7.0))
    .wrap_mode(egui::TextWrapMode::Extend)
    .min_size(Vec2::new(0.0, 30.0));
    ui.add(btn).on_hover_cursor(CursorIcon::PointingHand)
}

/// Compute corner popup height: full interactive card (`164.0`) vs locked compact card (`118.0`).
pub(super) fn popup_layout_height(allow_interact: bool) -> f32 {
    if allow_interact {
        164.0_f32
    } else {
        118.0_f32
    }
}

impl ZaloGuiApp {
    pub(super) fn render_profile_popover(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        if !self.profile_menu_open {
            return;
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.profile_menu_open = false;
            return;
        }

        let en = self.is_en();
        let mut close_menu = false;
        let mut do_logout = false;
        let mut do_wipe = false;
        let mut switch_target: Option<String> = None;
        let mut add_account = false;
        let accounts = self.account_menu_accounts.clone();
        let area_resp = egui::Area::new(Id::new("left_rail_profile_popover"))
            .order(egui::Order::Foreground)
            .fixed_pos(Pos2::new(68.0, 44.0))
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(pal.bg_elevated)
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(Margin::same(10.0))
                    .show(ui, |ui| {
                        ui.set_width(220.0);
                        let display_user = if self.user_name.is_empty() {
                            tr(en, "Người dùng Zalo", "Zalo User")
                        } else {
                            &self.user_name
                        };
                        ui.label(
                            RichText::new(display_user)
                                .size(14.0)
                                .color(pal.text_primary)
                                .strong(),
                        );
                        ui.horizontal(|ui| {
                            let (dr, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                            ui.painter()
                                .circle_filled(dr.center(), 3.8, pal.accent_online);
                            ui.label(
                                RichText::new(tr(en, "Đang hoạt động", "Active now"))
                                    .size(11.5)
                                    .color(pal.text_secondary),
                            );
                        });
                        if !self.user_uin.is_empty() {
                            ui.label(
                                RichText::new(format!("UIN: {}", self.user_uin))
                                    .size(10.5)
                                    .color(pal.text_muted),
                            );
                        }

                        ui.add_space(6.0);
                        ui.separator();
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(tr(en, "Tài khoản đã đăng nhập", "Signed-in accounts"))
                                .size(10.5)
                                .color(pal.text_muted),
                        );
                        ui.add_space(2.0);
                        for acc in &accounts {
                            let is_current = acc.uin == self.user_uin;
                            let (row, resp) =
                                ui.allocate_exact_size(Vec2::new(200.0, 38.0), Sense::click());
                            if is_current {
                                ui.painter()
                                    .rect_filled(row, Rounding::same(8.0), pal.bg_selected);
                            } else if resp.hovered() {
                                ui.painter()
                                    .rect_filled(row, Rounding::same(8.0), pal.bg_input);
                            }
                            let name = if en && acc.display_name == "Tài khoản Zalo" {
                                "Zalo Account"
                            } else {
                                acc.display_name.as_str()
                            };
                            let avatar = acc
                                .avatar
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty());
                            paint_user_avatar(
                                ui.painter(),
                                Pos2::new(row.left() + 19.0, row.center().y),
                                13.0,
                                name,
                                false,
                                avatar,
                                &self.sticker_textures,
                                &mut self.loading_stickers,
                            );
                            ui.painter().text(
                                Pos2::new(row.left() + 40.0, row.center().y),
                                egui::Align2::LEFT_CENTER,
                                truncate_chars(name, 17),
                                FontId::proportional(12.5),
                                pal.text_primary,
                            );
                            let unread = self.background_unread.get(&acc.uin).copied().unwrap_or(0);
                            if is_current {
                                ui.painter().text(
                                    Pos2::new(row.right() - 10.0, row.center().y),
                                    egui::Align2::RIGHT_CENTER,
                                    lucide::CHECK,
                                    FontId::proportional(13.0),
                                    pal.accent_online,
                                );
                            } else if unread > 0 {
                                let label = if unread > 99 {
                                    "99+".to_string()
                                } else {
                                    unread.to_string()
                                };
                                let badge_w = if label.len() > 2 { 28.0 } else { 20.0 };
                                let badge = Rect::from_center_size(
                                    Pos2::new(row.right() - 8.0 - badge_w / 2.0, row.center().y),
                                    Vec2::new(badge_w, 18.0),
                                );
                                ui.painter()
                                    .rect_filled(badge, Rounding::same(9.0), pal.danger);
                                ui.painter().text(
                                    badge.center(),
                                    egui::Align2::CENTER_CENTER,
                                    label,
                                    FontId::proportional(10.5),
                                    Color32::WHITE,
                                );
                            }
                            if !is_current
                                && resp
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(tr(en, "Chuyển sang tài khoản này", "Switch to this account"))
                                    .clicked()
                            {
                                switch_target = Some(acc.uin.clone());
                            }
                        }
                        {
                            let (row, resp) =
                                ui.allocate_exact_size(Vec2::new(200.0, 36.0), Sense::click());
                            if resp.hovered() {
                                ui.painter()
                                    .rect_filled(row, Rounding::same(8.0), pal.bg_input);
                            }
                            let icon_center = Pos2::new(row.left() + 19.0, row.center().y);
                            ui.painter().circle_filled(
                                icon_center,
                                13.0,
                                pal.primary.linear_multiply(0.16),
                            );
                            ui.painter().text(
                                icon_center,
                                egui::Align2::CENTER_CENTER,
                                lucide::PLUS,
                                FontId::proportional(14.0),
                                pal.primary_hover,
                            );
                            ui.painter().text(
                                Pos2::new(row.left() + 40.0, row.center().y),
                                egui::Align2::LEFT_CENTER,
                                tr(en, "Thêm tài khoản", "Add account"),
                                FontId::proportional(12.5),
                                pal.primary_hover,
                            );
                            if resp
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(tr(en, "Đăng nhập thêm tài khoản bằng mã QR hoặc số điện thoại", "Sign in to another account via QR code or phone number"))
                                .clicked()
                            {
                                add_account = true;
                            }
                        }

                        ui.add_space(4.0);
                        ui.separator();
                        ui.add_space(4.0);
                        if ui
                            .add_sized(
                                [200.0, 28.0],
                                egui::Button::new(
                                    RichText::new(format!("{}  {}", lucide::USER, tr(en, "Quản lý tài khoản", "Manage accounts")))
                                        .size(12.2)
                                        .color(pal.text_primary),
                                )
                                .fill(Color32::TRANSPARENT),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.settings_modal_open = true;
                            self.settings_tab = SettingsTab::Account;
                            self.refresh_account_menu_accounts();
                            close_menu = true;
                        }

                        if ui
                            .add_sized(
                                [200.0, 28.0],
                                egui::Button::new(
                                    RichText::new(format!("{}  {}", lucide::NEWSPAPER, tr(en, "Nhật ký & Hồ sơ Social", "Timeline & Social Profile")))
                                        .size(12.2)
                                        .color(pal.text_primary),
                                )
                                .fill(Color32::TRANSPARENT),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.feed_modal_open = true;
                            self.trigger_feed_timeline_load();
                            close_menu = true;
                        }

                        if ui
                            .add_sized(
                                [200.0, 28.0],
                                egui::Button::new(
                                    RichText::new(format!("{}  {}", lucide::REFRESH, tr(en, "Làm mới hội thoại", "Refresh chats")))
                                        .size(12.2)
                                        .color(pal.text_primary),
                                )
                                .fill(Color32::TRANSPARENT),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(tr(en, "Làm mới danh bạ, nhóm và tin nhắn mới từ máy chủ Zalo", "Refresh contacts, groups, and recent messages from Zalo"))
                            .clicked()
                        {
                            if let Some(tx) = WORKER_TX.get() {
                                let _ = tx.send(WorkerCmd::RefreshThreadsManual);
                            }
                            self.status_msg = tr(en, "⏳ Đang làm mới danh sách hội thoại…", "⏳ Refreshing conversations…").into();
                            close_menu = true;
                        }

                        let theme_lbl = if self.dark_mode {
                            format!("{}  {}", lucide::SUN, tr(en, "Chuyển giao diện Sáng", "Switch to Light mode"))
                        } else {
                            format!("{}  {}", lucide::MOON, tr(en, "Chuyển giao diện Tối", "Switch to Dark mode"))
                        };
                        if ui
                            .add_sized(
                                [200.0, 28.0],
                                egui::Button::new(
                                    RichText::new(theme_lbl).size(12.2).color(pal.text_primary),
                                )
                                .fill(Color32::TRANSPARENT),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.dark_mode = !self.dark_mode;
                            self.theme_dirty = true;
                            close_menu = true;
                        }
                        let has_upd = self
                            .update_info
                            .as_ref()
                            .map(|u| u.has_update)
                            .unwrap_or(false);
                        let upd_lbl = if has_upd {
                            format!(
                                "{}  {} (v{})",
                                lucide::SPARKLES,
                                tr(en, "Cập nhật mới", "New update"),
                                self.update_info
                                    .as_ref()
                                    .map(|u| u.latest_version.as_str())
                                    .unwrap_or("")
                            )
                        } else {
                            format!(
                                "{}  {} (v{})",
                                lucide::REFRESH,
                                tr(en, "Kiểm tra cập nhật", "Check for updates"),
                                env!("CARGO_PKG_VERSION")
                            )
                        };
                        if ui
                            .add_sized(
                                [200.0, 28.0],
                                egui::Button::new(
                                    RichText::new(upd_lbl).size(12.2).color(if has_upd {
                                        pal.accent_online
                                    } else {
                                        pal.text_primary
                                    }),
                                )
                                .fill(Color32::TRANSPARENT),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.settings_modal_open = true;
                            self.settings_tab = SettingsTab::Update;
                            self.refresh_account_menu_accounts();
                            self.update_checking = true;
                            self.update_status = tr(
                                en,
                                "⏳ Đang kiểm tra bản cập nhật mới trên GitHub Releases…",
                                "⏳ Checking GitHub Releases for updates…",
                            )
                            .into();
                            if let Some(tx) = WORKER_TX.get() {
                                let _ = tx.send(WorkerCmd::CheckForUpdates { silent: false });
                            }
                            close_menu = true;
                        }

                        if self.dev_mode {
                            let dev_lbl = if self.dev_panel_open {
                                tr(en, "Đóng Dev Inspector", "Close Dev Inspector")
                            } else {
                                tr(en, "Mở Dev Inspector", "Open Dev Inspector")
                            };
                            if ui
                                .add_sized(
                                    [200.0, 28.0],
                                    egui::Button::new(
                                        RichText::new(dev_lbl).size(12.2).color(pal.warning),
                                    )
                                    .fill(Color32::TRANSPARENT),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.dev_panel_open = !self.dev_panel_open;
                                if self.dev_panel_open {
                                    self.scanner_findings = logger::scan_logs();
                                }
                                close_menu = true;
                            }
                        }

                        ui.add_space(4.0);
                        ui.separator();
                        ui.add_space(4.0);

                        if ui
                            .add_sized(
                                [200.0, 30.0],
                                egui::Button::new(
                                    RichText::new(tr(en, "Xoá dữ liệu tin nhắn cục bộ", "Clear local message data"))
                                        .size(12.0)
                                        .color(pal.text_secondary),
                                )
                                .fill(pal.bg_input)
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .rounding(Rounding::same(7.0)),
                            )
                            .on_hover_text(tr(
                                en,
                                "Xoá zalo_history.db và threads_cache.json. Phiên đăng nhập giữ nguyên.",
                                "Delete zalo_history.db and threads_cache.json. Your login session is preserved.",
                            ))
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            do_wipe = true;
                            close_menu = true;
                        }
                        ui.add_space(4.0);
                        ui.separator();
                        ui.add_space(4.0);

                        if ui
                            .add_sized(
                                [200.0, 30.0],
                                egui::Button::new(
                                    RichText::new(tr(en, "Đăng xuất tài khoản", "Log out"))
                                        .size(12.5)
                                        .color(pal.danger_text)
                                        .strong(),
                                )
                                .fill(pal.soft_tint(pal.danger))
                                .stroke(Stroke::new(1.0_f32, pal.soft_stroke(pal.danger)))
                                .rounding(Rounding::same(7.0)),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            do_logout = true;
                            close_menu = true;
                        }
                        ui.add_space(4.0);
                        if ui
                            .add_sized(
                                [200.0, 28.0],
                                egui::Button::new(
                                    RichText::new(format!(
                                        "{}  {}",
                                        lucide::X,
                                        tr(en, "Thoát hoàn toàn (Ctrl+Q)", "Quit completely (Ctrl+Q)")
                                    ))
                                    .size(12.0)
                                    .color(pal.text_secondary),
                                )
                                .fill(pal.bg_input)
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .rounding(Rounding::same(7.0)),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            #[cfg(windows)]
                            self.begin_windows_quit(ctx);
                            #[cfg(not(windows))]
                            {
                                self.allow_quit = true;
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                std::process::exit(0);
                            }
                        }
                    });
            });

        if ctx.input(|i| i.pointer.any_click())
            && !area_resp.response.hovered()
            && ctx
                .input(|i| i.pointer.interact_pos())
                .map(|p| p.x > 64.0 || p.y > 60.0)
                .unwrap_or(false)
        {
            close_menu = true;
        }

        if do_logout {
            // Issue #130: Ask for confirmation before logging out.
            self.logout_confirm_open = true;
        }
        if do_wipe {
            // Destructive and irreversible, so it asks first.
            self.wipe_confirm_open = true;
        }
        if let Some(target_uin) = switch_target {
            self.switch_to_saved_account(target_uin);
            close_menu = true;
        }
        if add_account {
            self.begin_add_account();
            close_menu = true;
        }
        if close_menu {
            self.profile_menu_open = false;
        }
    }

    pub(super) fn render_toast_overlay(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        let en = self.is_en();
        let is_locked = self.app_locked;
        let mask_avatar = self.should_mask_notifications();
        let allow_interact = crate::app_lock::popup_allows_interaction(is_locked);
        fn get_desktop_bottom_right_pos(ctx: &egui::Context, popup_w: f32, popup_h: f32) -> Pos2 {
            #[cfg(target_os = "windows")]
            if let Some(work) = super::win32_frameless::active_window_work_area() {
                let scale = ctx.pixels_per_point().max(1.0);
                let left_pt = work.left as f32 / scale;
                let top_pt = work.top as f32 / scale;
                let right_pt = work.right as f32 / scale;
                let bottom_pt = work.bottom as f32 / scale;
                return Pos2::new(
                    (right_pt - popup_w - 14.0).max(left_pt + 14.0),
                    (bottom_pt - popup_h - 14.0).max(top_pt + 14.0),
                );
            }
            if let Some(mon) = ctx.input(|i| i.viewport().monitor_size) {
                if mon.x > popup_w && mon.y > popup_h {
                    return Pos2::new(
                        (mon.x - popup_w - 14.0).max(14.0),
                        (mon.y - popup_h - 48.0).max(14.0),
                    );
                }
            }
            Pos2::new(1120.0, 680.0)
        }
        let screen = ctx.screen_rect();

        // 1. Native desktop corner mini popup (`show_viewport_immediate`, zero PowerShell latency)
        let mut jump_to_tid: Option<String> = None;
        let mut quick_reply_send: Option<(String, bool, String)> = None;
        let mut close_popup = false;

        if let Some(ref mut popup) = self.incoming_popup {
            let bubble_mode = self.settings.tray_bubble_mode;
            let popup_duration_ms: u64 = if bubble_mode == super::TrayBubbleMode::Simple {
                5000
            } else {
                6500
            };
            let elapsed_ms = popup.created_at.elapsed().as_millis() as u64;
            // Linux/macOS already get an OS banner (os_notify); the extra window lags on Wayland.
            if elapsed_ms >= popup_duration_ms
                || !self.settings.enable_notifications
                || bubble_mode == super::TrayBubbleMode::Off
                || cfg!(not(target_os = "windows"))
            {
                close_popup = true;
            } else if bubble_mode == super::TrayBubbleMode::Simple {
                let popup_title = tr(en, "ctdozlite — Tin nhắn mới", "ctdozlite — New message");
                let remaining_ms = popup_duration_ms.saturating_sub(elapsed_ms).max(1);
                ctx.request_repaint_after(Duration::from_millis(remaining_ms));
                let popup_w = 244.0_f32;
                let popup_h = 44.0_f32;
                let corner_pos = get_desktop_bottom_right_pos(ctx, popup_w, popup_h);
                let vp_id = egui::ViewportId::from_hash_of("zalo_corner_notification_popup");
                let builder = egui::ViewportBuilder::default()
                    .with_title(popup_title)
                    .with_decorations(false)
                    .with_always_on_top()
                    .with_taskbar(false)
                    .with_resizable(false)
                    .with_active(false)
                    .with_position(corner_pos)
                    .with_inner_size([popup_w, popup_h]);

                let tid_cl = popup.thread_id.clone();
                let simple_count = self
                    .unread_counts
                    .values()
                    .sum::<usize>()
                    .max(popup.unread_total);
                let simple_text = if en {
                    let n = simple_count.max(1);
                    if n == 1 {
                        "1 new message".to_string()
                    } else {
                        format!("{n} new messages")
                    }
                } else {
                    super::format_simple_tray_notification(simple_count)
                };
                let mut paused = false;
                let anim_enabled = self.settings.animations_enabled;
                let anim_speed = self.settings.normalized_animation_speed();
                #[cfg(target_os = "windows")]
                let mut frameless_synced = popup.frameless_synced;

                ctx.show_viewport_immediate(vp_id, builder, |vp_ctx, _class| {
                    #[cfg(target_os = "windows")]
                    if !frameless_synced {
                        if let Some(changed) =
                            super::win32_frameless::sync_frameless_window_by_title(
                                popup_title,
                                true,
                            )
                        {
                            frameless_synced = true;
                            if changed {
                                vp_ctx.request_repaint();
                            }
                        }
                    }
                    if vp_ctx.style().visuals.dark_mode != pal.is_dark {
                        pal.apply_to_ctx_with_anim(vp_ctx, anim_enabled, anim_speed);
                    }
                    vp_ctx.request_repaint_after(Duration::from_millis(remaining_ms));
                    if vp_ctx.input(|i| i.pointer.has_pointer()) {
                        paused = true;
                    }
                    if vp_ctx.input(|i| i.key_pressed(Key::Escape)) {
                        close_popup = true;
                    }
                    egui::CentralPanel::default()
                        .frame(
                            egui::Frame::none()
                                .fill(pal.bg_elevated)
                                .stroke(Stroke::new(1.0_f32, pal.primary))
                                .rounding(Rounding::same(10.0))
                                .inner_margin(Margin::symmetric(12.0, 8.0)),
                        )
                        .show(vp_ctx, |ui| {
                            let full_rect = ui.max_rect();
                            ui.horizontal_centered(|ui| {
                                ui.label(
                                    RichText::new(lucide::BELL)
                                        .size(14.0)
                                        .color(pal.primary_hover),
                                );
                                ui.add_space(4.0);
                                let label_sense = if allow_interact {
                                    Sense::click()
                                } else {
                                    Sense::hover()
                                };
                                let mut text_resp = ui.add(
                                    egui::Label::new(
                                        RichText::new(&simple_text)
                                            .size(13.0)
                                            .strong()
                                            .color(pal.text_primary),
                                    )
                                    .sense(label_sense),
                                );
                                if allow_interact {
                                    text_resp = text_resp.on_hover_cursor(CursorIcon::PointingHand);
                                }
                                if allow_interact && text_resp.clicked() {
                                    jump_to_tid = Some(tid_cl.clone());
                                    close_popup = true;
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let dismiss_btn = ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(lucide::X)
                                                    .size(11.0)
                                                    .color(pal.text_muted),
                                            )
                                            .frame(false),
                                        )
                                        .on_hover_cursor(CursorIcon::PointingHand);
                                    if dismiss_btn.clicked() {
                                        close_popup = true;
                                    }
                                });
                            });
                            if allow_interact
                                && !close_popup
                                && vp_ctx.input(|i| i.pointer.primary_clicked())
                                && vp_ctx
                                    .input(|i| i.pointer.interact_pos())
                                    .map(|p| full_rect.contains(p))
                                    .unwrap_or(false)
                            {
                                jump_to_tid = Some(tid_cl.clone());
                                close_popup = true;
                            }
                        });
                    if close_popup {
                        vp_ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                    }
                });

                #[cfg(target_os = "windows")]
                {
                    popup.frameless_synced = frameless_synced;
                }
                if paused {
                    popup.created_at = std::time::Instant::now();
                }
            } else {
                const POPUP_DURATION_MS: u64 = 6500;
                let popup_title = tr(en, "ctdozlite — Tin nhắn mới", "ctdozlite — New message");
                let remaining_ms = popup_duration_ms.saturating_sub(elapsed_ms).max(1);
                ctx.request_repaint_after(Duration::from_millis(remaining_ms));
                let popup_w = 376.0_f32;
                // Fits header + one-line name + two-line preview + quick reply; the preview is
                // capped at two lines below so long messages cannot push the reply bar out.
                let popup_h = popup_layout_height(allow_interact);
                let corner_pos = get_desktop_bottom_right_pos(ctx, popup_w, popup_h);
                let vp_id = egui::ViewportId::from_hash_of("zalo_corner_notification_popup");
                let builder = egui::ViewportBuilder::default()
                    .with_title(popup_title)
                    .with_decorations(false)
                    .with_always_on_top()
                    .with_taskbar(false)
                    .with_resizable(false)
                    .with_active(false)
                    .with_position(corner_pos)
                    .with_inner_size([popup_w, popup_h]);

                let tid_cl = popup.thread_id.clone();
                let s_name = popup.sender_name.clone();
                let p_text = popup.preview_text.clone();
                let is_grp = popup.is_group;
                let unread_cnt = popup.unread_total;
                let avt_tex = popup
                    .avatar_url
                    .as_ref()
                    .map(|u| crate::gui::thumb_cache_key(u))
                    .and_then(|k| self.sticker_textures.get(&k).cloned());
                let logo_tex = self.app_logo_texture.clone();
                let mut draft_local = popup.reply_draft.clone();
                let mut paused = !draft_local.trim().is_empty();
                let anim_enabled = self.settings.animations_enabled;
                let anim_speed = self.settings.normalized_animation_speed();
                #[cfg(target_os = "windows")]
                let mut frameless_synced = popup.frameless_synced;

                ctx.show_viewport_immediate(vp_id, builder, |vp_ctx, _class| {
                    #[cfg(target_os = "windows")]
                    if !frameless_synced {
                        if let Some(changed) =
                            super::win32_frameless::sync_frameless_window_by_title(
                                popup_title,
                                true,
                            )
                        {
                            frameless_synced = true;
                            if changed {
                                vp_ctx.request_repaint();
                            }
                        }
                    }
                    if vp_ctx.style().visuals.dark_mode != pal.is_dark {
                        pal.apply_to_ctx_with_anim(vp_ctx, anim_enabled, anim_speed);
                    }
                    vp_ctx.request_repaint_after(Duration::from_millis(remaining_ms));
                    if vp_ctx.input(|i| i.pointer.has_pointer()) {
                        paused = true;
                    }
                    if vp_ctx.input(|i| i.key_pressed(Key::Escape)) {
                        close_popup = true;
                    }

                    let card_bg = pal.bg_elevated;
                    egui::CentralPanel::default()
                        .frame(
                            egui::Frame::none()
                                .fill(card_bg)
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .rounding(Rounding::same(12.0))
                                .inner_margin(Margin::symmetric(14.0, 10.0)),
                        )
                        .show(vp_ctx, |ui| {
                            let full_rect = ui.max_rect();

                            ui.horizontal(|ui| {
                                if let Some(ref ltex) = logo_tex {
                                    ui.add(
                                        egui::Image::from_texture((ltex.id(), Vec2::splat(15.0)))
                                            .rounding(Rounding::same(6.0)),
                                    );
                                } else {
                                    let (dr, _) =
                                        ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                                    ui.painter().circle_filled(dr.center(), 4.0, pal.primary);
                                }
                                ui.label(
                                    RichText::new(tr(
                                        en,
                                        "ctdozlite · Tin nhắn mới",
                                        "ctdozlite · New message",
                                    ))
                                    .size(11.5)
                                    .color(pal.text_secondary)
                                    .strong(),
                                );
                                if unread_cnt > 1 {
                                    egui::Frame::none()
                                        .fill(pal.primary)
                                        .rounding(Rounding::same(11.0))
                                        .inner_margin(Margin::symmetric(6.0, 1.5))
                                        .show(ui, |ui| {
                                            ui.label(
                                                RichText::new(if en {
                                                    format!("{unread_cnt} unread")
                                                } else {
                                                    format!("{unread_cnt} chưa đọc")
                                                })
                                                .size(10.5)
                                                .color(Color32::WHITE)
                                                .strong(),
                                            );
                                        });
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let close_btn = egui::Button::new(
                                            RichText::new(lucide::X)
                                                .size(12.5)
                                                .color(pal.text_muted),
                                        )
                                        .frame(false);
                                        if ui
                                            .add(close_btn)
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .on_hover_text(tr(
                                                en,
                                                "Đóng thông báo (Esc)",
                                                "Dismiss notification (Esc)",
                                            ))
                                            .clicked()
                                        {
                                            close_popup = true;
                                        }
                                        if allow_interact {
                                            ui.add_space(4.0);
                                            let open_fg = if pal.is_dark {
                                                Color32::from_rgb(147, 197, 253)
                                            } else {
                                                pal.primary
                                            };
                                            let open_bg = if pal.is_dark {
                                                Color32::from_rgb(30, 58, 95)
                                            } else {
                                                Color32::from_rgb(232, 241, 255)
                                            };
                                            let open_btn = egui::Button::new(
                                                RichText::new(tr(en, "Mở chat", "Open chat"))
                                                    .size(11.5)
                                                    .color(open_fg)
                                                    .strong(),
                                            )
                                            .fill(open_bg)
                                            .stroke(Stroke::NONE)
                                            .rounding(Rounding::same(6.0))
                                            .min_size(Vec2::new(62.0, 24.0));
                                            if ui
                                                .add(open_btn)
                                                .on_hover_cursor(CursorIcon::PointingHand)
                                                .clicked()
                                            {
                                                jump_to_tid = Some(tid_cl.clone());
                                                close_popup = true;
                                            }
                                        }
                                    },
                                );
                            });

                            ui.add_space(6.0);

                            // Body row: Avatar + Sender + Message Preview (clickable to jump to chat)
                            let body_resp = ui
                                .horizontal(|ui| {
                                    let (av_rect, _) =
                                        ui.allocate_exact_size(Vec2::splat(42.0), Sense::hover());
                                    if mask_avatar {
                                        ui.painter().circle_filled(
                                            av_rect.center(),
                                            21.0,
                                            pal.bg_hover,
                                        );
                                        ui.painter().text(
                                            av_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            lucide::LOCK,
                                            FontId::proportional(16.0),
                                            pal.text_secondary,
                                        );
                                    } else {
                                        if let Some(ref tex) = avt_tex {
                                            let mut mesh = egui::Mesh::with_texture(tex.id());
                                            let center = av_rect.center();
                                            let r = 21.0_f32;
                                            let segs = 28usize;
                                            mesh.vertices.push(egui::epaint::Vertex {
                                                pos: center,
                                                uv: Pos2::new(0.5, 0.5),
                                                color: Color32::WHITE,
                                            });
                                            for i in 0..=segs {
                                                let a = (i as f32 / segs as f32)
                                                    * std::f32::consts::TAU;
                                                let (s, c) = a.sin_cos();
                                                mesh.vertices.push(egui::epaint::Vertex {
                                                    pos: Pos2::new(
                                                        center.x + c * r,
                                                        center.y + s * r,
                                                    ),
                                                    uv: Pos2::new(0.5 + c * 0.5, 0.5 + s * 0.5),
                                                    color: Color32::WHITE,
                                                });
                                            }
                                            for i in 1..=segs {
                                                mesh.indices.extend_from_slice(&[
                                                    0,
                                                    i as u32,
                                                    (i + 1) as u32,
                                                ]);
                                            }
                                            ui.painter().add(egui::Shape::mesh(mesh));
                                        } else {
                                            ui.painter().circle_filled(
                                                av_rect.center(),
                                                21.0,
                                                avatar_color_for(&s_name, is_grp),
                                            );
                                            let ch = s_name
                                                .chars()
                                                .find(|c| c.is_alphanumeric())
                                                .unwrap_or('Z')
                                                .to_uppercase()
                                                .to_string();
                                            ui.painter().text(
                                                av_rect.center(),
                                                egui::Align2::CENTER_CENTER,
                                                ch,
                                                FontId::proportional(16.0),
                                                Color32::WHITE,
                                            );
                                        }
                                        let dot_pos =
                                            Pos2::new(av_rect.right() - 4.0, av_rect.bottom() - 4.0);
                                        ui.painter().circle_filled(dot_pos, 5.5, card_bg);
                                        ui.painter().circle_filled(dot_pos, 4.0, pal.accent_online);
                                    }

                                    ui.add_space(8.0);
                                    ui.vertical(|ui| {
                                        ui.set_max_width(popup_w - 86.0);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&s_name)
                                                    .size(13.5)
                                                    .color(pal.text_primary)
                                                    .strong(),
                                            )
                                            .truncate(),
                                        );
                                        ui.add_space(2.0);
                                        // At most two lines, ending in "…" when longer.
                                        let mut job = egui::text::LayoutJob::simple(
                                            p_text.clone(),
                                            FontId::proportional(12.0),
                                            pal.text_secondary,
                                            ui.available_width(),
                                        );
                                        job.wrap.max_rows = 2;
                                        ui.add(egui::Label::new(job).selectable(false));
                                    });
                                })
                                .response;

                            if allow_interact {
                                let body_click = ui.interact(
                                    body_resp.rect,
                                    Id::new("popup_body_jump_click"),
                                    Sense::click(),
                                );
                                if body_click.hovered() {
                                    vp_ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                if body_click.clicked() {
                                    jump_to_tid = Some(tid_cl.clone());
                                    close_popup = true;
                                }

                                ui.add_space(6.0);

                                // Quick Reply bar right inside the corner popup
                                ui.horizontal(|ui| {
                                    let input_w = (ui.available_width() - 58.0).max(160.0);
                                    let te_resp = ui.add_sized(
                                        [input_w, 29.0],
                                        egui::TextEdit::singleline(&mut draft_local)
                                            .hint_text(
                                                RichText::new(tr(
                                                    en,
                                                    "Trả lời nhanh… (Enter để gửi)",
                                                    "Quick reply… (Enter to send)",
                                                ))
                                                .color(pal.text_muted),
                                            )
                                            .margin(Margin::symmetric(8.0, 5.0))
                                            .font(FontId::proportional(12.0)),
                                    );
                                    if te_resp.has_focus() {
                                        paused = true;
                                    }
                                    let enter_send = te_resp.lost_focus()
                                        && vp_ctx.input(|i| i.key_pressed(Key::Enter));
                                    let btn_send = ui
                                        .add_sized(
                                            [50.0, 29.0],
                                            egui::Button::new(
                                                RichText::new(tr(en, "Gửi", "Send"))
                                                    .size(12.0)
                                                    .color(pal.primary_fg)
                                                    .strong(),
                                            )
                                            .fill(pal.primary)
                                            .stroke(Stroke::NONE)
                                            .rounding(Rounding::same(6.0)),
                                        )
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .clicked();
                                    if (enter_send || btn_send) && !draft_local.trim().is_empty() {
                                        quick_reply_send = Some((
                                            tid_cl.clone(),
                                            is_grp,
                                            draft_local.trim().to_string(),
                                        ));
                                        draft_local.clear();
                                        close_popup = true;
                                    }
                                });
                            }

                            let frac = if paused {
                                1.0_f32
                            } else {
                                (1.0 - (elapsed_ms as f32 / POPUP_DURATION_MS as f32))
                                    .clamp(0.0, 1.0)
                            };
                            let bar_y = full_rect.bottom() + 5.0;
                            ui.painter().rect_filled(
                                Rect::from_min_size(
                                    Pos2::new(full_rect.left(), bar_y),
                                    Vec2::new(full_rect.width() * frac, 2.5),
                                ),
                                Rounding::same(1.25),
                                pal.primary,
                            );
                        });
                    if close_popup {
                        vp_ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                    }
                });

                #[cfg(target_os = "windows")]
                {
                    popup.frameless_synced = frameless_synced;
                }
                popup.reply_draft = draft_local;
                if paused {
                    popup.created_at = std::time::Instant::now();
                }
            }
        }
        if close_popup {
            self.incoming_popup = None;
            #[cfg(target_os = "windows")]
            self.win_post_notify_action.schedule(false);
            ctx.request_repaint();
        }
        if allow_interact {
            if let Some((tid, is_group, text)) = quick_reply_send {
                let now_ts = crate::login::unix_now() as i64;
                let now_time = crate::ui::clock();
                if let Some(t) = self.threads.iter_mut().find(|t| t.id == tid) {
                    t.preview = format!("Bạn: {text}");
                    t.time = now_time.clone();
                    t.messages.push(ChatMessage {
                        id: format!("local_{now_ts}"),
                        sender: "Bạn".into(),
                        text: text.clone(),
                        time: now_time,
                        is_outgoing: true,
                        ts: now_ts,
                        ..Default::default()
                    });
                }
                self.unread_counts.remove(&tid);
                if let Some(tx) = WORKER_TX.get() {
                    let _ = tx.send(WorkerCmd::SendMessage {
                        account_uin: self.user_uin.clone(),
                        to_id: tid,
                        text,
                        mentions: Vec::new(),
                        is_group,
                        op_id: 0,
                        draft_revision: None,
                    });
                }
                self.show_toast(format!(
                    "{} {}",
                    lucide::CHECK,
                    tr(en, "Đã gửi trả lời nhanh", "Quick reply sent")
                ));
            }
            if let Some(tid) = jump_to_tid {
                if let Some(idx) = self.threads.iter().position(|t| t.id == tid) {
                    let is_hidden = self
                        .threads
                        .get(idx)
                        .map(|t| t.presentation.hidden)
                        .unwrap_or(false);
                    if !self.is_thread_hidden_locked(&tid, is_hidden) {
                        self.switch_thread_with_draft(idx);
                        self.unread_counts.remove(&tid);
                        self.reaction_unread_counts.remove(&tid);
                        let total_unread: usize = self.unread_counts.values().sum();
                        let title = if total_unread > 0 {
                            format!("({total_unread}) ctdozlite")
                        } else {
                            "ctdozlite".to_string()
                        };
                        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
                    }
                }
                #[cfg(target_os = "windows")]
                {
                    self.win_post_notify_action.schedule(true);
                    ctx.request_repaint();
                }
                #[cfg(not(target_os = "windows"))]
                {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
            }
        }

        if screen.width() < 64.0 || screen.height() < 64.0 {
            return;
        }

        if !super::toast_overlay_allows_standard_toast(is_locked) {
            return;
        }
        let Some((ref text, ts)) = self.toast_notice else {
            return;
        };
        let text = text.clone();
        let reveal_path = if allow_interact {
            self.toast_reveal_path.clone()
        } else {
            None
        };
        // A toast with a button stays longer so there is time to reach it.
        let lifetime = if reveal_path.is_some() { 6000 } else { 2500 };
        let limit = Duration::from_millis(lifetime);
        let elapsed = ts.elapsed();
        if elapsed >= limit {
            self.toast_notice = None;
            self.toast_reveal_path = None;
            return;
        }
        ctx.request_repaint_after(limit.saturating_sub(elapsed).max(Duration::from_millis(50)));
        let slide = if self.settings.animations_enabled {
            let dur = (0.16 / self.settings.normalized_animation_speed()).max(0.04);
            let t = (elapsed.as_secs_f32() / dur).clamp(0.0, 1.0);
            if t < 1.0 {
                ctx.request_repaint();
            }
            1.0 - (1.0 - t).powi(3)
        } else {
            1.0
        };
        let (area_resp, _card_rect, reveal_clicked) = if en {
            show_floating_toast_notice_i18n(
                ctx,
                pal,
                &text,
                slide,
                screen,
                reveal_path.is_some(),
                true,
            )
        } else {
            show_floating_toast_notice(ctx, pal, &text, slide, screen, reveal_path.is_some())
        };
        if let Some(path) = reveal_path {
            if reveal_clicked {
                super::reveal_in_file_manager(&path);
                self.toast_notice = None;
                self.toast_reveal_path = None;
            } else if ctx
                .input(|i| i.pointer.hover_pos())
                .is_some_and(|p| area_resp.rect.contains(p))
            {
                // Hold the toast while the pointer is on it; restart the countdown with the
                // slide-in already finished.
                if let Some((_, ts)) = self.toast_notice.as_mut() {
                    *ts = std::time::Instant::now() - Duration::from_millis(1000);
                }
                ctx.request_repaint_after(Duration::from_millis(1000));
            }
        }
    }

    /// Open the phone lookup modal (if not already open) and dispatch a generation-gated query.
    pub(super) fn trigger_phone_lookup(&mut self, phone: String) {
        self.phone_modal_open = true;
        self.phone_modal_input = phone.clone();
        self.phone_lookup_loading = true;
        self.phone_lookup_error = None;
        self.phone_lookup_result = None;
        let request_id = self.phone_lookup_gate.begin();
        if let Some(tx) = WORKER_TX.get() {
            let _ = tx.send(WorkerCmd::LookupPhone { request_id, phone });
        }
    }

    pub(super) fn render_phone_lookup_modal(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        if !self.phone_modal_open {
            return;
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.phone_modal_open = false;
            self.phone_lookup_gate.cancel();
            self.phone_lookup_loading = false;
            return;
        }

        let en = self.is_en();
        let mut open = true;
        let mut trigger_lookup: Option<String> = None;
        let mut open_chat_user: Option<crate::chat::PhoneLookupResult> = None;
        let mut add_friend_user: Option<(String, String)> = None;

        egui::Window::new(tr(
            en,
            "Tìm kiếm Số điện thoại & Kết bạn Zalo",
            "Find by Phone & Add Friend",
        ))
        .id(Id::new("phone_lookup_modal_window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .default_width((ctx.screen_rect().width() * 0.78).clamp(280.0, 390.0))
            .frame(
                egui::Frame::window(&ctx.style())
                    .fill(pal.bg_elevated)
                    .rounding(Rounding::same(14.0))
                    .stroke(Stroke::new(1.2_f32, pal.primary))
                    .inner_margin(Margin::symmetric(20.0, 16.0)),
            )
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(tr(
                        en,
                        "Nhập số điện thoại để tìm tài khoản Zalo (VD: 0912345678 hoặc +84...):",
                        "Enter a phone number to find a Zalo account (e.g. 0912345678 or +84...):",
                    ))
                    .size(12.2)
                    .color(pal.text_secondary),
                );
                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    let te = egui::TextEdit::singleline(&mut self.phone_modal_input)
                        .hint_text(tr(en, "Số điện thoại Zalo...", "Zalo phone number..."))
                        .margin(Margin::symmetric(10.0, 7.0))
                        .desired_width(250.0);
                    let resp = ui.add(te);
                    let enter = (resp.lost_focus() || resp.has_focus())
                        && ui.input(|i| i.key_pressed(Key::Enter));

                    let search_btn = egui::Button::new(
                        RichText::new(tr(en, "Tìm kiếm", "Search"))
                            .size(12.8)
                            .color(Color32::WHITE)
                            .strong(),
                    )
                    .fill(pal.primary)
                    .rounding(Rounding::same(8.0))
                    .min_size(Vec2::new(88.0, 32.0));

                    if (ui
                        .add(search_btn)
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                        || enter)
                        && !self.phone_modal_input.trim().is_empty()
                    {
                        trigger_lookup = Some(self.phone_modal_input.trim().to_string());
                    }
                });

                ui.add_space(12.0);

                if self.phone_lookup_loading {
                    ui.vertical_centered(|ui| {
                        ui.add_space(16.0);
                        ui.spinner();
                        ui.add_space(6.0);
                        let loading_msg = tr(
                            en,
                            "Đang tra cứu hồ sơ Zalo theo số điện thoại…",
                            "Looking up Zalo profile by phone number…",
                        );
                        crate::gui::theme::a11y_live_region(
                            ui,
                            Id::new("phone_lookup_loading_live"),
                            loading_msg,
                            false,
                        );
                        ui.label(RichText::new(loading_msg).size(12.5).color(pal.text_secondary));
                        ui.add_space(12.0);
                    });
                } else if let Some(ref err) = self.phone_lookup_error {
                    let err_msg = if en {
                        format!("Lookup failed: {err}")
                    } else {
                        format!("Tra cứu thất bại: {err}")
                    };
                    crate::gui::theme::a11y_live_region(
                        ui,
                        Id::new("phone_lookup_error_live"),
                        &err_msg,
                        true,
                    );
                    egui::Frame::none()
                        .fill(pal.soft_tint(pal.danger))
                        .stroke(Stroke::new(1.0_f32, pal.soft_stroke(pal.danger)))
                        .rounding(Rounding::same(10.0))
                        .inner_margin(Margin::symmetric(12.0, 10.0))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(err_msg)
                                    .size(12.5)
                                    .color(pal.danger_text)
                                    .strong(),
                            );
                            let retry_phone = self.phone_modal_input.trim().to_string();
                            if !retry_phone.is_empty() {
                                ui.add_space(8.0);
                                if crate::gui::theme::a11y_compact_button(
                                    ui,
                                    tr(en, "Thử lại", "Retry"),
                                    tr(en, "Thử tra cứu lại số điện thoại", "Retry phone lookup"),
                                    crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                )
                                .clicked()
                                {
                                    trigger_lookup = Some(retry_phone);
                                }
                            }
                        });
                } else if let Some(ref prof) = self.phone_lookup_result {
                    egui::Frame::none()
                        .fill(pal.bg_input)
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .rounding(Rounding::same(12.0))
                        .inner_margin(Margin::symmetric(14.0, 12.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (av_rect, _) =
                                    ui.allocate_exact_size(Vec2::splat(54.0), Sense::hover());
                                paint_user_avatar(
                                    ui.painter(),
                                    av_rect.center(),
                                    27.0,
                                    &prof.display_name,
                                    false,
                                    Some(prof.avatar.as_str()),
                                    &self.sticker_textures,
                                    &mut self.loading_stickers,
                                );

                                ui.add_space(6.0);
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(&prof.display_name)
                                                .size(15.0)
                                                .color(pal.text_primary)
                                                .strong(),
                                        );
                                        let (f_lbl, f_col) = match prof.friendship {
                                            crate::chat::FriendshipStatus::Friend => (
                                                format!(
                                                    "{} {}",
                                                    lucide::CHECK,
                                                    tr(en, "Bạn bè", "Friends")
                                                ),
                                                pal.accent_online,
                                            ),
                                            crate::chat::FriendshipStatus::IncomingPending => (
                                                tr(en, "Chờ bạn đồng ý", "Awaiting approval")
                                                    .to_string(),
                                                pal.primary_hover,
                                            ),
                                            crate::chat::FriendshipStatus::OutgoingPending => (
                                                tr(en, "Đã gửi lời mời", "Request sent")
                                                    .to_string(),
                                                pal.warning,
                                            ),
                                            crate::chat::FriendshipStatus::Stranger => (
                                                tr(en, "Chưa kết bạn", "Not friends").to_string(),
                                                pal.stranger_fg(),
                                            ),
                                            crate::chat::FriendshipStatus::Unknown => (
                                                tr(en, "Đang kiểm tra…", "Checking…").to_string(),
                                                pal.text_muted,
                                            ),
                                        };
                                        egui::Frame::none()
                                            .fill(pal.soft_tint(f_col))
                                            .stroke(Stroke::new(1.0_f32, pal.soft_stroke(f_col)))
                                            .rounding(Rounding::same(5.0))
                                            .inner_margin(Margin::symmetric(6.0, 2.0))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new(f_lbl)
                                                        .size(10.5)
                                                        .color(f_col)
                                                        .strong(),
                                                );
                                            });
                                    });
                                    ui.label(
                                        RichText::new(if en {
                                            format!("Phone: {} · UID: {}", prof.phone, prof.user_id)
                                        } else {
                                            format!("SĐT: {} · UID: {}", prof.phone, prof.user_id)
                                        })
                                        .size(11.5)
                                        .color(pal.text_secondary),
                                    );
                                    if !prof.status.is_empty() {
                                        ui.label(
                                            RichText::new(&prof.status)
                                                .size(11.5)
                                                .color(pal.text_muted),
                                        );
                                    }
                                });
                            });

                            ui.add_space(12.0);
                            ui.horizontal(|ui| {
                                let chat_btn = egui::Button::new(
                                    RichText::new(tr(en, "Nhắn tin ngay", "Message now"))
                                        .size(12.5)
                                        .color(Color32::WHITE)
                                        .strong(),
                                )
                                .fill(pal.primary)
                                .rounding(Rounding::same(8.0))
                                .min_size(Vec2::new(155.0, 32.0));
                                if ui
                                    .add(chat_btn)
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    open_chat_user = Some(prof.clone());
                                }

                                match prof.friendship {
                                    crate::chat::FriendshipStatus::Friend => {
                                        let badge_btn = egui::Button::new(
                                            RichText::new(format!(
                                                "{} {}",
                                                lucide::CHECK,
                                                tr(en, "Đã là bạn bè", "Already friends")
                                            ))
                                            .size(12.2)
                                            .color(pal.accent_online)
                                            .strong(),
                                        )
                                        .fill(pal.soft_tint(pal.accent_online))
                                        .stroke(Stroke::new(1.0_f32, pal.soft_stroke(pal.accent_online)))
                                        .rounding(Rounding::same(8.0))
                                        .min_size(Vec2::new(155.0, 32.0));
                                        ui.add_enabled(false, badge_btn);
                                    }
                                    crate::chat::FriendshipStatus::OutgoingPending => {
                                        let pending_btn = egui::Button::new(
                                            RichText::new(tr(en, "Đã gửi lời mời", "Request sent"))
                                                .size(12.2)
                                                .color(pal.warning)
                                                .strong(),
                                        )
                                        .fill(pal.soft_tint(pal.warning))
                                        .stroke(Stroke::new(1.0_f32, pal.soft_stroke(pal.warning)))
                                        .rounding(Rounding::same(8.0))
                                        .min_size(Vec2::new(155.0, 32.0));
                                        ui.add_enabled(false, pending_btn);
                                    }
                                    crate::chat::FriendshipStatus::IncomingPending => {
                                        let accept_btn = egui::Button::new(
                                            RichText::new(format!(
                                                "{} {}",
                                                lucide::CHECK,
                                                tr(en, "Đồng ý kết bạn", "Accept request")
                                            ))
                                            .size(12.5)
                                            .color(Color32::WHITE)
                                            .strong(),
                                        )
                                        .fill(pal.accent_online)
                                        .rounding(Rounding::same(8.0))
                                        .min_size(Vec2::new(155.0, 32.0));
                                        if ui
                                            .add(accept_btn)
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .clicked()
                                        {
                                            add_friend_user = Some((
                                                prof.user_id.clone(),
                                                prof.display_name.clone(),
                                            ));
                                        }
                                    }
                                    _ => {
                                        let friend_btn = egui::Button::new(
                                            RichText::new(format!(
                                                "{} {}",
                                                lucide::USER_PLUS,
                                                tr(en, "Kết bạn Zalo", "Add friend")
                                            ))
                                            .size(12.5)
                                            .color(pal.accent_online)
                                            .strong(),
                                        )
                                        .fill(pal.soft_tint(pal.accent_online))
                                        .stroke(Stroke::new(1.0_f32, pal.soft_stroke(pal.accent_online)))
                                        .rounding(Rounding::same(8.0))
                                        .min_size(Vec2::new(155.0, 32.0));
                                        if ui
                                            .add(friend_btn)
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .clicked()
                                        {
                                            add_friend_user = Some((
                                                prof.user_id.clone(),
                                                prof.display_name.clone(),
                                            ));
                                        }
                                    }
                                }
                            });
                        });
                } else {
                    ui.label(
                        RichText::new(tr(
                            en,
                            "Nhập số điện thoại rồi bấm Tìm kiếm để xem tài khoản.",
                            "Enter a phone number above and click Search to view an account.",
                        ))
                        .size(12.2)
                        .color(pal.text_muted),
                    );
                }
            });

        if let Some(phone_q) = trigger_lookup {
            self.trigger_phone_lookup(phone_q);
        }

        if let Some(prof) = open_chat_user {
            let fallback = Thread {
                presentation: Default::default(),
                unread: Default::default(),
                id: prof.user_id.clone(),
                name: prof.display_name.clone(),
                preview: if en {
                    format!("Phone: {}", prof.phone)
                } else {
                    format!("SĐT: {}", prof.phone)
                },
                time: crate::ui::clock(),
                avatar: if prof.avatar.is_empty() {
                    None
                } else {
                    Some(prof.avatar)
                },
                is_group: false,
                messages: Vec::new(),
                vanish: None,
            };
            self.open_conversation_by_id(&prof.user_id, Some(fallback), Default::default());
            self.search_query.clear();
            self.phone_modal_open = false;
            self.show_toast(if en {
                format!("Opened conversation with {}", prof.display_name)
            } else {
                format!("Đã mở cuộc trò chuyện với {}", prof.display_name)
            });
        }

        if let Some((uid, uname)) = add_friend_user {
            if let Some(tx) = WORKER_TX.get() {
                let _ = tx.send(WorkerCmd::AddFriend {
                    user_id: uid,
                    user_name: uname.clone(),
                });
            }
            self.show_toast(if en {
                format!("Sending friend request to {uname}…")
            } else {
                format!("Đang gửi lời mời kết bạn tới {uname}…")
            });
        }

        if !open {
            self.phone_modal_open = false;
            self.phone_lookup_gate.cancel();
            self.phone_lookup_loading = false;
        }
    }

    pub(super) fn render_hidden_pin_modal(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        let Some(mut st) = self.hidden_pin_modal.take() else {
            return;
        };
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            return;
        }

        let en = self.is_en();
        let mut close = false;
        let screen = ctx.screen_rect();
        egui::Area::new(Id::new("hidden_pin_modal_scrim"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter().rect_filled(
                    rect,
                    Rounding::ZERO,
                    Color32::from_black_alpha(if pal.is_dark { 170 } else { 110 }),
                );
                if resp.clicked() {
                    close = true;
                }
            });

        let sanitize_pin4 = |buf: &mut String| {
            buf.retain(|c| c.is_ascii_digit());
            if buf.len() > 4 {
                buf.truncate(4);
            }
        };

        let title = match &st.action {
            HiddenPinAction::Setup => tr(en, "Thiết lập mã PIN ẩn trò chuyện", "Set up hidden chat PIN"),
            HiddenPinAction::Change => tr(en, "Đổi mã PIN ẩn trò chuyện", "Change hidden chat PIN"),
            HiddenPinAction::Disable => tr(en, "Tắt mã PIN ẩn trò chuyện", "Disable hidden chat PIN"),
            HiddenPinAction::ResetAll => tr(en, "Quên mã PIN ẩn trò chuyện?", "Forgot hidden chat PIN?"),
            HiddenPinAction::UnlockThread { .. } => tr(en, "Mở khoá cuộc trò chuyện ẩn", "Unlock hidden conversation"),
            HiddenPinAction::UnhideThread { .. } => tr(en, "Bỏ ẩn cuộc trò chuyện", "Unhide conversation"),
        };

        let mw = (screen.width() - 32.0).clamp(260.0, 360.0);
        egui::Window::new("hidden_pin_modal_win")
            .id(Id::new("hidden_pin_modal_win"))
            .order(egui::Order::Foreground)
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(mw, 0.0))
            .frame(
                egui::Frame::none()
                    .fill(pal.bg_elevated)
                    .stroke(Stroke::new(1.2_f32, pal.border))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(Margin::same(18.0)),
            )
            .show(ctx, |ui| {
                let iw = (mw - 36.0).max(200.0);
                ui.set_min_width(iw);
                ui.set_max_width(iw);

                ui.horizontal(|ui| {
                    ui.label(RichText::new(title).size(15.0).color(pal.text_primary).strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (cr, c_resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                        if c_resp.hovered() {
                            ui.painter().rect_filled(cr, Rounding::same(6.0), pal.bg_hover);
                        }
                        draw_lucide_icon(ui.painter(), cr.center(), lucide::X, 14.0, pal.text_secondary);
                        let close_lbl = tr(en, "Đóng (Esc)", "Close (Esc)");
                        let (_, c_act) = crate::gui::theme::a11y_button(
                            ui,
                            c_resp.on_hover_cursor(CursorIcon::PointingHand),
                            close_lbl,
                            true,
                            pal,
                            Rounding::same(6.0),
                            false,
                        );
                        if c_act {
                            close = true;
                        }
                    });
                });
                ui.add_space(6.0);

                let subtitle = match &st.action {
                    HiddenPinAction::Setup => tr(
                        en,
                        "Nhập mã PIN gồm 4 chữ số để khoá riêng các cuộc trò chuyện đã ẩn.",
                        "Enter a 4-digit PIN to lock your hidden conversations.",
                    ),
                    HiddenPinAction::Change => tr(
                        en,
                        "Xác nhận mã PIN hiện tại rồi nhập mã PIN 4 chữ số mới.",
                        "Confirm your current PIN, then enter a new 4-digit PIN.",
                    ),
                    HiddenPinAction::Disable => tr(
                        en,
                        "Nhập mã PIN hiện tại để tắt bảo vệ mã PIN cho các cuộc trò chuyện ẩn.",
                        "Enter your current PIN to disable PIN protection for hidden conversations.",
                    ),
                    HiddenPinAction::ResetAll => tr(
                        en,
                        "Thao tác này sẽ xoá mã PIN hiện tại và bỏ ẩn toàn bộ các cuộc trò chuyện đang ẩn trên thiết bị. Lịch sử tin nhắn vẫn được giữ nguyên.",
                        "This will delete the current PIN and unhide all hidden conversations on this device. Message history will be preserved.",
                    ),
                    HiddenPinAction::UnlockThread { .. } => tr(
                        en,
                        "Nhập mã PIN 4 số để xem nội dung cuộc trò chuyện này.",
                        "Enter your 4-digit PIN to view this conversation.",
                    ),
                    HiddenPinAction::UnhideThread { .. } => tr(
                        en,
                        "Nhập mã PIN 4 số để xác nhận bỏ ẩn cuộc trò chuyện này.",
                        "Enter your 4-digit PIN to confirm unhiding this conversation.",
                    ),
                };
                ui.label(RichText::new(subtitle).size(12.2).color(pal.text_secondary));
                ui.add_space(10.0);

                let mut enter_pressed = false;
                let need_current = matches!(
                    st.action,
                    HiddenPinAction::Change
                        | HiddenPinAction::Disable
                        | HiddenPinAction::UnlockThread { .. }
                        | HiddenPinAction::UnhideThread { .. }
                );
                let need_new = matches!(st.action, HiddenPinAction::Setup | HiddenPinAction::Change);

                if need_current {
                    let cur_lbl = match st.action {
                        HiddenPinAction::UnlockThread { .. } | HiddenPinAction::UnhideThread { .. } => {
                            tr(en, "Mã PIN (4 chữ số)", "PIN (4 digits)")
                        }
                        _ => tr(en, "Mã PIN hiện tại", "Current PIN"),
                    };
                    ui.label(RichText::new(cur_lbl).size(12.0).color(pal.text_primary));
                    let resp = ui.add_sized(
                        [iw, 30.0],
                        egui::TextEdit::singleline(&mut st.current_pin)
                            .password(true)
                            .vertical_align(Align::Center)
                            .hint_text("••••"),
                    );
                    if st.focus_pending {
                        resp.request_focus();
                        st.focus_pending = false;
                    }
                    if resp.changed() {
                        sanitize_pin4(&mut st.current_pin);
                        st.error = None;
                    }
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        enter_pressed = true;
                    }
                    ui.add_space(8.0);
                }

                if need_new {
                    ui.label(RichText::new(tr(en, "Mã PIN mới (4 chữ số)", "New PIN (4 digits)")).size(12.0).color(pal.text_primary));
                    let resp_new = ui.add_sized(
                        [iw, 30.0],
                        egui::TextEdit::singleline(&mut st.new_pin)
                            .password(true)
                            .vertical_align(Align::Center)
                            .hint_text("••••"),
                    );
                    if st.focus_pending {
                        resp_new.request_focus();
                        st.focus_pending = false;
                    }
                    if resp_new.changed() {
                        sanitize_pin4(&mut st.new_pin);
                        st.error = None;
                    }
                    ui.add_space(8.0);

                    ui.label(RichText::new(tr(en, "Xác nhận mã PIN", "Confirm PIN")).size(12.0).color(pal.text_primary));
                    let resp_cfm = ui.add_sized(
                        [iw, 30.0],
                        egui::TextEdit::singleline(&mut st.confirm_pin)
                            .password(true)
                            .vertical_align(Align::Center)
                            .hint_text("••••"),
                    );
                    if resp_cfm.changed() {
                        sanitize_pin4(&mut st.confirm_pin);
                        st.error = None;
                    }
                    if resp_cfm.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        enter_pressed = true;
                    }
                    ui.add_space(8.0);
                }

                if let Some(ref err) = st.error {
                    ui.label(RichText::new(err).size(12.0).color(pal.danger_text));
                    ui.add_space(6.0);
                }

                let mut submit = enter_pressed;
                ui.horizontal(|ui| {
                    let confirm_btn = match st.action {
                        HiddenPinAction::Setup => settings_btn_primary(ui, tr(en, "Lưu mã PIN", "Save PIN"), pal),
                        HiddenPinAction::Change => settings_btn_primary(ui, tr(en, "Đổi mã PIN", "Change PIN"), pal),
                        HiddenPinAction::Disable => settings_btn_danger(ui, tr(en, "Tắt mã PIN", "Disable PIN"), pal),
                        HiddenPinAction::ResetAll => {
                            settings_btn_danger(ui, tr(en, "Xoá PIN & bỏ ẩn tất cả", "Clear PIN & unhide all"), pal)
                        }
                        HiddenPinAction::UnlockThread { .. } => settings_btn_primary(ui, tr(en, "Mở khoá", "Unlock"), pal),
                        HiddenPinAction::UnhideThread { .. } => settings_btn_primary(ui, tr(en, "Bỏ ẩn", "Unhide"), pal),
                    };
                    if confirm_btn.clicked() {
                        submit = true;
                    }
                    if settings_btn_secondary(ui, tr(en, "Huỷ", "Cancel"), pal).clicked() {
                        close = true;
                    }
                    if matches!(
                        st.action,
                        HiddenPinAction::UnlockThread { .. } | HiddenPinAction::UnhideThread { .. }
                    ) {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Label::new(
                                        RichText::new(tr(en, "Quên mã PIN?", "Forgot PIN?")).size(11.8).color(pal.link_text),
                                    )
                                    .sense(Sense::click()),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                st.action = HiddenPinAction::ResetAll;
                                st.current_pin.clear();
                                st.error = None;
                            }
                        });
                    }
                });

                if submit && !close {
                    match st.action.clone() {
                        HiddenPinAction::Setup => {
                            if let Err(msg) = crate::app_lock::validate_passcode(
                                crate::app_lock::PasscodeMode::Pin4,
                                &st.new_pin,
                            ) {
                                st.error = Some(tr(en, msg, "PIN must be exactly 4 digits (0-9)").to_string());
                            } else if st.new_pin != st.confirm_pin {
                                st.error = Some(tr(en, "Mã PIN xác nhận không khớp", "Confirmation PIN does not match").to_string());
                            } else {
                                match crate::app_lock::create_hidden_pin_digest(&st.new_pin) {
                                    Ok((salt, hash)) => {
                                        self.settings.hidden_chat_pin_enabled = true;
                                        self.settings.hidden_chat_pin_salt = salt;
                                        self.settings.hidden_chat_pin_hash = hash;
                                        self.unlocked_hidden_threads.clear();
                                        self.hidden_pin_search_cache = (String::new(), false);
                                        self.thread_list_cache = None;
                                        self.settings.save();
                                        self.show_toast(tr(en, "🔒 Đã bật mã PIN bảo vệ cuộc trò chuyện ẩn", "🔒 Hidden chat PIN enabled"));
                                        close = true;
                                    }
                                    Err(e) => st.error = Some(e.to_string()),
                                }
                            }
                        }
                        HiddenPinAction::Change => {
                            if !crate::app_lock::verify_hidden_pin_digest(
                                &st.current_pin,
                                &self.settings.hidden_chat_pin_salt,
                                &self.settings.hidden_chat_pin_hash,
                            ) {
                                st.error = Some(tr(en, "Mã PIN hiện tại không đúng", "Current PIN is incorrect").to_string());
                            } else if let Err(msg) = crate::app_lock::validate_passcode(
                                crate::app_lock::PasscodeMode::Pin4,
                                &st.new_pin,
                            ) {
                                st.error = Some(tr(en, msg, "PIN must be exactly 4 digits (0-9)").to_string());
                            } else if st.new_pin != st.confirm_pin {
                                st.error = Some(tr(en, "Mã PIN mới xác nhận không khớp", "New confirmation PIN does not match").to_string());
                            } else {
                                match crate::app_lock::create_hidden_pin_digest(&st.new_pin) {
                                    Ok((salt, hash)) => {
                                        self.settings.hidden_chat_pin_enabled = true;
                                        self.settings.hidden_chat_pin_salt = salt;
                                        self.settings.hidden_chat_pin_hash = hash;
                                        self.unlocked_hidden_threads.clear();
                                        self.hidden_pin_search_cache = (String::new(), false);
                                        self.thread_list_cache = None;
                                        self.settings.save();
                                        self.show_toast(tr(en, "✅ Đã đổi mã PIN ẩn trò chuyện", "✅ Hidden chat PIN updated"));
                                        close = true;
                                    }
                                    Err(e) => st.error = Some(e.to_string()),
                                }
                            }
                        }
                        HiddenPinAction::Disable => {
                            if !crate::app_lock::verify_hidden_pin_digest(
                                &st.current_pin,
                                &self.settings.hidden_chat_pin_salt,
                                &self.settings.hidden_chat_pin_hash,
                            ) {
                                st.error = Some(tr(en, "Mã PIN hiện tại không đúng", "Current PIN is incorrect").to_string());
                            } else {
                                self.settings.hidden_chat_pin_enabled = false;
                                self.settings.hidden_chat_pin_salt.clear();
                                self.settings.hidden_chat_pin_hash.clear();
                                self.unlocked_hidden_threads.clear();
                                self.hidden_pin_search_cache = (String::new(), false);
                                self.thread_list_cache = None;
                                self.settings.save();
                                self.show_toast(tr(en, "Đã tắt mã PIN bảo vệ trò chuyện ẩn", "Hidden chat PIN disabled"));
                                close = true;
                            }
                        }
                        HiddenPinAction::ResetAll => {
                            let hidden_ids: Vec<(String, bool)> = self
                                .threads
                                .iter()
                                .filter(|t| self.is_thread_hidden(&t.id, t.presentation.hidden))
                                .map(|t| (t.id.clone(), t.is_group))
                                .collect();
                            self.settings.hidden_chat_pin_enabled = false;
                            self.settings.hidden_chat_pin_salt.clear();
                            self.settings.hidden_chat_pin_hash.clear();
                            self.settings.hidden_threads.clear();
                            self.unlocked_hidden_threads.clear();
                            self.hidden_pin_search_cache = (String::new(), false);
                            for t in &mut self.threads {
                                t.presentation.hidden = false;
                            }
                            self.thread_list_cache = None;
                            self.settings.save();
                            self.persist_threads_async();
                            if let Some(tx) = WORKER_TX.get() {
                                for (tid, is_group) in hidden_ids {
                                    let _ = tx.send(WorkerCmd::HideThread {
                                        thread_id: tid,
                                        is_group,
                                        hide: false,
                                    });
                                }
                            }
                            self.show_toast(tr(en, "Đã xoá mã PIN và bỏ ẩn tất cả cuộc trò chuyện", "PIN cleared and all conversations unhidden"));
                            close = true;
                        }
                        HiddenPinAction::UnlockThread {
                            idx,
                            thread_id,
                            is_group,
                        } => {
                            if !crate::app_lock::verify_hidden_pin_digest(
                                &st.current_pin,
                                &self.settings.hidden_chat_pin_salt,
                                &self.settings.hidden_chat_pin_hash,
                            ) {
                                st.error = Some(tr(en, "Mã PIN không đúng", "Incorrect PIN").to_string());
                            } else {
                                self.unlocked_hidden_threads.insert(thread_id.clone());
                                let resolved_idx = self
                                    .threads
                                    .iter()
                                    .position(|t| t.id == thread_id)
                                    .unwrap_or(idx);
                                if self.selected_thread_index != resolved_idx {
                                    self.switch_thread_with_draft(resolved_idx);
                                }
                                self.unread_counts.remove(&thread_id);
                                self.reaction_unread_counts.remove(&thread_id);
                                if let Some(t) = self.threads.get(resolved_idx) {
                                    if (is_group || self.is_thread_cloud(t))
                                        && t.messages.is_empty()
                                    {
                                        if let Some(tx) = WORKER_TX.get() {
                                            let _ = tx.send(WorkerCmd::LoadGroupHistory {
                                                group_id: thread_id,
                                                is_group,
                                                have: 0,
                                                user_initiated: false,
                                            });
                                        }
                                    }
                                }
                                self.thread_list_cache = None;
                                close = true;
                            }
                        }
                        HiddenPinAction::UnhideThread {
                            thread_id,
                            is_group,
                        } => {
                            if !crate::app_lock::verify_hidden_pin_digest(
                                &st.current_pin,
                                &self.settings.hidden_chat_pin_salt,
                                &self.settings.hidden_chat_pin_hash,
                            ) {
                                st.error = Some(tr(en, "Mã PIN không đúng", "Incorrect PIN").to_string());
                            } else {
                                self.apply_hide_thread(thread_id, is_group, false);
                                close = true;
                            }
                        }
                    }
                }
            });

        if !close {
            self.hidden_pin_modal = Some(st);
        }
    }

    pub(super) fn render_update_notification_modal(
        &mut self,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        if !self.update_modal_open {
            return;
        }
        let Some(info) = self.update_info.clone().filter(|u| u.has_update) else {
            self.update_modal_open = false;
            return;
        };
        if ctx.input(|i| i.key_pressed(Key::Escape)) && !self.update_downloading {
            self.update_modal_open = false;
            return;
        }

        let en = self.is_en();
        let mut open = true;
        let mut trigger_download = false;
        let mut skip_this_version = false;
        let mut remind_later = false;

        let screen = ctx.screen_rect();
        egui::Area::new(Id::new("update_modal_backdrop"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (r, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter().rect_filled(
                    r,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(0, 0, 0, if pal.is_dark { 155 } else { 95 }),
                );
                if resp.clicked() && !self.update_downloading {
                    open = false;
                }
            });

        let card_w = (screen.width() - 48.0).clamp(420.0, 560.0);
        egui::Area::new(Id::new("update_modal_card"))
            .order(egui::Order::Tooltip)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(pal.bg_elevated)
                    .rounding(Rounding::same(14.0))
                    .stroke(Stroke::new(1.2_f32, pal.border))
                    .shadow(egui::epaint::Shadow {
                        offset: Vec2::new(0.0, 12.0),
                        blur: 32.0,
                        spread: 0.0,
                        color: Color32::from_rgba_unmultiplied(0, 0, 0, 130),
                    })
                    .inner_margin(Margin::symmetric(22.0, 18.0))
                    .show(ui, |ui| {
                        let inner_w = card_w - 44.0;
                        ui.set_width(inner_w);

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{}  {}",
                                    lucide::SPARKLES,
                                    tr(
                                        en,
                                        "Có bản cập nhật mới từ GitHub Releases",
                                        "New update available on GitHub Releases",
                                    )
                                ))
                                .size(15.5)
                                .color(pal.text_primary)
                                .strong(),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let (x_r, x_resp) =
                                    ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                                if x_resp.hovered() {
                                    ui.painter().rect_filled(
                                        x_r,
                                        Rounding::same(6.0),
                                        pal.bg_hover,
                                    );
                                }
                                draw_lucide_icon(
                                    ui.painter(),
                                    x_r.center(),
                                    lucide::X,
                                    15.0,
                                    if x_resp.hovered() {
                                        pal.text_primary
                                    } else {
                                        pal.text_secondary
                                    },
                                );
                                if x_resp
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(tr(en, "Đóng (Esc)", "Close (Esc)"))
                                    .clicked()
                                    && !self.update_downloading
                                {
                                    open = false;
                                }
                            });
                        });

                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(10.0);

                        // 2. App Logo + Release Title + Version Transition Pill + Metadata
                        ui.horizontal(|ui| {
                            let (icon_r, _) =
                                ui.allocate_exact_size(Vec2::splat(46.0), Sense::hover());
                            if let Some(ref logo) = self.app_logo_texture {
                                ui.painter().image(
                                    logo.id(),
                                    icon_r,
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            } else {
                                ui.painter().rect_filled(
                                    icon_r,
                                    Rounding::same(11.0),
                                    pal.primary.linear_multiply(0.20),
                                );
                            }
                            ui.add_space(8.0);
                            ui.vertical(|ui| {
                                ui.set_max_width((inner_w - 62.0).max(200.0));
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&info.release_title)
                                            .size(14.2)
                                            .color(pal.text_primary)
                                            .strong(),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(5.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    egui::Frame::none()
                                        .fill(pal.primary.linear_multiply(0.18))
                                        .stroke(Stroke::new(
                                            1.0_f32,
                                            pal.primary.linear_multiply(0.45),
                                        ))
                                        .rounding(Rounding::same(6.0))
                                        .inner_margin(Margin::symmetric(8.0, 2.0))
                                        .show(ui, |ui| {
                                            ui.label(
                                                RichText::new(format!(
                                                    "v{}  ->  v{}",
                                                    info.current_version, info.latest_version
                                                ))
                                                .size(11.5)
                                                .color(pal.primary_hover)
                                                .strong(),
                                            );
                                        });

                                    let mut meta_parts = Vec::new();
                                    if !info.published_at.is_empty() {
                                        meta_parts.push(if en {
                                            format!("Released: {}", info.published_at)
                                        } else {
                                            format!("Phát hành: {}", info.published_at)
                                        });
                                    }
                                    if info.asset_size > 0 {
                                        let mb = (info.asset_size as f64) / (1024.0 * 1024.0);
                                        meta_parts.push(if en {
                                            format!("Size: {mb:.1} MB")
                                        } else {
                                            format!("Dung lượng: {mb:.1} MB")
                                        });
                                    }
                                    if info.expected_sha256.is_some() {
                                        meta_parts.push(format!(
                                            "{} {}",
                                            lucide::SHIELD_CHECK,
                                            tr(en, "Đã xác thực SHA-256", "SHA-256 verified")
                                        ));
                                    } else {
                                        meta_parts.push(
                                            tr(
                                                en,
                                                "⚠️ Thiếu mã SHA-256 (không thể tự cập nhật)",
                                                "⚠️ Missing SHA-256 checksum (auto-update unavailable)",
                                            )
                                            .to_string(),
                                        );
                                    }
                                    if !meta_parts.is_empty() {
                                        ui.label(
                                            RichText::new(meta_parts.join("  ·  "))
                                                .size(11.5)
                                                .color(pal.text_secondary),
                                        );
                                    }
                                });
                            });
                        });

                        // 3. Scrollable Release Notes Box (padded top & bottom so text is never clipped)
                        let bullets = extract_concise_changelog(&info.release_notes);
                        if !bullets.is_empty() {
                            ui.add_space(12.0);
                            egui::Frame::none()
                                .fill(pal.bg_input)
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .rounding(Rounding::same(10.0))
                                .inner_margin(Margin::symmetric(14.0, 12.0))
                                .show(ui, |ui| {
                                    ui.set_width(inner_w - 28.0);
                                    ui.label(
                                        RichText::new(if en {
                                            format!(
                                                "What's new & fixed in v{} (from GitHub Releases API):",
                                                info.latest_version
                                            )
                                        } else {
                                            format!(
                                                "Chi tiết cập nhật & sửa lỗi trong v{} (từ GitHub Releases API):",
                                                info.latest_version
                                            )
                                        })
                                        .size(12.2)
                                        .color(pal.text_primary)
                                        .strong(),
                                    );
                                    ui.add_space(8.0);
                                    egui::ScrollArea::vertical()
                                        .id_salt("update_modal_notes_scroll")
                                        .max_height(215.0)
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                            ui.add_space(2.0);
                                            for b in bullets.iter().take(20) {
                                                if let Some(e) = render_markdown_bullet_line(
                                                    ui,
                                                    b,
                                                    12.2,
                                                    pal.accent_online,
                                                    pal.text_secondary,
                                                    pal,
                                                ) {
                                                    self.show_toast(format!("⚠️ {e}"));
                                                }
                                                ui.add_space(6.0);
                                            }
                                            ui.add_space(2.0);
                                        });
                                });
                        }

                        if self.update_downloading {
                            ui.add_space(12.0);
                            let (dl_bytes, tot_bytes) = self.update_progress.unwrap_or((0, 0));
                            let frac = if tot_bytes > 0 {
                                (dl_bytes as f32 / tot_bytes as f32).clamp(0.0, 1.0)
                            } else {
                                0.35
                            };
                            let dl_mb = dl_bytes as f64 / (1024.0 * 1024.0);
                            let tot_mb = tot_bytes as f64 / (1024.0 * 1024.0);
                            let p_txt = if tot_bytes > 0 {
                                if en {
                                    format!(
                                        "Downloading update: {dl_mb:.1} / {tot_mb:.1} MB ({:.0}%)",
                                        frac * 100.0
                                    )
                                } else {
                                    format!(
                                        "Đang tải bản cập nhật: {dl_mb:.1} / {tot_mb:.1} MB ({:.0}%)",
                                        frac * 100.0
                                    )
                                }
                            } else if en {
                                format!("Downloading update: {dl_mb:.1} MB…")
                            } else {
                                format!("Đang tải bản cập nhật: {dl_mb:.1} MB…")
                            };
                            ui.add(egui::ProgressBar::new(frac).text(p_txt).animate(true));
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(tr(
                                    en,
                                    "Ứng dụng sẽ tự động xác thực SHA-256 và khởi động lại ngay khi tải xong.",
                                    "The app will verify SHA-256 and restart automatically after downloading.",
                                ))
                                .size(11.2)
                                .color(pal.text_muted),
                            );
                        } else if self.update_status.starts_with("Lỗi")
                            || self.update_status.starts_with("Error")
                            || self.update_status.starts_with("⚠️")
                        {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(&self.update_status)
                                    .size(12.0)
                                    .color(pal.danger),
                            );
                        }

                        // 4. Bottom Action Bar (Crisp high-contrast emerald primary button)
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            if info.download_url.is_some() && info.asset_name.is_some() {
                                let btn_lbl = if self.update_downloading {
                                    tr(en, "Đang cập nhật…", "Updating…").to_string()
                                } else if en {
                                    format!("Update now (v{})", info.latest_version)
                                } else {
                                    format!("Cập nhật ngay (v{})", info.latest_version)
                                };
                                let upd_btn = egui::Button::new(
                                    RichText::new(btn_lbl)
                                        .size(12.8)
                                        .color(Color32::WHITE)
                                        .strong(),
                                )
                                .fill(Color32::from_rgb(22, 163, 74))
                                .stroke(Stroke::new(1.0_f32, Color32::from_rgb(34, 197, 94)))
                                .rounding(Rounding::same(8.0))
                                .min_size(Vec2::new(168.0, 36.0));
                                if ui
                                    .add_enabled(!self.update_downloading, upd_btn)
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    trigger_download = true;
                                }
                            }

                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(format!(
                                            "{}  {}",
                                            lucide::GLOBE,
                                            tr(en, "Xem trên GitHub", "View on GitHub")
                                        ))
                                        .size(12.2)
                                        .color(pal.text_primary),
                                    )
                                    .fill(pal.bg_input)
                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                    .rounding(Rounding::same(8.0))
                                    .min_size(Vec2::new(134.0, 36.0)),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                if let Err(e) = open_external_url(&info.html_url) {
                                    self.show_toast(format!("⚠️ {e}"));
                                }
                            }

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add_enabled(
                                        !self.update_downloading,
                                        egui::Button::new(
                                            RichText::new(tr(en, "Để sau", "Later"))
                                                .size(12.2)
                                                .color(pal.text_primary),
                                        )
                                        .fill(pal.bg_input)
                                        .stroke(Stroke::new(1.0_f32, pal.border))
                                        .rounding(Rounding::same(8.0))
                                        .min_size(Vec2::new(68.0, 34.0)),
                                    )
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    remind_later = true;
                                }
                                if ui
                                    .add_enabled(
                                        !self.update_downloading,
                                        egui::Button::new(
                                            RichText::new(tr(en, "Bỏ qua bản này", "Skip this version"))
                                                .size(11.8)
                                                .color(pal.text_secondary),
                                        )
                                        .fill(Color32::TRANSPARENT)
                                        .rounding(Rounding::same(8.0))
                                        .min_size(Vec2::new(104.0, 34.0)),
                                    )
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    skip_this_version = true;
                                }
                            });
                        });
                    });
            });
        if trigger_download {
            if let (Some(dl_url), Some(asset_name)) =
                (info.download_url.clone(), info.asset_name.clone())
            {
                self.update_downloading = true;
                self.update_progress = Some((0, info.asset_size));
                if let Some(tx) = WORKER_TX.get() {
                    let _ = tx.send(WorkerCmd::DownloadAndApplyUpdate {
                        download_url: dl_url,
                        asset_name,
                        target_version: info.latest_version.clone(),
                        expected_sha256: info.expected_sha256.clone(),
                    });
                }
            }
        }
        if skip_this_version {
            self.settings.skipped_update_version = info.latest_version;
            self.settings.save();
            self.update_modal_open = false;
            self.update_banner_dismissed = true;
        }
        if remind_later || !open {
            self.update_modal_open = false;
        }
    }

    pub(super) fn render_delete_account_confirm_modal(
        &mut self,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        if !self.delete_account_confirm.open {
            return;
        }
        let deleting = self.delete_account_confirm.deleting;
        if !deleting && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.delete_account_confirm.cancel();
            return;
        }

        let en = self.is_en();
        let screen = ctx.screen_rect();
        let mut cancel_clicked = false;
        let mut confirm_clicked = false;
        let mut backdrop_click_pos: Option<Pos2> = None;

        egui::Area::new(Id::new("delete_account_confirm_backdrop"))
            .order(egui::Order::Tooltip)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (bg_r, bg_resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter().rect_filled(
                    bg_r,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(0, 0, 0, if pal.is_dark { 170 } else { 115 }),
                );
                if !deleting && bg_resp.clicked() {
                    backdrop_click_pos = bg_resp.interact_pointer_pos();
                }
            });

        let card_w = (screen.width() - 32.0).clamp(300.0, 440.0);
        let acct_name = self.delete_account_confirm.display_name.clone();
        let acct_sub = self.delete_account_confirm.subtitle.clone();
        let err_msg = self.delete_account_confirm.error.clone();

        let card_area = egui::Area::new(Id::new("delete_account_confirm_card"))
            .order(egui::Order::Tooltip)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(pal.bg_elevated)
                    .rounding(Rounding::same(14.0))
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .shadow(egui::epaint::Shadow {
                        offset: Vec2::new(0.0, 12.0),
                        blur: 32.0,
                        spread: 2.0,
                        color: Color32::from_black_alpha(if pal.is_dark { 150 } else { 42 }),
                    })
                    .inner_margin(Margin::symmetric(20.0, 18.0))
                    .show(ui, |ui| {
                        let inner_w = (card_w - 40.0).max(240.0);
                        ui.set_width(inner_w);

                        ui.horizontal(|ui| {
                            let (icon_r, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                            draw_icon_warning(ui.painter(), icon_r.center(), 17.0, pal.danger);
                            ui.add_space(6.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(tr(
                                        en,
                                        "Xóa dữ liệu tài khoản trên thiết bị này?",
                                        "Delete saved account data on this device?",
                                    ))
                                    .size(15.5)
                                    .color(pal.text_primary)
                                    .strong(),
                                )
                                .wrap(),
                            );
                        });

                        ui.add_space(10.0);
                        egui::Frame::none()
                            .fill(pal.bg_input)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .rounding(Rounding::same(9.0))
                            .inner_margin(Margin::symmetric(12.0, 8.0))
                            .show(ui, |ui| {
                                ui.set_width((inner_w - 24.0).max(180.0));
                                ui.label(
                                    RichText::new(&acct_name)
                                        .size(13.5)
                                        .color(pal.text_primary)
                                        .strong(),
                                );
                                if !acct_sub.is_empty() {
                                    ui.label(
                                        RichText::new(&acct_sub)
                                            .size(12.0)
                                            .color(pal.text_secondary),
                                    );
                                }
                            });

                        ui.add_space(10.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(if en {
                                    format!(
                                        "This will permanently delete the saved session, message history, caches, and local files for \"{acct_name}\" on this device. Your Zalo account will not be deleted."
                                    )
                                } else {
                                    format!(
                                        "Thao tác này sẽ xóa vĩnh viễn phiên đăng nhập, lịch sử tin nhắn, bộ nhớ đệm và tập tin cục bộ của \"{acct_name}\" trên thiết bị này. Tài khoản Zalo của bạn sẽ không bị xóa."
                                    )
                                })
                                .size(12.5)
                                .color(pal.text_secondary),
                            )
                            .wrap(),
                        );

                        if let Some(ref err) = err_msg {
                            ui.add_space(8.0);
                            crate::gui::theme::a11y_live_region(
                                ui,
                                Id::new("delete_account_error_live"),
                                err,
                                true,
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(if en {
                                        format!("Could not delete local data: {err}")
                                    } else {
                                        format!("Không thể xóa dữ liệu cục bộ: {err}")
                                    })
                                    .size(12.2)
                                    .color(pal.danger_text),
                                )
                                .wrap(),
                            );
                        }

                        ui.add_space(14.0);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let del_lbl = if deleting {
                                tr(en, "Đang xóa…", "Deleting…")
                            } else {
                                tr(en, "Xóa dữ liệu trên thiết bị", "Delete data on this device")
                            };
                            let del_btn = egui::Button::new(
                                RichText::new(del_lbl)
                                    .size(12.8)
                                    .color(Color32::WHITE)
                                    .strong(),
                            )
                            .fill(pal.danger)
                            .rounding(Rounding::same(8.0))
                            .min_size(Vec2::new(120.0, 32.0));
                            let del_resp = ui
                                .add_enabled(!deleting, del_btn)
                                .on_hover_cursor(CursorIcon::PointingHand);
                            if del_resp.clicked() {
                                confirm_clicked = true;
                            }

                            ui.add_space(8.0);

                            let cancel_btn = egui::Button::new(
                                RichText::new(tr(en, "Hủy", "Cancel"))
                                    .size(12.8)
                                    .color(pal.text_primary)
                                    .strong(),
                            )
                            .fill(settings_btn_fill_secondary(pal))
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .rounding(Rounding::same(8.0))
                            .min_size(Vec2::new(82.0, 32.0));
                            let cancel_resp = ui
                                .add_enabled(!deleting, cancel_btn)
                                .on_hover_cursor(CursorIcon::PointingHand);
                            if self.delete_account_confirm.focus_cancel_pending {
                                cancel_resp.request_focus();
                                self.delete_account_confirm.focus_cancel_pending = false;
                            }
                            if cancel_resp.clicked() {
                                cancel_clicked = true;
                            }
                        });
                    });
            });

        if backdrop_click_pos.is_some_and(|p| !card_area.response.rect.contains(p)) {
            cancel_clicked = true;
        }
        if cancel_clicked {
            self.delete_account_confirm.cancel();
        } else if confirm_clicked {
            self.submit_delete_saved_account();
        }
    }

    pub(super) fn render_schedule_modal(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        if !self.schedule_editor.open {
            return;
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.schedule_editor.close();
            return;
        }

        let en = self.is_en();
        let mut open = true;
        if self.schedule_editor.target_thread_id.is_empty() {
            if let Some(t) = self.threads.get(self.selected_thread_index) {
                self.schedule_editor.target_thread_id = t.id.clone();
                self.schedule_editor.target_thread_name = t.name.clone();
                self.schedule_editor.target_is_group = t.is_group;
            }
        }
        let cur_thread = if !self.schedule_editor.target_thread_id.is_empty() {
            Some((
                self.schedule_editor.target_thread_id.clone(),
                self.schedule_editor.target_thread_name.clone(),
                self.schedule_editor.target_is_group,
            ))
        } else {
            None
        };
        let now_ts = crate::login::unix_now() as i64;
        let mut submit_schedule = false;
        let mut action_send_now: Option<crate::scheduler::ScheduledMessage> = None;
        let mut action_cancel: Option<i64> = None;
        let mut action_edit: Option<crate::scheduler::ScheduledMessage> = None;

        let screen = ctx.screen_rect();
        let mut backdrop_clicked_pos: Option<Pos2> = None;
        egui::Area::new(Id::new("schedule_modal_backdrop"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (r, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter().rect_filled(
                    r,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(0, 0, 0, if pal.is_dark { 155 } else { 95 }),
                );
                if resp.clicked() {
                    backdrop_clicked_pos = resp.interact_pointer_pos();
                }
            });

        let card_w = (screen.width() - 48.0).clamp(380.0, 520.0);
        let card_area = egui::Area::new(Id::new("schedule_modal_card"))
            .order(egui::Order::Tooltip)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(pal.bg_elevated)
                    .rounding(Rounding::same(14.0))
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .shadow(egui::epaint::Shadow {
                        offset: Vec2::new(0.0, 8.0),
                        blur: 24.0,
                        spread: 0.0,
                        color: Color32::from_black_alpha(if pal.is_dark { 120 } else { 40 }),
                    })
                    .inner_margin(Margin::symmetric(20.0, 16.0))
                    .show(ui, |ui| {
                        let inner_w = card_w - 40.0;
                        ui.set_width(inner_w);

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(tr(
                                    en,
                                    "🕒 Hẹn giờ gửi tin nhắn & Nhắc hẹn",
                                    "🕒 Schedule Message & Reminder",
                                ))
                                .size(15.5)
                                .color(pal.text_primary)
                                .strong(),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let (close_r, close_resp) =
                                    ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                                if close_resp.hovered() {
                                    ui.painter().rect_filled(
                                        close_r,
                                        Rounding::same(7.0),
                                        pal.bg_hover,
                                    );
                                }
                                draw_lucide_icon(
                                    ui.painter(),
                                    close_r.center(),
                                    lucide::X,
                                    14.0,
                                    if close_resp.hovered() {
                                        pal.text_primary
                                    } else {
                                        pal.text_secondary
                                    },
                                );
                                if close_resp
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(tr(en, "Đóng (Esc)", "Close (Esc)"))
                                    .clicked()
                                {
                                    open = false;
                                }
                            });
                        });

                        ui.add_space(6.0);
                        ui.separator();
                        ui.add_space(8.0);

                        // Notice Banner: Client-side scheduling only (no remote server)
                        let (warn_bg, warn_border, warn_fg) = if pal.is_dark {
                            (
                                Color32::from_rgb(52, 41, 22),
                                Color32::from_rgb(245, 158, 11),
                                Color32::from_rgb(254, 243, 199),
                            )
                        } else {
                            (
                                Color32::from_rgb(255, 251, 235),
                                Color32::from_rgb(217, 119, 6),
                                Color32::from_rgb(146, 64, 14),
                            )
                        };
                        egui::Frame::none()
                            .fill(warn_bg)
                            .stroke(Stroke::new(1.2_f32, warn_border))
                            .rounding(Rounding::same(8.0))
                            .inner_margin(Margin::symmetric(12.0, 9.0))
                            .show(ui, |ui| {
                                ui.set_width(inner_w - 24.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(tr(
                                            en,
                                            "⚠ Lưu ý: Hiện tại ứng dụng không sử dụng máy chủ trung gian, nên chức năng hẹn giờ gửi tin nhắn chỉ khả dụng khi đang chạy ctdozlite.",
                                            "⚠ Note: This app does not use a relay server, so scheduled messages only send while ctdozlite is running.",
                                        ))
                                        .size(12.5)
                                        .color(warn_fg)
                                        .strong(),
                                    )
                                    .wrap(),
                                );
                            });
                        ui.add_space(8.0);

                        if let Some((_, ref tname, is_grp)) = cur_thread {
                            egui::Frame::none()
                                .fill(pal.bg_input)
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .rounding(Rounding::same(8.0))
                                .inner_margin(Margin::symmetric(12.0, 7.0))
                                .show(ui, |ui| {
                                    ui.set_width(inner_w - 24.0);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(if is_grp {
                                                tr(en, "👥 Nhóm đích:", "👥 Target group:")
                                            } else {
                                                tr(en, "👤 Người nhận:", "👤 Recipient:")
                                            })
                                            .size(12.0)
                                            .color(pal.text_secondary),
                                        );
                                        let disp_tname = if en && tname == "Cloud của tôi" {
                                            "My Cloud"
                                        } else {
                                            tname.as_str()
                                        };
                                        ui.label(
                                            RichText::new(truncate_chars(disp_tname, 38))
                                                .size(12.8)
                                                .color(pal.primary_hover)
                                                .strong(),
                                        );
                                    });
                                });
                            ui.add_space(10.0);
                        }

                        ui.label(
                            RichText::new(tr(en, "Nội dung tin nhắn sẽ gửi:", "Message to send:"))
                                .size(12.2)
                                .color(pal.text_secondary)
                                .strong(),
                        );
                        ui.add_space(4.0);
                        egui::Frame::none()
                            .fill(pal.bg_input)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .rounding(Rounding::same(9.0))
                            .inner_margin(Margin::symmetric(10.0, 8.0))
                            .show(ui, |ui| {
                                ui.add(
                                    egui::TextEdit::multiline(&mut self.schedule_editor.draft_text)
                                        .desired_rows(3)
                                        .frame(false)
                                        .desired_width(inner_w - 20.0)
                                        .hint_text(tr(
                                            en,
                                            "Nhập nội dung tin nhắn hẹn giờ hoặc lời nhắc...",
                                            "Enter scheduled message or reminder text...",
                                        )),
                                );
                            });

                        ui.add_space(12.0);
                        ui.label(
                            RichText::new(tr(en, "Chọn mốc thời gian nhanh:", "Quick schedule:"))
                                .size(12.2)
                                .color(pal.text_secondary)
                                .strong(),
                        );
                        ui.add_space(5.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let btn_w = (inner_w - 18.0) / 4.0;
                            for preset in [
                                crate::scheduler::SchedulePreset::In15Minutes,
                                crate::scheduler::SchedulePreset::In1Hour,
                                crate::scheduler::SchedulePreset::Today18h,
                                crate::scheduler::SchedulePreset::Tomorrow08h,
                            ] {
                                let resolved =
                                    crate::scheduler::resolve_schedule_preset(now_ts, preset);
                                let selected = self.schedule_editor.pending_deliver_at
                                    == Some(resolved.deliver_at);
                                let btn = egui::Button::new(
                                    RichText::new(resolved.label(en))
                                        .size(11.5)
                                        .color(if selected {
                                            pal.primary_hover
                                        } else {
                                            pal.text_primary
                                        })
                                        .strong(),
                                )
                                .fill(if selected {
                                    pal.soft_tint(pal.primary)
                                } else {
                                    pal.bg_input
                                })
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    if selected { pal.primary } else { pal.border },
                                ))
                                .rounding(Rounding::same(8.0))
                                .min_size(Vec2::new(btn_w, 32.0));
                                let target_tip = format!(
                                    "{} ({})",
                                    resolved.label(en),
                                    crate::scheduler::format_schedule_time(resolved.deliver_at)
                                );
                                if ui
                                    .add(btn)
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(target_tip)
                                    .clicked()
                                {
                                    self.schedule_editor.apply_resolved_preset(&resolved);
                                }
                            }
                        });

                        ui.add_space(12.0);
                        ui.label(
                            RichText::new(tr(
                                en,
                                "Thời gian gửi (xem trước hoặc nhập tùy chỉnh):",
                                "Send time (preview or enter custom time):",
                            ))
                            .size(12.2)
                            .color(pal.text_secondary)
                            .strong(),
                        );
                        ui.add_space(5.0);
                        let sub_in_flight = self.schedule_editor.submit_in_flight;
                        ui.horizontal(|ui| {
                            let action_btn_w = 122.0_f32;
                            let custom_w = (inner_w - action_btn_w - 8.0).max(160.0);
                            let te_resp = ui.add_sized(
                                [custom_w, 34.0],
                                egui::TextEdit::singleline(&mut self.schedule_editor.time_input)
                                    .hint_text(tr(
                                        en,
                                        "VD: +30m, 18:30, 25/12/2026 09:00",
                                        "e.g. +30m, 18:30, 25/12/2026 09:00",
                                    ))
                                    .margin(Margin::symmetric(10.0, 7.0)),
                            );
                            if te_resp.changed() {
                                self.schedule_editor.on_time_input_changed();
                            }
                            let enter_custom = te_resp.lost_focus()
                                && ui.input(|i| i.key_pressed(Key::Enter));
                            let sub_lbl = if sub_in_flight {
                                tr(en, "Đang lưu…", "Saving…")
                            } else if self.schedule_editor.editing_id.is_some() {
                                tr(en, "Lưu thay đổi", "Save changes")
                            } else {
                                tr(en, "🕒 Lên lịch gửi", "🕒 Schedule")
                            };
                            let sub_btn = egui::Button::new(
                                RichText::new(sub_lbl)
                                    .size(12.5)
                                    .color(Color32::WHITE)
                                    .strong(),
                            )
                            .fill(pal.primary)
                            .rounding(Rounding::same(8.0))
                            .min_size(Vec2::new(action_btn_w, 34.0));
                            if (ui
                                .add_enabled(!sub_in_flight, sub_btn)
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                                || enter_custom)
                                && !sub_in_flight
                            {
                                submit_schedule = true;
                            }
                        });
                        if let Some(preview_ts) = self
                            .schedule_editor
                            .resolve_submit_timestamp(now_ts)
                            .ok()
                        {
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "🕒 {} {}",
                                        tr(en, "Thời gian dự kiến:", "Target time:"),
                                        crate::scheduler::format_schedule_time(preview_ts)
                                    ))
                                    .size(11.8)
                                    .color(pal.primary_hover)
                                    .strong(),
                                );
                                if self.schedule_editor.editing_id.is_some()
                                    && crate::gui::theme::a11y_compact_button(
                                        ui,
                                        tr(en, "Hủy sửa", "Cancel edit"),
                                        tr(
                                            en,
                                            "Hủy sửa tin nhắn hẹn giờ",
                                            "Cancel editing scheduled message",
                                        ),
                                        crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                    )
                                    .clicked()
                                {
                                    self.schedule_editor.editing_id = None;
                                    self.schedule_editor.draft_text.clear();
                                    self.schedule_editor.time_input.clear();
                                    self.schedule_editor.pending_deliver_at = None;
                                    self.schedule_editor.inline_error = None;
                                }
                            });
                        }
                        if let Some(ref err) = self.schedule_editor.inline_error {
                            ui.add_space(4.0);
                            crate::gui::theme::a11y_live_region(
                                ui,
                                Id::new("schedule_error_live"),
                                err,
                                true,
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("⚠ {err}"))
                                        .size(12.0)
                                        .color(pal.danger_text),
                                )
                                .wrap(),
                            );
                        }

                        if !self.scheduled_items.is_empty() {
                            ui.add_space(12.0);
                            ui.separator();
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(if en {
                                    format!(
                                        "Pending scheduled messages ({})",
                                        self.scheduled_items.len()
                                    )
                                } else {
                                    format!(
                                        "Danh sách tin nhắn đang chờ gửi ({})",
                                        self.scheduled_items.len()
                                    )
                                })
                                .size(12.5)
                                .color(pal.text_primary)
                                .strong(),
                            );
                            ui.add_space(4.0);
                            egui::ScrollArea::vertical()
                                .max_height(150.0)
                                .show(ui, |ui| {
                                    for item in &self.scheduled_items {
                                        egui::Frame::none()
                                            .fill(pal.bg_input)
                                            .stroke(Stroke::new(1.0_f32, pal.border))
                                            .rounding(Rounding::same(8.0))
                                            .inner_margin(Margin::symmetric(10.0, 7.0))
                                            .show(ui, |ui| {
                                                ui.set_width(inner_w - 20.0);
                                                ui.horizontal(|ui| {
                                                    ui.vertical(|ui| {
                                                        let status_lbl =
                                                            crate::scheduler::schedule_status_label(
                                                                &item.status,
                                                                en,
                                                            );
                                                        let status_col = match item.status.as_str() {
                                                            "failed" => pal.danger_text,
                                                            "sending" => pal.warning,
                                                            _ => pal.text_secondary,
                                                        };
                                                        let row_header = ui.horizontal(|ui| {
                                                            ui.label(
                                                                RichText::new(format!(
                                                                    "{} {} · 🕒 {}",
                                                                    if item.is_group {
                                                                        tr(en, "[Nhóm]", "[Group]")
                                                                    } else {
                                                                        tr(en, "[Cá nhân]", "[DM]")
                                                                    },
                                                                    truncate_chars(
                                                                        &item.thread_name,
                                                                        20
                                                                    ),
                                                                    crate::scheduler::format_schedule_time(
                                                                        item.deliver_at
                                                                    )
                                                                ))
                                                                .size(11.5)
                                                                .color(pal.primary_hover)
                                                                .strong(),
                                                            );
                                                            ui.label(
                                                                RichText::new(format!("· {status_lbl}"))
                                                                    .size(11.0)
                                                                    .color(status_col)
                                                                    .strong(),
                                                            );
                                                        });
                                                        if item.status == "failed" && !item.error_msg.is_empty() {
                                                            row_header
                                                                .response
                                                                .on_hover_text(&item.error_msg);
                                                        }
                                                        ui.label(
                                                            RichText::new(truncate_chars(
                                                                &item.text, 42,
                                                            ))
                                                            .size(12.0)
                                                            .color(pal.text_primary),
                                                        );
                                                    });
                                                    ui.with_layout(
                                                        Layout::right_to_left(Align::Center),
                                                        |ui| {
                                                            if crate::gui::theme::a11y_compact_button(
                                                                ui,
                                                                tr(en, "Hủy", "Cancel"),
                                                                tr(
                                                                    en,
                                                                    "Hủy tin nhắn hẹn giờ",
                                                                    "Cancel scheduled message",
                                                                ),
                                                                crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                                            )
                                                            .clicked()
                                                            {
                                                                action_cancel = Some(item.id);
                                                            }
                                                            if crate::gui::theme::a11y_compact_button(
                                                                ui,
                                                                tr(en, "Sửa", "Edit"),
                                                                tr(
                                                                    en,
                                                                    "Sửa tin nhắn hẹn giờ",
                                                                    "Edit scheduled message",
                                                                ),
                                                                crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                                            )
                                                            .clicked()
                                                            {
                                                                action_edit = Some(item.clone());
                                                            }
                                                            if crate::gui::theme::a11y_compact_button(
                                                                ui,
                                                                tr(en, "Gửi ngay", "Send now"),
                                                                tr(
                                                                    en,
                                                                    "Gửi ngay tin nhắn hẹn giờ",
                                                                    "Send scheduled message now",
                                                                ),
                                                                crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                                            )
                                                            .clicked()
                                                            {
                                                                action_send_now =
                                                                    Some(item.clone());
                                                            }
                                                        },
                                                    );
                                                });
                                            });
                                        ui.add_space(4.0);
                                    }
                                });
                        }
                    });
            });
        if let Some(pos) = backdrop_clicked_pos {
            if !card_area.response.rect.contains(pos) {
                open = false;
            }
        }
        if submit_schedule {
            let text = self.schedule_editor.draft_text.trim().to_string();
            if text.is_empty() {
                let err = tr(
                    en,
                    "Vui lòng nhập nội dung tin nhắn cần hẹn giờ.",
                    "Please enter a message before scheduling.",
                )
                .to_string();
                self.schedule_editor.inline_error = Some(err.clone());
                self.show_toast(format!("⚠️ {err}"));
            } else if let Some((tid, tname, is_grp)) = cur_thread {
                match self.schedule_editor.resolve_submit_timestamp(now_ts) {
                    Ok(target_ts) => {
                        self.schedule_editor.submit_in_flight = true;
                        self.schedule_editor.inline_error = None;
                        if let Some(edit_id) = self.schedule_editor.editing_id {
                            self.request_scheduled_items_sync(
                                false,
                                crate::gui::ScheduledMutation::Update {
                                    id: edit_id,
                                    text,
                                    deliver_at: target_ts,
                                    now_ts,
                                },
                            );
                        } else {
                            self.request_scheduled_items_sync(
                                false,
                                crate::gui::ScheduledMutation::Create {
                                    thread_id: tid,
                                    thread_name: tname,
                                    is_group: is_grp,
                                    text,
                                    deliver_at: target_ts,
                                    now_ts,
                                },
                            );
                        }
                    }
                    Err(e) => {
                        self.schedule_editor.inline_error = Some(e.clone());
                        self.show_toast(format!("⚠️ {e}"));
                    }
                }
            } else {
                let err = tr(
                    en,
                    "Vui lòng chọn một cuộc trò chuyện trước.",
                    "Please select a conversation first.",
                )
                .to_string();
                self.schedule_editor.inline_error = Some(err.clone());
                self.show_toast(format!("⚠️ {err}"));
            }
        }
        if let Some(id) = action_cancel {
            self.request_scheduled_items_sync(
                false,
                crate::gui::ScheduledMutation::Cancel { id, send_now: None },
            );
        }
        if let Some(item) = action_edit {
            self.schedule_editor.begin_edit_item(&item);
        }
        if let Some(item) = action_send_now {
            self.request_scheduled_items_sync(
                false,
                crate::gui::ScheduledMutation::Cancel {
                    id: item.id,
                    send_now: Some((item.thread_id, item.text, item.is_group)),
                },
            );
        }
        if !open {
            self.schedule_editor.close();
        }
    }
    /// Lịch sử sửa tin (WaveA3): các bản text cũ theo thời gian + bản hiện tại.
    pub(super) fn render_edit_history_modal(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        let Some((msg_id, current)) = self.edit_history_open.clone() else {
            return;
        };
        let screen = ctx.screen_rect();
        let en = self.is_en();
        let mut open = true;
        egui::Window::new(tr(en, "Lịch sử sửa", "Edit history"))
            .id(Id::new("edit_history_modal_window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([
                (screen.width() - 24.0).clamp(260.0, 420.0),
                (screen.height() - 32.0).clamp(220.0, 320.0),
            ])
            .show(ctx, |ui| {
                let items = self.edit_history_cache.get(&msg_id).cloned().unwrap_or_default();
                if items.is_empty() {
                    ui.label(
                        egui::RichText::new(tr(
                            en,
                            "Không tìm thấy bản cũ (có thể DB đã xóa).",
                            "No previous versions found (local DB may have been cleared).",
                        ))
                        .size(12.5)
                        .color(pal.text_muted),
                    );
                } else {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        for (i, rec) in items.iter().enumerate() {
                            let when = crate::clock::message_time(rec.edited_at * 1000);
                            let ver_lbl = if en {
                                format!("Version {} · {}", i + 1, when)
                            } else {
                                format!("Bản {} · {}", i + 1, when)
                            };
                            ui.label(
                                egui::RichText::new(ver_lbl)
                                    .size(11.5)
                                    .color(pal.text_muted)
                                    .strong(),
                            );
                            ui.label(
                                egui::RichText::new(&rec.old_text)
                                    .size(13.0)
                                    .color(pal.text_secondary),
                            );
                            ui.add_space(6.0);
                        }
                    });
                }
                ui.separator();
                ui.label(
                    egui::RichText::new(tr(en, "Bản hiện tại:", "Current version:"))
                        .size(11.5)
                        .color(pal.text_muted)
                        .strong(),
                );
                ui.label(egui::RichText::new(&current).size(13.0).color(pal.text_primary));
            });
        if !open {
            self.edit_history_open = None;
        }
    }

    /// Quản lý Chat Folders (WaveA3): thêm/xóa/đổi tên + rule lọc.
    pub(super) fn render_folder_modal(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        if !self.folder_modal_open {
            return;
        }
        let en = self.is_en();
        let mut open = true;
        let mut changed = false;
        let mut delete_idx: Option<usize> = None;
        let screen = ctx.screen_rect();
        egui::Window::new(tr(en, "Quản lý thư mục chat", "Manage chat folders"))
            .id(Id::new("chat_folder_modal_window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([
                (screen.width() - 24.0).clamp(260.0, 440.0),
                (screen.height() - 32.0).clamp(240.0, 480.0),
            ])
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new(tr(
                        en,
                        "Nhóm hội thoại thành tab lọc kiểu Telegram.",
                        "Group conversations into Telegram-style filter tabs.",
                    ))
                    .size(11.5)
                    .color(pal.text_secondary),
                );
                ui.add_space(6.0);
                // Thêm folder mới.
                ui.horizontal(|ui| {
                    // Dùng buffer cục bộ qua egui memory để giữ text giữa các frame.
                    let mut name = ui
                        .ctx()
                        .data_mut(|d| d.get_temp::<String>("folder_new_name".into()))
                        .unwrap_or_default();
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut name)
                            .desired_width(220.0)
                            .hint_text(tr(en, "Tên thư mục mới…", "New folder name…")),
                    );
                    ui.ctx().data_mut(|d| {
                        d.insert_temp("folder_new_name".into(), name.clone())
                    });
                    let name_trim = name.trim().to_string();
                    let dup = self.settings.chat_folders.iter().any(|f| f.name == name_trim);
                    if ui
                        .add_enabled(
                            !name_trim.is_empty() && !dup,
                            egui::Button::new(format!("{} {}", lucide::PLUS, tr(en, "Thêm", "Add"))),
                        )
                        .clicked()
                    {
                        self.settings.chat_folders.push(ChatFolder {
                            name: name_trim,
                            ..Default::default()
                        });
                        ui.ctx().data_mut(|d| {
                            d.insert_temp("folder_new_name".into(), String::new())
                        });
                        changed = true;
                    }
                    let _ = resp;
                });
                ui.add_space(4.0);
                ui.separator();
                if self.settings.chat_folders.is_empty() {
                    ui.add_space(20.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            egui::RichText::new(tr(en, "Chưa có thư mục nào.", "No folders yet."))
                                .size(12.5)
                                .color(pal.text_muted),
                        );
                    });
                    return;
                }
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let folders = self.settings.chat_folders.clone();
                    for (i, f) in folders.iter().enumerate() {
                        egui::Frame::none()
                            .fill(pal.bg_input)
                            .stroke(egui::Stroke::new(1.0_f32, pal.border))
                            .rounding(egui::Rounding::same(8.0))
                            .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                            .outer_margin(egui::Margin::symmetric(2.0, 4.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(format!("📁 {}", f.name))
                                            .size(13.0)
                                            .strong()
                                            .color(pal.text_primary),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let del_folder_lbl = format!(
                                                "{} {}",
                                                tr(en, "Xóa thư mục", "Delete folder"),
                                                f.name
                                            );
                                            if crate::gui::theme::a11y_compact_button(
                                                ui,
                                                tr(en, "🗑 Xóa", "🗑 Delete"),
                                                &del_folder_lbl,
                                                crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                            )
                                            .clicked()
                                            {
                                                delete_idx = Some(i);
                                            }
                                        },
                                    );
                                });
                                ui.add_space(2.0);
                                // Rule editors.
                                let mut fo = f.clone();
                                let mut fo_changed = false;
                                ui.horizontal(|ui| {
                                    if ui.checkbox(&mut fo.only_direct, tr(en, "Chỉ 1-1", "Direct only")).changed() {
                                        fo_changed = true;
                                    }
                                    if ui.checkbox(&mut fo.only_groups, tr(en, "Chỉ nhóm", "Groups only")).changed() {
                                        fo_changed = true;
                                    }
                                    if ui.checkbox(&mut fo.only_unread, tr(en, "Chỉ chưa đọc", "Unread only")).changed() {
                                        fo_changed = true;
                                    }
                                });
                                // Nhãn (cách nhau bởi dấu phẩy).
                                let mut labels_str = fo.labels.join(", ");
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(tr(en, "Nhãn:", "Labels:"))
                                            .size(11.5)
                                            .color(pal.text_secondary),
                                    );
                                    if ui
                                        .add(
                                            egui::TextEdit::singleline(&mut labels_str)
                                                .desired_width(260.0)
                                                .hint_text(tr(en, "vd: cong-viec, gia-dinh", "e.g. work, family")),
                                        )
                                        .changed()
                                    {
                                        fo.labels = labels_str
                                            .split(',')
                                            .map(|s| s.trim().to_string())
                                            .filter(|s| !s.is_empty())
                                            .collect();
                                        fo_changed = true;
                                    }
                                });
                                let rule_meta = if en {
                                    format!(
                                        "{} manually assigned · empty rules = show all",
                                        fo.thread_ids.len()
                                    )
                                } else {
                                    format!(
                                        "{} thread gán tay · rule rỗng = hiện tất cả",
                                        fo.thread_ids.len()
                                    )
                                };
                                ui.label(
                                    egui::RichText::new(rule_meta)
                                        .size(11.0)
                                        .color(pal.text_muted),
                                );
                                if fo_changed {
                                    if let Some(dst) =
                                        self.settings.chat_folders.get_mut(i)
                                    {
                                        *dst = fo;
                                        changed = true;
                                    }
                                }
                            });
                    }
                });
            });
        if delete_idx.is_some() {
            if let Some(i) = delete_idx {
                if i < self.settings.chat_folders.len() {
                    let gone = self.settings.chat_folders.remove(i);
                    if self.settings.active_chat_folder == gone.name {
                        self.settings.active_chat_folder.clear();
                    }
                    changed = true;
                }
            }
        }
        if changed {
            self.settings.save();
        }
        if !open {
            self.folder_modal_open = false;
        }
    }

    pub(super) fn render_saved_modal(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        if !self.saved_modal_open {
            return;
        }
        let en = self.is_en();
        let mut open = true;
        let mut jump_to: Option<(usize, String)> = None;
        let mut unsave: Option<String> = None;
        let mut save_note: Option<(String, String, String, i64)> = None;
        let screen = ctx.screen_rect();
        egui::Window::new(tr(en, "Đã lưu", "Saved messages"))
            .id(Id::new("saved_messages_modal_window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([
                (screen.width() - 24.0).clamp(260.0, 460.0),
                (screen.height() - 32.0).clamp(240.0, 520.0),
            ])
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new(tr(
                        en,
                        "Tin đã lưu (mọi hội thoại). Star = lưu, đồng bộ 2 chiều.",
                        "Saved messages across all conversations. Star = save, two-way synced.",
                    ))
                    .size(11.5)
                    .color(pal.text_secondary),
                );
                ui.add_space(6.0);
                if self.saved_items.is_empty() {
                    ui.vertical_centered(|ui| {
                        ui.add_space(30.0);
                        ui.label(
                            egui::RichText::new(tr(
                                en,
                                "Chưa có tin nào. Bấm … trên tin nhắn → Lưu tin nhắn.",
                                "No saved messages yet. Click … on a message → Save message.",
                            ))
                            .size(13.0)
                            .color(pal.text_muted),
                        );
                    });
                    return;
                }
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for item in self.saved_items.clone() {
                        egui::Frame::none()
                            .fill(pal.bg_input)
                            .stroke(egui::Stroke::new(1.0_f32, pal.border))
                            .rounding(egui::Rounding::same(8.0))
                            .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                            .outer_margin(egui::Margin::symmetric(2.0, 4.0))
                            .show(ui, |ui| {
                                let title = if item.thread_name.is_empty() {
                                    item.thread_id.clone()
                                } else if en && item.thread_name == "Cloud của tôi" {
                                    "My Cloud".to_string()
                                } else {
                                    item.thread_name.clone()
                                };
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(format!("{} {}", lucide::STAR, title)).size(12.5).strong().color(pal.text_primary));
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        let unsave_lbl = format!("{} {}", tr(en, "Bỏ lưu", "Unsave"), title);
                                        if crate::gui::theme::a11y_compact_button(
                                            ui,
                                            tr(en, "Bỏ lưu", "Unsave"),
                                            &unsave_lbl,
                                            crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                        )
                                        .clicked()
                                        {
                                            unsave = Some(item.msg_id.clone());
                                        }
                                        let jump_lbl = format!("{} {}", tr(en, "Nhảy tới", "Jump to"), title);
                                        if crate::gui::theme::a11y_compact_button(
                                            ui,
                                            format!("{} {}", tr(en, "Nhảy tới", "Jump to"), lucide::CHEVRON_RIGHT),
                                            &jump_lbl,
                                            crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                        )
                                        .clicked()
                                        {
                                            if let Some(idx) = self.threads.iter().position(|t| t.id == item.thread_id) {
                                                jump_to = Some((idx, item.msg_id.clone()));
                                            } else {
                                                self.show_toast(tr(en, "Hội thoại chưa tải trong RAM", "Conversation is not loaded in memory yet"));
                                            }
                                        }
                                    });
                                });
                                let snippet = if item.text.chars().count() > 140 {
                                    format!("{}…", item.text.chars().take(140).collect::<String>())
                                } else { item.text.clone() };
                                ui.label(egui::RichText::new(snippet).size(12.5).color(pal.text_primary));
                                if !item.sender_name.is_empty() {
                                    ui.label(egui::RichText::new(format!("— {}", item.sender_name)).size(10.5).color(pal.text_muted));
                                }
                                if !item.note.is_empty() {
                                    ui.label(egui::RichText::new(format!("📝 {}", item.note)).size(11.5).color(pal.text_secondary));
                                }
                                if item.due_at > 0 {
                                    let now = chrono::Local::now().timestamp();
                                    let late = item.due_at <= now;
                                    let due_tag = if late {
                                        tr(en, "TỚI HẠN", "DUE")
                                    } else {
                                        tr(en, "Hạn", "Due")
                                    };
                                    ui.label(egui::RichText::new(format!("⏰ {} {}", due_tag, crate::scheduler::format_schedule_time(item.due_at))).size(11.0).color(if late { pal.danger_text } else { pal.primary_hover }));
                                }
                                ui.horizontal(|ui| {
                                    let mut draft = self.saved_note_drafts.get(&item.msg_id).cloned().unwrap_or_else(|| item.note.clone());
                                    let te = ui.add(egui::TextEdit::singleline(&mut draft).hint_text(tr(en, "Ghi chú…", "Note…")).desired_width(200.0));
                                    if te.changed() {
                                        self.saved_note_drafts.insert(item.msg_id.clone(), draft.clone());
                                    }
                                    let mut due_s = self.saved_due_drafts.get(&item.msg_id).cloned().unwrap_or_default();
                                    let due_te = ui.add(egui::TextEdit::singleline(&mut due_s).hint_text(tr(en, "Hạn YYYY-MM-DD HH:MM", "Due YYYY-MM-DD HH:MM")).desired_width(150.0));
                                    if due_te.changed() {
                                        self.saved_due_drafts.insert(item.msg_id.clone(), due_s.clone());
                                    }
                                    if crate::gui::theme::a11y_compact_button(
                                        ui,
                                        tr(en, "Lưu", "Save"),
                                        tr(en, "Lưu ghi chú", "Save note"),
                                        crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                    )
                                    .clicked()
                                    {
                                        let note = self.saved_note_drafts.get(&item.msg_id).cloned().unwrap_or_else(|| item.note.clone());
                                        let due_raw = self.saved_due_drafts.get(&item.msg_id).cloned().unwrap_or_default();
                                        let due_at = if due_raw.trim().is_empty() { item.due_at } else { crate::scheduler::parse_custom_schedule_input(&due_raw, chrono::Local::now().timestamp()).unwrap_or(item.due_at) };
                                        save_note = Some((item.msg_id.clone(), item.thread_id.clone(), note, due_at));
                                    }
                                });
                            });
                    }
                });
            });
        if let Some(mid) = unsave {
            self.saved_items.retain(|i| i.msg_id != mid);
            // Đồng bộ star RAM: bỏ star tin tương ứng.
            for t in self.threads.iter_mut() {
                if let Some(m) = t.messages.iter_mut().find(|m| m.id == mid) {
                    m.is_starred = false;
                }
            }
            self.persist_threads_async();
            self.request_saved_items_sync(false, crate::gui::SavedItemsMutation::Unsave { msg_id: mid });
            self.show_toast(tr(en, "Đã bỏ lưu tin nhắn", "Removed saved message"));
        }
        if let Some((mid, tid, note, due_at)) = save_note {
            if let Some(existing) = self.saved_items.iter_mut().find(|i| i.msg_id == mid) {
                if !tid.is_empty() {
                    existing.thread_id = tid.clone();
                }
                existing.note = note.clone();
                existing.due_at = due_at;
            }
            self.saved_note_drafts.remove(&mid);
            self.saved_due_drafts.remove(&mid);
            self.request_saved_items_sync(
                false,
                crate::gui::SavedItemsMutation::SetNoteDue {
                    msg_id: mid,
                    thread_id: tid,
                    note,
                    due_at,
                },
            );
            self.show_toast(tr(en, "Đã lưu ghi chú", "Note saved"));
        }
        if let Some((idx, mid)) = jump_to {
            self.open_conversation_index(
                idx,
                crate::gui::compose_state::OpenConversationOpts {
                    jump_to_msg_id: Some(mid),
                    ..Default::default()
                },
            );
            self.saved_modal_open = false;
            ctx.request_repaint();
        }
        if !open {
            self.saved_modal_open = false;
        }
    }

    pub(super) fn render_wipe_confirm(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        if !self.wipe_confirm_open {
            return;
        }
        let screen = ctx.screen_rect();
        let en = self.is_en();
        let mut open = true;
        let mut confirm = false;
        let mut cancel = false;
        egui::Window::new(tr(
            en,
            "Xoá dữ liệu tin nhắn cục bộ",
            "Clear local message data",
        ))
        .id(Id::new("wipe_confirm_modal_window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(
                (screen.width() - 24.0).clamp(260.0, 380.0),
                (screen.height() - 32.0).clamp(150.0, 210.0),
            ))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(tr(
                                    en,
                                    "Xoá zalo_history.db và threads_cache.json trên máy này. \
                                     Không thể hoàn tác, và tin nhắn cũ chỉ tải lại được từ đám mây Zalo.",
                                    "Delete zalo_history.db and threads_cache.json on this device. \
                                     This cannot be undone, and older messages can only be re-downloaded from Zalo cloud.",
                                ))
                                .size(12.5)
                                .color(pal.text_secondary),
                            )
                            .wrap(),
                        );
                        ui.add_space(4.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(tr(
                                    en,
                                    "Phiên đăng nhập trong session.json giữ nguyên.",
                                    "Your login session in session.json will be preserved.",
                                ))
                                .size(12.0)
                                .color(pal.text_muted),
                            )
                            .wrap(),
                        );
                        ui.add_space(12.0);
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add_sized(
                                    [140.0, 30.0],
                                    egui::Button::new(
                                        RichText::new(tr(en, "Xoá dữ liệu", "Clear data"))
                                            .size(12.5)
                                            .color(pal.danger_text)
                                            .strong(),
                                    )
                                    .fill(pal.danger.linear_multiply(0.12))
                                    .rounding(Rounding::same(7.0)),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                confirm = true;
                            }
                            if ui
                                .add_sized(
                                    [100.0, 30.0],
                                    egui::Button::new(
                                        RichText::new(tr(en, "Huỷ", "Cancel"))
                                            .size(12.5)
                                            .color(pal.text_secondary),
                                    )
                                    .fill(pal.bg_input)
                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                    .rounding(Rounding::same(7.0)),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                cancel = true;
                            }
                        });
                    });
            });
        if confirm {
            self.wipe_confirm_open = false;
            if let Some(tx) = WORKER_TX.get() {
                let _ = tx.send(WorkerCmd::WipeLocalData);
            }
        } else if cancel || !open {
            self.wipe_confirm_open = false;
        }
    }

    pub(super) fn render_logout_confirm(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        if !self.logout_confirm_open {
            return;
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.logout_confirm_open = false;
            return;
        }
        let screen = ctx.screen_rect();
        let en = self.is_en();
        let mut open = true;
        let mut confirm = false;
        let mut cancel = false;
        egui::Window::new(tr(en, "Xác nhận đăng xuất", "Confirm log out"))
            .id(Id::new("logout_confirm_modal_window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(
                (screen.width() - 24.0).clamp(260.0, 390.0),
                (screen.height() - 32.0).clamp(165.0, 220.0),
            ))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let prompt = if en {
                            if self.user_name.trim().is_empty() {
                                "Are you sure you want to log out of the current account?"
                                    .to_string()
                            } else {
                                format!(
                                    "Are you sure you want to log out of \"{}\"?",
                                    self.user_name
                                )
                            }
                        } else if self.user_name.trim().is_empty() {
                            "Bạn có chắc chắn muốn đăng xuất khỏi tài khoản hiện tại?".to_string()
                        } else {
                            format!(
                                "Bạn có chắc chắn muốn đăng xuất khỏi tài khoản \"{}\"?",
                                self.user_name
                            )
                        };
                        ui.add(
                            egui::Label::new(
                                RichText::new(prompt)
                                    .size(13.0)
                                    .color(pal.text_primary)
                                    .strong(),
                            )
                            .wrap(),
                        );
                        ui.add_space(6.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(tr(
                                    en,
                                    "Phiên đăng nhập và lịch sử trò chuyện vẫn được lưu trong danh sách tài khoản trên thiết bị để bạn có thể đăng nhập lại chỉ với 1 cú nhấp mà không cần quét lại mã QR.",
                                    "Your session and chat history remain saved in the account list on this device so you can sign back in with one click without rescanning a QR code.",
                                ))
                                .size(12.0)
                                .color(pal.text_secondary),
                            )
                            .wrap(),
                        );
                        ui.add_space(14.0);
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add_sized(
                                    [140.0, 32.0],
                                    egui::Button::new(
                                        RichText::new(tr(en, "Đăng xuất", "Log out"))
                                            .size(12.5)
                                            .color(pal.danger_text)
                                            .strong(),
                                    )
                                    .fill(pal.danger.linear_multiply(0.14))
                                    .stroke(Stroke::new(1.0_f32, pal.danger.linear_multiply(0.45)))
                                    .rounding(Rounding::same(7.0)),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                confirm = true;
                            }
                            if ui
                                .add_sized(
                                    [105.0, 32.0],
                                    egui::Button::new(
                                        RichText::new(tr(en, "Hủy", "Cancel"))
                                            .size(12.5)
                                            .color(pal.text_secondary),
                                    )
                                    .fill(pal.bg_input)
                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                    .rounding(Rounding::same(7.0)),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                cancel = true;
                            }
                        });
                    });
            });
        if confirm {
            self.logout_confirm_open = false;
            self.settings_modal_open = false;
            self.profile_menu_open = false;
            // Lưu note pending và snapshot tài khoản hiện tại trước khi xóa session gốc (#80, #130)
            // để màn hình đăng nhập có thể đăng nhập lại 1-click mà không cần quét lại QR.
            self.flush_group_note_pending();
            if !self.user_uin.is_empty() {
                let _ = crate::account_manager::save_current_account_snapshot(&self.user_uin);
            }
            if let Some((_, rec)) = self.voice_recorder.take() {
                rec.cancel();
            }
            self.compose.clear_all();
            self.pending_retry_cids.clear();
            self.input_message.clear();
            self.replying_to = None;
            self.editing_message = None;
            self.draft_map.clear();
            self.draft_reply_map.clear();
            self.draft_threads.clear();
            self.is_logged_in = false;
            self.user_name.clear();
            self.user_uin.clear();
            self.threads.clear();
            self.selected_thread_index = 0;
            self.login_status_msg.clear();
            self.password_login_status = crate::gui::compose_state::PasswordLoginStatus::Idle;
            self.set_qr_loading(
                tr(en, "Đang xin mã QR mới…", "Requesting a new QR code…").into(),
            );
            self.status_msg = tr(en, "Đã đăng xuất", "Logged out").into();
            if let Some(tx) = WORKER_TX.get() {
                let _ = tx.send(WorkerCmd::Logout);
                let _ = tx.send(WorkerCmd::RequestQr);
            }
        } else if cancel || !open {
            self.logout_confirm_open = false;
        }
    }

    pub(super) fn render_saved_accounts_on_login(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
    ) {
        let saved = self.account_menu_accounts.clone();
        if saved.is_empty() {
            return;
        }
        let en = self.is_en();

        ui.add_space(16.0);
        let mut switch_to_uin: Option<String> = None;
        let mut delete_uin: Option<String> = None;

        egui::Frame::none()
            .fill(pal.bg_elevated)
            .rounding(Rounding::same(14.0))
            .stroke(Stroke::new(1.0_f32, pal.border))
            .inner_margin(Margin::symmetric(20.0, 16.0))
            .show(ui, |ui| {
                ui.set_width(376.0);
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    ui.label(
                        RichText::new(tr(
                            en,
                            "Tài khoản đã lưu trên thiết bị",
                            "Saved accounts on this device",
                        ))
                        .size(13.2)
                        .color(pal.text_primary)
                        .strong(),
                    );
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(tr(
                            en,
                            "Chọn để đăng nhập nhanh không cần quét lại mã QR",
                            "Select an account to sign in without scanning a QR code",
                        ))
                        .size(11.5)
                        .color(pal.text_secondary),
                    );
                    ui.add_space(10.0);

                    for acc in &saved {
                        egui::Frame::none()
                            .fill(pal.bg_input)
                            .rounding(Rounding::same(10.0))
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .inner_margin(Margin::symmetric(10.0, 8.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    let (av_r, _) = ui.allocate_exact_size(
                                        Vec2::splat(36.0),
                                        Sense::hover(),
                                    );
                                    let disp_name = if en && acc.display_name == "Tài khoản Zalo" {
                                        "Zalo Account"
                                    } else {
                                        acc.display_name.as_str()
                                    };
                                    let av_opt = acc
                                        .avatar
                                        .as_deref()
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty());
                                    paint_user_avatar(
                                        ui.painter(),
                                        av_r.center(),
                                        18.0,
                                        disp_name,
                                        false,
                                        av_opt,
                                        &self.sticker_textures,
                                        &mut self.loading_stickers,
                                    );
                                    ui.add_space(6.0);
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(truncate_chars(disp_name, 22))
                                                .size(13.0)
                                                .color(pal.text_primary)
                                                .strong(),
                                        );
                                        ui.label(
                                            RichText::new(acc.subtitle())
                                                .size(11.0)
                                                .color(pal.text_muted),
                                        );
                                    });
                                    ui.with_layout(
                                        Layout::right_to_left(Align::Center),
                                        |ui| {
                                            let del_btn = egui::Button::new(
                                                RichText::new("🗑")
                                                    .size(12.0)
                                                    .color(pal.danger_text),
                                            )
                                            .fill(pal.soft_tint(pal.danger))
                                            .stroke(Stroke::new(
                                                0.8_f32,
                                                pal.soft_stroke(pal.danger),
                                            ))
                                            .rounding(Rounding::same(6.0))
                                            .min_size(Vec2::new(28.0, 28.0));
                                            let del_resp = ui
                                                .add(del_btn)
                                                .on_hover_cursor(CursorIcon::PointingHand)
                                                .on_hover_text(tr(
                                                    en,
                                                    "Xóa tài khoản này khỏi thiết bị",
                                                    "Remove this account from this device",
                                                ));
                                            let del_a11y = if en {
                                                format!("Remove saved account {disp_name}")
                                            } else {
                                                format!("Xóa tài khoản đã lưu {disp_name}")
                                            };
                                            let (_, del_act) = crate::gui::theme::a11y_button(
                                                ui,
                                                del_resp,
                                                &del_a11y,
                                                true,
                                                pal,
                                                Rounding::same(6.0),
                                                false,
                                            );
                                            if del_act {
                                                delete_uin = Some(acc.uin.clone());
                                            }

                                            let login_btn = egui::Button::new(
                                                RichText::new(tr(en, "Đăng nhập", "Sign in"))
                                                    .size(12.0)
                                                    .color(pal.primary_fg)
                                                    .strong(),
                                            )
                                            .fill(pal.primary)
                                            .rounding(Rounding::same(6.0))
                                            .min_size(Vec2::new(82.0, 28.0));
                                            let login_resp = ui
                                                .add(login_btn)
                                                .on_hover_cursor(CursorIcon::PointingHand)
                                                .on_hover_text(tr(
                                                    en,
                                                    "Đăng nhập ngay bằng phiên đã lưu",
                                                    "Sign in immediately with saved session",
                                                ));
                                            let login_a11y = if en {
                                                format!("Sign in as {disp_name}")
                                            } else {
                                                format!("Đăng nhập với {disp_name}")
                                            };
                                            let (_, login_act) = crate::gui::theme::a11y_button(
                                                ui,
                                                login_resp,
                                                &login_a11y,
                                                true,
                                                pal,
                                                Rounding::same(6.0),
                                                true,
                                            );
                                            if login_act {
                                                switch_to_uin = Some(acc.uin.clone());
                                            }
                                        },
                                    );
                                });
                            });
                        ui.add_space(6.0);
                    }
                });
            });

        if let Some(target_uin) = switch_to_uin {
            self.pending_add_account_uin = None;
            self.status_msg = tr(
                en,
                "Đang khôi phục phiên đăng nhập đã lưu…",
                "Restoring saved login session…",
            )
            .into();
            if let Some(tx) = WORKER_TX.get() {
                let _ = tx.send(WorkerCmd::SwitchAccount { target_uin });
            }
        }
        if let Some(uin) = delete_uin {
            if let Some(acc) = self
                .account_menu_accounts
                .iter()
                .find(|a| a.uin == uin)
                .cloned()
            {
                self.request_delete_saved_account(&acc);
            } else {
                let profile = crate::account_manager::AccountProfile {
                    uin: uin.clone(),
                    display_name: uin.clone(),
                    phone: String::new(),
                    avatar: None,
                    last_active_ts: 0,
                    is_current: uin == self.user_uin,
                };
                self.request_delete_saved_account(&profile);
            }
        }
    }

    pub(super) fn render_forward_dialog(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        let en = self.is_en();
        let Some(ref fwd_msg) = self.forward_msg else {
            return;
        };
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.forward_msg = None;
            self.forward_selected_ids.clear();
            self.forward_note.clear();
            self.forward_filter.clear();
            self.forward_category = None;
            return;
        }

        let is_photo_msg = fwd_msg.kind == crate::message_model::MessageKind::Photo
            || crate::chat::is_photo_prefix_text(&fwd_msg.text);
        let is_file_msg = fwd_msg.kind == crate::message_model::MessageKind::File
            || crate::chat::is_file_prefix_text(&fwd_msg.text);
        let is_sticker_msg = fwd_msg.sticker_id.is_some()
            || fwd_msg.kind == crate::message_model::MessageKind::Sticker;
        let photo_tkey = if is_photo_msg {
            photo_primary_url(fwd_msg).map(crate::gui::thumb_cache_key)
        } else {
            None
        };
        let preview_title = if is_photo_msg {
            tr(en, "Chia sẻ hình ảnh", "Share photo").to_string()
        } else if is_sticker_msg {
            tr(en, "Chia sẻ nhãn dán", "Share sticker").to_string()
        } else if is_file_msg {
            tr(en, "Chia sẻ tập tin", "Share file").to_string()
        } else {
            truncate_chars(fwd_msg.text.trim(), 72).into_owned()
        };
        let preview_sub = if is_photo_msg {
            let clean = crate::chat::strip_photo_prefix_tag(&fwd_msg.text);
            (!clean.is_empty()).then(|| truncate_chars(clean, 64).into_owned())
        } else if is_file_msg {
            let clean = crate::chat::strip_file_prefix_tag(&fwd_msg.text);
            (!clean.is_empty()).then(|| truncate_chars(clean, 64).into_owned())
        } else {
            None
        };

        let q_trim = self.forward_filter.trim();
        let q_lower = q_trim.to_lowercase();
        let q_folded = fold_vn_search(q_trim);

        struct FwdCandidate {
            id: String,
            name: String,
            avatar: Option<String>,
            is_group: bool,
            is_cloud: bool,
            has_activity: bool,
            is_placeholder: bool,
            last_ts_ms: i64,
            cat_dot: Option<Color32>,
        }

        let mut candidates: Vec<FwdCandidate> = self
            .threads
            .iter()
            .filter_map(|t| {
                let hidden_locked = self.is_thread_hidden(&t.id, t.presentation.hidden)
                    && !self.unlocked_hidden_threads.contains(&t.id);
                if hidden_locked {
                    return None;
                }
                let is_cloud = self.is_thread_cloud(t);
                let has_activity = !t.messages.is_empty()
                    || !t.preview.trim().is_empty()
                    || is_cloud;
                let is_placeholder = crate::chat::is_placeholder_thread_name(&t.name, &t.id);
                if is_placeholder && !has_activity {
                    return None;
                }
                match self.forward_tab {
                    1 if !t.is_group => return None,
                    2 if t.is_group || is_cloud || t.presentation.is_oa == Some(true) => {
                        return None;
                    }
                    _ => {}
                }
                let label_opt = self.settings.thread_labels.get(&t.id).map(String::as_str);
                if let Some(ref cat) = self.forward_category {
                    if label_opt != Some(cat.as_str()) {
                        return None;
                    }
                }
                if !q_lower.is_empty()
                    && !matches_vn_query(&t.name, &q_lower, &q_folded)
                    && !(en && is_cloud && "my cloud".contains(&q_lower))
                    && !t.id.to_lowercase().contains(&q_lower)
                {
                    return None;
                }
                let cat_dot = label_opt.map(|lbl| match lbl {
                    "Khách hàng" => Color32::from_rgb(239, 68, 68),
                    "Gia đình" => Color32::from_rgb(34, 197, 94),
                    "Công việc" => Color32::from_rgb(249, 115, 22),
                    "Bạn bè" => Color32::from_rgb(168, 85, 247),
                    "Trả lời sau" => Color32::from_rgb(234, 179, 8),
                    _ => Color32::from_rgb(59, 130, 246),
                });
                let last_ts_ms = t
                    .messages
                    .last()
                    .map(|m| normalize_ts_ms(m.ts))
                    .unwrap_or(0);
                Some(FwdCandidate {
                    id: t.id.clone(),
                    name: t.name.clone(),
                    avatar: t.avatar.clone(),
                    is_group: t.is_group,
                    is_cloud,
                    has_activity,
                    is_placeholder,
                    last_ts_ms,
                    cat_dot,
                })
            })
            .collect();

        candidates.sort_by(|a, b| {
            b.is_cloud
                .cmp(&a.is_cloud)
                .then_with(|| b.has_activity.cmp(&a.has_activity))
                .then_with(|| a.is_placeholder.cmp(&b.is_placeholder))
                .then_with(|| b.last_ts_ms.cmp(&a.last_ts_ms))
                .then_with(|| a.name.cmp(&b.name))
        });

        let screen = ctx.screen_rect();
        let mut close_modal = false;
        let mut submit_share = false;

        egui::Area::new(Id::new("forward_share_modal_scrim"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (bg_r, bg_resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter().rect_filled(
                    bg_r,
                    Rounding::ZERO,
                    Color32::from_black_alpha(if pal.is_dark { 170 } else { 115 }),
                );
                if bg_resp.clicked() {
                    close_modal = true;
                }
            });

        let win_w = (screen.width() - 24.0).clamp(320.0, 470.0);
        let win_h = (screen.height() - 32.0).clamp(400.0, 590.0);
        egui::Window::new("forward_share_modal_win")
            .order(egui::Order::Foreground)
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(win_w, win_h))
            .frame(
                egui::Frame::none()
                    .fill(pal.bg_elevated)
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .rounding(Rounding::same(12.0))
                    .shadow(egui::epaint::Shadow {
                        offset: Vec2::new(0.0, 14.0),
                        blur: 36.0,
                        spread: 4.0,
                        color: Color32::from_black_alpha(if pal.is_dark { 160 } else { 45 }),
                    })
                    .inner_margin(Margin::symmetric(18.0, 16.0)),
            )
            .show(ctx, |ui| {
                let inner_w = (win_w - 36.0).max(240.0);
                ui.set_min_width(inner_w);
                ui.set_max_width(inner_w);

                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(tr(en, "Chia sẻ", "Share"))
                            .size(16.0)
                            .color(pal.text_primary)
                            .strong(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (cr, c_resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                        if c_resp.hovered() {
                            ui.painter().rect_filled(cr, Rounding::same(6.0), pal.bg_hover);
                        }
                        draw_lucide_icon(
                            ui.painter(),
                            cr.center(),
                            lucide::X,
                            14.5,
                            if c_resp.hovered() {
                                pal.text_primary
                            } else {
                                pal.text_secondary
                            },
                        );
                        let close_lbl = tr(en, "Đóng (Esc)", "Close (Esc)");
                        let (_, c_act) = crate::gui::theme::a11y_button(
                            ui,
                            c_resp.on_hover_cursor(CursorIcon::PointingHand),
                            close_lbl,
                            true,
                            pal,
                            Rounding::same(6.0),
                            false,
                        );
                        if c_act {
                            close_modal = true;
                        }
                    });
                });
                ui.add_space(6.0);
                context_menu_divider(ui, pal);
                ui.add_space(6.0);

                egui::Frame::none()
                    .fill(pal.bg_input)
                    .stroke(Stroke::new(1.2_f32, pal.border))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(Margin::symmetric(10.0, 4.0))
                    .show(ui, |ui| {
                        ui.set_min_width((inner_w - 20.0).max(160.0));
                        ui.horizontal(|ui| {
                            let (sr, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                            draw_lucide_icon(
                                ui.painter(),
                                sr.center(),
                                lucide::SEARCH,
                                13.5,
                                pal.text_muted,
                            );
                            ui.add(
                                egui::TextEdit::singleline(&mut self.forward_filter)
                                    .frame(false)
                                    .desired_width((inner_w - 48.0).max(120.0))
                                    .hint_text(tr(en, "Tìm kiếm…", "Search…")),
                            );
                        });
                    });
                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    for (tab_idx, tab_lbl) in [
                        (0_u8, tr(en, "Gần đây", "Recent")),
                        (1_u8, tr(en, "Nhóm trò chuyện", "Groups")),
                        (2_u8, tr(en, "Bạn bè", "Friends")),
                    ] {
                        let active = self.forward_tab == tab_idx;
                        let txt_col = if active {
                            pal.primary
                        } else {
                            pal.text_secondary
                        };
                        let galley = ui.fonts(|f| {
                            f.layout_no_wrap(
                                tab_lbl.to_string(),
                                FontId::proportional(13.0),
                                txt_col,
                            )
                        });
                        let (tab_rect, tresp) = ui.allocate_exact_size(
                            Vec2::new(galley.size().x + 4.0, 26.0),
                            Sense::click(),
                        );
                        ui.painter().text(
                            Pos2::new(tab_rect.center().x, tab_rect.top() + 10.0),
                            egui::Align2::CENTER_CENTER,
                            tab_lbl,
                            FontId::proportional(13.0),
                            if tresp.hovered() && !active {
                                pal.text_primary
                            } else {
                                txt_col
                            },
                        );
                        if active {
                            let bar = Rect::from_min_max(
                                Pos2::new(tab_rect.left(), tab_rect.bottom() - 2.5),
                                Pos2::new(tab_rect.right(), tab_rect.bottom()),
                            );
                            ui.painter().rect_filled(bar, Rounding::same(1.5), pal.primary);
                        }
                        if tresp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            self.forward_tab = tab_idx;
                        }
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let sel_cat = self
                            .forward_category
                            .as_deref()
                            .map(|k| forward_category_label(k, en))
                            .unwrap_or(tr(en, "Phân loại", "Category"));
                        egui::ComboBox::from_id_salt("forward_category_filter_combo")
                            .selected_text(sel_cat)
                            .width(116.0)
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_label(
                                        self.forward_category.is_none(),
                                        tr(en, "Tất cả", "All"),
                                    )
                                    .clicked()
                                {
                                    self.forward_category = None;
                                }
                                for cat in [
                                    "Khách hàng",
                                    "Gia đình",
                                    "Công việc",
                                    "Bạn bè",
                                    "Trả lời sau",
                                    "Đồng nghiệp",
                                ] {
                                    let is_cur = self.forward_category.as_deref() == Some(cat);
                                    if ui
                                        .selectable_label(is_cur, forward_category_label(cat, en))
                                        .clicked()
                                    {
                                        self.forward_category = Some(cat.to_string());
                                    }
                                }
                            });
                    });
                });
                context_menu_divider(ui, pal);

                let list_h = (win_h - 292.0).max(130.0);
                egui::ScrollArea::vertical()
                    .id_salt("forward_share_candidates_scroll")
                    .max_height(list_h)
                    .min_scrolled_height(list_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_min_width(inner_w - 8.0);
                        if candidates.is_empty() {
                            ui.add_space((list_h * 0.32).max(20.0));
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new(tr(
                                        en,
                                        "Không tìm thấy người dùng hoặc nhóm phù hợp",
                                        "No matching contacts or groups found",
                                    ))
                                    .size(12.8)
                                    .color(pal.text_muted),
                                );
                            });
                        } else {
                            let row_w = (ui.available_width() - 4.0).max(200.0);
                            for c in &candidates {
                                let selected =
                                    self.forward_selected_ids.iter().any(|s| s == &c.id);
                                let (row_r, row_resp) =
                                    ui.allocate_exact_size(Vec2::new(row_w, 48.0), Sense::click());
                                if selected || row_resp.hovered() {
                                    ui.painter().rect_filled(
                                        row_r,
                                        Rounding::same(8.0),
                                        if selected {
                                            pal.bg_selected
                                        } else {
                                            pal.bg_hover
                                        },
                                    );
                                }

                                let cb_r = Rect::from_center_size(
                                    Pos2::new(row_r.left() + 14.0, row_r.center().y),
                                    Vec2::splat(17.0),
                                );
                                if selected {
                                    ui.painter().rect_filled(
                                        cb_r,
                                        Rounding::same(4.0),
                                        pal.primary,
                                    );
                                    draw_lucide_icon(
                                        ui.painter(),
                                        cb_r.center(),
                                        lucide::CHECK,
                                        11.0,
                                        pal.primary_fg,
                                    );
                                } else {
                                    ui.painter().rect_stroke(
                                        cb_r,
                                        Rounding::same(4.0),
                                        Stroke::new(1.2_f32, pal.border),
                                    );
                                }

                                let av_c = Pos2::new(row_r.left() + 48.0, row_r.center().y);
                                if c.is_cloud {
                                    paint_cloud_avatar(ui.painter(), av_c, 17.0, pal);
                                } else {
                                    paint_user_avatar(
                                        ui.painter(),
                                        av_c,
                                        17.0,
                                        &c.name,
                                        c.is_group,
                                        c.avatar.as_deref(),
                                        &self.sticker_textures,
                                        &mut self.loading_stickers,
                                    );
                                }

                                let mut right_reserve = 12.0_f32;
                                if let Some(dot_col) = c.cat_dot {
                                    ui.painter().circle_filled(
                                        Pos2::new(row_r.right() - 12.0, row_r.center().y),
                                        4.5,
                                        dot_col,
                                    );
                                    right_reserve += 16.0;
                                }
                                if c.is_group {
                                    right_reserve += 42.0;
                                    ui.painter().text(
                                        Pos2::new(row_r.right() - right_reserve + 32.0, row_r.center().y),
                                        egui::Align2::RIGHT_CENTER,
                                        tr(en, "Nhóm", "Group"),
                                        FontId::proportional(11.0),
                                        pal.text_muted,
                                    );
                                }

                                let name_x = row_r.left() + 76.0;
                                let name_avail = (row_r.right() - name_x - right_reserve).max(40.0);
                                let name_font = FontId::proportional(13.5);
                                let raw_name = if en && c.is_cloud && c.name == "Cloud của tôi" {
                                    "My Cloud"
                                } else {
                                    c.name.as_str()
                                };
                                let disp_name = super::workspace::fit_text_to_width(
                                    ui,
                                    raw_name,
                                    &name_font,
                                    name_avail,
                                );
                                ui.painter().text(
                                    Pos2::new(name_x, row_r.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    disp_name,
                                    name_font,
                                    pal.text_primary,
                                );

                                if row_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    if let Some(pos) =
                                        self.forward_selected_ids.iter().position(|s| s == &c.id)
                                    {
                                        self.forward_selected_ids.remove(pos);
                                    } else {
                                        self.forward_selected_ids.push(c.id.clone());
                                    }
                                }
                            }
                        }
                    });

                ui.add_space(8.0);
                egui::Frame::none()
                    .fill(settings_btn_fill_secondary(pal))
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(Margin::symmetric(12.0, 9.0))
                    .show(ui, |ui| {
                        ui.set_min_width((inner_w - 24.0).max(160.0));
                        ui.horizontal(|ui| {
                            let (thumb_r, _) =
                                ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                            let rendered_thumb = photo_tkey
                                .as_ref()
                                .and_then(|k| self.sticker_textures.get(k))
                                .is_some_and(|tex| {
                                    ui.painter().image(
                                        tex.id(),
                                        thumb_r,
                                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                        Color32::WHITE,
                                    );
                                    true
                                });
                            if !rendered_thumb {
                                ui.painter().rect_filled(
                                    thumb_r,
                                    Rounding::same(6.0),
                                    pal.soft_tint(pal.primary),
                                );
                                let ic = if is_photo_msg {
                                    lucide::IMAGE
                                } else if is_sticker_msg {
                                    lucide::SMILE
                                } else if is_file_msg {
                                    lucide::FILE_TEXT
                                } else {
                                    lucide::FORWARD
                                };
                                draw_lucide_icon(
                                    ui.painter(),
                                    thumb_r.center(),
                                    ic,
                                    16.0,
                                    pal.primary_hover,
                                );
                            }
                            ui.add_space(6.0);
                            ui.vertical(|ui| {
                                ui.set_max_width((inner_w - 86.0).max(120.0));
                                ui.label(
                                    RichText::new(&preview_title)
                                        .size(13.0)
                                        .color(pal.text_primary)
                                        .strong(),
                                );
                                if let Some(ref sub) = preview_sub {
                                    ui.label(
                                        RichText::new(sub)
                                            .size(11.8)
                                            .color(pal.text_secondary),
                                    );
                                }
                            });
                        });
                    });

                ui.add_space(8.0);
                ui.add_sized(
                    [inner_w, 34.0],
                    egui::TextEdit::singleline(&mut self.forward_note)
                        .vertical_align(Align::Center)
                        .hint_text(tr(en, "Nhập tin nhắn…", "Add a message…")),
                );

                ui.add_space(8.0);
                context_menu_divider(ui, pal);
                ui.add_space(6.0);

                let sel_cnt = self.forward_selected_ids.len();
                let share_lbl = if sel_cnt > 0 {
                    format!("{} ({sel_cnt})", tr(en, "Chia sẻ", "Share"))
                } else {
                    tr(en, "Chia sẻ", "Share").to_string()
                };
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_enabled_ui(sel_cnt > 0, |ui| {
                            if settings_btn_primary(ui, share_lbl, pal).clicked() {
                                submit_share = true;
                            }
                        });
                        if settings_btn_secondary(ui, tr(en, "Huỷ", "Cancel"), pal).clicked() {
                            close_modal = true;
                        }
                    });
                });
            });

        if submit_share {
            let selected_targets: Vec<(String, bool, String)> = self
                .forward_selected_ids
                .iter()
                .filter_map(|sid| {
                    self.threads
                        .iter()
                        .find(|t| &t.id == sid)
                        .map(|t| (t.id.clone(), t.is_group, t.name.clone()))
                })
                .collect();
            let note_text = self.forward_note.trim().to_string();
            if let (Some(msg), Some(tx)) = (self.forward_msg.take(), WORKER_TX.get()) {
                let count = selected_targets.len();
                let single_name = selected_targets.first().map(|(_, _, n)| n.clone());
                for (target_id, target_is_group, target_name) in selected_targets {
                    let _ = tx.send(WorkerCmd::Forward {
                        target_id: target_id.clone(),
                        target_is_group,
                        msg: msg.clone(),
                        target_name,
                    });
                    if !note_text.is_empty() {
                        let _ = tx.send(WorkerCmd::SendMessage {
                            account_uin: self.user_uin.clone(),
                            to_id: target_id,
                            text: note_text.clone(),
                            mentions: Vec::new(),
                            is_group: target_is_group,
                            op_id: 0,
                            draft_revision: None,
                        });
                    }
                }
                let toast_txt = if count == 1 {
                    let target_disp = single_name
                        .map(|n| {
                            if en && n == "Cloud của tôi" {
                                "My Cloud".to_string()
                            } else {
                                n
                            }
                        })
                        .unwrap_or_else(|| tr(en, "hội thoại", "conversation").to_string());
                    if en {
                        format!("Forwarding to {target_disp}…")
                    } else {
                        format!("Đang chuyển tiếp tới {target_disp}…")
                    }
                } else if en {
                    format!("Forwarding to {count} conversations…")
                } else {
                    format!("Đang chuyển tiếp tới {count} hội thoại…")
                };
                self.show_toast(toast_txt.clone());
                self.status_msg = toast_txt;
                self.forward_selected_ids.clear();
                self.forward_note.clear();
                self.forward_filter.clear();
                self.forward_category = None;
                ctx.request_repaint();
            }
        } else if close_modal {
            self.forward_msg = None;
            self.forward_selected_ids.clear();
            self.forward_note.clear();
            self.forward_filter.clear();
            self.forward_category = None;
        }
    }

    pub(super) fn render_mention_profile_sheet(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        let Some(sheet) = self.mention_profile_sheet.clone() else {
            return;
        };

        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.mention_profile_sheet = None;
            return;
        }
        let en = self.is_en();

        let screen = ctx.screen_rect();
        egui::Area::new(Id::new("mention_profile_sheet_backdrop"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (_, bg_resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter().rect_filled(
                    screen,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(0, 0, 0, 125),
                );
                if bg_resp.clicked() {
                    self.mention_profile_sheet = None;
                }
            });

        let mut close_sheet = false;
        let mut action_view_profile = false;
        let mut action_open_dm = false;
        let mut action_call_free = false;
        let mut action_insert_mention = false;
        let card_w = 312.0_f32.min((screen.width() - 32.0).max(240.0));
        let is_self_account = !sheet.uid.is_empty() && sheet.uid == self.user_uin;
        let can_view_profile = !sheet.uid.is_empty();
        let can_dm_or_call = !sheet.uid.is_empty() && !is_self_account;
        let can_tag = sheet.is_group_context && !sheet.name.is_empty();

        let sheet_shadow = egui::epaint::Shadow {
            offset: Vec2::new(0.0, 12.0),
            blur: 32.0,
            spread: 2.0,
            color: Color32::from_black_alpha(if pal.is_dark { 150 } else { 42 }),
        };

        egui::Area::new(Id::new("mention_profile_sheet_card"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_width(card_w);
                ui.spacing_mut().item_spacing = Vec2::ZERO;

                let card_resp = egui::Frame::none()
                    .fill(pal.bg_elevated)
                    .rounding(Rounding::same(16.0))
                    .stroke(Stroke::NONE)
                    .shadow(sheet_shadow)
                    .inner_margin(Margin::ZERO)
                    .show(ui, |ui| {
                        ui.set_width(card_w);
                        ui.vertical_centered(|ui| {
                            ui.add_space(18.0);
                            let (av_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(60.0), Sense::hover());
                            paint_user_avatar(
                                ui.painter(),
                                av_rect.center(),
                                28.0,
                                &sheet.name,
                                false,
                                sheet.avatar.as_deref(),
                                &self.sticker_textures,
                                &mut self.loading_stickers,
                            );
                            if matches!(sheet.role_kind.as_str(), "creator" | "admin") {
                                let badge_c = av_rect.center() + Vec2::new(19.0, 19.0);
                                let badge_col = if sheet.role_kind == "creator" {
                                    Color32::from_rgb(245, 158, 11)
                                } else {
                                    Color32::from_rgb(148, 163, 184)
                                };
                                ui.painter().circle_filled(badge_c, 10.0, pal.bg_elevated);
                                ui.painter().circle_filled(badge_c, 8.5, Color32::from_rgb(71, 85, 105));
                                draw_lucide_icon(ui.painter(), badge_c, lucide::SHIELD_CHECK, 9.5, badge_col);
                            }
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new(&sheet.name)
                                    .size(16.5)
                                    .color(pal.text_primary)
                                    .strong(),
                            );
                            ui.add_space(3.0);
                            ui.label(
                                RichText::new(localize_member_role_label(&sheet.role_label, en))
                                    .size(12.5)
                                    .color(pal.text_secondary),
                            );
                            ui.add_space(16.0);
                        });

                        let last_row = if can_tag {
                            3
                        } else if can_dm_or_call {
                            2
                        } else if can_view_profile {
                            0
                        } else {
                            usize::MAX
                        };
                        let mut draw_row = |label: &str, is_last: bool| -> bool {
                            let (r, resp) =
                                ui.allocate_exact_size(Vec2::new(card_w, 44.0), Sense::click());
                            ui.painter().line_segment(
                                [Pos2::new(r.left(), r.top()), Pos2::new(r.right(), r.top())],
                                Stroke::new(1.0_f32, pal.border),
                            );
                            if resp.hovered() {
                                ui.painter().rect_filled(
                                    r,
                                    sheet_row_hover_rounding(16.0, is_last),
                                    pal.bg_hover,
                                );
                            }
                            ui.painter().text(
                                r.center(),
                                egui::Align2::CENTER_CENTER,
                                label,
                                FontId::proportional(14.5),
                                pal.link_text,
                            );
                            resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
                        };

                        if can_view_profile
                            && draw_row(tr(en, "Xem trang cá nhân", "View profile"), last_row == 0)
                        {
                            action_view_profile = true;
                        }
                        if can_dm_or_call
                            && draw_row(tr(en, "Nhắn tin riêng", "Send direct message"), last_row == 1)
                        {
                            action_open_dm = true;
                        }
                        if can_dm_or_call
                            && draw_row(tr(en, "Gọi Zalo miễn phí", "Free Zalo call"), last_row == 2)
                        {
                            action_call_free = true;
                        }
                        if can_tag
                            && draw_row(tr(en, "Nhắc tên trong nhóm", "Mention in group"), last_row == 3)
                        {
                            action_insert_mention = true;
                        }
                    });
                paint_rounded_frame_border(
                    ui,
                    card_resp.response.rect,
                    Rounding::same(16.0),
                    Stroke::new(1.0_f32, pal.border),
                );

                ui.add_space(8.0);
                let cancel_resp = egui::Frame::none()
                    .fill(pal.bg_elevated)
                    .rounding(Rounding::same(14.0))
                    .stroke(Stroke::NONE)
                    .shadow(sheet_shadow)
                    .inner_margin(Margin::ZERO)
                    .show(ui, |ui| {
                        let (r, resp) =
                            ui.allocate_exact_size(Vec2::new(card_w, 44.0), Sense::click());
                        if resp.hovered() {
                            ui.painter()
                                .rect_filled(r, Rounding::same(14.0), pal.bg_hover);
                        }
                        ui.painter().text(
                            r.center(),
                            egui::Align2::CENTER_CENTER,
                            tr(en, "Hủy", "Cancel"),
                            FontId::proportional(14.5),
                            pal.primary,
                        );
                        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            close_sheet = true;
                        }
                    });
                paint_rounded_frame_border(
                    ui,
                    cancel_resp.response.rect,
                    Rounding::same(14.0),
                    Stroke::new(1.0_f32, pal.border),
                );
            });

        if action_view_profile {
            let uid = sheet.uid.clone();
            self.feed_modal_open = true;
            self.feed_modal_tab = FeedModalTab::Profile;
            self.feed_target_uid = uid.clone();
            self.feed_loading_profile = true;
            self.feed_profile_error = None;
            self.trigger_feed_timeline_load();
            if let Some(tx) = WORKER_TX.get() {
                let _ = tx.send(WorkerCmd::FetchSocialProfile { target_uid: uid });
            }
            close_sheet = true;
        } else if action_open_dm {
            let uid = sheet.uid.clone();
            let fallback = Thread {
                presentation: Default::default(),
                unread: Default::default(),
                id: uid.clone(),
                name: sheet.name.clone(),
                preview: tr(en, "Bắt đầu cuộc trò chuyện", "Start conversation").to_string(),
                time: crate::ui::clock(),
                avatar: sheet.avatar.clone(),
                is_group: false,
                messages: Vec::new(),
                vanish: None,
            };
            self.open_conversation_by_id(&uid, Some(fallback), Default::default());
            self.show_toast(if en {
                format!("Opened conversation with {}", sheet.name)
            } else {
                format!("Đã mở cuộc trò chuyện với {}", sheet.name)
            });
            close_sheet = true;
        } else if action_call_free {
            self.start_outgoing_call(
                sheet.uid.clone(),
                sheet.name.clone(),
                false,
                false,
                tr(en, "Đang kết nối cuộc gọi thoại…", "Connecting voice call…").into(),
            );
            close_sheet = true;
        } else if action_insert_mention {
            let tag = format!("@{} ", sheet.name);
            if !self.input_message.contains(&format!("@{}", sheet.name)) {
                if !self.input_message.is_empty() && !self.input_message.ends_with(' ') {
                    self.input_message.push(' ');
                }
                self.input_message.push_str(&tag);
            }
            self.composer_focus_pending = true;
            close_sheet = true;
        }

        if close_sheet {
            self.mention_profile_sheet = None;
            ctx.request_repaint();
        }
    }

    /// Detect an `http://` or `https://` URL in `self.input_message` and asynchronously fetch its
    /// OpenGraph / Zalo `parselink` metadata (`title`, `desc`, `thumb`, `src`).
    pub(super) fn resolve_composer_link_preview(
        &mut self,
        ctx: &egui::Context,
    ) -> Option<crate::chat::LinkMetadata> {
        let Some(url) = crate::chat::extract_first_url(&self.input_message) else {
            self.dismissed_link_preview_for.clear();
            return None;
        };
        if self.dismissed_link_preview_for == url {
            return None;
        }
        let elapsed = self.last_composer_edit_at.elapsed();
        let debounce = Duration::from_millis(200);
        if elapsed < debounce {
            ctx.request_repaint_after(debounce - elapsed + Duration::from_millis(15));
            return self.link_metadata_cache.get(&url).cloned();
        }
        if let Some(cached) = self.link_metadata_cache.get(&url).cloned() {
            return Some(cached);
        }
        if self.loading_link_previews.insert(url.clone()) {
            if let Some(tx) = WORKER_TX.get() {
                let _ = tx.send(WorkerCmd::ParseLinkPreview { url: url.clone() });
            }
        }
        let en = self.is_en();
        let domain = url
            .split("://")
            .nth(1)
            .and_then(|r| r.split('/').next())
            .unwrap_or(tr(en, "Liên kết", "Link"))
            .to_string();
        Some(crate::chat::LinkMetadata {
            url,
            title: tr(en, "Đang tải thông tin liên kết…", "Loading link preview…").into(),
            desc: String::new(),
            thumb: String::new(),
            src: domain,
        })
    }

    /// Render a floating Link Preview card (`egui::Area`) anchored directly above `composer_rect`
    /// when the user types or pastes a URL into the composer input.
    pub(super) fn render_composer_link_preview_popover(
        &mut self,
        ctx: &egui::Context,
        composer_rect: Rect,
        meta: &crate::chat::LinkMetadata,
        pal: &ThemePalette,
    ) {
        let en = self.is_en();
        let strip_h = 72.0_f32;
        let strip_w = composer_rect.width().max(220.0);
        let pos = Pos2::new(
            composer_rect.left(),
            (composer_rect.top() - strip_h).max(48.0),
        );
        let mut dismiss_clicked = false;

        egui::Area::new(Id::new("zalo_composer_link_preview_popover"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(if pal.is_dark {
                        Color32::from_rgba_unmultiplied(33, 37, 43, 248)
                    } else {
                        Color32::from_rgba_unmultiplied(255, 255, 255, 250)
                    })
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .rounding(Rounding {
                        nw: 12.0,
                        ne: 12.0,
                        sw: 0.0,
                        se: 0.0,
                    })
                    .shadow(egui::epaint::Shadow {
                        offset: Vec2::new(0.0, -3.0),
                        blur: 12.0,
                        spread: 0.0,
                        color: Color32::from_black_alpha(if pal.is_dark { 85 } else { 24 }),
                    })
                    .inner_margin(Margin::symmetric(14.0, 8.0))
                    .show(ui, |ui| {
                        let inner_w = (strip_w - 28.0).max(160.0);
                        ui.set_min_width(inner_w);
                        ui.set_max_width(inner_w);
                        ui.set_max_height(54.0);
                        ui.horizontal(|ui| {
                            let thumb_key = if !meta.thumb.is_empty() {
                                Some(crate::gui::thumb_cache_key(&meta.thumb))
                            } else {
                                None
                            };
                            if let Some(tkey) = thumb_key.as_deref() {
                                if let Some(tex) = self.sticker_textures.get(tkey) {
                                    ui.add(
                                        egui::Image::new(tex)
                                            .fit_to_exact_size(Vec2::new(48.0, 48.0))
                                            .rounding(Rounding::same(7.0)),
                                    );
                                    ui.add_space(6.0);
                                }
                            }
                            let text_w = (inner_w - 94.0).max(100.0);
                            ui.vertical(|ui| {
                                ui.set_max_width(text_w);
                                ui.label(
                                    RichText::new(format!(
                                        "{} {}",
                                        lucide::GLOBE,
                                        truncate_chars(&meta.title, 54)
                                    ))
                                    .size(12.5)
                                    .color(pal.primary_hover)
                                    .strong(),
                                );
                                let sub = if !meta.desc.is_empty() {
                                    truncate_chars(&meta.desc, 68).into_owned()
                                } else {
                                    clean_display_url(&meta.url, 48)
                                };
                                ui.label(RichText::new(sub).size(11.3).color(pal.text_secondary));
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let close_lbl = tr(en, "Ẩn xem trước liên kết", "Hide link preview");
                                if crate::gui::theme::a11y_compact_button(
                                    ui,
                                    lucide::X,
                                    close_lbl,
                                    crate::gui::theme::MIN_HIT_TARGET,
                                )
                                .on_hover_text(close_lbl)
                                .clicked()
                                {
                                    dismiss_clicked = true;
                                }
                            });
                        });
                    });
            });

        if dismiss_clicked {
            self.dismissed_link_preview_for = meta.url.clone();
        }
    }

    pub(super) fn render_dev_logs(&mut self, ui: &mut egui::Ui) {
        let en = self.is_en();
        let entries = logger::get_entries();
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width(360.0);
                egui::ScrollArea::vertical()
                    .id_salt("dev_logs_list_scroll")
                    .show(ui, |ui| {
                        for e in entries.iter().rev() {
                            let st_str = e
                                .status
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| "ERR".into());
                            let row = ui.selectable_label(
                                self.selected_log
                                    .as_ref()
                                    .map(|s| s.id == e.id)
                                    .unwrap_or(false),
                                format!(
                                    "[{}] {} {} ({}ms)",
                                    e.timestamp, e.method, st_str, e.latency_ms
                                ),
                            );
                            if row.clicked() {
                                self.selected_log = Some(e.clone());
                            }
                        }
                    });
            });

            ui.separator();

            ui.vertical(|ui| {
                if let Some(e) = &self.selected_log {
                    ui.strong(format!("{} {}", e.method, e.url));
                    ui.label(if en {
                        format!(
                            "Time: {} · Latency: {}ms · HTTP: {:?}",
                            e.timestamp, e.latency_ms, e.status
                        )
                    } else {
                        format!(
                            "Thời gian: {} · Độ trễ: {}ms · HTTP: {:?}",
                            e.timestamp, e.latency_ms, e.status
                        )
                    });
                    if let Some(err) = &e.error_msg {
                        let pal = ThemePalette::dark();
                        ui.colored_label(
                            pal.danger_text,
                            if en {
                                format!("Error: {err}")
                            } else {
                                format!("Lỗi: {err}")
                            },
                        );
                    }
                    ui.separator();

                    egui::ScrollArea::vertical()
                        .id_salt("dev_logs_detail_scroll")
                        .show(ui, |ui| {
                            if let Some(dec) = &e.decrypted_preview {
                                ui.label(tr(
                                    en,
                                    "Dữ liệu giải mã (Decrypted Payload):",
                                    "Decrypted Payload:",
                                ));
                                ui.code(dec);
                            } else {
                                ui.label("Payload:");
                                ui.code(&e.payload_preview);
                            }
                        });
                } else {
                    ui.label(tr(
                        en,
                        "Chọn một request bên trái để kiểm tra chi tiết.",
                        "Select a request on the left to inspect details.",
                    ));
                }
            });
        });
    }

    pub(super) fn render_dev_scanner(&mut self, ui: &mut egui::Ui) {
        let en = self.is_en();
        egui::ScrollArea::vertical()
            .id_salt("dev_scanner_scroll")
            .show(ui, |ui| {
                ui.heading(tr(
                    en,
                    "Báo cáo quét chẩn đoán tự động:",
                    "Automated diagnostic scan report:",
                ));
                ui.add_space(6.0);

                if self.scanner_findings.is_empty() {
                    ui.label(tr(
                        en,
                        "Bấm 'Làm mới quét' để chạy kiểm tra.",
                        "Click 'Rescan' to run diagnostics.",
                    ));
                }

                let pal = if ui.visuals().dark_mode {
                    ThemePalette::dark()
                } else {
                    ThemePalette::light()
                };
                for f in &self.scanner_findings {
                    let (badge_text, color) = match f.level {
                        FindingLevel::Info => ("INFO", pal.accent_online),
                        FindingLevel::Warning => (
                            tr(en, "CẢNH BÁO", "WARNING"),
                            pal.warning,
                        ),
                        FindingLevel::Critical => (tr(en, "NGHIÊM TRỌNG", "CRITICAL"), pal.danger_text),
                    };

                    egui::Frame::group(ui.style())
                        .stroke(Stroke::new(1.0_f32, color))
                        .inner_margin(8.0)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.colored_label(color, format!("[{badge_text}]"));
                                ui.strong(&f.title);
                            });
                            ui.label(&f.detail);
                            ui.label(
                                RichText::new(if en {
                                    format!("Fix: {}", f.suggestion)
                                } else {
                                    format!("Khắc phục: {}", f.suggestion)
                                })
                                .color(Color32::from_rgb(0, 104, 255)),
                            );
                        });
                    ui.add_space(6.0);
                }
            });
    }

    pub(super) fn render_dev_crypto(&mut self, ui: &mut egui::Ui) {
        let en = self.is_en();
        egui::ScrollArea::vertical()
            .id_salt("dev_crypto_scroll")
            .show(ui, |ui| {
                ui.heading(tr(
                    en,
                    "Thông số mật mã & Khung giao thức:",
                    "Cryptography & Protocol Parameters:",
                ));
                ui.add_space(8.0);

                egui::Grid::new("crypto_grid").striped(true).show(ui, |ui| {
                    ui.label("API Version (zpw_ver):");
                    ui.code(crate::session::ZPW_VER);
                    ui.end_row();

                    ui.label("API Type (zpw_type):");
                    ui.code(crate::session::ZPW_TYPE);
                    ui.end_row();

                    ui.label("ParamCipher Master Key:");
                    ui.code(format!("{:02X?}", crate::param_cipher::PARAM_CIPHER_KEY));
                    ui.end_row();

                    ui.label("Zero IV:");
                    ui.code("00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 (16 zero bytes)");
                    ui.end_row();

                    ui.label(tr(en, "Thuật toán mã hoá:", "Encryption algorithm:"));
                    ui.label("AES-128-CBC / AES-256-CBC with PKCS7 padding");
                    ui.end_row();

                    ui.label(tr(en, "Chữ ký SignKey:", "SignKey signature:"));
                    ui.code("md5('zsecure' + tag + sorted_values)");
                    ui.end_row();
                });
            });
    }

    pub(super) fn render_dev_feed_packet(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let en = self.is_en();
        egui::ScrollArea::vertical()
            .id_salt("dev_feed_pkt_scroll")
            .show(ui, |ui| {
                ui.label(
                    RichText::new(tr(
                        en,
                        "Trình dựng gói nhị phân Feed (Cmd 50001 / Subcmd 1):",
                        "Feed Binary Packet Inspector (Cmd 50001 / Subcmd 1):",
                    ))
                    .size(13.0)
                    .color(pal.text_primary)
                    .strong(),
                );
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label("Owner UID:");
                    ui.add_sized(
                        [140.0, 26.0],
                        egui::TextEdit::singleline(&mut self.feed_pkt_owner_id),
                    );
                    ui.label("Viewer UID:");
                    ui.add_sized(
                        [140.0, 26.0],
                        egui::TextEdit::singleline(&mut self.feed_pkt_viewer_id),
                    );
                });
                ui.add_space(6.0);
                let owner_u64 = self.feed_pkt_owner_id.trim().parse::<u64>().unwrap_or(0);
                let viewer_u64 = self.feed_pkt_viewer_id.trim().parse::<u64>().unwrap_or(0);
                let payload = crate::feed::packet::build_get_feed_payload(
                    owner_u64,
                    viewer_u64,
                    self.feed_pkt_tab,
                    self.feed_pkt_page,
                    self.feed_pkt_count,
                );
                let req_pkt = crate::feed::packet::build_request_packet(
                    crate::feed::packet::CMD_FEED_TIMELINE,
                    crate::feed::packet::SUBCMD_GET_FEED,
                    &payload,
                );
                let hex_str: String = req_pkt
                    .iter()
                    .map(|b| format!("{b:02X}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                ui.code(&hex_str);
                if crate::gui::theme::a11y_compact_button(
                    ui,
                    format!("{} {}", lucide::COPY, tr(en, "Sao chép Hex Packet", "Copy Hex Packet")),
                    tr(en, "Sao chép gói tin Command 50001", "Copy Command 50001 hex packet"),
                    crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                )
                .clicked()
                {
                    ui.ctx().copy_text(hex_str);
                    self.show_toast(tr(
                        en,
                        "Đã sao chép gói tin Command 50001 vào clipboard",
                        "Copied Command 50001 packet to clipboard",
                    ));
                }
            });
    }
}

/// Extract up to 6 concise changelog bullet lines from a GitHub Release body,
/// skipping images (`![...]`), tables (`|...|`), code blocks (` ``` `), and OS install instructions.
fn extract_concise_changelog(markdown: &str) -> Vec<String> {
    let mut bullets: Vec<String> = Vec::new();
    let mut in_code = false;
    let mut in_install_section = false;

    for line in markdown.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code || trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('#') {
            let h_low = trimmed.to_lowercase();
            in_install_section = h_low.contains("bản cài đặt")
                || h_low.contains("hướng dẫn cài")
                || h_low.contains("installation");
            continue;
        }
        if in_install_section {
            continue;
        }
        if let Some(b) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            let b_clean = b.trim();
            let b_low = b_clean.to_lowercase();
            if b_clean.is_empty()
                || b_low.starts_with("bộ cài đặt:")
                || b_low.starts_with("bản chạy ngay")
                || b_low.contains("sudo apt")
                || b_low.contains("sudo dnf")
                || b_low.contains(".deb")
                || b_low.contains(".rpm")
                || b_low.contains(".dmg")
                || b_low.contains(".appimage")
            {
                continue;
            }
            bullets.push(b_clean.to_string());
        }
    }
    bullets
}

/// Render a single bullet item containing `**bold**`, `` `code` ``, and `[label](url)` links
/// into one unified wrapped `LayoutJob` so the bullet `• ` and text never collide or clip.
fn render_markdown_bullet_line(
    ui: &mut egui::Ui,
    text: &str,
    size: f32,
    bullet_color: Color32,
    base_color: Color32,
    pal: &ThemePalette,
) -> Option<String> {
    let mut job = egui::text::LayoutJob::default();
    job.append(
        "•  ",
        0.0,
        egui::TextFormat {
            font_id: FontId::proportional(size + 0.5),
            color: bullet_color,
            ..Default::default()
        },
    );
    let first_link = append_markdown_inline_to_job(&mut job, text, size, base_color, pal);
    if let Some(url) = first_link {
        let resp = ui.add(egui::Label::new(job).wrap().sense(Sense::click()));
        if resp
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(&url)
            .clicked()
        {
            if let Err(e) = open_external_url(&url) {
                return Some(e);
            }
        }
        None
    } else {
        ui.add(egui::Label::new(job).wrap());
        None
    }
}

fn find_next_markdown_link(s: &str) -> Option<(usize, usize, usize)> {
    let mut search_from = 0;
    while let Some(rel_lb) = s[search_from..].find('[') {
        let lb = search_from + rel_lb;
        let after_lb = &s[lb + 1..];
        if let Some(rb) = after_lb.find("](") {
            let label_part = &after_lb[..rb];
            if !label_part.contains('[') && !label_part.contains('\n') {
                let after_rb = &after_lb[rb + 2..];
                if let Some(rp) = after_rb.find(')') {
                    let url_part = &after_rb[..rp];
                    if !url_part.contains(' ') && !url_part.contains('\n') {
                        return Some((lb, lb + 1 + rb, lb + 1 + rb + 2 + rp));
                    }
                }
            }
        }
        search_from = lb + 1;
    }
    None
}

fn append_markdown_inline_to_job(
    job: &mut egui::text::LayoutJob,
    text: &str,
    size: f32,
    base_color: Color32,
    pal: &ThemePalette,
) -> Option<String> {
    let mut first_link: Option<String> = None;
    let mut rest = text;

    while !rest.is_empty() {
        let next_bold = rest.find("**");
        let next_code = rest.find('`');
        let next_link = find_next_markdown_link(rest);

        let min_pos = [next_bold, next_code, next_link.map(|(lb, _, _)| lb)]
            .into_iter()
            .flatten()
            .min();

        let Some(pos) = min_pos else {
            job.append(
                rest,
                0.0,
                egui::TextFormat {
                    font_id: FontId::proportional(size),
                    color: base_color,
                    ..Default::default()
                },
            );
            break;
        };

        if pos > 0 {
            job.append(
                &rest[..pos],
                0.0,
                egui::TextFormat {
                    font_id: FontId::proportional(size),
                    color: base_color,
                    ..Default::default()
                },
            );
            rest = &rest[pos..];
            continue;
        }

        if let Some((0, rb_idx, rp_idx)) = next_link {
            let label = &rest[1..rb_idx];
            let url = &rest[rb_idx + 2..rp_idx];
            if first_link.is_none() && (url.starts_with("http://") || url.starts_with("https://")) {
                first_link = Some(url.to_string());
            }
            let clean_lbl = label.trim_matches('*').trim_matches('`');
            job.append(
                clean_lbl,
                0.0,
                egui::TextFormat {
                    font_id: FontId::proportional(size),
                    color: pal.primary_hover,
                    underline: Stroke::new(1.0_f32, pal.primary_hover),
                    ..Default::default()
                },
            );
            rest = &rest[rp_idx + 1..];
            continue;
        }

        if rest.starts_with("**") {
            let after = &rest[2..];
            if let Some(end_b) = after.find("**") {
                let bold_txt = &after[..end_b];
                let clean_bold = extract_markdown_links_inline(bold_txt);
                job.append(
                    &clean_bold,
                    0.0,
                    egui::TextFormat {
                        font_id: FontId::proportional(size + 0.3),
                        color: pal.text_primary,
                        ..Default::default()
                    },
                );
                rest = &after[end_b + 2..];
                continue;
            }
        }

        if rest.starts_with('`') {
            let after = &rest[1..];
            if let Some(end_c) = after.find('`') {
                let code_txt = &after[..end_c];
                job.append(
                    code_txt,
                    0.0,
                    egui::TextFormat {
                        font_id: FontId::monospace((size - 0.6).max(10.5)),
                        color: pal.primary_hover,
                        background: pal.bg_input,
                        ..Default::default()
                    },
                );
                rest = &after[end_c + 1..];
                continue;
            }
        }

        let mut chars = rest.chars();
        if let Some(ch) = chars.next() {
            let mut buf = [0u8; 4];
            job.append(
                ch.encode_utf8(&mut buf),
                0.0,
                egui::TextFormat {
                    font_id: FontId::proportional(size),
                    color: base_color,
                    ..Default::default()
                },
            );
            rest = chars.as_str();
        } else {
            break;
        }
    }

    first_link
}

/// Collapse `[label](url)` inside a bold segment into `label` so raw URLs never leak.
fn extract_markdown_links_inline(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while !rest.is_empty() {
        if let Some((lb, rb, rp)) = find_next_markdown_link(rest) {
            out.push_str(&rest[..lb]);
            out.push_str(&rest[lb + 1..rb]);
            rest = &rest[rp + 1..];
        } else {
            out.push_str(rest);
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::epaint::{RectShape, Shape};

    fn collect_rect_shapes<'a>(
        clip_rect: Rect,
        shape: &'a Shape,
        out: &mut Vec<(Rect, &'a RectShape)>,
    ) {
        match shape {
            Shape::Rect(r) => out.push((clip_rect, r)),
            Shape::Vec(children) => {
                for child in children {
                    collect_rect_shapes(clip_rect, child, out);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn settings_modal_frames_round_outer_corners_and_stroke_on_top() {
        assert_eq!(sheet_row_hover_rounding(16.0, false), Rounding::ZERO);
        assert_eq!(
            sheet_row_hover_rounding(16.0, true),
            Rounding {
                nw: 0.0,
                ne: 0.0,
                sw: 16.0,
                se: 16.0,
            }
        );

        let content_pad_x = 24.0_f32;
        let win_w = 780.0_f32;
        let win_h = 600.0_f32;
        let sidebar_w = 200.0_f32;
        let content_w = (win_w - sidebar_w - 20.0 - content_pad_x * 2.0).max(160.0);

        for pal in [ThemePalette::dark(), ThemePalette::light()] {
            let outer_frame = settings_modal_frame(&pal);
            assert_eq!(outer_frame.rounding, Rounding::same(12.0));
            assert_eq!(outer_frame.stroke, Stroke::NONE);
            assert_eq!(outer_frame.inner_margin, Margin::ZERO);
            assert_eq!(outer_frame.fill, pal.bg_chat_canvas);

            let sidebar_frame = settings_modal_sidebar_frame(&pal);
            assert_eq!(
                sidebar_frame.rounding,
                Rounding {
                    nw: 12.0,
                    ne: 0.0,
                    sw: 12.0,
                    se: 0.0,
                }
            );
            assert_eq!(sidebar_frame.fill, pal.bg_sidebar);

            let content_frame = settings_modal_content_frame(content_pad_x);
            assert_eq!(content_frame.fill, Color32::TRANSPARENT);

            let ctx = egui::Context::default();
            let mut final_shapes = Vec::new();
            for frame_idx in 0..3 {
                let raw_input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1024.0, 768.0))),
                    time: Some(frame_idx as f64 * 0.5),
                    ..Default::default()
                };
                let output = ctx.run(raw_input, |ctx| {
                    egui::Window::new("settings_window_modal")
                        .order(egui::Order::Foreground)
                        .title_bar(false)
                        .collapsible(false)
                        .resizable(false)
                        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                        .fixed_size(Vec2::new(win_w, win_h))
                        .frame(settings_modal_frame(&pal))
                        .show(ctx, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                settings_modal_sidebar_frame(&pal).show(ui, |ui| {
                                    ui.set_width(sidebar_w);
                                    ui.set_height(win_h - 32.0);
                                });
                                settings_modal_content_frame(content_pad_x).show(ui, |ui| {
                                    ui.vertical(|ui| {
                                        ui.set_min_width(content_w);
                                        ui.set_max_width(content_w);
                                        ui.set_height(win_h - 32.0);
                                    });
                                });
                            });
                            let min_r = ui.min_rect();
                            let border_rect = min_r.union(Rect::from_min_size(
                                min_r.min,
                                Vec2::new(win_w, win_h),
                            ));
                            paint_rounded_frame_border(
                                ui,
                                border_rect,
                                Rounding::same(SETTINGS_MODAL_RADIUS),
                                Stroke::new(SETTINGS_MODAL_BORDER_WIDTH, pal.border),
                            );
                        });
                });
                if frame_idx == 2 {
                    final_shapes = output.shapes;
                }
            }

            let mut rects = Vec::new();
            for clipped in &final_shapes {
                collect_rect_shapes(clipped.clip_rect, &clipped.shape, &mut rects);
            }

            let outer_idx = rects
                .iter()
                .position(|(_, r)| {
                    r.fill == pal.bg_chat_canvas && r.rounding == Rounding::same(12.0)
                })
                .expect("outer modal fill shape missing");
            let outer_rect = rects[outer_idx].1.rect;

            let sidebar_idx = rects
                .iter()
                .position(|(_, r)| {
                    r.fill == pal.bg_sidebar
                        && r.rounding
                            == Rounding {
                                nw: 12.0,
                                ne: 0.0,
                                sw: 12.0,
                                se: 0.0,
                            }
                })
                .expect("sidebar fill shape missing");

            assert!(
                !rects
                    .iter()
                    .any(|(_, r)| r.fill != Color32::TRANSPARENT && r.rounding == Rounding::ZERO),
                "unexpected square filled rect inside rounded modal: {rects:?}"
            );

            let expected_stroke = Stroke::new(1.2_f32, pal.border);
            let border_idx = rects
                .iter()
                .position(|(_, r)| {
                    r.fill == Color32::TRANSPARENT
                        && r.stroke == expected_stroke
                        && r.rounding == Rounding::same(12.0)
                })
                .expect("top border stroke shape missing");

            let (border_clip, border_shape) = rects[border_idx];
            assert_eq!(border_shape.rect, outer_rect);
            assert!(border_idx > outer_idx && border_idx > sidebar_idx);
            assert!(border_clip.contains_rect(border_shape.rect.expand(0.6)));
        }
    }

    #[test]
    fn floating_toast_classifies_tones_and_keeps_accent_bar_inside_rounded_card() {
        assert_eq!(
            classify_toast_visual("⚠️ Máy chủ Zalo không còn trả đường dẫn"),
            (ToastTone::Warning, "Máy chủ Zalo không còn trả đường dẫn")
        );
        assert_eq!(
            classify_toast_visual("❌ Lỗi kết nối"),
            (ToastTone::Danger, "Lỗi kết nối")
        );
        assert_eq!(
            classify_toast_visual("✅ Đã lưu tập tin"),
            (ToastTone::Success, "Đã lưu tập tin")
        );
        assert_eq!(
            classify_toast_visual("⏳ Đang tải video…"),
            (ToastTone::Progress, "Đang tải video…")
        );
        assert_eq!(
            classify_toast_visual("Đã hiển thị toàn bộ lịch sử"),
            (ToastTone::Info, "Đã hiển thị toàn bộ lịch sử")
        );

        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1024.0, 768.0));
        for pal in [ThemePalette::dark(), ThemePalette::light()] {
            let ctx = egui::Context::default();
            let mut final_shapes = Vec::new();
            let mut measured_card = Rect::NOTHING;
            for frame_idx in 0..3 {
                let raw_input = egui::RawInput {
                    screen_rect: Some(screen),
                    time: Some(frame_idx as f64 * 0.5),
                    ..Default::default()
                };
                let output = ctx.run(raw_input, |ctx| {
                    let (_, card_rect, _) = show_floating_toast_notice(
                        ctx,
                        &pal,
                        "⚠️ Máy chủ Zalo không còn trả đường dẫn cho ảnh/tệp này",
                        1.0,
                        screen,
                        false,
                    );
                    measured_card = card_rect;
                });
                if frame_idx == 2 {
                    final_shapes = output.shapes;
                }
            }

            let mut rects = Vec::new();
            for clipped in &final_shapes {
                collect_rect_shapes(clipped.clip_rect, &clipped.shape, &mut rects);
            }

            assert!(measured_card.width() >= 100.0 && measured_card.height() >= 20.0);
            for (_, r) in &rects {
                if r.blur_width > 0.0 {
                    continue;
                }
                assert!(
                    r.rect.left() >= measured_card.left() - 0.5
                        && r.rect.right() <= measured_card.right() + 0.5
                        && r.rect.top() >= measured_card.top() - 0.5
                        && r.rect.bottom() <= measured_card.bottom() + 0.5,
                    "toast shape {:?} protrudes outside card {:?}",
                    r.rect,
                    measured_card
                );
            }
            assert!(
                rects
                    .iter()
                    .any(|(_, r)| r.fill == pal.warning && r.rect.width() <= 4.0 && r.rounding == Rounding::same(1.5)),
                "expected inset warning pill rect inside toast"
            );
            assert!(
                !rects.iter().any(|(_, r)| r.fill == pal.accent_online),
                "warning toast must not show a green dot"
            );
        }
    }

    #[test]
    fn modals_i18n_helpers_translate_english_and_preserve_vi_defaults() {
        assert_eq!(
            classify_toast_visual("Error: network timeout"),
            (ToastTone::Danger, "Error: network timeout")
        );
        assert_eq!(
            classify_toast_visual("Error exporting theme.json: denied"),
            (ToastTone::Danger, "Error exporting theme.json: denied")
        );
        assert_eq!(
            tray_bubble_mode_label(TrayBubbleMode::Full, false),
            TrayBubbleMode::Full.label()
        );
        assert_eq!(
            tray_bubble_mode_label(TrayBubbleMode::Full, true),
            "Full chat bubble"
        );
        assert_eq!(
            tray_bubble_mode_description(TrayBubbleMode::Off, false),
            TrayBubbleMode::Off.description()
        );
        assert!(tray_bubble_mode_description(TrayBubbleMode::Off, true).contains("tray"));
        assert_eq!(
            media_category_label(crate::storage_manager::MediaCategory::Photos, false),
            crate::storage_manager::MediaCategory::Photos.label_vi()
        );
        assert_eq!(
            media_category_label(crate::storage_manager::MediaCategory::Voices, true),
            "Voice messages"
        );
        assert_eq!(forward_category_label("Khách hàng", false), "Khách hàng");
        assert_eq!(forward_category_label("Khách hàng", true), "Customers");
        assert_eq!(forward_category_label("CustomTag", true), "CustomTag");
        assert_eq!(localize_member_role_label("Trưởng nhóm", true), "Group owner");
        assert_eq!(localize_member_role_label("Phó nhóm", false), "Phó nhóm");
    }
}

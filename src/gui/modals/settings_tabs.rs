use super::super::theme::tr;
use super::super::*;
use super::{
    extract_concise_changelog, media_category_label, paint_rounded_frame_border,
    render_markdown_bullet_line, settings_btn_danger, settings_btn_fill_secondary,
    settings_btn_primary, settings_btn_secondary, settings_modal_content_frame,
    settings_modal_frame, settings_modal_sidebar_frame, tray_bubble_mode_description,
    tray_bubble_mode_label, SETTINGS_MODAL_BORDER_WIDTH, SETTINGS_MODAL_RADIUS,
};

fn settings_btn_accent(
    ui: &mut egui::Ui,
    label: impl Into<String>,
    pal: &ThemePalette,
) -> egui::Response {
    let btn = egui::Button::new(
        RichText::new(label.into())
            .size(12.2)
            .color(pal.primary_hover)
            .strong(),
    )
    .fill(pal.soft_tint(pal.primary))
    .stroke(Stroke::new(1.0_f32, pal.soft_stroke(pal.primary)))
    .rounding(Rounding::same(7.0))
    .wrap_mode(egui::TextWrapMode::Extend)
    .min_size(Vec2::new(0.0, 30.0));
    ui.add(btn).on_hover_cursor(CursorIcon::PointingHand)
}

fn settings_pill_btn(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    pal: &ThemePalette,
) -> egui::Response {
    let text = if selected {
        RichText::new(label)
            .size(12.2)
            .color(pal.primary_hover)
            .strong()
    } else {
        RichText::new(label).size(12.2).color(pal.text_primary)
    };
    let btn = egui::Button::new(text)
        .fill(if selected {
            pal.bg_selected
        } else {
            settings_btn_fill_secondary(pal)
        })
        .stroke(Stroke::new(
            if selected { 1.5_f32 } else { 1.0_f32 },
            if selected { pal.primary } else { pal.border },
        ))
        .rounding(Rounding::same(7.0))
        .wrap_mode(egui::TextWrapMode::Extend)
        .min_size(Vec2::new(0.0, 28.0));
    ui.add(btn).on_hover_cursor(CursorIcon::PointingHand)
}

fn settings_card_frame(pal: &ThemePalette) -> egui::Frame {
    egui::Frame::none()
        .fill(pal.bg_elevated)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::symmetric(14.0, 12.0))
}

impl ZaloGuiApp {
    pub(in crate::gui) fn render_settings_modal(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        if !self.settings_modal_open {
            self.app_lock_ui.reset_settings_drafts();
            return;
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.settings_modal_open = false;
            self.app_lock_ui.reset_settings_drafts();
            self.settings.save();
            return;
        }

        let en = self.is_en();
        let mut open = true;
        let screen = ctx.screen_rect();
        let metrics = crate::gui::layout::compute_settings_modal_metrics(screen.size());
        let win_w = metrics.win_w;
        let win_h = metrics.win_h;
        let content_pad_x = metrics.pad_x;
        let modal_rect = Rect::from_center_size(screen.center(), Vec2::new(win_w, win_h));

        // Full-screen translucent scrim behind the Settings modal (blocks background clicks)
        egui::Area::new(Id::new("settings_modal_frosted_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (bg_rect, bg_resp) =
                    ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
                ui.painter().rect_filled(
                    bg_rect,
                    Rounding::ZERO,
                    if pal.is_dark {
                        Color32::from_rgba_unmultiplied(6, 9, 16, 178)
                    } else {
                        Color32::from_rgba_unmultiplied(15, 23, 42, 132)
                    },
                );
                if bg_resp.clicked() {
                    if let Some(pos) = bg_resp.interact_pointer_pos() {
                        if !modal_rect.contains(pos) {
                            open = false;
                        }
                    }
                }
            });

        let mut theme_switched = false;
        let mut trigger_sync = false;
        let mut trigger_phone_sync = false;
        let mut apply_proxy_now = false;
        let mut clear_proxy_now = false;
        let mut spawn_multi_zalo = false;
        let mut pick_dl_dir = false;
        let mut open_dl_dir = false;
        let mut pick_storage_root = false;
        let mut clear_cache_now = false;
        let mut open_storage_dir: Option<std::path::PathBuf> = None;
        let mut pick_migrate_file = false;
        let mut pick_migrate_dir = false;
        let mut trigger_zalo_pc_migrate = false;
        let mut export_theme_tpl = false;
        let mut reload_theme_json = false;
        let mut export_sticker_tpl = false;
        let mut reload_sticker_json = false;
        let mut export_autoreply_tpl = false;
        let mut do_logout = false;
        let mut lock_now_requested = false;
        let mut switch_to_uin: Option<String> = None;
        let mut add_new_account = false;
        egui::Window::new("settings_window_modal")
            .order(egui::Order::Foreground)
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(win_w, win_h))
            .frame(settings_modal_frame(pal))
            .show(ctx, |ui| {
                // Form controls inside Settings: thin neutral outline, a visible slider rail
                // (inactive.bg_fill) and the filled part of sliders in the accent colour.
                {
                    let v = ui.visuals_mut();
                    let r = Rounding::same(7.0);
                    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, pal.border);
                    v.widgets.inactive.bg_fill = pal.bg_input_track;
                    v.widgets.inactive.weak_bg_fill = settings_btn_fill_secondary(pal);
                    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
                    v.widgets.hovered.bg_fill = pal.bg_hover;
                    v.widgets.hovered.weak_bg_fill = pal.bg_hover;
                    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, pal.primary);
                    v.widgets.active.bg_fill = pal.bg_selected;
                    v.widgets.active.weak_bg_fill = pal.bg_selected;
                    v.widgets.active.fg_stroke = Stroke::new(1.2_f32, pal.text_primary);
                    v.slider_trailing_fill = true;
                    v.widgets.inactive.rounding = r;
                    v.widgets.hovered.rounding = r;
                    v.widgets.active.rounding = r;
                    v.widgets.open.rounding = r;
                }
                let settings_tabs = [
                    (SettingsTab::General, lucide::SETTINGS, tr(en, "Cài đặt chung", "General")),
                    (SettingsTab::Account, lucide::USER, tr(en, "Tài khoản", "Account")),
                    (SettingsTab::Privacy, lucide::LOCK, tr(en, "Quyền riêng tư", "Privacy")),
                    (SettingsTab::Sync, lucide::REFRESH, tr(en, "Đồng bộ tin nhắn", "Message Sync")),
                    (SettingsTab::DataStorage, lucide::FOLDER_OPEN, tr(en, "Quản lý dữ liệu", "Data Management")),
                    (SettingsTab::Appearance, lucide::PAINTBRUSH, tr(en, "Giao diện", "Appearance")),
                    (SettingsTab::Notifications, lucide::BELL, tr(en, "Thông báo", "Notifications")),
                    (SettingsTab::Messages, lucide::MESSAGE_SQUARE, tr(en, "Tin nhắn", "Messages")),
                    (SettingsTab::Utilities, lucide::SLIDERS, tr(en, "Tiện ích", "Utilities")),
                    (SettingsTab::Update, lucide::SPARKLES, tr(en, "Cập nhật", "Updates")),
                ];

                if let Some(sidebar_w) = metrics.sidebar_w {
                    egui::SidePanel::left("settings_nav_side_panel")
                        .resizable(false)
                        .exact_width(sidebar_w)
                        .frame(settings_modal_sidebar_frame(pal))
                        .show_inside(ui, |ui| {
                            ui.vertical(|ui| {
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(tr(en, "Cài đặt", "Settings"))
                                        .size(17.5)
                                        .color(pal.text_primary)
                                        .strong(),
                                );
                                ui.add_space(10.0);

                                egui::ScrollArea::vertical()
                                    .id_salt("settings_sidebar_tabs_scroll")
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        let tab_w = (sidebar_w - 4.0).max(120.0);
                                        for (tab, icon, title) in settings_tabs {
                                            let is_active = self.settings_tab == tab;
                                            let text_col = if is_active {
                                                pal.primary_hover
                                            } else {
                                                pal.text_secondary
                                            };

                                            let (rect, resp) = ui.allocate_exact_size(
                                                Vec2::new(tab_w, 36.0),
                                                Sense::click(),
                                            );
                                            if is_active || resp.hovered() {
                                                ui.painter().rect_filled(
                                                    rect,
                                                    Rounding::same(8.0),
                                                    if is_active {
                                                        pal.bg_selected
                                                    } else {
                                                        pal.bg_hover
                                                    },
                                                );
                                            }
                                            let icon_pt = Pos2::new(rect.left() + 14.0, rect.center().y);
                                            draw_lucide_icon(
                                                ui.painter(),
                                                icon_pt,
                                                icon,
                                                14.5,
                                                text_col,
                                            );
                                            let text_pt = Pos2::new(rect.left() + 34.0, rect.center().y);
                                            ui.painter().text(
                                                text_pt,
                                                egui::Align2::LEFT_CENTER,
                                                title,
                                                FontId::proportional(13.0),
                                                if is_active {
                                                    pal.text_primary
                                                } else {
                                                    text_col
                                                },
                                            );
                                            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                                            let (_, tab_act) = crate::gui::theme::a11y_tab(
                                                ui,
                                                resp,
                                                title,
                                                is_active,
                                                true,
                                                pal,
                                                Rounding::same(8.0),
                                            );
                                            if tab_act {
                                                self.settings_tab = tab;
                                                if tab == SettingsTab::DataStorage {
                                                    crate::storage_manager::trigger_scan();
                                                }
                                                if tab == SettingsTab::Sync {
                                                    self.zalo_pc_detection = Some(
                                                        crate::store::detect_zalo_pc_installation(&self.user_uin),
                                                    );
                                                }
                                            }
                                            ui.add_space(2.0);
                                        }
                                        ui.add_space(8.0);
                                        ui.separator();
                                        ui.add_space(8.0);

                                        let (lo_rect, lo_resp) = ui.allocate_exact_size(
                                            Vec2::new(tab_w, 36.0),
                                            Sense::click(),
                                        );
                                        if lo_resp.hovered() {
                                            ui.painter().rect_filled(
                                                lo_rect,
                                                Rounding::same(8.0),
                                                pal.soft_tint(pal.danger),
                                            );
                                        }
                                        let lo_icon_pt = Pos2::new(lo_rect.left() + 14.0, lo_rect.center().y);
                                        draw_lucide_icon(
                                            ui.painter(),
                                            lo_icon_pt,
                                            lucide::LOG_OUT,
                                            14.5,
                                            pal.danger_text,
                                        );
                                        let lo_text_pt = Pos2::new(lo_rect.left() + 34.0, lo_rect.center().y);
                                        let lo_lbl = tr(en, "Đăng xuất", "Log out");
                                        ui.painter().text(
                                            lo_text_pt,
                                            egui::Align2::LEFT_CENTER,
                                            lo_lbl,
                                            FontId::proportional(13.0),
                                            pal.danger_text,
                                        );
                                        let lo_resp = lo_resp
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .on_hover_text(tr(
                                                en,
                                                "Đăng xuất khỏi tài khoản Zalo hiện tại",
                                                "Log out of the current Zalo account",
                                            ));
                                        let (_, lo_act) = crate::gui::theme::a11y_button(
                                            ui,
                                            lo_resp,
                                            lo_lbl,
                                            true,
                                            pal,
                                            Rounding::same(8.0),
                                            false,
                                        );
                                        if lo_act {
                                            do_logout = true;
                                        }
                                    });
                            });
                        });
                } else {
                    egui::TopBottomPanel::top("settings_nav_top_panel")
                        .resizable(false)
                        .frame(settings_modal_sidebar_frame(pal))
                        .show_inside(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                                for (tab, _, title) in settings_tabs {
                                    let is_active = self.settings_tab == tab;
                                    let btn = egui::Button::new(
                                        RichText::new(title).size(11.5).color(if is_active {
                                            pal.primary_fg
                                        } else {
                                            pal.text_primary
                                        }),
                                    )
                                    .fill(if is_active { pal.primary } else { pal.bg_elevated })
                                    .rounding(Rounding::same(6.0))
                                    .min_size(Vec2::new(56.0, 28.0));
                                    let resp = ui.add(btn).on_hover_cursor(CursorIcon::PointingHand);
                                    let (_, tab_act) = crate::gui::theme::a11y_tab(
                                        ui,
                                        resp,
                                        title,
                                        is_active,
                                        true,
                                        pal,
                                        Rounding::same(6.0),
                                    );
                                    if tab_act {
                                        self.settings_tab = tab;
                                        if tab == SettingsTab::DataStorage {
                                            crate::storage_manager::trigger_scan();
                                        }
                                        if tab == SettingsTab::Sync {
                                            self.zalo_pc_detection = Some(
                                                crate::store::detect_zalo_pc_installation(&self.user_uin),
                                            );
                                        }
                                    }
                                }
                                let lo_lbl = tr(en, "Đăng xuất", "Log out");
                                if crate::gui::theme::a11y_compact_button(
                                    ui,
                                    RichText::new(lo_lbl).size(11.5).color(pal.danger_text),
                                    lo_lbl,
                                    crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                )
                                .clicked()
                                {
                                    do_logout = true;
                                }
                            });
                        });
                }

                let content_w = ui.available_width().max(metrics.content_w);
                settings_modal_content_frame(content_pad_x)
                    .show(ui, |ui| {
                        // Restore comfortable widget spacing inside Settings content.
                        {
                            let s = ui.spacing_mut();
                            s.item_spacing = Vec2::new(8.0, 6.0);
                            s.interact_size.y = 30.0;
                            s.button_padding = Vec2::new(12.0, 6.0);
                            s.slider_width = 160.0_f32.min((content_w - 60.0).max(100.0));
                        }
                        ui.vertical(|ui| {
                            ui.set_min_width(ui.available_width());
                            ui.set_max_width(ui.available_width());
                            ui.set_height(ui.available_height());

                                ui.horizontal(|ui| {
                                    let tab_title = match self.settings_tab {
                                        SettingsTab::General => tr(en, "Cài đặt chung", "General"),
                                        SettingsTab::Account => tr(en, "Quản lý tài khoản", "Account Management"),
                                        SettingsTab::Privacy => tr(en, "Quyền riêng tư", "Privacy"),
                                        SettingsTab::Sync => tr(en, "Đồng bộ tin nhắn", "Message Sync"),
                                        SettingsTab::DataStorage => tr(en, "Quản lý dữ liệu", "Data Management"),
                                        SettingsTab::Appearance => tr(en, "Giao diện", "Appearance"),
                                        SettingsTab::Notifications => tr(en, "Thông báo", "Notifications"),
                                        SettingsTab::Messages => tr(en, "Tin nhắn", "Messages"),
                                        SettingsTab::Utilities => tr(en, "Tiện ích", "Utilities"),
                                        SettingsTab::Update => tr(en, "Cập nhật", "Updates"),
                                    };
                                    ui.label(
                                        RichText::new(tab_title)
                                            .size(15.5)
                                            .color(pal.text_primary)
                                            .strong(),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let (cr, c_resp) = ui.allocate_exact_size(
                                            Vec2::splat(28.0),
                                            Sense::click(),
                                        );
                                        if c_resp.hovered() {
                                            ui.painter().rect_filled(
                                                cr,
                                                Rounding::same(6.0),
                                                pal.bg_hover,
                                            );
                                        }
                                        draw_lucide_icon(
                                            ui.painter(),
                                            cr.center(),
                                            lucide::X,
                                            14.0,
                                            if c_resp.hovered() {
                                                pal.text_primary
                                            } else {
                                                pal.text_secondary
                                            },
                                        );
                                        let close_lbl = tr(en, "Đóng cài đặt", "Close settings");
                                        let c_resp = c_resp
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .on_hover_text(close_lbl);
                                        let (_, close_act) = crate::gui::theme::a11y_button(
                                            ui,
                                            c_resp,
                                            close_lbl,
                                            true,
                                            pal,
                                            Rounding::same(6.0),
                                            false,
                                        );
                                        if close_act {
                                            open = false;
                                        }
                                    });
                                });

                                ui.add_space(8.0);
                                ui.separator();
                                ui.add_space(8.0);

                                let max_inner_w = (metrics.card_w + 28.0).max(180.0);
                                let inner_w = (ui.available_width() - 8.0).clamp(180.0, max_inner_w.max(180.0));
                                let card_w = (inner_w - 28.0).max(160.0);
                                egui::ScrollArea::vertical()
                                    .max_width(content_w)
                                    .max_height((win_h - 86.0).max(240.0))
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        ui.vertical(|ui| {
                                            ui.set_min_width(inner_w);
                                            ui.set_max_width(inner_w);
                                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                                            match self.settings_tab {
                                                SettingsTab::General => {
                                                    ui.label(RichText::new(tr(en, "Thanh danh sách hội thoại", "Chat sidebar list")).color(pal.text_primary).size(13.5).strong());
                                                    ui.add_space(2.0);
                                                    ui.label(RichText::new(tr(en, "Kiểm soát việc hiển thị các cuộc trò chuyện chưa có tin nhắn trong thanh chat bên trái:", "Choose whether synced contacts without message history appear in the chat sidebar:")).color(pal.text_secondary).size(12.0));
                                                    ui.add_space(6.0);
                                                    settings_card_frame(pal).show(ui, |ui| {
                                                        ui.vertical(|ui| {
                                                            ui.set_min_width(card_w);
                                                            ui.set_max_width(card_w);
                                                            ui.radio_value(&mut self.settings.show_all_contacts, true, tr(en, "Hiển thị cả liên hệ chưa từng nhắn tin", "Include contacts with no message history"));
                                                            ui.add_space(4.0);
                                                            ui.radio_value(&mut self.settings.show_all_contacts, false, tr(en, "Chỉ hiện hội thoại đã có tin nhắn hoặc khi tìm kiếm", "Only show active conversations & search matches"));
                                                        });
                                                    });
                                                    ui.add_space(14.0);

                                            ui.label(RichText::new(tr(en, "Ngôn ngữ", "Language")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.set_min_width(card_w);
                                                ui.set_max_width(card_w);
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.label(RichText::new(tr(en, "Thay đổi ngôn ngữ", "Change language")).color(pal.text_primary).size(13.2));
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        let prev_lang = self.settings.language.clone();
                                                        egui::ComboBox::from_id_salt("setting_lang_combo")
                                                            .selected_text(&self.settings.language)
                                                            .width(130.0)
                                                            .show_ui(ui, |ui| {
                                                                ui.selectable_value(&mut self.settings.language, "Tiếng Việt".into(), "Tiếng Việt");
                                                                ui.selectable_value(&mut self.settings.language, "English".into(), "English");
                                                            });
                                                        if self.settings.language != prev_lang {
                                                            self.settings.save();
                                                            self.thread_list_cache = None;
                                                            ui.ctx().request_repaint();
                                                        }
                                                    });
                                                });
                                            });
                                            ui.add_space(14.0);

                                            ui.label(RichText::new(tr(en, "Khởi động & Lưu trữ", "Startup & Storage")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.set_min_width(card_w);
                                                ui.set_max_width(card_w);
                                                let previous_close_to_tray = self.settings.close_to_tray;
                                                ui.horizontal(|ui| {
                                                    ui.label(RichText::new(tr(en, "Thu nhỏ xuống khay hệ thống khi đóng cửa sổ", "Minimize to system tray when closing window")).color(pal.text_primary).size(13.2));
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        render_toggle_switch(ui, &mut self.settings.close_to_tray, pal);
                                                    });
                                                });
                                                let close_to_tray_desc = if cfg!(target_os = "macos") {
                                                    tr(
                                                        en,
                                                        "Nhấn nút đóng (X) sẽ thu nhỏ ứng dụng xuống Dock thay vì thoát hoàn toàn (Ctrl+Q để thoát hẳn)",
                                                        "Clicking close (X) minimizes the app to the Dock instead of exiting (Ctrl+Q to quit)",
                                                    )
                                                } else if cfg!(target_os = "linux") {
                                                    tr(
                                                        en,
                                                        "Nhấn nút đóng (X) sẽ ẩn ứng dụng xuống khay hệ thống khi phiên làm việc hỗ trợ khay (X11); trên Wayland hoặc khi không có khay ứng dụng sẽ thoát (Ctrl+Q để thoát hẳn)",
                                                        "Clicking close (X) hides the app to the system tray when supported (X11); on Wayland or without a tray, the app will exit (Ctrl+Q to quit)",
                                                    )
                                                } else {
                                                    tr(
                                                        en,
                                                        "Nhấn nút đóng (X) sẽ ẩn ứng dụng xuống khay hệ thống thay vì thoát hoàn toàn (Ctrl+Q để thoát hẳn)",
                                                        "Clicking close (X) hides the app to the system tray instead of exiting (Ctrl+Q to quit)",
                                                    )
                                                };
                                                ui.label(RichText::new(close_to_tray_desc).color(pal.text_secondary).size(11.5));
                                                if self.settings.close_to_tray != previous_close_to_tray {
                                                    self.settings.save();
                                                }
                                                ui.add_space(8.0);
                                                let previous_auto_start = self.settings.auto_start_hidden;
                                                ui.horizontal(|ui| {
                                                    ui.label(RichText::new(tr(en, "Tự động chạy ngầm khi khởi động máy", "Run silently on system startup")).color(pal.text_primary).size(13.2));
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        render_toggle_switch(ui, &mut self.settings.auto_start_hidden, pal);
                                                    });
                                                });
                                                let auto_start_desc = if cfg!(target_os = "macos") {
                                                    tr(
                                                        en,
                                                        "Tự động khởi chạy ctdozlite ở chế độ ẩn khi đăng nhập macOS mà không mở cửa sổ",
                                                        "Automatically start ctdozlite hidden at macOS login without opening any window",
                                                    )
                                                } else if cfg!(target_os = "linux") {
                                                    tr(
                                                        en,
                                                        "Tự động khởi chạy ctdozlite ẩn trong khay hệ thống khi đăng nhập mà không mở cửa sổ",
                                                        "Automatically start ctdozlite hidden in the system tray at login without opening any window",
                                                    )
                                                } else {
                                                    tr(
                                                        en,
                                                        "Tự động khởi chạy ctdozlite ẩn trong khay hệ thống khi đăng nhập Windows mà không mở cửa sổ",
                                                        "Automatically start ctdozlite hidden in the system tray at Windows login without opening any window",
                                                    )
                                                };
                                                ui.label(RichText::new(auto_start_desc).color(pal.text_secondary).size(11.5));
                                                if self.settings.auto_start_hidden != previous_auto_start {
                                                    let enabled = self.settings.auto_start_hidden;
                                                    match crate::autostart::set_enabled(enabled) {
                                                        Ok(()) => {
                                                            self.settings.save();
                                                            self.show_toast(if enabled {
                                                                tr(
                                                                    en,
                                                                    "Đã bật tự động chạy ngầm khi khởi động máy.",
                                                                    "Enabled silent background startup at login.",
                                                                )
                                                            } else {
                                                                tr(
                                                                    en,
                                                                    "Đã tắt tự động chạy khi khởi động máy.",
                                                                    "Disabled startup at login.",
                                                                )
                                                            });
                                                        }
                                                        Err(err) => {
                                                            self.settings.auto_start_hidden = previous_auto_start;
                                                            crate::logger::log_error("gui::autostart", &err.to_string());
                                                            self.show_toast(if en {
                                                                format!("Could not update startup setting: {err}")
                                                            } else {
                                                                format!("Không thể cập nhật cài đặt khởi động cùng máy: {err}")
                                                            });
                                                        }
                                                    }
                                                }
                                                ui.add_space(8.0);
                                                ui.horizontal(|ui| {
                                                    ui.label(RichText::new(tr(en, "Ghi nhớ tài khoản đăng nhập lần trước", "Remember last signed-in account")).color(pal.text_primary).size(13.2));
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        if render_toggle_switch(ui, &mut self.settings.remember_login, pal).changed() {
                                                            crate::session::set_remember_login(self.settings.remember_login);
                                                            self.settings.save();
                                                        }
                                                    });
                                                });
                                                ui.add_space(10.0);
                                                ui.separator();
                                                ui.add_space(6.0);
                                                ui.label(RichText::new(tr(en, "Thư mục lưu file:", "Download folder:")).color(pal.text_secondary).size(12.2));
                                                ui.add_space(4.0);
                                                ui.horizontal(|ui| {
                                                    ui.label(
                                                        RichText::new(truncate_chars(&self.settings.download_dir, 36))
                                                            .size(12.0)
                                                            .color(pal.text_muted),
                                                    );
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        if settings_btn_secondary(ui, tr(en, "Thay đổi", "Change"), pal).clicked() {
                                                            pick_dl_dir = true;
                                                        }
                                                        if settings_btn_secondary(ui, tr(en, "Mở thư mục", "Open folder"), pal).clicked() {
                                                            open_dl_dir = true;
                                                        }
                                                    });
                                                });
                                                ui.add_space(8.0);
                                                ui.horizontal(|ui| {
                                                    ui.label(RichText::new(tr(en, "Dịch tin nhắn sang ngôn ngữ:", "Translate messages to language:")).color(pal.text_primary).size(13.2));
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        let resp = ui.add_sized(
                                                            [60.0, 30.0],
                                                            egui::TextEdit::singleline(&mut self.settings.translate_target)
                                                                .vertical_align(Align::Center)
                                                                .hint_text("vi"),
                                                        );
                                                        if resp.lost_focus() {
                                                            let norm = self.settings.translate_target.trim().to_ascii_lowercase();
                                                            self.settings.translate_target =
                                                                if norm.is_empty() { "vi".into() } else { norm };
                                                            self.settings.save();
                                                        } else if resp.changed() {
                                                            self.settings.save();
                                                        }
                                                    });
                                                });
                                            });
                                            ui.add_space(14.0);

                                            ui.label(RichText::new(tr(en, "Âm thanh & Video cuộc gọi", "Call Audio & Video")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.set_min_width(card_w);
                                                ui.set_max_width(card_w);
                                                let (mics, cams, devices_scanning) = crate::media::list_media_devices_nonblocking(false);
                                                if devices_scanning {
                                                    ctx.request_repaint_after(Duration::from_millis(120));
                                                }
                                                ui.horizontal(|ui| {
                                                    ui.label(RichText::new(format!("{} Microphone:", lucide::MIC)).color(pal.text_primary).size(13.0));
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        let cur_mic_lbl = if self.settings.selected_mic_device.is_empty() {
                                                            tr(en, "Mặc định hệ thống", "System default")
                                                        } else {
                                                            &self.settings.selected_mic_device
                                                        };
                                                        egui::ComboBox::from_id_salt("setting_mic_device_combo")
                                                            .selected_text(truncate_chars(cur_mic_lbl, 30))
                                                            .width(230.0)
                                                            .show_ui(ui, |ui| {
                                                                if ui.selectable_label(self.settings.selected_mic_device.is_empty(), tr(en, "Mặc định hệ thống", "System default")).clicked() {
                                                                    self.settings.selected_mic_device.clear();
                                                                    crate::media::set_selected_mic_device("");
                                                                    self.settings.save();
                                                                }
                                                                for m in &mics {
                                                                    if ui.selectable_label(self.settings.selected_mic_device == *m, m).clicked() {
                                                                        self.settings.selected_mic_device = m.clone();
                                                                        crate::media::set_selected_mic_device(m);
                                                                        self.settings.save();
                                                                    }
                                                                }
                                                            });
                                                    });
                                                });
                                                ui.add_space(8.0);
                                                ui.horizontal(|ui| {
                                                    ui.label(RichText::new(format!("{} Camera:", lucide::VIDEO)).color(pal.text_primary).size(13.0));
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        let cur_cam_lbl = if self.settings.selected_camera_device.is_empty() {
                                                            cams.first().map(String::as_str).unwrap_or(tr(en, "Mặc định hệ thống", "System default"))
                                                        } else {
                                                            &self.settings.selected_camera_device
                                                        };
                                                        egui::ComboBox::from_id_salt("setting_cam_device_combo")
                                                            .selected_text(truncate_chars(cur_cam_lbl, 30))
                                                            .width(230.0)
                                                            .show_ui(ui, |ui| {
                                                                if ui.selectable_label(self.settings.selected_camera_device.is_empty(), tr(en, "Tự động (Camera đầu tiên)", "Auto (first camera)")).clicked() {
                                                                    self.settings.selected_camera_device.clear();
                                                                    crate::media::set_selected_camera_device("");
                                                                    self.settings.save();
                                                                }
                                                                for c in &cams {
                                                                    if ui.selectable_label(self.settings.selected_camera_device == *c, c).clicked() {
                                                                        self.settings.selected_camera_device = c.clone();
                                                                        crate::media::set_selected_camera_device(c);
                                                                        self.settings.save();
                                                                    }
                                                                }
                                                            });
                                                    });
                                                });
                                                ui.add_space(8.0);
                                                ui.horizontal(|ui| {
                                                    ui.label(RichText::new(tr(en, "Âm lượng Micro:", "Microphone volume:")).color(pal.text_primary).size(12.8));
                                                    let mut gain_val = self.settings.mic_gain_percent;
                                                    if ui.add(egui::Slider::new(&mut gain_val, 0..=200).suffix("%")).changed() {
                                                        self.settings.mic_gain_percent = gain_val;
                                                        crate::media::set_mic_gain_percent(gain_val);
                                                        self.settings.save();
                                                    }
                                                });
                                                ui.add_space(4.0);
                                                ui.horizontal(|ui| {
                                                    ui.label(RichText::new(tr(en, "Kiểm tra tín hiệu Micro:", "Microphone input level:")).color(pal.text_secondary).size(12.0));
                                                    let lvl = (crate::media::mic_level_permille() as f32 / 1000.0).clamp(0.0, 1.0);
                                                    let (m_rect, _) = ui.allocate_exact_size(Vec2::new(180.0, 8.0), Sense::hover());
                                                    ui.painter().rect_filled(m_rect, Rounding::same(4.0), pal.bg_input_track);
                                                    if lvl > 0.005 {
                                                        let fill_w = (m_rect.width() * lvl).max(4.0);
                                                        let fill_col = if lvl > 0.85 {
                                                            pal.danger
                                                        } else if lvl > 0.6 {
                                                            pal.warning
                                                        } else {
                                                            pal.accent_online
                                                        };
                                                        ui.painter().rect_filled(
                                                            Rect::from_min_size(m_rect.min, Vec2::new(fill_w, m_rect.height())),
                                                            Rounding::same(4.0),
                                                            fill_col,
                                                        );
                                                    }
                                                });
                                                ui.add_space(6.0);
                                                ui.horizontal(|ui| {
                                                    if settings_btn_secondary(
                                                        ui,
                                                        format!(
                                                            "{} {}",
                                                            lucide::MESSAGE_SQUARE,
                                                            tr(en, "Mẫu tin nhắn từ chối cuộc gọi →", "Call decline templates →")
                                                        ),
                                                        pal,
                                                    )
                                                    .clicked()
                                                    {
                                                        self.settings_tab = SettingsTab::Messages;
                                                    }
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        let scan_label = if devices_scanning {
                                                            format!("{} {}", lucide::REFRESH, tr(en, "Đang quét…", "Scanning…"))
                                                        } else {
                                                            format!("{} {}", lucide::REFRESH, tr(en, "Quét lại thiết bị", "Rescan devices"))
                                                        };
                                                        if settings_btn_secondary(ui, scan_label, pal).clicked() {
                                                            let _ = crate::media::list_media_devices_nonblocking(true);
                                                            ctx.request_repaint_after(Duration::from_millis(120));
                                                        }
                                                    });
                                                });
                                            });
                                            ui.add_space(14.0);

                                            ui.label(RichText::new(format!("{} {}", lucide::GLOBE, tr(en, "Cấu hình Proxy & Đa phiên làm việc", "Proxy & Multi-Instance"))).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.vertical(|ui| {
                                                    ui.set_min_width(card_w);
                                                    ui.set_max_width(card_w);
                                                    ui.label(
                                                        RichText::new(tr(
                                                            en,
                                                            "Định tuyến kết nối qua máy chủ Proxy và hỗ trợ mở nhiều cửa sổ Zalo với hồ sơ dữ liệu độc lập.",
                                                            "Route connections through a proxy server and launch multiple Zalo windows with isolated data profiles.",
                                                        ))
                                                        .color(pal.text_secondary)
                                                        .size(12.0),
                                                    );
                                                    ui.add_space(8.0);
                                                    ui.label(RichText::new(tr(en, "Địa chỉ Proxy:", "Proxy address:")).color(pal.text_primary).size(12.6));
                                                    ui.add_space(4.0);
                                                    ui.horizontal(|ui| {
                                                        ui.add_sized(
                                                            [(card_w - 178.0).max(140.0), 30.0],
                                                            egui::TextEdit::singleline(&mut self.settings.proxy_url)
                                                                .vertical_align(Align::Center)
                                                                .hint_text(tr(en, "http://user:pass@ip:port hoặc socks5://127.0.0.1:1080", "http://user:pass@ip:port or socks5://127.0.0.1:1080")),
                                                        );
                                                        if settings_btn_primary(ui, tr(en, "Áp dụng Proxy", "Apply Proxy"), pal).clicked() {
                                                            apply_proxy_now = true;
                                                        }
                                                        if settings_btn_secondary(ui, tr(en, "Tắt", "Off"), pal).clicked() {
                                                            clear_proxy_now = true;
                                                        }
                                                    });
                                                    ui.add_space(10.0);
                                                    ui.separator();
                                                    ui.add_space(6.0);
                                                    ui.label(RichText::new(tr(en, "Mở thêm cửa sổ Zalo độc lập:", "Launch another isolated Zalo window:")).color(pal.text_primary).size(12.6));
                                                    ui.add_space(4.0);
                                                    ui.horizontal(|ui| {
                                                        ui.label(RichText::new(tr(en, "Tên hồ sơ:", "Profile name:")).color(pal.text_secondary).size(12.2));
                                                        ui.add_sized(
                                                            [130.0, 30.0],
                                                            egui::TextEdit::singleline(&mut self.settings.multi_profile_name)
                                                                .vertical_align(Align::Center)
                                                                .hint_text("acc2, work, shop1…"),
                                                        );
                                                        if settings_btn_primary(
                                                            ui,
                                                            format!("{} {}", lucide::PLUS, tr(en, "Mở thêm cửa sổ Zalo mới", "Open new Zalo window")),
                                                            pal,
                                                        )
                                                        .clicked()
                                                        {
                                                            spawn_multi_zalo = true;
                                                        }
                                                    });
                                                });
                                            });
                                        }
                                        SettingsTab::Account => {
                                            ui.label(RichText::new(tr(en, "Tài khoản đang đăng nhập", "Signed-in account")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.set_min_width(card_w);
                                                ui.set_max_width(card_w);
                                                ui.horizontal(|ui| {
                                                    let (av_r, _) = ui.allocate_exact_size(Vec2::splat(46.0), Sense::hover());
                                                    let user_disp = if self.user_name.is_empty() {
                                                        tr(en, "Người dùng Zalo", "Zalo User")
                                                    } else {
                                                        &self.user_name
                                                    };
                                                    paint_user_avatar(
                                                        ui.painter(),
                                                        av_r.center(),
                                                        23.0,
                                                        user_disp,
                                                        false,
                                                        self.user_avatar.as_deref(),
                                                        &self.sticker_textures,
                                                        &mut self.loading_stickers,
                                                    );
                                                    ui.add_space(10.0);
                                                    ui.vertical(|ui| {
                                                        ui.label(RichText::new(user_disp).size(15.0).color(pal.text_primary).strong());
                                                        ui.horizontal(|ui| {
                                                            let (dr, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                                                            ui.painter().circle_filled(dr.center(), 3.5, pal.accent_online);
                                                            ui.label(RichText::new(tr(en, "Đang hoạt động", "Active now")).size(11.5).color(pal.accent_online));
                                                            if !self.user_uin.is_empty() {
                                                                ui.label(RichText::new(format!("· UIN: {}", self.user_uin)).size(11.0).color(pal.text_muted));
                                                            }
                                                        });
                                                    });
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        if settings_btn_danger(ui, tr(en, "Đăng xuất", "Log out"), pal).clicked() {
                                                            do_logout = true;
                                                        }
                                                    });
                                                });
                                            });

                                            ui.add_space(14.0);
                                            ui.horizontal(|ui| {
                                                ui.label(RichText::new(tr(en, "Danh sách tài khoản đã lưu", "Saved accounts")).color(pal.text_primary).size(13.5).strong());
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    if settings_btn_accent(
                                                        ui,
                                                        format!("{} {}", lucide::PLUS, tr(en, "Thêm tài khoản", "Add account")),
                                                        pal,
                                                    )
                                                    .clicked()
                                                    {
                                                        add_new_account = true;
                                                    }
                                                });
                                            });
                                            ui.add_space(2.0);
                                            ui.label(
                                                RichText::new(tr(en, "Chuyển đổi nhanh giữa các tài khoản Zalo đã lưu trên thiết bị.", "Switch quickly between Zalo accounts saved on this device."))
                                                    .size(11.8)
                                                    .color(pal.text_secondary),
                                            );
                                            ui.add_space(10.0);

                                            let saved = self.account_menu_accounts.clone();
                                            let mut delete_target: Option<String> = None;

                                            for acc in &saved {
                                                let acc_name = if en && acc.display_name == "Tài khoản Zalo" {
                                                    "Zalo Account"
                                                } else {
                                                    acc.display_name.as_str()
                                                };
                                                egui::Frame::none()
                                                    .fill(if acc.is_current { pal.bg_selected } else { pal.bg_elevated })
                                                    .stroke(Stroke::new(1.0_f32, if acc.is_current { pal.primary } else { pal.border }))
                                                    .rounding(Rounding::same(10.0))
                                                    .inner_margin(Margin::symmetric(14.0, 12.0))
                                                    .show(ui, |ui| {
                                                        ui.set_min_width(card_w);
                                                        ui.set_max_width(card_w);
                                                        ui.horizontal(|ui| {
                                                            let (av_r, _) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
                                                            paint_user_avatar(
                                                                ui.painter(),
                                                                av_r.center(),
                                                                17.0,
                                                                acc_name,
                                                                false,
                                                                acc.avatar.as_deref(),
                                                                &self.sticker_textures,
                                                                &mut self.loading_stickers,
                                                            );
                                                            ui.add_space(8.0);
                                                            ui.vertical(|ui| {
                                                                ui.label(RichText::new(acc_name).size(13.2).color(pal.text_primary).strong());
                                                                ui.label(RichText::new(acc.subtitle()).size(10.8).color(pal.text_muted));
                                                            });
                                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                                if acc.is_current {
                                                                    ui.label(RichText::new(format!("{} {}", lucide::CHECK, tr(en, "Đang sử dụng", "In use"))).size(11.5).color(pal.accent_online).strong());
                                                                } else {
                                                                    let del_btn = egui::Button::new(
                                                                        RichText::new(lucide::X).size(12.5).color(pal.text_muted),
                                                                    )
                                                                    .fill(settings_btn_fill_secondary(pal))
                                                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                                                    .rounding(Rounding::same(7.0))
                                                                    .min_size(Vec2::new(30.0, 30.0));
                                                                    if ui.add(del_btn).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tr(en, "Xoá tài khoản này khỏi danh sách lưu", "Remove this account from saved list")).clicked() {
                                                                        delete_target = Some(acc.uin.clone());
                                                                    }
                                                                    if settings_btn_accent(
                                                                        ui,
                                                                        format!("{} {}", lucide::REFRESH, tr(en, "Chuyển sang", "Switch")),
                                                                        pal,
                                                                    )
                                                                    .clicked()
                                                                    {
                                                                        switch_to_uin = Some(acc.uin.clone());
                                                                    }
                                                                }
                                                            });
                                                        });
                                                    });
                                                ui.add_space(6.0);
                                            }

                                            if let Some(target) = delete_target {
                                                if let Some(acc) = self
                                                    .account_menu_accounts
                                                    .iter()
                                                    .find(|a| a.uin == target)
                                                    .cloned()
                                                {
                                                    self.request_delete_saved_account(&acc);
                                                } else {
                                                    let profile = crate::account_manager::AccountProfile {
                                                        uin: target.clone(),
                                                        display_name: target.clone(),
                                                        phone: String::new(),
                                                        avatar: None,
                                                        last_active_ts: 0,
                                                        is_current: target == self.user_uin,
                                                    };
                                                    self.request_delete_saved_account(&profile);
                                                }
                                            }

                                            ui.add_space(14.0);
                                            ui.separator();
                                            ui.add_space(10.0);
                                            ui.label(RichText::new(tr(en, "Mở nhiều cửa sổ Zalo độc lập (Multi-Instance)", "Multiple Zalo windows (Multi-Instance)")).color(pal.text_primary).size(13.0).strong());
                                            ui.add_space(2.0);
                                            ui.label(RichText::new(tr(en, "Khởi chạy thêm một cửa sổ Zalo riêng biệt với hồ sơ dữ liệu độc lập.", "Launch another standalone Zalo window with its own separate data profile.")).color(pal.text_secondary).size(11.8));
                                            ui.add_space(6.0);
                                            ui.horizontal(|ui| {
                                                ui.label(RichText::new(tr(en, "Tên hồ sơ:", "Profile name:")).color(pal.text_secondary).size(12.0));
                                                ui.add_sized(
                                                    [130.0, 30.0],
                                                    egui::TextEdit::singleline(&mut self.settings.multi_profile_name)
                                                        .vertical_align(Align::Center)
                                                        .hint_text("acc2, work, shop…"),
                                                );
                                                if settings_btn_primary(
                                                    ui,
                                                    format!("{} {}", lucide::PLUS, tr(en, "Mở cửa sổ Zalo mới", "Open new Zalo window")),
                                                    pal,
                                                )
                                                .clicked()
                                                {
                                                    spawn_multi_zalo = true;
                                                }
                                            });
                                        }
                                        SettingsTab::Privacy => {
                                            lock_now_requested |= self.render_privacy_app_lock_section(ui, ctx, pal);
                                            ui.add_space(14.0);
                                            ui.label(RichText::new(tr(en, "Hiển thị trên ứng dụng này", "Local display preferences")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.set_min_width(card_w);
                                                ui.set_max_width(card_w);
                                                ui.horizontal_wrapped(|ui| {
                                                    let online_text_w = (card_w - 64.0).max(140.0);
                                                    ui.vertical(|ui| {
                                                        ui.set_max_width(online_text_w);
                                                        ui.label(RichText::new(tr(en, "Hiển thị chấm trạng thái trực tuyến", "Show online indicator dot in app")).color(pal.text_primary).size(13.2));
                                                        ui.label(RichText::new(tr(en, "Chỉ ẩn/hiện chấm xanh trên ảnh đại diện của bạn trong ứng dụng máy tính (không thay đổi cài đặt tài khoản trên máy chủ).", "Only toggles your green status dot locally inside this desktop UI; server privacy settings remain managed in Zalo mobile.")).color(pal.text_secondary).size(11.3));
                                                    });
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        if render_toggle_switch(ui, &mut self.settings.show_online_status, pal).changed() {
                                                            self.settings.save();
                                                        }
                                                    });
                                                });
                                            });
                                            ui.add_space(14.0);
                                            ui.label(RichText::new(tr(en, "Quyền riêng tư nâng cao (Ctrl+Shift+P)", "Advanced privacy (Ctrl+Shift+P)")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.set_min_width(card_w);
                                                ui.set_max_width(card_w);
                                                let mut priv_changed = false;
                                                let toggle_text_w = (card_w - 64.0).max(140.0);
                                                ui.horizontal(|ui| {
                                                    ui.vertical(|ui| {
                                                        ui.set_max_width(toggle_text_w);
                                                        ui.label(RichText::new(tr(en, "Không gửi trạng thái \"Đang soạn tin\"", "Hide \"Typing…\" indicator")).color(pal.text_primary).size(13.2).strong());
                                                        ui.label(RichText::new(tr(en, "Người khác sẽ không thấy khi bạn đang gõ phím (bạn vẫn thấy khi người khác soạn tin).", "Others won't see when you're typing (you can still see when others type).")).color(pal.text_secondary).size(11.5));
                                                    });
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        if render_toggle_switch(ui, &mut self.settings.block_typing, pal).changed() {
                                                            priv_changed = true;
                                                        }
                                                    });
                                                });
                                                ui.add_space(6.0);
                                                ui.separator();
                                                ui.add_space(6.0);
                                                ui.horizontal(|ui| {
                                                    ui.vertical(|ui| {
                                                        ui.set_max_width(toggle_text_w);
                                                        ui.label(RichText::new(tr(en, "Không gửi trạng thái \"Đã nhận\"", "Block \"Delivered\" receipts")).color(pal.text_primary).size(13.2).strong());
                                                        ui.label(RichText::new(tr(en, "Không gửi xác nhận đã nhận tin nhắn về máy chủ.", "Do not send message delivery receipts to the server.")).color(pal.text_secondary).size(11.5));
                                                    });
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        if render_toggle_switch(ui, &mut self.settings.block_delivered, pal).changed() {
                                                            priv_changed = true;
                                                        }
                                                    });
                                                });
                                                ui.add_space(6.0);
                                                ui.separator();
                                                ui.add_space(6.0);
                                                ui.horizontal(|ui| {
                                                    ui.vertical(|ui| {
                                                        ui.set_max_width(toggle_text_w);
                                                        ui.label(RichText::new(tr(en, "Không gửi trạng thái \"Đã xem\"", "Block \"Seen\" receipts")).color(pal.text_primary).size(13.2).strong());
                                                        ui.label(RichText::new(tr(en, "Xem tin nhắn mà không gửi thông báo đã xem cho người gửi.", "Read messages without sending seen receipts to the sender.")).color(pal.text_secondary).size(11.5));
                                                    });
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        if render_toggle_switch(ui, &mut self.settings.block_seen, pal).changed() {
                                                            priv_changed = true;
                                                        }
                                                    });
                                                });
                                                if priv_changed {
                                                    self.settings.show_seen_status = !self.settings.block_seen;
                                                    crate::session::set_privacy_blocker(
                                                        self.settings.block_typing,
                                                        self.settings.block_delivered,
                                                        self.settings.block_seen,
                                                    );
                                                    self.settings.save();
                                                }
                                            });
                                            ui.add_space(14.0);

                                            ui.label(RichText::new(tr(en, "Tin nhắn và cuộc gọi", "Messages & calls")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.set_min_width(card_w);
                                                ui.set_max_width(card_w);
                                                ui.horizontal(|ui| {
                                                    ui.label(RichText::new(tr(en, "Hiện trạng thái \"Đã xem\"", "Show \"Seen\" status")).color(pal.text_primary).size(13.2));
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        if render_toggle_switch(ui, &mut self.settings.show_seen_status, pal).changed() {
                                                            self.settings.block_seen = !self.settings.show_seen_status;
                                                            crate::session::set_privacy_blocker(
                                                                self.settings.block_typing,
                                                                self.settings.block_delivered,
                                                                self.settings.block_seen,
                                                            );
                                                            self.settings.save();
                                                        }
                                                    });
                                                });
                                            });
                                        }
                                        SettingsTab::Sync => {
                                            ui.label(RichText::new(tr(en, "Đồng bộ tin nhắn từ điện thoại", "Sync messages from phone")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.vertical(|ui| {
                                                    ui.set_min_width(card_w);
                                                    ui.set_max_width(card_w);
                                                    ui.label(
                                                        RichText::new(tr(
                                                            en,
                                                            "Gửi yêu cầu đến ứng dụng Zalo trên điện thoại để cập nhật tin nhắn cá nhân và nhóm gần đây về máy tính.",
                                                            "Send a request to Zalo on your phone to sync recent direct and group messages to this computer.",
                                                        ))
                                                        .color(pal.text_primary)
                                                        .size(13.0),
                                                    );
                                                    ui.add_space(4.0);
                                                    ui.label(
                                                        RichText::new(tr(
                                                            en,
                                                            "Lưu ý: Điện thoại cần kết nối mạng và mở ứng dụng Zalo để xác nhận yêu cầu đồng bộ.",
                                                            "Note: Your phone must be online with the Zalo app open to confirm the sync request.",
                                                        ))
                                                        .color(pal.text_secondary)
                                                        .size(12.2),
                                                    );
                                                    ui.add_space(10.0);
                                                    if crate::history_sync::PHONE_SYNC_RUNNING
                                                        .load(std::sync::atomic::Ordering::Relaxed)
                                                        && crate::history_sync::PHONE_SYNC_PROMPT_ACTIVE
                                                            .load(std::sync::atomic::Ordering::Relaxed)
                                                    {
                                                        let safe_prog = if self.phone_sync_progress.is_finite() {
                                                            self.phone_sync_progress.clamp(0.05, 1.0)
                                                        } else {
                                                            0.05
                                                        };
                                                        let pct = (safe_prog * 100.0).round() as u32;
                                                        ui.add(
                                                            egui::ProgressBar::new(safe_prog)
                                                                .text(format!("{pct}%"))
                                                                .animate(true),
                                                        );
                                                        ui.add_space(6.0);
                                                        ui.label(
                                                            RichText::new(&self.phone_sync_status)
                                                                .color(pal.text_primary)
                                                                .size(12.5),
                                                        );
                                                        ui.add_space(6.0);
                                                        if settings_btn_danger(ui, tr(en, "Dừng đồng bộ điện thoại", "Stop phone sync"), pal).clicked() {
                                                            crate::history_sync::PHONE_SYNC_CANCEL.store(
                                                                true,
                                                                std::sync::atomic::Ordering::Relaxed,
                                                            );
                                                        }
                                                    } else {
                                                        if settings_btn_primary(
                                                            ui,
                                                            format!("{} {}", lucide::REFRESH, tr(en, "Bắt đầu đồng bộ", "Start sync")),
                                                            pal,
                                                        )
                                                        .clicked()
                                                        {
                                                            trigger_phone_sync = true;
                                                        }
                                                        if !self.phone_sync_status.is_empty() {
                                                            ui.add_space(6.0);
                                                            ui.label(
                                                                RichText::new(&self.phone_sync_status)
                                                                    .color(pal.text_secondary)
                                                                    .size(12.0),
                                                            );
                                                        }
                                                    }
                                                });
                                            });
                                            ui.add_space(14.0);
                                            ui.label(RichText::new(tr(en, "Đồng bộ lịch sử Nhóm & Cloud của tôi", "Sync Group & My Cloud history")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.vertical(|ui| {
                                                    ui.set_min_width(card_w);
                                                    ui.set_max_width(card_w);
                                                    ui.label(RichText::new(tr(en, "Tải lịch sử tin nhắn nhóm và Cloud của tôi từ máy chủ Zalo (tối đa 1.000 tin nhắn mỗi cuộc trò chuyện).", "Download group and My Cloud message history from Zalo servers (up to 1,000 messages per conversation).")).color(pal.text_primary).size(13.0));
                                                    ui.add_space(6.0);
                                                    let total_msgs: usize = self.threads.iter().map(|t| t.messages.len()).sum();
                                                    let stored_summary = if en {
                                                        format!("Saved {} conversations ({} messages) locally.", self.threads.len(), total_msgs)
                                                    } else {
                                                        format!("Đã lưu {} cuộc trò chuyện ({} tin nhắn) trên máy.", self.threads.len(), total_msgs)
                                                    };
                                                    ui.label(RichText::new(stored_summary).color(pal.text_secondary).size(12.2));
                                                    ui.add_space(10.0);
                                                    if crate::history_sync::RUNNING.load(std::sync::atomic::Ordering::Relaxed) {
                                                        ui.label(RichText::new(&self.status_msg).color(pal.primary_hover).size(12.5));
                                                        ui.add_space(4.0);
                                                        if settings_btn_danger(ui, tr(en, "Dừng", "Stop"), pal).clicked() {
                                                            crate::history_sync::CANCEL.store(true, std::sync::atomic::Ordering::Relaxed);
                                                        }
                                                    } else if settings_btn_primary(
                                                        ui,
                                                        format!("{} {}", lucide::REFRESH, tr(en, "Đồng bộ Nhóm & Cloud", "Sync Groups & Cloud")),
                                                        pal,
                                                    )
                                                    .clicked()
                                                    {
                                                        trigger_sync = true;
                                                    }
                                                });
                                            });
                                            ui.add_space(14.0);
                                            ui.label(RichText::new(tr(en, "Di chuyển từ ứng dụng Zalo PC", "Migrate from Zalo PC")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.vertical(|ui| {
                                                    ui.set_min_width(card_w);
                                                    ui.set_max_width(card_w);
                                                    let det = self.zalo_pc_detection.get_or_insert_with(|| {
                                                        crate::store::detect_zalo_pc_installation(&self.user_uin)
                                                    });
                                                    let summary = if det.data_dir.is_some() || det.app_installed {
                                                        let uin_note = if det.active_uin_present {
                                                            tr(en, "khớp tài khoản hiện tại", "matches current account").to_string()
                                                        } else if !det.account_uins.is_empty() {
                                                            if en {
                                                                format!("found UIN: {}", det.account_uins.join(", "))
                                                            } else {
                                                                format!("tìm thấy UIN: {}", det.account_uins.join(", "))
                                                            }
                                                        } else {
                                                            tr(en, "chưa thấy thư mục tài khoản", "no account folder found").to_string()
                                                        };
                                                        let file_lbl = if det.received_files_count >= 1000 {
                                                            tr(en, "1.000+", "1,000+").to_string()
                                                        } else {
                                                            det.received_files_count.to_string()
                                                        };
                                                        let wasm_note = if det.wasm_cached {
                                                            tr(en, "đã sẵn sàng", "ready")
                                                        } else if det.app_installed {
                                                            tr(en, "có trong Zalo PC", "available in Zalo PC")
                                                        } else {
                                                            tr(en, "chưa phát hiện", "not detected")
                                                        };
                                                        if en {
                                                            format!(
                                                                "Detected Zalo PC on this device ({uin_note}, {} message DBs, {} files in Zalo Received Files, WASM decoder: {wasm_note}).",
                                                                det.message_db_count, file_lbl
                                                            )
                                                        } else {
                                                            format!(
                                                                "Phát hiện Zalo PC trên máy ({uin_note}, {} DB tin nhắn, {} tệp trong Zalo Received Files, bộ giải mã WASM: {wasm_note}).",
                                                                det.message_db_count, file_lbl
                                                            )
                                                        }
                                                    } else {
                                                        tr(
                                                            en,
                                                            "Không tìm thấy dữ liệu Zalo PC mặc định trên máy này. Bạn vẫn có thể chọn thủ công file hoặc thư mục ở mục bên dưới.",
                                                            "Default Zalo PC data was not found on this device. You can still manually choose a backup file or folder below.",
                                                        )
                                                        .to_string()
                                                    };
                                                    ui.label(RichText::new(summary).color(pal.text_secondary).size(12.2));
                                                    ui.add_space(8.0);
                                                    ui.horizontal(|ui| {
                                                        super::super::theme::render_toggle_switch(ui, &mut self.zalo_pc_copy_files, pal);
                                                        ui.label(
                                                            RichText::new(tr(
                                                                en,
                                                                "Sao chép tệp trong Zalo Received Files vào kho lưu trữ của ứng dụng",
                                                                "Copy files from Zalo Received Files into app storage",
                                                            ))
                                                            .color(pal.text_primary)
                                                            .size(12.5),
                                                        );
                                                    });
                                                    ui.add_space(10.0);
                                                    let can_start = !self.zalo_pc_migrating
                                                        && (det.data_dir.is_some()
                                                            || det.received_files_dir.is_some()
                                                            || det.app_installed);
                                                    ui.add_enabled_ui(can_start, |ui| {
                                                        let btn_text = if self.zalo_pc_migrating {
                                                            format!("{} {}", lucide::REFRESH, tr(en, "Đang di chuyển dữ liệu…", "Migrating data…"))
                                                        } else {
                                                            format!("{} {}", lucide::DOWNLOAD, tr(en, "Di chuyển dữ liệu từ Zalo PC", "Migrate data from Zalo PC"))
                                                        };
                                                        if settings_btn_primary(ui, btn_text, pal).clicked() {
                                                            trigger_zalo_pc_migrate = true;
                                                        }
                                                    });
                                                    if !self.zalo_pc_migrate_status.is_empty() {
                                                        ui.add_space(8.0);
                                                        ui.label(
                                                            RichText::new(&self.zalo_pc_migrate_status)
                                                                .color(pal.text_secondary)
                                                                .size(12.0),
                                                        );
                                                    }
                                                });
                                            });
                                            ui.add_space(14.0);
                                            ui.label(RichText::new(tr(en, "Nhập lịch sử tin nhắn", "Import message history")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.vertical(|ui| {
                                                    ui.set_min_width(card_w);
                                                    ui.set_max_width(card_w);
                                                    ui.label(RichText::new(tr(en, "Nhập dữ liệu tin nhắn từ file sao lưu (.db, .sqlite, .json) hoặc thư mục dữ liệu Zalo mà không làm mất tin nhắn hiện có.", "Import message history from a backup file (.db, .sqlite, .json) or a Zalo data folder without losing existing messages.")).color(pal.text_secondary).size(12.2));
                                                    ui.add_space(10.0);
                                                    ui.horizontal_wrapped(|ui| {
                                                        if settings_btn_secondary(ui, tr(en, "Chọn file sao lưu để nhập…", "Choose backup file to import…"), pal).clicked() {
                                                            pick_migrate_file = true;
                                                        }
                                                        if settings_btn_secondary(ui, tr(en, "Chọn thư mục dữ liệu Zalo để nhập…", "Choose Zalo data folder to import…"), pal).clicked() {
                                                            pick_migrate_dir = true;
                                                        }
                                                    });
                                                });
                                            });
                                        }
                                        SettingsTab::DataStorage => {
                                            if crate::storage_manager::latest_snapshot().is_none()
                                                && !crate::storage_manager::is_scanning()
                                            {
                                                crate::storage_manager::trigger_scan();
                                            }
                                            let scanning = crate::storage_manager::is_scanning();
                                            if scanning {
                                                ctx.request_repaint_after(Duration::from_millis(120));
                                            }
                                            let snap = crate::storage_manager::latest_snapshot()
                                                .unwrap_or_default();
                                            let active_uin = if !self.user_uin.is_empty() {
                                                self.user_uin.clone()
                                            } else {
                                                crate::account_manager::active_uin()
                                            };

                                            let zalo_blue = Color32::from_rgb(37, 115, 255);
                                            let other_cyan = Color32::from_rgb(18, 184, 236);

                                            // Header: Dữ liệu Zalo + Big Total Size
                                            ui.label(
                                                RichText::new(tr(en, "Dữ liệu Zalo", "Zalo data"))
                                                    .color(pal.text_primary)
                                                    .size(13.5)
                                                    .strong(),
                                            );
                                            ui.add_space(2.0);
                                            ui.label(
                                                RichText::new(crate::storage_manager::format_bytes(
                                                    snap.zalo_total_bytes,
                                                ))
                                                .color(zalo_blue)
                                                .size(26.0)
                                                .strong(),
                                            );
                                            ui.add_space(10.0);

                                            let full_root = if snap.storage_root.as_os_str().is_empty() {
                                                crate::storage_manager::storage_root()
                                            } else {
                                                snap.storage_root.clone()
                                            };
                                            let drive_lbl = if snap.drive_label.is_empty() {
                                                full_root.display().to_string()
                                            } else {
                                                snap.drive_label.clone()
                                            };
                                            ui.horizontal(|ui| {
                                                ui.vertical(|ui| {
                                                    ui.label(
                                                        RichText::new(tr(en, "Vị trí lưu trữ", "Storage location"))
                                                            .color(pal.text_secondary)
                                                            .size(12.2),
                                                    );
                                                    let drive_resp = ui.label(
                                                        RichText::new(&drive_lbl)
                                                            .color(pal.text_primary)
                                                            .size(13.2)
                                                            .strong(),
                                                    );
                                                    drive_resp.on_hover_text(if en {
                                                        format!(
                                                            "Current root folder:\n{}",
                                                            full_root.display()
                                                        )
                                                    } else {
                                                        format!(
                                                            "Thư mục gốc hiện tại:\n{}",
                                                            full_root.display()
                                                        )
                                                    });
                                                });
                                                ui.with_layout(
                                                    Layout::right_to_left(Align::Center),
                                                    |ui| {
                                                        if settings_btn_secondary(ui, tr(en, "Thay đổi", "Change"), pal)
                                                            .on_hover_text(tr(en, "Đổi ổ đĩa / thư mục lưu trữ Media và Bộ nhớ đệm", "Change drive / folder for media and cache storage"))
                                                            .clicked()
                                                        {
                                                            pick_storage_root = true;
                                                        }
                                                    },
                                                );
                                            });
                                            ui.add_space(6.0);

                                            let bar_w = ui.available_width();
                                            let (bar_rect, _) = ui.allocate_exact_size(
                                                Vec2::new(bar_w, 12.0),
                                                Sense::hover(),
                                            );
                                            let track_col = if pal.is_dark {
                                                Color32::from_rgb(56, 62, 72)
                                            } else {
                                                Color32::from_rgb(218, 224, 232)
                                            };
                                            ui.painter().rect_filled(
                                                bar_rect,
                                                Rounding::same(4.0),
                                                track_col,
                                            );
                                            if snap.disk_total_bytes > 0 {
                                                let total_f = snap.disk_total_bytes as f32;
                                                let used_bytes = snap
                                                    .disk_total_bytes
                                                    .saturating_sub(snap.disk_free_bytes);
                                                let other_bytes =
                                                    used_bytes.saturating_sub(snap.zalo_total_bytes);

                                                let zalo_w = if snap.zalo_total_bytes > 0 {
                                                    ((snap.zalo_total_bytes as f32 / total_f) * bar_w)
                                                        .clamp(4.0_f32.min(bar_w), bar_w)
                                                } else {
                                                    0.0
                                                };
                                                let rem_w = (bar_w - zalo_w).max(0.0);
                                                let other_w = ((other_bytes as f32 / total_f) * bar_w)
                                                    .clamp(0.0, rem_w);

                                                if other_w > 0.5 {
                                                    let used_rect = Rect::from_min_size(
                                                        bar_rect.min,
                                                        Vec2::new(zalo_w + other_w, bar_rect.height()),
                                                    );
                                                    ui.painter().rect_filled(
                                                        used_rect,
                                                        Rounding::same(4.0),
                                                        other_cyan,
                                                    );
                                                }
                                                if zalo_w > 0.5 {
                                                    let z_rect = Rect::from_min_size(
                                                        bar_rect.min,
                                                        Vec2::new(zalo_w, bar_rect.height()),
                                                    );
                                                    ui.painter().rect_filled(
                                                        z_rect,
                                                        Rounding {
                                                            nw: 4.0,
                                                            sw: 4.0,
                                                            ne: if other_w <= 0.5 { 4.0 } else { 0.0 },
                                                            se: if other_w <= 0.5 { 4.0 } else { 0.0 },
                                                        },
                                                        zalo_blue,
                                                    );
                                                }
                                            }
                                            ui.add_space(4.0);

                                            // Legend: Zalo | Ứng dụng khác | XX GB trống
                                            ui.horizontal(|ui| {
                                                let (sq1, _) = ui.allocate_exact_size(
                                                    Vec2::splat(10.0),
                                                    Sense::hover(),
                                                );
                                                ui.painter().rect_filled(
                                                    sq1,
                                                    Rounding::same(2.0),
                                                    zalo_blue,
                                                );
                                                ui.label(
                                                    RichText::new("Zalo")
                                                        .color(pal.text_secondary)
                                                        .size(12.0),
                                                );
                                                ui.add_space(10.0);
                                                let (sq2, _) = ui.allocate_exact_size(
                                                    Vec2::splat(10.0),
                                                    Sense::hover(),
                                                );
                                                ui.painter().rect_filled(
                                                    sq2,
                                                    Rounding::same(2.0),
                                                    other_cyan,
                                                );
                                                ui.label(
                                                    RichText::new(tr(en, "Ứng dụng khác", "Other apps"))
                                                        .color(pal.text_secondary)
                                                        .size(12.0),
                                                );
                                                ui.with_layout(
                                                    Layout::right_to_left(Align::Center),
                                                    |ui| {
                                                        if snap.disk_total_bytes > 0 {
                                                            let free_str = crate::storage_manager::format_bytes(
                                                                snap.disk_free_bytes,
                                                            );
                                                            ui.label(
                                                                RichText::new(if en {
                                                                    format!("{free_str} free")
                                                                } else {
                                                                    format!("{free_str} trống")
                                                                })
                                                                .color(pal.text_secondary)
                                                                .size(12.0),
                                                            );
                                                        }
                                                    },
                                                );
                                            });
                                            ui.add_space(14.0);

                                            let paint_cylinder_icon = |painter: &egui::Painter,
                                                                       center: Pos2,
                                                                       col: Color32,
                                                                       with_badge: bool| {
                                                let rx = 7.5_f32;
                                                let ry = 2.6_f32;
                                                let top_y = center.y - 5.5;
                                                let bot_y = center.y + 5.5;
                                                let stroke = Stroke::new(1.4_f32, col);
                                                let pts_top: Vec<Pos2> = (0..=20)
                                                    .map(|i| {
                                                        let a = (i as f32 / 20.0)
                                                            * std::f32::consts::TAU;
                                                        Pos2::new(
                                                            center.x + rx * a.cos(),
                                                            top_y + ry * a.sin(),
                                                        )
                                                    })
                                                    .collect();
                                                painter.add(egui::Shape::line(pts_top, stroke));
                                                // Left & right walls
                                                painter.line_segment(
                                                    [
                                                        Pos2::new(center.x - rx, top_y),
                                                        Pos2::new(center.x - rx, bot_y),
                                                    ],
                                                    stroke,
                                                );
                                                painter.line_segment(
                                                    [
                                                        Pos2::new(center.x + rx, top_y),
                                                        Pos2::new(center.x + rx, bot_y),
                                                    ],
                                                    stroke,
                                                );
                                                // Mid & bottom front arcs
                                                for y in [center.y, bot_y] {
                                                    let arc: Vec<Pos2> = (0..=12)
                                                        .map(|i| {
                                                            let a = (i as f32 / 12.0)
                                                                * std::f32::consts::PI;
                                                            Pos2::new(
                                                                center.x + rx * a.cos(),
                                                                y + ry * a.sin(),
                                                            )
                                                        })
                                                        .collect();
                                                    painter.add(egui::Shape::line(arc, stroke));
                                                }
                                                if with_badge {
                                                    let bc = Pos2::new(center.x + 5.5, center.y + 5.5);
                                                    painter.circle_filled(bc, 4.2, pal.bg_elevated);
                                                    painter.circle_stroke(bc, 3.4, Stroke::new(1.3_f32, col));
                                                }
                                            };

                                            egui::Frame::none()
                                                .fill(pal.bg_elevated)
                                                .stroke(Stroke::new(1.0_f32, pal.border))
                                                .rounding(Rounding::same(10.0))
                                                .inner_margin(Margin::symmetric(14.0, 12.0))
                                                .show(ui, |ui| {
                                                    ui.set_min_width(inner_w - 28.0);
                                                    let header_resp = ui
                                                        .horizontal(|ui| {
                                                            let (ic_r, _) = ui.allocate_exact_size(
                                                                Vec2::splat(28.0),
                                                                Sense::hover(),
                                                            );
                                                            draw_lucide_icon(
                                                                ui.painter(),
                                                                ic_r.center(),
                                                                lucide::IMAGE,
                                                                17.0,
                                                                pal.text_secondary,
                                                            );
                                                            ui.add_space(4.0);
                                                            ui.vertical(|ui| {
                                                                ui.set_max_width(
                                                                    (inner_w - 170.0).max(140.0),
                                                                );
                                                                ui.label(
                                                                    RichText::new(tr(en, "Tin nhắn media", "Media messages"))
                                                                        .color(pal.text_primary)
                                                                        .size(13.5)
                                                                        .strong(),
                                                                );
                                                                ui.add_space(2.0);
                                                                ui.label(
                                                                    RichText::new(tr(en, "Dữ liệu ảnh, video, file, và tệp ghi âm của bạn được lưu trên máy này", "Your photos, videos, files, and voice recordings stored on this device"))
                                                                        .color(pal.text_secondary)
                                                                        .size(11.8),
                                                                );
                                                            });
                                                            ui.with_layout(
                                                                Layout::right_to_left(Align::Center),
                                                                |ui| {
                                                                    let chev = if self.storage_media_expanded {
                                                                        lucide::CHEVRON_DOWN
                                                                    } else {
                                                                        lucide::CHEVRON_RIGHT
                                                                    };
                                                                    let (ch_r, ch_resp) = ui
                                                                        .allocate_exact_size(
                                                                            Vec2::splat(24.0),
                                                                            Sense::click(),
                                                                        );
                                                                    draw_lucide_icon(
                                                                        ui.painter(),
                                                                        ch_r.center(),
                                                                        chev,
                                                                        15.0,
                                                                        pal.text_secondary,
                                                                    );
                                                                    if ch_resp
                                                                        .on_hover_cursor(
                                                                            CursorIcon::PointingHand,
                                                                        )
                                                                        .clicked()
                                                                    {
                                                                        self.storage_media_expanded =
                                                                            !self.storage_media_expanded;
                                                                    }
                                                                    ui.add_space(6.0);
                                                                    ui.label(
                                                                        RichText::new(
                                                                            crate::storage_manager::format_bytes(
                                                                                snap.media_total_bytes,
                                                                            ),
                                                                        )
                                                                        .color(pal.text_primary)
                                                                        .size(14.5)
                                                                        .strong(),
                                                                    );
                                                                },
                                                            );
                                                        })
                                                        .response;
                                                    if header_resp
                                                        .interact(Sense::click())
                                                        .on_hover_cursor(CursorIcon::PointingHand)
                                                        .clicked()
                                                    {
                                                        self.storage_media_expanded =
                                                            !self.storage_media_expanded;
                                                    }

                                                    if self.storage_media_expanded {
                                                        ui.add_space(8.0);
                                                        ui.separator();
                                                        ui.add_space(6.0);
                                                        let cats = [
                                                            (
                                                                crate::storage_manager::MediaCategory::Photos,
                                                                lucide::IMAGE,
                                                                snap.media_photos_bytes,
                                                            ),
                                                            (
                                                                crate::storage_manager::MediaCategory::Videos,
                                                                lucide::FILM,
                                                                snap.media_videos_bytes,
                                                            ),
                                                            (
                                                                crate::storage_manager::MediaCategory::Files,
                                                                lucide::FILE_TEXT,
                                                                snap.media_files_bytes,
                                                            ),
                                                            (
                                                                crate::storage_manager::MediaCategory::Voices,
                                                                lucide::MIC,
                                                                snap.media_voices_bytes,
                                                            ),
                                                        ];
                                                        for (cat, ic, bytes) in cats {
                                                            ui.horizontal(|ui| {
                                                                let (r, _) = ui.allocate_exact_size(
                                                                    Vec2::splat(20.0),
                                                                    Sense::hover(),
                                                                );
                                                                draw_lucide_icon(
                                                                    ui.painter(),
                                                                    r.center(),
                                                                    ic,
                                                                    13.5,
                                                                    pal.text_secondary,
                                                                );
                                                                ui.label(
                                                                    RichText::new(media_category_label(cat, en))
                                                                        .color(pal.text_primary)
                                                                        .size(12.5),
                                                                );
                                                                ui.with_layout(
                                                                    Layout::right_to_left(
                                                                        Align::Center,
                                                                    ),
                                                                    |ui| {
                                                                        let open_btn = egui::Button::new(
                                                                            RichText::new(format!(
                                                                                "{} {}",
                                                                                lucide::FOLDER_OPEN,
                                                                                tr(en, "Mở", "Open")
                                                                            ))
                                                                            .size(11.8)
                                                                            .color(pal.text_primary),
                                                                        )
                                                                        .fill(settings_btn_fill_secondary(pal))
                                                                        .stroke(Stroke::new(1.0_f32, pal.border))
                                                                        .rounding(Rounding::same(7.0))
                                                                        .min_size(Vec2::new(68.0, 26.0));
                                                                        if ui
                                                                            .add(open_btn)
                                                                            .on_hover_cursor(
                                                                                CursorIcon::PointingHand,
                                                                            )
                                                                            .clicked()
                                                                        {
                                                                            open_storage_dir = Some(
                                                                                crate::storage_manager::ensure_media_category_dir(
                                                                                    &active_uin,
                                                                                    cat,
                                                                                ),
                                                                            );
                                                                        }
                                                                        ui.add_space(8.0);
                                                                        ui.label(
                                                                            RichText::new(
                                                                                crate::storage_manager::format_bytes(
                                                                                    bytes,
                                                                                ),
                                                                            )
                                                                            .color(pal.text_secondary)
                                                                            .size(12.2)
                                                                            .strong(),
                                                                        );
                                                                    },
                                                                );
                                                            });
                                                            ui.add_space(2.0);
                                                        }
                                                    }
                                                });
                                            ui.add_space(10.0);

                                            egui::Frame::none()
                                                .fill(pal.bg_elevated)
                                                .stroke(Stroke::new(1.0_f32, pal.border))
                                                .rounding(Rounding::same(10.0))
                                                .inner_margin(Margin::symmetric(14.0, 12.0))
                                                .show(ui, |ui| {
                                                    ui.set_min_width(inner_w - 28.0);
                                                    ui.horizontal(|ui| {
                                                        let (ic_r, _) = ui.allocate_exact_size(
                                                            Vec2::splat(28.0),
                                                            Sense::hover(),
                                                        );
                                                        paint_cylinder_icon(
                                                            ui.painter(),
                                                            ic_r.center(),
                                                            pal.text_secondary,
                                                            false,
                                                        );
                                                        ui.add_space(4.0);
                                                        ui.vertical(|ui| {
                                                            ui.set_max_width(
                                                                (inner_w - 175.0).max(140.0),
                                                            );
                                                            ui.label(
                                                                RichText::new(tr(en, "Bộ nhớ đệm", "Cache"))
                                                                    .color(pal.text_primary)
                                                                    .size(13.5)
                                                                    .strong(),
                                                            );
                                                            ui.add_space(2.0);
                                                            ui.label(
                                                                RichText::new(tr(en, "Dữ liệu tạm sinh ra để tăng tốc ứng dụng, có thể dọn dẹp để giải phóng dung lượng", "Temporary data created to speed up the app; can be cleared to free disk space"))
                                                                    .color(pal.text_secondary)
                                                                    .size(11.8),
                                                            );
                                                        });
                                                        ui.with_layout(
                                                            Layout::right_to_left(Align::Center),
                                                            |ui| {
                                                                let (tr_r, tr_resp) = ui
                                                                    .allocate_exact_size(
                                                                        Vec2::splat(28.0),
                                                                        Sense::click(),
                                                                    );
                                                                if tr_resp.hovered() {
                                                                    ui.painter().rect_filled(
                                                                        tr_r,
                                                                        Rounding::same(6.0),
                                                                        pal.soft_tint(pal.danger),
                                                                    );
                                                                }
                                                                draw_lucide_icon(
                                                                    ui.painter(),
                                                                    tr_r.center(),
                                                                    lucide::TRASH_2,
                                                                    15.5,
                                                                    if tr_resp.hovered() {
                                                                        pal.danger_text
                                                                    } else {
                                                                        pal.text_secondary
                                                                    },
                                                                );
                                                                if tr_resp
                                                                    .on_hover_cursor(
                                                                        CursorIcon::PointingHand,
                                                                    )
                                                                    .on_hover_text(tr(en, "Dọn dẹp bộ nhớ đệm", "Clear cache"))
                                                                    .clicked()
                                                                {
                                                                    clear_cache_now = true;
                                                                }
                                                                ui.add_space(6.0);
                                                                ui.label(
                                                                    RichText::new(
                                                                        crate::storage_manager::format_bytes(
                                                                            snap.cache_bytes,
                                                                        ),
                                                                    )
                                                                    .color(pal.text_primary)
                                                                    .size(14.5)
                                                                    .strong(),
                                                                );
                                                            },
                                                        );
                                                    });
                                                });
                                            ui.add_space(10.0);

                                            egui::Frame::none()
                                                .fill(pal.bg_elevated)
                                                .stroke(Stroke::new(1.0_f32, pal.border))
                                                .rounding(Rounding::same(10.0))
                                                .inner_margin(Margin::symmetric(14.0, 12.0))
                                                .show(ui, |ui| {
                                                    ui.set_min_width(inner_w - 28.0);
                                                    ui.horizontal(|ui| {
                                                        let (ic_r, _) = ui.allocate_exact_size(
                                                            Vec2::splat(28.0),
                                                            Sense::hover(),
                                                        );
                                                        paint_cylinder_icon(
                                                            ui.painter(),
                                                            ic_r.center(),
                                                            pal.text_secondary,
                                                            true,
                                                        );
                                                        ui.add_space(4.0);
                                                        ui.vertical(|ui| {
                                                            ui.set_max_width(
                                                                (inner_w - 150.0).max(140.0),
                                                            );
                                                            ui.label(
                                                                RichText::new(tr(en, "Dữ liệu hệ thống", "System data"))
                                                                    .color(pal.text_primary)
                                                                    .size(13.5)
                                                                    .strong(),
                                                            );
                                                            ui.add_space(2.0);
                                                            ui.label(
                                                                RichText::new(tr(en, "Tin nhắn văn bản và dữ liệu cần thiết để vận hành ứng dụng", "Text messages and core data required to run the app"))
                                                                    .color(pal.text_secondary)
                                                                    .size(11.8),
                                                            );
                                                        });
                                                        ui.with_layout(
                                                            Layout::right_to_left(Align::Center),
                                                            |ui| {
                                                                ui.add_space(6.0);
                                                                ui.label(
                                                                    RichText::new(
                                                                        crate::storage_manager::format_bytes(
                                                                            snap.system_bytes,
                                                                        ),
                                                                    )
                                                                    .color(pal.text_primary)
                                                                    .size(14.5)
                                                                    .strong(),
                                                                );
                                                            },
                                                        );
                                                    });
                                                });
                                            ui.add_space(12.0);

                                            // Footer: Cập nhật lần cuối lúc ... Làm mới
                                            ui.horizontal(|ui| {
                                                let ts_text = if scanning {
                                                    tr(en, "Đang tính toán dung lượng dữ liệu…", "Calculating storage usage…").to_string()
                                                } else if snap.updated_at_label.is_empty() {
                                                    tr(en, "Chưa cập nhật.", "Not scanned yet.").to_string()
                                                } else if en {
                                                    format!(
                                                        "Last updated at {}.",
                                                        snap.updated_at_label
                                                    )
                                                } else {
                                                    format!(
                                                        "Cập nhật lần cuối lúc {}.",
                                                        snap.updated_at_label
                                                    )
                                                };
                                                ui.label(
                                                    RichText::new(ts_text)
                                                        .color(pal.text_muted)
                                                        .size(11.8),
                                                );
                                                if !scanning {
                                                    let refresh_resp = ui.add(
                                                        egui::Label::new(
                                                            RichText::new(tr(en, "Làm mới", "Refresh"))
                                                                .color(pal.link_text)
                                                                .size(11.8),
                                                        )
                                                        .sense(Sense::click()),
                                                    );
                                                    if refresh_resp
                                                        .on_hover_cursor(CursorIcon::PointingHand)
                                                        .clicked()
                                                    {
                                                        crate::storage_manager::trigger_scan();
                                                        ctx.request_repaint_after(
                                                            Duration::from_millis(80),
                                                        );
                                                    }
                                                }
                                            });
                                        }
                                        SettingsTab::Appearance => {
                                            ui.label(RichText::new(tr(en, "Cài đặt giao diện", "Theme mode")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(8.0);
                                            egui::Frame::none()
                                                .fill(pal.bg_elevated)
                                                .stroke(Stroke::new(1.0_f32, pal.border))
                                                .rounding(Rounding::same(10.0))
                                                .inner_margin(Margin::symmetric(18.0, 16.0))
                                                .show(ui, |ui| {
                                                    let card_avail_w = (inner_w - 36.0).max(160.0);
                                                    ui.set_min_width(card_avail_w);
                                                    ui.set_max_width(card_avail_w);
                                                    ui.horizontal(|ui| {
                                                        let col_w = ((card_avail_w - 24.0) / 3.0)
                                                            .clamp(76.0, 132.0);
                                                        let gap = if col_w < 110.0 {
                                                            8.0_f32
                                                        } else {
                                                            18.0_f32
                                                        };
                                                        let total_w = col_w * 3.0 + gap * 2.0;
                                                        let left_pad =
                                                            ((card_avail_w - total_w) * 0.5).max(0.0);
                                                        if left_pad > 0.0 {
                                                            ui.add_space(left_pad);
                                                        }
                                                        ui.spacing_mut().item_spacing.x = gap;
                                                        for (mode_key, label, is_dark_val) in [
                                                            ("light", tr(en, "Sáng", "Light"), false),
                                                            ("dark", tr(en, "Tối", "Dark"), true),
                                                            ("system", tr(en, "Hệ thống", "System"), true),
                                                        ] {
                                                            let selected =
                                                                self.settings.theme_mode == mode_key;
                                                            ui.allocate_ui_with_layout(
                                                                Vec2::new(col_w, 114.0),
                                                                Layout::top_down(Align::Center),
                                                                |ui| {
                                                                    let (card_r, c_resp) =
                                                                        ui.allocate_exact_size(
                                                                            Vec2::new(col_w, 84.0),
                                                                            Sense::click(),
                                                                        );
                                                                    let stroke_col = if selected {
                                                                        pal.primary_hover
                                                                    } else if c_resp.hovered() {
                                                                        pal.text_secondary
                                                                    } else {
                                                                        pal.border
                                                                    };
                                                                    if mode_key == "system" {
                                                                        let left_half =
                                                                            Rect::from_min_max(
                                                                                card_r.min,
                                                                                Pos2::new(
                                                                                    card_r.center().x,
                                                                                    card_r.max.y,
                                                                                ),
                                                                            );
                                                                        let right_half =
                                                                            Rect::from_min_max(
                                                                                Pos2::new(
                                                                                    card_r.center().x,
                                                                                    card_r.min.y,
                                                                                ),
                                                                                card_r.max,
                                                                            );
                                                                        ui.painter().rect_filled(
                                                                            left_half,
                                                                            Rounding {
                                                                                nw: 8.0,
                                                                                sw: 8.0,
                                                                                ne: 0.0,
                                                                                se: 0.0,
                                                                            },
                                                                            Color32::from_rgb(
                                                                                229, 241, 255,
                                                                            ),
                                                                        );
                                                                        ui.painter().rect_filled(
                                                                            right_half,
                                                                            Rounding {
                                                                                nw: 0.0,
                                                                                sw: 0.0,
                                                                                ne: 8.0,
                                                                                se: 8.0,
                                                                            },
                                                                            Color32::from_rgb(
                                                                                29, 32, 37,
                                                                            ),
                                                                        );
                                                                    } else {
                                                                        ui.painter().rect_filled(
                                                                            card_r,
                                                                            Rounding::same(8.0),
                                                                            if is_dark_val {
                                                                                Color32::from_rgb(
                                                                                    29, 32, 37,
                                                                                )
                                                                            } else {
                                                                                Color32::from_rgb(
                                                                                    255, 255, 255,
                                                                                )
                                                                            },
                                                                        );
                                                                    }
                                                                    ui.painter().rect_stroke(
                                                                        card_r,
                                                                        Rounding::same(8.0),
                                                                        Stroke::new(
                                                                            if selected {
                                                                                2.0_f32
                                                                            } else {
                                                                                1.0_f32
                                                                            },
                                                                            stroke_col,
                                                                        ),
                                                                    );
                                                                    ui.painter().circle_filled(
                                                                        Pos2::new(
                                                                            card_r.left() + 18.0,
                                                                            card_r.top() + 22.0,
                                                                        ),
                                                                        5.5,
                                                                        Color32::from_rgb(
                                                                            0, 104, 255,
                                                                        ),
                                                                    );
                                                                    let mock_in = Rect::from_min_size(
                                                                        Pos2::new(
                                                                            card_r.left() + 30.0,
                                                                            card_r.top() + 15.0,
                                                                        ),
                                                                        Vec2::new(62.0, 22.0),
                                                                    );
                                                                    ui.painter().rect_filled(
                                                                        mock_in,
                                                                        Rounding::same(4.0),
                                                                        if is_dark_val
                                                                            && mode_key != "light"
                                                                        {
                                                                            Color32::from_rgb(
                                                                                40, 45, 51,
                                                                            )
                                                                        } else {
                                                                            Color32::WHITE
                                                                        },
                                                                    );
                                                                    let mock_out =
                                                                        Rect::from_min_size(
                                                                            Pos2::new(
                                                                                card_r.right() - 56.0,
                                                                                card_r.bottom() - 28.0,
                                                                            ),
                                                                            Vec2::new(44.0, 18.0),
                                                                        );
                                                                    ui.painter().rect_filled(
                                                                        mock_out,
                                                                        Rounding::same(4.0),
                                                                        Color32::from_rgb(
                                                                            0, 104, 255,
                                                                        ),
                                                                    );

                                                                    ui.add_space(6.0);
                                                                    let r_clicked =
                                                                        ui.radio(selected, label).clicked();
                                                                    if c_resp
                                                                        .on_hover_cursor(
                                                                            CursorIcon::PointingHand,
                                                                        )
                                                                        .clicked()
                                                                        || r_clicked
                                                                    {
                                                                        self.settings.theme_mode =
                                                                            mode_key.into();
                                                                        self.dark_mode =
                                                                            super::super::resolve_dark_mode(
                                                                                &self.settings.theme_mode,
                                                                                ui.ctx(),
                                                                            );
                                                                        theme_switched = true;
                                                                    }
                                                                },
                                                            );
                                                        }
                                                    });
                                                });
                                            ui.add_space(16.0);

                                            ui.label(RichText::new(tr(en, "Phông chữ & Kích thước hiển thị", "Font & Display Scale")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.set_min_width(card_w);
                                                ui.set_max_width(card_w);
                                                let mut font_changed = false;
                                                let mut scale_changed = false;

                                                ui.horizontal(|ui| {
                                                    ui.vertical(|ui| {
                                                        ui.set_max_width((card_w - 206.0).max(140.0));
                                                        ui.label(RichText::new(tr(en, "Phông chữ hiển thị", "Display font")).color(pal.text_primary).size(13.2).strong());
                                                        ui.label(RichText::new(tr(en, "Tối ưu hóa hiển thị đầy đủ ký tự tiếng Việt", "Optimized for full Vietnamese and Latin character rendering")).color(pal.text_secondary).size(11.5));
                                                    });
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        let default_font_lbl = tr(en, "Mặc định (Be Vietnam Pro)", "Default (Be Vietnam Pro)");
                                                        let current_label = match self.settings.font_family.as_str() {
                                                            "segoe_ui" | "segoe" => "Segoe UI",
                                                            "arial" => "Arial",
                                                            "tahoma" => "Tahoma",
                                                            "open_sans" => "Open Sans",
                                                            _ => default_font_lbl,
                                                        };
                                                        egui::ComboBox::from_id_salt("appearance_font_family_combo")
                                                            .selected_text(current_label)
                                                            .width(190.0)
                                                            .show_ui(ui, |ui| {
                                                                if ui.selectable_value(&mut self.settings.font_family, "default".into(), default_font_lbl).changed() {
                                                                    font_changed = true;
                                                                }
                                                                if ui.selectable_value(&mut self.settings.font_family, "open_sans".into(), "Open Sans").changed() {
                                                                    font_changed = true;
                                                                }
                                                                if ui.selectable_value(&mut self.settings.font_family, "segoe_ui".into(), "Segoe UI").changed() {
                                                                    font_changed = true;
                                                                }
                                                                if ui.selectable_value(&mut self.settings.font_family, "arial".into(), "Arial").changed() {
                                                                    font_changed = true;
                                                                }
                                                                if ui.selectable_value(&mut self.settings.font_family, "tahoma".into(), "Tahoma").changed() {
                                                                    font_changed = true;
                                                                }
                                                            });
                                                    });
                                                });

                                                ui.add_space(10.0);
                                                ui.separator();
                                                ui.add_space(10.0);

                                                ui.label(RichText::new(tr(en, "Thu phóng giao diện", "Interface zoom")).color(pal.text_primary).size(13.2).strong());
                                                ui.label(RichText::new(tr(en, "Điều chỉnh kích thước hiển thị chữ và biểu tượng", "Adjust the size of text and icons")).color(pal.text_secondary).size(11.5));
                                                ui.add_space(6.0);
                                                ui.horizontal_wrapped(|ui| {
                                                    for (pct_str, factor) in [
                                                        ("90%", 0.90_f32),
                                                        ("100%", 1.00_f32),
                                                        ("110%", 1.10_f32),
                                                        ("125%", 1.25_f32),
                                                    ] {
                                                        let is_sel = (self.settings.font_scale - factor).abs() < 0.01;
                                                        if settings_pill_btn(ui, pct_str, is_sel, pal).clicked() {
                                                            self.settings.font_scale = factor;
                                                            scale_changed = true;
                                                        }
                                                    }
                                                });
                                                ui.add_space(6.0);
                                                let mut pct = (self.settings.font_scale * 100.0).round();
                                                let slider = egui::Slider::new(&mut pct, 80.0_f32..=140.0_f32)
                                                    .step_by(5.0)
                                                    .fixed_decimals(0)
                                                    .suffix("%")
                                                    .show_value(true);
                                                if ui.add(slider).changed() {
                                                    self.settings.font_scale = (pct / 100.0 * 100.0).round() / 100.0;
                                                    scale_changed = true;
                                                }

                                                if font_changed {
                                                    crate::gui::theme::setup_custom_fonts_with_choice(ui.ctx(), &self.settings.font_family);
                                                    self.settings.save();
                                                    ui.ctx().request_repaint();
                                                }
                                                if scale_changed {
                                                    ui.ctx().set_zoom_factor(self.settings.normalized_font_scale());
                                                    self.settings.save();
                                                    ui.ctx().request_repaint();
                                                }
                                            });
                                            ui.add_space(14.0);

                                            ui.label(RichText::new(tr(en, "Hiệu ứng chuyển động", "Motion & Animations")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.set_min_width(card_w);
                                                ui.set_max_width(card_w);
                                                let mut anim_changed = false;
                                                ui.horizontal_wrapped(|ui| {
                                                    if ui.checkbox(
                                                        &mut self.settings.animations_enabled,
                                                        RichText::new(tr(en, "Bật hiệu ứng chuyển động mượt mà khi tương tác", "Enable smooth interaction animations"))
                                                            .color(pal.text_primary)
                                                            .size(13.0)
                                                            .strong(),
                                                    ).changed() {
                                                        anim_changed = true;
                                                    }
                                                });
                                                ui.add_space(8.0);
                                                ui.add_enabled_ui(self.settings.animations_enabled, |ui| {
                                                    ui.horizontal_wrapped(|ui| {
                                                        ui.label(
                                                            RichText::new(tr(en, "Tốc độ hiệu ứng:", "Animation speed:"))
                                                                .color(pal.text_secondary)
                                                                .size(12.2),
                                                        );
                                                        for (lbl, spd) in [
                                                            (tr(en, "0.75x Chậm", "0.75x Slow"), 0.75_f32),
                                                            (tr(en, "1.0x Chuẩn", "1.0x Normal"), 1.0_f32),
                                                            (tr(en, "1.5x Nhanh", "1.5x Fast"), 1.5_f32),
                                                        ] {
                                                            let is_sel = (self.settings.animation_speed - spd).abs() < 0.05;
                                                            if settings_pill_btn(ui, lbl, is_sel, pal).clicked() {
                                                                self.settings.animation_speed = spd;
                                                                anim_changed = true;
                                                            }
                                                        }
                                                    });
                                                    ui.add_space(6.0);
                                                    let mut spd = self.settings.normalized_animation_speed();
                                                    let slider = egui::Slider::new(&mut spd, 0.5_f32..=2.0_f32)
                                                        .step_by(0.05)
                                                        .fixed_decimals(2)
                                                        .suffix("x")
                                                        .show_value(true);
                                                    if ui.add(slider).changed() {
                                                        self.settings.animation_speed = (spd * 20.0).round() / 20.0;
                                                        anim_changed = true;
                                                    }
                                                });
                                                if anim_changed {
                                                    self.settings.animation_speed = self.settings.normalized_animation_speed();
                                                    pal.apply_to_ctx_with_anim(
                                                        ui.ctx(),
                                                        self.settings.animations_enabled,
                                                        self.settings.animation_speed,
                                                    );
                                                    self.theme_dirty = true;
                                                    self.settings.save();
                                                    ui.ctx().request_repaint();
                                                }
                                            });
                                            ui.add_space(16.0);

                                            ui.label(RichText::new(tr(en, "Tùy biến màu sắc giao diện & Tin nhắn", "Customize Interface & Message Colors")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.set_min_width(card_w);
                                                ui.set_max_width(card_w);
                                                    let mut color_changed = false;

                                                    ui.label(RichText::new(tr(en, "Bảng màu gợi ý:", "Preset palettes:")).color(pal.text_secondary).size(12.0).strong());
                                                    ui.add_space(6.0);
                                                    ui.horizontal_wrapped(|ui| {
                                                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                                                        let swatches = [
                                                            ("Zalo Blue", "#0068FF", Color32::from_rgb(0, 104, 255)),
                                                            ("Atom Blue", "#528BFF", Color32::from_rgb(82, 139, 255)),
                                                            ("Emerald", "#059669", Color32::from_rgb(5, 150, 105)),
                                                            ("Violet", "#7C3AED", Color32::from_rgb(124, 58, 237)),
                                                            ("Rose", "#E11D48", Color32::from_rgb(225, 29, 72)),
                                                            ("Amber", "#D97706", Color32::from_rgb(217, 119, 6)),
                                                            ("Slate", "#475569", Color32::from_rgb(71, 85, 105)),
                                                        ];
                                                        for (name, hex, col) in swatches {
                                                            let is_active = self.settings.custom_primary_color.as_deref() == Some(hex);
                                                            let (btn_rect, btn_resp) = ui.allocate_exact_size(Vec2::new(94.0, 28.0), Sense::click());
                                                            let fill_c = if btn_resp.hovered() { pal.bg_hover } else { pal.bg_app };
                                                            let stroke_c = if is_active { pal.primary_hover } else if btn_resp.hovered() { pal.text_secondary } else { pal.border };
                                                            ui.painter().rect_filled(btn_rect, Rounding::same(6.0), fill_c);
                                                            ui.painter().rect_stroke(btn_rect, Rounding::same(6.0), Stroke::new(if is_active { 1.8_f32 } else { 1.0_f32 }, stroke_c));
                                                            let circle_center = Pos2::new(btn_rect.left() + 14.0, btn_rect.center().y);
                                                            ui.painter().circle_filled(circle_center, 6.0, col);
                                                            ui.painter().text(
                                                                Pos2::new(btn_rect.left() + 25.0, btn_rect.center().y),
                                                                egui::Align2::LEFT_CENTER,
                                                                name,
                                                                FontId::proportional(11.2),
                                                                pal.text_primary,
                                                            );
                                                            if btn_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                                                self.settings.custom_primary_color = Some(hex.to_string());
                                                                color_changed = true;
                                                            }
                                                        }
                                                    });

                                                    ui.add_space(12.0);
                                                    ui.separator();
                                                    ui.add_space(10.0);

                                                    ui.label(RichText::new(tr(en, "Tùy chỉnh màu chi tiết:", "Custom colors:")).color(pal.text_secondary).size(12.0).strong());
                                                    ui.add_space(6.0);

                                                    let mut cur_primary = self.settings.custom_primary_color
                                                        .as_deref()
                                                        .and_then(crate::gui::theme::parse_hex_color)
                                                        .unwrap_or(pal.primary);
                                                    ui.horizontal(|ui| {
                                                        ui.label(RichText::new(tr(en, "Màu chủ đạo:", "Primary color:")).color(pal.text_primary).size(12.8));
                                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                            if self.settings.custom_primary_color.is_some() {
                                                                let rst = egui::Button::new(
                                                                    RichText::new(lucide::REFRESH).size(12.0).color(pal.text_primary),
                                                                )
                                                                .fill(settings_btn_fill_secondary(pal))
                                                                .stroke(Stroke::new(1.0_f32, pal.border))
                                                                .rounding(Rounding::same(7.0))
                                                                .min_size(Vec2::splat(28.0));
                                                                if ui.add(rst).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tr(en, "Khôi phục mặc định", "Reset to default")).clicked() {
                                                                    self.settings.custom_primary_color = None;
                                                                    color_changed = true;
                                                                }
                                                            }
                                                            ui.label(RichText::new(crate::gui::theme::format_hex_color(cur_primary)).color(pal.text_secondary).monospace().size(11.5));
                                                            if ui.color_edit_button_srgba(&mut cur_primary).changed() {
                                                                self.settings.custom_primary_color = Some(crate::gui::theme::format_hex_color(cur_primary));
                                                                color_changed = true;
                                                            }
                                                        });
                                                    });
                                                    ui.add_space(6.0);

                                                    let mut cur_accent = self.settings.custom_accent_color
                                                        .as_deref()
                                                        .and_then(crate::gui::theme::parse_hex_color)
                                                        .unwrap_or(pal.accent_online);
                                                    ui.horizontal(|ui| {
                                                        ui.label(RichText::new(tr(en, "Màu điểm nhấn & trạng thái:", "Accent & status color:")).color(pal.text_primary).size(12.8));
                                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                            if self.settings.custom_accent_color.is_some() {
                                                                let rst = egui::Button::new(
                                                                    RichText::new(lucide::REFRESH).size(12.0).color(pal.text_primary),
                                                                )
                                                                .fill(settings_btn_fill_secondary(pal))
                                                                .stroke(Stroke::new(1.0_f32, pal.border))
                                                                .rounding(Rounding::same(7.0))
                                                                .min_size(Vec2::splat(28.0));
                                                                if ui.add(rst).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tr(en, "Khôi phục mặc định", "Reset to default")).clicked() {
                                                                    self.settings.custom_accent_color = None;
                                                                    color_changed = true;
                                                                }
                                                            }
                                                            ui.label(RichText::new(crate::gui::theme::format_hex_color(cur_accent)).color(pal.text_secondary).monospace().size(11.5));
                                                            if ui.color_edit_button_srgba(&mut cur_accent).changed() {
                                                                self.settings.custom_accent_color = Some(crate::gui::theme::format_hex_color(cur_accent));
                                                                color_changed = true;
                                                            }
                                                        });
                                                    });
                                                    ui.add_space(6.0);

                                                    let mut cur_bubble_out = self.settings.custom_bubble_out_bg
                                                        .as_deref()
                                                        .and_then(crate::gui::theme::parse_hex_color)
                                                        .unwrap_or(pal.bubble_out_bg);
                                                    ui.horizontal(|ui| {
                                                        ui.label(RichText::new(tr(en, "Bong bóng tin nhắn gửi đi:", "Outgoing message bubble:")).color(pal.text_primary).size(12.8));
                                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                            if self.settings.custom_bubble_out_bg.is_some() {
                                                                let rst = egui::Button::new(
                                                                    RichText::new(lucide::REFRESH).size(12.0).color(pal.text_primary),
                                                                )
                                                                .fill(settings_btn_fill_secondary(pal))
                                                                .stroke(Stroke::new(1.0_f32, pal.border))
                                                                .rounding(Rounding::same(7.0))
                                                                .min_size(Vec2::splat(28.0));
                                                                if ui.add(rst).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tr(en, "Khôi phục mặc định", "Reset to default")).clicked() {
                                                                    self.settings.custom_bubble_out_bg = None;
                                                                    color_changed = true;
                                                                }
                                                            }
                                                            ui.label(RichText::new(crate::gui::theme::format_hex_color(cur_bubble_out)).color(pal.text_secondary).monospace().size(11.5));
                                                            if ui.color_edit_button_srgba(&mut cur_bubble_out).changed() {
                                                                self.settings.custom_bubble_out_bg = Some(crate::gui::theme::format_hex_color(cur_bubble_out));
                                                                color_changed = true;
                                                            }
                                                        });
                                                    });
                                                    ui.add_space(6.0);

                                                    let mut cur_bubble_in = self.settings.custom_bubble_in_bg
                                                        .as_deref()
                                                        .and_then(crate::gui::theme::parse_hex_color)
                                                        .unwrap_or(pal.bubble_in_bg);
                                                    ui.horizontal(|ui| {
                                                        ui.label(RichText::new(tr(en, "Bong bóng tin nhắn nhận:", "Incoming message bubble:")).color(pal.text_primary).size(12.8));
                                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                            if self.settings.custom_bubble_in_bg.is_some() {
                                                                let rst = egui::Button::new(
                                                                    RichText::new(lucide::REFRESH).size(12.0).color(pal.text_primary),
                                                                )
                                                                .fill(settings_btn_fill_secondary(pal))
                                                                .stroke(Stroke::new(1.0_f32, pal.border))
                                                                .rounding(Rounding::same(7.0))
                                                                .min_size(Vec2::splat(28.0));
                                                                if ui.add(rst).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tr(en, "Khôi phục mặc định", "Reset to default")).clicked() {
                                                                    self.settings.custom_bubble_in_bg = None;
                                                                    color_changed = true;
                                                                }
                                                            }
                                                            ui.label(RichText::new(crate::gui::theme::format_hex_color(cur_bubble_in)).color(pal.text_secondary).monospace().size(11.5));
                                                            if ui.color_edit_button_srgba(&mut cur_bubble_in).changed() {
                                                                self.settings.custom_bubble_in_bg = Some(crate::gui::theme::format_hex_color(cur_bubble_in));
                                                                color_changed = true;
                                                            }
                                                        });
                                                    });

                                                    ui.add_space(12.0);
                                                    ui.separator();
                                                    ui.add_space(10.0);

                                                    ui.label(RichText::new(tr(en, "Xem trước giao diện:", "Preview:")).color(pal.text_secondary).size(12.0).strong());
                                                    ui.add_space(6.0);
                                                    egui::Frame::none()
                                                        .fill(pal.bg_chat_canvas)
                                                        .stroke(Stroke::new(1.0_f32, pal.border))
                                                        .rounding(Rounding::same(8.0))
                                                        .inner_margin(Margin::symmetric(14.0, 12.0))
                                                        .show(ui, |ui| {
                                                            ui.horizontal(|ui| {
                                                                let lum_in = 0.299 * (cur_bubble_in.r() as f32) + 0.587 * (cur_bubble_in.g() as f32) + 0.114 * (cur_bubble_in.b() as f32);
                                                                let in_text_col = if lum_in > 140.0 { Color32::from_rgb(15, 23, 42) } else { Color32::from_rgb(215, 218, 224) };
                                                                let in_meta_col = if lum_in > 140.0 { Color32::from_rgb(100, 116, 139) } else { Color32::from_rgb(142, 150, 165) };
                                                                egui::Frame::none()
                                                                    .fill(cur_bubble_in)
                                                                    .stroke(Stroke::new(1.0_f32, pal.bubble_in_border))
                                                                    .rounding(Rounding::same(8.0))
                                                                    .inner_margin(Margin::symmetric(10.0, 8.0))
                                                                    .show(ui, |ui| {
                                                                        ui.vertical(|ui| {
                                                                            ui.label(RichText::new(tr(en, "Chào bạn! Màu sắc và font chữ mới hiển thị thế nào?", "Hi! How do the new colors and font look?")).color(in_text_col).size(12.6));
                                                                            ui.label(RichText::new("10:45").color(in_meta_col).size(10.5));
                                                                        });
                                                                    });
                                                            });
                                                            ui.add_space(6.0);
                                                            ui.horizontal(|ui| {
                                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                                    let lum_out = 0.299 * (cur_bubble_out.r() as f32) + 0.587 * (cur_bubble_out.g() as f32) + 0.114 * (cur_bubble_out.b() as f32);
                                                                    let out_text_col = if lum_out > 140.0 { Color32::from_rgb(15, 23, 42) } else { Color32::from_rgb(235, 240, 246) };
                                                                    let out_meta_col = if lum_out > 140.0 { Color32::from_rgb(71, 92, 122) } else { Color32::from_rgb(154, 171, 192) };
                                                                    egui::Frame::none()
                                                                        .fill(cur_bubble_out)
                                                                        .rounding(Rounding::same(8.0))
                                                                        .inner_margin(Margin::symmetric(10.0, 8.0))
                                                                        .show(ui, |ui| {
                                                                            ui.vertical(|ui| {
                                                                                ui.label(RichText::new(tr(en, "Rất đẹp mắt, giao diện cập nhật tức thì!", "Looks great, the interface updates instantly!")).color(out_text_col).size(12.6));
                                                                                ui.label(RichText::new(tr(en, "10:46 · Đã gửi", "10:46 · Sent")).color(out_meta_col).size(10.5));
                                                                            });
                                                                        });
                                                                });
                                                            });
                                                        });

                                                    ui.add_space(10.0);
                                                    ui.horizontal(|ui| {
                                                        if settings_btn_secondary(ui, tr(en, "Khôi phục mặc định", "Reset to defaults"), pal).clicked() {
                                                            self.settings.font_family = "default".into();
                                                            self.settings.font_scale = 1.0;
                                                            self.settings.custom_primary_color = None;
                                                            self.settings.custom_accent_color = None;
                                                            self.settings.custom_bubble_out_bg = None;
                                                            self.settings.custom_bubble_in_bg = None;
                                                            ui.ctx().set_zoom_factor(1.0);
                                                            crate::gui::theme::setup_custom_fonts_with_choice(ui.ctx(), "default");
                                                            self.theme_dirty = true;
                                                            self.settings.save();
                                                            ui.ctx().request_repaint();
                                                            self.show_toast(tr(en, "Đã khôi phục cài đặt phông chữ và màu sắc về mặc định", "Font and color settings reset to defaults"));
                                                        }
                                                    });

                                                    if color_changed {
                                                        self.theme_dirty = true;
                                                        self.settings.save();
                                                        ui.ctx().request_repaint();
                                                    }
                                                });
                                            ui.add_space(14.0);
                                            ui.label(RichText::new(tr(en, "Chủ đề & Bộ nhãn dán tùy chỉnh", "Custom Themes & Sticker Packs")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.set_min_width(card_w);
                                                ui.set_max_width(card_w);
                                                ui.label(RichText::new(tr(en, "Tùy biến giao diện qua file chủ đề hoặc nạp thêm bộ nhãn dán tùy chỉnh.", "Customize the UI with a theme file or load custom sticker packs.")).color(pal.text_secondary).size(12.0));
                                                ui.add_space(8.0);
                                                ui.horizontal_wrapped(|ui| {
                                                    if settings_btn_secondary(ui, tr(en, "Xuất mẫu theme.json", "Export theme.json template"), pal).clicked() {
                                                        export_theme_tpl = true;
                                                    }
                                                    if settings_btn_secondary(ui, tr(en, "Tải lại theme.json", "Reload theme.json"), pal).clicked() {
                                                        reload_theme_json = true;
                                                    }
                                                    if settings_btn_secondary(ui, tr(en, "Xuất mẫu custom_stickers.json", "Export custom_stickers.json template"), pal).clicked() {
                                                        export_sticker_tpl = true;
                                                    }
                                                    if settings_btn_secondary(ui, tr(en, "Nạp lại Sticker Pack", "Reload sticker packs"), pal).clicked() {
                                                        reload_sticker_json = true;
                                                    }
                                                });
                                            });
                                        }
                                        SettingsTab::Notifications => {
                                            #[cfg(target_os = "macos")]
                                            {
                                                ui.label(RichText::new(tr(en, "Quyền thông báo macOS", "macOS notification permission")).strong());
                                                let authorization = &self.notification_authorization;
                                                ui.label(if authorization.pending.is_some() {
                                                    tr(en, "Đang kiểm tra quyền…", "Checking permission…").to_owned()
                                                } else {
                                                    match &authorization.result {
                                                        Some(Ok(status)) => status.label().to_owned(),
                                                        Some(Err(error)) => error.to_string(),
                                                        None => tr(en, "Chưa kiểm tra quyền thông báo", "Notification permission not checked yet").to_owned(),
                                                    }
                                                });
                                                ui.label(tr(en, "Cho phép gửi thông báo trực tiếp qua hệ thống macOS.", "Allow sending notifications directly through macOS."));
                                                let ready = authorization.pending.is_none();
                                                ui.horizontal(|ui| {
                                                    let refresh = ui.add_enabled(ready, egui::Button::new(tr(en, "Đọc lại quyền", "Recheck permission"))).clicked();
                                                    let request = ui.add_enabled(ready, egui::Button::new(tr(en, "Yêu cầu quyền macOS", "Request macOS permission"))).clicked();
                                                    if refresh || request {
                                                        if let Some(request_id) = self.notification_authorization.begin() {
                                                            let command = if request {
                                                                WorkerCmd::RequestNotificationAuthorization { request_id }
                                                            } else {
                                                                WorkerCmd::ReadNotificationAuthorization { request_id }
                                                            };
                                                            if worker::WORKER_TX.get().map(|tx| tx.send(command).is_ok()) != Some(true) {
                                                                self.notification_authorization.finish(request_id, Err(crate::native_notifications::NotificationError::Io));
                                                            }
                                                        }
                                                    }
                                                });
                                                ui.add_space(14.0);
                                            }

                                            ui.label(RichText::new(tr(en, "Thông báo tin nhắn mới", "New message notifications")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(2.0);
                                            ui.label(RichText::new(tr(en, "Hiển thị thông báo khi có tin nhắn mới gửi đến", "Show a notification when a new message arrives")).color(pal.text_secondary).size(12.2));
                                            ui.add_space(8.0);
                                            egui::Frame::none()
                                                .fill(pal.bg_elevated)
                                                .stroke(Stroke::new(1.0_f32, pal.border))
                                                .rounding(Rounding::same(8.0))
                                                .inner_margin(Margin::symmetric(14.0, 12.0))
                                                .show(ui, |ui| {
                                                    let card_avail_w = (inner_w - 28.0).max(280.0);
                                                    ui.set_min_width(card_avail_w);
                                                    ui.set_max_width(card_avail_w);
                                                    ui.horizontal(|ui| {
                                                        let col_w = ((card_avail_w - 36.0) * 0.5).clamp(110.0, 152.0);
                                                        let gap = 24.0_f32;
                                                        let total_w = col_w * 2.0 + gap;
                                                        let left_pad =
                                                            ((card_avail_w - total_w) * 0.5).max(0.0);
                                                        if left_pad > 0.0 {
                                                            ui.add_space(left_pad);
                                                        }
                                                        ui.spacing_mut().item_spacing.x = gap;
                                                        for (en_val, label) in
                                                            [(true, tr(en, "Bật", "On")), (false, tr(en, "Tắt", "Off"))]
                                                        {
                                                            let selected = self
                                                                .settings
                                                                .enable_notifications
                                                                == en_val;
                                                            ui.allocate_ui_with_layout(
                                                                Vec2::new(col_w, 122.0),
                                                                Layout::top_down(Align::Center),
                                                                |ui| {
                                                                    let (lap_r, l_resp) =
                                                                        ui.allocate_exact_size(
                                                                            Vec2::new(148.0, 92.0),
                                                                            Sense::click(),
                                                                        );
                                                                    let stroke_c = if selected {
                                                                        pal.primary_hover
                                                                    } else {
                                                                        pal.border
                                                                    };
                                                                    let scr_r = Rect::from_min_max(
                                                                        Pos2::new(
                                                                            lap_r.left() + 14.0,
                                                                            lap_r.top() + 6.0,
                                                                        ),
                                                                        Pos2::new(
                                                                            lap_r.right() - 14.0,
                                                                            lap_r.bottom() - 16.0,
                                                                        ),
                                                                    );
                                                                    ui.painter().rect_stroke(
                                                                        scr_r,
                                                                        Rounding::same(4.0),
                                                                        Stroke::new(1.8_f32, stroke_c),
                                                                    );
                                                                    let base_r = Rect::from_min_max(
                                                                        Pos2::new(
                                                                            lap_r.left() + 6.0,
                                                                            lap_r.bottom() - 16.0,
                                                                        ),
                                                                        Pos2::new(
                                                                            lap_r.right() - 6.0,
                                                                            lap_r.bottom() - 6.0,
                                                                        ),
                                                                    );
                                                                    ui.painter().rect_stroke(
                                                                        base_r,
                                                                        Rounding::same(4.0),
                                                                        Stroke::new(1.8_f32, stroke_c),
                                                                    );
                                                                    if en_val {
                                                                        let toast_r =
                                                                            Rect::from_min_size(
                                                                                Pos2::new(
                                                                                    scr_r.right()
                                                                                        - 62.0,
                                                                                    scr_r.top() + 8.0,
                                                                                ),
                                                                                Vec2::new(54.0, 22.0),
                                                                            );
                                                                        ui.painter().rect_filled(
                                                                            toast_r,
                                                                            Rounding::same(3.0),
                                                                            pal.bg_selected,
                                                                        );
                                                                    }
                                                                    ui.add_space(6.0);
                                                                    let r_click =
                                                                        ui.radio(selected, label).clicked();
                                                                    if l_resp
                                                                        .on_hover_cursor(
                                                                            CursorIcon::PointingHand,
                                                                        )
                                                                        .clicked()
                                                                        || r_click
                                                                    {
                                                                        self.settings
                                                                            .enable_notifications =
                                                                            en_val;
                                                                    }
                                                                },
                                                            );
                                                        }
                                                    });
                                                });
                                            ui.add_space(14.0);

                                            ui.label(RichText::new(tr(en, "Âm thanh thông báo", "Notification sound")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.set_min_width(card_w);
                                                ui.set_max_width(card_w);
                                                ui.horizontal(|ui| {
                                                    ui.label(RichText::new(tr(en, "Phát âm thanh khi có tin nhắn mới", "Play a sound on new messages")).color(pal.text_primary).size(13.2));
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        render_toggle_switch(ui, &mut self.settings.play_notification_sound, pal);
                                                    });
                                                });
                                            });
                                            ui.add_space(14.0);

                                            ui.label(RichText::new(tr(en, "Bong bóng chat ở khay hệ thống", "System tray chat bubble")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(2.0);
                                            ui.label(RichText::new(tr(en, "Chọn cách hiển thị thông báo nổi khi có tin nhắn mới ở khay hệ thống", "Choose how floating notifications appear near the system tray for new messages")).color(pal.text_secondary).size(12.2));
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.set_min_width(card_w);
                                                ui.set_max_width(card_w);
                                                ui.vertical(|ui| {
                                                    for (idx, mode) in [
                                                        super::super::TrayBubbleMode::Full,
                                                        super::super::TrayBubbleMode::Simple,
                                                        super::super::TrayBubbleMode::Off,
                                                    ]
                                                    .into_iter()
                                                    .enumerate()
                                                    {
                                                        if idx > 0 {
                                                            ui.add_space(8.0);
                                                        }
                                                        let resp = ui.radio_value(
                                                            &mut self.settings.tray_bubble_mode,
                                                            mode,
                                                            RichText::new(tray_bubble_mode_label(mode, en))
                                                                .color(pal.text_primary)
                                                                .size(13.2),
                                                        );
                                                        ui.horizontal(|ui| {
                                                            ui.add_space(22.0);
                                                            ui.label(
                                                                RichText::new(tray_bubble_mode_description(mode, en))
                                                                    .color(pal.text_secondary)
                                                                    .size(11.6),
                                                            );
                                                        });
                                                        if resp.changed() {
                                                            if mode == super::super::TrayBubbleMode::Off {
                                                                self.incoming_popup = None;
                                                            }
                                                            self.settings.save();
                                                        }
                                                    }
                                                });
                                            });
                                        }
                                        SettingsTab::Messages => {
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.set_min_width(card_w);
                                                ui.set_max_width(card_w);
                                                let toggle_text_w = (card_w - 64.0).max(140.0);
                                                ui.horizontal(|ui| {
                                                    ui.label(RichText::new(tr(en, "Tin nhắn nhanh", "Quick messages")).color(pal.text_primary).size(13.2));
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        render_toggle_switch(ui, &mut self.settings.quick_messages_enabled, pal);
                                                    });
                                                });
                                                ui.add_space(6.0);
                                                ui.separator();
                                                ui.add_space(6.0);
                                                ui.horizontal(|ui| {
                                                    ui.vertical(|ui| {
                                                        ui.set_max_width(toggle_text_w);
                                                        ui.label(
                                                            RichText::new(tr(
                                                                en,
                                                                "Gửi ảnh chất lượng cao (HD) mặc định",
                                                                "Send HD photos by default",
                                                            ))
                                                            .color(pal.text_primary)
                                                            .size(13.2)
                                                            .strong(),
                                                        );
                                                        ui.label(
                                                            RichText::new(tr(
                                                                en,
                                                                "Giữ nguyên độ phân giải và chất lượng gốc khi gửi ảnh (có thể bật/tắt nhanh trong khung soạn tin)",
                                                                "Keep original resolution and quality when uploading photos (can also be toggled in the composer)",
                                                            ))
                                                            .color(pal.text_secondary)
                                                            .size(11.5),
                                                        );
                                                    });
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        if render_toggle_switch(ui, &mut self.settings.send_hd_images, pal).changed() {
                                                            self.settings.save();
                                                        }
                                                    });
                                                });
                                            });
                                            ui.add_space(14.0);

                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(tr(en, "Phản hồi nhanh khi từ chối cuộc gọi", "Quick replies when declining calls"))
                                                        .color(pal.text_primary)
                                                        .size(13.5)
                                                        .strong(),
                                                );
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    if settings_btn_secondary(ui, tr(en, "Khôi phục mặc định", "Reset to defaults"), pal).clicked() {
                                                        self.settings.quick_reply_items =
                                                            crate::gui::default_quick_reply_items();
                                                        self.settings.save();
                                                    }
                                                });
                                            });
                                            ui.add_space(2.0);
                                            ui.label(
                                                RichText::new(tr(
                                                    en,
                                                    "Từ chối cuộc gọi đến kèm tin nhắn soạn sẵn (tối đa 5 mẫu)",
                                                    "Decline an incoming call with a preset message (up to 5 templates)",
                                                ))
                                                .color(pal.text_secondary)
                                                .size(12.0),
                                            );
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.set_min_width(card_w);
                                                ui.set_max_width(card_w);
                                                ui.horizontal(|ui| {
                                                    ui.label(
                                                        RichText::new(tr(en, "Bật tính năng phản hồi nhanh", "Enable quick replies"))
                                                            .color(pal.text_primary)
                                                            .size(13.0),
                                                    );
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        render_toggle_switch(
                                                            ui,
                                                            &mut self.settings.quick_reply_enabled,
                                                            pal,
                                                        );
                                                    });
                                                });
                                                ui.add_space(8.0);
                                                let mut remove_idx: Option<usize> = None;
                                                let mut qr_changed = false;
                                                let row_gap = ui.spacing().item_spacing.x;
                                                let del_w = 30.0_f32;
                                                let input_w = (card_w - del_w - row_gap).max(120.0);
                                                for (idx, item) in
                                                    self.settings.quick_reply_items.iter_mut().enumerate()
                                                {
                                                    ui.horizontal(|ui| {
                                                        if ui
                                                            .add_sized(
                                                                [input_w, 30.0],
                                                                egui::TextEdit::singleline(item)
                                                                    .vertical_align(Align::Center)
                                                                    .char_limit(120),
                                                            )
                                                            .changed()
                                                        {
                                                            qr_changed = true;
                                                        }
                                                        if ui
                                                            .add(
                                                                egui::Button::new(
                                                                    RichText::new("×")
                                                                        .color(pal.danger_text)
                                                                        .size(14.0)
                                                                        .strong(),
                                                                )
                                                                .fill(pal.soft_tint(pal.danger))
                                                                .stroke(Stroke::new(
                                                                    1.0_f32,
                                                                    pal.soft_stroke(pal.danger),
                                                                ))
                                                                .rounding(Rounding::same(7.0))
                                                                .min_size(Vec2::new(del_w, 30.0)),
                                                            )
                                                            .on_hover_cursor(CursorIcon::PointingHand)
                                                            .on_hover_text(tr(en, "Xóa mẫu này", "Delete this template"))
                                                            .clicked()
                                                        {
                                                            remove_idx = Some(idx);
                                                        }
                                                    });
                                                    ui.add_space(4.0);
                                                }
                                                if qr_changed {
                                                    self.settings.save();
                                                }
                                                if let Some(ri) = remove_idx {
                                                    if ri < self.settings.quick_reply_items.len() {
                                                        self.settings.quick_reply_items.remove(ri);
                                                        self.settings.save();
                                                    }
                                                }
                                                if self.settings.quick_reply_items.len() < 5 {
                                                    let add_w = 78.0_f32;
                                                    let draft_w = (card_w - add_w - row_gap).max(120.0);
                                                    ui.horizontal(|ui| {
                                                        let resp = ui.add_sized(
                                                            [draft_w, 30.0],
                                                            egui::TextEdit::singleline(
                                                                &mut self.settings.quick_reply_draft,
                                                            )
                                                            .vertical_align(Align::Center)
                                                            .hint_text(tr(en, "Nhập mẫu phản hồi nhanh mới…", "Enter a new quick reply template…"))
                                                            .char_limit(120),
                                                        );
                                                        let enter = resp.lost_focus()
                                                            && ui.input(|i| i.key_pressed(Key::Enter));
                                                        let add_btn = egui::Button::new(
                                                            RichText::new(tr(en, "+ Thêm", "+ Add"))
                                                                .size(12.5)
                                                                .color(pal.primary_fg)
                                                                .strong(),
                                                        )
                                                        .fill(pal.primary)
                                                        .stroke(Stroke::NONE)
                                                        .rounding(Rounding::same(7.0))
                                                        .min_size(Vec2::new(add_w, 30.0));
                                                        if (ui
                                                            .add(add_btn)
                                                            .on_hover_cursor(CursorIcon::PointingHand)
                                                            .clicked()
                                                            || enter)
                                                            && !self
                                                                .settings
                                                                .quick_reply_draft
                                                                .trim()
                                                                .is_empty()
                                                        {
                                                            let text = self
                                                                .settings
                                                                .quick_reply_draft
                                                                .trim()
                                                                .chars()
                                                                .take(120)
                                                                .collect::<String>();
                                                            self.settings.quick_reply_items.push(text);
                                                            self.settings.quick_reply_draft.clear();
                                                            self.settings.save();
                                                        }
                                                    });
                                                }
                                            });
                                            ui.add_space(14.0);

                                            ui.label(RichText::new(tr(en, "Thiết lập ẩn trò chuyện", "Hidden chats")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(2.0);
                                            ui.label(RichText::new(tr(en, "Bảo vệ các cuộc trò chuyện riêng tư bằng mã PIN 4 số riêng biệt.", "Protect private conversations with a dedicated 4-digit PIN.")).color(pal.text_secondary).size(12.0));
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.set_min_width(card_w);
                                                ui.set_max_width(card_w);
                                                if self.settings.has_hidden_chat_pin() {
                                                    let hidden_cnt = self.settings.hidden_threads.len();
                                                    ui.label(
                                                        RichText::new(tr(
                                                            en,
                                                            "🔒 Đang bật · Đã thiết lập mã PIN 4 số",
                                                            "🔒 Enabled · 4-digit PIN configured",
                                                        ))
                                                        .color(pal.accent_online)
                                                        .size(13.0)
                                                        .strong(),
                                                    );
                                                    ui.add_space(2.0);
                                                    let hidden_desc = if en {
                                                        let noun = if hidden_cnt == 1 { "conversation" } else { "conversations" };
                                                        format!(
                                                            "{hidden_cnt} hidden {noun} · Type your PIN or chat name in Search to reveal."
                                                        )
                                                    } else {
                                                        format!(
                                                            "Đang ẩn {hidden_cnt} cuộc trò chuyện · Gõ mã PIN hoặc tên vào ô Tìm kiếm để mở lại."
                                                        )
                                                    };
                                                    ui.label(
                                                        RichText::new(hidden_desc)
                                                            .color(pal.text_secondary)
                                                            .size(11.8),
                                                    );
                                                    ui.add_space(10.0);
                                                    ui.horizontal_wrapped(|ui| {
                                                        if settings_btn_secondary(ui, tr(en, "Đổi mã PIN", "Change PIN"), pal).clicked() {
                                                            self.open_hidden_pin_modal(HiddenPinAction::Change);
                                                        }
                                                        if !self.unlocked_hidden_threads.is_empty()
                                                            && settings_btn_secondary(ui, tr(en, "Khoá lại ngay", "Lock again now"), pal)
                                                                .clicked()
                                                        {
                                                            self.unlocked_hidden_threads.clear();
                                                            let cur_hidden = self
                                                                .threads
                                                                .get(self.selected_thread_index)
                                                                .is_some_and(|t| {
                                                                    self.is_thread_hidden(&t.id, t.presentation.hidden)
                                                                });
                                                            if cur_hidden {
                                                                if let Some(next_idx) = self.threads.iter().position(|t| {
                                                                    !self.is_thread_hidden(&t.id, t.presentation.hidden)
                                                                }) {
                                                                    self.switch_thread_with_draft(next_idx);
                                                                }
                                                            }
                                                            self.thread_list_cache = None;
                                                            self.show_toast(tr(en, "🔒 Đã khoá lại các cuộc trò chuyện ẩn", "🔒 Hidden conversations locked"));
                                                        }
                                                        if settings_btn_danger(ui, tr(en, "Tắt mã PIN", "Disable PIN"), pal).clicked() {
                                                            self.open_hidden_pin_modal(HiddenPinAction::Disable);
                                                        }
                                                        if settings_btn_secondary(ui, tr(en, "Quên mã PIN", "Forgot PIN"), pal).clicked() {
                                                            self.open_hidden_pin_modal(HiddenPinAction::ResetAll);
                                                        }
                                                    });
                                                } else {
                                                    ui.label(
                                                        RichText::new(tr(
                                                            en,
                                                            "Chưa thiết lập mã PIN bảo vệ cuộc trò chuyện ẩn.",
                                                            "No PIN set yet to protect hidden conversations.",
                                                        ))
                                                        .color(pal.text_secondary)
                                                        .size(12.2),
                                                    );
                                                    ui.add_space(8.0);
                                                    if settings_btn_primary(ui, tr(en, "Thiết lập mã PIN 4 số", "Set up 4-digit PIN"), pal).clicked() {
                                                        self.open_hidden_pin_modal(HiddenPinAction::Setup);
                                                    }
                                                }
                                            });
                                            ui.add_space(14.0);

                                            ui.label(RichText::new(tr(en, "Hiển thị nội dung file Excel", "Excel paste format")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(2.0);
                                            ui.label(RichText::new(tr(en, "Định dạng hiển thị khi dán dữ liệu Excel vào khung chat:", "Format used when pasting Excel data into the composer:")).color(pal.text_secondary).size(12.0));
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.set_min_width(card_w);
                                                ui.set_max_width(card_w);
                                                for (val, lbl) in [
                                                    ("image", tr(en, "Dạng hình ảnh", "As image")),
                                                    ("text", tr(en, "Dạng văn bản", "As text")),
                                                    ("ask", tr(en, "Luôn hỏi", "Always ask")),
                                                ] {
                                                    ui.horizontal(|ui| {
                                                        ui.label(RichText::new(lbl).color(pal.text_primary).size(13.0));
                                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                            ui.radio_value(&mut self.settings.excel_paste_mode, val.into(), "");
                                                        });
                                                    });
                                                    ui.add_space(4.0);
                                                }
                                            });
                                            ui.add_space(14.0);

                                            ui.label(RichText::new(tr(en, "Phím tắt gửi tin nhắn", "Send message shortcut")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.set_min_width(card_w);
                                                ui.set_max_width(card_w);
                                                for (val, lbl) in [
                                                    ("enter", tr(en, "Enter để gửi (Shift + Enter để xuống dòng)", "Enter to send (Shift + Enter for new line)")),
                                                    ("cmd_enter", tr(en, "Ctrl + Enter để gửi (Enter để xuống dòng)", "Ctrl + Enter to send (Enter for new line)")),
                                                ] {
                                                    ui.horizontal(|ui| {
                                                        ui.label(RichText::new(lbl).color(pal.text_primary).size(13.0));
                                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                            ui.radio_value(&mut self.settings.send_message_key, val.into(), "");
                                                        });
                                                    });
                                                    ui.add_space(4.0);
                                                }
                                            });
                                            ui.add_space(14.0);

                                            ui.label(RichText::new(tr(en, "Cài đặt khác", "Other settings")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.set_min_width(card_w);
                                                ui.set_max_width(card_w);
                                                ui.horizontal(|ui| {
                                                    ui.label(RichText::new(tr(en, "Hỗ trợ định dạng văn bản Markdown", "Render Markdown text formatting")).color(pal.text_primary).size(13.2));
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        if render_toggle_switch(ui, &mut self.settings.render_markdown, pal).changed() {
                                                            self.settings.save();
                                                        }
                                                    });
                                                });
                                                ui.add_space(8.0);
                                                ui.horizontal(|ui| {
                                                    ui.label(RichText::new(tr(en, "Quy tắc Zalo: *văn bản* để in đậm", "Zalo rule: *text* for bold")).color(pal.text_primary).size(13.2));
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        if render_toggle_switch(ui, &mut self.settings.zalo_single_star_bold, pal).changed() {
                                                            self.settings.save();
                                                        }
                                                    });
                                                });
                                                ui.add_space(8.0);
                                                ui.horizontal(|ui| {
                                                    ui.label(RichText::new(tr(en, "Nhấp đúp chuột vào tin nhắn để trả lời nhanh", "Double-click a message to quick reply")).color(pal.text_primary).size(13.2));
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        if render_toggle_switch(ui, &mut self.settings.double_click_to_reply, pal).changed() {
                                                            self.settings.save();
                                                        }
                                                    });
                                                });
                                                ui.add_space(8.0);
                                                ui.horizontal(|ui| {
                                                    ui.label(RichText::new(tr(en, "Hiển thị khi người khác đang soạn tin nhắn", "Show when others are typing")).color(pal.text_primary).size(13.2));
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        if render_toggle_switch(ui, &mut self.settings.show_typing_indicator, pal).changed() {
                                                            self.settings.save();
                                                        }
                                                    });
                                                });
                                                ui.add_space(8.0);
                                                ui.horizontal(|ui| {
                                                    ui.label(RichText::new(tr(en, "Tốc độ cuộn chuột", "Mouse scroll speed")).color(pal.text_primary).size(13.2));
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        if ui
                                                            .add(
                                                                egui::Slider::new(&mut self.settings.scroll_speed, 0.5..=4.0)
                                                                    .step_by(0.1)
                                                                    .suffix("x"),
                                                            )
                                                            .changed()
                                                        {
                                                            self.settings.save();
                                                        }
                                                    });
                                                });
                                            });
                                        }
                                        SettingsTab::Utilities => {
                                            ui.label(RichText::new(tr(en, "Gợi ý nhãn dán", "Sticker suggestions")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.set_min_width(card_w);
                                                ui.set_max_width(card_w);
                                                ui.horizontal(|ui| {
                                                    ui.label(RichText::new(tr(en, "Gợi ý nhãn dán phù hợp khi soạn tin nhắn", "Suggest matching stickers while typing")).color(pal.text_primary).size(13.2));
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        render_toggle_switch(ui, &mut self.settings.suggest_stickers_while_typing, pal);
                                                    });
                                                });
                                            });
                                            ui.add_space(14.0);

                                            ui.label(RichText::new(tr(en, "Gợi ý khi soạn tin nhắn", "Composer suggestions")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(6.0);
                                            let util_label_w = (card_w - 96.0).max(140.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.set_min_width(card_w);
                                                ui.set_max_width(card_w);
                                                ui.horizontal(|ui| {
                                                    let (b_rect, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
                                                    ui.painter().circle_filled(b_rect.center(), 15.0, Color32::from_rgb(224, 108, 117));
                                                    draw_lucide_icon(ui.painter(), b_rect.center(), lucide::USER, 15.0, Color32::WHITE);
                                                    ui.vertical(|ui| {
                                                        ui.set_max_width(util_label_w);
                                                        ui.label(RichText::new(tr(en, "Gợi ý nhắc tên", "Mention suggestions")).color(pal.text_primary).size(13.2).strong());
                                                        ui.label(RichText::new(tr(en, "Gợi ý thành viên khi gõ @", "Suggest members when typing @")).color(pal.text_secondary).size(11.8));
                                                    });
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        render_toggle_switch(ui, &mut self.settings.suggest_mentions, pal);
                                                    });
                                                });
                                                ui.add_space(10.0);
                                                ui.horizontal(|ui| {
                                                    let (b_rect, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
                                                    ui.painter().circle_filled(b_rect.center(), 15.0, Color32::from_rgb(152, 88, 178));
                                                    draw_lucide_icon(ui.painter(), b_rect.center(), lucide::SMILE, 15.5, Color32::WHITE);
                                                    ui.vertical(|ui| {
                                                        ui.set_max_width(util_label_w);
                                                        ui.label(RichText::new(tr(en, "Tìm sticker", "Sticker search")).color(pal.text_primary).size(13.2).strong());
                                                        ui.label(RichText::new(tr(en, "Gợi ý và tìm kiếm nhãn dán theo từ khóa", "Suggest and search stickers by keyword")).color(pal.text_secondary).size(11.8));
                                                    });
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        render_toggle_switch(ui, &mut self.settings.enable_sticker_keyword_search, pal);
                                                    });
                                                });
                                            });
                                            ui.add_space(14.0);
                                            ui.label(RichText::new(tr(en, "Tự động trả lời & Tích hợp trợ lý AI", "Auto-Reply & AI Assistant Integration")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.set_min_width(card_w);
                                                ui.set_max_width(card_w);
                                                let rules = crate::api_mcp::load_autoreply_rules();
                                                let active_cnt = rules.iter().filter(|r| r.enabled).count();
                                                let rules_lbl = if en {
                                                    format!("Auto-reply rules: {active_cnt}/{} active", rules.len())
                                                } else {
                                                    format!("Quy tắc trả lời tự động: {active_cnt}/{} đang hoạt động", rules.len())
                                                };
                                                ui.label(RichText::new(rules_lbl).color(pal.text_primary).size(12.6).strong());
                                                ui.add_space(4.0);
                                                ui.label(RichText::new(tr(en, "Hỗ trợ kết nối cổng API cục bộ và giao thức MCP để tích hợp với các trợ lý AI (Claude, Cursor…).", "Connect via local API and MCP protocol to integrate with AI assistants (Claude, Cursor…).")).color(pal.text_secondary).size(11.8));
                                                ui.add_space(8.0);
                                                if settings_btn_secondary(ui, tr(en, "Xuất file mẫu quy tắc trả lời (JSON)", "Export sample auto-reply rules (JSON)"), pal).clicked() {
                                                    export_autoreply_tpl = true;
                                                }
                                            });
                                            ui.add_space(16.0);
                                            ui.label(RichText::new(tr(en, "Trợ lý AI (LLM)", "AI Assistant (LLM)")).color(pal.text_primary).size(13.5).strong());
                                            ui.add_space(6.0);
                                            settings_card_frame(pal).show(ui, |ui| {
                                                ui.set_min_width(card_w);
                                                ui.set_max_width(card_w);
                                                if let Some((mref, url)) = crate::llm::opencode_model_info() {
                                                    let using_lbl = if en {
                                                        format!("opencode active model: {mref}")
                                                    } else {
                                                        format!("opencode đang dùng: {mref}")
                                                    };
                                                    ui.label(RichText::new(using_lbl).color(pal.text_secondary).size(11.8));
                                                    ui.label(RichText::new(format!("Endpoint: {url}")).color(pal.text_secondary).size(11.8));
                                                    ui.add_space(6.0);
                                                    if settings_btn_secondary(ui, tr(en, "Đồng bộ model từ opencode", "Sync model from opencode"), pal).clicked() {
                                                        let (prov_model, base) = (mref.clone(), url.clone());
                                                        // model ref "provider/id" → giữ FULL id (kể cả có / lồng nhau).
                                                        let id = crate::llm::parse_opencode_model(&prov_model)
                                                            .map(|(_, m)| m)
                                                            .unwrap_or_default();
                                                        self.settings.llm_base_url = base;
                                                        if self.settings.llm_model.trim().is_empty() {
                                                            self.settings.llm_model = id;
                                                        }
                                                        self.settings.save();
                                                        self.show_toast(tr(en, "Đã đồng bộ endpoint từ opencode", "Synced endpoint from opencode"));
                                                    }
                                                    ui.add_space(8.0);
                                                }
                                                ui.label(RichText::new("Base URL (OpenAI-compatible)").color(pal.text_primary).size(12.2));
                                                ui.add_sized(
                                                    [card_w, 30.0],
                                                    egui::TextEdit::singleline(&mut self.settings.llm_base_url)
                                                        .vertical_align(Align::Center)
                                                        .hint_text(tr(en, "https://.../v1 — trống = theo opencode.json", "https://.../v1 — blank = use opencode.json")),
                                                );
                                                ui.add_space(6.0);
                                                ui.label(RichText::new("API key").color(pal.text_primary).size(12.2));
                                                ui.add_sized(
                                                    [card_w, 30.0],
                                                    egui::TextEdit::singleline(&mut self.settings.llm_api_key)
                                                        .vertical_align(Align::Center)
                                                        .hint_text(tr(en, "sk-... (env CTDOZ_API_KEY ưu tiên hơn)", "sk-... (env CTDOZ_API_KEY takes precedence)"))
                                                        .password(true),
                                                );
                                                ui.add_space(6.0);
                                                ui.label(RichText::new("Model").color(pal.text_primary).size(12.2));
                                                ui.add_sized(
                                                    [card_w, 30.0],
                                                    egui::TextEdit::singleline(&mut self.settings.llm_model)
                                                        .vertical_align(Align::Center)
                                                        .hint_text(tr(en, "agnes-2.0-flash — trống = theo opencode.json", "agnes-2.0-flash — blank = use opencode.json")),
                                                );
                                                ui.add_space(10.0);
                                                ui.horizontal(|ui| {
                                                    if settings_btn_primary(ui, tr(en, "Lưu", "Save"), pal).clicked() {
                                                        self.settings.save();
                                                        self.show_toast(tr(en, "Đã lưu cấu hình LLM", "LLM settings saved"));
                                                    }
                                                    if settings_btn_secondary(ui, tr(en, "Kiểm tra kết nối", "Test connection"), pal).clicked() {
                                                        let ep = crate::llm::UnifiedProvider::from_settings(
                                                            &self.settings.llm_base_url.clone(),
                                                            &self.settings.llm_api_key.clone(),
                                                            &self.settings.llm_model.clone(),
                                                        ).ep;
                                                        self.llm_test_result = Some(format!("{} · {}", ep.source, ep.model));
                                                        self.llm_test_pending = true;
                                                    }
                                                    if let Some(ref r) = self.llm_test_result {
                                                        ui.label(RichText::new(format!("→ {r}")).color(pal.text_secondary).size(11.8));
                                                    }
                                                });
                                                ui.add_space(4.0);
                                                ui.label(RichText::new(tr(en, "Env CTDOZ_BASE_URL / CTDOZ_API_KEY / CTDOZ_MODEL luôn thắng settings.", "Env vars CTDOZ_BASE_URL / CTDOZ_API_KEY / CTDOZ_MODEL override settings.")).color(pal.text_muted).size(11.0));
                                            });
                                        }
                                        SettingsTab::Update => {
                                            let cur_ver = env!("CARGO_PKG_VERSION");
                                            let info_opt = self.update_info.clone();
                                            let has_update = info_opt
                                                .as_ref()
                                                .map(|u| u.has_update)
                                                .unwrap_or(false);
                                            let border_col = if has_update {
                                                pal.accent_online
                                            } else {
                                                pal.border
                                            };

                                            egui::Frame::none()
                                                .fill(pal.bg_elevated)
                                                .stroke(Stroke::new(1.0_f32, border_col))
                                                .rounding(Rounding::same(10.0))
                                                .inner_margin(Margin::symmetric(18.0, 16.0))
                                                .show(ui, |ui| {
                                                    let card_avail_w =
                                                        (inner_w - 36.0).max(280.0);
                                                    ui.set_min_width(card_avail_w);
                                                    ui.set_max_width(card_avail_w);

                                                    // 1) Header Row: App Icon + Title/Status + Action Button on the right
                                                    ui.horizontal(|ui| {
                                                        let (icon_r, _) = ui.allocate_exact_size(
                                                            Vec2::splat(44.0),
                                                            Sense::hover(),
                                                        );
                                                        if let Some(ref logo) =
                                                            self.app_logo_texture
                                                        {
                                                            ui.painter().image(
                                                                logo.id(),
                                                                icon_r,
                                                                Rect::from_min_max(
                                                                    Pos2::ZERO,
                                                                    Pos2::new(1.0, 1.0),
                                                                ),
                                                                Color32::WHITE,
                                                            );
                                                        } else {
                                                            ui.painter().rect_filled(
                                                                icon_r,
                                                                Rounding::same(11.0),
                                                                pal.soft_tint(pal.primary),
                                                            );
                                                            draw_lucide_icon(
                                                                ui.painter(),
                                                                icon_r.center(),
                                                                lucide::SPARKLES,
                                                                20.0,
                                                                pal.primary_hover,
                                                            );
                                                        }

                                                        let has_dl_update = info_opt.as_ref().is_some_and(|info| {
                                                            info.has_update
                                                                && info.download_url.is_some()
                                                                && info.asset_name.is_some()
                                                        });
                                                        let right_btn_label = if has_dl_update {
                                                            if self.update_downloading {
                                                                tr(en, "Đang cập nhật…", "Updating…")
                                                                    .to_string()
                                                            } else if let Some(ref info) = info_opt {
                                                                if en {
                                                                    format!(
                                                                        "Update v{}",
                                                                        info.latest_version
                                                                    )
                                                                } else {
                                                                    format!(
                                                                        "Cập nhật v{}",
                                                                        info.latest_version
                                                                    )
                                                                }
                                                            } else {
                                                                tr(en, "Cập nhật", "Update")
                                                                    .to_string()
                                                            }
                                                        } else if self.update_checking {
                                                            tr(en, "Đang kiểm tra…", "Checking…")
                                                                .to_string()
                                                        } else {
                                                            format!(
                                                                "{} {}",
                                                                lucide::REFRESH,
                                                                tr(en, "Kiểm tra cập nhật", "Check for updates")
                                                            )
                                                        };
                                                        let right_btn_w = ui
                                                            .fonts(|f| {
                                                                f.layout_no_wrap(
                                                                    right_btn_label.clone(),
                                                                    FontId::proportional(12.5),
                                                                    pal.text_primary,
                                                                )
                                                                .size()
                                                                .x
                                                            })
                                                            .ceil()
                                                            + 28.0;
                                                        let right_btn_w = right_btn_w.max(146.0);
                                                        let left_col_w = (ui.available_width()
                                                            - right_btn_w
                                                            - 18.0)
                                                            .max(120.0);

                                                        ui.add_space(6.0);
                                                        ui.allocate_ui_with_layout(
                                                            Vec2::new(left_col_w, 0.0),
                                                            Layout::top_down(Align::LEFT),
                                                            |ui| {
                                                                ui.set_max_width(left_col_w);
                                                                ui.horizontal(|ui| {
                                                                    ui.label(
                                                                        RichText::new("ctdozlite")
                                                                            .size(15.0)
                                                                            .color(pal.text_primary)
                                                                            .strong(),
                                                                    );
                                                                    egui::Frame::none()
                                                                        .fill(pal.soft_tint(pal.primary))
                                                                        .stroke(Stroke::new(1.0_f32, pal.soft_stroke(pal.primary)))
                                                                        .rounding(Rounding::same(6.0))
                                                                        .inner_margin(
                                                                            Margin::symmetric(7.0, 2.0),
                                                                        )
                                                                        .show(ui, |ui| {
                                                                            ui.label(
                                                                                RichText::new(format!(
                                                                                    "v{cur_ver}"
                                                                                ))
                                                                                .size(11.2)
                                                                                .color(
                                                                                    pal.primary_hover,
                                                                                )
                                                                                .strong(),
                                                                            );
                                                                        });
                                                                });
                                                                ui.add_space(2.0);
                                                                let sub_txt = if self.update_checking {
                                                                    tr(en, "Đang kiểm tra bản cập nhật mới…", "Checking for updates…")
                                                                        .to_string()
                                                                } else if let Some(ref info) = info_opt
                                                                {
                                                                    if info.has_update {
                                                                        let mb = (info.asset_size
                                                                            as f64)
                                                                            / (1024.0 * 1024.0);
                                                                        if mb > 0.1 {
                                                                            if en {
                                                                                format!(
                                                                                    "Update available: v{} ({mb:.1} MB)",
                                                                                    info.latest_version
                                                                                )
                                                                            } else {
                                                                                format!(
                                                                                    "Đã có bản cập nhật mới v{} ({mb:.1} MB)",
                                                                                    info.latest_version
                                                                                )
                                                                            }
                                                                        } else if en {
                                                                            format!(
                                                                                "Update available: v{}",
                                                                                info.latest_version
                                                                            )
                                                                        } else {
                                                                            format!(
                                                                                "Đã có bản cập nhật mới v{}",
                                                                                info.latest_version
                                                                            )
                                                                        }
                                                                    } else {
                                                                        tr(en, "Bạn đang sử dụng phiên bản mới nhất", "You are using the latest version")
                                                                            .to_string()
                                                                    }
                                                                } else {
                                                                    tr(en, "Tự động kiểm tra và nhận bản cập nhật mới", "Automatically check for and download updates")
                                                                        .to_string()
                                                                };
                                                                let sub_col = if has_update {
                                                                    pal.accent_online
                                                                } else {
                                                                    pal.text_secondary
                                                                };
                                                                ui.add(
                                                                    egui::Label::new(
                                                                        RichText::new(sub_txt)
                                                                            .size(12.2)
                                                                            .color(sub_col),
                                                                    )
                                                                    .wrap(),
                                                                );
                                                            },
                                                        );

                                                        ui.with_layout(
                                                            Layout::right_to_left(Align::Center),
                                                            |ui| {
                                                                if let Some(ref info) = info_opt {
                                                                    if info.has_update {
                                                                        if let (
                                                                            Some(dl_url),
                                                                            Some(asset_name),
                                                                        ) = (
                                                                            info.download_url
                                                                                .clone(),
                                                                            info.asset_name.clone(),
                                                                        ) {
                                                                            let upd_btn =
                                                                                egui::Button::new(
                                                                                    RichText::new(
                                                                                        right_btn_label.clone(),
                                                                                    )
                                                                                    .size(12.5)
                                                                                    .color(
                                                                                        pal.primary_fg,
                                                                                    )
                                                                                    .strong(),
                                                                                )
                                                                                .wrap_mode(egui::TextWrapMode::Extend)
                                                                                .fill(
                                                                                    pal.accent_online,
                                                                                )
                                                                                .stroke(Stroke::NONE)
                                                                                .rounding(
                                                                                    Rounding::same(
                                                                                        7.0,
                                                                                    ),
                                                                                )
                                                                                .min_size(
                                                                                    Vec2::new(
                                                                                        right_btn_w, 30.0,
                                                                                    ),
                                                                                );
                                                                            if ui
                                                                                .add_enabled(
                                                                                    !self.update_downloading,
                                                                                    upd_btn,
                                                                                )
                                                                                .on_hover_cursor(
                                                                                    CursorIcon::PointingHand,
                                                                                )
                                                                                .clicked()
                                                                            {
                                                                                self.update_downloading =
                                                                                    true;
                                                                                self.update_progress =
                                                                                    Some((
                                                                                        0,
                                                                                        info.asset_size,
                                                                                    ));
                                                                                if let Some(tx) =
                                                                                    WORKER_TX.get()
                                                                                {
                                                                                    let _ = tx.send(
                                                                                        WorkerCmd::DownloadAndApplyUpdate {
                                                                                            download_url: dl_url,
                                                                                            asset_name,
                                                                                            target_version: info.latest_version.clone(),
                                                                                            expected_sha256: info.expected_sha256.clone(),
                                                                                        },
                                                                                    );
                                                                                }
                                                                            }
                                                                            return;
                                                                        }
                                                                    }
                                                                }

                                                                let chk_btn = egui::Button::new(
                                                                    RichText::new(right_btn_label)
                                                                        .size(12.5)
                                                                        .color(pal.text_primary),
                                                                )
                                                                .wrap_mode(egui::TextWrapMode::Extend)
                                                                .fill(settings_btn_fill_secondary(pal))
                                                                .stroke(Stroke::new(
                                                                    1.0_f32, pal.border,
                                                                ))
                                                                .rounding(Rounding::same(7.0))
                                                                .min_size(Vec2::new(right_btn_w, 30.0));
                                                                if ui
                                                                    .add_enabled(
                                                                        !self.update_checking
                                                                            && !self
                                                                                .update_downloading,
                                                                        chk_btn,
                                                                    )
                                                                    .on_hover_cursor(
                                                                        CursorIcon::PointingHand,
                                                                    )
                                                                    .clicked()
                                                                {
                                                                    self.update_checking = true;
                                                                    self.update_status.clear();
                                                                    if let Some(tx) =
                                                                        WORKER_TX.get()
                                                                    {
                                                                        let _ = tx.send(
                                                                            WorkerCmd::CheckForUpdates {
                                                                                silent: false,
                                                                            },
                                                                        );
                                                                    }
                                                                }
                                                            },
                                                        );
                                                    });

                                                    if self.update_downloading {
                                                        ui.add_space(12.0);
                                                        let (dl_bytes, tot_bytes) =
                                                            self.update_progress.unwrap_or((0, 0));
                                                        let frac = if tot_bytes > 0 {
                                                            (dl_bytes as f32 / tot_bytes as f32)
                                                                .clamp(0.0, 1.0)
                                                        } else {
                                                            0.35
                                                        };
                                                        let dl_mb =
                                                            dl_bytes as f64 / (1024.0 * 1024.0);
                                                        let tot_mb =
                                                            tot_bytes as f64 / (1024.0 * 1024.0);
                                                        let p_txt = if tot_bytes > 0 {
                                                            if en {
                                                                format!(
                                                                    "Downloading update: {dl_mb:.1} / {tot_mb:.1} MB ({:.0}%)",
                                                                    frac * 100.0
                                                                )
                                                            } else {
                                                                format!(
                                                                    "Đang tải gói cập nhật: {dl_mb:.1} / {tot_mb:.1} MB ({:.0}%)",
                                                                    frac * 100.0
                                                                )
                                                            }
                                                        } else if en {
                                                            format!(
                                                                "Downloading update: {dl_mb:.1} MB…"
                                                            )
                                                        } else {
                                                            format!(
                                                                "Đang tải gói cập nhật: {dl_mb:.1} MB…"
                                                            )
                                                        };
                                                        ui.add(
                                                            egui::ProgressBar::new(frac)
                                                                .text(p_txt)
                                                                .animate(true),
                                                        );
                                                        ui.add_space(4.0);
                                                        ui.label(
                                                            RichText::new(tr(
                                                                en,
                                                                "Ứng dụng sẽ tự động cập nhật và khởi động lại sau khi tải xong.",
                                                                "The app will automatically update and restart after downloading.",
                                                            ))
                                                            .size(11.2)
                                                            .color(pal.text_muted),
                                                        );
                                                    } else if self
                                                        .update_status
                                                        .starts_with("Lỗi")
                                                        || self.update_status.starts_with("Error")
                                                        || self.update_status.starts_with("⚠️")
                                                    {
                                                        ui.add_space(10.0);
                                                        ui.label(
                                                            RichText::new(&self.update_status)
                                                                .size(12.0)
                                                                .color(pal.danger),
                                                        );
                                                    }

                                                    // 3) Concise Changelog Summary (bullet items only, no images/tables)
                                                    if let Some(ref info) = info_opt {
                                                        let bullets = extract_concise_changelog(
                                                            &info.release_notes,
                                                        );
                                                        if !bullets.is_empty() {
                                                            ui.add_space(12.0);
                                                            egui::Frame::none()
                                                                .fill(pal.bg_input)
                                                                .stroke(Stroke::new(
                                                                    1.0_f32, pal.border,
                                                                ))
                                                                .rounding(Rounding::same(8.0))
                                                                .inner_margin(Margin::symmetric(
                                                                    14.0, 10.0,
                                                                ))
                                                                .show(ui, |ui| {
                                                                    ui.set_min_width(
                                                                        card_avail_w - 28.0,
                                                                    );
                                                                    ui.set_max_width(
                                                                        card_avail_w - 28.0,
                                                                    );
                                                                    let hdr = if en {
                                                                        format!(
                                                                            "Release notes for v{}:",
                                                                            info.latest_version
                                                                        )
                                                                    } else {
                                                                        format!(
                                                                            "Thông tin bản cập nhật v{}:",
                                                                            info.latest_version
                                                                        )
                                                                    };
                                                                    ui.label(
                                                                        RichText::new(hdr)
                                                                            .size(12.2)
                                                                            .color(pal.text_primary)
                                                                            .strong(),
                                                                    );
                                                                    ui.add_space(4.0);
                                                                    for b in bullets.iter().take(16)
                                                                    {
                                                                        if let Some(e) = render_markdown_bullet_line(
                                                                            ui,
                                                                            b,
                                                                            11.8,
                                                                            pal.primary_hover,
                                                                            pal.text_secondary,
                                                                            pal,
                                                                        ) {
                                                                            self.show_toast(if en {
                                                                                format!("Error: {e}")
                                                                            } else {
                                                                                format!("Lỗi: {e}")
                                                                            });
                                                                        }
                                                                        ui.add_space(3.0);
                                                                    }
                                                                });
                                                        }

                                                        ui.add_space(10.0);
                                                        ui.horizontal(|ui| {
                                                            if !info.published_at.is_empty() {
                                                                let pub_lbl = if en {
                                                                    format!("Released: {}", info.published_at)
                                                                } else {
                                                                    format!("Phát hành: {}", info.published_at)
                                                                };
                                                                ui.label(
                                                                    RichText::new(pub_lbl)
                                                                        .size(11.2)
                                                                        .color(pal.text_muted),
                                                                );
                                                            }
                                                            ui.with_layout(
                                                                Layout::right_to_left(
                                                                    Align::Center,
                                                                ),
                                                                |ui| {
                                                                    let link_resp = ui.add(
                                                                        egui::Label::new(
                                                                            RichText::new(format!(
                                                                                "{} {}",
                                                                                tr(en, "Chi tiết bản phát hành", "Release details"),
                                                                                lucide::EXTERNAL_LINK
                                                                            ))
                                                                            .size(11.5)
                                                                            .color(
                                                                                pal.primary_hover,
                                                                            ),
                                                                        )
                                                                        .sense(Sense::click()),
                                                                    );
                                                                    if link_resp
                                                                        .on_hover_cursor(
                                                                            CursorIcon::PointingHand,
                                                                        )
                                                                        .clicked()
                                                                    {
                                                                        if let Err(e) = open_external_url(&info.html_url) {
                                                                            self.show_toast(if en {
                                                                                format!("Error: {e}")
                                                                            } else {
                                                                                format!("Lỗi: {e}")
                                                                            });
                                                                        }
                                                                    }
                                                                },
                                                            );
                                                        });
                                                    }
                                                });
                                        }
                                            }
                                        });
                                    });
                            });
                        });
                let min_r = ui.min_rect();
                let border_rect =
                    min_r.union(Rect::from_min_size(min_r.min, Vec2::new(win_w, win_h)));
                paint_rounded_frame_border(
                    ui,
                    border_rect,
                    Rounding::same(SETTINGS_MODAL_RADIUS),
                    Stroke::new(SETTINGS_MODAL_BORDER_WIDTH, pal.border),
                );
            });

        if do_logout {
            // Issue #130: Ask for confirmation before logging out.
            self.settings_modal_open = false;
            self.logout_confirm_open = true;
        }
        if lock_now_requested
            && self.app_lock_config.enabled
            && (self.is_logged_in || crate::account_manager::has_any_saved_credentials())
        {
            self.settings_modal_open = false;
            self.lock_now(ctx);
        }
        if let Some(target) = switch_to_uin {
            self.settings_modal_open = false;
            // Lưu note pending của acc A vào đúng DB A trước khi worker snapshot/switch.
            self.flush_group_note_pending();
            if let Some(tx) = WORKER_TX.get() {
                let _ = tx.send(WorkerCmd::SwitchAccount { target_uin: target });
            }
        }
        if add_new_account {
            self.settings_modal_open = false;
            self.begin_add_account();
        }
        let en = self.is_en();
        if theme_switched {
            self.theme_dirty = true;
            self.settings.save();
            self.show_toast(if self.dark_mode {
                tr(en, "Đã chuyển sang giao diện Tối", "Switched to Dark theme")
            } else {
                tr(en, "Đã chuyển sang giao diện Sáng", "Switched to Light theme")
            });
        }
        if trigger_sync {
            let threads: Vec<(String, String, bool)> = self
                .threads
                .iter()
                .filter(|t| t.is_group || self.is_thread_cloud(t))
                .map(|t| (t.id.clone(), t.name.clone(), t.is_group))
                .collect();
            let n = threads.len();
            self.syncing_history = true;
            if let Some(tx) = WORKER_TX.get() {
                let _ = tx.send(WorkerCmd::SyncHistory { threads });
            }
            self.show_toast(if en {
                format!("Starting history sync for {n} group/Cloud chats…")
            } else {
                format!("Bắt đầu đồng bộ lịch sử {n} hội thoại nhóm/Cloud…")
            });
        }
        if trigger_phone_sync {
            self.phone_sync_progress = 0.05;
            self.phone_sync_status = tr(
                en,
                "📲 Đang gửi yêu cầu đồng bộ tin nhắn tới điện thoại…",
                "📲 Sending message sync request to your phone…",
            )
            .into();
            let threads = self.threads.clone();
            if let Some(tx) = WORKER_TX.get() {
                let _ = tx.send(WorkerCmd::SyncPhoneMessages {
                    threads,
                    mode: crate::history_sync::PhoneSyncMode::ManualPhonePrompt,
                });
            }
            self.show_toast(tr(
                en,
                "📲 Đang yêu cầu đồng bộ tin nhắn từ điện thoại…",
                "📲 Requesting message sync from your phone…",
            ));
            ctx.request_repaint();
        }
        if apply_proxy_now {
            let proxy_url = self.settings.proxy_url.trim().to_string();
            if let Some(tx) = WORKER_TX.get() {
                let _ = tx.send(WorkerCmd::SetProxy { proxy_url });
            }
        }
        if clear_proxy_now {
            self.settings.proxy_url.clear();
            self.settings.save();
            if let Some(tx) = WORKER_TX.get() {
                let _ = tx.send(WorkerCmd::SetProxy {
                    proxy_url: String::new(),
                });
            }
        }
        if spawn_multi_zalo {
            let profile = self.settings.multi_profile_name.trim().to_string();
            if profile.is_empty() {
                self.show_toast(tr(
                    en,
                    "⚠️ Vui lòng nhập tên Profile (ví dụ: acc2)",
                    "⚠️ Please enter a profile name (e.g. acc2)",
                ));
            } else if let Ok(exe) = std::env::current_exe() {
                let mut cmd = std::process::Command::new(exe);
                cmd.arg("--gui").arg("--profile").arg(&profile);
                if !self.settings.proxy_url.trim().is_empty() {
                    cmd.env("CTDOZLITE_PROXY", self.settings.proxy_url.trim());
                }
                match cmd.spawn() {
                    Ok(_) => {
                        self.settings.save();
                        self.show_toast(if en {
                            format!("🚀 Opened new Zalo window (Profile: {profile})")
                        } else {
                            format!("🚀 Đã mở cửa sổ Zalo mới (Profile: {profile})")
                        });
                    }
                    Err(e) => {
                        self.show_toast(if en {
                            format!("⚠️ Failed to open new window: {e}")
                        } else {
                            format!("⚠️ Không mở được cửa sổ mới: {e}")
                        });
                    }
                }
            }
        }
        if pick_dl_dir {
            if let Some(tx) = WORKER_TX.get() {
                let _ = tx.send(WorkerCmd::PickDownloadDir);
            }
            self.show_toast(tr(
                en,
                "⏳ Đang mở hộp chọn thư mục…",
                "⏳ Opening folder picker…",
            ));
        }
        if open_dl_dir {
            let p = std::path::PathBuf::from(&self.settings.download_dir);
            crate::storage_manager::open_in_file_manager(&p);
        }
        if pick_storage_root {
            if let Some(tx) = WORKER_TX.get() {
                let _ = tx.send(WorkerCmd::PickAndRelocateStorageRoot);
            }
            self.show_toast(tr(
                en,
                "⏳ Đang chọn và di chuyển thư mục lưu trữ…",
                "⏳ Selecting and relocating storage folder…",
            ));
        }
        if clear_cache_now {
            let freed = crate::storage_manager::clear_all_caches();
            crate::storage_manager::trigger_scan();
            let freed_str = crate::storage_manager::format_bytes(freed);
            self.show_toast(if en {
                format!("🗑 Cache cleared (freed {freed_str})")
            } else {
                format!("🗑 Đã dọn bộ nhớ đệm (giải phóng {freed_str})")
            });
        }
        if let Some(dir) = open_storage_dir {
            crate::storage_manager::open_in_file_manager(&dir);
        }

        if trigger_zalo_pc_migrate && !self.zalo_pc_migrating {
            self.zalo_pc_migrating = true;
            self.zalo_pc_migrate_status = tr(
                en,
                "⏳ Đang quét và di chuyển dữ liệu từ Zalo PC…",
                "⏳ Scanning and migrating data from Zalo PC…",
            )
            .into();
            if let Some(tx) = WORKER_TX.get() {
                let _ = tx.send(WorkerCmd::MigrateFromZaloPc {
                    account_uin: self.user_uin.clone(),
                    db_path: crate::store::db_path_for_account(&self.user_uin),
                    copy_received_files: self.zalo_pc_copy_files,
                });
            }
            self.show_toast(tr(
                en,
                "⏳ Đang di chuyển dữ liệu từ Zalo PC…",
                "⏳ Migrating data from Zalo PC…",
            ));
        }

        if pick_migrate_file {
            if let Some(tx) = WORKER_TX.get() {
                let _ = tx.send(WorkerCmd::PickAndImportHistory {
                    pick_folder: false,
                    db_path: crate::store::db_path_for_account(&self.user_uin),
                    account_uin: self.user_uin.clone(),
                });
            }
            self.show_toast(tr(
                en,
                "⏳ Đang chọn và nhập tệp lịch sử…",
                "⏳ Selecting and importing history file…",
            ));
        }

        if pick_migrate_dir {
            if let Some(tx) = WORKER_TX.get() {
                let _ = tx.send(WorkerCmd::PickAndImportHistory {
                    pick_folder: true,
                    db_path: crate::store::db_path_for_account(&self.user_uin),
                    account_uin: self.user_uin.clone(),
                });
            }
            self.show_toast(tr(
                en,
                "⏳ Đang chọn và nhập thư mục lịch sử…",
                "⏳ Selecting and importing history folder…",
            ));
        }
        if export_theme_tpl {
            match ThemePalette::export_template("theme.json") {
                Ok(_) => self.show_toast(tr(
                    en,
                    "Đã xuất mẫu theme.json tại thư mục ứng dụng",
                    "Exported theme.json template to app folder",
                )),
                Err(e) => self.show_toast(if en {
                    format!("Error exporting theme.json: {e}")
                } else {
                    format!("Lỗi xuất theme.json: {e}")
                }),
            }
        }
        if reload_theme_json {
            self.theme_dirty = true;
            self.show_toast(tr(
                en,
                "Đã áp dụng lại bảng màu từ theme.json",
                "Reloaded palette from theme.json",
            ));
        }
        if export_sticker_tpl {
            match export_custom_stickers_template("custom_stickers.json") {
                Ok(_) => self.show_toast(tr(
                    en,
                    "Đã xuất mẫu custom_stickers.json tại thư mục ứng dụng",
                    "Exported custom_stickers.json template to app folder",
                )),
                Err(e) => self.show_toast(if en {
                    format!("Error exporting custom_stickers.json: {e}")
                } else {
                    format!("Lỗi xuất custom_stickers.json: {e}")
                }),
            }
        }
        if reload_sticker_json {
            let n = self.reload_custom_sticker_packs();
            self.show_toast(if en {
                format!("Loaded {n} custom sticker pack(s) from custom_stickers.json")
            } else {
                format!("Đã nạp {n} bộ Sticker Pack tùy chỉnh từ custom_stickers.json")
            });
        }
        if export_autoreply_tpl {
            let mut rules = crate::api_mcp::load_autoreply_rules();
            if rules.is_empty() {
                rules.push(crate::api_mcp::AutoReplyRule {
                    id: "default_busy".into(),
                    keyword: "/busy".into(),
                    match_mode: "contains".into(),
                    reply_text: tr(
                        en,
                        "Hiện mình đang bận, mình sẽ phản hồi sớm nhé!",
                        "I'm currently busy and will reply soon!",
                    )
                    .into(),
                    enabled: false,
                    scope: "direct".into(),
                });
            }
            let _ = crate::api_mcp::save_autoreply_rules(&rules);
            self.show_toast(tr(
                en,
                "Đã lưu cấu hình mẫu autoreply_rules.json",
                "Saved sample autoreply_rules.json template",
            ));
        }

        if !open {
            self.settings_modal_open = false;
            self.settings.save();
        }
        if !self.settings_modal_open || self.settings_tab != SettingsTab::Privacy {
            self.app_lock_ui.reset_settings_drafts();
        }
    }
}

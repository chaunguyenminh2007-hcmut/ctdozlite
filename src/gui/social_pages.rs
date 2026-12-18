use super::*;

impl ZaloGuiApp {
    pub(super) fn render_contacts_page(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        let en = self.is_en();
        let rail_w = crate::gui::layout::compute_social_rail_width(ctx.screen_rect().width());

        let render_contacts_search = |this: &mut Self, ui: &mut egui::Ui, box_w: f32| {
            let (sbox_rect, _) =
                ui.allocate_exact_size(Vec2::new(box_w.max(120.0), 32.0), Sense::hover());
            let has_q = !this.contacts_search_query.is_empty();
            ui.painter()
                .rect_filled(sbox_rect, Rounding::same(8.0), pal.bg_input);
            ui.painter().rect_stroke(
                sbox_rect,
                Rounding::same(8.0),
                Stroke::new(
                    1.0_f32,
                    if has_q {
                        pal.primary.linear_multiply(0.65)
                    } else {
                        pal.border
                    },
                ),
            );
            draw_icon_search(
                ui.painter(),
                Pos2::new(sbox_rect.left() + 15.0, sbox_rect.center().y),
                13.5,
                if has_q {
                    pal.primary_hover
                } else {
                    pal.text_muted
                },
            );
            let edit_min_x = sbox_rect.left() + 28.0;
            let edit_max_x = (sbox_rect.right() - 8.0).max(edit_min_x + 24.0);
            let edit_rect = Rect::from_min_max(
                Pos2::new(edit_min_x, sbox_rect.top() + 4.0),
                Pos2::new(edit_max_x, sbox_rect.bottom() - 4.0),
            );
            let mut edit_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(edit_rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            edit_ui.set_clip_rect(edit_rect.intersect(ui.clip_rect()));
            edit_ui.add(
                egui::TextEdit::singleline(&mut this.contacts_search_query)
                    .id(Id::new("contacts_sidebar_search"))
                    .frame(false)
                    .clip_text(true)
                    .hint_text(crate::gui::theme::tr(
                        en,
                        "Tìm kiếm danh bạ…",
                        "Search contacts…",
                    ))
                    .desired_width(edit_rect.width()),
            );
        };

        let contacts_nav_items = [
            (
                ContactsSubTab::Friends,
                lucide::USER,
                crate::gui::theme::tr(en, "Danh sách bạn bè", "Friends list"),
            ),
            (
                ContactsSubTab::Groups,
                lucide::USERS,
                crate::gui::theme::tr(
                    en,
                    "Danh sách nhóm và cộng đồng",
                    "Groups and communities",
                ),
            ),
            (
                ContactsSubTab::FriendRequests,
                lucide::USER_PLUS,
                crate::gui::theme::tr(en, "Lời mời kết bạn", "Friend requests"),
            ),
            (
                ContactsSubTab::GroupInvites,
                lucide::USERS,
                crate::gui::theme::tr(
                    en,
                    "Lời mời vào nhóm và cộng đồng",
                    "Group and community invites",
                ),
            ),
        ];

        // 1. Left Contacts Menu Sidebar (responsive: collapses to a compact top strip below 680px)
        if let Some(rw) = rail_w {
            egui::SidePanel::left("contacts_left_sidebar")
                .resizable(false)
                .exact_width(rw)
                .frame(
                    egui::Frame::none()
                        .fill(pal.bg_sidebar)
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .inner_margin(Margin::symmetric(12.0, 14.0)),
                )
                .show(ctx, |ui| {
                    // Search bar + Add friend / Create group buttons (matching Chat Sidebar header)
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let sbox_w = (ui.available_width() - 74.0).max(110.0);
                        render_contacts_search(self, ui, sbox_w);

                        let (add_r, add_resp) =
                            ui.allocate_exact_size(Vec2::new(31.0, 32.0), Sense::click());
                        if add_resp.hovered() {
                            ui.painter()
                                .rect_filled(add_r, Rounding::same(7.0), pal.bg_hover);
                        }
                        draw_icon_user_plus(
                            ui.painter(),
                            add_r.center(),
                            16.5,
                            if add_resp.hovered() {
                                pal.primary_hover
                            } else {
                                pal.text_secondary
                            },
                        );
                        let add_lbl = crate::gui::theme::tr(
                            en,
                            "Thêm bạn qua số điện thoại",
                            "Add friend by phone number",
                        );
                        let add_resp = add_resp
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(add_lbl);
                        let (_, add_act) = crate::gui::theme::a11y_button(
                            ui,
                            add_resp,
                            add_lbl,
                            true,
                            pal,
                            Rounding::same(7.0),
                            false,
                        );
                        if add_act {
                            self.phone_modal_open = true;
                        }

                        let (grp_r, grp_resp) =
                            ui.allocate_exact_size(Vec2::new(31.0, 32.0), Sense::click());
                        if grp_resp.hovered() {
                            ui.painter()
                                .rect_filled(grp_r, Rounding::same(7.0), pal.bg_hover);
                        }
                        draw_icon_contacts(
                            ui.painter(),
                            grp_r.center(),
                            16.5,
                            if grp_resp.hovered() {
                                pal.primary_hover
                            } else {
                                pal.text_secondary
                            },
                        );
                        let grp_lbl = crate::gui::theme::tr(
                            en,
                            "Danh sách nhóm và cộng đồng",
                            "Groups and communities",
                        );
                        let grp_resp = grp_resp
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(grp_lbl);
                        let (_, grp_act) = crate::gui::theme::a11y_button(
                            ui,
                            grp_resp,
                            grp_lbl,
                            true,
                            pal,
                            Rounding::same(7.0),
                            false,
                        );
                        if grp_act {
                            self.contacts_sub_tab = ContactsSubTab::Groups;
                        }
                    });

                    ui.add_space(12.0);

                    let active_row_bg = if pal.is_dark {
                        Color32::from_rgb(28, 56, 98)
                    } else {
                        pal.bg_selected
                    };

                    for (tab, icon, label) in contacts_nav_items {
                        let active = self.contacts_sub_tab == tab;
                        let (row_r, row_resp) = ui
                            .allocate_exact_size(Vec2::new(ui.available_width(), 44.0), Sense::click());
                        if active {
                            ui.painter()
                                .rect_filled(row_r, Rounding::same(8.0), active_row_bg);
                        } else if row_resp.hovered() {
                            ui.painter()
                                .rect_filled(row_r, Rounding::same(8.0), pal.bg_hover);
                        }
                        let icon_col = if active {
                            if pal.is_dark {
                                Color32::WHITE
                            } else {
                                pal.primary_hover
                            }
                        } else {
                            pal.text_secondary
                        };
                        let text_col = if active {
                            if pal.is_dark {
                                Color32::WHITE
                            } else {
                                pal.text_primary
                            }
                        } else {
                            pal.text_primary
                        };
                        draw_lucide_icon(
                            ui.painter(),
                            Pos2::new(row_r.left() + 20.0, row_r.center().y),
                            icon,
                            17.0,
                            icon_col,
                        );
                        ui.painter().text(
                            Pos2::new(row_r.left() + 44.0, row_r.center().y),
                            egui::Align2::LEFT_CENTER,
                            label,
                            FontId::proportional(13.5),
                            text_col,
                        );
                        let row_resp = row_resp.on_hover_cursor(CursorIcon::PointingHand);
                        let (_, row_act) = crate::gui::theme::a11y_tab(
                            ui,
                            row_resp,
                            label,
                            active,
                            true,
                            pal,
                            Rounding::same(8.0),
                        );
                        if row_act {
                            self.contacts_sub_tab = tab;
                        }
                        ui.add_space(4.0);
                    }
                });
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(pal.bg_chat_canvas))
            .show(ctx, |ui| {
                let (header_icon, header_title) = match self.contacts_sub_tab {
                    ContactsSubTab::Friends => (
                        lucide::USER,
                        crate::gui::theme::tr(en, "Danh sách bạn bè", "Friends list"),
                    ),
                    ContactsSubTab::Groups => (
                        lucide::USERS,
                        crate::gui::theme::tr(
                            en,
                            "Danh sách nhóm và cộng đồng",
                            "Groups and communities",
                        ),
                    ),
                    ContactsSubTab::FriendRequests => (
                        lucide::USER_PLUS,
                        crate::gui::theme::tr(en, "Lời mời kết bạn", "Friend requests"),
                    ),
                    ContactsSubTab::GroupInvites => (
                        lucide::USERS,
                        crate::gui::theme::tr(
                            en,
                            "Lời mời vào nhóm và cộng đồng",
                            "Group and community invites",
                        ),
                    ),
                };

                // Full-width Top Header Bar (stretches 100% across CentralPanel)
                let (hdr_rect, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 56.0), Sense::hover());
                ui.painter()
                    .rect_filled(hdr_rect, Rounding::ZERO, pal.bg_sidebar);
                ui.painter().line_segment(
                    [hdr_rect.left_bottom(), hdr_rect.right_bottom()],
                    Stroke::new(1.0_f32, pal.border),
                );
                draw_lucide_icon(
                    ui.painter(),
                    Pos2::new(hdr_rect.left() + 30.0, hdr_rect.center().y),
                    header_icon,
                    18.5,
                    pal.text_primary,
                );
                ui.painter().text(
                    Pos2::new(hdr_rect.left() + 54.0, hdr_rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    header_title,
                    FontId::proportional(15.5),
                    pal.text_primary,
                );

                if rail_w.is_none() {
                    egui::Frame::none()
                        .fill(pal.bg_sidebar)
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .inner_margin(Margin::symmetric(12.0, 8.0))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                                let cw = ui.available_width();
                                render_contacts_search(self, ui, (cw - 80.0).max(140.0));
                                if crate::gui::theme::a11y_compact_button(
                                    ui,
                                    lucide::USER_PLUS,
                                    crate::gui::theme::tr(
                                        en,
                                        "Tìm qua SĐT",
                                        "Find by phone",
                                    ),
                                    crate::gui::theme::MIN_HIT_TARGET,
                                )
                                .clicked()
                                {
                                    self.phone_modal_open = true;
                                }
                            });
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                                for (tab, _, label) in contacts_nav_items {
                                    let active = self.contacts_sub_tab == tab;
                                    let pill = egui::Button::new(
                                        RichText::new(label)
                                            .size(12.0)
                                            .color(if active {
                                                pal.primary_fg
                                            } else {
                                                pal.text_primary
                                            }),
                                    )
                                    .fill(if active { pal.primary } else { pal.bg_elevated })
                                    .rounding(Rounding::same(8.0))
                                    .min_size(Vec2::new(68.0, 28.0));
                                    let resp = ui.add(pill).on_hover_cursor(CursorIcon::PointingHand);
                                    let (_, act) = crate::gui::theme::a11y_tab(
                                        ui,
                                        resp,
                                        label,
                                        active,
                                        true,
                                        pal,
                                        Rounding::same(8.0),
                                    );
                                    if act {
                                        self.contacts_sub_tab = tab;
                                    }
                                }
                            });
                        });
                }

                let mut open_thread_id: Option<(String, bool)> = None;
                let mut view_timeline_uid: Option<(String, String, Option<String>)> = None;
                let mut toggle_pin_action: Option<(String, bool, bool)> = None;
                let mut open_phone_modal = false;

                egui::ScrollArea::vertical()
                    .id_salt(("contacts_main_scroll", self.contacts_sub_tab as u8))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let pad_x = if rail_w.is_none() { 12.0 } else { 24.0 };
                        egui::Frame::none()
                            .inner_margin(Margin::symmetric(pad_x, 16.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                match self.contacts_sub_tab {
                                    ContactsSubTab::Friends | ContactsSubTab::Groups => {
                                        let want_group =
                                            self.contacts_sub_tab == ContactsSubTab::Groups;
                                        let items = crate::gui::compose_state::filter_and_sort_contact_threads(
                                            &self.threads,
                                            want_group,
                                            &self.friend_ids,
                                            &self.user_uin,
                                            &self.friend_status_map,
                                            &self.user_send2me_id,
                                            &self.user_online_map,
                                            &self.unread_counts,
                                            &self.contacts_search_query,
                                            self.contacts_sort_order,
                                            self.contacts_filter,
                                        );

                                        ui.label(
                                            RichText::new(if want_group {
                                                if en {
                                                    format!(
                                                        "Groups and communities ({})",
                                                        items.len()
                                                    )
                                                } else {
                                                    format!("Nhóm và cộng đồng ({})", items.len())
                                                }
                                            } else if en {
                                                format!("Confirmed friends ({})", items.len())
                                            } else {
                                                format!("Bạn bè ({})", items.len())
                                            })
                                            .size(13.5)
                                            .color(pal.text_primary)
                                            .strong(),
                                        );
                                        ui.add_space(10.0);

                                        egui::Frame::none()
                                            .fill(pal.bg_sidebar)
                                            .stroke(Stroke::new(1.0_f32, pal.border))
                                            .rounding(Rounding::same(10.0))
                                            .inner_margin(Margin::symmetric(16.0, 14.0))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                // Working Sort & Filter pills (single search lives in sidebar/top bar)
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                                                    let sort_lbl = match self.contacts_sort_order {
                                                        crate::gui::compose_state::ContactsSortOrder::NameAsc => {
                                                            crate::gui::theme::tr(en, "Tên (A–Z)", "Name (A–Z)")
                                                        }
                                                        crate::gui::compose_state::ContactsSortOrder::NameDesc => {
                                                            crate::gui::theme::tr(en, "Tên (Z–A)", "Name (Z–A)")
                                                        }
                                                        crate::gui::compose_state::ContactsSortOrder::RecentActivity => {
                                                            crate::gui::theme::tr(en, "Hoạt động gần đây", "Recent activity")
                                                        }
                                                    };
                                                    let sort_btn_txt = format!("{sort_lbl}  {}", lucide::CHEVRON_DOWN);
                                                    let sort_btn = egui::Button::new(
                                                        RichText::new(sort_btn_txt)
                                                            .size(12.2)
                                                            .color(pal.text_primary),
                                                    )
                                                    .fill(pal.bg_input)
                                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                                    .rounding(Rounding::same(8.0))
                                                    .min_size(Vec2::new(124.0, 32.0));
                                                    let sort_resp = ui
                                                        .add(sort_btn)
                                                        .on_hover_cursor(CursorIcon::PointingHand)
                                                        .on_hover_text(crate::gui::theme::tr(
                                                            en,
                                                            "Đổi thứ tự sắp xếp",
                                                            "Change sort order",
                                                        ));
                                                    let (_, sort_act) = crate::gui::theme::a11y_button(
                                                        ui,
                                                        sort_resp,
                                                        sort_lbl,
                                                        true,
                                                        pal,
                                                        Rounding::same(8.0),
                                                        false,
                                                    );
                                                    if sort_act {
                                                        self.contacts_sort_order = self.contacts_sort_order.cycle();
                                                    }

                                                    let filter_lbl = match self.contacts_filter {
                                                        crate::gui::compose_state::ContactsPresenceFilter::All => {
                                                            crate::gui::theme::tr(en, "Tất cả", "All")
                                                        }
                                                        crate::gui::compose_state::ContactsPresenceFilter::OnlineOnly => {
                                                            crate::gui::theme::tr(en, "Đang trực tuyến", "Online")
                                                        }
                                                        crate::gui::compose_state::ContactsPresenceFilter::UnreadOnly => {
                                                            crate::gui::theme::tr(en, "Chưa đọc", "Unread")
                                                        }
                                                    };
                                                    let filter_active = self.contacts_filter
                                                        != crate::gui::compose_state::ContactsPresenceFilter::All;
                                                    let filter_txt = format!(
                                                        "{}  {filter_lbl}  {}",
                                                        lucide::SLIDERS,
                                                        lucide::CHEVRON_DOWN
                                                    );
                                                    let filter_btn = egui::Button::new(
                                                        RichText::new(filter_txt)
                                                            .size(12.2)
                                                            .color(if filter_active {
                                                                pal.primary_hover
                                                            } else {
                                                                pal.text_primary
                                                            }),
                                                    )
                                                    .fill(if filter_active {
                                                        pal.soft_tint(pal.primary)
                                                    } else {
                                                        pal.bg_input
                                                    })
                                                    .stroke(Stroke::new(
                                                        1.0_f32,
                                                        if filter_active {
                                                            pal.soft_stroke(pal.primary)
                                                        } else {
                                                            pal.border
                                                        },
                                                    ))
                                                    .rounding(Rounding::same(8.0))
                                                    .min_size(Vec2::new(112.0, 32.0));
                                                    let filter_resp = ui
                                                        .add(filter_btn)
                                                        .on_hover_cursor(CursorIcon::PointingHand)
                                                        .on_hover_text(crate::gui::theme::tr(
                                                            en,
                                                            "Lọc danh sách liên hệ",
                                                            "Filter contacts list",
                                                        ));
                                                    let (_, filter_act) = crate::gui::theme::a11y_button(
                                                        ui,
                                                        filter_resp,
                                                        filter_lbl,
                                                        true,
                                                        pal,
                                                        Rounding::same(8.0),
                                                        false,
                                                    );
                                                    if filter_act {
                                                        self.contacts_filter = self.contacts_filter.cycle();
                                                    }

                                                    if filter_active || !self.contacts_search_query.trim().is_empty() {
                                                        if crate::gui::theme::a11y_compact_button(
                                                            ui,
                                                            crate::gui::theme::tr(en, "Đặt lại", "Reset"),
                                                            crate::gui::theme::tr(
                                                                en,
                                                                "Xóa lọc danh bạ",
                                                                "Reset contact filters",
                                                            ),
                                                            crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                                        )
                                                        .clicked()
                                                        {
                                                            self.contacts_filter =
                                                                crate::gui::compose_state::ContactsPresenceFilter::All;
                                                            self.contacts_search_query.clear();
                                                        }
                                                    }
                                                });

                                                ui.add_space(10.0);

                                                if items.is_empty() {
                                                    ui.vertical_centered(|ui| {
                                                        ui.add_space(20.0);
                                                        let empty_msg = if !self.friends_loaded && !want_group {
                                                            crate::gui::theme::tr(
                                                                en,
                                                                "Đang đồng bộ danh sách bạn bè…",
                                                                "Syncing confirmed friends list…",
                                                            )
                                                        } else if !self.contacts_search_query.trim().is_empty()
                                                            || self.contacts_filter
                                                                != crate::gui::compose_state::ContactsPresenceFilter::All
                                                        {
                                                            crate::gui::theme::tr(
                                                                en,
                                                                "Không có liên hệ nào khớp bộ lọc hiện tại.",
                                                                "No contacts match the active filter.",
                                                            )
                                                        } else if want_group {
                                                            crate::gui::theme::tr(
                                                                en,
                                                                "Chưa có nhóm nào trong danh bạ.",
                                                                "No groups loaded yet.",
                                                            )
                                                        } else {
                                                            crate::gui::theme::tr(
                                                                en,
                                                                "Chưa có bạn bè đã xác nhận.",
                                                                "No confirmed friends loaded yet.",
                                                            )
                                                        };
                                                        ui.label(
                                                            RichText::new(empty_msg)
                                                                .size(13.0)
                                                                .color(pal.text_muted),
                                                        );
                                                        ui.add_space(12.0);
                                                    });
                                                }

                                                let mut current_letter = String::new();
                                                for row in items {
                                                    let tid = row.id;
                                                    let tname = row.name;
                                                    let tava = row.avatar;
                                                    let is_grp = row.is_group;
                                                    let show_letters = !want_group
                                                        && self.contacts_sort_order
                                                            != crate::gui::compose_state::ContactsSortOrder::RecentActivity;
                                                    let first_ch = tname
                                                        .trim()
                                                        .chars()
                                                        .next()
                                                        .unwrap_or('#')
                                                        .to_uppercase()
                                                        .to_string();
                                                    if show_letters && first_ch != current_letter {
                                                        current_letter = first_ch.clone();
                                                        ui.add_space(10.0);
                                                        ui.label(
                                                            RichText::new(&current_letter)
                                                                .size(13.2)
                                                                .color(pal.text_secondary)
                                                                .strong(),
                                                        );
                                                        ui.add_space(4.0);
                                                    }

                                                    let row_w = ui.available_width();
                                                    let (r, _) = ui.allocate_exact_size(
                                                        Vec2::new(row_w, 60.0),
                                                        Sense::hover(),
                                                    );
                                                    let row_open_rect = Rect::from_min_max(
                                                        r.min,
                                                        Pos2::new(
                                                            (r.right() - 42.0).max(r.left() + 40.0),
                                                            r.bottom(),
                                                        ),
                                                    );
                                                    let row_resp = ui.interact(
                                                        row_open_rect,
                                                        Id::new(("contact_row_open", &tid)),
                                                        Sense::click(),
                                                    );
                                                    let menu_rect = Rect::from_center_size(
                                                        Pos2::new(r.right() - 18.0, r.center().y),
                                                        Vec2::splat(28.0),
                                                    );
                                                    let menu_btn_id = Id::new(("contact_row_menu_btn", &tid));
                                                    let menu_popup_id = Id::new(("contact_row_menu_popup", &tid));
                                                    let menu_resp = ui.interact(
                                                        menu_rect,
                                                        menu_btn_id,
                                                        Sense::click(),
                                                    );

                                                    if row_resp.hovered() || menu_resp.hovered() {
                                                        ui.painter().rect_filled(
                                                            r,
                                                            Rounding::same(8.0),
                                                            pal.bg_hover,
                                                        );
                                                    }
                                                    paint_user_avatar(
                                                        ui.painter(),
                                                        Pos2::new(r.left() + 26.0, r.center().y),
                                                        21.0,
                                                        &tname,
                                                        is_grp,
                                                        tava.as_deref(),
                                                        &self.sticker_textures,
                                                        &mut self.loading_stickers,
                                                    );
                                                    ui.painter().text(
                                                        Pos2::new(r.left() + 60.0, r.center().y),
                                                        egui::Align2::LEFT_CENTER,
                                                        truncate_chars(
                                                            &tname,
                                                            ((row_w - 110.0) / 8.0).max(12.0) as usize,
                                                        ),
                                                        FontId::proportional(14.2),
                                                        pal.text_primary,
                                                    );
                                                    if menu_resp.hovered() {
                                                        ui.painter().rect_filled(
                                                            menu_rect,
                                                            Rounding::same(6.0),
                                                            pal.bg_elevated,
                                                        );
                                                    }
                                                    ui.painter().text(
                                                        menu_rect.center(),
                                                        egui::Align2::CENTER_CENTER,
                                                        "•••",
                                                        FontId::proportional(13.0),
                                                        if menu_resp.hovered() {
                                                            pal.text_primary
                                                        } else {
                                                            pal.text_muted
                                                        },
                                                    );
                                                    ui.painter().line_segment(
                                                        [
                                                            Pos2::new(r.left() + 60.0, r.bottom()),
                                                            Pos2::new(r.right() - 8.0, r.bottom()),
                                                        ],
                                                        Stroke::new(
                                                            1.0_f32,
                                                            pal.border.linear_multiply(0.45),
                                                        ),
                                                    );

                                                    let row_resp = row_resp
                                                        .on_hover_cursor(CursorIcon::PointingHand)
                                                        .on_hover_text(crate::gui::theme::tr(
                                                            en,
                                                            "Bấm để mở cuộc trò chuyện",
                                                            "Click to open conversation",
                                                        ));
                                                    let (_, row_act) = crate::gui::theme::a11y_list_option(
                                                        ui,
                                                        row_resp.clone(),
                                                        &tname,
                                                        false,
                                                        pal,
                                                        Rounding::same(8.0),
                                                    );
                                                    let menu_a11y = if en {
                                                        format!("More actions for {tname}")
                                                    } else {
                                                        format!("Tùy chọn cho {tname}")
                                                    };
                                                    let menu_resp = menu_resp
                                                        .on_hover_cursor(CursorIcon::PointingHand)
                                                        .on_hover_text(&menu_a11y);
                                                    let (_, menu_act) = crate::gui::theme::a11y_button(
                                                        ui,
                                                        menu_resp.clone(),
                                                        &menu_a11y,
                                                        true,
                                                        pal,
                                                        Rounding::same(6.0),
                                                        false,
                                                    );
                                                    if menu_act
                                                        || crate::gui::theme::a11y_context_menu_shortcut(
                                                            ui,
                                                            &row_resp,
                                                        )
                                                    {
                                                        ui.ctx().memory_mut(|m| m.open_popup(menu_popup_id));
                                                    }
                                                    let is_pinned = self
                                                        .settings
                                                        .pinned_threads
                                                        .contains(&tid);
                                                    egui::popup::popup_above_or_below_widget(
                                                        ui,
                                                        menu_popup_id,
                                                        &menu_resp,
                                                        egui::AboveOrBelow::Below,
                                                        egui::PopupCloseBehavior::CloseOnClick,
                                                        |ui| {
                                                            ui.set_min_width(170.0);
                                                            if crate::gui::theme::a11y_compact_button(
                                                                ui,
                                                                crate::gui::theme::tr(
                                                                    en,
                                                                    "Mở đoạn chat",
                                                                    "Open chat",
                                                                ),
                                                                &tname,
                                                                crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                                            )
                                                            .clicked()
                                                            {
                                                                open_thread_id = Some((tid.clone(), is_grp));
                                                                ui.close_menu();
                                                            }
                                                            if !is_grp
                                                                && crate::gui::theme::a11y_compact_button(
                                                                    ui,
                                                                    crate::gui::theme::tr(
                                                                        en,
                                                                        "Xem Nhật ký",
                                                                        "View Timeline",
                                                                    ),
                                                                    &tname,
                                                                    crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                                                )
                                                                .clicked()
                                                            {
                                                                view_timeline_uid = Some((
                                                                    tid.clone(),
                                                                    tname.clone(),
                                                                    tava.clone(),
                                                                ));
                                                                ui.close_menu();
                                                            }
                                                            let pin_lbl = if is_pinned {
                                                                crate::gui::theme::tr(
                                                                    en,
                                                                    "Bỏ ghim hội thoại",
                                                                    "Unpin conversation",
                                                                )
                                                            } else {
                                                                crate::gui::theme::tr(
                                                                    en,
                                                                    "Ghim hội thoại",
                                                                    "Pin conversation",
                                                                )
                                                            };
                                                            if crate::gui::theme::a11y_compact_button(
                                                                ui,
                                                                pin_lbl,
                                                                pin_lbl,
                                                                crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                                            )
                                                            .clicked()
                                                            {
                                                                toggle_pin_action =
                                                                    Some((tid.clone(), is_grp, !is_pinned));
                                                                ui.close_menu();
                                                            }
                                                        },
                                                    );

                                                    if row_act {
                                                        open_thread_id = Some((tid, is_grp));
                                                    }
                                                }
                                            });
                                    }
                                    ContactsSubTab::FriendRequests
                                    | ContactsSubTab::GroupInvites => {
                                        let inv_state =
                                            crate::gui::compose_state::classify_invites_panel_state(
                                                false, None, 0,
                                            );
                                        let is_fr = self.contacts_sub_tab
                                            == ContactsSubTab::FriendRequests;
                                        ui.vertical_centered(|ui| {
                                            ui.add_space(56.0);
                                            let title_msg = match inv_state {
                                                Some(crate::gui::compose_state::InvitesPanelState::UnsupportedByClient) => {
                                                    if is_fr {
                                                        crate::gui::theme::tr(
                                                            en,
                                                            "Chưa hỗ trợ đồng bộ hộp thư lời mời kết bạn trong phiên bản này.\nVui lòng kiểm tra trên điện thoại hoặc tìm bạn qua SĐT.",
                                                            "Server friend-request inbox sync is not supported yet in ctdozlite.\nCheck Zalo on your phone or add friends by phone number below.",
                                                        )
                                                    } else {
                                                        crate::gui::theme::tr(
                                                            en,
                                                            "Chưa hỗ trợ đồng bộ lời mời vào nhóm trong phiên bản này.\nVui lòng xác nhận lời mời trên ứng dụng Zalo điện thoại.",
                                                            "Server group-invite inbox sync is not supported yet in ctdozlite.\nRespond to group invites in the Zalo mobile app.",
                                                        )
                                                    }
                                                }
                                                Some(crate::gui::compose_state::InvitesPanelState::Failed) => {
                                                    crate::gui::theme::tr(
                                                        en,
                                                        "Không thể tải danh sách lời mời.",
                                                        "Failed to load invitations.",
                                                    )
                                                }
                                                _ => crate::gui::theme::tr(
                                                    en,
                                                    "Không có lời mời nào.",
                                                    "No pending invitations.",
                                                ),
                                            };
                                            ui.label(
                                                RichText::new(title_msg)
                                                    .size(13.5)
                                                    .color(pal.text_muted),
                                            );
                                            ui.add_space(12.0);
                                            if crate::gui::theme::a11y_compact_button(
                                                ui,
                                                format!(
                                                    "{} {}",
                                                    lucide::SEARCH,
                                                    crate::gui::theme::tr(
                                                        en,
                                                        "Tìm bạn qua số điện thoại",
                                                        "Find friends by phone number",
                                                    )
                                                ),
                                                crate::gui::theme::tr(
                                                    en,
                                                    "Tìm bạn qua số điện thoại",
                                                    "Find friends by phone number",
                                                ),
                                                crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                            )
                                            .clicked()
                                            {
                                                open_phone_modal = true;
                                            }
                                        });
                                    }
                                }
                            });
                    });

                if open_phone_modal {
                    self.phone_modal_open = true;
                }
                if let Some((tid, is_grp, pin)) = toggle_pin_action {
                    self.toggle_thread_pin(tid, is_grp, pin);
                }
                if let Some((uid, tname, tava)) = view_timeline_uid {
                    self.contacts_view_open = false;
                    self.feed_modal_open = true;
                    self.feed_modal_tab = FeedModalTab::Profile;
                    self.feed_target_uid = uid.clone();
                    self.feed_profile_error = None;
                    self.feed_profile = Some(crate::feed::SocialUserProfile {
                        uid: uid.clone(),
                        username: String::new(),
                        display_name: tname,
                        zalo_name: String::new(),
                        avatar_url: tava.unwrap_or_default(),
                        cover_url: String::new(),
                        gender: 0,
                        sdob: String::new(),
                        status: String::new(),
                        is_friend: true,
                        last_action_time: None,
                    });
                    if let Some(tx) = WORKER_TX.get() {
                        let _ = tx.send(WorkerCmd::FetchSocialProfile { target_uid: uid });
                    }
                    self.trigger_feed_timeline_load();
                }

                if let Some((tid, is_grp)) = open_thread_id {
                    if let Some(idx) = self.threads.iter().position(|t| t.id == tid) {
                        let have = self.threads[idx].messages.len();
                        self.open_conversation_index(
                            idx,
                            crate::gui::compose_state::OpenConversationOpts {
                                dismiss_overlays: true,
                                reset_filter_to_all: true,
                                ..Default::default()
                            },
                        );
                        if is_grp {
                            if let Some(tx) = WORKER_TX.get() {
                                let _ = tx.send(WorkerCmd::LoadGroupHistory {
                                    group_id: tid,
                                    is_group: true,
                                    have,
                                    user_initiated: false,
                                });
                            }
                        }
                    }
                }
            });
    }

    pub(super) fn trigger_feed_timeline_load(&mut self) {
        if self.feed_loading_timeline {
            return;
        }
        self.feed_loading_timeline = true;
        self.feed_timeline_error = None;
        let (friend_uids, shared_media_by_uid) =
            collect_friend_shared_media_from_threads(&self.threads, &self.user_uin);
        if let Some(tx) = WORKER_TX.get() {
            let _ = tx.send(WorkerCmd::FetchTimelineFeed {
                friend_uids,
                shared_media_by_uid,
            });
        }
    }

    pub(super) fn render_feed_page(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        let en = self.is_en();
        let rail_w = crate::gui::layout::compute_social_rail_width(ctx.screen_rect().width());
        if let Some(rw) = rail_w {
            egui::SidePanel::left("feed_friends_sidebar")
                .resizable(false)
                .exact_width(rw)
                .frame(
                    egui::Frame::none()
                        .fill(pal.bg_sidebar)
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .inner_margin(Margin::symmetric(14.0, 14.0)),
                )
                .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(crate::gui::theme::tr(en, "Tường nhà", "Timeline"))
                            .size(17.5)
                            .color(pal.text_primary)
                            .strong(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let refresh_btn = egui::Button::new(
                            RichText::new(format!(
                                "{} {}",
                                lucide::REFRESH,
                                crate::gui::theme::tr(en, "Làm mới", "Refresh")
                            ))
                            .size(12.0)
                            .color(pal.text_primary),
                        )
                        .fill(pal.bg_elevated)
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .rounding(Rounding::same(8.0))
                        .min_size(Vec2::new(82.0, 28.0));
                        if ui
                            .add_enabled(!self.feed_loading_timeline, refresh_btn)
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.trigger_feed_timeline_load();
                        }
                    });
                });
                ui.add_space(10.0);

                // Search bar (matching Chat / Contacts sidebar search box)
                let has_q = !self.feed_search_query.is_empty();
                let (sbox_rect, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::hover());
                ui.painter()
                    .rect_filled(sbox_rect, Rounding::same(8.0), pal.bg_input);
                ui.painter().rect_stroke(
                    sbox_rect,
                    Rounding::same(8.0),
                    Stroke::new(
                        1.0_f32,
                        if has_q {
                            pal.primary.linear_multiply(0.65)
                        } else {
                            pal.border
                        },
                    ),
                );
                draw_icon_search(
                    ui.painter(),
                    Pos2::new(sbox_rect.left() + 15.0, sbox_rect.center().y),
                    13.0,
                    if has_q {
                        pal.primary_hover
                    } else {
                        pal.text_muted
                    },
                );
                let edit_min_x = sbox_rect.left() + 31.0;
                let edit_max_x = (sbox_rect.right() - 8.0).max(edit_min_x + 24.0);
                let edit_rect = Rect::from_min_max(
                    Pos2::new(edit_min_x, sbox_rect.top() + 4.0),
                    Pos2::new(edit_max_x, sbox_rect.bottom() - 4.0),
                );
                let mut edit_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(edit_rect)
                        .layout(Layout::left_to_right(Align::Center)),
                );
                edit_ui.set_clip_rect(edit_rect.intersect(ui.clip_rect()));
                edit_ui.add(
                    egui::TextEdit::singleline(&mut self.feed_search_query)
                        .id(Id::new("feed_sidebar_search"))
                        .frame(false)
                        .clip_text(true)
                        .hint_text(crate::gui::theme::tr(
                            en,
                            "Tìm kiếm bạn bè trên Nhật ký…",
                            "Search friends on Timeline…",
                        ))
                        .desired_width(edit_rect.width()),
                );
                ui.add_space(10.0);

                let all_selected = self.feed_target_uid.is_empty();
                let all_btn = egui::Button::new(
                    RichText::new(format!(
                        "{}  {}",
                        lucide::GLOBE,
                        crate::gui::theme::tr(
                            en,
                            "Nhật ký tất cả mọi người",
                            "Everyone's timeline",
                        )
                    ))
                        .size(12.8)
                        .color(if all_selected {
                            Color32::WHITE
                        } else {
                            pal.text_primary
                        })
                        .strong(),
                )
                .fill(if all_selected {
                    pal.primary
                } else {
                    pal.bg_elevated
                })
                .stroke(if all_selected {
                    Stroke::NONE
                } else {
                    Stroke::new(1.0_f32, pal.border)
                })
                .rounding(Rounding::same(8.0))
                .min_size(Vec2::new(ui.available_width(), 34.0));
                if ui
                    .add(all_btn)
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    self.feed_target_uid.clear();
                    self.feed_profile = None;
                }

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(6.0);
                ui.label(
                    RichText::new(if en {
                        format!(
                            "FRIENDS ON TIMELINE ({})",
                            self.feed_friend_profiles.len()
                        )
                    } else {
                        format!(
                            "BẠN BÈ TRÊN TƯỜNG NHÀ ({})",
                            self.feed_friend_profiles.len()
                        )
                    })
                    .size(11.0)
                    .color(pal.text_muted)
                    .strong(),
                );
                ui.add_space(6.0);

                let q_low = self.feed_search_query.trim().to_lowercase();
                let q_fold = fold_vn_search(&q_low);
                let profiles_snap = self.feed_friend_profiles.clone();
                egui::ScrollArea::vertical()
                    .id_salt("feed_friends_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        for prof in &profiles_snap {
                            let (resolved_name, resolved_ava) = resolve_feed_author_identity(
                                &prof.uid,
                                &prof.display_name,
                                &prof.zalo_name,
                                &prof.avatar_url,
                                &self.user_uin,
                                &self.user_name,
                                self.user_avatar.as_deref(),
                                &profiles_snap,
                                &self.threads,
                                &self.group_members_map,
                                en,
                            );
                            if !matches_vn_query(&resolved_name, &q_low, &q_fold)
                                && !matches_vn_query(&prof.status, &q_low, &q_fold)
                            {
                                continue;
                            }
                            let is_sel = self.feed_target_uid == prof.uid;
                            let (row_rect, row_resp) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 52.0),
                                Sense::click(),
                            );
                            if is_sel {
                                let active_bg = if pal.is_dark {
                                    Color32::from_rgb(28, 56, 98)
                                } else {
                                    pal.primary.linear_multiply(0.16)
                                };
                                ui.painter()
                                    .rect_filled(row_rect, Rounding::same(8.0), active_bg);
                                ui.painter().rect_stroke(
                                    row_rect,
                                    Rounding::same(8.0),
                                    Stroke::new(1.0_f32, pal.primary.linear_multiply(0.55)),
                                );
                            } else if row_resp.hovered() {
                                ui.painter().rect_filled(
                                    row_rect,
                                    Rounding::same(8.0),
                                    pal.bg_hover,
                                );
                            }
                            let av_c = Pos2::new(row_rect.left() + 26.0, row_rect.center().y);
                            paint_user_avatar(
                                ui.painter(),
                                av_c,
                                18.0,
                                &resolved_name,
                                false,
                                (!resolved_ava.is_empty()).then_some(resolved_ava.as_str()),
                                &self.sticker_textures,
                                &mut self.loading_stickers,
                            );
                            ui.painter().text(
                                Pos2::new(row_rect.left() + 52.0, row_rect.top() + 17.0),
                                egui::Align2::LEFT_CENTER,
                                truncate_chars(&resolved_name, 22),
                                FontId::proportional(13.2),
                                if is_sel && pal.is_dark {
                                    Color32::WHITE
                                } else {
                                    pal.text_primary
                                },
                            );
                            let sub_raw = prof.status.replace('\n', " ");
                            let sub_trim = sub_raw.trim();
                            let sub_line = if !sub_trim.is_empty() {
                                truncate_chars(sub_trim, 24).into_owned()
                            } else if !prof.sdob.is_empty() {
                                if en {
                                    format!("Birthday: {}", prof.sdob)
                                } else {
                                    format!("Sinh nhật: {}", prof.sdob)
                                }
                            } else {
                                crate::gui::theme::tr(en, "Xem tường cá nhân", "View profile")
                                    .to_string()
                            };
                            ui.painter().text(
                                Pos2::new(row_rect.left() + 52.0, row_rect.top() + 36.0),
                                egui::Align2::LEFT_CENTER,
                                sub_line,
                                FontId::proportional(11.3),
                                if is_sel && pal.is_dark {
                                    Color32::from_rgb(190, 212, 248)
                                } else {
                                    pal.text_secondary
                                },
                            );
                            if row_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                self.feed_target_uid = prof.uid.clone();
                                let mut resolved_prof = prof.clone();
                                resolved_prof.display_name = resolved_name;
                                resolved_prof.avatar_url = resolved_ava;
                                self.feed_profile = Some(resolved_prof);
                            }
                        }
                    });
            });
        }

        // Main Central Panel — Social Timeline Stream
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(pal.bg_chat_canvas))
            .show(ctx, |ui| {
                if rail_w.is_none() {
                    egui::Frame::none()
                        .fill(pal.bg_sidebar)
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .inner_margin(Margin::symmetric(12.0, 8.0))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.feed_search_query)
                                        .desired_width((ui.available_width() - 120.0).max(120.0))
                                        .hint_text(crate::gui::theme::tr(
                                            en,
                                            "Tìm trên Nhật ký…",
                                            "Search timeline…",
                                        )),
                                );
                                let refresh_lbl = format!(
                                    "{} {}",
                                    lucide::REFRESH,
                                    crate::gui::theme::tr(en, "Làm mới", "Refresh")
                                );
                                if ui
                                    .add_enabled(
                                        !self.feed_loading_timeline,
                                        egui::Button::new(RichText::new(refresh_lbl).size(12.0))
                                            .min_size(Vec2::new(76.0, 28.0)),
                                    )
                                    .clicked()
                                {
                                    self.trigger_feed_timeline_load();
                                }
                            });
                        });
                }
                let (hdr_rect, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 54.0), Sense::hover());
                ui.painter()
                    .rect_filled(hdr_rect, Rounding::ZERO, pal.bg_sidebar);
                ui.painter().line_segment(
                    [
                        Pos2::new(hdr_rect.left(), hdr_rect.bottom()),
                        Pos2::new(hdr_rect.right(), hdr_rect.bottom()),
                    ],
                    Stroke::new(1.0_f32, pal.border),
                );
                let tab_inner = Rect::from_min_max(
                    Pos2::new(hdr_rect.left() + 18.0, hdr_rect.top() + 10.0),
                    Pos2::new(hdr_rect.right() - 18.0, hdr_rect.bottom() - 10.0),
                );
                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(tab_inner), |ui| {
                    ui.horizontal_centered(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        for (tab, icon, title) in [
                            (
                                FeedModalTab::Profile,
                                lucide::GLOBE,
                                crate::gui::theme::tr(en, "Nhật Ký", "Timeline"),
                            ),
                            (
                                FeedModalTab::Avatars,
                                lucide::IMAGE,
                                crate::gui::theme::tr(en, "Kho Ảnh Cá Nhân", "My Photos"),
                            ),
                        ] {
                            let active = self.feed_modal_tab == tab;
                            let btn = egui::Button::new(
                                RichText::new(format!("{icon}  {title}"))
                                    .size(13.2)
                                    .color(if active {
                                        Color32::WHITE
                                    } else {
                                        pal.text_secondary
                                    })
                                    .strong(),
                            )
                            .fill(if active { pal.primary } else { pal.bg_elevated })
                            .stroke(if active {
                                Stroke::NONE
                            } else {
                                Stroke::new(1.0_f32, pal.border)
                            })
                            .rounding(Rounding::same(8.0))
                            .min_size(Vec2::new(136.0, 34.0));
                            let resp = ui
                                .add(btn)
                                .on_hover_cursor(CursorIcon::PointingHand);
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
                                self.feed_modal_tab = tab;
                                if tab == FeedModalTab::Avatars
                                    && self.feed_avatars.is_empty()
                                    && !self.feed_loading_avatars
                                {
                                    self.feed_loading_avatars = true;
                                    self.feed_avatars_error = None;
                                    if let Some(tx) = WORKER_TX.get() {
                                        let _ = tx.send(WorkerCmd::FetchMySocialAvatars {
                                            page: 1,
                                            count: 20,
                                        });
                                    }
                                }
                            }
                        }
                    });
                });

                egui::ScrollArea::vertical()
                    .id_salt("main_social_feed_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let avail = ui.available_width();
                        let feed_col_w = if avail.is_finite() {
                            (avail - 32.0).clamp(260.0, 680.0)
                        } else {
                            520.0
                        };
                        let side_pad = ((avail - feed_col_w) * 0.5).max(12.0);
                        ui.add_space(18.0);
                        ui.horizontal(|ui| {
                            ui.add_space(side_pad);
                            ui.vertical(|ui| {
                                ui.set_width(feed_col_w);
                                match self.feed_modal_tab {
                                    FeedModalTab::Profile => {
                                        self.render_feed_timeline_column(ui, pal, feed_col_w);
                                    }
                                    FeedModalTab::Avatars => {
                                        self.render_feed_avatars_column(ui, pal, feed_col_w);
                                    }
                                }
                                ui.add_space(32.0);
                            });
                        });
                    });
            });
    }

    fn render_feed_timeline_column(&mut self, ui: &mut egui::Ui, pal: &ThemePalette, col_w: f32) {
        let en = self.is_en();
        // 1. Profile summary / selected friend header banner
        if self.feed_loading_profile && self.feed_profile.is_none() {
            egui::Frame::none()
                .fill(pal.bg_elevated)
                .stroke(Stroke::new(1.0_f32, pal.border))
                .rounding(Rounding::same(14.0))
                .inner_margin(Margin::same(16.0))
                .show(ui, |ui| {
                    ui.set_width(col_w - 32.0);
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(crate::gui::theme::tr(
                            en,
                            "Đang tải hồ sơ cá nhân…",
                            "Loading profile…",
                        ));
                    });
                });
            ui.add_space(14.0);
        } else if let Some(ref prof_err) = self.feed_profile_error.clone() {
            egui::Frame::none()
                .fill(pal.soft_tint(pal.danger))
                .stroke(Stroke::new(1.0_f32, pal.soft_stroke(pal.danger)))
                .rounding(Rounding::same(12.0))
                .inner_margin(Margin::same(14.0))
                .show(ui, |ui| {
                    ui.set_width(col_w - 28.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(if en {
                                format!("Could not load profile: {prof_err}")
                            } else {
                                format!("Không tải được hồ sơ: {prof_err}")
                            })
                            .size(12.5)
                            .color(pal.danger_text),
                        );
                        if !self.feed_target_uid.is_empty()
                            && crate::gui::theme::a11y_compact_button(
                                ui,
                                crate::gui::theme::tr(en, "Thử lại", "Retry"),
                                crate::gui::theme::tr(en, "Thử tải lại hồ sơ", "Retry profile load"),
                                crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                            )
                            .clicked()
                        {
                            self.feed_loading_profile = true;
                            self.feed_profile_error = None;
                            if let Some(tx) = WORKER_TX.get() {
                                let _ = tx.send(WorkerCmd::FetchSocialProfile {
                                    target_uid: self.feed_target_uid.clone(),
                                });
                            }
                        }
                    });
                });
            ui.add_space(14.0);
        } else if self.feed_profile.is_none() && self.feed_target_uid.is_empty() {
            let my_disp = if self.user_name.trim().is_empty() {
                crate::gui::theme::tr(en, "Tài khoản Zalo của tôi", "My Zalo Profile")
            } else {
                self.user_name.trim()
            };
            egui::Frame::none()
                .fill(pal.bg_elevated)
                .stroke(Stroke::new(1.0_f32, pal.border))
                .rounding(Rounding::same(14.0))
                .inner_margin(Margin::symmetric(18.0, 14.0))
                .show(ui, |ui| {
                    ui.set_width(col_w - 36.0);
                    ui.horizontal(|ui| {
                        let (av_r, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
                        paint_user_avatar(
                            ui.painter(),
                            av_r.center(),
                            24.0,
                            my_disp,
                            false,
                            self.user_avatar.as_deref(),
                            &self.sticker_textures,
                            &mut self.loading_stickers,
                        );
                        ui.add_space(8.0);
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(my_disp)
                                    .size(15.5)
                                    .color(pal.text_primary)
                                    .strong(),
                            );
                            ui.label(
                                RichText::new(if self.user_uin.is_empty() {
                                    crate::gui::theme::tr(
                                        en,
                                        "Nhật ký cá nhân & bạn bè",
                                        "Personal & friends timeline",
                                    )
                                    .to_string()
                                } else {
                                    format!("UID: {}", self.user_uin)
                                })
                                .size(11.8)
                                .color(pal.text_muted),
                            );
                        });
                    });
                });
            ui.add_space(14.0);
        }
        if let Some(prof) = self.feed_profile.clone() {
            let (prof_name, prof_ava) = resolve_feed_author_identity(
                &prof.uid,
                &prof.display_name,
                &prof.zalo_name,
                &prof.avatar_url,
                &self.user_uin,
                &self.user_name,
                self.user_avatar.as_deref(),
                &self.feed_friend_profiles,
                &self.threads,
                &self.group_members_map,
                en,
            );
            egui::Frame::none()
                .fill(pal.bg_elevated)
                .stroke(Stroke::new(1.0_f32, pal.border))
                .rounding(Rounding::same(14.0))
                .inner_margin(Margin::same(18.0))
                .show(ui, |ui| {
                    ui.set_width(col_w - 36.0);
                    if !prof.cover_url.is_empty() && !prof.cover_url.ends_with("/default") {
                        let ckey = format!("cov_{}", crate::crypto::md5_hex(&prof.cover_url));
                        if !self.sticker_textures.contains_key(&ckey)
                            && self.loading_stickers.insert(ckey.clone())
                        {
                            if let Some(tx) = WORKER_TX.get() {
                                let _ = tx.send(WorkerCmd::FetchStickerImage {
                                    key: ckey.clone(),
                                    url: prof.cover_url.clone(),
                                });
                            }
                        }
                        if let Some(tex) = self.sticker_textures.get(&ckey) {
                            crate::gui::mark_texture_used(&ckey);
                            let w = ui.available_width().max(120.0);
                            let ts = tex.size_vec2();
                            let uv = feed_cover_uv(ts.x, ts.y, w, 180.0);
                            let resp = ui.add(
                                egui::Image::new(tex)
                                    .uv(uv)
                                    .fit_to_exact_size(Vec2::new(w, 180.0))
                                    .maintain_aspect_ratio(false)
                                    .rounding(Rounding::same(10.0))
                                    .sense(Sense::click()),
                            );
                            if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                let hd = self.request_hd_texture(&prof.cover_url);
                                self.image_viewer = Some(ImageViewerModal {
                                    tex_key: ckey,
                                    hd_tex_key: hd,
                                    sr_tex_key: None,
                                    full_url: prof.cover_url.clone(),
                                    title: if en {
                                        format!("{prof_name}'s cover photo")
                                    } else {
                                        format!("Ảnh bìa của {prof_name}")
                                    },
                                    sender: prof_name.clone(),
                                    time: String::new(),
                                    zoom: 1.0,
                                    pan: Vec2::ZERO,
                                    gallery: Vec::new(),
                                    gallery_index: 0,
                                });
                            }
                            ui.add_space(12.0);
                        }
                    }
                    ui.horizontal(|ui| {
                        let (av_r, _) = ui.allocate_exact_size(Vec2::splat(56.0), Sense::hover());
                        paint_user_avatar(
                            ui.painter(),
                            av_r.center(),
                            28.0,
                            &prof_name,
                            false,
                            (!prof_ava.is_empty()).then_some(prof_ava.as_str()),
                            &self.sticker_textures,
                            &mut self.loading_stickers,
                        );
                        ui.add_space(6.0);
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(&prof_name)
                                    .size(16.5)
                                    .color(pal.text_primary)
                                    .strong(),
                            );
                            if !prof.status.is_empty() {
                                ui.label(
                                    RichText::new(&prof.status)
                                        .size(13.0)
                                        .color(pal.text_secondary),
                                );
                            }
                            let dob = if prof.sdob.is_empty() {
                                crate::gui::theme::tr(en, "Ẩn", "Hidden")
                            } else {
                                &prof.sdob
                            };
                            let meta_line = if en {
                                format!("UID: {}  ·  Birthday: {dob}", prof.uid)
                            } else {
                                format!("UID: {}  ·  Ngày sinh: {dob}", prof.uid)
                            };
                            ui.label(RichText::new(meta_line).size(11.8).color(pal.text_muted));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let back_btn = egui::Button::new(
                                RichText::new(crate::gui::theme::tr(
                                    en,
                                    "Xem tất cả mọi người",
                                    "View everyone",
                                ))
                                .size(12.2)
                                .color(pal.text_primary),
                            )
                            .fill(pal.bg_input)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .rounding(Rounding::same(8.0))
                            .min_size(Vec2::new(140.0, 32.0));
                            if ui
                                .add(back_btn)
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.feed_target_uid.clear();
                                self.feed_profile = None;
                            }
                        });
                    });
                });
            ui.add_space(14.0);
        }

        egui::Frame::none()
            .fill(pal.bg_elevated)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .rounding(Rounding::same(12.0))
            .inner_margin(Margin::symmetric(16.0, 12.0))
            .show(ui, |ui| {
                ui.set_width(col_w - 32.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(if en {
                            let word = if self.feed_items.len() == 1 {
                                "post"
                            } else {
                                "posts"
                            };
                            format!(
                                "{}  Timeline feed ({} {word})",
                                lucide::GLOBE,
                                self.feed_items.len()
                            )
                        } else {
                            format!(
                                "{}  Dòng thời gian Nhật ký ({} bài đăng)",
                                lucide::GLOBE,
                                self.feed_items.len()
                            )
                        })
                        .size(13.2)
                        .color(pal.text_primary)
                        .strong(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let btn = egui::Button::new(
                            RichText::new(format!(
                                "{}  {}",
                                lucide::IMAGE,
                                crate::gui::theme::tr(en, "Kho ảnh cá nhân", "My photos")
                            ))
                            .size(12.0)
                            .color(pal.text_primary),
                        )
                        .fill(pal.bg_input)
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .rounding(Rounding::same(8.0))
                        .min_size(Vec2::new(130.0, 28.0));
                        if ui
                            .add(btn)
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.feed_modal_tab = FeedModalTab::Avatars;
                            if self.feed_avatars.is_empty() && !self.feed_loading_avatars {
                                self.feed_loading_avatars = true;
                                if let Some(tx) = WORKER_TX.get() {
                                    let _ = tx.send(WorkerCmd::FetchMySocialAvatars {
                                        page: 1,
                                        count: 20,
                                    });
                                }
                            }
                        }
                    });
                });
            });

        ui.add_space(14.0);

        if self.feed_loading_timeline && self.feed_items.is_empty() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    RichText::new(crate::gui::theme::tr(
                        en,
                        "Đang đồng bộ Nhật ký & bài đăng của bạn bè…",
                        "Syncing timeline & friends' posts…",
                    ))
                    .size(13.5)
                    .color(pal.text_secondary),
                );
            });
            return;
        }
        if let Some(ref tl_err) = self.feed_timeline_error.clone() {
            egui::Frame::none()
                .fill(pal.soft_tint(pal.danger))
                .stroke(Stroke::new(1.0_f32, pal.soft_stroke(pal.danger)))
                .rounding(Rounding::same(12.0))
                .inner_margin(Margin::symmetric(16.0, 12.0))
                .show(ui, |ui| {
                    ui.set_width(col_w - 32.0);
                    ui.label(
                        RichText::new(if en {
                            format!("Could not load timeline feed: {tl_err}")
                        } else {
                            format!("Không tải được bảng tin Nhật ký: {tl_err}")
                        })
                        .size(12.8)
                        .color(pal.danger_text),
                    );
                    ui.add_space(8.0);
                    if crate::gui::theme::a11y_compact_button(
                        ui,
                        crate::gui::theme::tr(en, "Thử lại", "Retry"),
                        crate::gui::theme::tr(en, "Tải lại Nhật ký", "Retry loading timeline"),
                        crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                    )
                    .clicked()
                    {
                        self.trigger_feed_timeline_load();
                    }
                });
            ui.add_space(12.0);
            if self.feed_items.is_empty() {
                return;
            }
        } else if self.feed_items.is_empty() {
            egui::Frame::none()
                .fill(pal.bg_elevated)
                .stroke(Stroke::new(1.0_f32, pal.border))
                .rounding(Rounding::same(12.0))
                .inner_margin(Margin::symmetric(20.0, 22.0))
                .show(ui, |ui| {
                    ui.set_width(col_w - 40.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(crate::gui::theme::tr(
                                en,
                                "Chưa có bài viết Nhật ký nào được tải.",
                                "No timeline posts available yet.",
                            ))
                            .size(13.5)
                            .color(pal.text_muted),
                        );
                        ui.add_space(8.0);
                        if crate::gui::theme::a11y_compact_button(
                            ui,
                            crate::gui::theme::tr(en, "Làm mới", "Refresh"),
                            crate::gui::theme::tr(en, "Làm mới Nhật ký", "Refresh timeline"),
                            crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                        )
                        .clicked()
                        {
                            self.trigger_feed_timeline_load();
                        }
                    });
                });
            return;
        }

        let q_low = self.feed_search_query.trim().to_lowercase();
        let q_fold = fold_vn_search(&q_low);
        let target_filter = crate::feed::clean_feed_uid(&self.feed_target_uid);
        let mut clicked_image: Option<(String, String, String, String)> = None;
        let mut select_author: Option<(String, String, String)> = None;

        let items_len = self.feed_items.len();
        let mut rendered_count = 0;
        for idx in 0..items_len {
            let item = self.feed_items[idx].clone();
            let item_uid = crate::feed::clean_feed_uid(&item.author.uid);
            let (resolved_author_name, resolved_author_ava) = resolve_feed_author_identity(
                &item_uid,
                &item.author.display_name,
                "",
                &item.author.avatar_url,
                &self.user_uin,
                &self.user_name,
                self.user_avatar.as_deref(),
                &self.feed_friend_profiles,
                &self.threads,
                &self.group_members_map,
                en,
            );
            if !target_filter.is_empty() && item_uid != target_filter {
                let matches_name = self
                    .feed_profile
                    .as_ref()
                    .map(|p| {
                        let p_uid = crate::feed::clean_feed_uid(&p.uid);
                        p_uid == target_filter
                            && (p.display_name
                                .trim()
                                .eq_ignore_ascii_case(resolved_author_name.trim())
                                || p.zalo_name
                                    .trim()
                                    .eq_ignore_ascii_case(resolved_author_name.trim()))
                    })
                    .unwrap_or(false);
                if !matches_name {
                    continue;
                }
            }
            if !matches_vn_query(&resolved_author_name, &q_low, &q_fold)
                && !matches_vn_query(&item.content, &q_low, &q_fold)
            {
                continue;
            }
            rendered_count += 1;
            let resolved_date = resolve_shared_media_date_str(
                &item.feed_id,
                &item_uid,
                &item.media_list,
                &item.date_str,
                &self.threads,
            );

            egui::Frame::none()
                .fill(pal.bg_elevated)
                .stroke(Stroke::new(1.0_f32, pal.border))
                .rounding(Rounding::same(14.0))
                .inner_margin(Margin::same(18.0))
                .show(ui, |ui| {
                    ui.set_width(col_w - 36.0);

                    ui.horizontal(|ui| {
                        let (av_r, av_resp) =
                            ui.allocate_exact_size(Vec2::splat(42.0), Sense::click());
                        paint_user_avatar(
                            ui.painter(),
                            av_r.center(),
                            21.0,
                            &resolved_author_name,
                            false,
                            (!resolved_author_ava.is_empty())
                                .then_some(resolved_author_ava.as_str()),
                            &self.sticker_textures,
                            &mut self.loading_stickers,
                        );
                        if av_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            select_author = Some((
                                item_uid.clone(),
                                resolved_author_name.clone(),
                                resolved_author_ava.clone(),
                            ));
                        }
                        ui.add_space(4.0);
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                let name_resp = ui.add(
                                    egui::Label::new(
                                        RichText::new(&resolved_author_name)
                                            .size(14.5)
                                            .color(pal.primary_hover)
                                            .strong(),
                                    )
                                    .sense(Sense::click()),
                                );
                                if name_resp
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    select_author = Some((
                                        item_uid.clone(),
                                        resolved_author_name.clone(),
                                        resolved_author_ava.clone(),
                                    ));
                                }
                                if let Some(badge) = &item.status_badge {
                                    ui.label(
                                        RichText::new(format!("· {badge}"))
                                            .size(11.8)
                                            .color(pal.text_muted),
                                    );
                                }
                            });
                            ui.label(
                                RichText::new(&resolved_date)
                                    .size(11.8)
                                    .color(pal.text_muted),
                            );
                        });
                    });

                    if !item.content.trim().is_empty() {
                        ui.add_space(12.0);
                        ui.with_layout(Layout::top_down(Align::LEFT), |ui| {
                            ui.label(
                                RichText::new(&item.content)
                                    .size(14.2)
                                    .color(pal.text_primary),
                            );
                        });
                    }

                    if !item.media_list.is_empty() {
                        ui.add_space(12.0);
                        let media_cnt = item.media_list.len();
                        let avail_w = ui.available_width();
                        if media_cnt == 1 {
                            let m = &item.media_list[0];
                            let mkey = format!("fmed_{}", crate::crypto::md5_hex(&m.thumbnail));
                            if !self.sticker_textures.contains_key(&mkey)
                                && self.loading_stickers.insert(mkey.clone())
                            {
                                if let Some(tx) = WORKER_TX.get() {
                                    let _ = tx.send(WorkerCmd::FetchStickerImage {
                                        key: mkey.clone(),
                                        url: m.thumbnail.clone(),
                                    });
                                }
                            }
                            let tex_size = self
                                .sticker_textures
                                .get(&mkey)
                                .map(|t| t.size_vec2())
                                .filter(|s| s.x > 2.0 && s.y > 2.0);
                            let disp = feed_single_image_size(
                                tex_size,
                                (m.width, m.height),
                                avail_w,
                                420.0,
                            );
                            let mut clicked_single = false;
                            ui.horizontal(|ui| {
                                let safe_w = if avail_w.is_finite() { avail_w } else { disp.x };
                                let left_pad = ((safe_w - disp.x) * 0.5).max(0.0);
                                if left_pad > 0.0 {
                                    ui.add_space(left_pad);
                                }
                                if let Some(tex) = self
                                    .sticker_textures
                                    .get(&mkey)
                                    .filter(|t| t.size()[0] > 2 && t.size()[1] > 2)
                                {
                                    crate::gui::mark_texture_used(&mkey);
                                    let resp = ui.add(
                                        egui::Image::new(tex)
                                            .fit_to_exact_size(disp)
                                            .maintain_aspect_ratio(false)
                                            .rounding(Rounding::same(10.0))
                                            .sense(Sense::click()),
                                    );
                                    ui.painter().rect_stroke(
                                        resp.rect,
                                        Rounding::same(10.0),
                                        Stroke::new(
                                            1.0_f32,
                                            if resp.hovered() {
                                                pal.primary
                                            } else {
                                                pal.border
                                            },
                                        ),
                                    );
                                    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                        clicked_single = true;
                                    }
                                } else {
                                    let (r, resp) = ui.allocate_exact_size(disp, Sense::click());
                                    ui.painter().rect_filled(
                                        r,
                                        Rounding::same(10.0),
                                        pal.bg_input,
                                    );
                                    draw_icon_image(
                                        ui.painter(),
                                        r.center(),
                                        24.0,
                                        pal.text_muted,
                                    );
                                    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                        clicked_single = true;
                                    }
                                }
                            });
                            if clicked_single {
                                clicked_image = Some((
                                    mkey,
                                    m.url.clone(),
                                    item.content.clone(),
                                    resolved_author_name.clone(),
                                ));
                            }
                        } else {
                            let visible_count = media_cnt.min(6);
                            let cols = feed_grid_columns(visible_count);
                            let gap = 6.0_f32;
                            let safe_w = if avail_w.is_finite() {
                                avail_w.max(96.0)
                            } else {
                                420.0
                            };
                            let cell_w =
                                ((safe_w - gap * (cols as f32 - 1.0)) / cols as f32).max(96.0);
                            let cell_h = if cols == 2 {
                                (cell_w * 0.78).min(260.0)
                            } else {
                                cell_w
                            };
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = gap;
                                for row in item.media_list.iter().take(6).collect::<Vec<_>>().chunks(cols) {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
                                        for m in row {
                                            let mkey = format!(
                                                "fmed_{}",
                                                crate::crypto::md5_hex(&m.thumbnail)
                                            );
                                            if !self.sticker_textures.contains_key(&mkey)
                                                && self.loading_stickers.insert(mkey.clone())
                                            {
                                                if let Some(tx) = WORKER_TX.get() {
                                                    let _ = tx.send(WorkerCmd::FetchStickerImage {
                                                        key: mkey.clone(),
                                                        url: m.thumbnail.clone(),
                                                    });
                                                }
                                            }
                                            let tile_size = Vec2::new(cell_w, cell_h);
                                            let resp = if let Some(tex) = self
                                                .sticker_textures
                                                .get(&mkey)
                                                .filter(|t| t.size()[0] > 2 && t.size()[1] > 2)
                                            {
                                                crate::gui::mark_texture_used(&mkey);
                                                let ts = tex.size_vec2();
                                                let uv = feed_cover_uv(ts.x, ts.y, cell_w, cell_h);
                                                let resp = ui.add(
                                                    egui::Image::new(tex)
                                                        .uv(uv)
                                                        .fit_to_exact_size(tile_size)
                                                        .maintain_aspect_ratio(false)
                                                        .rounding(Rounding::same(8.0))
                                                        .sense(Sense::click()),
                                                );
                                                if resp.hovered() {
                                                    ui.painter().rect_stroke(
                                                        resp.rect,
                                                        Rounding::same(8.0),
                                                        Stroke::new(1.0_f32, pal.primary),
                                                    );
                                                }
                                                resp
                                            } else {
                                                let (r, resp) =
                                                    ui.allocate_exact_size(tile_size, Sense::click());
                                                ui.painter().rect_filled(
                                                    r,
                                                    Rounding::same(8.0),
                                                    pal.bg_input,
                                                );
                                                draw_icon_image(
                                                    ui.painter(),
                                                    r.center(),
                                                    20.0,
                                                    pal.text_muted,
                                                );
                                                resp
                                            };
                                            if resp
                                                .on_hover_cursor(CursorIcon::PointingHand)
                                                .clicked()
                                            {
                                                clicked_image = Some((
                                                    mkey,
                                                    m.url.clone(),
                                                    item.content.clone(),
                                                    resolved_author_name.clone(),
                                                ));
                                            }
                                        }
                                    });
                                }
                            });
                        }
                    }

                    ui.add_space(12.0);
                    ui.separator();
                    ui.add_space(8.0);

                    // Reaction & Comment Footer Pills (clean vector glyphs, no tofu boxes)
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        egui::Frame::none()
                            .fill(pal.bg_input)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .rounding(Rounding::same(16.0))
                            .inner_margin(Margin::symmetric(12.0, 5.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0;
                                    ui.label(
                                        RichText::new("♥")
                                            .size(13.5)
                                            .color(Color32::from_rgb(239, 68, 68)),
                                    );
                                    ui.label(
                                        RichText::new(if en {
                                            let word = if item.reaction.like_count == 1 {
                                                "like"
                                            } else {
                                                "likes"
                                            };
                                            format!("{} {word}", item.reaction.like_count)
                                        } else {
                                            format!("{} lượt thích", item.reaction.like_count)
                                        })
                                        .size(12.2)
                                        .color(pal.text_secondary)
                                        .strong(),
                                    );
                                });
                            });

                        egui::Frame::none()
                            .fill(pal.bg_input)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .rounding(Rounding::same(16.0))
                            .inner_margin(Margin::symmetric(12.0, 5.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    ui.label(
                                        RichText::new(lucide::MESSAGE_SQUARE)
                                            .size(12.5)
                                            .color(pal.primary_hover),
                                    );
                                    ui.label(
                                        RichText::new(if en {
                                            let word = if item.reaction.comment_count == 1 {
                                                "comment"
                                            } else {
                                                "comments"
                                            };
                                            format!("{} {word}", item.reaction.comment_count)
                                        } else {
                                            format!("{} bình luận", item.reaction.comment_count)
                                        })
                                        .size(12.2)
                                        .color(pal.text_secondary)
                                        .strong(),
                                    );
                                });
                            });
                    });
                });

            ui.add_space(14.0);
        }

        if rendered_count == 0 && !self.feed_items.is_empty() {
            ui.add_space(28.0);
            egui::Frame::none()
                .fill(pal.bg_elevated)
                .stroke(Stroke::new(1.0_f32, pal.border))
                .rounding(Rounding::same(14.0))
                .inner_margin(Margin::symmetric(24.0, 28.0))
                .show(ui, |ui| {
                    ui.set_width(col_w - 48.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(crate::gui::theme::tr(
                                en,
                                "Người dùng này chưa có bài viết nào trên Nhật ký",
                                "This user has no timeline posts yet",
                            ))
                            .size(14.5)
                            .color(pal.text_secondary)
                            .strong(),
                        );
                        ui.add_space(10.0);
                        if !target_filter.is_empty() {
                            let all_b = egui::Button::new(
                                RichText::new(crate::gui::theme::tr(
                                    en,
                                    "Xem Nhật ký tất cả mọi người",
                                    "View everyone's timeline",
                                ))
                                .size(12.5)
                                .color(Color32::WHITE)
                                .strong(),
                            )
                            .fill(pal.primary)
                            .rounding(Rounding::same(8.0))
                            .min_size(Vec2::new(200.0, 34.0));
                            if ui
                                .add(all_b)
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.feed_target_uid.clear();
                                self.feed_profile = None;
                            }
                        }
                    });
                });
        }

        if let Some((uid, fallback_name, fallback_ava)) = select_author {
            self.feed_target_uid = uid.clone();
            if let Some(mut p) = self
                .feed_friend_profiles
                .iter()
                .find(|p| crate::feed::clean_feed_uid(&p.uid) == uid)
                .cloned()
            {
                if crate::feed::is_placeholder_author_name(&p.display_name, &p.uid) {
                    p.display_name = fallback_name;
                }
                if p.avatar_url.trim().is_empty() && !fallback_ava.is_empty() {
                    p.avatar_url = fallback_ava;
                }
                self.feed_profile = Some(p);
            } else {
                self.feed_profile = Some(crate::feed::SocialUserProfile {
                    uid: uid.clone(),
                    username: String::new(),
                    display_name: fallback_name,
                    zalo_name: String::new(),
                    avatar_url: fallback_ava,
                    cover_url: String::new(),
                    gender: 0,
                    sdob: String::new(),
                    status: String::new(),
                    is_friend: true,
                    last_action_time: None,
                });
                if let Some(tx) = WORKER_TX.get() {
                    let _ = tx.send(WorkerCmd::FetchSocialProfile { target_uid: uid });
                }
            }
        }
        if let Some((tkey, full_u, title, sender)) = clicked_image {
            let hd = self.request_hd_texture(&full_u);
            self.image_viewer = Some(ImageViewerModal {
                tex_key: tkey,
                hd_tex_key: hd,
                sr_tex_key: None,
                full_url: full_u,
                title,
                sender,
                time: String::new(),
                zoom: 1.0,
                pan: Vec2::ZERO,
                gallery: Vec::new(),
                gallery_index: 0,
            });
        }
    }

    fn render_feed_avatars_column(&mut self, ui: &mut egui::Ui, pal: &ThemePalette, col_w: f32) {
        let en = self.is_en();
        egui::Frame::none()
            .fill(pal.bg_elevated)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .rounding(Rounding::same(14.0))
            .inner_margin(Margin::same(16.0))
            .show(ui, |ui| {
                ui.set_width(col_w - 32.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(if en {
                            let word = if self.feed_avatars.len() == 1 {
                                "photo"
                            } else {
                                "photos"
                            };
                            format!(
                                "Personal timeline photos ({} {word})",
                                self.feed_avatars.len()
                            )
                        } else {
                            format!(
                                "Kho ảnh Nhật ký cá nhân ({} ảnh)",
                                self.feed_avatars.len()
                            )
                        })
                        .size(14.5)
                        .color(pal.text_primary)
                        .strong(),
                    );
                    if ui
                        .add_enabled(
                            !self.feed_loading_avatars,
                            egui::Button::new(
                                RichText::new(crate::gui::theme::tr(en, "Làm mới", "Refresh"))
                                    .size(12.0),
                            ),
                        )
                        .clicked()
                    {
                        self.feed_loading_avatars = true;
                        self.feed_avatars_error = None;
                        if let Some(tx) = WORKER_TX.get() {
                            let _ = tx.send(WorkerCmd::FetchMySocialAvatars { page: 1, count: 20 });
                        }
                    }
                });
                ui.add_space(10.0);
                if self.feed_loading_avatars && self.feed_avatars.is_empty() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(
                            RichText::new(crate::gui::theme::tr(
                                en,
                                "Đang tải ảnh cá nhân…",
                                "Loading personal photos…",
                            ))
                            .size(13.0)
                            .color(pal.text_secondary),
                        );
                    });
                } else if let Some(ref ava_err) = self.feed_avatars_error.clone() {
                    ui.label(
                        RichText::new(if en {
                            format!("Failed to load photos: {ava_err}")
                        } else {
                            format!("Không tải được kho ảnh: {ava_err}")
                        })
                        .size(12.5)
                        .color(pal.danger_text),
                    );
                    ui.add_space(8.0);
                    if crate::gui::theme::a11y_compact_button(
                        ui,
                        crate::gui::theme::tr(en, "Thử lại", "Retry"),
                        crate::gui::theme::tr(en, "Thử tải lại kho ảnh", "Retry loading photos"),
                        crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                    )
                    .clicked()
                    {
                        self.feed_loading_avatars = true;
                        self.feed_avatars_error = None;
                        if let Some(tx) = WORKER_TX.get() {
                            let _ = tx.send(WorkerCmd::FetchMySocialAvatars { page: 1, count: 20 });
                        }
                    }
                } else if self.feed_avatars.is_empty() {
                    ui.label(
                        RichText::new(crate::gui::theme::tr(
                            en,
                            "Chưa có ảnh cá nhân nào trong kho Nhật ký.",
                            "No personal timeline photos found yet.",
                        ))
                        .size(13.0)
                        .color(pal.text_muted),
                    );
                }
                let avatars_snap = self.feed_avatars.clone();
                ui.horizontal_wrapped(|ui| {
                    for item in &avatars_snap {
                        let tkey = format!("fava_{}", crate::crypto::md5_hex(&item.thumbnail));
                        if !self.sticker_textures.contains_key(&tkey)
                            && self.loading_stickers.insert(tkey.clone())
                        {
                            if let Some(tx) = WORKER_TX.get() {
                                let _ = tx.send(WorkerCmd::FetchStickerImage {
                                    key: tkey.clone(),
                                    url: item.thumbnail.clone(),
                                });
                            }
                        }
                        let resp = if let Some(tex) = self
                            .sticker_textures
                            .get(&tkey)
                            .filter(|t| t.size()[0] > 2 && t.size()[1] > 2)
                        {
                            crate::gui::mark_texture_used(&tkey);
                            let ts = tex.size_vec2();
                            let uv = feed_cover_uv(ts.x, ts.y, 130.0, 130.0);
                            ui.add(
                                egui::Image::new(tex)
                                    .uv(uv)
                                    .fit_to_exact_size(Vec2::splat(130.0))
                                    .maintain_aspect_ratio(false)
                                    .rounding(Rounding::same(8.0))
                                    .sense(Sense::click()),
                            )
                        } else {
                            let (r, resp) = ui.allocate_exact_size(Vec2::splat(130.0), Sense::click());
                            ui.painter()
                                .rect_filled(r, Rounding::same(8.0), pal.bg_input);
                            draw_icon_image(ui.painter(), r.center(), 20.0, pal.text_muted);
                            resp
                        };
                        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            let hd = self.request_hd_texture(&item.url);
                            self.image_viewer = Some(ImageViewerModal {
                                tex_key: tkey,
                                hd_tex_key: hd,
                                sr_tex_key: None,
                                full_url: item.url.clone(),
                                title: if en {
                                    format!("Timeline photo ({})", item.photo_id)
                                } else {
                                    format!("Ảnh Nhật ký ({})", item.photo_id)
                                },
                                sender: self.user_name.clone(),
                                time: String::new(),
                                zoom: 1.0,
                                pan: Vec2::ZERO,
                                gallery: Vec::new(),
                                gallery_index: 0,
                            });
                        }
                    }
                });
            });
    }
}

/// Fit a single feed photo inside `(max_w, max_h)` while preserving its aspect ratio.
fn feed_single_image_size(
    tex_size: Option<Vec2>,
    meta_dims: (u32, u32),
    max_w: f32,
    max_h: f32,
) -> Vec2 {
    let safe_max_w = if max_w.is_finite() && max_w > 1.0 {
        max_w
    } else {
        420.0
    };
    let safe_max_h = if max_h.is_finite() && max_h > 1.0 {
        max_h
    } else {
        420.0
    };
    let intrinsic = tex_size
        .filter(|s| s.x.is_finite() && s.y.is_finite() && s.x > 2.0 && s.y > 2.0)
        .or_else(|| {
            (meta_dims.0 > 0 && meta_dims.1 > 0)
                .then(|| Vec2::new(meta_dims.0 as f32, meta_dims.1 as f32))
        });
    let Some(dims) = intrinsic else {
        return Vec2::new(safe_max_w.min(360.0), safe_max_h.min(240.0));
    };
    let scale = (safe_max_w / dims.x).min(safe_max_h / dims.y).min(2.0);
    Vec2::new((dims.x * scale).max(1.0), (dims.y * scale).max(1.0))
}

/// Compute center-crop UV coordinates so an image fills `target_w x target_h` without stretching.
fn feed_cover_uv(tex_w: f32, tex_h: f32, target_w: f32, target_h: f32) -> Rect {
    if !tex_w.is_finite()
        || !tex_h.is_finite()
        || !target_w.is_finite()
        || !target_h.is_finite()
        || tex_w <= 0.0
        || tex_h <= 0.0
        || target_w <= 0.0
        || target_h <= 0.0
    {
        return Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    }
    let src_aspect = tex_w / tex_h;
    let dst_aspect = target_w / target_h;
    if src_aspect > dst_aspect {
        let span = (dst_aspect / src_aspect).clamp(0.0, 1.0);
        let start = (1.0 - span) * 0.5;
        Rect::from_min_max(Pos2::new(start, 0.0), Pos2::new(start + span, 1.0))
    } else {
        let span = (src_aspect / dst_aspect).clamp(0.0, 1.0);
        let start = (1.0 - span) * 0.5;
        Rect::from_min_max(Pos2::new(0.0, start), Pos2::new(1.0, start + span))
    }
}

/// Choose feed collage columns so 2 or 4 photos sit two-wide and 3/5/6 sit three-wide.
fn feed_grid_columns(count: usize) -> usize {
    match count {
        0..=2 | 4 => 2,
        _ => 3,
    }
}

fn is_usable_feed_avatar(url: &str) -> bool {
    let trimmed = url.trim();
    !trimmed.is_empty()
        && !trimmed.ends_with("/default")
        && !trimmed.contains("default_avatar")
        && !trimmed.contains("avatar_default")
        && (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
}

/// Resolve a feed author's display name and avatar URL against local profiles, threads, and member caches.
#[allow(clippy::too_many_arguments)]
fn resolve_feed_author_identity(
    uid: &str,
    raw_display_name: &str,
    raw_zalo_name: &str,
    raw_avatar_url: &str,
    my_uin: &str,
    my_name: &str,
    my_avatar: Option<&str>,
    profiles: &[crate::feed::SocialUserProfile],
    threads: &[Thread],
    group_members_map: &HashMap<String, Vec<crate::chat::SidebarMember>>,
    en: bool,
) -> (String, String) {
    let clean_uid = crate::feed::clean_feed_uid(uid);
    let clean_my_uin = crate::feed::clean_feed_uid(my_uin);

    let mut best_name = if !crate::feed::is_placeholder_author_name(raw_display_name, &clean_uid) {
        raw_display_name.trim().to_string()
    } else if !crate::feed::is_placeholder_author_name(raw_zalo_name, &clean_uid) {
        raw_zalo_name.trim().to_string()
    } else {
        String::new()
    };

    let mut best_ava = if is_usable_feed_avatar(raw_avatar_url) {
        crate::feed::normalize_social_media_url(raw_avatar_url)
    } else {
        String::new()
    };

    if clean_uid == "0" || (!clean_my_uin.is_empty() && clean_uid == clean_my_uin) {
        if best_name.is_empty() && !crate::feed::is_placeholder_author_name(my_name, &clean_my_uin)
        {
            best_name = my_name.trim().to_string();
        }
        if best_ava.is_empty() {
            if let Some(ava) = my_avatar.filter(|u| is_usable_feed_avatar(u)) {
                best_ava = crate::feed::normalize_social_media_url(ava);
            }
        }
    }

    if (best_name.is_empty() || best_ava.is_empty()) && !clean_uid.is_empty() {
        if let Some(prof) = profiles
            .iter()
            .find(|p| crate::feed::clean_feed_uid(&p.uid) == clean_uid)
        {
            if best_name.is_empty() {
                if !crate::feed::is_placeholder_author_name(&prof.display_name, &clean_uid) {
                    best_name = prof.display_name.trim().to_string();
                } else if !crate::feed::is_placeholder_author_name(&prof.zalo_name, &clean_uid) {
                    best_name = prof.zalo_name.trim().to_string();
                } else if !crate::feed::is_placeholder_author_name(&prof.username, &clean_uid) {
                    best_name = prof.username.trim().to_string();
                }
            }
            if best_ava.is_empty() && is_usable_feed_avatar(&prof.avatar_url) {
                best_ava = crate::feed::normalize_social_media_url(&prof.avatar_url);
            }
        }
    }

    if (best_name.is_empty() || best_ava.is_empty()) && !clean_uid.is_empty() {
        if let Some(t) = threads
            .iter()
            .find(|t| !t.is_group && crate::feed::clean_feed_uid(&t.id) == clean_uid)
        {
            if best_name.is_empty()
                && !crate::chat::is_cloud_thread(t, "")
                && !crate::feed::is_placeholder_author_name(&t.name, &clean_uid)
            {
                best_name = t.name.trim().to_string();
            }
            if best_ava.is_empty() {
                if let Some(ava) = t.avatar.as_deref().filter(|u| is_usable_feed_avatar(u)) {
                    best_ava = crate::feed::normalize_social_media_url(ava);
                }
            }
        }
    }

    if (best_name.is_empty() || best_ava.is_empty()) && !clean_uid.is_empty() {
        let all_members = group_members_map
            .values()
            .flatten()
            .chain(threads.iter().flat_map(|t| t.presentation.members.iter()));
        for m in all_members {
            if crate::feed::clean_feed_uid(&m.id) != clean_uid {
                continue;
            }
            if best_name.is_empty() && !crate::feed::is_placeholder_author_name(&m.name, &clean_uid)
            {
                best_name = m.name.trim().to_string();
            }
            if best_ava.is_empty() {
                if let Some(ava) = m.avatar.as_deref().filter(|u| is_usable_feed_avatar(u)) {
                    best_ava = crate::feed::normalize_social_media_url(ava);
                }
            }
            if !best_name.is_empty() && !best_ava.is_empty() {
                break;
            }
        }
    }

    if best_name.is_empty() {
        best_name = crate::gui::theme::tr(en, "Người dùng Zalo", "Zalo User").to_string();
    }

    (best_name, best_ava)
}

/// Resolve the true timestamp string for a chat-derived `shared_media_` card when `m.ts` exists.
fn resolve_shared_media_date_str(
    feed_id: &str,
    author_uid: &str,
    media_list: &[crate::feed::FeedMedia],
    default_date: &str,
    threads: &[Thread],
) -> String {
    if !feed_id.starts_with("shared_media_") {
        return default_date.to_string();
    }
    let clean_uid = crate::feed::clean_feed_uid(author_uid);
    if let Some(thread) = threads
        .iter()
        .find(|t| !t.is_group && crate::feed::clean_feed_uid(&t.id) == clean_uid)
    {
        let mut best_ts: i64 = 0;
        for med in media_list {
            if let Some(msg) = thread.messages.iter().find(|m| m.id == med.photo_id) {
                let norm = crate::clock::normalize_ts_ms(msg.ts);
                if norm > best_ts {
                    best_ts = norm;
                }
            }
        }
        if best_ts > 0 {
            let formatted = crate::feed::format_vn_timestamp_ms(best_ts);
            if !formatted.is_empty() {
                return formatted;
            }
        }
    }
    default_date.to_string()
}

/// Collect incoming 1-1 friend photos for feed preview without attributing outgoing user photos to friends.
fn collect_friend_shared_media_from_threads(
    threads: &[Thread],
    my_uin: &str,
) -> (Vec<String>, HashMap<String, Vec<crate::feed::FeedMedia>>) {
    let mut friend_uids = Vec::new();
    let mut shared_media_by_uid: HashMap<String, Vec<crate::feed::FeedMedia>> = HashMap::new();
    let clean_my_uin = crate::feed::clean_feed_uid(my_uin);
    for t in threads {
        let tid = crate::feed::clean_feed_uid(&t.id);
        let looks_like_group = tid.starts_with("group_")
            || (tid.starts_with('g')
                && tid.len() > 1
                && tid[1..].chars().all(|c| c.is_ascii_digit()));
        if t.is_group
            || tid.is_empty()
            || tid == "0"
            || (!clean_my_uin.is_empty() && tid == clean_my_uin)
            || looks_like_group
            || crate::chat::is_cloud_thread(t, "")
        {
            continue;
        }
        friend_uids.push(tid.clone());
        let mut photos = Vec::new();
        for m in t.messages.iter().rev() {
            if m.is_outgoing
                || m.kind == crate::message_model::MessageKind::Delete
                || m.sender.trim() == "Tôi"
                || m.sender.trim() == "Zalo"
            {
                continue;
            }
            let trimmed_text = m.text.trim();
            if trimmed_text == "[Tin nhắn đã thu hồi]"
                || trimmed_text.starts_with("[Đã thu hồi]")
            {
                continue;
            }
            let wire_sender = m
                .wire_ref
                .sender
                .as_ref()
                .and_then(|v| {
                    v.as_str()
                        .map(|s| crate::feed::clean_feed_uid(s))
                        .or_else(|| v.as_u64().map(|n| n.to_string()))
                        .or_else(|| v.as_i64().map(|n| n.to_string()))
                })
                .unwrap_or_default();
            if wire_sender == "0" || (!clean_my_uin.is_empty() && wire_sender == clean_my_uin) {
                continue;
            }
            let is_photo = m.link_src.as_deref() == Some("Hình ảnh Zalo")
                || crate::chat::is_photo_prefix_text(trimmed_text);
            if !is_photo {
                continue;
            }
            if let Some(thumb) = m
                .link_thumb
                .as_deref()
                .or(m.link_url.as_deref())
                .filter(|u| !u.is_empty())
            {
                let full = m.link_url.as_deref().unwrap_or(thumb).to_string();
                photos.push(crate::feed::FeedMedia {
                    photo_id: m.id.clone(),
                    media_type: "image".to_string(),
                    url: full,
                    thumbnail: thumb.to_string(),
                    width: 0,
                    height: 0,
                });
                if photos.len() >= 6 {
                    break;
                }
            }
        }
        if !photos.is_empty() {
            shared_media_by_uid.insert(tid, photos);
        }
    }
    (friend_uids, shared_media_by_uid)
}

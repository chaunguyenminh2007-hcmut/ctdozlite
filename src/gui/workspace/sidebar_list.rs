use super::*;
/// Computes exact pixels reserved on the right side of a sidebar thread row header.
fn compute_thread_row_reserved_right(
    time_w: f32,
    is_pinned: bool,
    is_muted: bool,
    is_locked: bool,
) -> f32 {
    crate::gui::layout::compute_thread_row_reserved_right(time_w, is_pinned, is_muted, is_locked)
}

fn trim_hhmmss_fallback(fallback: &str) -> &str {
    let b = fallback.as_bytes();
    if b.len() == 8
        && b[2] == b':'
        && b[5] == b':'
        && b[0].is_ascii_digit()
        && b[1].is_ascii_digit()
        && b[3].is_ascii_digit()
        && b[4].is_ascii_digit()
        && b[6].is_ascii_digit()
        && b[7].is_ascii_digit()
    {
        &fallback[..5]
    } else {
        fallback
    }
}

fn format_sidebar_time(ts_raw: i64, now_unix_secs: i64, fallback: &str) -> String {
    use chrono::{Datelike, Timelike};
    let clean_fb = trim_hhmmss_fallback(fallback);
    if ts_raw <= 0 {
        return clean_fb.to_string();
    }
    let secs = if ts_raw > 10_000_000_000 {
        ts_raw / 1000
    } else {
        ts_raw
    };
    let (Some(utc_dt), Some(now_utc)) = (
        chrono::DateTime::from_timestamp(secs, 0),
        chrono::DateTime::from_timestamp(now_unix_secs, 0),
    ) else {
        return clean_fb.to_string();
    };
    let dt = utc_dt.with_timezone(&chrono::Local);
    let now_dt = now_utc.with_timezone(&chrono::Local);
    if dt.date_naive() == now_dt.date_naive() {
        format!("{:02}:{:02}", dt.hour(), dt.minute())
    } else if dt.year() == now_dt.year() {
        format!("{:02}/{:02}", dt.day(), dt.month())
    } else {
        format!("{:02}/{:02}/{:02}", dt.day(), dt.month(), dt.year().rem_euclid(100))
    }
}

/// Whether a thread should appear in the sidebar's visible stranger list.
fn is_visible_stranger_thread(
    thread: &Thread,
    friend_ids: &HashSet<String>,
    friends_loaded: bool,
    my_uin: &str,
    status_map: &HashMap<String, crate::chat::FriendshipStatus>,
    is_hidden: bool,
    has_messages: bool,
) -> bool {
    !is_hidden
        && has_messages
        && crate::chat::is_stranger_thread(thread, friend_ids, friends_loaded, my_uin, status_map)
}

/// Determines whether a conversation belongs in the active sidebar tab or drawer.
/// Strangers and Official Accounts (OA) stay hidden from `All` and `Direct` when browsing without
/// a search query, appearing in their dedicated `Strangers` and `OA` tabs (or strangers drawer).
fn thread_matches_sidebar_filter(
    filter: ThreadFilter,
    is_group: bool,
    is_stranger: bool,
    is_oa: bool,
    in_strangers_drawer: bool,
    query_empty: bool,
) -> bool {
    if in_strangers_drawer {
        return is_stranger;
    }
    match filter {
        ThreadFilter::All => !query_empty || (!is_stranger && !is_oa),
        ThreadFilter::Direct => !is_group && (!query_empty || (!is_stranger && !is_oa)),
        ThreadFilter::Groups => is_group,
        ThreadFilter::Strangers => is_stranger,
        ThreadFilter::Oa => is_oa,
    }
}

/// Cached sidebar filter+sort result.
pub(crate) struct ThreadListCacheEntry {
    query: String,
    filter: String,
    len: usize,
    fingerprint: u64,
    selected: usize,
    db_ready: bool,
    strangers_drawer_open: bool,
    friends_loaded: bool,
    friend_ids_len: usize,
    en: bool,
    indices: Vec<usize>,
    msg_hits: crate::gui::MsgHits,
    at: std::time::Instant,
}

pub(crate) type ThreadListCache = Option<ThreadListCacheEntry>;

impl ZaloGuiApp {
    pub(super) fn render_conversation_sidebar(
        &mut self,
        ctx: &egui::Context,
        pal: &ThemePalette,
        en: bool,
        screen_w: f32,
        sidebar_is_rail: bool,
    ) {
        let alloc = crate::gui::layout::compute_pane_allocation(
            screen_w,
            self.preferred_sidebar_w,
            self.sidebar_collapsed,
            self.info_drawer_open,
            self.narrow_pane_showing_chat,
        );
        if !alloc.show_sidebar {
            return;
        }
        let is_narrow_w = screen_w < crate::gui::layout::COMPACT_RAIL_MAX_W;
        let constrained_id = Id::new("sidebar_width_constrained_flag");
        let last_panel_w_id = Id::new("sidebar_last_actual_w");
        let was_constrained: bool =
            ctx.data(|d| d.get_temp::<bool>(constrained_id)).unwrap_or(false);
        let constrained_now = !alloc.single_pane
            && !alloc.sidebar_is_rail
            && alloc.sidebar_max_w + 1.0 < self.preferred_sidebar_w;
        let unconstraining_now = !alloc.single_pane
            && !alloc.sidebar_is_rail
            && was_constrained
            && !constrained_now;
        ctx.data_mut(|d| d.insert_temp(constrained_id, constrained_now));

        let (sidebar_id, mut sidebar_min_w, mut sidebar_max_w, sidebar_default_w) =
            if alloc.single_pane {
                let w = screen_w.max(280.0);
                ("conversation_sidebar_single", w, w, w)
            } else if alloc.sidebar_is_rail {
                ("conversation_sidebar_narrow", 68.0_f32, 68.0_f32, 68.0_f32)
            } else {
                (
                    "conversation_sidebar",
                    alloc.sidebar_min_w,
                    alloc.sidebar_max_w,
                    alloc.sidebar_default_w,
                )
            };
        if unconstraining_now {
            let snap_w = self.preferred_sidebar_w.clamp(sidebar_min_w, sidebar_max_w);
            sidebar_min_w = snap_w;
            sidebar_max_w = snap_w;
        }
        let sidebar_safe_max_w = sidebar_max_w.max(sidebar_min_w);
        egui::SidePanel::left(sidebar_id)
            .resizable(!alloc.sidebar_is_rail && !alloc.single_pane)
            .default_width(sidebar_default_w)
            .width_range(sidebar_min_w..=sidebar_safe_max_w)
            .frame(
                egui::Frame::none()
                    .fill(pal.bg_sidebar)
                    .stroke(Stroke::new(1.0_f32, pal.border)),
            )
            .show(ctx, |ui| {
                ui.set_min_width(ui.available_width());
                if !alloc.single_pane && !alloc.sidebar_is_rail {
                    let cur_w = ui.max_rect().width();
                    let prev_w = ctx.data(|d| d.get_temp::<f32>(last_panel_w_id));
                    if !constrained_now
                        && !unconstraining_now
                        && prev_w.is_some_and(|pw| (cur_w - pw).abs() > 0.5)
                    {
                        self.preferred_sidebar_w = cur_w.clamp(200.0, 420.0);
                    }
                    ctx.data_mut(|d| d.insert_temp(last_panel_w_id, cur_w));
                }
                let mut stranger_indices: Vec<usize> = self
                    .threads
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| {
                        let is_hid = self.is_thread_hidden(&t.id, t.presentation.hidden);
                        let has_msg = !t.messages.is_empty() || !t.preview.trim().is_empty();
                        is_visible_stranger_thread(
                            t,
                            &self.friend_ids,
                            self.friends_loaded,
                            &self.user_uin,
                            &self.friend_status_map,
                            is_hid,
                            has_msg,
                        )
                    })
                    .map(|(idx, _)| idx)
                    .collect();
                stranger_indices.sort_by(|&a, &b| {
                    let ts_a = self.threads[a]
                        .messages
                        .last()
                        .map(|m| normalize_ts_ms(m.ts))
                        .unwrap_or(0);
                    let ts_b = self.threads[b]
                        .messages
                        .last()
                        .map(|m| normalize_ts_ms(m.ts))
                        .unwrap_or(0);
                    ts_b.cmp(&ts_a)
                });
                let stranger_cnt = stranger_indices.len();
                let stranger_unread_total: usize = stranger_indices
                    .iter()
                    .map(|&idx| {
                        self.unread_counts
                            .get(&self.threads[idx].id)
                            .copied()
                            .unwrap_or(0)
                    })
                    .sum();
                let oa_cnt: usize = self
                    .threads
                    .iter()
                    .filter(|t| {
                        let is_hid = self.is_thread_hidden(&t.id, t.presentation.hidden);
                        let has_msg = !t.messages.is_empty() || !t.preview.trim().is_empty();
                        !is_hid && has_msg && crate::chat::is_oa_thread(t)
                    })
                    .count();
                if stranger_cnt == 0 && self.strangers_drawer_open {
                    self.strangers_drawer_open = false;
                }
                egui::Frame::none()
                    .inner_margin(Margin {
                        left: if sidebar_is_rail { 4.0 } else { 12.0 },
                        right: if sidebar_is_rail { 4.0 } else { 12.0 },
                        top: 12.0,
                        bottom: 8.0,
                    })
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        if sidebar_is_rail {
                            // Compact rail: expand button at top + icon-only search / lookup button
                            ui.vertical_centered(|ui| {
                                let (exp_r, exp_resp) =
                                    ui.allocate_exact_size(Vec2::new(42.0, 30.0), Sense::click());
                                ui.painter().rect_filled(
                                    exp_r,
                                    Rounding::same(8.0),
                                    if exp_resp.hovered() {
                                        pal.bg_hover
                                    } else {
                                        pal.bg_input
                                    },
                                );
                                ui.painter().rect_stroke(
                                    exp_r,
                                    Rounding::same(8.0),
                                    Stroke::new(1.0_f32, pal.border),
                                );
                                ui.painter().text(
                                    exp_r.center(),
                                    egui::Align2::CENTER_CENTER,
                                    "»",
                                    FontId::proportional(15.0),
                                    pal.primary_hover,
                                );
                                let exp_tip = if is_narrow_w {
                                    tr(
                                        en,
                                        "Mở rộng cửa sổ & thoát chế độ thu gọn",
                                        "Expand window & exit compact mode",
                                    )
                                } else {
                                    tr(
                                        en,
                                        "Mở rộng danh sách hội thoại",
                                        "Expand conversation list",
                                    )
                                };
                                let exp_resp = exp_resp
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(exp_tip);
                                let (_, exp_act) = crate::gui::theme::a11y_button(
                                    ui,
                                    exp_resp,
                                    exp_tip,
                                    true,
                                    pal,
                                    Rounding::same(8.0),
                                    false,
                                );
                                if exp_act {
                                    if is_narrow_w {
                                        self.expand_window_from_narrow(ctx);
                                    } else {
                                        self.sidebar_collapsed = false;
                                        ctx.request_repaint();
                                    }
                                }

                                ui.add_space(6.0);

                                let (srch_r, srch_resp) =
                                    ui.allocate_exact_size(Vec2::new(42.0, 32.0), Sense::click());
                                ui.painter()
                                    .rect_filled(srch_r, Rounding::same(8.0), pal.bg_input);
                                ui.painter().rect_stroke(
                                    srch_r,
                                    Rounding::same(8.0),
                                    Stroke::new(1.0_f32, pal.border),
                                );
                                draw_icon_search(
                                    ui.painter(),
                                    srch_r.center(),
                                    16.0,
                                    pal.primary_hover,
                                );
                                let srch_tip = tr(
                                    en,
                                    "Mở rộng thanh hội thoại và tìm kiếm",
                                    "Expand sidebar and search",
                                );
                                let srch_resp = srch_resp
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(srch_tip);
                                let (_, srch_act) = crate::gui::theme::a11y_button(
                                    ui,
                                    srch_resp,
                                    srch_tip,
                                    true,
                                    pal,
                                    Rounding::same(8.0),
                                    false,
                                );
                                if srch_act {
                                    self.sidebar_search_focus_pending = true;
                                    if is_narrow_w {
                                        self.expand_window_from_narrow(ctx);
                                    } else {
                                        self.sidebar_collapsed = false;
                                        ctx.request_repaint();
                                    }
                                }
                            });
                            ui.add_space(6.0);
                        } else {
                            if alloc.single_pane {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    ui.label(
                                        RichText::new("ctdozlite")
                                            .size(14.0)
                                            .color(pal.text_primary)
                                            .strong(),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui
                                            .add_sized(
                                                Vec2::new(30.0, 28.0),
                                                egui::Button::new(RichText::new(lucide::SETTINGS).size(13.5))
                                                    .fill(pal.bg_input)
                                                    .stroke(Stroke::new(1.0_f32, pal.border)),
                                            )
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .on_hover_text(tr(en, "Cài đặt", "Settings"))
                                            .clicked()
                                        {
                                            self.settings_modal_open = !self.settings_modal_open;
                                            if self.settings_modal_open {
                                                self.refresh_account_menu_accounts();
                                            }
                                        }
                                        if ui
                                            .add_sized(
                                                Vec2::new(30.0, 28.0),
                                                egui::Button::new(RichText::new(lucide::USERS).size(13.5))
                                                    .fill(pal.bg_input)
                                                    .stroke(Stroke::new(1.0_f32, pal.border)),
                                            )
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .on_hover_text(tr(en, "Danh bạ", "Contacts"))
                                            .clicked()
                                        {
                                            self.contacts_view_open = true;
                                            self.feed_modal_open = false;
                                        }
                                        if ui
                                            .add_sized(
                                                Vec2::new(30.0, 28.0),
                                                egui::Button::new(RichText::new(lucide::NEWSPAPER).size(13.5))
                                                    .fill(pal.bg_input)
                                                    .stroke(Stroke::new(1.0_f32, pal.border)),
                                            )
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .on_hover_text(tr(en, "Nhật ký", "Feed"))
                                            .clicked()
                                        {
                                            self.feed_modal_open = true;
                                            self.contacts_view_open = false;
                                        }
                                        if ui
                                            .add_sized(
                                                Vec2::new(30.0, 28.0),
                                                egui::Button::new(RichText::new("»").size(13.5))
                                                    .fill(pal.bg_input)
                                                    .stroke(Stroke::new(1.0_f32, pal.border)),
                                            )
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .on_hover_text(tr(
                                                en,
                                                "Mở rộng cửa sổ",
                                                "Expand window",
                                            ))
                                            .clicked()
                                        {
                                            self.expand_window_from_narrow(ctx);
                                        }
                                    });
                                });
                                ui.add_space(6.0);
                            }
                            // Search Box + Quick Phone Lookup (`+👤`) + Collapse Rail (`«`) Button
                            let avail_row_w = ui.available_width();
                            let mut trigger_phone_lookup: Option<String> = None;
                            let mut active_search_chips: Vec<String> = Vec::new();
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                let search_box_w = (avail_row_w - 72.0).max(96.0);
                                let has_q = !self.search_query.is_empty();
                                let (sbox_rect, _) = ui.allocate_exact_size(
                                    Vec2::new(search_box_w, 32.0),
                                    Sense::hover(),
                                );
                                ui.painter().rect_filled(
                                    sbox_rect,
                                    Rounding::same(16.0),
                                    pal.bg_input,
                                );
                                let edit_min_x = sbox_rect.left() + 30.0;
                                let edit_max_x = (sbox_rect.right()
                                    - if has_q { 28.0 } else { 10.0 })
                                .max(edit_min_x + 24.0);
                                let edit_rect = Rect::from_min_max(
                                    Pos2::new(edit_min_x, sbox_rect.top() + 4.0),
                                    Pos2::new(edit_max_x, sbox_rect.bottom() - 4.0),
                                );
                                // Issue #133: Use a clipped child UI instead of `ui.put` so:
                                // 1) `ui.horizontal` cursor is NOT advanced a second time (which pushed `+👤` out of bounds).
                                // 2) Long hint / query text is strictly clipped inside `edit_rect` and never overlaps
                                //    the clear `X` button or `+👤` button when focused/active.
                                let mut edit_ui = ui.new_child(
                                    egui::UiBuilder::new()
                                        .max_rect(edit_rect)
                                        .layout(Layout::left_to_right(Align::Center)),
                                );
                                edit_ui.set_clip_rect(edit_rect.intersect(ui.clip_rect()));
                                let s_resp = edit_ui
                                    .add(
                                        egui::TextEdit::singleline(&mut self.search_query)
                                            .id(Id::new("sidebar_search_input"))
                                            .frame(false)
                                            .clip_text(true)
                                            .hint_text(tr(en, "Tìm kiếm", "Search"))
                                            .desired_width(edit_rect.width()),
                                    )
                                    .on_hover_text(tr(
                                        en,
                                        "Tìm hội thoại, SĐT hoặc tin nhắn (hỗ trợ bộ lọc: from: in: has:link|file|image|voice is:starred|pinned #tag \"cụm từ\")",
                                        "Search conversations, phone numbers, or messages (filters: from: in: has:link|file|image|voice is:starred|pinned #tag \"phrase\")",
                                    ));
                                if self.sidebar_search_focus_pending {
                                    s_resp.request_focus();
                                    self.sidebar_search_focus_pending = false;
                                }
                                let search_active = s_resp.has_focus() || has_q;
                                ui.painter().rect_stroke(
                                    sbox_rect,
                                    Rounding::same(16.0),
                                    Stroke::new(
                                        if s_resp.has_focus() { 1.3_f32 } else { 1.0_f32 },
                                        if search_active {
                                            pal.primary.linear_multiply(if s_resp.has_focus() {
                                                0.9
                                            } else {
                                                0.65
                                            })
                                        } else {
                                            pal.border
                                        },
                                    ),
                                );
                                draw_icon_search(
                                    ui.painter(),
                                    Pos2::new(sbox_rect.left() + 16.0, sbox_rect.center().y),
                                    13.5,
                                    if search_active {
                                        pal.primary_hover
                                    } else {
                                        pal.text_muted
                                    },
                                );
                                // Chip hiển thị filter operator đang dùng (WaveA2) — đặt ở hàng dưới thanh tìm kiếm để không đè viền trên (#133).
                                {
                                    let pq = crate::store::parse_search_query(&self.search_query);
                                    if let Some(f) = &pq.from {
                                        active_search_chips.push(format!("from:{f}"));
                                    }
                                    if let Some(t) = &pq.in_thread {
                                        active_search_chips.push(format!("in:{t}"));
                                    }
                                    for h in &pq.has {
                                        active_search_chips.push(match h {
                                            crate::store::SearchHas::Link => "has:link".to_string(),
                                            crate::store::SearchHas::File => "has:file".to_string(),
                                            crate::store::SearchHas::Image => "has:image".to_string(),
                                            crate::store::SearchHas::Voice => "has:voice".to_string(),
                                        });
                                    }
                                    if pq.is_starred {
                                        active_search_chips.push("is:starred".to_string());
                                    }
                                    if pq.is_pinned {
                                        active_search_chips.push("is:pinned".to_string());
                                    }
                                }
                                let is_ime_busy = self.ime_is_cjk && (self.ime_active || self.ime_just_committed);
                                if is_ime_busy && s_resp.lost_focus() {
                                    s_resp.request_focus();
                                }
                                let s_enter = (s_resp.lost_focus() || s_resp.has_focus())
                                    && ui.input(|i| i.key_pressed(Key::Enter))
                                    && !is_ime_busy;
                                let digits_cnt = self
                                    .search_query
                                    .chars()
                                    .filter(|c| c.is_ascii_digit())
                                    .count();
                                if s_enter && digits_cnt >= 8 {
                                    trigger_phone_lookup =
                                        Some(self.search_query.trim().to_string());
                                }
                                if has_q {
                                    let clr_rect = Rect::from_center_size(
                                        Pos2::new(sbox_rect.right() - 15.0, sbox_rect.center().y),
                                        Vec2::new(18.0, 18.0),
                                    );
                                    let clr_resp = ui.interact(
                                        clr_rect,
                                        Id::new("sidebar_search_clear_btn"),
                                        Sense::click(),
                                    );
                                    if clr_resp.hovered() {
                                        ui.painter().circle_filled(
                                            clr_rect.center(),
                                            8.5,
                                            pal.bg_hover,
                                        );
                                    }
                                    draw_lucide_icon(
                                        ui.painter(),
                                        clr_rect.center(),
                                        lucide::X,
                                        11.5,
                                        if clr_resp.hovered() {
                                            pal.text_primary
                                        } else {
                                            pal.text_muted
                                        },
                                    );
                                    if clr_resp
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(tr(en, "Xóa tìm kiếm", "Clear search"))
                                        .clicked()
                                    {
                                        self.search_query.clear();
                                    }
                                }

                                // Add Friend / Lookup by Phone Button (`+👤`)
                                let (add_rect, add_resp) =
                                    ui.allocate_exact_size(Vec2::new(32.0, 32.0), Sense::click());
                                ui.painter().rect_filled(
                                    add_rect,
                                    Rounding::same(8.0),
                                    if self.phone_modal_open {
                                        pal.primary.linear_multiply(0.22)
                                    } else if add_resp.hovered() {
                                        pal.bg_hover
                                    } else {
                                        pal.bg_input
                                    },
                                );
                                ui.painter().rect_stroke(
                                    add_rect,
                                    Rounding::same(8.0),
                                    Stroke::new(
                                        1.0_f32,
                                        if self.phone_modal_open || add_resp.hovered() {
                                            pal.primary
                                        } else {
                                            pal.border
                                        },
                                    ),
                                );
                                draw_icon_user_plus(
                                    ui.painter(),
                                    add_rect.center(),
                                    16.5,
                                    if self.phone_modal_open || add_resp.hovered() {
                                        pal.primary_hover
                                    } else {
                                        pal.text_secondary
                                    },
                                );
                                if add_resp
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(tr(
                                        en,
                                        "Tìm kiếm số điện thoại Zalo & Kết bạn",
                                        "Look up Zalo phone number & Add friend",
                                    ))
                                    .clicked()
                                {
                                    self.phone_modal_open = true;
                                    let digits_cnt = self
                                        .search_query
                                        .chars()
                                        .filter(|c| c.is_ascii_digit())
                                        .count();
                                    if digits_cnt >= 8 && self.phone_modal_input.is_empty() {
                                        self.phone_modal_input =
                                            self.search_query.trim().to_string();
                                    }
                                }

                                // Collapse Sidebar to Icon Rail Button (`«`)
                                let (col_rect, col_resp) =
                                    ui.allocate_exact_size(Vec2::new(28.0, 32.0), Sense::click());
                                ui.painter().rect_filled(
                                    col_rect,
                                    Rounding::same(8.0),
                                    if col_resp.hovered() {
                                        pal.bg_hover
                                    } else {
                                        pal.bg_input
                                    },
                                );
                                ui.painter().rect_stroke(
                                    col_rect,
                                    Rounding::same(8.0),
                                    Stroke::new(1.0_f32, pal.border),
                                );
                                ui.painter().text(
                                    col_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    "«",
                                    FontId::proportional(14.0),
                                    if col_resp.hovered() {
                                        pal.primary_hover
                                    } else {
                                        pal.text_secondary
                                    },
                                );
                                if col_resp
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(tr(
                                        en,
                                        "Thu gọn danh sách thành thanh biểu tượng",
                                        "Collapse list to icon rail",
                                    ))
                                    .clicked()
                                {
                                    self.sidebar_collapsed = true;
                                    ctx.request_repaint();
                                }
                            });
                            if !active_search_chips.is_empty() {
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
                                    for chip in &active_search_chips {
                                        egui::Frame::none()
                                            .fill(pal.soft_tint(pal.primary))
                                            .stroke(Stroke::new(
                                                0.8_f32,
                                                pal.soft_stroke(pal.primary),
                                            ))
                                            .rounding(Rounding::same(6.0))
                                            .inner_margin(Margin::symmetric(6.0, 2.0))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new(chip)
                                                        .size(10.0)
                                                        .color(pal.primary_hover)
                                                        .strong(),
                                                );
                                            });
                                    }
                                });
                            }

                            if let Some(phone_str) = trigger_phone_lookup {
                                self.trigger_phone_lookup(phone_str);
                            }
                            ui.add_space(10.0);

                            let avail_tab_w = ui.available_width();
                            let tight_tabs = avail_tab_w < 340.0;
                            let tab_gap = if tight_tabs { 6.0 } else { 10.0 };
                            let tab_font_sz = if tight_tabs { 11.4 } else { 12.0 };
                            let group_tab_cnt =
                                self.threads.iter().filter(|t| t.is_group).count();
                            let group_tab_label = if group_tab_cnt > 0 {
                                format!(
                                    "{} ({group_tab_cnt})",
                                    crate::gui::theme::tr(en, "Nhóm", "Groups")
                                )
                            } else {
                                crate::gui::theme::tr(en, "Nhóm", "Groups").to_string()
                            };
                            let stranger_base =
                                crate::gui::theme::tr(en, "Người lạ", "Strangers");
                            let stranger_tab_label = if stranger_unread_total > 0 {
                                format!("{stranger_base} ({stranger_unread_total})")
                            } else if stranger_cnt > 0 {
                                format!("{stranger_base} ({stranger_cnt})")
                            } else {
                                stranger_base.to_string()
                            };
                            let oa_tab_label = if oa_cnt > 0 {
                                format!("OA ({oa_cnt})")
                            } else {
                                "OA".to_string()
                            };
                            let tab_defs: [(ThreadFilter, String); 5] = [
                                (
                                    ThreadFilter::All,
                                    crate::gui::theme::tr(en, "Tất cả", "All").to_string(),
                                ),
                                (
                                    ThreadFilter::Direct,
                                    crate::gui::theme::tr(en, "Cá nhân", "Direct").to_string(),
                                ),
                                (ThreadFilter::Groups, group_tab_label),
                                (ThreadFilter::Strangers, stranger_tab_label),
                                (ThreadFilter::Oa, oa_tab_label),
                            ];
                            let tab_widths: Vec<f32> = ui.fonts(|f| {
                                tab_defs
                                    .iter()
                                    .map(|(filter, label)| {
                                        let tw = f
                                            .layout_no_wrap(
                                                label.clone(),
                                                FontId::proportional(tab_font_sz),
                                                pal.text_primary,
                                            )
                                            .size()
                                            .x;
                                        let has_dot = *filter == ThreadFilter::Strangers
                                            && stranger_unread_total > 0;
                                        tw + if has_dot { 9.0 } else { 3.0 }
                                    })
                                    .collect()
                            });
                            let total_tabs_w: f32 = tab_widths.iter().sum::<f32>()
                                + tab_gap * (tab_defs.len().saturating_sub(1) as f32);
                            let active_filter = self.thread_filter;
                            let mut clicked_filter: Option<ThreadFilter> = None;
                            let mut render_filter_tabs = |ui: &mut egui::Ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(tab_gap, 4.0);
                                for ((filter, label), tab_w) in
                                    tab_defs.iter().zip(tab_widths.iter())
                                {
                                    let filter = *filter;
                                    let active = active_filter == filter;
                                    let has_stranger_dot =
                                        filter == ThreadFilter::Strangers && stranger_unread_total > 0;
                                    let (tab_rect, tab_resp) = ui.allocate_exact_size(
                                        Vec2::new(*tab_w, 28.0),
                                        Sense::click(),
                                    );
                                    let fg = if active {
                                        if filter == ThreadFilter::Strangers {
                                            pal.stranger_fg()
                                        } else {
                                            pal.primary_hover
                                        }
                                    } else if tab_resp.hovered() {
                                        pal.text_primary
                                    } else if has_stranger_dot {
                                        pal.stranger_fg()
                                    } else {
                                        pal.text_secondary
                                    };
                                    let text_cx = if has_stranger_dot {
                                        tab_rect.center().x - 3.0
                                    } else {
                                        tab_rect.center().x
                                    };
                                    ui.painter().text(
                                        Pos2::new(text_cx, tab_rect.top() + 8.0),
                                        egui::Align2::CENTER_CENTER,
                                        label,
                                        FontId::proportional(tab_font_sz),
                                        fg,
                                    );
                                    if has_stranger_dot {
                                        ui.painter().circle_filled(
                                            Pos2::new(tab_rect.right() - 3.0, tab_rect.top() + 5.0),
                                            2.6,
                                            pal.primary,
                                        );
                                    }
                                    if active {
                                        let line_y = tab_rect.bottom() - 1.0;
                                        let line_col = if filter == ThreadFilter::Strangers {
                                            pal.stranger_fg()
                                        } else {
                                            pal.primary
                                        };
                                        ui.painter().line_segment(
                                            [
                                                Pos2::new(tab_rect.left(), line_y),
                                                Pos2::new(tab_rect.right(), line_y),
                                            ],
                                            Stroke::new(2.2_f32, line_col),
                                        );
                                    }
                                    let tab_resp = tab_resp.on_hover_cursor(CursorIcon::PointingHand);
                                    let tab_resp = if filter == ThreadFilter::Oa {
                                        tab_resp.on_hover_text(crate::gui::theme::tr(
                                            en,
                                            "Tài khoản Official Account & Hệ thống Zalo",
                                            "Official Accounts & Zalo system chats",
                                        ))
                                    } else {
                                        tab_resp
                                    };
                                    let (_, tab_act) = crate::gui::theme::a11y_tab(
                                        ui,
                                        tab_resp,
                                        &label,
                                        active,
                                        true,
                                        pal,
                                        Rounding::same(6.0),
                                    );
                                    if tab_act {
                                        clicked_filter = Some(filter);
                                    }
                                }
                            };
                            if total_tabs_w > avail_tab_w {
                                egui::ScrollArea::horizontal()
                                    .id_salt("thread_filter_tabs_scroll")
                                    .scroll_bar_visibility(
                                        egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                                    )
                                    .max_height(28.0)
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            render_filter_tabs(ui);
                                        });
                                    });
                            } else {
                                ui.horizontal(|ui| {
                                    render_filter_tabs(ui);

                                    let pinned_cnt = self
                                        .threads
                                        .iter()
                                        .filter(|t| self.is_thread_pinned(t))
                                        .count();
                                    if pinned_cnt > 0 {
                                        let full_lbl = format!(
                                            "{} ({pinned_cnt})",
                                            crate::gui::theme::tr(en, "Đã ghim", "Pinned")
                                        );
                                        let short_lbl = format!(
                                            "{} ({pinned_cnt})",
                                            crate::gui::theme::tr(en, "Ghim", "Pin")
                                        );
                                        let (full_w, short_w) = ui.fonts(|f| {
                                            (
                                                f.layout_no_wrap(full_lbl.clone(), FontId::proportional(11.0), pal.text_muted).size().x,
                                                f.layout_no_wrap(short_lbl.clone(), FontId::proportional(11.0), pal.text_muted).size().x,
                                            )
                                        });
                                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                            let avail = ui.available_width();
                                            if avail >= full_w + 4.0 {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(full_lbl).size(11.0).color(pal.text_muted),
                                                    )
                                                    .wrap_mode(egui::TextWrapMode::Extend),
                                                );
                                            } else if avail >= short_w + 4.0 {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(short_lbl).size(11.0).color(pal.text_muted),
                                                    )
                                                    .wrap_mode(egui::TextWrapMode::Extend),
                                                );
                                            }
                                        });
                                    }
                                });
                            }
                            if let Some(filter) = clicked_filter {
                                self.thread_filter = filter;
                                self.strangers_drawer_open = false;
                                self.thread_list_cache = None;
                                if filter == ThreadFilter::Groups {
                                    if let Some((gidx, gthread)) = self
                                        .threads
                                        .iter()
                                        .enumerate()
                                        .find(|(_, t)| t.is_group)
                                    {
                                        let gid = gthread.id.clone();
                                        let cur_len = gthread.messages.len();
                                        self.switch_thread_with_draft(gidx);
                                        if let Some(tx) = WORKER_TX.get() {
                                            let _ = tx.send(WorkerCmd::LoadGroupHistory {
                                                group_id: gid,
                                                is_group: true,
                                                have: cur_len,
                                                user_initiated: false,
                                            });
                                        }
                                    }
                                    if group_tab_cnt == 0
                                        || self.threads.iter().any(|t| {
                                            t.is_group
                                                && crate::chat::is_generic_thread_name(&t.name)
                                        })
                                    {
                                        if let Some(tx) = WORKER_TX.get() {
                                            let _ = tx.send(WorkerCmd::RefreshThreads);
                                        }
                                    }
                                }
                            }
                            // Chat Folders (WaveA3): hàng tab thứ 2, scroll ngang.
                            // "" = Tất cả; mỗi folder hiện badge unread riêng.
                            if !self.settings.chat_folders.is_empty() {
                                ui.add_space(2.0);
                                egui::ScrollArea::horizontal()
                                    .id_salt("chat_folder_tabs")
                                    .max_height(30.0)
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            let folders: Vec<(
                                                String,
                                                usize,
                                                bool,
                                            )> = self
                                                .settings
                                                .chat_folders
                                                .iter()
                                                .map(|f| {
                                                    let n =
                                                        self.folder_unread_count(f);
                                                    (f.name.clone(), n, false)
                                                })
                                                .collect();
                                            let mut next_active: Option<String> =
                                                None;
                                            let all_active =
                                                self.settings.active_chat_folder.is_empty();
                                            if Self::folder_tab_chip(
                                                ui, pal, tr(en, "Tất cả", "All"), 0, all_active,
                                            ) && !all_active
                                            {
                                                next_active = Some(String::new());
                                            }
                                            for (fname, unread, _) in folders {
                                                let is_act =
                                                    self.settings.active_chat_folder
                                                        == fname;
                                                if Self::folder_tab_chip(
                                                    ui, pal, &fname, unread, is_act,
                                                ) && !is_act
                                                {
                                                    next_active = Some(fname.clone());
                                                }
                                            }
                                            // Nút mở quản lý folders.
                                            if crate::gui::theme::a11y_compact_button(
                                                ui,
                                                "⚙",
                                                tr(
                                                    en,
                                                    "Quản lý Chat Folders",
                                                    "Manage Chat Folders",
                                                ),
                                                crate::gui::theme::MIN_HIT_TARGET,
                                            )
                                            .on_hover_text(tr(
                                                en,
                                                "Quản lý Chat Folders",
                                                "Manage Chat Folders",
                                            ))
                                            .clicked()
                                            {
                                                self.folder_modal_open = true;
                                            }
                                            if let Some(name) = next_active {
                                                self.settings.active_chat_folder = name;
                                                self.settings.save();
                                            }
                                        });
                                    });
                                }
                            }
                    });

                ui.add(egui::Separator::default().spacing(1.0));

                // Sort threads: "Cloud của tôi" pinned first, then descending by latest message timestamp
                let query = self.search_query.trim().to_lowercase();
                let query_folded = fold_vn_search(&query);
                let query_digits: String = self
                    .search_query
                    .chars()
                    .filter(|c| c.is_ascii_digit())
                    .collect();
                let is_phone_like_query = query_digits.len() >= 8
                    && self
                        .search_query
                        .trim()
                        .chars()
                        .all(|c| c.is_ascii_digit() || matches!(c, '+' | ' ' | '-' | '.'));

                if is_phone_like_query {
                    let raw_q = self.search_query.trim().to_string();
                    egui::Frame::none()
                        .fill(pal.primary.linear_multiply(0.14))
                        .stroke(Stroke::new(1.0_f32, pal.primary))
                        .rounding(Rounding::same(9.0))
                        .inner_margin(Margin::symmetric(10.0, 7.0))
                        .outer_margin(Margin::symmetric(8.0, 4.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (ir, _) =
                                    ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                                draw_icon_user_plus(
                                    ui.painter(),
                                    ir.center(),
                                    16.0,
                                    pal.primary_hover,
                                );
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "{}: {raw_q}",
                                            tr(en, "Tìm Zalo qua SĐT", "Look up Zalo phone")
                                        ))
                                            .size(12.2)
                                            .color(pal.text_primary)
                                            .strong(),
                                    );
                                    ui.label(
                                        RichText::new(tr(
                                            en,
                                            "Nhấn nút Tìm hoặc phím Enter để tra cứu",
                                            "Click Lookup or press Enter to search",
                                        ))
                                            .size(10.8)
                                            .color(pal.text_secondary),
                                    );
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let btn = egui::Button::new(
                                        RichText::new(tr(en, "Tìm SĐT", "Lookup"))
                                            .size(11.5)
                                            .color(Color32::WHITE)
                                            .strong(),
                                    )
                                    .fill(pal.primary)
                                    .rounding(Rounding::same(6.0));
                                    if ui
                                        .add(btn)
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        self.trigger_phone_lookup(raw_q);
                                    }
                                });
                            });
                        });
                }

                // Sidebar cache (#135): skip re-filter+sort every frame unless
                // query/filter/threads/selected changed or 500ms passed.
                let cache_key_fingerprint: u64 = {
                    use std::hash::{Hash, Hasher};
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    self.threads.len().hash(&mut h);
                    self.threads.iter().take(64).for_each(|t| {
                        t.id.hash(&mut h);
                        t.preview.hash(&mut h);
                        t.messages.len().hash(&mut h);
                    });
                    if let Some(t) = self.threads.get(self.selected_thread_index) {
                        t.id.hash(&mut h);
                    }
                    self.settings.hidden_threads.len().hash(&mut h);
                    self.unlocked_hidden_threads.len().hash(&mut h);
                    self.settings.has_hidden_chat_pin().hash(&mut h);
                    self.settings.active_chat_folder.hash(&mut h);
                    self.settings.show_all_contacts.hash(&mut h);
                    self.strangers_drawer_open.hash(&mut h);
                    self.friends_loaded.hash(&mut h);
                    self.friend_ids.len().hash(&mut h);
                    self.friend_status_map.len().hash(&mut h);
                    stranger_cnt.hash(&mut h);
                    oa_cnt.hash(&mut h);
                    en.hash(&mut h);
                    h.finish()
                };
                let pin_query_matched = self.check_search_query_matches_hidden_pin(&query);
                let raw_search = self.search_query.trim().to_string();
                let should_db_search = query.chars().count() >= 2 && !pin_query_matched;
                if should_db_search
                    && !self.user_uin.is_empty()
                    && self.sidebar_db_search_query != raw_search
                    && self.sidebar_db_search_inflight.as_deref() != Some(raw_search.as_str())
                {
                    if let Some(tx) = WORKER_TX.get() {
                        self.sidebar_db_search_inflight = Some(raw_search.clone());
                        let _ = tx.send(WorkerCmd::SearchSidebarMessages {
                            uin: self.user_uin.clone(),
                            query: raw_search.clone(),
                        });
                    } else {
                        self.sidebar_db_search_query = raw_search.clone();
                        self.sidebar_db_search_hits =
                            crate::gui::run_sidebar_db_search_sync(&self.user_uin, &raw_search);
                    }
                }
                let db_ready = !should_db_search || self.sidebar_db_search_query == raw_search;
                let cache_key = (
                    query.clone(),
                    format!("{:?}", self.thread_filter),
                    self.threads.len(),
                    cache_key_fingerprint,
                    self.selected_thread_index,
                );
                let cached_entry: Option<(Vec<usize>, crate::gui::MsgHits)> =
                    match &self.thread_list_cache {
                        Some(entry)
                            if entry.query == cache_key.0
                                && entry.filter == cache_key.1
                                && entry.len == cache_key.2
                                && entry.fingerprint == cache_key.3
                                && entry.selected == cache_key.4
                                && entry.db_ready == db_ready
                                && entry.strangers_drawer_open == self.strangers_drawer_open
                                && entry.friends_loaded == self.friends_loaded
                                && entry.friend_ids_len == self.friend_ids.len()
                                && entry.en == en
                                && entry.at.elapsed() < std::time::Duration::from_millis(500) =>
                        {
                            Some((entry.indices.clone(), entry.msg_hits.clone()))
                        }
                        _ => None,
                    };
                let (filtered_indices, msg_hits): (Vec<usize>, crate::gui::MsgHits) =
                    if let Some(pair) = cached_entry {
                        pair
                    } else {
                let search_outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let mut filtered_indices: Vec<usize> = self
                        .threads
                        .iter()
                        .enumerate()
                        .filter(|(idx, t)| {
                            let thread_hidden = self.is_thread_hidden(&t.id, t.presentation.hidden);
                            if pin_query_matched {
                                return thread_hidden;
                            }
                            if query.is_empty() && thread_hidden {
                                return false;
                            }
                            let is_oa = crate::chat::is_oa_thread(t);
                            let is_stranger = crate::chat::is_stranger_thread(
                                t,
                                &self.friend_ids,
                                self.friends_loaded,
                                &self.user_uin,
                                &self.friend_status_map,
                            );
                            let in_strangers_drawer =
                                self.strangers_drawer_open && query.is_empty() && !pin_query_matched;
                            let pass_filter = thread_matches_sidebar_filter(
                                self.thread_filter,
                                t.is_group,
                                is_stranger,
                                is_oa,
                                in_strangers_drawer,
                                query.is_empty(),
                            );
                            // Chat Folders (WaveA3): folder active lọc thêm theo rule.
                            let pass_folder = self.thread_passes_active_folder(t);
                            let not_hidden = !thread_hidden || !query.is_empty();
                            // Like official Zalo: hide contacts that have never had any messages unless
                            // actively searching, explicitly enabled in settings, or currently selected.
                            let is_cloud = self.is_thread_cloud(t);
                            let has_messages = !t.messages.is_empty()
                                || !t.preview.trim().is_empty()
                                || is_cloud
                                || self.settings.show_all_contacts
                                || !query.is_empty()
                                || *idx == self.selected_thread_index;

                            pass_filter
                                && pass_folder
                                && not_hidden
                                && has_messages
                                && (query.is_empty()
                                    || matches_vn_query(&t.name, &query, &query_folded)
                                    || t.id.contains(&query))
                        })
                        .map(|(i, _)| i)
                        .collect();

                    filtered_indices.sort_by(|&a, &b| {
                        let ta = &self.threads[a];
                        let tb = &self.threads[b];
                        let a_pinned = self.is_thread_pinned(ta);
                        let b_pinned = self.is_thread_pinned(tb);
                        if a_pinned != b_pinned {
                            return b_pinned.cmp(&a_pinned);
                        }
                        let ts_a = ta
                            .messages
                            .last()
                            .map(|m| normalize_ts_ms(m.ts))
                            .unwrap_or(0);
                        let ts_b = tb
                            .messages
                            .last()
                            .map(|m| normalize_ts_ms(m.ts))
                            .unwrap_or(0);
                        ts_b.cmp(&ts_a)
                    });

                    let msg_hits: crate::gui::MsgHits =
                        if query.chars().count() >= 2 && !pin_query_matched {
                            let mut hits = Vec::new();
                            // RAM scan trước (nhanh, giữ hành vi cũ).
                            for (t_idx, t) in self.threads.iter().enumerate() {
                                if self.is_thread_hidden_locked(&t.id, t.presentation.hidden) {
                                    continue;
                                }
                                for m in t.messages.iter().rev() {
                                    if matches_vn_query(&m.text, &query, &query_folded) {
                                        hits.push((
                                            t_idx,
                                            t.name.clone(),
                                            m.text.clone(),
                                            m.time.clone(),
                                            t.is_group,
                                        ));
                                        if hits.len() >= 25 {
                                            break;
                                        }
                                    }
                                }
                                if hits.len() >= 25 {
                                    break;
                                }
                            }
                            // Nâng cấp WaveA2: query SQLite với operators khi có operator hoặc RAM ít hit.
                            // `from:Long has:image` → ra kết quả DB dù RAM chưa tải hết lịch sử.
                            let pq = crate::store::parse_search_query(&self.search_query);
                            let use_db = pq.from.is_some() || pq.in_thread.is_some() || !pq.has.is_empty()
                                || pq.before_ms.is_some() || pq.after_ms.is_some()
                                || pq.is_starred || pq.is_pinned || !pq.phrases.is_empty() || !pq.hashtags.is_empty();
                            if (use_db || hits.len() < 25)
                                && self.sidebar_db_search_query == raw_search
                            {
                                for sm in &self.sidebar_db_search_hits {
                                    if hits.len() >= 25 { break; }
                                    if hits.iter().any(|(_, _, txt, _, _)| *txt == sm.text) { continue; }
                                    let t_idx = self.threads.iter().position(|t| t.id == sm.thread_id).unwrap_or(usize::MAX);
                                    if t_idx == usize::MAX { continue; }
                                    let t = &self.threads[t_idx];
                                    if self.is_thread_hidden_locked(&t.id, t.presentation.hidden) {
                                        continue;
                                    }
                                    hits.push((t_idx, t.name.clone(), sm.text.clone(), crate::clock::message_time(sm.ts), t.is_group));
                                }
                            }
                            hits
                        } else {
                            Vec::new()
                        };
                    (filtered_indices, msg_hits)
                }));
                let (filtered_indices, msg_hits): (Vec<usize>, crate::gui::MsgHits) = match search_outcome {
                    Ok(pair) => pair,
                    Err(_) => {
                        self.search_query.clear();
                        self.show_toast(tr(
                            en,
                            "⚠️ Đã đặt lại bộ lọc tìm kiếm",
                            "⚠️ Search filter reset",
                        ));
                        ((0..self.threads.len()).collect(), Vec::new())
                    }
                };
                self.thread_list_cache = Some(ThreadListCacheEntry {
                    query: cache_key.0,
                    filter: cache_key.1,
                    len: cache_key.2,
                    fingerprint: cache_key.3,
                    selected: cache_key.4,
                    db_ready,
                    strangers_drawer_open: self.strangers_drawer_open,
                    friends_loaded: self.friends_loaded,
                    friend_ids_len: self.friend_ids.len(),
                    en,
                    indices: filtered_indices.clone(),
                    msg_hits: msg_hits.clone(),
                    at: std::time::Instant::now(),
                });
                (filtered_indices, msg_hits)
                };

                let mut clicked_thread: Option<(usize, String, bool)> = None;
                let mut clicked_msg_hit: Option<(usize, String)> = None;
                #[derive(Clone)]
                enum ThreadCtxAction {
                    TogglePin(String, bool, bool),
                    SetLabel(String, Option<String>),
                    ToggleUnread(String, bool, bool),
                    SetMute(String, bool, Option<i64>, String),
                    ToggleHide(String, bool, bool),
                    OpenSchedule(usize),
                    DeleteConv(usize, String, String, bool, String),
                    LeaveGroup(usize, String, String),
                    ReportConv(String),
                    /// Gán/bỏ thread vào Chat Folder (WaveA3).
                    AssignFolder(String, String, bool),
                }
                let mut pending_ctx_action: Option<ThreadCtxAction> = None;
                let now_unix = crate::login::unix_now();
                egui::ScrollArea::vertical()
                    .id_salt("threads_list_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.add_space(4.0);
                        let row_target_w = (ui.available_width() - 14.0).max(44.0);
                        let mut toggle_strangers_drawer: Option<bool> = None;
                        let show_strangers_back_hdr =
                            self.strangers_drawer_open && query.is_empty() && !pin_query_matched;
                        let show_strangers_folder_row = self.thread_filter == ThreadFilter::All
                            && !self.strangers_drawer_open
                            && query.is_empty()
                            && !pin_query_matched
                            && self.settings.active_chat_folder.is_empty()
                            && !stranger_indices.is_empty();
                        if show_strangers_back_hdr {
                            let hdr_h = if sidebar_is_rail { 36.0 } else { 38.0 };
                            let (hdr_alloc, hdr_resp) = ui.allocate_exact_size(
                                Vec2::new(row_target_w, hdr_h),
                                Sense::click(),
                            );
                            let hdr_rect = hdr_alloc.translate(Vec2::new(4.0, 0.0));
                            let hdr_bg = if hdr_resp.hovered() {
                                pal.bg_hover
                            } else {
                                pal.stranger_fg().gamma_multiply(0.09)
                            };
                            ui.painter().rect_filled(hdr_rect, Rounding::same(6.0), hdr_bg);
                            if sidebar_is_rail {
                                draw_lucide_icon(
                                    ui.painter(),
                                    hdr_rect.center(),
                                    lucide::CHEVRON_LEFT,
                                    16.0,
                                    pal.stranger_fg(),
                                );
                            } else {
                                draw_lucide_icon(
                                    ui.painter(),
                                    Pos2::new(hdr_rect.left() + 18.0, hdr_rect.center().y),
                                    lucide::CHEVRON_LEFT,
                                    15.0,
                                    pal.stranger_fg(),
                                );
                                let back_title = crate::gui::theme::tr(
                                    en,
                                    "Tin nhắn từ người lạ",
                                    "Messages from strangers",
                                );
                                let count_txt = stranger_cnt.to_string();
                                let pill_w = if stranger_cnt >= 10 { 26.0 } else { 20.0 };
                                let title_font = FontId::proportional(13.0);
                                let title_max_w = (hdr_rect.width() - pill_w - 48.0).max(24.0);
                                let title_fit = fit_text_to_width(ui, back_title, &title_font, title_max_w);
                                ui.painter().text(
                                    Pos2::new(hdr_rect.left() + 34.0, hdr_rect.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    title_fit,
                                    title_font,
                                    pal.text_primary,
                                );
                                let cnt_rect = Rect::from_min_size(
                                    Pos2::new(
                                        hdr_rect.right() - pill_w - 10.0,
                                        hdr_rect.center().y - 9.0,
                                    ),
                                    Vec2::new(pill_w, 18.0),
                                );
                                ui.painter().rect_filled(
                                    cnt_rect,
                                    Rounding::same(9.0),
                                    pal.stranger_fg().gamma_multiply(0.18),
                                );
                                ui.painter().text(
                                    cnt_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    count_txt,
                                    FontId::proportional(10.5),
                                    pal.stranger_fg(),
                                );
                            }
                            if hdr_resp
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(crate::gui::theme::tr(
                                    en,
                                    "Quay lại tất cả hội thoại",
                                    "Back to all conversations",
                                ))
                                .clicked()
                            {
                                toggle_strangers_drawer = Some(false);
                            }
                            ui.add_space(4.0);
                        } else if show_strangers_folder_row {
                            let row_height = if sidebar_is_rail { 50.0 } else { 58.0 };
                            let (alloc_rect, f_resp) = ui.allocate_exact_size(
                                Vec2::new(row_target_w, row_height),
                                Sense::click(),
                            );
                            let row_rect = alloc_rect.translate(Vec2::new(4.0, 0.0));
                            if ui.is_rect_visible(row_rect) {
                                let bg = if f_resp.hovered() {
                                    pal.bg_hover
                                } else {
                                    Color32::TRANSPARENT
                                };
                                ui.painter().rect_filled(row_rect, Rounding::same(6.0), bg);
                                let av_radius = if sidebar_is_rail { 19.0 } else { 22.0 };
                                let avatar_center = if sidebar_is_rail {
                                    row_rect.center()
                                } else {
                                    Pos2::new(row_rect.left() + 29.0, row_rect.center().y)
                                };
                                ui.painter().circle_filled(
                                    avatar_center,
                                    av_radius,
                                    pal.stranger_fg().gamma_multiply(0.16),
                                );
                                draw_lucide_icon(
                                    ui.painter(),
                                    avatar_center,
                                    lucide::USER_PLUS,
                                    if sidebar_is_rail { 16.0 } else { 18.0 },
                                    pal.stranger_fg(),
                                );
                                let latest_thread =
                                    stranger_indices.first().and_then(|&idx| self.threads.get(idx));
                                if sidebar_is_rail {
                                    let badge_n = if stranger_unread_total > 0 {
                                        stranger_unread_total
                                    } else {
                                        stranger_cnt
                                    };
                                    let bpos = Pos2::new(
                                        avatar_center.x + av_radius * 0.72,
                                        avatar_center.y - av_radius * 0.72,
                                    );
                                    let badge_txt = if badge_n > 9 {
                                        "9+".to_string()
                                    } else {
                                        badge_n.to_string()
                                    };
                                    ui.painter().circle_filled(bpos, 8.5, pal.bg_sidebar);
                                    ui.painter().circle_filled(
                                        bpos,
                                        7.0,
                                        if stranger_unread_total > 0 {
                                            pal.primary
                                        } else {
                                            pal.stranger_fg()
                                        },
                                    );
                                    ui.painter().text(
                                        bpos,
                                        egui::Align2::CENTER_CENTER,
                                        badge_txt,
                                        FontId::proportional(8.8),
                                        Color32::WHITE,
                                    );
                                } else {
                                    let text_left = row_rect.left() + 58.0;
                                    let latest_time = latest_thread
                                        .map(|lt| {
                                            format_sidebar_time(
                                                lt.messages.last().map(|m| m.ts).unwrap_or(0),
                                                now_unix,
                                                &lt.time,
                                            )
                                        })
                                        .unwrap_or_default();
                                    let tw = if latest_time.is_empty() {
                                        0.0
                                    } else {
                                        ui.fonts(|f| {
                                            f.layout_no_wrap(
                                                latest_time.clone(),
                                                FontId::proportional(11.5),
                                                pal.text_muted,
                                            )
                                            .size()
                                            .x
                                        })
                                    };
                                    let right_reserved = 9.0 + 14.0 + if tw > 0.0 { tw + 6.0 } else { 0.0 };
                                    let folder_title = crate::gui::theme::tr(
                                        en,
                                        "Tin nhắn từ người lạ",
                                        "Messages from strangers",
                                    );
                                    let title_font = FontId::proportional(14.0);
                                    let avail_name_w =
                                        (row_rect.right() - text_left - right_reserved).max(24.0);
                                    let fit_title =
                                        fit_text_to_width(ui, folder_title, &title_font, avail_name_w);
                                    ui.painter().text(
                                        Pos2::new(text_left, row_rect.top() + 12.0),
                                        egui::Align2::LEFT_TOP,
                                        fit_title,
                                        title_font,
                                        pal.text_primary,
                                    );
                                    draw_lucide_icon(
                                        ui.painter(),
                                        Pos2::new(row_rect.right() - 13.0, row_rect.top() + 19.5),
                                        lucide::CHEVRON_RIGHT,
                                        12.0,
                                        pal.text_muted,
                                    );
                                    if !latest_time.is_empty() {
                                        let time_col = if stranger_unread_total > 0 {
                                            pal.primary
                                        } else {
                                            pal.text_muted
                                        };
                                        ui.painter().text(
                                            Pos2::new(row_rect.right() - 22.0, row_rect.top() + 13.5),
                                            egui::Align2::RIGHT_TOP,
                                            &latest_time,
                                            FontId::proportional(11.5),
                                            time_col,
                                        );
                                    }
                                    let badge_n = if stranger_unread_total > 0 {
                                        stranger_unread_total
                                    } else {
                                        stranger_cnt
                                    };
                                    let badge_txt = if badge_n > 99 {
                                        "99+".to_string()
                                    } else {
                                        badge_n.to_string()
                                    };
                                    let bw = if badge_n >= 10 { 24.0 } else { 19.0 };
                                    let preview_line = if stranger_unread_total > 0 {
                                        if en {
                                            if stranger_unread_total == 1 {
                                                "1 unread message".to_string()
                                            } else {
                                                format!("{stranger_unread_total} unread messages")
                                            }
                                        } else {
                                            format!("{stranger_unread_total} tin nhắn chưa đọc")
                                        }
                                    } else if en {
                                        if stranger_cnt == 1 {
                                            "1 conversation".to_string()
                                        } else {
                                            format!("{stranger_cnt} conversations")
                                        }
                                    } else {
                                        format!("{stranger_cnt} cuộc trò chuyện")
                                    };
                                    let snip_font = FontId::proportional(12.5);
                                    let avail_snip_w =
                                        (row_rect.right() - text_left - bw - 16.0).max(24.0);
                                    let snippet =
                                        fit_text_to_width(ui, &preview_line, &snip_font, avail_snip_w);
                                    ui.painter().text(
                                        Pos2::new(text_left, row_rect.top() + 33.5),
                                        egui::Align2::LEFT_TOP,
                                        snippet,
                                        snip_font,
                                        if stranger_unread_total > 0 {
                                            pal.text_primary
                                        } else {
                                            pal.text_secondary
                                        },
                                    );
                                    let b_rect = Rect::from_min_size(
                                        Pos2::new(
                                            row_rect.right() - bw - 8.0,
                                            row_rect.top() + 31.5,
                                        ),
                                        Vec2::new(bw, 17.0),
                                    );
                                    let (pill_bg, pill_fg) = if stranger_unread_total > 0 {
                                        (pal.primary, Color32::WHITE)
                                    } else {
                                        (pal.stranger_fg().gamma_multiply(0.18), pal.stranger_fg())
                                    };
                                    ui.painter().rect_filled(b_rect, Rounding::same(8.5), pill_bg);
                                    ui.painter().text(
                                        b_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        badge_txt,
                                        FontId::proportional(10.2),
                                        pill_fg,
                                    );
                                }
                            }
                            let f_resp = f_resp.on_hover_cursor(CursorIcon::PointingHand);
                            let f_resp = if sidebar_is_rail {
                                f_resp.on_hover_text(format!(
                                    "{} ({stranger_cnt})",
                                    crate::gui::theme::tr(
                                        en,
                                        "Tin nhắn từ người lạ",
                                        "Messages from strangers",
                                    )
                                ))
                            } else {
                                f_resp
                            };
                            if f_resp.clicked() {
                                self.thread_filter = ThreadFilter::Strangers;
                                self.strangers_drawer_open = false;
                                self.thread_list_cache = None;
                            }
                        }
                        if let Some(open_drawer) = toggle_strangers_drawer {
                            self.strangers_drawer_open = open_drawer;
                            self.thread_list_cache = None;
                        }
                        let show_stranger_row_badge = show_strangers_back_hdr
                            || self.thread_filter == ThreadFilter::Strangers;
                        for &i in &filtered_indices {
                            let row_height = if sidebar_is_rail { 50.0 } else { 58.0 };
                            let (alloc_rect, row_resp) = ui.allocate_exact_size(
                                Vec2::new(row_target_w, row_height),
                                Sense::click(),
                            );
                            let row_rect = alloc_rect.translate(Vec2::new(4.0, 0.0));
                            // Space is still allocated so the scrollbar is right, but off-screen rows
                            // skip painting, and with it the avatar download/texture for every thread.
                            if !ui.is_rect_visible(row_rect) {
                                continue;
                            }
                            let t = &self.threads[i];
                            let is_selected = i == self.selected_thread_index;
                            let is_cloud = self.is_thread_cloud(t);
                            let is_user_pinned = t.presentation.pinned
                                || self.settings.pinned_threads.contains(&t.id)
                                || crate::chat::is_pinned_in_list(
                                    &t.id,
                                    t.is_group,
                                    &self.settings.pinned_threads,
                                );
                            let is_pinned_cloud = self.is_thread_pinned(t);
                            let is_muted = crate::unread::is_thread_muted(
                                &self.settings.muted_threads,
                                t,
                                now_unix,
                            );
                            let is_hidden = self.settings.hidden_threads.contains(&t.id)
                                || t.presentation.hidden;
                            let cur_label = self.settings.thread_labels.get(&t.id).cloned();

                            let bg = if is_selected {
                                pal.bg_selected
                            } else if row_resp.hovered() {
                                pal.bg_hover
                            } else {
                                Color32::TRANSPARENT
                            };

                            ui.painter().rect_filled(row_rect, Rounding::same(6.0), bg);
                            if sidebar_is_rail && is_selected {
                                let bar_rect = Rect::from_min_max(
                                    Pos2::new(row_rect.left() + 1.0, row_rect.top() + 8.0),
                                    Pos2::new(row_rect.left() + 4.0, row_rect.bottom() - 8.0),
                                );
                                ui.painter().rect_filled(bar_rect, Rounding::same(1.5), pal.primary);
                            }

                            // Avatar circle with real user/group image & Cutout Status Dot
                            let av_radius = if sidebar_is_rail { 19.0 } else { 22.0 };
                            let avatar_center = if sidebar_is_rail {
                                row_rect.center()
                            } else {
                                Pos2::new(row_rect.left() + 29.0, row_rect.center().y)
                            };
                            paint_thread_or_cloud_avatar(
                                ui.painter(),
                                avatar_center,
                                av_radius,
                                &t.name,
                                t.is_group,
                                is_cloud,
                                t.avatar.as_deref(),
                                pal,
                                &self.sticker_textures,
                                &mut self.loading_stickers,
                            );
                            if sidebar_is_rail {
                                let narrow_unread =
                                    self.unread_counts.get(&t.id).copied().unwrap_or(0);
                                if narrow_unread > 0 {
                                    let bpos = Pos2::new(
                                        avatar_center.x + av_radius * 0.72,
                                        avatar_center.y - av_radius * 0.72,
                                    );
                                    let badge_txt = if narrow_unread > 9 {
                                        "9+".to_string()
                                    } else {
                                        narrow_unread.to_string()
                                    };
                                    let cutout_col = if is_selected {
                                        pal.bg_selected
                                    } else {
                                        pal.bg_sidebar
                                    };
                                    ui.painter().circle_filled(bpos, 8.5, cutout_col);
                                    ui.painter().circle_filled(bpos, 7.0, pal.danger);
                                    ui.painter().text(
                                        bpos,
                                        egui::Align2::CENTER_CENTER,
                                        badge_txt,
                                        FontId::proportional(8.8),
                                        Color32::WHITE,
                                    );
                                }
                            }
                            // Cutout status dot (`2.5px` ring matching row background) only when user is actively online
                            let is_user_online = !t.is_group
                                && self
                                    .user_online_map
                                    .get(&t.id)
                                    .map(|(onl, _)| *onl)
                                    .unwrap_or(false);
                            if is_user_online {
                                let cutout_col = if is_selected {
                                    pal.bg_selected
                                } else {
                                    pal.bg_sidebar
                                };
                                let badge_pos = Pos2::new(
                                    avatar_center.x + av_radius * 0.71,
                                    avatar_center.y + av_radius * 0.71,
                                );
                                ui.painter().circle_filled(badge_pos, 6.0, cutout_col);
                                ui.painter()
                                    .circle_filled(badge_pos, 4.0, pal.accent_online);
                            }
                            if self.reaction_unread_counts.get(&t.id).copied().unwrap_or(0) > 0
                            {
                                let react_dot = Pos2::new(
                                    avatar_center.x + av_radius * 0.71,
                                    avatar_center.y - av_radius * 0.71,
                                );
                                ui.painter().circle_filled(
                                    react_dot,
                                    5.5,
                                    Color32::from_rgb(236, 72, 153),
                                );
                                ui.painter().text(
                                    react_dot,
                                    egui::Align2::CENTER_CENTER,
                                    "\u{2764}",
                                    FontId::proportional(7.5),
                                    Color32::WHITE,
                                );
                            }
                            if !sidebar_is_rail {
                                let text_left = row_rect.left() + 58.0;
                                let name_color = if is_selected && pal.is_dark {
                                    Color32::WHITE
                                } else {
                                    pal.text_primary
                                };
                                let name_x = if t.is_group {
                                    draw_icon_contacts(
                                        ui.painter(),
                                        Pos2::new(text_left + 7.0, row_rect.top() + 19.5),
                                        12.5,
                                        pal.primary,
                                    );
                                    text_left + 18.0
                                } else {
                                    text_left
                                };
                                let row_time = format_sidebar_time(
                                    t.messages.last().map(|m| m.ts).unwrap_or(0),
                                    now_unix,
                                    &t.time,
                                );
                                let tw = if row_time.is_empty() {
                                    0.0
                                } else {
                                    ui.fonts(|f| {
                                        f.layout_no_wrap(
                                            row_time.clone(),
                                            FontId::proportional(11.5),
                                            pal.text_muted,
                                        )
                                        .size()
                                        .x
                                    })
                                };
                                let is_hidden_locked = is_hidden
                                    && self.is_thread_hidden_locked(&t.id, t.presentation.hidden)
                                    && !pin_query_matched;
                                let reserved_right = compute_thread_row_reserved_right(
                                    tw,
                                    is_pinned_cloud,
                                    is_muted,
                                    is_hidden_locked,
                                );
                                let stranger_badge_text = if show_stranger_row_badge {
                                    Some(crate::gui::theme::tr(en, "Người lạ", "Stranger"))
                                } else {
                                    None
                                };
                                let stranger_badge_w = stranger_badge_text
                                    .map(|txt| {
                                        ui.fonts(|f| {
                                            f.layout_no_wrap(
                                                txt.to_string(),
                                                FontId::proportional(9.5),
                                                pal.stranger_fg(),
                                            )
                                            .size()
                                            .x
                                        }) + 14.0
                                    })
                                    .unwrap_or(0.0);
                                let avail_name_w = (row_rect.right()
                                    - name_x
                                    - reserved_right
                                    - stranger_badge_w)
                                    .max(24.0);
                                let name_font = FontId::proportional(14.0);
                                let t_display_name = display_thread_name(&t.name, en);
                                let display_name =
                                    fit_text_to_width(ui, &t_display_name, &name_font, avail_name_w);
                                let rendered_name_w = if stranger_badge_text.is_some() {
                                    ui.fonts(|f| {
                                        f.layout_no_wrap(
                                            display_name.clone(),
                                            name_font.clone(),
                                            name_color,
                                        )
                                        .size()
                                        .x
                                    })
                                } else {
                                    0.0
                                };
                                let name_clip = Rect::from_min_max(
                                    Pos2::new(name_x, row_rect.top()),
                                    Pos2::new(
                                        (row_rect.right() - reserved_right + 2.0).max(name_x + 1.0),
                                        row_rect.bottom(),
                                    ),
                                );
                                ui.painter().with_clip_rect(name_clip).text(
                                    Pos2::new(name_x, row_rect.top() + 12.0),
                                    egui::Align2::LEFT_TOP,
                                    display_name,
                                    name_font,
                                    name_color,
                                );
                                if let Some(b_txt) = stranger_badge_text {
                                    let pill_w = (stranger_badge_w - 5.0).max(16.0);
                                    let pill_x = name_x + rendered_name_w + 5.0;
                                    if pill_x + pill_w <= row_rect.right() - reserved_right + 2.0 {
                                        let pill_rect = Rect::from_min_size(
                                            Pos2::new(pill_x, row_rect.top() + 12.5),
                                            Vec2::new(pill_w, 15.0),
                                        );
                                        ui.painter().rect_filled(
                                            pill_rect,
                                            Rounding::same(7.5),
                                            pal.stranger_fg().gamma_multiply(0.15),
                                        );
                                        ui.painter().text(
                                            pill_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            b_txt,
                                            FontId::proportional(9.5),
                                            pal.stranger_fg(),
                                        );
                                    }
                                }

                                let time_right = row_rect.right() - 9.0;
                                if !row_time.is_empty() {
                                    let is_thread_unread = self.unread_counts.get(&t.id).copied().unwrap_or(0) > 0;
                                    let time_col = if is_thread_unread { pal.primary } else { pal.text_muted };
                                    ui.painter().text(
                                        Pos2::new(time_right, row_rect.top() + 13.5),
                                        egui::Align2::RIGHT_TOP,
                                        &row_time,
                                        FontId::proportional(11.5),
                                        time_col,
                                    );
                                    let mut icon_right = time_right - tw - 9.0;
                                    if is_hidden
                                        && self.is_thread_hidden_locked(&t.id, t.presentation.hidden)
                                        && !pin_query_matched
                                    {
                                        draw_lucide_icon(
                                            ui.painter(),
                                            Pos2::new(icon_right, row_rect.top() + 19.5),
                                            lucide::LOCK,
                                            11.0,
                                            pal.text_muted,
                                        );
                                        icon_right -= 14.0;
                                    }
                                    if is_pinned_cloud {
                                        draw_icon_pin(
                                            ui.painter(),
                                            Pos2::new(icon_right, row_rect.top() + 19.5),
                                            11.0,
                                            pal.text_muted,
                                        );
                                        icon_right -= 14.0;
                                    }
                                    if is_muted {
                                        ui.painter().text(
                                            Pos2::new(icon_right + 4.0, row_rect.top() + 13.5),
                                            egui::Align2::RIGHT_TOP,
                                            "🔕",
                                            FontId::proportional(10.5),
                                            pal.text_muted,
                                        );
                                    }
                                }
                                if let Some(ref lbl) = cur_label {
                                    let tag_col = match lbl.as_str() {
                                        "Khách hàng" => Color32::from_rgb(239, 68, 68),
                                        "Gia đình" => Color32::from_rgb(34, 197, 94),
                                        "Công việc" => Color32::from_rgb(249, 115, 22),
                                        "Bạn bè" => Color32::from_rgb(168, 85, 247),
                                        "Trả lời sau" => Color32::from_rgb(234, 179, 8),
                                        _ => Color32::from_rgb(59, 130, 246),
                                    };
                                    ui.painter().circle_filled(
                                        Pos2::new(text_left - 8.0, row_rect.top() + 39.5),
                                        3.5,
                                        tag_col,
                                    );
                                }

                                let is_hidden_locked = is_hidden
                                    && self.is_thread_hidden_locked(&t.id, t.presentation.hidden)
                                    && !pin_query_matched;
                                let last_outgoing =
                                    t.messages.last().map(|m| m.is_outgoing).unwrap_or(false);
                                let is_typing_in_t = !is_hidden_locked
                                    && self.settings.show_typing_indicator
                                    && self
                                        .typing_map
                                        .get(&t.id)
                                        .map(|(_, until)| *until > std::time::Instant::now())
                                        .unwrap_or(false);
                                let raw_preview = if is_hidden_locked {
                                    crate::gui::theme::tr(
                                        en,
                                        "🔒 Cuộc trò chuyện đã ẩn · Nhập PIN để mở",
                                        "🔒 Hidden conversation · Enter PIN to unlock",
                                    )
                                    .to_string()
                                } else if is_typing_in_t {
                                    let who = self
                                        .typing_map
                                        .get(&t.id)
                                        .map(|(w, _)| w.as_str())
                                        .unwrap_or("");
                                    if en {
                                        if who.is_empty() {
                                            "✍ Typing…".to_string()
                                        } else {
                                            format!("✍ {who} is typing…")
                                        }
                                    } else {
                                        let w = if who.is_empty() { "Đang" } else { who };
                                        format!("✍ {w} đang soạn thảo…")
                                    }
                                } else if t.preview.is_empty() {
                                    if t.is_group {
                                        crate::gui::theme::tr(en, "Nhóm trò chuyện", "Group chat")
                                            .to_string()
                                    } else {
                                        crate::gui::theme::tr(
                                            en,
                                            "Chưa có tin nhắn",
                                            "No messages yet",
                                        )
                                        .to_string()
                                    }
                                } else {
                                    localize_sidebar_preview(&t.preview, last_outgoing, en)
                                };
                                let unread_n = self.unread_counts.get(&t.id).copied().unwrap_or(0);
                                let react_n =
                                    self.reaction_unread_counts.get(&t.id).copied().unwrap_or(0);
                                let has_draft = self.draft_threads.contains(&t.id);
                                let badge_w = crate::gui::layout::unread_badge_width(unread_n);
                                let react_w = crate::gui::layout::reaction_badge_width(react_n);
                                let avail_snip_w = (row_rect.right()
                                    - text_left
                                    - crate::gui::layout::compute_thread_preview_reserved_right(
                                        unread_n, react_n, has_draft, 40.0,
                                    ))
                                    .max(24.0);
                                let snip_font = FontId::proportional(12.5);
                                let snippet = fit_text_to_width(ui, &raw_preview, &snip_font, avail_snip_w);
                                let snip_clip = Rect::from_min_max(
                                    Pos2::new(text_left, row_rect.top() + 28.0),
                                    Pos2::new((text_left + avail_snip_w + 2.0).max(text_left + 1.0), row_rect.bottom()),
                                );
                                ui.painter().with_clip_rect(snip_clip).text(
                                    Pos2::new(text_left, row_rect.top() + 33.5),
                                    egui::Align2::LEFT_TOP,
                                    snippet,
                                    snip_font,
                                    if is_typing_in_t {
                                        pal.primary
                                    } else if unread_n > 0 {
                                        pal.text_primary
                                    } else {
                                        pal.text_secondary
                                    },
                                );
                                // Badge "nháp" sits on row 2 left of unread/reaction badges so it never collides with `t.time`.
                                if has_draft {
                                    let right_pills_off = badge_w + react_w + if badge_w + react_w > 0.0 { 4.0 } else { 0.0 };
                                    let galley = ui.painter().layout_no_wrap(
                                        crate::gui::theme::tr(en, "nháp", "draft").to_string(),
                                        FontId::proportional(10.5),
                                        pal.text_muted,
                                    );
                                    let right_x = row_rect.right() - 8.0 - right_pills_off;
                                    let top_y = row_rect.top() + 33.5;
                                    let text_pos = Pos2::new(right_x - galley.size().x, top_y);
                                    let pencil_center = Pos2::new(
                                        text_pos.x - 7.0,
                                        top_y + galley.size().y * 0.5,
                                    );
                                    draw_icon_pencil(ui.painter(), pencil_center, 10.0, pal.text_muted);
                                    ui.painter().galley(text_pos, galley, pal.text_muted);
                                }
                                if unread_n > 0 {
                                    let badge_txt = if unread_n > 99 {
                                        "99+".to_string()
                                    } else {
                                        unread_n.to_string()
                                    };
                                    let bw = crate::gui::layout::unread_badge_width(unread_n);
                                    let b_rect = Rect::from_min_size(
                                        Pos2::new(
                                            row_rect.right() - bw - 8.0,
                                            row_rect.top() + 31.5,
                                        ),
                                        Vec2::new(bw, 17.0),
                                    );
                                    ui.painter().rect_filled(
                                        b_rect,
                                        Rounding::same(8.5),
                                        pal.primary,
                                    );
                                    ui.painter().text(
                                        b_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        badge_txt,
                                        FontId::proportional(10.2),
                                        Color32::WHITE,
                                    );
                                }
                                // Separate reaction indicator (Zalo PC style).
                                // Message badge stays bottom-right; reaction pill sits just
                                // left of it (or alone) so counts never mix.
                                let react_n =
                                    self.reaction_unread_counts.get(&t.id).copied().unwrap_or(0);
                                if react_n > 0 {
                                    let react_txt = if react_n > 99 {
                                        "99+".to_string()
                                    } else {
                                        react_n.to_string()
                                    };
                                    let rw = crate::gui::layout::reaction_badge_width(react_n);
                                    let msg_bw = crate::gui::layout::unread_badge_width(unread_n);
                                    let x_off = if unread_n > 0 { msg_bw + 6.0 } else { 0.0 };
                                    let r_rect = Rect::from_min_size(
                                        Pos2::new(
                                            row_rect.right() - rw - 8.0 - x_off,
                                            row_rect.top() + 31.5,
                                        ),
                                        Vec2::new(rw, 17.0),
                                    );
                                    ui.painter().rect_filled(
                                        r_rect,
                                        Rounding::same(8.5),
                                        Color32::from_rgb(236, 72, 153),
                                    );
                                    ui.painter().text(
                                        r_rect.center() + Vec2::new(-5.0, 0.0),
                                        egui::Align2::CENTER_CENTER,
                                        "\u{2764}",
                                        FontId::proportional(9.0),
                                        Color32::WHITE,
                                    );
                                    ui.painter().text(
                                        r_rect.center() + Vec2::new(4.5, 0.0),
                                        egui::Align2::CENTER_CENTER,
                                        react_txt,
                                        FontId::proportional(10.2),
                                        Color32::WHITE,
                                    );
                                }
                            }
                            let row_resp = row_resp.on_hover_cursor(CursorIcon::PointingHand);
                            let row_resp = if sidebar_is_rail {
                                let narrow_unread =
                                    self.unread_counts.get(&t.id).copied().unwrap_or(0);
                                let disp_tip = display_thread_name(&t.name, en);
                                if narrow_unread > 0 {
                                    row_resp.on_hover_text(if en {
                                        let noun = if narrow_unread == 1 {
                                            "unread message"
                                        } else {
                                            "unread messages"
                                        };
                                        format!("{disp_tip}\n{narrow_unread} {noun}")
                                    } else {
                                        format!("{disp_tip}\n{narrow_unread} tin nhắn chưa đọc")
                                    })
                                } else {
                                    row_resp.on_hover_text(disp_tip.as_ref())
                                }
                            } else {
                                row_resp
                            };
                            let disp_a11y = display_thread_name(&t.name, en);
                            let unread_a11y = self.unread_counts.get(&t.id).copied().unwrap_or(0);
                            let row_a11y_label = if unread_a11y > 0 {
                                format!(
                                    "{disp_a11y}, {unread_a11y} {}",
                                    tr(en, "chưa đọc", "unread")
                                )
                            } else {
                                disp_a11y.into_owned()
                            };
                            let (row_resp, row_activated) = crate::gui::theme::a11y_list_option(
                                ui,
                                row_resp,
                                &row_a11y_label,
                                is_selected,
                                pal,
                                Rounding::same(10.0),
                            );
                            let focus_target_id = Id::new("sidebar_row_focus_req_tid");
                            if ctx
                                .data(|d| d.get_temp::<String>(focus_target_id))
                                .as_deref()
                                == Some(t.id.as_str())
                            {
                                row_resp.request_focus();
                                ctx.data_mut(|d| d.remove::<String>(focus_target_id));
                            }
                            if row_resp.has_focus() {
                                if ui.input(|inp| inp.key_pressed(Key::ArrowDown)) {
                                    if let Some(pos_in_vis) =
                                        filtered_indices.iter().position(|&idx| idx == i)
                                    {
                                        if let Some(&next_idx) = filtered_indices.get(pos_in_vis + 1)
                                        {
                                            ctx.data_mut(|d| {
                                                d.insert_temp(
                                                    focus_target_id,
                                                    self.threads[next_idx].id.clone(),
                                                );
                                            });
                                        }
                                    }
                                } else if ui.input(|inp| inp.key_pressed(Key::ArrowUp)) {
                                    if let Some(pos_in_vis) =
                                        filtered_indices.iter().position(|&idx| idx == i)
                                    {
                                        if pos_in_vis > 0 {
                                            let prev_idx = filtered_indices[pos_in_vis - 1];
                                            ctx.data_mut(|d| {
                                                d.insert_temp(
                                                    focus_target_id,
                                                    self.threads[prev_idx].id.clone(),
                                                );
                                            });
                                        }
                                    }
                                }
                            }
                            let tid_cl = t.id.clone();
                            let tname_cl = t.name.clone();
                            let tgroup_cl = t.is_group;
                            let unread_now =
                                self.unread_counts.get(&t.id).copied().unwrap_or(0) > 0;
                            let last_msg_id_cl =
                                t.messages.last().map(|m| m.id.clone()).unwrap_or_default();
                            let kbd_ctx_id = Id::new(("sidebar_thread_kbd_ctx", &tid_cl));
                            if crate::gui::theme::a11y_context_menu_shortcut(ui, &row_resp) {
                                ctx.memory_mut(|m| m.open_popup(kbd_ctx_id));
                            }
                            let mut render_row_ctx_menu = |ui: &mut egui::Ui| {
                                style_context_menu(ui, pal, 224.0);

                                if !is_cloud {
                                    let pin_label = if is_user_pinned {
                                        tr(en, "Bỏ ghim hội thoại", "Unpin conversation")
                                    } else {
                                        tr(en, "Ghim hội thoại", "Pin conversation")
                                    };
                                    if context_menu_item(ui, Some(lucide::PIN), pin_label, pal, false)
                                        .clicked()
                                    {
                                        pending_ctx_action = Some(ThreadCtxAction::TogglePin(
                                            tid_cl.clone(),
                                            tgroup_cl,
                                            !is_user_pinned,
                                        ));
                                        ui.close_menu();
                                    }

                                    context_menu_divider(ui, pal);
                                }

                                ui.menu_button(
                                    RichText::new(format!(
                                        "{}  {}",
                                        lucide::SLIDERS,
                                        tr(en, "Phân loại", "Label")
                                    ))
                                        .size(12.5)
                                        .color(pal.text_primary),
                                    |ui| {
                                        style_context_menu(ui, pal, 156.0);
                                        let categories = [
                                            ("Khách hàng", Color32::from_rgb(239, 68, 68)),
                                            ("Gia đình", Color32::from_rgb(34, 197, 94)),
                                            ("Công việc", Color32::from_rgb(249, 115, 22)),
                                            ("Bạn bè", Color32::from_rgb(168, 85, 247)),
                                            ("Trả lời sau", Color32::from_rgb(234, 179, 8)),
                                            ("Đồng nghiệp", Color32::from_rgb(59, 130, 246)),
                                        ];
                                        for (cat_name, dot_col) in categories {
                                            let is_cur = cur_label.as_deref() == Some(cat_name);
                                            if context_menu_color_dot_item(
                                                ui,
                                                localize_thread_label(cat_name, en),
                                                dot_col,
                                                is_cur,
                                                pal,
                                            )
                                            .clicked()
                                            {
                                                let next_lbl = if is_cur {
                                                    None
                                                } else {
                                                    Some(cat_name.to_string())
                                                };
                                                pending_ctx_action =
                                                    Some(ThreadCtxAction::SetLabel(
                                                        tid_cl.clone(),
                                                        next_lbl,
                                                    ));
                                                ui.close_menu();
                                            }
                                        }
                                        if cur_label.is_some() {
                                            context_menu_divider(ui, pal);
                                            if context_menu_item(
                                                ui,
                                                Some(lucide::X),
                                                tr(en, "Bỏ phân loại", "Remove label"),
                                                pal,
                                                false,
                                            )
                                            .clicked()
                                            {
                                                pending_ctx_action = Some(
                                                    ThreadCtxAction::SetLabel(tid_cl.clone(), None),
                                                );
                                                ui.close_menu();
                                            }
                                        }
                                    },
                                );

                                if !self.settings.chat_folders.is_empty() {
                                    ui.menu_button(
                                        RichText::new(format!(
                                            "{}  {}",
                                            lucide::FOLDER_OPEN,
                                            tr(en, "Thêm vào folder", "Add to folder")
                                        ))
                                        .size(12.5)
                                        .color(pal.text_primary),
                                        |ui| {
                                            style_context_menu(ui, pal, 168.0);
                                            for fname in self
                                                .settings
                                                .chat_folders
                                                .iter()
                                                .map(|f| f.name.clone())
                                                .collect::<Vec<_>>()
                                            {
                                                let has = self
                                                    .settings
                                                    .chat_folders
                                                    .iter()
                                                    .find(|f| f.name == fname)
                                                    .is_some_and(|f| {
                                                        f.thread_ids
                                                            .iter()
                                                            .any(|id| id == &tid_cl)
                                                    });
                                                let icon = if has { Some(lucide::CHECK) } else { None };
                                                if context_menu_item(ui, icon, &fname, pal, false)
                                                    .clicked()
                                                {
                                                    pending_ctx_action = Some(
                                                        ThreadCtxAction::AssignFolder(
                                                            tid_cl.clone(),
                                                            fname.clone(),
                                                            !has,
                                                        ),
                                                    );
                                                    ui.close_menu();
                                                }
                                            }
                                        },
                                    );
                                }
                                let unread_label = if unread_now {
                                    tr(en, "Đánh dấu đã đọc", "Mark as read")
                                } else {
                                    tr(en, "Đánh dấu chưa đọc", "Mark as unread")
                                };
                                if context_menu_item(
                                    ui,
                                    Some(lucide::MESSAGE_SQUARE),
                                    unread_label,
                                    pal,
                                    false,
                                )
                                .clicked()
                                {
                                    pending_ctx_action = Some(ThreadCtxAction::ToggleUnread(
                                        tid_cl.clone(),
                                        tgroup_cl,
                                        !unread_now,
                                    ));
                                    ui.close_menu();
                                }

                                context_menu_divider(ui, pal);

                                if is_muted {
                                    if context_menu_item(
                                        ui,
                                        Some(lucide::BELL),
                                        tr(en, "Mở lại thông báo", "Unmute notifications"),
                                        pal,
                                        false,
                                    )
                                    .clicked()
                                    {
                                        pending_ctx_action = Some(ThreadCtxAction::SetMute(
                                            tid_cl.clone(),
                                            tgroup_cl,
                                            None,
                                            tr(
                                                en,
                                                "Đã mở lại thông báo hội thoại",
                                                "Conversation notifications unmuted",
                                            )
                                            .into(),
                                        ));
                                        ui.close_menu();
                                    }
                                } else {
                                    ui.menu_button(
                                        RichText::new(format!(
                                            "{}  {}",
                                            lucide::BELL,
                                            tr(en, "Tắt thông báo", "Mute notifications")
                                        ))
                                            .size(12.5)
                                            .color(pal.text_primary),
                                        |ui| {
                                            style_context_menu(ui, pal, 184.0);
                                            let rem_today = 86_400 - (now_unix % 86_400);
                                            let dur_8am = (rem_today + 8 * 3600) % 86_400;
                                            let dur_8am = if dur_8am < 600 {
                                                dur_8am + 86_400
                                            } else {
                                                dur_8am
                                            };
                                            let opts: [(&str, i64); 4] = [
                                                (tr(en, "Trong 1 giờ", "For 1 hour"), 3600),
                                                (tr(en, "Trong 4 giờ", "For 4 hours"), 14_400),
                                                (tr(en, "Cho đến 8:00 AM", "Until 8:00 AM"), dur_8am),
                                                (
                                                    tr(
                                                        en,
                                                        "Cho đến khi được mở lại",
                                                        "Until turned back on",
                                                    ),
                                                    -1,
                                                ),
                                            ];
                                            for (opt_label, dur_s) in opts {
                                                if context_menu_item(
                                                    ui, None, opt_label, pal, false,
                                                )
                                                .clicked()
                                                {
                                                    pending_ctx_action =
                                                        Some(ThreadCtxAction::SetMute(
                                                            tid_cl.clone(),
                                                            tgroup_cl,
                                                            Some(dur_s),
                                                            format!(
                                                                "{} ({opt_label})",
                                                                tr(
                                                                    en,
                                                                    "🔕 Đã tắt thông báo",
                                                                    "🔕 Notifications muted",
                                                                )
                                                            ),
                                                        ));
                                                    ui.close_menu();
                                                }
                                            }
                                        },
                                    );
                                }

                                let hide_label = if is_hidden {
                                    tr(en, "Bỏ ẩn trò chuyện", "Unhide conversation")
                                } else {
                                    tr(en, "Ẩn trò chuyện", "Hide conversation")
                                };
                                if context_menu_item(ui, Some(lucide::LOCK), hide_label, pal, false)
                                    .clicked()
                                {
                                    pending_ctx_action = Some(ThreadCtxAction::ToggleHide(
                                        tid_cl.clone(),
                                        tgroup_cl,
                                        !is_hidden,
                                    ));
                                    ui.close_menu();
                                }

                                if context_menu_item(
                                    ui,
                                    Some(lucide::CLOCK),
                                    tr(
                                        en,
                                        "Hẹn giờ gửi tin nhắn / Nhắc hẹn",
                                        "Schedule message / Reminder",
                                    ),
                                    pal,
                                    false,
                                )
                                .clicked()
                                {
                                    pending_ctx_action = Some(ThreadCtxAction::OpenSchedule(i));
                                    ui.close_menu();
                                }

                                context_menu_divider(ui, pal);

                                if context_menu_item(
                                    ui,
                                    Some(lucide::TRASH_2),
                                    tr(en, "Xóa hội thoại", "Delete conversation"),
                                    pal,
                                    true,
                                )
                                .clicked()
                                {
                                    pending_ctx_action = Some(ThreadCtxAction::DeleteConv(
                                        i,
                                        tid_cl.clone(),
                                        tname_cl.clone(),
                                        tgroup_cl,
                                        last_msg_id_cl.clone(),
                                    ));
                                    ui.close_menu();
                                }

                                if tgroup_cl
                                    && context_menu_item(
                                        ui,
                                        Some(lucide::LOG_OUT),
                                        tr(en, "Rời nhóm", "Leave group"),
                                        pal,
                                        true,
                                    )
                                    .clicked()
                                {
                                    pending_ctx_action = Some(ThreadCtxAction::LeaveGroup(
                                        i,
                                        tid_cl.clone(),
                                        tname_cl.clone(),
                                    ));
                                    ui.close_menu();
                                }

                                context_menu_divider(ui, pal);

                                if context_menu_item(
                                    ui,
                                    Some(lucide::BAN),
                                    tr(en, "Báo xấu", "Report"),
                                    pal,
                                    false,
                                )
                                    .clicked()
                                {
                                    pending_ctx_action =
                                        Some(ThreadCtxAction::ReportConv(tname_cl.clone()));
                                    ui.close_menu();
                                }
                            };
                            row_resp.context_menu(|ui| render_row_ctx_menu(ui));
                            egui::popup::popup_above_or_below_widget(
                                ui,
                                kbd_ctx_id,
                                &row_resp,
                                egui::AboveOrBelow::Below,
                                egui::PopupCloseBehavior::CloseOnClickOutside,
                                |ui| render_row_ctx_menu(ui),
                            );

                            if row_activated {
                                clicked_thread = Some((i, t.id.clone(), t.is_group));
                            }
                        }

                        // Global Message Content Matches (`Tin nhắn tìm thấy`)
                        if !msg_hits.is_empty() {
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                ui.add_space(12.0);
                                ui.label(
                                    RichText::new(format!(
                                        "{} ({})",
                                        tr(en, "TIN NHẮN TÌM THẤY", "MESSAGES FOUND"),
                                        msg_hits.len()
                                    ))
                                    .size(11.0)
                                    .color(pal.primary_hover)
                                    .strong(),
                                );
                            });
                            ui.add_space(4.0);
                            for (t_idx, t_name, m_text, m_time, t_group) in &msg_hits {
                                let (alloc_r, r_resp) = ui.allocate_exact_size(
                                    Vec2::new(row_target_w, 52.0),
                                    Sense::click(),
                                );
                                let r_rect = alloc_r.translate(Vec2::new(4.0, 0.0));
                                if r_resp.hovered() {
                                    ui.painter().rect_filled(
                                        r_rect,
                                        Rounding::same(10.0),
                                        pal.bg_hover,
                                    );
                                }
                                let av_c = Pos2::new(r_rect.left() + 24.0, r_rect.center().y);
                                let hit_ava =
                                    self.threads.get(*t_idx).and_then(|th| th.avatar.as_deref());
                                paint_user_avatar(
                                    ui.painter(),
                                    av_c,
                                    16.0,
                                    t_name,
                                    *t_group,
                                    hit_ava,
                                    &self.sticker_textures,
                                    &mut self.loading_stickers,
                                );
                                let tl = r_rect.left() + 50.0;
                                ui.painter().text(
                                    Pos2::new(tl, r_rect.top() + 9.0),
                                    egui::Align2::LEFT_TOP,
                                    truncate_chars(&display_thread_name(t_name, en), 20),
                                    FontId::proportional(12.8),
                                    pal.text_primary,
                                );
                                if !m_time.is_empty() {
                                    ui.painter().text(
                                        Pos2::new(r_rect.right() - 10.0, r_rect.top() + 10.0),
                                        egui::Align2::RIGHT_TOP,
                                        m_time,
                                        FontId::proportional(10.5),
                                        pal.text_muted,
                                    );
                                }
                                ui.painter().text(
                                    Pos2::new(tl, r_rect.top() + 28.0),
                                    egui::Align2::LEFT_TOP,
                                    truncate_chars(m_text, 30),
                                    FontId::proportional(11.8),
                                    pal.primary_hover,
                                );
                                if r_resp
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(m_text)
                                    .clicked()
                                {
                                    clicked_msg_hit = Some((*t_idx, query.clone()));
                                }
                            }
                        }

                        if !query.is_empty() && filtered_indices.is_empty() && msg_hits.is_empty() {
                            ui.vertical_centered(|ui| {
                                ui.add_space(32.0);
                                ui.label(
                                    RichText::new(crate::gui::theme::tr(
                                        en,
                                        "Không tìm thấy hội thoại hoặc tin nhắn phù hợp.",
                                        "No matching conversations or messages found.",
                                    ))
                                    .size(12.5)
                                    .color(pal.text_muted),
                                );
                            });
                        } else if query.is_empty()
                            && !pin_query_matched
                            && filtered_indices.is_empty()
                            && (self.thread_filter == ThreadFilter::Strangers
                                || self.strangers_drawer_open)
                        {
                            ui.vertical_centered(|ui| {
                                ui.add_space(32.0);
                                ui.label(
                                    RichText::new(crate::gui::theme::tr(
                                        en,
                                        "Không có tin nhắn từ người lạ.",
                                        "No messages from strangers.",
                                    ))
                                    .size(12.5)
                                    .color(pal.text_muted),
                                );
                            });
                        } else if query.is_empty()
                            && !pin_query_matched
                            && filtered_indices.is_empty()
                            && self.thread_filter == ThreadFilter::Oa
                        {
                            ui.vertical_centered(|ui| {
                                ui.add_space(32.0);
                                ui.label(
                                    RichText::new(crate::gui::theme::tr(
                                        en,
                                        "Không có hội thoại Official Account.",
                                        "No Official Account messages.",
                                    ))
                                    .size(12.5)
                                    .color(pal.text_muted),
                                );
                            });
                        }
                    });

                if let Some((idx, q_str)) = clicked_msg_hit {
                    self.open_conversation_index(
                        idx,
                        crate::gui::compose_state::OpenConversationOpts {
                            open_search_query: Some(q_str),
                            ..Default::default()
                        },
                    );
                }
                if let Some((idx, tid, is_group)) = clicked_thread {
                    let resolved_idx = self.threads.iter().position(|t| t.id == tid).unwrap_or(idx);
                    let th_hidden = self
                        .threads
                        .get(resolved_idx)
                        .map(|t| t.presentation.hidden)
                        .unwrap_or(false);
                    if pin_query_matched && self.is_thread_hidden(&tid, th_hidden) {
                        self.unlocked_hidden_threads.insert(tid.clone());
                    }
                    if self.is_thread_hidden_locked(&tid, th_hidden) {
                        self.open_hidden_pin_modal(HiddenPinAction::UnlockThread {
                            idx: resolved_idx,
                            thread_id: tid,
                            is_group,
                        });
                    } else {
                        let switched_thread = self.selected_thread_index != resolved_idx;
                        if switched_thread {
                            self.switch_thread_with_draft(resolved_idx);
                        }
                        self.reaction_unread_counts.remove(&tid);
                        if self.unread_counts.remove(&tid).is_some() {
                            let total_unread: usize = self.unread_counts.values().sum();
                            let title = if total_unread > 0 {
                                format!("({total_unread}) ctdozlite")
                            } else {
                                "ctdozlite".to_string()
                            };
                            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
                        }
                        // Lưu read-point để mở app lại không đếm lại (#119, #146).
                        if let Some(t) = self.threads.get_mut(resolved_idx) {
                            for m in &t.messages {
                                if !m.id.is_empty() {
                                    self.notified_msg_ids.insert(m.id.clone());
                                }
                            }
                            if let Some(mid) = crate::gui::advance_thread_read_point(t) {
                                let tid_c = tid.clone();
                                let uin_c = self.user_uin.clone();
                                std::thread::spawn(move || {
                                    let db = crate::store::db_path_for_account(&uin_c);
                                    if let Ok(mut store) = crate::store::MessageStore::open(&db) {
                                        let _ = store.set_thread_read(&tid_c, &mid);
                                    }
                                });
                            }
                        }
                        if !self.settings.block_seen {
                            let last_mid = self
                                .threads
                                .get(resolved_idx)
                                .and_then(|t| t.messages.last())
                                .map(|m| m.id.clone())
                                .unwrap_or_default();
                            if !last_mid.is_empty() {
                                if let Some(tx) = WORKER_TX.get() {
                                    let _ = tx.send(WorkerCmd::SendSeen {
                                        thread_id: tid.clone(),
                                        is_group,
                                        last_msg_id: last_mid,
                                    });
                                }
                            }
                        }
                        let current_len = self
                            .threads
                            .get(resolved_idx)
                            .map_or(0, |t| t.messages.len());
                        // Startup/refresh only preloads `PRELOAD_MSGS` (20) messages per thread;
                        // hydrate deeper once from SQLite (and cloud for groups/Cloud) on first open.
                        let has_unhydrated_stubs = self
                            .threads
                            .get(resolved_idx)
                            .is_some_and(|t| {
                                t.messages
                                    .iter()
                                    .any(crate::chat::is_unhydrated_media_stub)
                            });
                        let already_handled_once = self.hydrated_threads.contains(&tid)
                            || self.hydrating_threads.contains(&tid);
                        let needs_history = crate::history_sync::should_auto_hydrate_thread(
                            switched_thread,
                            current_len,
                            crate::store::MessageStore::PRELOAD_MSGS,
                            already_handled_once,
                            self.history_reached_start.contains(&tid),
                        ) || (switched_thread && has_unhydrated_stubs && !already_handled_once);
                        if needs_history {
                            if let Some(tx) = WORKER_TX.get() {
                                if tx
                                    .send(WorkerCmd::LoadGroupHistory {
                                        group_id: tid.clone(),
                                        is_group,
                                        have: current_len,
                                        user_initiated: false,
                                    })
                                    .is_ok()
                                {
                                    self.hydrating_threads.insert(tid);
                                }
                            }
                        }
                    }
                }
                if let Some(act) = pending_ctx_action {
                    match act {
                        ThreadCtxAction::TogglePin(tid, is_group, pin) => {
                            self.toggle_thread_pin(tid, is_group, pin);
                        }
                        ThreadCtxAction::SetLabel(tid, lbl_opt) => {
                            if let Some(lbl) = lbl_opt {
                                self.settings.thread_labels.insert(tid, lbl.clone());
                                let disp_lbl = localize_thread_label(&lbl, en);
                                self.show_toast(format!(
                                    "{}: {disp_lbl}",
                                    tr(en, "🏷️ Đã phân loại", "🏷️ Labeled")
                                ));
                            } else {
                                self.settings.thread_labels.remove(&tid);
                                self.show_toast(tr(
                                    en,
                                    "Đã bỏ thẻ phân loại",
                                    "Label removed",
                                ));
                            }
                            self.settings.save();
                        }
                        ThreadCtxAction::AssignFolder(tid, fname, add) => {
                            if let Some(f) = self
                                .settings
                                .chat_folders
                                .iter_mut()
                                .find(|f| f.name == fname)
                            {
                                if add {
                                    if !f.thread_ids.iter().any(|id| id == &tid) {
                                        f.thread_ids.push(tid.clone());
                                    }
                                    self.show_toast(if en {
                                        format!("Added to folder “{fname}”")
                                    } else {
                                        format!("Đã thêm vào folder “{fname}”")
                                    });
                                } else {
                                    f.thread_ids.retain(|id| id != &tid);
                                    self.show_toast(if en {
                                        format!("Removed from folder “{fname}”")
                                    } else {
                                        format!("Đã bỏ khỏi folder “{fname}”")
                                    });
                                }
                            }
                            self.settings.save();
                        }
                        ThreadCtxAction::ToggleUnread(tid, is_group, unread) => {
                            if unread {
                                self.unread_counts.insert(tid.clone(), 1);
                                self.show_toast(tr(
                                    en,
                                    "Đã đánh dấu chưa đọc",
                                    "Marked as unread",
                                ));
                            } else {
                                self.unread_counts.remove(&tid);
                                self.reaction_unread_counts.remove(&tid);
                            }
                            let total_unread: usize = self.unread_counts.values().sum();
                            let title = if total_unread > 0 {
                                format!("({total_unread}) ctdozlite")
                            } else {
                                "ctdozlite".to_string()
                            };
                            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
                            if let Some(tx) = WORKER_TX.get() {
                                let _ = tx.send(WorkerCmd::MarkThreadUnread {
                                    thread_id: tid,
                                    is_group,
                                    unread,
                                });
                            }
                        }
                        ThreadCtxAction::SetMute(tid, is_group, dur_opt, toast_txt) => {
                            let (dur_sec, mute) = match dur_opt {
                                Some(-1) => {
                                    crate::unread::set_muted_thread(
                                        &mut self.settings.muted_threads,
                                        &tid,
                                        is_group,
                                        -1,
                                    );
                                    (-1, true)
                                }
                                Some(d) => {
                                    crate::unread::set_muted_thread(
                                        &mut self.settings.muted_threads,
                                        &tid,
                                        is_group,
                                        now_unix + d,
                                    );
                                    (d, true)
                                }
                                None => {
                                    crate::unread::clear_muted_thread(
                                        &mut self.settings.muted_threads,
                                        &tid,
                                        is_group,
                                    );
                                    (-1, false)
                                }
                            };
                            for th in self.threads.iter_mut().filter(|t| {
                                t.is_group == is_group
                                    && crate::unread::mute_key_matches(&tid, &t.id, is_group)
                            }) {
                                th.presentation.muted = mute;
                                th.unread.muted = mute;
                                th.unread.muted_until = if mute && dur_sec > 0 {
                                    Some(now_unix + dur_sec)
                                } else {
                                    None
                                };
                                th.unread.settings_fresh = true;
                                th.unread.fresh = true;
                            }
                            self.settings.save();
                            self.persist_threads_async();
                            self.show_toast(toast_txt);
                            if let Some(tx) = WORKER_TX.get() {
                                let _ = tx.send(WorkerCmd::MuteThread {
                                    thread_id: tid,
                                    is_group,
                                    duration_sec: dur_sec,
                                    mute,
                                });
                            }
                        }
                        ThreadCtxAction::ToggleHide(tid, is_group, hide) => {
                            let is_hidden_now = self
                                .threads
                                .iter()
                                .find(|t| t.id == tid)
                                .map(|t| t.presentation.hidden)
                                .unwrap_or(true);
                            if !hide && self.is_thread_hidden_locked(&tid, is_hidden_now) {
                                self.open_hidden_pin_modal(HiddenPinAction::UnhideThread {
                                    thread_id: tid,
                                    is_group,
                                });
                            } else {
                                self.apply_hide_thread(tid, is_group, hide);
                            }
                        }
                        ThreadCtxAction::OpenSchedule(idx) => {
                            self.open_conversation_index(
                                idx,
                                crate::gui::compose_state::OpenConversationOpts {
                                    open_schedule: true,
                                    ..Default::default()
                                },
                            );
                        }
                        ThreadCtxAction::DeleteConv(idx, tid, tname, is_group, last_msg_id) => {
                            self.pending_delete_thread =
                                Some((idx, tid, tname, is_group, last_msg_id));
                        }
                        ThreadCtxAction::LeaveGroup(idx, tid, tname) => {
                            self.pending_leave_group = Some((idx, tid, tname));
                        }
                        ThreadCtxAction::ReportConv(tname) => {
                            let disp = display_thread_name(&tname, en);
                            self.show_toast(if en {
                                format!("🚩 Reported conversation \"{disp}\" to Zalo")
                            } else {
                                format!("🚩 Đã gửi báo xấu hội thoại \"{disp}\" tới hệ thống Zalo")
                            });
                        }
                    }
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_visible_stranger_thread_hides_hidden_empty_groups_and_cloud() {
        let mut friends = HashSet::new();
        friends.insert("friend1".to_string());
        let status_map = HashMap::new();
        let make = |id: &str, name: &str, is_group: bool| Thread {
            id: id.to_string(),
            name: name.to_string(),
            preview: "hi".to_string(),
            time: String::new(),
            avatar: None,
            is_group,
            messages: Vec::new(),
            vanish: None,
            presentation: Default::default(),
            unread: Default::default(),
        };
        let stranger = make("999001", "Alice", false);
        assert!(is_visible_stranger_thread(
            &stranger, &friends, true, "me123", &status_map, false, true
        ));
        assert!(!is_visible_stranger_thread(
            &stranger, &friends, true, "me123", &status_map, true, true
        ));
        assert!(!is_visible_stranger_thread(
            &stranger, &friends, true, "me123", &status_map, false, false
        ));
        let group = make("g1", "Team", true);
        assert!(!is_visible_stranger_thread(
            &group, &friends, true, "me123", &status_map, false, true
        ));
        let cloud = make("me123", "Cloud của tôi", false);
        assert!(!is_visible_stranger_thread(
            &cloud, &friends, true, "me123", &status_map, false, true
        ));
    }

    #[test]
    fn sidebar_filter_hides_strangers_and_oa_outside_dedicated_tabs() {
        assert!(!thread_matches_sidebar_filter(
            ThreadFilter::All,
            false,
            true,
            false,
            false,
            true
        ));
        assert!(!thread_matches_sidebar_filter(
            ThreadFilter::Direct,
            false,
            true,
            false,
            false,
            true
        ));
        assert!(!thread_matches_sidebar_filter(
            ThreadFilter::Groups,
            false,
            true,
            false,
            false,
            true
        ));
        assert!(thread_matches_sidebar_filter(
            ThreadFilter::Strangers,
            false,
            true,
            false,
            false,
            true
        ));
        assert!(!thread_matches_sidebar_filter(
            ThreadFilter::Oa,
            false,
            true,
            false,
            false,
            true
        ));
        assert!(thread_matches_sidebar_filter(
            ThreadFilter::All,
            false,
            true,
            false,
            true,
            true
        ));
        assert!(thread_matches_sidebar_filter(
            ThreadFilter::All,
            false,
            false,
            false,
            false,
            true
        ));
        assert!(thread_matches_sidebar_filter(
            ThreadFilter::Direct,
            false,
            false,
            false,
            false,
            true
        ));
        assert!(!thread_matches_sidebar_filter(
            ThreadFilter::Strangers,
            false,
            false,
            false,
            false,
            true
        ));
        assert!(thread_matches_sidebar_filter(
            ThreadFilter::All,
            false,
            true,
            false,
            false,
            false
        ));

        assert!(!thread_matches_sidebar_filter(
            ThreadFilter::All,
            false,
            false,
            true,
            false,
            true
        ));
        assert!(!thread_matches_sidebar_filter(
            ThreadFilter::Direct,
            false,
            false,
            true,
            false,
            true
        ));
        assert!(!thread_matches_sidebar_filter(
            ThreadFilter::Groups,
            false,
            false,
            true,
            false,
            true
        ));
        assert!(!thread_matches_sidebar_filter(
            ThreadFilter::Strangers,
            false,
            false,
            true,
            false,
            true
        ));
        assert!(thread_matches_sidebar_filter(
            ThreadFilter::Oa,
            false,
            false,
            true,
            false,
            true
        ));
        assert!(thread_matches_sidebar_filter(
            ThreadFilter::All,
            false,
            false,
            true,
            false,
            false
        ));
    }
}

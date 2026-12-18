use super::*;

impl ZaloGuiApp {
    pub(super) fn render_doc_viewer_modal(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        let Some((msg_id, file_name, text)) = self.doc_viewer.clone() else {
            return;
        };
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.doc_viewer = None;
            return;
        }
        let en = self.is_en();
        let ext = crate::chat::attachment_file_extension(&file_name);
        let is_sheet = crate::doc_preview::is_spreadsheet_ext(&ext);
        let search_id = egui::Id::new("doc_viewer_search").with(&msg_id);
        let sheet_id = egui::Id::new("doc_viewer_sheet").with(&msg_id);
        let mut query = ctx
            .data(|d| d.get_temp::<String>(search_id))
            .unwrap_or_default();
        let mut active_sheet = ctx
            .data(|d| d.get_temp::<usize>(sheet_id))
            .unwrap_or(0);

        let sheets = is_sheet.then(|| crate::doc_preview::parse_sheets_from_text(&text, &ext));
        if let Some(ref s) = sheets {
            active_sheet = active_sheet.min(s.len().saturating_sub(1));
        }

        let mut open = true;
        let mut close = false;
        let title = format!("📄 {}", truncate_chars(&file_name, 52));
        egui::Window::new(title)
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .default_width((ctx.screen_rect().width() * 0.72).clamp(420.0, 780.0))
            .default_height((ctx.screen_rect().height() * 0.76).clamp(340.0, 680.0))
            .frame(
                egui::Frame::window(&ctx.style())
                    .fill(pal.bg_elevated)
                    .rounding(Rounding::same(14.0))
                    .stroke(Stroke::new(1.2_f32, pal.primary))
                    .inner_margin(Margin::symmetric(16.0, 12.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let meta = if let Some(ref s) = sheets {
                        let rows = s.get(active_sheet).map(|sh| sh.rows.len()).unwrap_or(0);
                        if en {
                            let sheet_word = if s.len() == 1 { "sheet" } else { "sheets" };
                            format!(
                                "{} {sheet_word} · {} rows · {} chars",
                                s.len(),
                                rows,
                                text.chars().count()
                            )
                        } else {
                            format!(
                                "{} sheet · {} dòng · {} ký tự",
                                s.len(),
                                rows,
                                text.chars().count()
                            )
                        }
                    } else if en {
                        format!(
                            "{} lines · {} chars",
                            text.lines().count(),
                            text.chars().count()
                        )
                    } else {
                        format!(
                            "{} dòng · {} ký tự",
                            text.lines().count(),
                            text.chars().count()
                        )
                    };
                    ui.label(RichText::new(meta).size(11.5).color(pal.text_muted));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(crate::gui::theme::tr(en, "Sao chép", "Copy"))
                                        .size(12.5)
                                        .color(pal.primary),
                                )
                                .min_size(Vec2::new(88.0, 28.0)),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            ui.ctx().copy_text(text.clone());
                            self.show_toast(crate::gui::theme::tr(
                                en,
                                "Đã sao chép nội dung xem trước.",
                                "Copied preview content.",
                            ));
                        }
                        if !query.is_empty()
                            && ui
                                .add(egui::Button::new(
                                    RichText::new(lucide::X).size(11.5).color(pal.text_muted),
                                ))
                                .on_hover_text(crate::gui::theme::tr(
                                    en,
                                    "Xoá tìm kiếm",
                                    "Clear search",
                                ))
                                .clicked()
                        {
                            query.clear();
                        }
                        ui.add(
                            egui::TextEdit::singleline(&mut query)
                                .hint_text(crate::gui::theme::tr(
                                    en,
                                    "🔍 Tìm trong tài liệu…",
                                    "🔍 Search in document…",
                                ))
                                .desired_width(185.0),
                        );
                    });
                });

                if let Some(ref s) = sheets {
                    if s.len() > 1 {
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            for (idx, sheet) in s.iter().enumerate() {
                                let selected = idx == active_sheet;
                                if ui
                                    .selectable_label(
                                        selected,
                                        RichText::new(&sheet.name).size(12.0).color(if selected {
                                            pal.primary
                                        } else {
                                            pal.text_secondary
                                        }),
                                    )
                                    .clicked()
                                {
                                    active_sheet = idx;
                                }
                            }
                        });
                    }
                }

                ui.add_space(6.0);
                let body_max_h = (ui.available_height() - 42.0).max(160.0);
                let q_lower = query.trim().to_ascii_lowercase();

                if let Some(ref s) = sheets {
                    if let Some(sheet) = s.get(active_sheet) {
                        let col_count = sheet
                            .rows
                            .iter()
                            .map(|r| r.len())
                            .max()
                            .unwrap_or(0)
                            .min(crate::doc_preview::MAX_SHEET_COLS);
                        let matched: Vec<(usize, &Vec<String>)> = sheet
                            .rows
                            .iter()
                            .enumerate()
                            .filter(|(_, row)| {
                                q_lower.is_empty()
                                    || row
                                        .iter()
                                        .any(|c| c.to_ascii_lowercase().contains(&q_lower))
                            })
                            .collect();

                        egui::ScrollArea::both()
                            .max_height(body_max_h)
                            .auto_shrink([false; 2])
                            .show(ui, |ui| {
                                if matched.is_empty() {
                                    ui.label(
                                        RichText::new(crate::gui::theme::tr(
                                            en,
                                            "Không có dòng nào khớp từ khoá.",
                                            "No matching rows.",
                                        ))
                                        .size(12.5)
                                        .color(pal.text_muted),
                                    );
                                    return;
                                }
                                egui::Grid::new(("doc_sheet_grid", &msg_id, active_sheet))
                                    .striped(true)
                                    .spacing([12.0, 4.0])
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new("#")
                                                .size(11.5)
                                                .strong()
                                                .color(pal.text_muted),
                                        );
                                        for col in 0..col_count {
                                            ui.label(
                                                RichText::new(Self::excel_col_label(col))
                                                    .size(11.5)
                                                    .strong()
                                                    .color(pal.primary),
                                            );
                                        }
                                        ui.end_row();

                                        for (row_idx, row) in matched {
                                            ui.label(
                                                RichText::new((row_idx + 1).to_string())
                                                    .size(11.5)
                                                    .color(pal.text_muted),
                                            );
                                            for col in 0..col_count {
                                                let cell = row
                                                    .get(col)
                                                    .map(String::as_str)
                                                    .unwrap_or("");
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(cell)
                                                            .size(12.5)
                                                            .color(pal.text_primary),
                                                    )
                                                    .selectable(true),
                                                );
                                            }
                                            ui.end_row();
                                        }
                                    });
                            });
                    } else {
                        ui.label(
                            RichText::new(crate::gui::theme::tr(
                                en,
                                "Bảng tính không có dữ liệu.",
                                "Spreadsheet has no data.",
                            ))
                            .size(12.5)
                            .color(pal.text_muted),
                        );
                    }
                } else {
                    egui::ScrollArea::vertical()
                        .max_height(body_max_h)
                        .auto_shrink([false; 2])
                        .show(ui, |ui| {
                            if q_lower.is_empty() {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&text).size(13.0).color(pal.text_primary),
                                    )
                                    .wrap()
                                    .selectable(true),
                                );
                            } else {
                                let matches: Vec<(usize, &str)> = text
                                    .lines()
                                    .enumerate()
                                    .filter(|(_, line)| {
                                        line.to_ascii_lowercase().contains(&q_lower)
                                    })
                                    .collect();
                                let match_hdr = if en {
                                    format!("Found {} matching lines:", matches.len())
                                } else {
                                    format!("Tìm thấy {} dòng khớp:", matches.len())
                                };
                                ui.label(RichText::new(match_hdr).size(11.5).color(pal.primary));
                                ui.add_space(4.0);
                                for (idx, line) in matches {
                                    ui.horizontal_top(|ui| {
                                        ui.label(
                                            RichText::new(format!("L{}", idx + 1))
                                                .size(11.5)
                                                .monospace()
                                                .color(pal.text_muted),
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(line)
                                                    .size(13.0)
                                                    .color(pal.text_primary),
                                            )
                                            .wrap()
                                            .selectable(true),
                                        );
                                    });
                                }
                            }
                        });
                }

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(crate::gui::theme::tr(en, "Đóng", "Close"))
                                        .size(12.5)
                                        .color(pal.text_secondary),
                                )
                                .min_size(Vec2::new(92.0, 30.0)),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            close = true;
                        }
                    });
                });
            });

        ctx.data_mut(|d| {
            d.insert_temp(search_id, query);
            d.insert_temp(sheet_id, active_sheet);
        });
        if !open || close {
            self.doc_viewer = None;
        }
    }

    fn excel_col_label(mut idx: usize) -> String {
        let mut out = Vec::new();
        loop {
            out.push((b'A' + (idx % 26) as u8) as char);
            if idx < 26 {
                break;
            }
            idx = idx / 26 - 1;
        }
        out.into_iter().rev().collect()
    }

    pub(super) fn render_image_viewer_modal(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        let Some(mut viewer) = self.image_viewer.clone() else {
            return;
        };

        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            if let Some(ref hk) = viewer.hd_tex_key {
                self.sticker_textures.remove(hk);
                self.texture_lru.remove(hk);
            }
            if let Some(ref sk) = viewer.sr_tex_key {
                self.sticker_textures.remove(sk);
                self.texture_lru.remove(sk);
            }
            self.image_viewer = None;
            return;
        }
        let en = self.is_en();

        // First frame: collect the conversation's photos so the user can browse them.
        if viewer.gallery.is_empty() {
            let gallery = self.build_photo_gallery();
            match gallery.iter().position(|g| g.tex_key == viewer.tex_key) {
                Some(i) => {
                    viewer.gallery = gallery;
                    viewer.gallery_index = i;
                    self.prefetch_gallery_neighbours(&viewer);
                }
                // Opened from elsewhere (feed, media drawer…): browse just this photo.
                None => {
                    viewer.gallery = vec![GalleryPhoto {
                        tex_key: viewer.tex_key.clone(),
                        thumb_url: String::new(),
                        full_url: viewer.full_url.clone(),
                        title: viewer.title.clone(),
                        sender: viewer.sender.clone(),
                        time: viewer.time.clone(),
                    }];
                    viewer.gallery_index = 0;
                }
            }
        }
        let gallery_len = viewer.gallery.len();
        let mut go_to: Option<usize> = None;
        if gallery_len > 1 {
            let (left, right) =
                ctx.input(|i| (i.key_pressed(Key::ArrowLeft), i.key_pressed(Key::ArrowRight)));
            if left && viewer.gallery_index > 0 {
                go_to = Some(viewer.gallery_index - 1);
            } else if right && viewer.gallery_index + 1 < gallery_len {
                go_to = Some(viewer.gallery_index + 1);
            }
        }
        // Thumbnail strip: up to 11 photos centred on the current one.
        let strip: Vec<(usize, Option<egui::TextureHandle>)> = if gallery_len > 1 {
            let half = 5usize;
            let start = viewer
                .gallery_index
                .saturating_sub(half)
                .min(gallery_len.saturating_sub(half * 2 + 1));
            let end = (start + half * 2 + 1).min(gallery_len);
            (start..end)
                .map(|i| (i, self.sticker_textures.get(&viewer.gallery[i].tex_key).cloned()))
                .collect()
        } else {
            Vec::new()
        };
        let strip_missing: Vec<(String, String)> = strip
            .iter()
            .filter(|(_, t)| t.is_none())
            .map(|(i, _)| &viewer.gallery[*i])
            .filter(|g| !g.thumb_url.is_empty())
            .map(|g| (g.tex_key.clone(), g.thumb_url.clone()))
            .collect();
        for (key, url) in strip_missing {
            self.request_sticker_image(key, url);
        }

        let screen_rect = ctx.screen_rect();
        // Start below the 32px custom frameless title bar so window controls stay accessible
        let viewer_top = (screen_rect.top() + 32.0).min(screen_rect.bottom());
        let toolbar_h = 46.0_f32;
        let toolbar_rect = Rect::from_min_max(
            Pos2::new(screen_rect.left(), viewer_top),
            Pos2::new(
                screen_rect.right(),
                (viewer_top + toolbar_h).min(screen_rect.bottom()),
            ),
        );
        let stage_area_rect = Rect::from_min_max(
            Pos2::new(screen_rect.left(), toolbar_rect.bottom()),
            screen_rect.max,
        );
        let mut should_close = false;

        let base_info = if let Some((hk, tex)) = viewer
            .hd_tex_key
            .as_ref()
            .and_then(|hk| self.sticker_textures.get(hk).map(|t| (hk.as_str(), t)))
        {
            crate::gui::mark_texture_used(hk);
            Some((hk.to_string(), tex.size(), viewer.full_url.clone(), tex.clone()))
        } else if let Some(tex) = self.sticker_textures.get(&viewer.tex_key) {
            crate::gui::mark_texture_used(&viewer.tex_key);
            let thumb_fallback = viewer
                .gallery
                .get(viewer.gallery_index)
                .map(|g| g.thumb_url.as_str())
                .filter(|u| !u.is_empty())
                .unwrap_or(viewer.full_url.as_str())
                .to_string();
            Some((viewer.tex_key.clone(), tex.size(), thumb_fallback, tex.clone()))
        } else {
            None
        };

        let ppp = ctx.pixels_per_point().max(1.0);
        let max_stage_w = (stage_area_rect.width() - 48.0).max(160.0);
        let max_stage_h = (stage_area_rect.height() - 36.0).max(120.0);

        let (base_w, base_h, fit_scale, natural_dims) = if let Some((_, [tw, th], _, _)) = &base_info
        {
            let (_, fs, bw, bh) = crate::gui::layout::compute_viewer_image_rect(
                stage_area_rect.center(),
                Vec2::ZERO,
                [*tw, *th],
                max_stage_w,
                max_stage_h,
                1.0,
                ppp,
            );
            (bw, bh, fs, Some((*tw, *th)))
        } else {
            (
                340.0_f32.min(max_stage_w),
                220.0_f32.min(max_stage_h),
                1.0,
                None,
            )
        };
        let max_user_zoom = (8.0 / fit_scale.max(0.05)).max(8.0).min(32.0);

        let scroll_y = ctx.input(|i| {
            if i.raw_scroll_delta.y.abs() > 0.1 {
                i.raw_scroll_delta.y
            } else {
                i.smooth_scroll_delta.y
            }
        });
        if scroll_y.abs() > 0.1 {
            let old_zoom = viewer.zoom;
            let factor = if scroll_y > 0.0 { 1.15 } else { 1.0 / 1.15 };
            let new_zoom = (old_zoom * factor).max(0.25).min(max_user_zoom);
            if let Some(ptr) = ctx.input(|i| i.pointer.hover_pos()) {
                if stage_area_rect.contains(ptr) {
                    let rel = ptr - (stage_area_rect.center() + viewer.pan);
                    viewer.pan -= rel * (new_zoom / old_zoom - 1.0);
                }
            }
            viewer.zoom = new_zoom;
        }

        let (mut img_rect, disp_w, disp_h) = if let Some((_, dims, _, _)) = &base_info {
            let (r, _, dw, dh) = crate::gui::layout::compute_viewer_image_rect(
                stage_area_rect.center(),
                viewer.pan,
                *dims,
                max_stage_w,
                max_stage_h,
                viewer.zoom,
                ppp,
            );
            (r, dw, dh)
        } else {
            let dw = (base_w * viewer.zoom).max(48.0);
            let dh = (base_h * viewer.zoom).max(48.0);
            (
                Rect::from_center_size(stage_area_rect.center() + viewer.pan, Vec2::new(dw, dh)),
                dw,
                dh,
            )
        };

        let max_pan_x = ((disp_w - stage_area_rect.width() + 40.0) * 0.5).max(0.0);
        let max_pan_y = ((disp_h - stage_area_rect.height() + 40.0) * 0.5).max(0.0);
        viewer.pan.x = viewer.pan.x.clamp(-max_pan_x, max_pan_x);
        viewer.pan.y = viewer.pan.y.clamp(-max_pan_y, max_pan_y);
        if let Some((_, dims, _, _)) = &base_info {
            img_rect = crate::gui::layout::compute_viewer_image_rect(
                stage_area_rect.center(),
                viewer.pan,
                *dims,
                max_stage_w,
                max_stage_h,
                viewer.zoom,
                ppp,
            )
            .0;
        }

        let active_tex: Option<egui::TextureHandle> =
            if let Some((base_key, _, src_url, base_tex)) = base_info {
                let (chosen_tex, wanted_sr) = crate::gui::messages::resolve_crisp_display_texture(
                    &base_key,
                    &base_tex,
                    &src_url,
                    img_rect.width() * ppp,
                    img_rect.height() * ppp,
                    &self.sticker_textures,
                    &mut self.loading_stickers,
                    &self.failed_stickers,
                );
                let chosen = chosen_tex.clone();
                if viewer.sr_tex_key != wanted_sr {
                    if let Some(old_sr) = viewer.sr_tex_key.take() {
                        self.sticker_textures.remove(&old_sr);
                        self.texture_lru.remove(&old_sr);
                    }
                    viewer.sr_tex_key = wanted_sr;
                }
                Some(chosen)
            } else {
                None
            };

        egui::Area::new(Id::new("image_viewer_backdrop"))
            .order(egui::Order::Foreground)
            .constrain(false)
            .fixed_pos(stage_area_rect.min)
            .show(ctx, |ui| {
                let (bg_rect, bg_resp) =
                    ui.allocate_exact_size(stage_area_rect.size(), Sense::click_and_drag());
                let painter = ui.painter().with_clip_rect(bg_rect);
                let bg_col = if pal.is_dark {
                    Color32::from_rgba_unmultiplied(24, 26, 31, 244)
                } else {
                    Color32::from_rgba_unmultiplied(24, 28, 36, 228)
                };
                painter.rect_filled(bg_rect, Rounding::ZERO, bg_col);

                if let Some(ref tex) = active_tex {
                    painter.image(
                        tex.id(),
                        img_rect,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    painter.rect_stroke(img_rect, Rounding::ZERO, Stroke::new(1.0_f32, pal.border));

                    if bg_resp.dragged_by(egui::PointerButton::Primary) {
                        viewer.pan += bg_resp.drag_delta();
                        viewer.pan.x = viewer.pan.x.clamp(-max_pan_x, max_pan_x);
                        viewer.pan.y = viewer.pan.y.clamp(-max_pan_y, max_pan_y);
                        ctx.set_cursor_icon(CursorIcon::Grabbing);
                    } else if let Some(ptr) = bg_resp.hover_pos() {
                        if img_rect.contains(ptr) && (max_pan_x > 1.0 || max_pan_y > 1.0) {
                            ctx.set_cursor_icon(CursorIcon::Grab);
                        }
                    }

                    if bg_resp.double_clicked() {
                        if fit_scale < 0.85 {
                            let native_zoom = (1.0 / fit_scale.max(0.05)).max(1.1).min(max_user_zoom);
                            if (viewer.zoom - 1.0).abs() < 0.05 {
                                viewer.zoom = native_zoom;
                            } else {
                                viewer.zoom = 1.0;
                                viewer.pan = Vec2::ZERO;
                            }
                        } else if (viewer.zoom - 1.0).abs() < 0.05 {
                            viewer.zoom = 2.0_f32.min(max_user_zoom);
                        } else {
                            viewer.zoom = 1.0;
                            viewer.pan = Vec2::ZERO;
                        }
                    } else if bg_resp.clicked() {
                        let ptr = bg_resp
                            .interact_pointer_pos()
                            .or_else(|| ctx.input(|i| i.pointer.latest_pos()));
                        if ptr.map(|p| !img_rect.contains(p)).unwrap_or(false) {
                            should_close = true;
                        }
                    }
                } else {
                    painter.rect_filled(img_rect, Rounding::same(8.0), pal.bg_elevated);
                    painter.rect_stroke(
                        img_rect,
                        Rounding::same(8.0),
                        Stroke::new(1.0_f32, pal.border),
                    );
                    painter.text(
                        img_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        crate::gui::theme::tr(en, "Đang tải hình ảnh…", "Loading image…"),
                        FontId::proportional(13.0),
                        pal.text_primary,
                    );
                    if bg_resp.clicked() {
                        should_close = true;
                    }
                }

                // Floating close button (top-right of the stage), always visible.
                let close_r = Rect::from_center_size(
                    Pos2::new(bg_rect.right() - 30.0, bg_rect.top() + 30.0),
                    Vec2::splat(36.0),
                );
                let close_resp = ui
                    .interact(close_r, Id::new("img_viewer_float_close"), Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(crate::gui::theme::tr(en, "Đóng (Esc)", "Close (Esc)"));
                painter.circle_filled(
                    close_r.center(),
                    18.0,
                    Color32::from_black_alpha(if close_resp.hovered() { 200 } else { 130 }),
                );
                draw_lucide_icon(&painter, close_r.center(), lucide::X, 16.0, Color32::WHITE);
                if close_resp.clicked() {
                    should_close = true;
                }

                if gallery_len > 1 {
                    // Counter pill (top centre).
                    let counter = format!("{} / {}", viewer.gallery_index + 1, gallery_len);
                    let pill = Rect::from_center_size(
                        Pos2::new(bg_rect.center().x, bg_rect.top() + 26.0),
                        Vec2::new(72.0, 26.0),
                    );
                    painter.rect_filled(pill, Rounding::same(13.0), Color32::from_black_alpha(150));
                    painter.text(
                        pill.center(),
                        egui::Align2::CENTER_CENTER,
                        counter,
                        FontId::proportional(12.5),
                        Color32::WHITE,
                    );

                    // Prev / next arrows (vertically centred on the stage).
                    let strip_h = 72.0;
                    let mid_y = (bg_rect.top() + bg_rect.bottom() - strip_h) * 0.5;
                    for (dir, x, icon, tip) in [
                        (
                            -1i32,
                            bg_rect.left() + 40.0,
                            lucide::CHEVRON_LEFT,
                            crate::gui::theme::tr(en, "Ảnh trước (←)", "Previous photo (←)"),
                        ),
                        (
                            1i32,
                            bg_rect.right() - 40.0,
                            lucide::CHEVRON_RIGHT,
                            crate::gui::theme::tr(en, "Ảnh sau (→)", "Next photo (→)"),
                        ),
                    ] {
                        let target = viewer.gallery_index as i64 + dir as i64;
                        if target < 0 || target >= gallery_len as i64 {
                            continue;
                        }
                        let r = Rect::from_center_size(Pos2::new(x, mid_y), Vec2::splat(46.0));
                        let resp = ui
                            .interact(r, Id::new(("img_viewer_nav", dir)), Sense::click())
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(tip);
                        painter.circle_filled(
                            r.center(),
                            23.0,
                            Color32::from_black_alpha(if resp.hovered() { 200 } else { 120 }),
                        );
                        draw_lucide_icon(&painter, r.center(), icon, 22.0, Color32::WHITE);
                        if resp.clicked() {
                            go_to = Some(target as usize);
                        }
                    }

                    // Thumbnail strip (bottom centre).
                    let cell = 52.0_f32;
                    let gap = 6.0_f32;
                    let total_w = strip.len() as f32 * (cell + gap) - gap;
                    let strip_rect = Rect::from_center_size(
                        Pos2::new(bg_rect.center().x, bg_rect.bottom() - strip_h * 0.5),
                        Vec2::new(total_w + 16.0, cell + 12.0),
                    );
                    painter.rect_filled(strip_rect, Rounding::same(10.0), Color32::from_black_alpha(140));
                    let mut x = strip_rect.left() + 8.0;
                    for (i, tex) in &strip {
                        let r = Rect::from_min_size(
                            Pos2::new(x, strip_rect.top() + 6.0),
                            Vec2::splat(cell),
                        );
                        x += cell + gap;
                        let resp = ui
                            .interact(r, Id::new(("img_viewer_thumb", *i)), Sense::click())
                            .on_hover_cursor(CursorIcon::PointingHand);
                        match tex {
                            Some(t) => {
                                // Centre-crop to a square.
                                let [tw, th] = t.size();
                                let (tw, th) = (tw.max(1) as f32, th.max(1) as f32);
                                let uv = if tw > th {
                                    let d = (1.0 - th / tw) * 0.5;
                                    Rect::from_min_max(Pos2::new(d, 0.0), Pos2::new(1.0 - d, 1.0))
                                } else {
                                    let d = (1.0 - tw / th) * 0.5;
                                    Rect::from_min_max(Pos2::new(0.0, d), Pos2::new(1.0, 1.0 - d))
                                };
                                painter.image(t.id(), r, uv, Color32::WHITE);
                            }
                            None => {
                                painter.rect_filled(r, Rounding::same(4.0), pal.bg_elevated);
                            }
                        }
                        let current = *i == viewer.gallery_index;
                        painter.rect_stroke(
                            r,
                            Rounding::same(4.0),
                            if current {
                                Stroke::new(2.5_f32, pal.primary)
                            } else if resp.hovered() {
                                Stroke::new(1.5_f32, Color32::WHITE)
                            } else {
                                Stroke::new(1.0_f32, Color32::from_white_alpha(40))
                            },
                        );
                        if !current {
                            painter.rect_filled(r, Rounding::same(4.0), Color32::from_black_alpha(70));
                        }
                        if resp.clicked() && !current {
                            go_to = Some(*i);
                        }
                    }
                }
            });
        // 3. Clean Unified Top Toolbar Bar (docked under custom title bar, matching Atom One Dark pal.bg_sidebar)
        let clean_title = {
            let mut t = viewer.title.trim().trim_start_matches(lucide::IMAGE).trim();
            if let Some(paren_idx) = t.rfind(" (") {
                if t[paren_idx..].contains('×')
                    || t[paren_idx..].contains("KB")
                    || t[paren_idx..].contains("MB")
                {
                    t = t[..paren_idx].trim();
                }
            }
            if t.is_empty() {
                crate::gui::theme::tr(en, "Hình ảnh đính kèm", "Attached image")
            } else if t == "Hình ảnh" {
                crate::gui::theme::tr(en, "Hình ảnh", "Image")
            } else {
                t
            }
        };

        egui::Area::new(Id::new("image_viewer_top_bar"))
            .order(egui::Order::Tooltip)
            .fixed_pos(toolbar_rect.min)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(pal.bg_sidebar)
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .inner_margin(Margin::symmetric(16.0, 6.0))
                    .show(ui, |ui| {
                        ui.set_min_size(Vec2::new(
                            (toolbar_rect.width() - 32.0).max(200.0),
                            toolbar_h - 12.0,
                        ));
                        ui.set_max_size(Vec2::new(
                            (toolbar_rect.width() - 32.0).max(200.0),
                            toolbar_h - 12.0,
                        ));
                        ui.horizontal_centered(|ui| {
                            // Left: Subtle icon badge + filename + sender/time/dimensions
                            let (badge_r, _) =
                                ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                            ui.painter()
                                .rect_filled(badge_r, Rounding::same(6.0), pal.bg_elevated);
                            draw_icon_image(
                                ui.painter(),
                                badge_r.center(),
                                15.0,
                                pal.primary_hover,
                            );
                            ui.add_space(4.0);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.label(
                                    RichText::new(truncate_chars(clean_title, 44))
                                        .size(13.0)
                                        .color(pal.text_primary)
                                        .strong(),
                                );
                                let dim_str = match natural_dims {
                                    Some((tw, th)) => format!(" · {tw}×{th} px"),
                                    None => String::new(),
                                };
                                let sender_disp = if en && viewer.sender == "Bạn" {
                                    "You"
                                } else {
                                    viewer.sender.as_str()
                                };
                                let sub = if viewer.time.is_empty() {
                                    format!("{sender_disp}{dim_str}")
                                } else if en {
                                    format!("Sent by {sender_disp} at {}{dim_str}", viewer.time)
                                } else {
                                    format!("Gửi bởi {sender_disp} lúc {}{dim_str}", viewer.time)
                                };
                                ui.label(RichText::new(sub).size(11.0).color(pal.text_muted));
                            });

                            // Right: Unified Zoom + Actions + Close
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;

                                // Close button (30x28, Atom One Dark style)
                                let (close_r, close_resp) =
                                    ui.allocate_exact_size(Vec2::new(30.0, 28.0), Sense::click());
                                ui.painter().rect_filled(
                                    close_r,
                                    Rounding::same(6.0),
                                    if close_resp.hovered() {
                                        pal.danger
                                    } else {
                                        pal.bg_elevated
                                    },
                                );
                                ui.painter().rect_stroke(
                                    close_r,
                                    Rounding::same(6.0),
                                    Stroke::new(1.0_f32, pal.border),
                                );
                                draw_lucide_icon(
                                    ui.painter(),
                                    close_r.center(),
                                    lucide::X,
                                    14.5,
                                    if close_resp.hovered() {
                                        Color32::WHITE
                                    } else {
                                        pal.text_secondary
                                    },
                                );
                                let close_lbl = crate::gui::theme::tr(
                                    en,
                                    "Đóng xem ảnh (Esc)",
                                    "Close image viewer (Esc)",
                                );
                                let close_resp = close_resp
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(close_lbl);
                                let (_, close_act) = crate::gui::theme::a11y_button(
                                    ui,
                                    close_resp,
                                    close_lbl,
                                    true,
                                    pal,
                                    Rounding::same(6.0),
                                    false,
                                );
                                if close_act {
                                    should_close = true;
                                }

                                if !viewer.full_url.is_empty() {
                                    let save_btn = egui::Button::new(
                                        RichText::new(format!(
                                            "{} {}",
                                            lucide::DOWNLOAD,
                                            crate::gui::theme::tr(en, "Tải về", "Download")
                                        ))
                                        .size(11.8)
                                        .color(pal.text_primary),
                                    )
                                    .fill(pal.bg_elevated)
                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                    .rounding(Rounding::same(6.0))
                                    .min_size(Vec2::new(72.0, 28.0));
                                    if ui
                                        .add(save_btn)
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(crate::gui::theme::tr(
                                            en,
                                            "Tải ảnh về máy (thư mục Downloads)",
                                            "Download image (Downloads folder)",
                                        ))
                                        .clicked()
                                    {
                                        self.save_media(
                                            viewer.full_url.clone(),
                                            viewer.title.clone(),
                                        );
                                    }

                                    let ext_btn = egui::Button::new(
                                        RichText::new(format!(
                                            "{} {}",
                                            lucide::EXTERNAL_LINK,
                                            crate::gui::theme::tr(en, "Mở gốc", "Open original")
                                        ))
                                        .size(11.8)
                                        .color(pal.text_primary),
                                    )
                                    .fill(pal.bg_elevated)
                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                    .rounding(Rounding::same(6.0))
                                    .min_size(Vec2::new(72.0, 28.0));
                                    if ui
                                        .add(ext_btn)
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(&viewer.full_url)
                                        .clicked()
                                    {
                                        if let Err(e) = open_external_url(&viewer.full_url) {
                                            self.show_toast(format!("⚠️ {e}"));
                                        }
                                    }

                                    let copy_btn = egui::Button::new(
                                        RichText::new(format!(
                                            "{} {}",
                                            lucide::COPY,
                                            crate::gui::theme::tr(en, "Sao chép", "Copy")
                                        ))
                                        .size(11.8)
                                        .color(pal.text_secondary),
                                    )
                                    .fill(pal.bg_elevated)
                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                    .rounding(Rounding::same(6.0))
                                    .min_size(Vec2::new(78.0, 28.0));
                                    if ui
                                        .add(copy_btn)
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        ui.ctx().copy_text(viewer.full_url.clone());
                                        self.show_toast(crate::gui::theme::tr(
                                            en,
                                            "Đã sao chép đường dẫn ảnh vào bộ nhớ tạm",
                                            "Copied image URL to clipboard",
                                        ));
                                    }
                                }

                                let zin_btn = egui::Button::new(
                                    RichText::new(lucide::PLUS)
                                        .size(12.5)
                                        .color(pal.text_secondary),
                                )
                                .fill(pal.bg_elevated)
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .rounding(Rounding::same(6.0))
                                .min_size(Vec2::new(28.0, 28.0));
                                let zoom_step = (0.25 / fit_scale.max(0.1)).max(0.25).min(1.0);
                                if ui
                                    .add(zin_btn)
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(crate::gui::theme::tr(
                                        en,
                                        "Phóng to (+25%)",
                                        "Zoom in (+25%)",
                                    ))
                                    .clicked()
                                {
                                    viewer.zoom = (viewer.zoom + zoom_step).min(max_user_zoom);
                                }

                                let zoom_pct =
                                    format!("{:.0}%", fit_scale * viewer.zoom * 100.0);
                                let zreset_btn = egui::Button::new(
                                    RichText::new(zoom_pct)
                                        .size(11.8)
                                        .color(pal.primary_hover)
                                        .strong(),
                                )
                                .fill(pal.bg_input)
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .rounding(Rounding::same(6.0))
                                .min_size(Vec2::new(50.0, 28.0));
                                if ui
                                    .add(zreset_btn)
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(crate::gui::theme::tr(
                                        en,
                                        "Đặt lại vừa khung (hoặc nhấp đúp để xem 1:1)",
                                        "Reset to fit (or double-click for 1:1)",
                                    ))
                                    .clicked()
                                {
                                    viewer.zoom = 1.0;
                                    viewer.pan = Vec2::ZERO;
                                }

                                let zout_btn = egui::Button::new(
                                    RichText::new(lucide::MINUS)
                                        .size(12.5)
                                        .color(pal.text_secondary),
                                )
                                .fill(pal.bg_elevated)
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .rounding(Rounding::same(6.0))
                                .min_size(Vec2::new(28.0, 28.0));
                                if ui
                                    .add(zout_btn)
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(crate::gui::theme::tr(
                                        en,
                                        "Thu nhỏ (-25%)",
                                        "Zoom out (-25%)",
                                    ))
                                    .clicked()
                                {
                                    viewer.zoom = (viewer.zoom - zoom_step).max(0.25);
                                    if viewer.zoom <= 1.0 {
                                        viewer.pan = Vec2::ZERO;
                                    }
                                }
                            });
                        });
                    });
            });

        if let Some(idx) = go_to.filter(|_| !should_close) {
            self.show_gallery_photo(&mut viewer, idx);
        }
        if should_close {
            if let Some(ref hk) = viewer.hd_tex_key {
                self.sticker_textures.remove(hk);
                self.texture_lru.remove(hk);
            }
            if let Some(ref sk) = viewer.sr_tex_key {
                self.sticker_textures.remove(sk);
                self.texture_lru.remove(sk);
            }
            self.image_viewer = None;
        } else {
            self.image_viewer = Some(viewer);
        }
    }

    /// Photos of the open conversation in display order, as gallery entries.
    fn build_photo_gallery(&self) -> Vec<GalleryPhoto> {
        let Some(thread) = self.threads.get(self.selected_thread_index) else {
            return Vec::new();
        };
        let en = self.is_en();
        thread
            .messages
            .iter()
            .filter(|m| m.text.trim() != crate::chat::VANISH_EXPIRED_TEXT)
            .filter(|m| is_zalo_photo_message(m))
            .filter_map(|m| {
                let thumb = photo_primary_url(m)?;
                Some(GalleryPhoto {
                    tex_key: crate::gui::thumb_cache_key(thumb),
                    thumb_url: thumb.to_string(),
                    full_url: photo_open_target(m, thumb),
                    title: m.link_title.clone().unwrap_or_else(|| {
                        crate::gui::theme::tr(en, "Hình ảnh", "Image").to_string()
                    }),
                    sender: if m.is_outgoing {
                        crate::gui::theme::tr(en, "Bạn", "You").to_string()
                    } else {
                        m.sender.clone()
                    },
                    time: m.time.clone(),
                })
            })
            .collect()
    }

    /// Switch the viewer to gallery entry `idx` (reset zoom, load HD, prefetch neighbours).
    fn show_gallery_photo(&mut self, viewer: &mut ImageViewerModal, idx: usize) {
        let Some(photo) = viewer.gallery.get(idx).cloned() else {
            return;
        };
        if let Some(old_hk) = viewer.hd_tex_key.take() {
            self.sticker_textures.remove(&old_hk);
            self.texture_lru.remove(&old_hk);
        }
        if let Some(old_sk) = viewer.sr_tex_key.take() {
            self.sticker_textures.remove(&old_sk);
            self.texture_lru.remove(&old_sk);
        }
        viewer.gallery_index = idx;
        viewer.tex_key = photo.tex_key.clone();
        viewer.full_url = photo.full_url.clone();
        viewer.title = photo.title;
        viewer.sender = photo.sender;
        viewer.time = photo.time;
        viewer.zoom = 1.0;
        viewer.pan = Vec2::ZERO;
        if !photo.thumb_url.is_empty() {
            self.request_sticker_image(photo.tex_key, photo.thumb_url);
        }
        viewer.hd_tex_key = self.request_hd_texture(&photo.full_url);
        self.prefetch_gallery_neighbours(viewer);
    }

    /// Start loading the previous and next photos so stepping feels instant.
    fn prefetch_gallery_neighbours(&mut self, viewer: &ImageViewerModal) {
        let i = viewer.gallery_index;
        for n in [i.checked_sub(1), i.checked_add(1)].into_iter().flatten() {
            if let Some(g) = viewer.gallery.get(n) {
                if !g.thumb_url.is_empty() {
                    self.request_sticker_image(g.tex_key.clone(), g.thumb_url.clone());
                }
            }
        }
    }

    pub(super) fn render_video_player_modal(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        let Some(mut viewer) = self.video_player.clone() else {
            return;
        };

        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.video_player = None;
            return;
        }
        let en = self.is_en();

        let screen_rect = ctx.screen_rect();
        // Start below the 32px custom frameless title bar so window controls stay accessible
        let viewer_top = (screen_rect.top() + 32.0).min(screen_rect.bottom());
        let toolbar_h = 46.0_f32;
        let toolbar_rect = Rect::from_min_max(
            Pos2::new(screen_rect.left(), viewer_top),
            Pos2::new(
                screen_rect.right(),
                (viewer_top + toolbar_h).min(screen_rect.bottom()),
            ),
        );
        let stage_area_rect = Rect::from_min_max(
            Pos2::new(screen_rect.left(), toolbar_rect.bottom()),
            screen_rect.max,
        );
        let mut should_close = false;
        let mut trigger_play = ctx.input(|i| i.key_pressed(Key::Space) || i.key_pressed(Key::Enter));

        if viewer.is_downloading {
            ctx.request_repaint_after(Duration::from_millis(250));
        }

        let active_tex = viewer
            .thumb_key
            .as_ref()
            .and_then(|k| self.sticker_textures.get(k))
            .cloned();

        let max_stage_w = (stage_area_rect.width() - 48.0).max(160.0);
        let max_stage_h = (stage_area_rect.height() - 96.0).max(120.0);

        let (disp_w, disp_h) = if let Some(ref tex) = active_tex {
            let [tw, th] = tex.size();
            let tw_f = (tw.max(1)) as f32;
            let th_f = (th.max(1)) as f32;
            let fit_scale = (max_stage_w / tw_f).min(max_stage_h / th_f).min(2.0);
            (tw_f * fit_scale, th_f * fit_scale)
        } else {
            (480.0_f32.min(max_stage_w), 270.0_f32.min(max_stage_h))
        };

        egui::Area::new(Id::new("video_player_backdrop"))
            .order(egui::Order::Foreground)
            .constrain(false)
            .fixed_pos(stage_area_rect.min)
            .show(ctx, |ui| {
                let (bg_rect, bg_resp) =
                    ui.allocate_exact_size(stage_area_rect.size(), Sense::click());
                let painter = ui.painter().with_clip_rect(bg_rect);
                let bg_col = Color32::from_rgba_unmultiplied(12, 14, 18, 248);
                painter.rect_filled(bg_rect, Rounding::ZERO, bg_col);

                let video_center = Pos2::new(bg_rect.center().x, bg_rect.center().y - 28.0);
                let video_rect = Rect::from_center_size(video_center, Vec2::new(disp_w, disp_h));

                if let Some(ref tex) = active_tex {
                    painter.image(
                        tex.id(),
                        video_rect,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    painter.rect_stroke(
                        video_rect,
                        Rounding::same(8.0),
                        Stroke::new(1.0_f32, pal.border),
                    );

                    let center_btn_r =
                        Rect::from_center_size(video_rect.center(), Vec2::splat(68.0));
                    let is_hovered = bg_resp
                        .hover_pos()
                        .map(|p| video_rect.contains(p))
                        .unwrap_or(false);

                    let btn_col = if is_hovered {
                        pal.primary
                    } else {
                        Color32::from_black_alpha(150)
                    };
                    painter.circle_filled(center_btn_r.center(), 34.0, btn_col);
                    painter.circle_stroke(
                        center_btn_r.center(),
                        34.0,
                        Stroke::new(1.5_f32, Color32::WHITE),
                    );
                    draw_icon_play(
                        &painter,
                        center_btn_r.center() + Vec2::new(3.0, 0.0),
                        28.0,
                        Color32::WHITE,
                    );

                    let hint_pos = center_btn_r.center() + Vec2::new(0.0, 48.0);
                    painter.text(
                        hint_pos,
                        egui::Align2::CENTER_CENTER,
                        if viewer.is_downloading {
                            crate::gui::theme::tr(en, "⏳ Đang tải video…", "⏳ Downloading video…")
                        } else {
                            crate::gui::theme::tr(
                                en,
                                "▶ Bấm để phát video",
                                "▶ Click to play video",
                            )
                        },
                        FontId::proportional(13.0),
                        Color32::WHITE,
                    );

                    if bg_resp.clicked() {
                        let ptr = bg_resp
                            .interact_pointer_pos()
                            .or_else(|| ctx.input(|i| i.pointer.latest_pos()));
                        if let Some(p) = ptr {
                            if video_rect.contains(p) {
                                trigger_play = true;
                            } else {
                                should_close = true;
                            }
                        }
                    }
                } else {
                    painter.rect_filled(video_rect, Rounding::same(8.0), pal.bg_elevated);
                    painter.rect_stroke(
                        video_rect,
                        Rounding::same(8.0),
                        Stroke::new(1.0_f32, pal.border),
                    );
                    painter.text(
                        video_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        if viewer.is_downloading {
                            crate::gui::theme::tr(en, "⏳ Đang tải video…", "⏳ Downloading video…")
                        } else {
                            crate::gui::theme::tr(
                                en,
                                "▶ Bấm để phát video",
                                "▶ Click to play video",
                            )
                        },
                        FontId::proportional(14.0),
                        pal.text_primary,
                    );
                    if bg_resp.clicked() {
                        trigger_play = true;
                    }
                }
            });

        let controls_w = (stage_area_rect.width() - 48.0).clamp(320.0, 520.0);
        let controls_h = 48.0_f32;
        let controls_pos = Pos2::new(
            stage_area_rect.center().x - controls_w * 0.5,
            (stage_area_rect.bottom() - controls_h - 20.0).max(stage_area_rect.top() + 60.0),
        );

        egui::Area::new(Id::new("video_player_controls"))
            .order(egui::Order::Tooltip)
            .fixed_pos(controls_pos)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(Color32::from_rgba_unmultiplied(26, 29, 36, 240))
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .rounding(Rounding::same(24.0))
                    .inner_margin(Margin::symmetric(14.0, 6.0))
                    .show(ui, |ui| {
                        ui.set_min_size(Vec2::new(controls_w - 28.0, controls_h - 12.0));
                        ui.set_max_size(Vec2::new(controls_w - 28.0, controls_h - 12.0));
                        ui.horizontal_centered(|ui| {
                            let play_label = if viewer.is_downloading {
                                crate::gui::theme::tr(
                                    en,
                                    "⏳ Đang tải video…",
                                    "⏳ Downloading video…",
                                )
                            } else {
                                crate::gui::theme::tr(en, "▶  Phát video", "▶  Play video")
                            };
                            let play_btn = egui::Button::new(
                                RichText::new(play_label)
                                    .size(13.0)
                                    .color(pal.primary_fg)
                                    .strong(),
                            )
                            .fill(pal.primary)
                            .stroke(Stroke::new(1.0_f32, pal.primary_hover))
                            .rounding(Rounding::same(16.0))
                            .min_size(Vec2::new(130.0, 32.0));
                            if ui
                                .add(play_btn)
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(crate::gui::theme::tr(
                                    en,
                                    "Phát video đầy đủ âm thanh và hình ảnh (Windows Media Player)",
                                    "Play video with full audio & video (Windows Media Player)",
                                ))
                                .clicked()
                            {
                                trigger_play = true;
                            }

                            ui.add_space(8.0);

                            let status_text = if viewer.is_downloaded {
                                crate::gui::theme::tr(
                                    en,
                                    "✅ Đã tải về bộ nhớ đệm",
                                    "✅ Cached locally",
                                )
                            } else if viewer.is_downloading {
                                crate::gui::theme::tr(
                                    en,
                                    "⏳ Đang kết nối máy chủ…",
                                    "⏳ Connecting…",
                                )
                            } else {
                                crate::gui::theme::tr(
                                    en,
                                    "🎬 Nhấn Phát để tải & xem",
                                    "🎬 Press Play to watch",
                                )
                            };
                            ui.label(
                                RichText::new(status_text)
                                    .size(12.0)
                                    .color(pal.text_muted),
                            );

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;

                                // Close button [Esc]
                                let close_dock_btn = egui::Button::new(
                                    RichText::new(format!(
                                        "{} {}",
                                        lucide::X,
                                        crate::gui::theme::tr(en, "Đóng", "Close")
                                    ))
                                    .size(11.8)
                                    .color(pal.text_secondary),
                                )
                                .fill(pal.bg_elevated)
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .rounding(Rounding::same(14.0))
                                .min_size(Vec2::new(64.0, 28.0));
                                if ui
                                    .add(close_dock_btn)
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(crate::gui::theme::tr(
                                        en,
                                        "Đóng xem video (Esc)",
                                        "Close video viewer (Esc)",
                                    ))
                                    .clicked()
                                {
                                    should_close = true;
                                }

                                let os_btn = egui::Button::new(
                                    RichText::new(format!(
                                        "{} {}",
                                        lucide::EXTERNAL_LINK,
                                        crate::gui::theme::tr(
                                            en,
                                            "Mở trình phát máy",
                                            "Open in player",
                                        )
                                    ))
                                    .size(11.8)
                                    .color(pal.text_primary),
                                )
                                .fill(pal.bg_elevated)
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .rounding(Rounding::same(14.0))
                                .min_size(Vec2::new(130.0, 28.0));
                                if ui
                                    .add(os_btn)
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    trigger_play = true;
                                }
                            });
                        });
                    });
            });

        // Handle Play request (from click, space, enter, dock)
        if trigger_play {
            if let Some(ref cp) = viewer.cached_path {
                if let Err(e) = open_local_media_file(cp) {
                    self.show_toast(format!("⚠️ {e}"));
                } else {
                    self.show_toast(crate::gui::theme::tr(
                        en,
                        "🎬 Đang phát video bằng Windows Media Player…",
                        "🎬 Playing video in Windows Media Player…",
                    ));
                }
            } else if viewer.url.is_empty() {
                self.show_toast(crate::gui::theme::tr(
                    en,
                    "⚠️ Không có đường dẫn video",
                    "⚠️ Missing video URL",
                ));
            } else {
                let hash = crate::crypto::md5_hex(&viewer.url);
                let temp_path = crate::storage_manager::ensure_media_category_dir(
                    &self.user_uin,
                    crate::storage_manager::MediaCategory::Videos,
                )
                .join(format!("zlite_video_{hash}.mp4"));
                viewer.play_on_download = true;
                if !viewer.is_downloading {
                    viewer.is_downloading = true;
                    if let Some(tx) = WORKER_TX.get() {
                        let _ = tx.send(WorkerCmd::DownloadVideoForPlayback {
                            url: viewer.url.clone(),
                            target_path: temp_path,
                        });
                    }
                }
                self.show_toast(crate::gui::theme::tr(
                    en,
                    "⏳ Đang tải video để phát…",
                    "⏳ Downloading video for playback…",
                ));
            }
        }

        let clean_title = if viewer.title.trim().is_empty() || viewer.title == "Video" {
            crate::gui::theme::tr(en, "Xem Video", "Watch Video").to_string()
        } else {
            truncate_chars(&viewer.title, 40).to_string()
        };

        egui::Area::new(Id::new("video_player_top_bar"))
            .order(egui::Order::Tooltip)
            .fixed_pos(toolbar_rect.min)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(pal.bg_sidebar)
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .inner_margin(Margin::symmetric(16.0, 6.0))
                    .show(ui, |ui| {
                        ui.set_min_size(Vec2::new(
                            (toolbar_rect.width() - 32.0).max(200.0),
                            toolbar_h - 12.0,
                        ));
                        ui.set_max_size(Vec2::new(
                            (toolbar_rect.width() - 32.0).max(200.0),
                            toolbar_h - 12.0,
                        ));
                        ui.horizontal_centered(|ui| {
                            let (badge_r, _) =
                                ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                            ui.painter()
                                .rect_filled(badge_r, Rounding::same(6.0), pal.bg_elevated);
                            draw_lucide_icon(
                                ui.painter(),
                                badge_r.center(),
                                lucide::FILM,
                                15.0,
                                pal.primary_hover,
                            );
                            ui.add_space(4.0);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.label(
                                    RichText::new(&clean_title)
                                        .size(13.0)
                                        .color(pal.text_primary)
                                        .strong(),
                                );
                                let sender_disp = if en && viewer.sender == "Bạn" {
                                    "You"
                                } else {
                                    viewer.sender.as_str()
                                };
                                let sub = if viewer.time.is_empty() {
                                    sender_disp.to_string()
                                } else if en {
                                    format!("Sent by {sender_disp} at {}", viewer.time)
                                } else {
                                    format!("Gửi bởi {sender_disp} lúc {}", viewer.time)
                                };
                                ui.label(RichText::new(sub).size(11.0).color(pal.text_muted));
                            });

                            // Right controls: Save to disk + Copy link + Close
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;

                                // Close button [X]
                                let (close_r, close_resp) =
                                    ui.allocate_exact_size(Vec2::new(30.0, 28.0), Sense::click());
                                ui.painter().rect_filled(
                                    close_r,
                                    Rounding::same(6.0),
                                    if close_resp.hovered() {
                                        pal.danger
                                    } else {
                                        pal.bg_elevated
                                    },
                                );
                                ui.painter().rect_stroke(
                                    close_r,
                                    Rounding::same(6.0),
                                    Stroke::new(1.0_f32, pal.border),
                                );
                                draw_lucide_icon(
                                    ui.painter(),
                                    close_r.center(),
                                    lucide::X,
                                    14.5,
                                    if close_resp.hovered() {
                                        Color32::WHITE
                                    } else {
                                        pal.text_secondary
                                    },
                                );
                                let close_lbl = crate::gui::theme::tr(
                                    en,
                                    "Đóng xem video (Esc)",
                                    "Close video viewer (Esc)",
                                );
                                let close_resp = close_resp
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(close_lbl);
                                let (_, close_act) = crate::gui::theme::a11y_button(
                                    ui,
                                    close_resp,
                                    close_lbl,
                                    true,
                                    pal,
                                    Rounding::same(6.0),
                                    false,
                                );
                                if close_act {
                                    should_close = true;
                                }

                                let save_btn = egui::Button::new(
                                    RichText::new(crate::gui::theme::tr(
                                        en,
                                        "📥 Lưu về máy",
                                        "📥 Save video",
                                    ))
                                    .size(11.8)
                                    .color(pal.text_primary),
                                )
                                .fill(pal.bg_elevated)
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .rounding(Rounding::same(6.0))
                                .min_size(Vec2::new(88.0, 28.0));
                                if ui
                                    .add(save_btn)
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(crate::gui::theme::tr(
                                        en,
                                        "Lưu video vào thư mục Downloads",
                                        "Save video to Downloads folder",
                                    ))
                                    .clicked()
                                {
                                    if let Some(cp) =
                                        viewer.cached_path.as_ref().filter(|p| p.is_file())
                                    {
                                        let src_path = cp.clone();
                                        let download_dir =
                                            crate::account_manager::os_downloads_dir();
                                        let resolved = crate::chat::resolve_attachment_file_name(
                                            Some(&viewer.title),
                                            "",
                                            &viewer.url,
                                        );
                                        let ext = crate::chat::attachment_file_extension(&resolved);
                                        let clean_name =
                                            if crate::chat::is_video_file_extension(&ext) {
                                                resolved
                                            } else if resolved == "tap_tin_zalo" {
                                                format!(
                                                    "zlite_video_{}.mp4",
                                                    crate::login::unix_now()
                                                )
                                            } else {
                                                format!("{resolved}.mp4")
                                            };
                                        let tx = self.event_tx.clone();
                                        let repaint_ctx = ctx.clone();
                                        self.show_toast(crate::gui::theme::tr(
                                            en,
                                            "⏳ Đang lưu video vào Downloads…",
                                            "⏳ Saving video to Downloads…",
                                        ));
                                        std::thread::spawn(move || {
                                            let msg = match copy_cached_video_to_downloads(
                                                &src_path,
                                                &download_dir,
                                                &clean_name,
                                            ) {
                                                Ok(dest_path) => {
                                                    messages::invalidate_local_attachment_cache();
                                                    if en {
                                                        format!(
                                                            "Saved video to {}",
                                                            dest_path.display()
                                                        )
                                                    } else {
                                                        format!(
                                                            "Đã lưu video vào {}",
                                                            dest_path.display()
                                                        )
                                                    }
                                                }
                                                Err(_) => crate::gui::theme::tr(
                                                    en,
                                                    "Lỗi khi lưu video vào máy",
                                                    "Failed to save video",
                                                )
                                                .to_string(),
                                            };
                                            let _ = tx.send(GuiEvent::StatusToast(msg));
                                            repaint_ctx.request_repaint();
                                        });
                                    } else {
                                        self.save_media(viewer.url.clone(), viewer.title.clone());
                                    }
                                }

                                if !viewer.url.is_empty() {
                                    let copy_btn = egui::Button::new(
                                        RichText::new(format!(
                                            "{} {}",
                                            lucide::COPY,
                                            crate::gui::theme::tr(en, "Sao chép", "Copy")
                                        ))
                                        .size(11.8)
                                        .color(pal.text_secondary),
                                    )
                                    .fill(pal.bg_elevated)
                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                    .rounding(Rounding::same(6.0))
                                    .min_size(Vec2::new(78.0, 28.0));
                                    if ui
                                        .add(copy_btn)
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        ui.ctx().copy_text(viewer.url.clone());
                                        self.show_toast(crate::gui::theme::tr(
                                            en,
                                            "Đã sao chép liên kết video vào bộ nhớ tạm",
                                            "Copied video link to clipboard",
                                        ));
                                    }
                                }
                            });
                        });
                    });
            });

        if should_close {
            self.video_player = None;
        } else {
            self.video_player = Some(viewer);
        }
    }
}

/// Copy a cached video file into `download_dir` with an atomic unique filename,
/// removing the created destination file if opening or copying fails.
fn copy_cached_video_to_downloads(
    src: &std::path::Path,
    download_dir: &std::path::Path,
    clean_name: &str,
) -> std::io::Result<std::path::PathBuf> {
    let (mut dst_file, _final_name, dest_path) =
        crate::storage_manager::create_unique_file_atomic(download_dir, clean_name)
            .map_err(std::io::Error::other)?;
    let copied = std::fs::File::open(src)
        .and_then(|mut src_file| std::io::copy(&mut src_file, &mut dst_file));
    match copied {
        Ok(_) => Ok(dest_path),
        Err(err) => {
            drop(dst_file);
            let _ = std::fs::remove_file(&dest_path);
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::copy_cached_video_to_downloads;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

    struct TempTestDir(PathBuf);

    impl TempTestDir {
        fn new(label: &str) -> Self {
            let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "ctdozlite_media_viewers_{label}_{}_{seq}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            if let Err(err) = std::fs::create_dir_all(&dir) {
                panic!("failed to create test dir {}: {err}", dir.display());
            }
            Self(dir)
        }
    }

    impl Drop for TempTestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn copy_cached_video_to_downloads_succeeds() {
        let root = TempTestDir::new("ok");
        let src = root.0.join("cached.mp4");
        let dl_dir = root.0.join("downloads");
        let payload = b"\x00\x00\x00\x18ftypmp42sample-video-payload";
        if let Err(err) = std::fs::write(&src, payload) {
            panic!("failed to write source video: {err}");
        }

        let dest = match copy_cached_video_to_downloads(&src, &dl_dir, "clip.mp4") {
            Ok(p) => p,
            Err(err) => panic!("expected video copy to succeed: {err}"),
        };
        assert_eq!(dest, dl_dir.join("clip.mp4"));
        let saved = match std::fs::read(&dest) {
            Ok(bytes) => bytes,
            Err(err) => panic!("failed to read saved video: {err}"),
        };
        assert_eq!(saved, payload);
    }

    #[test]
    fn copy_cached_video_to_downloads_renames_uniquely_on_collision() {
        let root = TempTestDir::new("unique");
        let src_a = root.0.join("a.mp4");
        let src_b = root.0.join("b.mp4");
        let dl_dir = root.0.join("downloads");
        if let Err(err) = std::fs::write(&src_a, b"first-video") {
            panic!("failed to write src_a: {err}");
        }
        if let Err(err) = std::fs::write(&src_b, b"second-video") {
            panic!("failed to write src_b: {err}");
        }

        let first = match copy_cached_video_to_downloads(&src_a, &dl_dir, "clip.mp4") {
            Ok(p) => p,
            Err(err) => panic!("first copy failed: {err}"),
        };
        let second = match copy_cached_video_to_downloads(&src_b, &dl_dir, "clip.mp4") {
            Ok(p) => p,
            Err(err) => panic!("second copy failed: {err}"),
        };

        assert_eq!(first, dl_dir.join("clip.mp4"));
        assert_eq!(second, dl_dir.join("clip (1).mp4"));
        assert_eq!(std::fs::read(&first).ok().as_deref(), Some(&b"first-video"[..]));
        assert_eq!(std::fs::read(&second).ok().as_deref(), Some(&b"second-video"[..]));
    }

    #[test]
    fn copy_cached_video_to_downloads_removes_partial_file_on_missing_or_unreadable_source() {
        let root = TempTestDir::new("cleanup");
        let dl_dir = root.0.join("downloads");
        let missing = root.0.join("does_not_exist.mp4");
        let unreadable_dir = root.0.join("dir_not_file");
        if let Err(err) = std::fs::create_dir_all(&unreadable_dir) {
            panic!("failed to create dir source: {err}");
        }

        assert!(copy_cached_video_to_downloads(&missing, &dl_dir, "clip.mp4").is_err());
        assert!(copy_cached_video_to_downloads(&unreadable_dir, &dl_dir, "clip.mp4").is_err());

        let remaining: Vec<PathBuf> = match std::fs::read_dir(&dl_dir) {
            Ok(entries) => entries.filter_map(|e| e.ok().map(|entry| entry.path())).collect(),
            Err(err) => panic!("failed to list downloads dir: {err}"),
        };
        assert!(
            remaining.is_empty(),
            "expected no leftover partial files, found: {remaining:?}"
        );
    }
}

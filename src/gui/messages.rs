use super::*;

static UI_ENGLISH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Set whether user-facing labels in `messages` render in English (`true`) or Vietnamese (`false`).
pub(super) fn set_ui_english(en: bool) {
    UI_ENGLISH.store(en, std::sync::atomic::Ordering::Relaxed);
}

fn ui_en() -> bool {
    UI_ENGLISH.load(std::sync::atomic::Ordering::Relaxed)
}

fn mt<'a>(vi: &'a str, en_text: &'a str) -> &'a str {
    crate::gui::theme::tr(ui_en(), vi, en_text)
}

fn recalled_display_label(en: bool) -> String {
    format!(
        "{} {}",
        lucide::BAN,
        crate::gui::theme::tr(en, "Tin nhắn đã được thu hồi", "Message recalled")
    )
}

fn vanished_display_label(en: bool) -> String {
    format!(
        "{} {}",
        lucide::BAN,
        crate::gui::theme::tr(en, crate::chat::VANISH_EXPIRED_TEXT, "[Message disappeared]")
    )
}

fn localize_placeholder_display(text: &str, en: bool) -> std::borrow::Cow<'_, str> {
    if !en {
        return std::borrow::Cow::Borrowed(text);
    }
    let trimmed = text.trim();
    match trimmed {
        "[Tin nhắn đã thu hồi]" => return std::borrow::Cow::Borrowed("[Message recalled]"),
        "[Tin nhắn đã bị xóa]" => return std::borrow::Cow::Borrowed("[Message deleted]"),
        "[Tin nhắn đã tự xóa]" => return std::borrow::Cow::Borrowed("[Message expired]"),
        "[Tin nhắn đã biến mất]" => return std::borrow::Cow::Borrowed("[Message disappeared]"),
        "Bạn đã thu hồi tin nhắn" => return std::borrow::Cow::Borrowed("You recalled a message"),
        "[Thiệp]" => return std::borrow::Cow::Borrowed("[Card]"),
        _ => {}
    }
    const PREFIX_MAP: &[(&str, &str)] = &[
        ("[Hình ảnh]", "[Photo]"),
        ("[Ảnh]", "[Photo]"),
        ("[Tập tin]", "[File]"),
        ("[Nhãn dán]", "[Sticker]"),
        ("[Tin nhắn thoại]", "[Voice message]"),
        ("[Âm thanh]", "[Audio]"),
        ("[Vị trí]", "[Location]"),
        ("[Danh thiếp]", "[Contact]"),
        ("[Bình chọn]", "[Poll]"),
        ("[Khảo sát]", "[Poll]"),
        ("[Chia sẻ]", "[Shared]"),
        ("[Liên kết]", "[Link]"),
        ("[Mã hóa đầu cuối]", "[End-to-end encrypted]"),
    ];
    for &(vi_tag, en_tag) in PREFIX_MAP {
        if trimmed == vi_tag {
            return std::borrow::Cow::Borrowed(en_tag);
        }
        if let Some(rest) = trimmed.strip_prefix(vi_tag) {
            if rest.starts_with(char::is_whitespace) {
                return std::borrow::Cow::Owned(format!("{en_tag}{rest}"));
            }
        }
    }
    std::borrow::Cow::Borrowed(text)
}

fn reaction_tooltip<'a>(key: &str, vi_fallback: &'a str, en: bool) -> &'a str {
    if !en {
        return vi_fallback;
    }
    match key {
        "like" => "Like",
        "heart" => "Love",
        "smile" => "Haha",
        "surprised" => "Wow",
        "cry" => "Sad",
        "rage" => "Angry",
        _ => vi_fallback,
    }
}

fn format_delivery_status_label(
    time: &str,
    delivery: crate::message_model::DeliveryState,
    is_latest_outgoing: bool,
    edited: bool,
    en: bool,
) -> String {
    let base = match delivery {
        crate::message_model::DeliveryState::Pending => format!(
            "{time} · {}",
            crate::gui::theme::tr(en, "Đang gửi…", "Sending…")
        ),
        crate::message_model::DeliveryState::Failed => format!(
            "{time} · {}",
            crate::gui::theme::tr(en, "Lỗi gửi", "Failed to send")
        ),
        crate::message_model::DeliveryState::Read if is_latest_outgoing => format!(
            "{time} · {}",
            crate::gui::theme::tr(en, "Đã xem", "Seen")
        ),
        _ if is_latest_outgoing => format!(
            "{time} · {}",
            crate::gui::theme::tr(en, "Đã nhận", "Delivered")
        ),
        _ => time.to_string(),
    };
    if edited {
        format!(
            "{base} · {}",
            crate::gui::theme::tr(en, "(đã sửa)", "(edited)")
        )
    } else {
        base
    }
}

// Chat Bubble & Sticker Widget Rendering

pub(super) fn strip_recall_prefix(s: &str) -> &str {
    let trimmed = s.trim();
    trimmed
        .strip_prefix("[Đã thu hồi]")
        .map(str::trim)
        .unwrap_or(trimmed)
}

pub(super) fn is_sticker_message(msg: &ChatMessage) -> Option<(u64, u64)> {
    if let Some(sid) = msg.sticker_id {
        if sid > 0 {
            return Some((sid, msg.sticker_cate_id.unwrap_or(0)));
        }
    }
    let check_ami = |s: &str| -> Option<(u64, u64)> {
        let pos = s.find("ami_fat_cat_")?;
        let num_str = s.get(pos + 12..pos + 14)?;
        let idx = num_str.parse::<u64>().ok()?;
        if (1..=15).contains(&idx) {
            Some((999000 + idx, AMI_FAT_CAT_CATE_ID))
        } else {
            None
        }
    };
    if let Some(hit) = check_ami(&msg.text)
        .or_else(|| msg.link_desc.as_deref().and_then(check_ami))
        .or_else(|| msg.link_title.as_deref().and_then(check_ami))
        .or_else(|| msg.link_url.as_deref().and_then(check_ami))
        .or_else(|| msg.link_thumb.as_deref().and_then(check_ami))
    {
        return Some(hit);
    }
    if strip_recall_prefix(&msg.text) == "[Nhãn dán]" {
        return Some((18009, 10130));
    }
    None
}

pub(super) fn render_sticker_widget(
    ui: &mut egui::Ui,
    msg: &ChatMessage,
    sticker_textures: &HashMap<String, TextureHandle>,
    loading_stickers: &mut HashSet<String>,
    failed_stickers: &HashMap<String, (u8, std::time::Instant)>,
) -> bool {
    let Some((sid, cid)) = is_sticker_message(msg) else {
        return false;
    };

    let key = format!("stk_{cid}_{sid}");
    let url = if cid == 0 && (1..=30).contains(&sid) {
        format!("https://stc-chat.zdn.vn/images/stickers/default/thumb/{sid}.png")
    } else {
        format!("https://api.zaloapp.com/api/emoticon/sticker/webpc?eid={sid}&size=130")
    };

    crate::gui::queue_sticker_fetch(sticker_textures, loading_stickers, failed_stickers, key.clone(), url);

    if let Some(tex) = sticker_textures.get(&key) {
        crate::gui::mark_texture_used(&key);
        ui.image((tex.id(), Vec2::new(116.0, 116.0)));
        true
    } else if !failed_stickers.contains_key(&key) {
        ui.allocate_exact_size(Vec2::new(116.0, 116.0), Sense::hover());
        true
    } else {
        false
    }
}

#[derive(Debug, Clone)]
pub(super) struct CallCardView {
    pub(super) title: String,
    pub(super) status_badge: String,
    pub(super) reason: Option<String>,
    pub(super) is_video: bool,
    pub(super) is_missed_or_failed: bool,
}

/// Detect whether `msg` is a voice/video call log entry and parse its structured metadata.
pub(super) fn extract_call_card_view(msg: &ChatMessage) -> Option<CallCardView> {
    extract_call_card_view_lang(msg, ui_en())
}

fn translate_call_reason_en(reason: &str) -> String {
    if reason.contains("gián đoạn") || reason.contains("từ chối") {
        "Declined or connection interrupted".to_string()
    } else if reason.contains("đang bận") {
        "Recipient busy or declined".to_string()
    } else if reason.contains("không nghe máy") {
        "Recipient didn't answer".to_string()
    } else if reason.contains("bỏ lỡ") {
        "You missed this call".to_string()
    } else if reason.contains("đã hủy") {
        "Cancelled".to_string()
    } else {
        reason.to_string()
    }
}

fn extract_call_card_view_lang(msg: &ChatMessage, en: bool) -> Option<CallCardView> {
    let raw = strip_recall_prefix(msg.text.trim());
    let is_call_id = msg.id.starts_with("call_");
    let colon_secs = crate::history_sync::parse_colon_duration_secs(raw);
    let is_legacy_call_bubble = msg.link_title.as_deref() == Some("sendBubbleMessage")
        || (msg
            .link_desc
            .as_deref()
            .is_some_and(|d| matches!(d.trim(), "Cuộc gọi" | "Cuộc gọi thoại" | "Cuộc gọi video"))
            && (raw.is_empty() || colon_secs.is_some()));
    let is_call_text = raw == "Cuộc gọi"
        || raw == "Cuộc gọi thoại"
        || raw == "Cuộc gọi video"
        || raw == "Bạn đã hủy"
        || raw == "Bạn bị nhỡ"
        || raw.starts_with("📞")
        || raw.starts_with("📹")
        || raw.starts_with("Cuộc gọi đi")
        || raw.starts_with("Cuộc gọi đến")
        || raw.starts_with("Cuộc gọi thoại")
        || raw.starts_with("Cuộc gọi video");
    if !is_call_id && !is_call_text && !is_legacy_call_bubble {
        return None;
    }

    let lower = raw.to_lowercase();
    let desc_lower = msg
        .link_desc
        .as_deref()
        .unwrap_or_default()
        .to_lowercase();
    let is_video = lower.contains("video") || desc_lower.contains("video") || raw.starts_with("📹");
    let is_incoming = lower.contains("gọi đến")
        || lower.contains("gọi thoại đến")
        || lower.contains("gọi video đến")
        || raw == "Bạn bị nhỡ"
        || (!lower.contains("gọi đi")
            && !lower.contains("gọi thoại đi")
            && !lower.contains("gọi video đi")
            && raw != "Bạn đã hủy"
            && !msg.is_outgoing);

    // Parse optional duration `(Ns)` or Sync V2 bare `mm:ss` / `hh:mm:ss`
    let secs_opt: Option<u64> = raw
        .find('(')
        .and_then(|open| {
            let rest = &raw[open + 1..];
            let close = rest.find("s)")?;
            rest[..close].trim().parse::<u64>().ok()
        })
        .or(colon_secs);

    // Parse optional failure/rejection reason after `—` or `-`
    let raw_reason = raw
        .split_once(" — ")
        .or_else(|| raw.split_once(" - "))
        .map(|(_, r)| r.trim().to_string())
        .filter(|r| !r.is_empty());

    let is_missed_or_failed = match secs_opt {
        Some(0) => true,
        Some(_) => raw_reason.is_some(),
        None => {
            raw_reason.is_some()
                || raw.is_empty()
                || raw == "Bạn đã hủy"
                || raw == "Bạn bị nhỡ"
                || (!msg.is_outgoing && raw == "Cuộc gọi")
        }
    };

    let call_kind_label = if is_video {
        crate::gui::theme::tr(en, "Cuộc gọi video", "Video call")
    } else {
        crate::gui::theme::tr(en, "Cuộc gọi thoại", "Voice call")
    };
    let is_cancelled_by_caller = !is_incoming
        && is_missed_or_failed
        && (raw == "Bạn đã hủy"
            || raw.is_empty()
            || raw_reason.as_deref() == Some("Bạn đã hủy"));
    let is_missed_incoming = is_incoming
        && is_missed_or_failed
        && (raw == "Bạn bị nhỡ"
            || raw.is_empty()
            || matches!(
                raw_reason.as_deref(),
                None | Some("Bạn bị nhỡ") | Some("Bạn đã bỏ lỡ cuộc gọi này")
            ));

    let title = if is_cancelled_by_caller {
        crate::gui::theme::tr(en, "Bạn đã hủy", "You cancelled").to_string()
    } else if is_missed_incoming {
        crate::gui::theme::tr(en, "Bạn bị nhỡ", "Missed call").to_string()
    } else if is_video {
        if is_incoming {
            if is_missed_or_failed {
                crate::gui::theme::tr(en, "Cuộc gọi video nhỡ", "Missed video call").to_string()
            } else {
                crate::gui::theme::tr(en, "Cuộc gọi video đến", "Incoming video call").to_string()
            }
        } else {
            crate::gui::theme::tr(en, "Cuộc gọi video đi", "Outgoing video call").to_string()
        }
    } else if is_incoming {
        if is_missed_or_failed {
            crate::gui::theme::tr(en, "Cuộc gọi thoại nhỡ", "Missed voice call").to_string()
        } else {
            crate::gui::theme::tr(en, "Cuộc gọi thoại đến", "Incoming voice call").to_string()
        }
    } else {
        crate::gui::theme::tr(en, "Cuộc gọi thoại đi", "Outgoing voice call").to_string()
    };

    let arrow = if is_incoming { "↙" } else { "↗" };
    let status_badge = if is_cancelled_by_caller || is_missed_incoming {
        format!("{arrow} {call_kind_label}")
    } else {
        match (is_missed_or_failed, secs_opt) {
            (true, _) => {
                let reason_txt = raw_reason
                    .as_deref()
                    .filter(|r| !r.is_empty())
                    .map(|r| {
                        if en {
                            translate_call_reason_en(r)
                        } else {
                            r.to_string()
                        }
                    })
                    .unwrap_or_else(|| {
                        if is_incoming {
                            crate::gui::theme::tr(
                                en,
                                "Bạn đã bỏ lỡ cuộc gọi này",
                                "You missed this call",
                            )
                            .to_string()
                        } else {
                            crate::gui::theme::tr(
                                en,
                                "Người nhận không nghe máy",
                                "Recipient didn't answer",
                            )
                            .to_string()
                        }
                    });
                format!("{arrow} {reason_txt}")
            }
            (false, Some(s)) if s >= 3600 => {
                if en {
                    format!("{arrow} {}h {}m {}s", s / 3600, (s % 3600) / 60, s % 60)
                } else {
                    format!(
                        "{arrow} {} giờ {} phút {} giây",
                        s / 3600,
                        (s % 3600) / 60,
                        s % 60
                    )
                }
            }
            (false, Some(s)) => {
                if en {
                    format!("{arrow} {}m {}s", s / 60, s % 60)
                } else {
                    format!("{arrow} {} phút {} giây", s / 60, s % 60)
                }
            }
            (false, None) => {
                format!("{arrow} {}", crate::gui::theme::tr(en, "Đã kết thúc", "Ended"))
            }
        }
    };

    // When the call is missed/failed the badge already carries the reason, so only surface a
    // separate reason line for calls that otherwise look successful.
    let reason = if is_missed_or_failed {
        None
    } else {
        raw_reason.map(|r| {
            if r.contains("gián đoạn") || r.contains("từ chối") {
                crate::gui::theme::tr(
                    en,
                    "Người nhận từ chối hoặc kết nối gián đoạn",
                    "Declined or connection interrupted",
                )
                .to_string()
            } else if r.contains("đang bận") {
                crate::gui::theme::tr(
                    en,
                    "Người nhận đang bận hoặc từ chối",
                    "Recipient busy or declined",
                )
                .to_string()
            } else {
                r
            }
        })
    };

    Some(CallCardView {
        title,
        status_badge,
        reason,
        is_video,
        is_missed_or_failed,
    })
}

pub(super) fn render_call_card_widget(
    ui: &mut egui::Ui,
    card: &CallCardView,
    pal: &ThemePalette,
    card_width: f32,
) -> Option<BubbleAction> {
    let mut action = None;
    let accent = if card.is_missed_or_failed {
        Color32::from_rgb(239, 68, 68)
    } else {
        Color32::from_rgb(34, 197, 94)
    };

    ui.set_width(card_width);
    let text_col_w = (card_width - 52.0).max(110.0);
    ui.vertical(|ui| {
        ui.set_width(card_width);
        ui.horizontal(|ui| {
            let (icon_rect, _) = ui.allocate_exact_size(Vec2::new(40.0, 40.0), Sense::hover());
            ui.painter().circle_filled(
                icon_rect.center(),
                20.0,
                accent.linear_multiply(if pal.is_dark { 0.18 } else { 0.14 }),
            );
            ui.painter().circle_stroke(
                icon_rect.center(),
                20.0,
                Stroke::new(1.2_f32, accent.linear_multiply(0.55)),
            );
            if card.is_video {
                draw_icon_video(ui.painter(), icon_rect.center(), 18.0, accent);
            } else {
                draw_icon_phone(ui.painter(), icon_rect.center(), 18.0, accent);
            }

            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.set_width(text_col_w);
                ui.add(
                    egui::Label::new(
                        RichText::new(&card.title)
                            .size(13.8)
                            .color(pal.text_primary)
                            .strong(),
                    )
                    .wrap(),
                );
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(&card.status_badge)
                            .size(11.8)
                            .color(accent)
                            .strong(),
                    )
                    .wrap(),
                );
                if let Some(reason) = &card.reason {
                    ui.add_space(3.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(reason).size(11.2).color(pal.text_secondary),
                        )
                        .wrap(),
                    );
                }
            });
        });
        ui.add_space(8.0);
        let (sep_rect, _) = ui.allocate_exact_size(Vec2::new(card_width, 1.0), Sense::hover());
        ui.painter().line_segment(
            [sep_rect.left_center(), sep_rect.right_center()],
            Stroke::new(1.0_f32, pal.border),
        );
        ui.add_space(6.0);

        let btn_label = if card.is_video {
            format!("{}  {}", lucide::VIDEO, mt("Gọi video lại", "Video call again"))
        } else {
            format!("{}  {}", lucide::PHONE, mt("Gọi lại", "Call again"))
        };
        let call_btn = egui::Button::new(
            RichText::new(btn_label)
                .size(12.5)
                .color(Color32::WHITE)
                .strong(),
        )
        .fill(pal.primary)
        .stroke(Stroke::new(1.0_f32, pal.primary_hover))
        .rounding(Rounding::same(7.0))
        .min_size(Vec2::new(card_width, 30.0));

        if ui
            .add(call_btn)
            .on_hover_cursor(CursorIcon::PointingHand)
            .clicked()
        {
            action = Some(BubbleAction::CallAgain {
                is_video: card.is_video,
            });
        }
    });
    action
}

/// Validate and normalize an external HTTP(S) URL before passing it to an OS launcher.
///
/// # Errors
/// Returns an error when the input is empty, contains control characters, looks like a local
/// or UNC filesystem path, uses a non-HTTP(S) scheme, or has a malformed authority.
pub fn normalize_external_http_url(url: &str) -> Result<String, String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err(mt("Liên kết trống", "Empty link").into());
    }
    if trimmed.chars().any(char::is_control)
        || trimmed.starts_with(r"\\")
        || trimmed.starts_with('\\')
        || trimmed.starts_with('/')
        || (trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':')
    {
        return Err(format!(
            "{}: {trimmed}",
            mt("Không mở được liên kết không an toàn", "Cannot open unsafe link")
        ));
    }

    let http_rest = if trimmed
        .as_bytes()
        .get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"https://"))
    {
        Some(("https://", &trimmed[8..]))
    } else if trimmed
        .as_bytes()
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"http://"))
    {
        Some(("http://", &trimmed[7..]))
    } else {
        None
    };

    if let Some((scheme, rest)) = http_rest {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if authority.is_empty()
            || authority.starts_with('/')
            || authority.starts_with('\\')
            || authority.contains('\\')
            || authority.contains(char::is_whitespace)
        {
            return Err(format!(
                "{}: {trimmed}",
                mt("Không mở được liên kết không an toàn", "Cannot open unsafe link")
            ));
        }
        return Ok(format!("{scheme}{rest}"));
    }

    if !trimmed.contains("://") && trimmed.contains('.') && !trimmed.contains(char::is_whitespace) {
        let authority = trimmed.split(['/', '?', '#']).next().unwrap_or("");
        let host_valid = if let Some((host, port)) = authority.split_once(':') {
            host.contains('.')
                && !host.starts_with('.')
                && !host.ends_with('.')
                && !host.contains('\\')
                && !host.contains('@')
                && !port.is_empty()
                && port.bytes().all(|b| b.is_ascii_digit())
                && port.parse::<u16>().is_ok()
        } else {
            authority.contains('.')
                && !authority.starts_with('.')
                && !authority.ends_with('.')
                && !authority.contains('\\')
                && !authority.contains('@')
        };
        if host_valid {
            return Ok(format!("https://{trimmed}"));
        }
    }

    Err(format!(
        "{}: {trimmed}",
        mt("Không mở được liên kết không an toàn", "Cannot open unsafe link")
    ))
}

/// Validate that `path` refers to an existing regular local media file rather than a UNC
/// network path or executable/script payload.
///
/// # Errors
/// Returns an error if the path is empty, UNC/network-prefixed, contains NUL bytes, does not
/// point to an existing regular file, lacks an extension, or uses a blocked executable/script
/// extension.
pub fn validate_local_media_file(path: &std::path::Path) -> Result<(), String> {
    let raw = path.to_string_lossy();
    let lower_raw = raw.to_ascii_lowercase();
    if raw.trim().is_empty()
        || raw.starts_with(r"\\")
        || raw.starts_with("//")
        || lower_raw.starts_with(r"\\?\unc\")
        || raw.contains('\0')
    {
        return Err(mt(
            "Đường dẫn tệp media cục bộ không hợp lệ",
            "Invalid local media file path",
        )
        .into());
    }
    if !path.is_file() {
        return Err(mt("Không tìm thấy tệp media cục bộ", "Local media file not found").into());
    }
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return Err(mt(
            "Tệp media không có phần mở rộng hợp lệ",
            "Media file has no valid extension",
        )
        .into());
    };
    let ext_lower = ext.to_ascii_lowercase();
    if ext_lower.is_empty()
        || matches!(
            ext_lower.as_str(),
            "exe"
                | "bat"
                | "cmd"
                | "ps1"
                | "vbs"
                | "vbe"
                | "js"
                | "jse"
                | "wsf"
                | "wsh"
                | "hta"
                | "scr"
                | "msi"
                | "msp"
                | "com"
                | "pif"
                | "lnk"
                | "url"
                | "scf"
                | "jar"
                | "cpl"
                | "reg"
                | "dll"
                | "inf"
                | "chm"
        )
    {
        return Err(mt(
            "Không mở tệp có phần mở rộng không an toàn",
            "Cannot open file with unsafe extension",
        )
        .into());
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn shell_execute_open_utf16(mut wide_target: Vec<u16>, err_msg: &str) -> Result<(), String> {
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut std::ffi::c_void,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: i32,
        ) -> isize;
    }
    let op: Vec<u16> = "open\0".encode_utf16().collect();
    wide_target.push(0);
    /* SAFETY: `op` and `wide_target` are NUL-terminated UTF-16 buffers kept alive across the
     * synchronous `ShellExecuteW` call; `ShellExecuteW` does not retain the pointers after return. */
    let rc = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            wide_target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            5,
        )
    };
    if rc > 32 {
        Ok(())
    } else {
        Err(err_msg.to_string())
    }
}

/// Open a validated local media file with the system's default player instead of the URL opener.
///
/// # Errors
/// Returns an error if validation fails or the OS handler refuses/fails to launch the file.
pub(crate) fn open_local_media_file(path: &std::path::Path) -> Result<(), String> {
    validate_local_media_file(path)?;
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        shell_execute_open_utf16(
            path.as_os_str().encode_wide().collect(),
            mt("Không mở được tệp media cục bộ", "Failed to open local media file"),
        )
    }
    #[cfg(target_os = "macos")]
    {
        match std::process::Command::new("open").arg(path).spawn() {
            Ok(_) => Ok(()),
            Err(e) => Err(format!(
                "{} ({e})",
                mt("Không mở được tệp media cục bộ", "Failed to open local media file")
            )),
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        match std::process::Command::new("xdg-open").arg(path).spawn() {
            Ok(_) => Ok(()),
            Err(e) => Err(format!(
                "{} ({e})",
                mt("Không mở được tệp media cục bộ", "Failed to open local media file")
            )),
        }
    }
}

/// Open an external HTTP(S) URL in the user's default system browser. Trả `Err` thân thiện để
/// caller toast cho user thay vì fail im lặng (#107).
pub(super) fn open_external_url(url: &str) -> Result<(), String> {
    open_external_url_with_monitor(url, true)
}

/// Open a normalized HTTP(S) URL; when `monitor_exit` is true on Linux, log non-zero `xdg-open`
/// exits without falling back to a shell interpreter (`ShellExecuteW` <= 32 returns `Err` directly).
pub(super) fn open_external_url_with_monitor(
    url: &str,
    #[cfg_attr(not(target_os = "linux"), allow(unused_variables))] monitor_exit: bool,
) -> Result<(), String> {
    let normalized = normalize_external_http_url(url)?;
    let target = normalized.as_str();
    #[cfg(target_os = "windows")]
    {
        shell_execute_open_utf16(
            target.encode_utf16().collect(),
            mt(
                "Không mở được liên kết (hệ thống chặn mở URL)",
                "Failed to open link (blocked by system)",
            ),
        )
    }
    #[cfg(target_os = "macos")]
    {
        match std::process::Command::new("open").arg(target).spawn() {
            Ok(_) => Ok(()),
            Err(e) => Err(format!(
                "{} ({e})",
                mt("Không mở được liên kết", "Failed to open link")
            )),
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        match std::process::Command::new("xdg-open").arg(target).spawn() {
            Ok(mut child) => {
                if monitor_exit {
                    std::thread::spawn(move || {
                        if let Ok(status) = child.wait() {
                            if !status.success() {
                                eprintln!("xdg-open exit {status}");
                            }
                        }
                    });
                }
                Ok(())
            }
            Err(e) => Err(format!(
                "{} ({e})",
                mt("Không mở được liên kết", "Failed to open link")
            )),
        }
    }
}

#[cfg(any(target_os = "windows", test))]
const WINDOWS_FOLDER_PICKER_TITLE_ENV: &str = "CTDOZLITE_PICKER_TITLE";

/// Literal PowerShell script reading the dialog title from the environment rather than interpolating it.
#[cfg(any(target_os = "windows", test))]
const WINDOWS_FOLDER_PICKER_PS_SCRIPT: &str =
    "Add-Type -AssemblyName System.Windows.Forms; \
     $d = New-Object System.Windows.Forms.FolderBrowserDialog; \
     $d.Description = $env:CTDOZLITE_PICKER_TITLE; \
     $d.ShowNewFolderButton = $true; \
     if ($d.ShowDialog() -eq 'OK') { $d.SelectedPath }";

/// Native OS folder-picker dialog. Dùng cho chọn thư mục (download dir, data
/// dir, migrate cả thư mục) — khác `attachments::pick_single_file` chỉ chọn được file
/// (#106: nút Open xám vì OFN_FILEMUSTEXIST / `choose file` không cho chọn folder).
pub(super) fn pick_native_folder_dialog(title: &str) -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        if let Ok(out) = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                WINDOWS_FOLDER_PICKER_PS_SCRIPT,
            ])
            .env(WINDOWS_FOLDER_PICKER_TITLE_ENV, title)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(std::process::Stdio::null())
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return Some(std::path::PathBuf::from(s));
                }
            }
        }
        None
    }
    #[cfg(target_os = "macos")]
    {
        let prompt = format!(
            "POSIX path of (choose folder with prompt \"{}\")",
            crate::os_notify::escape_osascript(title)
        );
        if let Ok(out) = std::process::Command::new("osascript")
            .args(["-e", &prompt])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return Some(std::path::PathBuf::from(s));
                }
            }
        }
        None
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Ok(out) = std::process::Command::new("zenity")
            .args(["--file-selection", "--directory", "--title", title])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return Some(std::path::PathBuf::from(s));
                }
            }
        }
        if let Ok(out) = std::process::Command::new("kdialog")
            .args(["--getexistingdirectory", "."])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return Some(std::path::PathBuf::from(s));
                }
            }
        }
        None
    }
}

/// Kết quả folder picker: phân biệt user cancel với launch fail (#3609).
pub(super) enum FolderPick {
    Picked(std::path::PathBuf),
    Cancelled,
    LaunchFailed(String),
}

pub(super) fn pick_native_folder_dialog_result(title: &str) -> FolderPick {
    match pick_native_folder_dialog(title) {
        Some(p) => FolderPick::Picked(p),
        None => {
            // Thiếu helper → launch fail có hướng dẫn; user bấm Cancel vẫn là Cancel.
            #[cfg(target_os = "windows")]
            let missing = {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                std::process::Command::new("powershell")
                    .args([
                        "-NoProfile",
                        "-NonInteractive",
                        "-WindowStyle",
                        "Hidden",
                        "-Command",
                        "exit 0",
                    ])
                    .creation_flags(CREATE_NO_WINDOW)
                    .stdin(std::process::Stdio::null())
                    .output()
                    .is_err()
            };
            #[cfg(target_os = "macos")]
            let missing = std::process::Command::new("osascript")
                .args(["-e", "return 1"])
                .output()
                .is_err();
            #[cfg(not(any(target_os = "windows", target_os = "macos")))]
            let missing = std::process::Command::new("zenity")
                .arg("--version")
                .output()
                .is_err()
                && std::process::Command::new("kdialog")
                    .arg("--version")
                    .output()
                    .is_err();
            #[cfg(not(any(target_os = "windows", target_os = "macos")))]
            let hint = mt(
                "Không mở được hộp chọn thư mục (thiếu zenity/kdialog) — hãy cài một trong hai rồi thử lại",
                "Could not open folder picker (missing zenity/kdialog) — install one and try again",
            );
            #[cfg(target_os = "macos")]
            let hint = mt(
                "Không mở được hộp chọn thư mục (osascript lỗi)",
                "Could not open folder picker (osascript failed)",
            );
            #[cfg(target_os = "windows")]
            let hint = mt(
                "Không mở được hộp chọn thư mục (thiếu PowerShell)",
                "Could not open folder picker (missing PowerShell)",
            );
            if missing {
                return FolderPick::LaunchFailed(hint.into());
            }
            FolderPick::Cancelled
        }
    }
}
/// Deduplication window (seconds) so a single physical `Ctrl+V` / `Shift+Insert` press cannot
/// fire twice across adjacent frames when Windows `GetAsyncKeyState` polling and `egui` keyboard
/// / `Event::Paste` events arrive one frame apart (#220).
const CLIPBOARD_PASTE_DEDUP_SECS: f64 = 0.25;

/// Stateful gate unifying `egui` paste events and Windows `GetAsyncKeyState` edge polling without
/// triggering duplicate pastes for one keypress.
#[derive(Default)]
pub(crate) struct ClipboardPasteGate {
    was_win32_down: bool,
    last_trigger_secs: Option<f64>,
}

impl ClipboardPasteGate {
    /// Evaluate one frame's paste inputs using `egui`'s monotonic `now_secs` clock.
    pub(crate) fn poll(
        &mut self,
        focused: bool,
        now_secs: f64,
        egui_paste: bool,
        win32_down: Option<bool>,
    ) -> bool {
        let edge_triggered = if !focused {
            self.was_win32_down = false;
            false
        } else if let Some(down) = win32_down {
            let prev = self.was_win32_down;
            self.was_win32_down = down;
            down && !prev
        } else {
            false
        };

        if !(egui_paste || edge_triggered) {
            return false;
        }
        if self.last_trigger_secs.is_some_and(|prev| {
            now_secs >= prev && (now_secs - prev) < CLIPBOARD_PASTE_DEDUP_SECS
        }) {
            return false;
        }
        self.last_trigger_secs = Some(now_secs);
        true
    }
}

/// Check whether `egui`'s current frame input contains a non-repeat paste shortcut or `Event::Paste`.
pub(crate) fn egui_paste_event_triggered(i: &egui::InputState) -> bool {
    i.events.iter().any(|e| match e {
        egui::Event::Key {
            key: Key::V,
            pressed: true,
            repeat: false,
            modifiers,
            ..
        } => modifiers.ctrl,
        egui::Event::Key {
            key: Key::Insert,
            pressed: true,
            repeat: false,
            modifiers,
            ..
        } => modifiers.shift,
        egui::Event::Paste(_) => true,
        _ => false,
    })
}

/// Detect `Ctrl+V` or `Shift+Insert` reliably on Windows even when `egui-winit` swallows `Key::V`
/// because the system clipboard contains an image instead of UTF-8 text, while deduplicating
/// cross-frame `GetAsyncKeyState` + `egui` paste triggers (#220).
pub(super) fn is_clipboard_paste_triggered(ctx: &egui::Context) -> bool {
    let (focused, now_secs, egui_paste) =
        ctx.input(|i| (i.focused, i.time, egui_paste_event_triggered(i)));

    static PASTE_GATE: std::sync::Mutex<ClipboardPasteGate> =
        std::sync::Mutex::new(ClipboardPasteGate {
            was_win32_down: false,
            last_trigger_secs: None,
        });

    #[cfg(target_os = "windows")]
    let win32_down = if !focused {
        None
    } else {
        #[link(name = "user32")]
        extern "system" {
            fn GetAsyncKeyState(v_key: i32) -> i16;
        }
        let (down, modifier_held) = unsafe {
            let ctrl = (GetAsyncKeyState(0x11) as u16 & 0x8000) != 0;
            let v_key = (GetAsyncKeyState(0x56) as u16 & 0x8000) != 0;
            let shift = (GetAsyncKeyState(0x10) as u16 & 0x8000) != 0;
            let ins = (GetAsyncKeyState(0x2D) as u16 & 0x8000) != 0;
            ((ctrl && v_key) || (shift && ins), ctrl || shift)
        };
        if modifier_held {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        Some(down)
    };

    #[cfg(not(target_os = "windows"))]
    let win32_down: Option<bool> = None;

    match PASTE_GATE.lock() {
        Ok(mut gate) => gate.poll(focused, now_secs, egui_paste, win32_down),
        Err(_) => egui_paste,
    }
}

pub(super) fn finalize_clipboard_rgba_image(
    rgba: image::RgbaImage,
) -> Option<(std::path::PathBuf, u32, u32, egui::ColorImage)> {
    static CLIPBOARD_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let seq = CLIPBOARD_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = crate::account_manager::ensure_media_cache_dir()
        .join(format!("clipboard_{now_ms}_{seq}.png"));
    rgba.save(&path).ok()?;

    let thumb = if width > 240 || height > 240 {
        image::imageops::thumbnail(&rgba, 240, 240)
    } else {
        rgba
    };
    let (tw, th) = thumb.dimensions();
    let col_img =
        egui::ColorImage::from_rgba_unmultiplied([tw as usize, th as usize], thumb.as_raw());
    Some((path, width, height, col_img))
}

/// Read an image from the Windows Clipboard supporting:
/// 1. Registered `"PNG"` / `"image/png"` streams (Snipping Tool, ShareX, Chrome/Edge, Discord)
/// 2. `CF_DIB` (`8`) / `CF_DIBV5` (`17`) 24-bit & 32-bit bitmaps (`BI_RGB` & `BI_BITFIELDS`)
///
/// Copied files (`CF_HDROP`) are handled by [`super::attachments::read_clipboard_file_list`].
pub(super) fn read_clipboard_image_to_png(
) -> Option<(std::path::PathBuf, u32, u32, egui::ColorImage)> {
    #[cfg(target_os = "windows")]
    {
        const CF_DIB: u32 = 8;
        const CF_DIBV5: u32 = 17;
        #[link(name = "user32")]
        extern "system" {
            fn IsClipboardFormatAvailable(format: u32) -> i32;
            fn RegisterClipboardFormatA(lpsz_format: *const u8) -> u32;
            fn CloseClipboard() -> i32;
            fn GetClipboardData(u_format: u32) -> *mut std::ffi::c_void;
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GlobalLock(h_mem: *mut std::ffi::c_void) -> *const u8;
            fn GlobalUnlock(h_mem: *mut std::ffi::c_void) -> i32;
            fn GlobalSize(h_mem: *mut std::ffi::c_void) -> usize;
        }

        // SAFETY: clipboard handles are inspected and released on this thread; locked data is copied before release.
        unsafe {
            let cf_png = RegisterClipboardFormatA(b"PNG\0".as_ptr());
            let cf_mime_png = RegisterClipboardFormatA(b"image/png\0".as_ptr());
            let has_png = cf_png != 0 && IsClipboardFormatAvailable(cf_png) != 0;
            let has_mime_png = cf_mime_png != 0 && IsClipboardFormatAvailable(cf_mime_png) != 0;
            let has_dib = IsClipboardFormatAvailable(CF_DIB) != 0
                || IsClipboardFormatAvailable(CF_DIBV5) != 0;

            if !has_png && !has_mime_png && !has_dib {
                return None;
            }

            if !super::attachments::win::try_open_clipboard() {
                return None;
            }

            // 1. Try raw PNG stream first (preserves exact RGBA and avoids DIB header quirks)
            for fmt in [cf_png, cf_mime_png] {
                if fmt != 0 && IsClipboardFormatAvailable(fmt) != 0 {
                    let hmem = GetClipboardData(fmt);
                    if !hmem.is_null() {
                        let ptr = GlobalLock(hmem);
                        let len = GlobalSize(hmem);
                        if !ptr.is_null() && len > 8 {
                            let bytes = std::slice::from_raw_parts(ptr, len).to_vec();
                            GlobalUnlock(hmem);
                            if let Ok(dyn_img) = image::load_from_memory(&bytes) {
                                CloseClipboard();
                                return finalize_clipboard_rgba_image(dyn_img.to_rgba8());
                            }
                        } else if !ptr.is_null() {
                            GlobalUnlock(hmem);
                        }
                    }
                }
            }

            // Validate while borrowed, then release handles before pixel decoding.
            for format in [CF_DIBV5, CF_DIB] {
                if IsClipboardFormatAvailable(format) == 0 {
                    continue;
                }
                let handle = GetClipboardData(format);
                if handle.is_null() {
                    continue;
                }
                let len = GlobalSize(handle);
                if !(40..=crate::clipboard_dib::MAX_RAW).contains(&len) {
                    continue;
                }
                let ptr = GlobalLock(handle);
                if ptr.is_null() {
                    continue;
                }
                // SAFETY: GlobalSize bounds this locked allocation; no borrowed data escapes.
                let borrowed = std::slice::from_raw_parts(ptr, len);
                let owned = crate::clipboard_dib::validate_dib(borrowed)
                    .ok()
                    .map(|_| borrowed.to_vec());
                GlobalUnlock(handle);
                if let Some(bytes) = owned {
                    CloseClipboard();
                    return crate::clipboard_dib::decode_dib(&bytes)
                        .ok()
                        .and_then(finalize_clipboard_rgba_image);
                }
            }

            CloseClipboard();
            None
        }
    }
    #[cfg(target_os = "macos")]
    {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let tmp = std::env::temp_dir().join(format!("zalo_mac_clip_{now}.png"));
        let tmp_str = tmp.to_str().unwrap_or("/tmp/zalo_mac_clip.png");
        let script = format!(
            "try\nset img to the clipboard as «class PNGf»\nset fp to open for access (POSIX file \"{tmp_str}\") with write permission\nset eof fp to 0\nwrite img to fp\nclose access fp\nreturn \"ok\"\non error\nreturn \"none\"\nend try"
        );
        if let Ok(out) = std::process::Command::new("osascript")
            .args(["-e", &script])
            .output()
        {
            let s = String::from_utf8_lossy(&out.stdout);
            if s.trim() == "ok" && tmp.exists() {
                if let Ok(bytes) = std::fs::read(&tmp) {
                    let _ = std::fs::remove_file(&tmp);
                    if let Ok(dyn_img) = image::load_from_memory(&bytes) {
                        return finalize_clipboard_rgba_image(dyn_img.to_rgba8());
                    }
                }
                let _ = std::fs::remove_file(&tmp);
            }
        }
        None
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        // Wayland (`wl-paste --type image/png`) or X11 (`xclip -selection clipboard -t image/png -o`)
        for (prog, args) in [
            ("wl-paste", &["--no-newline", "--type", "image/png"][..]),
            (
                "xclip",
                &["-selection", "clipboard", "-t", "image/png", "-o"][..],
            ),
        ] {
            if let Ok(out) = std::process::Command::new(prog).args(args).output() {
                if out.status.success() && out.stdout.len() > 8 {
                    if let Ok(dyn_img) = image::load_from_memory(&out.stdout) {
                        return finalize_clipboard_rgba_image(dyn_img.to_rgba8());
                    }
                }
            }
        }
        None
    }
}

/// Format a URL for clean UI display by stripping tracking query strings (`?_r=1&utm_...`)
/// and truncating to `max_chars`.
pub(super) fn clean_display_url(url: &str, max_chars: usize) -> String {
    let trimmed = url.trim();
    let no_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    let base = no_scheme
        .split('?')
        .next()
        .unwrap_or(no_scheme)
        .trim_end_matches('/');
    truncate_chars(base, max_chars).into_owned()
}

/// Extract `(user_comment, url, domain)` from a message when `msg.link_url` is set or when
/// `msg.text` contains an embedded `http://` / `https://` URL.
///
/// Note: `user_comment` only contains extra text typed by the sender *outside* the link's own
/// `link_title` / `link_desc` (so `link_desc` is rendered inside the Link Preview Card rather than
/// duplicated as a large paragraph above the card).
pub(super) fn extract_clean_domain(url: &str) -> String {
    let fallback = mt("Liên kết", "Link");
    let host = url
        .split("://")
        .nth(1)
        .unwrap_or(url)
        .split('/')
        .next()
        .unwrap_or(fallback)
        .trim();
    host.strip_prefix("www.").unwrap_or(host).to_string()
}

pub(super) fn extract_message_link_view(msg: &ChatMessage) -> Option<(String, String, String)> {
    if let Some(url) = msg.link_url.as_deref().filter(|u| !u.is_empty()) {
        if crate::chat::is_zalo_photo_cdn_url(url) {
            return None;
        }
        let desc_trim = msg.link_desc.as_deref().unwrap_or("").trim();
        let title_trim = msg.link_title.as_deref().unwrap_or("").trim();
        let url_base = url.split('?').next().unwrap_or(url);

        let mut kept_lines = Vec::new();
        for raw_line in msg.text.lines() {
            let mut line = raw_line.trim().to_string();
            if let Some(pos) = line.find("http://").or_else(|| line.find("https://")) {
                let after = &line[pos..];
                let end = after.find(char::is_whitespace).unwrap_or(after.len());
                let found = &after[..end];
                if found == url || found.starts_with(url_base) {
                    line = format!("{}{}", &line[..pos], &after[end..])
                        .trim()
                        .to_string();
                }
            }
            if line.is_empty()
                || line == url
                || line == title_trim
                || line == desc_trim
                || line == "[Chia sẻ]"
                || line == "[Liên kết]"
                || (!desc_trim.is_empty() && desc_trim.contains(&line))
                || (!title_trim.is_empty() && title_trim.contains(&line))
            {
                continue;
            }
            kept_lines.push(line);
        }
        let user_comment = kept_lines.join("\n").trim().to_string();
        let domain = extract_clean_domain(url);
        return Some((user_comment, url.to_string(), domain));
    }
    let text = msg.text.trim();
    let pos = text.find("https://").or_else(|| text.find("http://"))?;
    let after = &text[pos..];
    let end = after.find(char::is_whitespace).unwrap_or(after.len());
    let url = after[..end].trim_end_matches(|c: char| matches!(c, ')' | ']' | ',' | ';' | '>'));
    if url.len() < 10 || crate::chat::is_zalo_photo_cdn_url(url) {
        return None;
    }
    let caption = format!("{}{}", &text[..pos], &after[end..])
        .trim()
        .to_string();
    let domain = extract_clean_domain(url);
    Some((caption, url.to_string(), domain))
}

/// Convert days since 1970-01-01 into `(year, month, day)` (Howard Hinnant's algorithm).
pub(super) fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u32;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
    (year, m, d)
}

/// Normalize a millisecond or second timestamp to milliseconds (`> 0`).
pub(super) fn normalize_ts_ms(ts: i64) -> i64 {
    if ts <= 0 {
        0
    } else if ts < 10_000_000_000 {
        ts * 1000
    } else {
        ts
    }
}

/// Return `true` when a date/time separator pill should be inserted before `curr`.
pub(super) fn should_show_time_divider(prev: Option<&ChatMessage>, curr: &ChatMessage) -> bool {
    let Some(prev) = prev else {
        return true;
    };
    let prev_ms = normalize_ts_ms(prev.ts);
    let curr_ms = normalize_ts_ms(curr.ts);
    if prev_ms > 0 && curr_ms > 0 {
        let tz_offset_sec = 7 * 3600; // UTC+7 (Vietnam)
        let prev_day = (prev_ms / 1000 + tz_offset_sec) / 86_400;
        let curr_day = (curr_ms / 1000 + tz_offset_sec) / 86_400;
        if prev_day != curr_day {
            return true;
        }
        return (curr_ms - prev_ms).abs() >= 30 * 60 * 1000;
    }
    false
}

/// Format the label for a centered date/time separator pill.
pub(super) fn format_time_divider_label(msg: &ChatMessage) -> String {
    format_time_divider_label_at(msg, crate::login::unix_now() as i64, ui_en())
}

fn format_time_divider_label_at(msg: &ChatMessage, now_unix: i64, en: bool) -> String {
    let ts_ms = normalize_ts_ms(msg.ts);
    if ts_ms <= 0 {
        return if msg.time.is_empty() {
            crate::gui::theme::tr(en, "Cuộc trò chuyện", "Conversation").to_string()
        } else {
            format!(
                "{} • {}",
                crate::gui::theme::tr(en, "Hôm nay", "Today"),
                msg.time
            )
        };
    }
    let tz_offset_sec = 7 * 3600;
    let local_sec = ts_ms / 1000 + tz_offset_sec;
    let msg_day = local_sec.div_euclid(86_400);
    let sec_of_day = local_sec.rem_euclid(86_400);
    let hh = sec_of_day / 3600;
    let mm = (sec_of_day % 3600) / 60;

    let now_sec = now_unix + tz_offset_sec;
    let today_day = now_sec.div_euclid(86_400);
    let (y, m, d) = civil_from_days(msg_day);

    if msg_day == today_day {
        format!(
            "{} • {hh:02}:{mm:02}",
            crate::gui::theme::tr(en, "Hôm nay", "Today")
        )
    } else if msg_day == today_day - 1 {
        format!(
            "{} • {hh:02}:{mm:02}",
            crate::gui::theme::tr(en, "Hôm qua", "Yesterday")
        )
    } else {
        format!("{d:02}/{m:02}/{y}")
    }
}

/// Render a centered Zalo-style compact date pill (no side hairlines).
pub(super) fn render_date_divider(ui: &mut egui::Ui, msg: &ChatMessage, pal: &ThemePalette) {
    let label = format_time_divider_label(msg);
    let avail_w = ui.available_width();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let text_w = ui.fonts(|f| {
            f.layout_no_wrap(
                label.clone(),
                FontId::proportional(11.5),
                pal.text_secondary,
            )
            .size()
            .x
        });
        let pill_w = text_w + 26.0;
        let left_space = ((avail_w - pill_w) * 0.5).max(0.0);
        if left_space > 0.0 {
            ui.add_space(left_space);
        }
        let pill_bg = if pal.is_dark {
            Color32::from_rgba_unmultiplied(30, 34, 41, 235)
        } else {
            Color32::from_rgba_unmultiplied(219, 228, 240, 215)
        };
        egui::Frame::none()
            .fill(pill_bg)
            .rounding(Rounding::same(10.0))
            .inner_margin(Margin::symmetric(13.0, 3.5))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(label)
                        .size(11.4)
                        .color(if pal.is_dark {
                            Color32::from_rgb(215, 218, 224)
                        } else {
                            pal.text_secondary
                        })
                        .strong(),
                );
            });
    });
}

/// Detect whether `msg` is a system/event notification rather than a user speech bubble.
pub(super) fn is_system_notice_message(msg: &ChatMessage) -> bool {
    if msg.id.starts_with("sys_") || msg.kind == crate::message_model::MessageKind::System {
        return true;
    }
    let t = msg.text.trim();
    t.starts_with("[Hệ thống]")
        || t.starts_with("[Thông báo]")
        || (t.starts_with("Bạn và ") && t.contains("đã trở thành bạn bè"))
        || t.contains("đã thêm bạn vào nhóm")
        || t.contains("đã tham gia nhóm")
        || t.contains("đã rời khỏi nhóm")
        || t.contains("đã đổi tên nhóm")
        || t.contains("đã ghim tin nhắn")
        || t.contains("đã bỏ ghim tin nhắn")
}

fn display_system_notice_text(raw: &str, en: bool) -> std::borrow::Cow<'_, str> {
    if !en {
        return std::borrow::Cow::Borrowed(raw);
    }
    if let Some(rest) = raw.strip_prefix("[Hệ thống]") {
        return std::borrow::Cow::Owned(format!("[System]{rest}"));
    }
    if let Some(rest) = raw.strip_prefix("[Thông báo]") {
        return std::borrow::Cow::Owned(format!("[Notice]{rest}"));
    }
    let no_dot = raw.strip_suffix('.').unwrap_or(raw);
    if let Some(rest) = no_dot.strip_prefix("Bạn và ") {
        if let Some(who) = rest.strip_suffix(" đã trở thành bạn bè") {
            return std::borrow::Cow::Owned(format!("You and {who} are now friends"));
        }
    }
    if let Some((who, new_name)) = no_dot.split_once(" đã đổi tên nhóm thành ") {
        return std::borrow::Cow::Owned(format!("{who} renamed the group to {new_name}"));
    }
    const SUFFIX_MAP: &[(&str, &str)] = &[
        (" đã thêm bạn vào nhóm", "added you to the group"),
        (" đã tham gia nhóm", "joined the group"),
        (" đã rời khỏi nhóm", "left the group"),
        (" đã đổi tên nhóm", "renamed the group"),
        (" đã ghim tin nhắn", "pinned a message"),
        (" đã bỏ ghim tin nhắn", "unpinned a message"),
    ];
    for &(vi_suffix, en_suffix) in SUFFIX_MAP {
        if let Some(who) = no_dot.strip_suffix(vi_suffix) {
            return std::borrow::Cow::Owned(format!("{who} {en_suffix}"));
        }
    }
    std::borrow::Cow::Borrowed(raw)
}

/// Render a centered system event pill (e.g., friend connected, group event).
pub(super) fn render_system_notice_pill(ui: &mut egui::Ui, msg: &ChatMessage, pal: &ThemePalette) {
    let avail_w = ui.available_width();
    let text = display_system_notice_text(msg.text.trim(), ui_en());
    ui.horizontal(|ui| {
        let text_w = ui.fonts(|f| {
            f.layout_no_wrap(
                text.to_string(),
                FontId::proportional(12.0),
                pal.text_secondary,
            )
            .size()
            .x
        });
        let pill_w = (text_w + 28.0).min((avail_w - 24.0).max(40.0));
        let left_pad = ((avail_w - pill_w) * 0.5).max(0.0);
        if left_pad > 0.0 {
            ui.add_space(left_pad);
        }
        egui::Frame::none()
            .fill(pal.bg_elevated)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .rounding(Rounding::same(12.0))
            .inner_margin(Margin::symmetric(12.0, 4.0))
            .show(ui, |ui| {
                ui.set_max_width(pill_w);
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("{} {text}", lucide::SPARKLES))
                            .size(12.0)
                            .color(pal.text_secondary),
                    )
                    .wrap(),
                );
            });
    });
}

/// Return `true` when two adjacent messages belong to the same visual bubble group.
/// Render chat message text with full Markdown support:
/// - Fenced code blocks (` ```lang ... ``` `)
/// - Headings (`#`, `##`, `###`)
/// - Bullet lists (`- `, `* `) and blockquotes (`> `)
/// - Inline `**bold**`, `*italic*`, `~~strikethrough~~`, `` `inline code` ``, and `[link](url)`
fn strip_markdown_syntax_for_width(s: &str) -> String {
    s.replace("```", "")
        .replace("**", "")
        .replace("__", "")
        .replace("~~", "")
        .replace('`', "")
}
/// Pure markdown helpers (không cần egui::Ui → test được bằng cargo test).
#[derive(Debug, Clone, PartialEq)]
pub(super) enum MdBlock {
    Code { lang: String, body: String },
    Table { headers: Vec<String>, rows: Vec<Vec<String>> },
    Lines(Vec<String>),
}

/// Tách text thành các block: code fence / bảng / dòng thường.
/// Bảng = header `| a | b |` + dòng separator `| --- | --- |` + ≥1 dòng `|...|`.
/// Bảng hỏng cú pháp (separator sai, số cột lệch) → trả về Lines để vẽ plaintext.
fn split_md_blocks(raw: &str) -> Vec<MdBlock> {
    let mut out: Vec<MdBlock> = Vec::new();
    let mut pending: Vec<String> = Vec::new();
    let mut in_code = false;
    let mut code_lang = String::new();
    let mut code_body: Vec<String> = Vec::new();
    let flush = |pending: &mut Vec<String>, out: &mut Vec<MdBlock>| {
        if !pending.is_empty() {
            out.push(MdBlock::Lines(std::mem::take(pending)));
        }
    };
    let lines: Vec<&str> = raw.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let t = line.trim_end();
        if in_code {
            if t.trim_start().starts_with("```") {
                in_code = false;
                out.push(MdBlock::Code { lang: std::mem::take(&mut code_lang), body: code_body.join("\n") });
                code_body.clear();
            } else {
                code_body.push(line.to_string());
            }
            i += 1;
            continue;
        }
        if let Some(lang) = t.trim_start().strip_prefix("```") {
            flush(&mut pending, &mut out);
            in_code = true;
            code_lang = lang.trim().to_string();
            i += 1;
            continue;
        }
        if is_table_header(t) && i + 1 < lines.len() && is_table_separator(lines[i + 1].trim_end()) {
            let headers = split_table_row(t);
            let mut rows: Vec<Vec<String>> = Vec::new();
            let mut j = i + 2;
            let mut ok = false;
            while j < lines.len() {
                let rl = lines[j].trim_end();
                if !rl.trim_start().starts_with('|') || !rl.trim_end().ends_with('|') {
                    break;
                }
                let cells = split_table_row(rl);
                if cells.len() != headers.len() {
                    break;
                }
                rows.push(cells);
                ok = true;
                j += 1;
            }
            if ok {
                flush(&mut pending, &mut out);
                out.push(MdBlock::Table { headers, rows });
                i = j;
                continue;
            }
        }
        pending.push(line.to_string());
        i += 1;
    }
    if in_code {
        // Fence không đóng → vẽ nguyên văn như code (vẫn đẹp hơn rớt mất nội dung).
        let mut all = vec![format!("```{}", code_lang)];
        all.extend(code_body);
        pending.extend(all);
        flush(&mut pending, &mut out);
    } else {
        flush(&mut pending, &mut out);
    }
    out
}

fn is_table_header(line: &str) -> bool {
    let t = line.trim();
    t.starts_with('|') && t.ends_with('|') && t.contains('|') && split_table_row(line).len() >= 2
}

fn is_table_separator(line: &str) -> bool {
    let t = line.trim();
    if !t.starts_with('|') || !t.ends_with('|') {
        return false;
    }
    let cells: Vec<&str> = t.trim_matches('|').split('|').map(str::trim).collect();
    if cells.len() < 2 {
        return false;
    }
    cells.iter().all(|c| {
        let c = c.trim_matches(':');
        !c.is_empty() && c.len() >= 3 && c.chars().all(|ch| ch == '-')
    })
}

fn split_table_row(line: &str) -> Vec<String> {
    line.trim().trim_matches('|').split('|').map(|c| c.trim().to_string()).collect()
}

/// Detect list số `1. ` (1-3 số, dấu chấm + space). Trả về (số, indent, nội dung).
fn parse_ordered_item(line: &str) -> Option<(String, usize, String)> {
    let indent = line.bytes().take_while(|&b| b == b' ').count().min(12);
    let t = line.trim_start();
    let dot = t.find(". ")?;
    let (num, _) = t.split_at(dot);
    if !num.is_empty() && num.len() <= 3 && num.chars().all(|c| c.is_ascii_digit()) {
        Some((num.to_string(), indent, t[dot + 2..].to_string()))
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineMdRun {
    Plain(String),
    Bold(String),
    Underline(String),
    Strike(String),
    Italic(String),
    Code(String),
    Mention(String),
    Link { label: String, url: String },
}

fn try_consume_zalo_bold_span(rest: &str) -> Option<(usize, &str)> {
    if !rest.starts_with('*') || rest.starts_with("**") {
        return None;
    }
    let after = &rest[1..];
    let end = after.find('*')?;
    if end == 0 || end > 120 {
        return None;
    }
    let inner = &after[..end];
    if inner.starts_with(char::is_whitespace)
        || inner.ends_with(char::is_whitespace)
        || inner.contains('\n')
        || inner.contains("http")
        || inner.contains('@')
    {
        return None;
    }
    Some((1 + end + 1, inner))
}

fn push_plain_run(runs: &mut Vec<InlineMdRun>, s: &str) {
    if s.is_empty() {
        return;
    }
    if let Some(InlineMdRun::Plain(last)) = runs.last_mut() {
        last.push_str(s);
    } else {
        runs.push(InlineMdRun::Plain(s.to_string()));
    }
}

fn find_next_single_star(s: &str) -> Option<usize> {
    let mut offset = 0;
    while let Some(rel) = s[offset..].find('*') {
        let idx = offset + rel;
        if s.get(idx..idx + 2) != Some("**") {
            return Some(idx);
        }
        offset = idx + 2;
    }
    None
}

fn find_next_italic_underscore(s: &str) -> Option<usize> {
    let mut offset = 0;
    while let Some(rel) = s[offset..].find('_') {
        let idx = offset + rel;
        let is_double = s.get(idx..idx + 2) == Some("__");
        let prev_alnum = s[..idx].chars().next_back().is_some_and(char::is_alphanumeric);
        if !is_double && !prev_alnum {
            return Some(idx);
        }
        offset = idx + if is_double { 2 } else { 1 };
    }
    None
}

fn find_next_mention(s: &str) -> Option<usize> {
    let mut offset = 0;
    while let Some(rel) = s[offset..].find('@') {
        let idx = offset + rel;
        let prev_ident = s[..idx]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '.' || c == '_');
        if !prev_ident {
            return Some(idx);
        }
        offset = idx + 1;
    }
    None
}

fn find_next_bare_url(s: &str) -> Option<usize> {
    let mut best: Option<usize> = None;
    for scheme in ["https://", "http://"] {
        let mut offset = 0;
        while let Some(rel) = s[offset..].find(scheme) {
            let idx = offset + rel;
            let prev_alnum = s[..idx].chars().next_back().is_some_and(char::is_alphanumeric);
            if !prev_alnum {
                best = Some(best.map_or(idx, |b| b.min(idx)));
                break;
            }
            offset = idx + scheme.len();
        }
    }
    best
}

thread_local! {
    /// Exact display names tagged in the message currently being rendered (from the wire
    /// `mentions` pos/len). Lets the inline parser underline only the name, not the words after.
    static MENTION_NAMES: std::cell::RefCell<Option<Vec<String>>> =
        const { std::cell::RefCell::new(None) };
}

fn is_all_mention_token(name: &str) -> bool {
    matches!(
        name.trim().trim_start_matches('@').trim().to_lowercase().as_str(),
        "all" | "tất cả" | "tat ca"
    )
}

/// Names tagged in `msg`, taken from `mentions` (live), `meta/mentionsList` (history),
/// or `resolved_mention_uids`. Always returns `Some(...)` so unverified `@words` stay plain.
fn mention_names(msg: &ChatMessage, text: &str) -> Option<Vec<String>> {
    let raw = msg.wire_ref.fields.get("mentions").or_else(|| {
        msg.history_source
            .as_ref()
            .and_then(|s| s.pointer("/meta/mentionsList"))
    });
    let mut names: Vec<String> = Vec::new();
    for k in msg.resolved_mention_uids.keys() {
        let clean = k.trim().trim_start_matches('@').trim();
        if !clean.is_empty() {
            names.push(clean.to_string());
        }
    }
    if let Some(raw) = raw {
        let list: Vec<serde_json::Value> = match raw {
            serde_json::Value::Array(a) => a.clone(),
            serde_json::Value::String(s) => serde_json::from_str(s).unwrap_or_default(),
            _ => Vec::new(),
        };
        let utf16: Vec<u16> = text.encode_utf16().collect();
        let alt_stripped = crate::chat::strip_photo_prefix_tag(&msg.text);
        let alt_utf16: Option<Vec<u16>> =
            (alt_stripped != text).then(|| alt_stripped.encode_utf16().collect());
        let raw_utf16: Option<Vec<u16>> =
            (msg.text.as_str() != text).then(|| msg.text.encode_utf16().collect());
        let num = |v: Option<&serde_json::Value>| {
            v.and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
                .map(|n| n as usize)
        };
        let slice_utf16 = |buf: &[u16], pos: usize, len: usize| -> Option<String> {
            let slice = buf.get(pos..pos.checked_add(len)?)?;
            String::from_utf16(slice).ok()
        };
        for m in &list {
            let sliced = num(m.get("pos")).zip(num(m.get("len"))).and_then(|(pos, len)| {
                let candidates = [
                    slice_utf16(&utf16, pos, len),
                    alt_utf16.as_deref().and_then(|b| slice_utf16(b, pos, len)),
                    raw_utf16.as_deref().and_then(|b| slice_utf16(b, pos, len)),
                ];
                let sub = candidates
                    .iter()
                    .flatten()
                    .find(|s| s.trim_start().starts_with('@'))
                    .cloned()
                    .or_else(|| candidates.into_iter().flatten().next())?;
                let clean = sub.trim().trim_start_matches('@').trim().to_string();
                (!clean.is_empty()).then_some(clean)
            });
            if let Some(name) = sliced {
                names.push(name);
            } else {
                let is_all_uid = m.get("uid").and_then(|v| {
                    v.as_str()
                        .map(|s| s.trim() == crate::chat::ALL_MENTION_UID)
                        .or_else(|| v.as_i64().map(|n| n == -1))
                }) == Some(true)
                    || m.get("type").and_then(|v| v.as_u64()) == Some(1);
                if is_all_uid {
                    names.push("All".to_string());
                }
            }
        }
    }
    names.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    names.dedup();
    Some(names)
}

/// Render `f` with the tagged names of `msg` available to the inline parser.
fn with_mention_names<R>(msg: &ChatMessage, text: &str, f: impl FnOnce() -> R) -> R {
    let names = mention_names(msg, text);
    MENTION_NAMES.with(|m| *m.borrow_mut() = names);
    let out = f();
    MENTION_NAMES.with(|m| *m.borrow_mut() = None);
    out
}

pub fn parse_inline_md_runs_for_message(
    msg: &ChatMessage,
    text: &str,
    zalo_bold: bool,
) -> Vec<InlineMdRun> {
    with_mention_names(msg, text, || parse_inline_md_runs(text, zalo_bold))
}

pub fn parse_inline_md_runs(text: &str, zalo_bold: bool) -> Vec<InlineMdRun> {
    let mut runs: Vec<InlineMdRun> = Vec::new();
    let mut rest = text;

    while !rest.is_empty() {
        let next_bold = rest.find("**");
        let next_under = rest.find("__");
        let next_strike = rest.find("~~");
        let next_code = rest.find('`');
        let next_star = find_next_single_star(rest);
        let next_underscore = find_next_italic_underscore(rest);
        let next_mention = find_next_mention(rest);
        let next_bare_url = find_next_bare_url(rest);
        let next_link = rest.find('[').and_then(|lb| {
            let after_lb = &rest[lb + 1..];
            let rb = after_lb.find("](")?;
            let after_rb = &after_lb[rb + 2..];
            let rp = after_rb.find(')')?;
            Some((lb, lb + 1 + rb, lb + 1 + rb + 2 + rp))
        });

        let min_pos = [
            next_bold,
            next_under,
            next_strike,
            next_code,
            next_star,
            next_underscore,
            next_mention,
            next_bare_url,
            next_link.map(|(lb, _, _)| lb),
        ]
        .into_iter()
        .flatten()
        .min();
        let Some(pos) = min_pos else {
            push_plain_run(&mut runs, rest);
            break;
        };

        if pos > 0 {
            push_plain_run(&mut runs, &rest[..pos]);
            rest = &rest[pos..];
            continue;
        }

        if let Some((0, rb_idx, rp_idx)) = next_link {
            let label = &rest[1..rb_idx];
            let url = &rest[rb_idx + 2..rp_idx];
            runs.push(InlineMdRun::Link {
                label: label.trim_matches('*').trim_matches('`').to_string(),
                url: url.to_string(),
            });
            rest = &rest[rp_idx + 1..];
            continue;
        }

        if next_bare_url == Some(0) {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let raw_token = &rest[..end];
            let clean_url = raw_token.trim_end_matches(|c: char| {
                matches!(c, '.' | ',' | '!' | '?' | ';' | ':' | ')' | ']' | '}' | '>')
            });
            if clean_url.len() > 8 {
                runs.push(InlineMdRun::Link {
                    label: clean_url.to_string(),
                    url: clean_url.to_string(),
                });
                rest = &rest[clean_url.len()..];
                continue;
            }
        }

        // Render @All and @Name mentions only when backed by verified mention data
        // (`known == Some(...)`) or standalone markdown parsing (`known == None`).
        if rest.starts_with('@') && next_mention == Some(0) {
            let after = &rest[1..];
            let known = MENTION_NAMES.with(|m| m.borrow().clone());
            let allow_all = known
                .as_ref()
                .is_none_or(|names| names.iter().any(|n| is_all_mention_token(n)));
            let is_all = allow_all
                && (after.starts_with("All")
                    || after.starts_with("all")
                    || after.starts_with("ALL")
                    || after.starts_with("Tất cả")
                    || after.starts_with("tất cả")
                    || after.starts_with("Tat ca")
                    || after.starts_with("tat ca"));
            if is_all {
                let all_len = if after.starts_with("Tất cả") || after.starts_with("tất cả") {
                    "Tất cả".len()
                } else if after.starts_with("Tat ca") || after.starts_with("tat ca") {
                    6
                } else {
                    3
                };
                let next_char = after[all_len..].chars().next();
                if next_char.map_or(true, |ch| {
                    ch.is_whitespace() || matches!(ch, '.' | ',' | '!' | '?' | ':' | ';')
                }) {
                    runs.push(InlineMdRun::Mention(rest[..1 + all_len].to_string()));
                    rest = &after[all_len..];
                    continue;
                }
            }

            if let Some(names) = &known {
                if let Some(name) = names.iter().find(|n| {
                    after.starts_with(n.as_str())
                        && after[n.len()..]
                            .chars()
                            .next()
                            .is_none_or(|ch| !ch.is_alphanumeric() && ch != '_')
                }) {
                    let mention_len = 1 + name.len();
                    runs.push(InlineMdRun::Mention(rest[..mention_len].to_string()));
                    rest = &rest[mention_len..];
                    continue;
                }
            }
            let max_words = if known.is_some() { 0 } else { 5 };

            let mut end_idx = 0;
            let mut word_count = 0;
            let mut prev_is_space = false;
            for (idx, ch) in after.char_indices() {
                if ch == '\n'
                    || ch == '\r'
                    || matches!(
                        ch,
                        ',' | '.'
                            | '!'
                            | '?'
                            | ':'
                            | ';'
                            | '('
                            | ')'
                            | '['
                            | ']'
                            | '"'
                            | '\''
                            | '`'
                            | '<'
                            | '>'
                    )
                {
                    break;
                }
                if ch.is_whitespace() {
                    word_count += 1;
                    if word_count >= max_words || prev_is_space {
                        break;
                    }
                    prev_is_space = true;
                } else {
                    if prev_is_space && !ch.is_uppercase() {
                        break;
                    }
                    prev_is_space = false;
                }
                end_idx = idx + ch.len_utf8();
            }
            let candidate_name = after[..end_idx].trim_end();
            if max_words > 0
                && !candidate_name.is_empty()
                && candidate_name.chars().next().is_some_and(char::is_alphanumeric)
            {
                let mention_len = 1 + candidate_name.len();
                runs.push(InlineMdRun::Mention(rest[..mention_len].to_string()));
                rest = &rest[mention_len..];
                continue;
            }
        }

        if rest.starts_with("**") {
            let after = &rest[2..];
            if let Some(end_b) = after.find("**") {
                runs.push(InlineMdRun::Bold(after[..end_b].to_string()));
                rest = &after[end_b + 2..];
                continue;
            }
        }

        if rest.starts_with("__") {
            let after = &rest[2..];
            if let Some(end_u) = after.find("__") {
                runs.push(InlineMdRun::Underline(after[..end_u].to_string()));
                rest = &after[end_u + 2..];
                continue;
            }
        }

        if rest.starts_with("~~") {
            let after = &rest[2..];
            if let Some(end_s) = after.find("~~") {
                runs.push(InlineMdRun::Strike(after[..end_s].to_string()));
                rest = &after[end_s + 2..];
                continue;
            }
        }
        if rest.starts_with('*') && !rest.starts_with("**") {
            if zalo_bold {
                if let Some((consumed, inner)) = try_consume_zalo_bold_span(rest) {
                    runs.push(InlineMdRun::Bold(inner.to_string()));
                    rest = &rest[consumed..];
                    continue;
                }
            }
            let after = &rest[1..];
            if let Some(end_i) = after.find('*') {
                if end_i > 0 && !zalo_bold {
                    runs.push(InlineMdRun::Italic(after[..end_i].to_string()));
                    rest = &after[end_i + 1..];
                    continue;
                }
            }
        }
        if rest.starts_with('_') && !rest.starts_with("__") && next_underscore == Some(0) {
            let after = &rest[1..];
            if let Some(end_i) = after.find('_') {
                let inner = &after[..end_i];
                if end_i > 0
                    && !inner.starts_with(char::is_whitespace)
                    && !inner.ends_with(char::is_whitespace)
                    && after.get(end_i..end_i + 2) != Some("__")
                {
                    runs.push(InlineMdRun::Italic(inner.to_string()));
                    rest = &after[end_i + 1..];
                    continue;
                }
            }
        }

        if rest.starts_with('`') {
            let after = &rest[1..];
            if let Some(end_c) = after.find('`') {
                runs.push(InlineMdRun::Code(after[..end_c].to_string()));
                rest = &after[end_c + 1..];
                continue;
            }
        }

        let mut chars = rest.chars();
        if let Some(ch) = chars.next() {
            let mut buf = [0u8; 4];
            push_plain_run(&mut runs, ch.encode_utf8(&mut buf));
            rest = chars.as_str();
        } else {
            break;
        }
    }

    runs
}

fn append_md_run_to_job(
    job: &mut egui::text::LayoutJob,
    run: &InlineMdRun,
    base_size: f32,
    base_color: Color32,
    pal: &ThemePalette,
) {
    match run {
        InlineMdRun::Plain(s) => job.append(
            s,
            0.0,
            egui::TextFormat {
                font_id: FontId::proportional(base_size),
                color: base_color,
                ..Default::default()
            },
        ),
        InlineMdRun::Bold(s) => job.append(
            s,
            0.0,
            egui::TextFormat {
                font_id: FontId::proportional(base_size + 0.4),
                color: if pal.is_dark {
                    Color32::WHITE
                } else {
                    pal.text_primary
                },
                ..Default::default()
            },
        ),
        InlineMdRun::Underline(s) => job.append(
            s,
            0.0,
            egui::TextFormat {
                font_id: FontId::proportional(base_size),
                color: base_color,
                underline: Stroke::new(1.0_f32, base_color),
                ..Default::default()
            },
        ),
        InlineMdRun::Strike(s) => job.append(
            s,
            0.0,
            egui::TextFormat {
                font_id: FontId::proportional(base_size),
                color: base_color.linear_multiply(0.75),
                strikethrough: Stroke::new(1.0_f32, base_color),
                ..Default::default()
            },
        ),
        InlineMdRun::Italic(s) => job.append(
            s,
            0.0,
            egui::TextFormat {
                font_id: FontId::proportional(base_size),
                color: base_color,
                italics: true,
                ..Default::default()
            },
        ),
        InlineMdRun::Code(s) => job.append(
            s,
            0.0,
            egui::TextFormat {
                font_id: FontId::monospace((base_size - 0.8).max(11.0)),
                color: pal.link_text,
                background: pal.code_bg,
                ..Default::default()
            },
        ),
        InlineMdRun::Mention(s) => job.append(
            s,
            0.0,
            egui::TextFormat {
                font_id: FontId::proportional(base_size),
                color: pal.link_text,
                ..Default::default()
            },
        ),
        InlineMdRun::Link { label, .. } => job.append(
            label,
            0.0,
            egui::TextFormat {
                font_id: FontId::proportional(base_size),
                color: pal.link_text,
                underline: Stroke::new(1.0_f32, pal.link_text),
                ..Default::default()
            },
        ),
    }
}

fn is_all_mention(mention_with_at: &str) -> bool {
    matches!(
        mention_with_at,
        "@All" | "@all" | "@ALL" | "@Tất cả" | "@tất cả" | "@Tat ca" | "@tat ca"
    )
}

fn render_markdown_inline_rich_opts(
    ui: &mut egui::Ui,
    text: &str,
    base_size: f32,
    base_color: Color32,
    pal: &ThemePalette,
    zalo_bold: bool,
) -> Option<String> {
    let runs = parse_inline_md_runs(text, zalo_bold);
    let links: Vec<&str> = runs
        .iter()
        .filter_map(|r| match r {
            InlineMdRun::Link { url, .. }
                if url.starts_with("http://") || url.starts_with("https://") =>
            {
                Some(url.as_str())
            }
            _ => None,
        })
        .collect();
    let has_clickable_mention = runs
        .iter()
        .any(|r| matches!(r, InlineMdRun::Mention(s) if !is_all_mention(s)));

    if links.len() <= 1 && !has_clickable_mention {
        let mut job = egui::text::LayoutJob::default();
        for run in &runs {
            append_md_run_to_job(&mut job, run, base_size, base_color, pal);
        }
        if let Some(&url) = links.first() {
            let resp = ui.add(egui::Label::new(job).wrap().sense(Sense::click()));
            if resp
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(url)
                .clicked()
            {
                let _ = open_external_url(url);
            }
        } else {
            ui.add(egui::Label::new(job).wrap());
        }
        return None;
    }

    let mut clicked_mention: Option<String> = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let mut chunk = egui::text::LayoutJob::default();
        for run in &runs {
            match run {
                InlineMdRun::Link { label, url }
                    if url.starts_with("https://") || url.starts_with("http://") =>
                {
                    if !chunk.is_empty() {
                        ui.add(egui::Label::new(std::mem::take(&mut chunk)).wrap());
                    }
                    let mut link_job = egui::text::LayoutJob::default();
                    append_md_run_to_job(
                        &mut link_job,
                        &InlineMdRun::Link {
                            label: label.clone(),
                            url: url.clone(),
                        },
                        base_size,
                        base_color,
                        pal,
                    );
                    let resp = ui.add(egui::Label::new(link_job).wrap().sense(Sense::click()));
                    if resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(url.as_str())
                        .clicked()
                    {
                        let _ = open_external_url(url);
                    }
                }
                InlineMdRun::Mention(s) if !is_all_mention(s) => {
                    if !chunk.is_empty() {
                        ui.add(egui::Label::new(std::mem::take(&mut chunk)).wrap());
                    }
                    let clean = s.trim_start_matches('@').to_string();
                    let mut m_job = egui::text::LayoutJob::default();
                    append_md_run_to_job(
                        &mut m_job,
                        &InlineMdRun::Mention(s.clone()),
                        base_size,
                        base_color,
                        pal,
                    );
                    let resp = ui.add(egui::Label::new(m_job).sense(Sense::click()));
                    if resp.hovered() {
                        ui.painter().rect_filled(
                            resp.rect.expand2(Vec2::new(2.0, 1.0)),
                            Rounding::same(4.0),
                            pal.primary.linear_multiply(0.10),
                        );
                    }
                    if resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(if ui_en() {
                            format!("View {clean}'s profile")
                        } else {
                            format!("Xem thông tin {clean}")
                        })
                        .clicked()
                    {
                        clicked_mention = Some(clean);
                    }
                }
                _ => {
                    append_md_run_to_job(&mut chunk, run, base_size, base_color, pal);
                }
            }
        }
        if !chunk.is_empty() {
            ui.add(egui::Label::new(chunk).wrap());
        }
    });
    clicked_mention
}

pub(super) fn render_chat_markdown_block(
    ui: &mut egui::Ui,
    raw: &str,
    text_col: Color32,
    pal: &ThemePalette,
) -> Option<String> {
    render_chat_markdown_block_opts(ui, raw, text_col, pal, true, true)
}

/// Bản có toggle: `enabled=false` → plaintext nguyên văn (không parse gì);
/// `zalo_bold` điều khiển `*đậm*` kiểu Zalo (xem consume_zalo_bold).
pub(super) fn render_chat_markdown_block_opts(
    ui: &mut egui::Ui,
    raw: &str,
    text_col: Color32,
    pal: &ThemePalette,
    enabled: bool,
    zalo_bold: bool,
) -> Option<String> {
    if !enabled {
        ui.add(egui::Label::new(RichText::new(raw).size(14.0).color(text_col)).wrap());
        return None;
    }
    let mut clicked_mention: Option<String> = None;
    for block in split_md_blocks(raw) {
        match block {
            MdBlock::Code { lang, body } => render_code_block(ui, &lang, &body, pal),
            MdBlock::Table { headers, rows } => {
                if let Some(m) = render_md_table(ui, &headers, &rows, text_col, pal, zalo_bold) {
                    clicked_mention = Some(m);
                }
            }
            MdBlock::Lines(lines) => {
                for line in &lines {
                    let trimmed = line.trim_end();
                    let t_start = trimmed.trim_start();
                    let line_hit = if let Some(h3) = t_start.strip_prefix("### ") {
                        render_markdown_inline_rich_opts(ui, h3, 15.0, text_col, pal, zalo_bold)
                    } else if let Some(h2) = t_start.strip_prefix("## ") {
                        render_markdown_inline_rich_opts(ui, h2, 16.0, text_col, pal, zalo_bold)
                    } else if let Some(h1) = t_start.strip_prefix("# ") {
                        render_markdown_inline_rich_opts(ui, h1, 17.0, text_col, pal, zalo_bold)
                    } else if let Some(quote) = t_start.strip_prefix("> ") {
                        ui.horizontal(|ui| {
                            let (bar_r, _) = ui.allocate_exact_size(Vec2::new(3.0, 16.0), Sense::hover());
                            ui.painter().rect_filled(bar_r, Rounding::same(1.5), pal.primary_hover);
                            render_markdown_inline_rich_opts(ui, quote, 13.8, text_col.linear_multiply(0.88), pal, zalo_bold)
                        })
                        .inner
                    } else if let Some((num, indent, body)) = parse_ordered_item(trimmed) {
                        ui.horizontal(|ui| {
                            ui.add_space(indent as f32 * 4.0);
                            ui.label(RichText::new(format!("{num}.")).size(14.0).color(text_col));
                            render_markdown_inline_rich_opts(ui, &body, 14.0, text_col, pal, zalo_bold)
                        })
                        .inner
                    } else if let Some(bullet) = t_start.strip_prefix("- ").or_else(|| t_start.strip_prefix("* ")) {
                        let bullet_line = format!("• {bullet}");
                        render_markdown_inline_rich_opts(ui, &bullet_line, 14.0, text_col, pal, zalo_bold)
                    } else {
                        render_markdown_inline_rich_opts(ui, trimmed, 14.0, text_col, pal, zalo_bold)
                    };
                    if line_hit.is_some() && clicked_mention.is_none() {
                        clicked_mention = line_hit;
                    }
                }
            }
        }
    }
    clicked_mention
}

fn render_code_block(ui: &mut egui::Ui, lang: &str, body: &str, pal: &ThemePalette) {
    let title = if lang.is_empty() { "code".to_string() } else { lang.to_string() };
    egui::Frame::none()
        .fill(pal.bg_input)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .rounding(Rounding::same(6.0))
        .inner_margin(Margin::symmetric(10.0, 7.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).size(11.5).color(pal.text_muted).monospace());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if crate::gui::theme::a11y_compact_button(
                        ui,
                        "📋 Copy",
                        mt("Sao chép code", "Copy code"),
                        crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                    )
                    .on_hover_text(mt("Sao chép code", "Copy code"))
                    .clicked()
                    {
                        ui.ctx().copy_text(body.to_string());
                    }
                });
            });
            ui.add_space(2.0);
            ui.add(egui::Label::new(RichText::new(body).font(FontId::monospace(12.6)).color(pal.primary_hover)).wrap());
        });
}

fn render_md_table(ui: &mut egui::Ui, headers: &[String], rows: &[Vec<String>], text_col: Color32, pal: &ThemePalette, zalo_bold: bool) -> Option<String> {
    let table_id = ui.next_auto_id().with(("md_table", headers.len(), rows.len()));
    let mut clicked_mention: Option<String> = None;
    egui::Frame::none()
        .fill(pal.bg_input)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .rounding(Rounding::same(6.0))
        .inner_margin(Margin::symmetric(8.0, 6.0))
        .show(ui, |ui| {
            egui::ScrollArea::horizontal()
                .id_salt(table_id.with("scroll"))
                .show(ui, |ui| {
                    egui::Grid::new(table_id)
                        .striped(true)
                        .spacing([10.0, 4.0])
                        .show(ui, |ui| {
                            for h in headers {
                                ui.label(RichText::new(h).size(13.5).color(text_col).strong());
                            }
                            ui.end_row();
                            for row in rows {
                                for cell in row {
                                    let hit = render_markdown_inline_rich_opts(
                                        ui, cell, 13.5, text_col, pal, zalo_bold,
                                    );
                                    if hit.is_some() && clicked_mention.is_none() {
                                        clicked_mention = hit;
                                    }
                                }
                                ui.end_row();
                            }
                        });
                });
        });
    clicked_mention
}

pub(super) fn same_message_cluster(a: &ChatMessage, b: &ChatMessage) -> bool {
    if is_system_notice_message(a) || is_system_notice_message(b) {
        return false;
    }
    if a.is_outgoing != b.is_outgoing || a.sender != b.sender {
        return false;
    }
    if should_show_time_divider(Some(a), b) {
        return false;
    }
    let a_ms = normalize_ts_ms(a.ts);
    let b_ms = normalize_ts_ms(b.ts);
    if a_ms > 0 && b_ms > 0 && (b_ms - a_ms).abs() > 10 * 60 * 1000 {
        return false;
    }
    true
}

/// Cách render markdown của một bubble (truyền từ settings → ít đổi callsite nhất).
#[derive(Debug, Clone, Copy)]
pub(crate) struct MdOptions {
    pub enabled: bool,
    pub zalo_bold: bool,
}

impl Default for MdOptions {
    fn default() -> Self {
        Self { enabled: true, zalo_bold: true }
    }
}

/// Compute a bounded width for the single-photo loading placeholder so it never exceeds `max_text_width`.
fn photo_placeholder_width(max_text_width: f32) -> f32 {
    max_text_width
        .min(280.0)
        .max(110.0_f32.min(max_text_width))
}

/// Resolve the short single-line status text painted inside an unloaded photo placeholder box.
fn photo_placeholder_status_label() -> &'static str {
    mt("Đang tải hình ảnh...", "Loading image...")
}

pub(super) fn render_message_body(
    ui: &mut egui::Ui,
    msg: &ChatMessage,
    thread_name: &str,
    pal: &ThemePalette,
    outgoing: bool,
    max_text_width: f32,
    sticker_textures: &HashMap<String, TextureHandle>,
    loading_stickers: &mut HashSet<String>,
    emoji_textures: &HashMap<String, TextureHandle>,
    album: &[(usize, &ChatMessage)],
    failed_stickers: &HashMap<String, (u8, std::time::Instant)>,
    preview: Option<&str>,
    preview_loading: bool,
    preview_error: Option<&str>,
    md: MdOptions,
) -> Option<BubbleAction> {
    let mut body_action = None;
    let (text_col, meta_col) = if outgoing {
        (pal.bubble_out_text, pal.bubble_out_meta)
    } else {
        (pal.bubble_in_text, pal.bubble_in_meta)
    };

    let trimmed_text = msg.text.trim();
    if trimmed_text == crate::chat::VANISH_EXPIRED_TEXT {
        ui.label(
            RichText::new(vanished_display_label(ui_en()))
                .color(meta_col)
                .italics()
                .size(13.8),
        );
        return None;
    }
    if trimmed_text == "[Tin nhắn đã thu hồi]"
        || (msg.is_outgoing && trimmed_text.starts_with("[Đã thu hồi]"))
    {
        ui.label(
            RichText::new(recalled_display_label(ui_en()))
                .color(meta_col)
                .italics()
                .size(13.8),
        );
        return None;
    }
    let is_e2ee = msg
        .history_source
        .as_ref()
        .and_then(|v| v.get("isE2EE"))
        .and_then(|x| x.as_i64())
        == Some(1)
        || trimmed_text.contains("[Mã hóa đầu cuối]");
    if is_e2ee {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!(
                    "{} {}",
                    lucide::LOCK,
                    mt("Mã hóa đầu cuối", "End-to-end encrypted")
                ))
                .size(11.0)
                .color(meta_col)
                .strong(),
            );
        });
        ui.add_space(2.0);
    }
    let is_anti_recalled = !msg.is_outgoing && trimmed_text.starts_with("[Đã thu hồi]");
    if is_anti_recalled {
        let badge_bg = if pal.is_dark {
            Color32::from_rgba_unmultiplied(245, 158, 11, 36)
        } else {
            Color32::from_rgba_unmultiplied(245, 158, 11, 28)
        };
        let badge_fg = if pal.is_dark {
            Color32::from_rgb(251, 191, 36)
        } else {
            Color32::from_rgb(180, 83, 9)
        };
        egui::Frame::none()
            .fill(badge_bg)
            .rounding(Rounding::same(6.0))
            .inner_margin(Margin::symmetric(8.0, 3.0))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(format!(
                        "{} {}",
                        lucide::SHIELD_CHECK,
                        mt("Đã thu hồi (giữ lại)", "Recalled (kept)")
                    ))
                    .size(11.0)
                    .color(badge_fg)
                    .strong(),
                );
            });
        ui.add_space(4.0);
    }

    let sender_label = if msg.is_outgoing {
        mt("Bạn", "You").to_string()
    } else if !msg.sender.is_empty() && msg.sender != "0" {
        msg.sender.clone()
    } else {
        thread_name.to_string()
    };

    // Dedicated inline Photo Card when the message is an uploaded/received Zalo photo (#72)
    let is_zalo_photo = is_zalo_photo_message(msg);
    if is_zalo_photo && album.len() >= 2 {
        return render_photo_album_grid(
            ui,
            album,
            &sender_label,
            pal,
            text_col,
            max_text_width,
            sticker_textures,
            loading_stickers,
            failed_stickers,
            emoji_textures,
        );
    }
    if is_zalo_photo {
        if let Some(thumb_url) = photo_effective_url(msg, failed_stickers) {
            let key = crate::gui::thumb_cache_key(thumb_url);
            crate::gui::queue_sticker_fetch(
                sticker_textures,
                loading_stickers,
                failed_stickers,
                key.clone(),
                thumb_url.to_string(),
            );
            let open_target = photo_open_target(msg, thumb_url);
            let hd_key = format!("hd_{}", crate::crypto::md5_hex(&open_target));
            let title_label = msg
                .link_title
                .as_deref()
                .map(str::trim)
                .filter(|t| {
                    !t.is_empty()
                        && !t.starts_with("http://")
                        && !t.starts_with("https://")
                        && !t.ends_with(".zdn.vn")
                        && !t.ends_with(".zadn.vn")
                        && !t.ends_with(".dlfl.vn")
                        && !t.contains("zpcloud")
                        && !t.contains("zpg-r")
                        && !t.contains("photo-stal")
                        && !t.contains("photo-zmp")
                })
                .unwrap_or_else(|| mt("Hình ảnh", "Image"))
                .to_string();

            let base_entry = sticker_textures
                .get(&hd_key)
                .map(|t| (hd_key.as_str(), open_target.as_str(), t))
                .or_else(|| {
                    sticker_textures
                        .get(&key)
                        .map(|t| (key.as_str(), thumb_url, t))
                });
            if let Some((base_key, base_src_url, base_tex)) = base_entry {
                crate::gui::mark_texture_used(base_key);
                let [tw, th] = base_tex.size();
                if tw <= 2 || th <= 2 {
                    // Expired or empty tombstone image on Zalo CDN (e.g. 1x1 jpeg)
                    let ph_w = max_text_width.min(260.0).max(110.0);
                    let ph_frame = egui::Frame::none()
                        .fill(text_col.linear_multiply(0.05))
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .rounding(Rounding::same(12.0))
                        .inner_margin(Margin::symmetric(16.0, 14.0))
                        .show(ui, |ui| {
                            ui.set_min_width(ph_w);
                            ui.vertical_centered(|ui| {
                                let (ir, _) =
                                    ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                                draw_icon_image(
                                    ui.painter(),
                                    ir.center(),
                                    22.0,
                                    text_col.linear_multiply(0.4),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(mt(
                                        "Ảnh đã hết hạn trên Zalo",
                                        "Photo expired on Zalo",
                                    ))
                                    .size(12.5)
                                    .color(text_col.linear_multiply(0.6)),
                                );
                            });
                        });
                    if ui
                        .interact(
                            ph_frame.response.rect,
                            Id::new(("photo_exp_click", &msg.id, msg.ts)),
                            Sense::click(),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(mt(
                            "Bấm để thử mở liên kết ảnh gốc",
                            "Click to try opening original image link",
                        ))
                        .clicked()
                    {
                        let _ = open_external_url(&open_target);
                    }
                } else {
                    let src = media_source_size(msg, Some([tw, th])).unwrap_or(Vec2::splat(1.0));
                    let disp = photo_display_size(src, max_text_width);
                    let ppp = ui.ctx().pixels_per_point().max(1.0);
                    if base_key == key.as_str()
                        && open_target != thumb_url
                        && crate::chat::is_zalo_photo_cdn_url(&open_target)
                        && ((tw as f32) < disp.x * ppp * 0.92
                            || (th as f32) < disp.y * ppp * 0.92)
                    {
                        crate::gui::queue_sticker_fetch(
                            sticker_textures,
                            loading_stickers,
                            failed_stickers,
                            hd_key.clone(),
                            open_target.clone(),
                        );
                    }
                    let (tex, _) = resolve_crisp_display_texture(
                        base_key,
                        base_tex,
                        base_src_url,
                        disp.x * ppp,
                        disp.y * ppp,
                        sticker_textures,
                        loading_stickers,
                        failed_stickers,
                    );
                    let [rw, rh] = tex.size();
                    let target_aspect = (disp.x / disp.y.max(1.0)).max(0.01);
                    let img = egui::Image::new(tex)
                        .fit_to_exact_size(disp)
                        .uv(cover_uv_for(rw as f32, rh as f32, target_aspect))
                        .maintain_aspect_ratio(false)
                        .rounding(Rounding::same(12.0))
                        .sense(Sense::click());
                    let resp = ui
                        .add(img)
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(mt(
                            "Bấm để xem ảnh phóng to trong ứng dụng",
                            "Click to view full-size photo in app",
                        ));
                    ui.painter().rect_stroke(
                        resp.rect,
                        Rounding::same(12.0),
                        Stroke::new(
                            1.0_f32,
                            if resp.hovered() {
                                pal.primary
                            } else {
                                pal.border
                            },
                        ),
                    );
                    // Pointer-in-rect rather than `hovered()`: the save button on top steals
                    // hover, and the dimmed overlay should not flicker off under it.
                    if ui.rect_contains_pointer(resp.rect) {
                        ui.painter().rect_filled(
                            resp.rect,
                            Rounding::same(12.0),
                            Color32::from_rgba_unmultiplied(6, 10, 20, 88),
                        );
                        let pill_r =
                            Rect::from_center_size(resp.rect.center(), Vec2::new(108.0, 26.0));
                        ui.painter().rect_filled(
                            pill_r,
                            Rounding::same(13.0),
                            Color32::from_rgba_unmultiplied(15, 23, 42, 225),
                        );
                        ui.painter().text(
                            pill_r.center(),
                            egui::Align2::CENTER_CENTER,
                            mt("Phóng to ảnh", "Zoom photo"),
                            FontId::proportional(11.5),
                            Color32::WHITE,
                        );
                    }
                    if media_save_overlay(ui, resp.rect, Id::new(("photo_save", &msg.id, msg.ts)))
                    {
                        body_action = Some(BubbleAction::SaveMedia {
                            url: open_target.clone(),
                            file_name: title_label.clone(),
                        });
                    } else if resp.clicked() {
                        body_action = Some(BubbleAction::OpenImagePopup {
                            tex_key: key,
                            full_url: open_target,
                            title: title_label,
                            sender: sender_label,
                            time: msg.time.clone(),
                        });
                    }
                }
            } else {
                let exhausted = crate::gui::is_sticker_fetch_exhausted(failed_stickers, &key);
                let retrying = !exhausted && failed_stickers.contains_key(&key);
                let disp = media_source_size(msg, None)
                    .map(|src| photo_display_size(src, max_text_width))
                    .unwrap_or_else(|| Vec2::new(photo_placeholder_width(max_text_width), 150.0));
                let (rect, resp) = ui.allocate_exact_size(disp, Sense::click());
                let is_hover = resp.hovered();
                let bg_col = if is_hover {
                    text_col.linear_multiply(0.09)
                } else {
                    text_col.linear_multiply(0.05)
                };
                let stroke_col = if is_hover { pal.primary } else { pal.border };
                ui.painter().rect_filled(rect, Rounding::same(12.0), bg_col);
                ui.painter().rect_stroke(
                    rect,
                    Rounding::same(12.0),
                    Stroke::new(1.0_f32, stroke_col),
                );

                let icon_center = rect.center() - Vec2::new(0.0, if exhausted { 20.0 } else { 14.0 });
                draw_icon_image(
                    ui.painter(),
                    icon_center,
                    26.0,
                    text_col.linear_multiply(0.45),
                );
                let clipped = ui.painter().with_clip_rect(rect.shrink(6.0));
                if exhausted {
                    clipped.text(
                        rect.center() + Vec2::new(0.0, 10.0),
                        egui::Align2::CENTER_CENTER,
                        mt(
                            "Ảnh không khả dụng hoặc đã hết hạn",
                            "Photo unavailable or expired",
                        ),
                        FontId::proportional(12.0),
                        text_col.linear_multiply(0.75),
                    );
                    clipped.text(
                        rect.center() + Vec2::new(0.0, 29.0),
                        egui::Align2::CENTER_CENTER,
                        format!(
                            "{} {}",
                            lucide::REFRESH,
                            mt("Nhấn để thử tải lại", "Click to retry")
                        ),
                        FontId::proportional(11.5),
                        pal.link_text,
                    );
                    if resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(mt(
                            "Ảnh lỗi hoặc đã hết hạn trên Zalo · Nhấn để thử tải lại",
                            "Photo failed or expired on Zalo · Click to retry",
                        ))
                        .clicked()
                    {
                        body_action = Some(BubbleAction::RetryMediaFetch {
                            key,
                            url: thumb_url.to_string(),
                        });
                    }
                } else if retrying {
                    clipped.text(
                        rect.center() + Vec2::new(0.0, 20.0),
                        egui::Align2::CENTER_CENTER,
                        mt("Đang thử tải lại ảnh...", "Retrying photo..."),
                        FontId::proportional(12.5),
                        text_col.linear_multiply(0.7),
                    );
                    if resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(mt("Nhấn để thử tải lại ngay", "Click to retry now"))
                        .clicked()
                    {
                        body_action = Some(BubbleAction::RetryMediaFetch {
                            key,
                            url: thumb_url.to_string(),
                        });
                    }
                } else {
                    clipped.text(
                        rect.center() + Vec2::new(0.0, 20.0),
                        egui::Align2::CENTER_CENTER,
                        photo_placeholder_status_label(),
                        FontId::proportional(12.5),
                        text_col.linear_multiply(0.7),
                    );
                    if resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(mt(
                            "Đang tải ảnh · Bấm để xem ảnh phóng to",
                            "Loading photo · Click to view full-size",
                        ))
                        .clicked()
                    {
                        body_action = Some(BubbleAction::OpenImagePopup {
                            tex_key: key,
                            full_url: open_target,
                            title: title_label,
                            sender: sender_label,
                            time: msg.time.clone(),
                        });
                    }
                }
            }
            if let Some(raw_cap) = extract_photo_user_caption(msg) {
                ui.add_space(5.0);
                let cap = crate::chat::text_emoticons_to_emoji(raw_cap);
                if let Some(name) = with_mention_names(msg, raw_cap, || {
                    render_chat_markdown_block_opts(
                        ui, &cap, text_col, pal, md.enabled, md.zalo_bold,
                    )
                }) {
                    if body_action.is_none() {
                        body_action = Some(BubbleAction::OpenMentionProfile { name });
                    }
                }
            }
            return body_action;
        } else {
            let disp = media_source_size(msg, None)
                .map(|src| photo_display_size(src, max_text_width))
                .unwrap_or_else(|| Vec2::new(photo_placeholder_width(max_text_width), 132.0));
            let (rect, resp) = ui.allocate_exact_size(disp, Sense::click());
            let is_hover = resp.hovered();
            let bg_col = if is_hover {
                text_col.linear_multiply(0.09)
            } else {
                text_col.linear_multiply(0.05)
            };
            let stroke_col = if is_hover { pal.primary } else { pal.border };
            ui.painter().rect_filled(rect, Rounding::same(12.0), bg_col);
            ui.painter().rect_stroke(
                rect,
                Rounding::same(12.0),
                Stroke::new(1.0_f32, stroke_col),
            );
            draw_icon_image(
                ui.painter(),
                rect.center() - Vec2::new(0.0, 20.0),
                26.0,
                text_col.linear_multiply(0.45),
            );
            let clipped = ui.painter().with_clip_rect(rect.shrink(6.0));
            clipped.text(
                rect.center() + Vec2::new(0.0, 10.0),
                egui::Align2::CENTER_CENTER,
                mt(
                    "Hình ảnh chưa đồng bộ từ Zalo",
                    "Photo not synced from Zalo",
                ),
                FontId::proportional(12.0),
                text_col.linear_multiply(0.75),
            );
            clipped.text(
                rect.center() + Vec2::new(0.0, 29.0),
                egui::Align2::CENTER_CENTER,
                format!(
                    "{} {}",
                    lucide::REFRESH,
                    mt("Nhấn để tải ảnh từ máy chủ", "Click to load from server")
                ),
                FontId::proportional(11.5),
                pal.link_text,
            );
            if resp
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(mt(
                    "Đồng bộ lịch sử hội thoại để tải hình ảnh này từ Zalo",
                    "Sync chat history to load this photo from Zalo",
                ))
                .clicked()
            {
                body_action = Some(BubbleAction::HydrateThreadHistory);
            }
            if let Some(raw_cap) = extract_photo_user_caption(msg) {
                ui.add_space(5.0);
                let cap = crate::chat::text_emoticons_to_emoji(raw_cap);
                if let Some(name) = with_mention_names(msg, raw_cap, || {
                    render_chat_markdown_block_opts(
                        ui, &cap, text_col, pal, md.enabled, md.zalo_bold,
                    )
                }) {
                    if body_action.is_none() {
                        body_action = Some(BubbleAction::OpenMentionProfile { name });
                    }
                }
            }
            return body_action;
        }
    }
    // Classified File / Video / Voice / Doc Attachment Card (#74 follow-up)
    if let Some(kind) = classify_attachment(msg) {
        let clean_text = strip_recall_prefix(trimmed_text);
        let url_str = msg.link_url.as_deref().unwrap_or_default();
        let resolved_file_name = crate::chat::resolve_attachment_file_name(
            msg.link_title.as_deref(),
            clean_text,
            url_str,
        );
        return render_attachment_card(
            ui,
            msg,
            kind,
            &resolved_file_name,
            text_col,
            pal,
            max_text_width,
            sticker_textures,
            loading_stickers,
            failed_stickers,
            preview,
            preview_loading,
            preview_error,
        );
    }

    // Compact structured cards for Location, Contact, Poll/Vote, and Album messages.
    let card_text = strip_recall_prefix(trimmed_text);
    if msg.kind == crate::message_model::MessageKind::Location
        || card_text.starts_with("[Vị trí]")
    {
        egui::Frame::none()
            .fill(pal.bg_elevated)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .rounding(Rounding::same(8.0))
            .inner_margin(Margin::symmetric(10.0, 7.0))
            .show(ui, |ui| {
                ui.set_max_width(max_text_width);
                ui.label(
                    RichText::new(mt("📍 Vị trí đã chia sẻ", "📍 Shared location"))
                        .size(13.0)
                        .color(text_col)
                        .strong(),
                );
                let detail = card_text.strip_prefix("[Vị trí]").unwrap_or(card_text).trim();
                if !detail.is_empty() {
                    ui.add(egui::Label::new(RichText::new(detail).size(12.2).color(meta_col)).wrap());
                }
            });
        return None;
    }
    if msg.kind == crate::message_model::MessageKind::Contact
        || card_text.starts_with("[Danh thiếp]")
    {
        egui::Frame::none()
            .fill(pal.bg_elevated)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .rounding(Rounding::same(8.0))
            .inner_margin(Margin::symmetric(10.0, 7.0))
            .show(ui, |ui| {
                ui.set_max_width(max_text_width);
                ui.label(
                    RichText::new(format!(
                        "{} {}",
                        lucide::USER,
                        mt("Danh thiếp Zalo", "Zalo contact card")
                    ))
                    .size(13.0)
                    .color(text_col)
                    .strong(),
                );
                let detail = card_text
                    .strip_prefix("[Danh thiếp]")
                    .unwrap_or(card_text)
                    .trim();
                if !detail.is_empty() {
                    ui.add(egui::Label::new(RichText::new(detail).size(12.2).color(meta_col)).wrap());
                }
            });
        return None;
    }
    if card_text.starts_with("[Khảo sát]")
        || card_text.starts_with("[Bình chọn]")
        || card_text.starts_with("[Album]")
    {
        let title_tag = if card_text.starts_with("[Album]") {
            format!("{} {}", lucide::IMAGE, mt("Album ảnh", "Photo album"))
        } else {
            mt("📊 Bình chọn nhóm", "📊 Group poll").to_string()
        };
        let rest = card_text
            .split_once(']')
            .map(|(_, r)| r.trim())
            .unwrap_or(card_text);
        egui::Frame::none()
            .fill(pal.bg_elevated)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .rounding(Rounding::same(8.0))
            .inner_margin(Margin::symmetric(10.0, 7.0))
            .show(ui, |ui| {
                ui.set_max_width(max_text_width);
                ui.label(RichText::new(title_tag).size(13.0).color(text_col).strong());
                if !rest.is_empty() {
                    ui.add(egui::Label::new(RichText::new(rest).size(12.5).color(meta_col)).wrap());
                }
            });
        return None;
    }

    if let Some(oa_card) = extract_oa_card_view(msg) {
        render_oa_rich_card(
            ui,
            msg,
            &oa_card,
            pal,
            text_col,
            meta_col,
            max_text_width,
            sticker_textures,
            loading_stickers,
            failed_stickers,
        );
        return None;
    }

    let Some((caption, url, domain)) = extract_message_link_view(msg) else {
        let display_text = if let Some(stripped) = msg.text.strip_prefix("[Đã thu hồi] ") {
            stripped
        } else {
            &msg.text
        };
        let localized = localize_placeholder_display(display_text, ui_en());
        let shown = crate::chat::text_emoticons_to_emoji(&localized);
        let clicked = with_mention_names(msg, display_text, || {
            render_chat_markdown_block_opts(ui, &shown, text_col, pal, md.enabled, md.zalo_bold)
        });
        return clicked.map(|name| BubbleAction::OpenMentionProfile { name });
    };

    let link_col = pal.link_text;

    // Auto-enrich link metadata if title or thumbnail is missing/expired
    let needs_meta_enrich = msg.link_title.is_none()
        || msg.link_thumb.is_none()
        || msg
            .link_thumb
            .as_deref()
            .map(|th| {
                th.contains("zpcloud.zdn.vn")
                    && !sticker_textures.contains_key(&crate::gui::thumb_cache_key(th))
            })
            .unwrap_or(false);
    if msg.is_outgoing && needs_meta_enrich {
        let meta_key = format!("linkmeta_{}", crate::crypto::md5_hex(&url));
        if loading_stickers.insert(meta_key) {
            if let Some(tx) = WORKER_TX.get() {
                let _ = tx.send(WorkerCmd::ParseLinkPreview { url: url.clone() });
            }
        }
    }

    if !caption.is_empty() && caption != url {
        let cap_shown = crate::chat::text_emoticons_to_emoji(&caption);
        if let Some(name) = with_mention_names(msg, &caption, || {
            render_chat_markdown_block_opts(
                ui,
                &cap_shown,
                text_col,
                pal,
                md.enabled,
                md.zalo_bold,
            )
        }) {
            if body_action.is_none() {
                body_action = Some(BubbleAction::OpenMentionProfile { name });
            }
        }
        ui.add_space(4.0);
    }

    // 2. Optional compact thumbnail directly inside the bubble (no nested card box)
    if let Some(thumb_url) = msg.link_thumb.as_deref().filter(|u| !u.is_empty()) {
        let key = crate::gui::thumb_cache_key(thumb_url);
        let is_remote = thumb_url.starts_with("http://") || thumb_url.starts_with("https://");
        if is_remote {
            crate::gui::queue_sticker_fetch(
                sticker_textures,
                loading_stickers,
                failed_stickers,
                key.clone(),
                thumb_url.to_string(),
            );
        }
        let box_size = link_thumb_box_size(max_text_width);
        if let Some(tex) = sticker_textures.get(&key) {
            crate::gui::mark_texture_used(&key);
            let [tw, th] = tex.size();
            let img = egui::Image::new(tex)
                .uv(cover_uv_for(tw as f32, th as f32, box_size.x / box_size.y))
                .fit_to_exact_size(box_size)
                .maintain_aspect_ratio(false)
                .rounding(Rounding::same(6.0))
                .sense(Sense::click());
            if ui
                .add(img)
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(&url)
                .clicked()
            {
                let _ = open_external_url(&url);
            }
            ui.add_space(5.0);
        } else if is_remote && !failed_stickers.contains_key(&key) {
            let (rect, _) = ui.allocate_exact_size(box_size, Sense::hover());
            ui.painter()
                .rect_filled(rect, Rounding::same(6.0), text_col.linear_multiply(0.06));
            ui.add_space(5.0);
        }
    }

    // 3. Bold Title (exact Zalo PC style: no globe icon, no vertical accent bar, no nested border)
    let header_title = msg
        .link_title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty() && *t != domain)
        .unwrap_or_else(|| {
            url.strip_prefix("https://")
                .or_else(|| url.strip_prefix("http://"))
                .unwrap_or(&url)
        });
    let title_resp = ui
        .add(
            egui::Label::new(
                RichText::new(truncate_chars(header_title, 95))
                    .size(13.8)
                    .color(text_col)
                    .strong(),
            )
            .wrap()
            .sense(Sense::click()),
        )
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(&url);
    if title_resp.clicked() {
        let _ = open_external_url(&url);
    }

    // 4. Optional short description (only if concise and distinct)
    let desc_opt = msg
        .link_desc
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty() && *d != header_title && *d != url && caption.is_empty());
    if let Some(desc) = desc_opt {
        ui.add_space(2.0);
        let d_resp = ui
            .add(
                egui::Label::new(
                    RichText::new(truncate_chars(desc, 110))
                        .size(12.3)
                        .color(meta_col),
                )
                .wrap()
                .sense(Sense::click()),
            )
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(&url);
        if d_resp.clicked() {
            let _ = open_external_url(&url);
        }
    }

    // 5. URL rút gọn click được + domain (#111: trước đây chỉ hiện domain,
    //    user không thấy/không copy được link gốc).
    ui.add_space(2.5);
    let url_line = format!("{} · {}", clean_display_url(&url, 60), domain);
    let dom_resp = ui
        .add(
            egui::Label::new(RichText::new(&url_line).size(12.6).color(link_col))
                .wrap()
                .sense(Sense::click()),
        )
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(&url);
    if dom_resp.clicked() {
        let _ = open_external_url(&url);
    }
    dom_resp.context_menu(|ui| {
        style_context_menu(ui, pal, 164.0);
        if context_menu_item(
            ui,
            Some(lucide::COPY),
            mt("Sao chép liên kết", "Copy link"),
            pal,
            false,
        )
        .clicked()
        {
            ui.ctx().copy_text(url.clone());
            ui.close_menu();
        }
    });

    body_action
}

/// Returns true if `url` is a safe, externally openable HTTP(S) URL.
pub(crate) fn is_openable_oa_url(url: &str) -> bool {
    let trimmed = url.trim();
    trimmed.len() >= 10
        && (trimmed.starts_with("https://") || trimmed.starts_with("http://"))
}

/// Extract a renderable OA / MiniApp rich card from `msg`, skipping vanished or recalled messages.
pub(crate) fn extract_oa_card_view(msg: &ChatMessage) -> Option<crate::chat::OaRichCard> {
    let trimmed = msg.text.trim();
    if trimmed == crate::chat::VANISH_EXPIRED_TEXT || trimmed == "[Tin nhắn đã thu hồi]" {
        return None;
    }
    msg.effective_oa_card().filter(|c| !c.is_empty())
}

/// Returns true when the card carries a banner image either at top-level or on its leading header item.
pub(crate) fn oa_card_has_banner(card: &crate::chat::OaRichCard) -> bool {
    card.banner_thumb
        .as_deref()
        .is_some_and(is_openable_oa_url)
        || card
            .items
            .first()
            .filter(|it| it.is_header)
            .and_then(|it| it.thumb.as_deref())
            .is_some_and(is_openable_oa_url)
}

/// Compute a safe, responsive OA rich card content width for any viewport width (including `< 320px`).
pub(crate) fn compute_oa_card_width(
    max_text_width: f32,
    has_banner: bool,
    has_items: bool,
) -> f32 {
    if !max_text_width.is_finite() || max_text_width <= 0.0 {
        return 0.0;
    }
    let preferred = if has_banner || has_items {
        340.0_f32
    } else {
        300.0_f32
    };
    preferred.min(max_text_width)
}

/// Compute clamped banner dimensions preserving safe aspect ratios across wide and tall cover images.
pub(crate) fn compute_oa_banner_size(tw: usize, th: usize, card_width: f32) -> (f32, f32) {
    if !card_width.is_finite() || card_width <= 0.0 {
        return (0.0, 0.0);
    }
    let aspect = if tw > 0 && th > 0 {
        (th as f32 / tw as f32).clamp(0.38_f32, 0.72_f32)
    } else {
        0.52_f32
    };
    let h = (card_width * aspect).min(210.0_f32).max(0.0_f32);
    (card_width, h)
}

/// Resolve the primary openable URL for an OA card (card URL, header item URL, or first openable CTA).
pub(crate) fn resolve_oa_card_primary_url(card: &crate::chat::OaRichCard) -> Option<&str> {
    card.url
        .as_deref()
        .map(str::trim)
        .filter(|u| is_openable_oa_url(u))
        .or_else(|| {
            card.items
                .first()
                .filter(|it| it.is_header)
                .and_then(|it| it.url.as_deref())
                .map(str::trim)
                .filter(|u| is_openable_oa_url(u))
        })
        .or_else(|| {
            card.buttons
                .iter()
                .filter_map(|b| b.url.as_deref())
                .map(str::trim)
                .find(|u| is_openable_oa_url(u))
        })
}

/// Resolve the promoted header (`banner_thumb`, `title`, `description`, `skip_first_item`) so
/// `chat.list.action` header items render as a full-width cover without duplicating row 0.
pub(crate) fn resolve_oa_card_header<'a>(
    card: &'a crate::chat::OaRichCard,
) -> (Option<&'a str>, Option<&'a str>, Option<&'a str>, bool) {
    let top_banner = card
        .banner_thumb
        .as_deref()
        .map(str::trim)
        .filter(|u| is_openable_oa_url(u));
    let top_title = card.title.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let top_desc = card
        .description
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if let Some(first) = card.items.first().filter(|it| it.is_header) {
        let h_thumb = first
            .thumb
            .as_deref()
            .map(str::trim)
            .filter(|u| is_openable_oa_url(u));
        let h_title = Some(first.title.trim()).filter(|s| !s.is_empty());
        let h_desc = Some(first.description.trim()).filter(|s| !s.is_empty());
        let promote_or_dedup = top_title.is_none()
            || (top_title == h_title && (top_banner.is_none() || top_banner == h_thumb));
        if promote_or_dedup {
            return (
                top_banner.or(h_thumb),
                top_title.or(h_title),
                top_desc.or(h_desc),
                true,
            );
        }
    }

    (top_banner, top_title, top_desc, false)
}

fn oa_card_badge_label(card: &crate::chat::OaRichCard) -> Option<String> {
    if let Some(src) = card
        .source_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(truncate_chars(src, 36).into_owned());
    }
    match card.card_type.trim() {
        "miniapp" => Some("Zalo Mini App".to_string()),
        "webcontent" => {
            if card.banner_thumb.is_none()
                && card.title.is_none()
                && card.buttons.is_empty()
                && card.items.is_empty()
            {
                Some(mt("Nội dung Zalo OA", "Zalo OA content").to_string())
            } else {
                None
            }
        }
        "ecard" => Some(mt("Thiệp Zalo", "Zalo card").to_string()),
        _ => None,
    }
}

fn attach_url_copy_menu(resp: &egui::Response, url: &str) {
    let owned = url.to_string();
    resp.context_menu(|ui| {
        let menu_pal = if ui.visuals().dark_mode {
            ThemePalette::dark()
        } else {
            ThemePalette::light()
        };
        style_context_menu(ui, &menu_pal, 164.0);
        if context_menu_item(
            ui,
            Some(lucide::COPY),
            mt("Sao chép liên kết", "Copy link"),
            &menu_pal,
            false,
        )
        .clicked()
        {
            ui.ctx().copy_text(owned.clone());
            ui.close_menu();
        }
    });
}

fn render_oa_divider(ui: &mut egui::Ui, width: f32, pal: &ThemePalette) {
    if width <= 0.0 {
        return;
    }
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 1.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, Rounding::ZERO, pal.border.linear_multiply(0.75));
}

#[allow(clippy::too_many_arguments)]
fn render_oa_rich_card(
    ui: &mut egui::Ui,
    msg: &ChatMessage,
    card: &crate::chat::OaRichCard,
    pal: &ThemePalette,
    text_col: Color32,
    meta_col: Color32,
    max_text_width: f32,
    sticker_textures: &HashMap<String, TextureHandle>,
    loading_stickers: &mut HashSet<String>,
    failed_stickers: &HashMap<String, (u8, std::time::Instant)>,
) {
    let card_width = compute_oa_card_width(
        max_text_width,
        oa_card_has_banner(card),
        !card.items.is_empty(),
    );
    if card_width <= 1.0 {
        return;
    }
    let primary_url = resolve_oa_card_primary_url(card);
    if card.needs_zinstant_hydrate() {
        if let Some(z_url) = card.zinstant_html_url.as_deref() {
            crate::gui::queue_zinstant_fetch(
                loading_stickers,
                failed_stickers,
                msg.id.clone(),
                z_url.to_string(),
                card.clone(),
            );
        }
    }
    let (banner_url, title_opt, desc_opt, skip_first_item) = resolve_oa_card_header(card);
    let mut rendered_any_top = false;

    ui.set_max_width(card_width);

    if let Some(badge) = oa_card_badge_label(card) {
        let badge_col = if card.card_type == "miniapp" {
            pal.primary
        } else {
            meta_col
        };
        ui.label(RichText::new(badge).size(11.0).color(badge_col).strong());
        ui.add_space(4.0);
        rendered_any_top = true;
    }

    if let Some(b_url) = banner_url {
        let key = crate::gui::thumb_cache_key(b_url);
        crate::gui::queue_sticker_fetch(
            sticker_textures,
            loading_stickers,
            failed_stickers,
            key.clone(),
            b_url.to_string(),
        );
        if let Some(tex) = sticker_textures.get(&key) {
            crate::gui::mark_texture_used(&key);
            let [tw, th] = tex.size();
            if tw > 2 && th > 2 {
                let (bw, bh) = compute_oa_banner_size(tw, th, card_width);
                let sense = if primary_url.is_some() {
                    Sense::click()
                } else {
                    Sense::hover()
                };
                let img = egui::Image::new(tex)
                    .fit_to_exact_size(Vec2::new(bw, bh))
                    .maintain_aspect_ratio(false)
                    .uv(cover_uv_for(tw as f32, th as f32, bw / bh.max(1.0)))
                    .rounding(Rounding::same(8.0))
                    .sense(sense);
                let resp = ui.add(img);
                ui.painter().rect_stroke(
                    resp.rect,
                    Rounding::same(8.0),
                    Stroke::new(
                        1.0_f32,
                        if resp.hovered() && primary_url.is_some() {
                            pal.primary
                        } else {
                            pal.border.linear_multiply(0.8)
                        },
                    ),
                );
                if let Some(u) = primary_url {
                    let resp = resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(u);
                    if resp.clicked() {
                        let _ = open_external_url(u);
                    }
                    attach_url_copy_menu(&resp, u);
                }
                ui.add_space(6.0);
                rendered_any_top = true;
            }
        } else if !failed_stickers.contains_key(&key) {
            let ph_h = (card_width * 0.44_f32).min(128.0_f32).max(56.0_f32);
            let (rect, resp) = ui.allocate_exact_size(
                Vec2::new(card_width, ph_h),
                if primary_url.is_some() {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            ui.painter()
                .rect_filled(rect, Rounding::same(8.0), text_col.linear_multiply(0.05));
            ui.painter().rect_stroke(
                rect,
                Rounding::same(8.0),
                Stroke::new(0.8_f32, pal.border.linear_multiply(0.8)),
            );
            draw_icon_image(
                ui.painter(),
                rect.center(),
                22.0,
                text_col.linear_multiply(0.38),
            );
            if let Some(u) = primary_url {
                let resp = resp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(u);
                if resp.clicked() {
                    let _ = open_external_url(u);
                }
            }
            ui.add_space(6.0);
            rendered_any_top = true;
        }
    }

    let title_opt = title_opt.or_else(|| {
        Some(msg.text.trim())
            .filter(|s| !s.is_empty() && !s.starts_with('[') && Some(*s) != desc_opt)
    });

    if let Some(title) = title_opt {
        let title_widget = egui::Label::new(
            RichText::new(truncate_chars(title, 140))
                .size(14.0)
                .color(text_col)
                .strong(),
        )
        .wrap()
        .sense(if primary_url.is_some() {
            Sense::click()
        } else {
            Sense::hover()
        });
        let resp = ui.add(title_widget);
        if let Some(u) = primary_url {
            let resp = resp
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(u);
            if resp.clicked() {
                let _ = open_external_url(u);
            }
            attach_url_copy_menu(&resp, u);
        }
        rendered_any_top = true;
    }

    if let Some(desc) = desc_opt.filter(|d| Some(*d) != title_opt) {
        if title_opt.is_some() {
            ui.add_space(3.0);
        }
        let desc_widget = egui::Label::new(
            RichText::new(truncate_chars(desc, 900))
                .size(12.6)
                .color(meta_col),
        )
        .wrap()
        .sense(if primary_url.is_some() {
            Sense::click()
        } else {
            Sense::hover()
        });
        let resp = ui.add(desc_widget);
        if let Some(u) = primary_url {
            let resp = resp
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(u);
            if resp.clicked() {
                let _ = open_external_url(u);
            }
            attach_url_copy_menu(&resp, u);
        }
        rendered_any_top = true;
    }

    let list_items: &[crate::chat::OaCardItem] = if skip_first_item && !card.items.is_empty() {
        &card.items[1..]
    } else {
        &card.items[..]
    };

    for (item_idx, item) in list_items.iter().enumerate() {
        let item_title = item.title.trim();
        let item_desc = item.description.trim();
        let item_thumb = item
            .thumb
            .as_deref()
            .map(str::trim)
            .filter(|u| is_openable_oa_url(u));
        if item_title.is_empty() && item_desc.is_empty() && item_thumb.is_none() {
            continue;
        }
        if rendered_any_top || item_idx > 0 {
            ui.add_space(6.0);
            render_oa_divider(ui, card_width, pal);
            ui.add_space(6.0);
        }
        let item_url = item
            .url
            .as_deref()
            .map(str::trim)
            .filter(|u| is_openable_oa_url(u))
            .or(primary_url);

        let thumb_dim = 50.0_f32;
        let show_thumb_slot = item_thumb.is_some() && card_width >= 160.0;
        let text_col_w = if show_thumb_slot {
            (card_width - thumb_dim - 10.0).max(70.0)
        } else {
            card_width
        };

        let row_resp = ui.horizontal_top(|ui| {
            ui.set_width(card_width);
            ui.vertical(|ui| {
                ui.set_width(text_col_w);
                if !item_title.is_empty() {
                    let lbl = ui.add(
                        egui::Label::new(
                            RichText::new(truncate_chars(item_title, 110))
                                .size(13.0)
                                .color(text_col)
                                .strong(),
                        )
                        .wrap()
                        .sense(if item_url.is_some() {
                            Sense::click()
                        } else {
                            Sense::hover()
                        }),
                    );
                    if let Some(u) = item_url {
                        let lbl = lbl
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(u);
                        if lbl.clicked() {
                            let _ = open_external_url(u);
                        }
                        attach_url_copy_menu(&lbl, u);
                    }
                }
                if !item_desc.is_empty() && item_desc != item_title {
                    ui.add_space(2.0);
                    let dlbl = ui.add(
                        egui::Label::new(
                            RichText::new(truncate_chars(item_desc, 120))
                                .size(11.8)
                                .color(meta_col),
                        )
                        .wrap()
                        .sense(if item_url.is_some() {
                            Sense::click()
                        } else {
                            Sense::hover()
                        }),
                    );
                    if let Some(u) = item_url {
                        let dlbl = dlbl
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(u);
                        if dlbl.clicked() {
                            let _ = open_external_url(u);
                        }
                        attach_url_copy_menu(&dlbl, u);
                    }
                }
            });

            if show_thumb_slot {
                if let Some(t_url) = item_thumb {
                    let tkey = crate::gui::thumb_cache_key(t_url);
                    crate::gui::queue_sticker_fetch(
                        sticker_textures,
                        loading_stickers,
                        failed_stickers,
                        tkey.clone(),
                        t_url.to_string(),
                    );
                    if let Some(tex) = sticker_textures.get(&tkey) {
                        crate::gui::mark_texture_used(&tkey);
                        let [tw, th] = tex.size();
                        if tw > 2 && th > 2 {
                            let img = egui::Image::new(tex)
                                .fit_to_exact_size(Vec2::splat(thumb_dim))
                                .maintain_aspect_ratio(false)
                                .uv(cover_uv(tw as f32, th as f32))
                                .rounding(Rounding::same(6.0))
                                .sense(if item_url.is_some() {
                                    Sense::click()
                                } else {
                                    Sense::hover()
                                });
                            let r = ui.add(img);
                            if let Some(u) = item_url {
                                let r = r
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(u);
                                if r.clicked() {
                                    let _ = open_external_url(u);
                                }
                                attach_url_copy_menu(&r, u);
                            }
                        }
                    } else if !failed_stickers.contains_key(&tkey) {
                        let (r, resp) = ui.allocate_exact_size(
                            Vec2::splat(thumb_dim),
                            if item_url.is_some() {
                                Sense::click()
                            } else {
                                Sense::hover()
                            },
                        );
                        ui.painter().rect_filled(
                            r,
                            Rounding::same(6.0),
                            text_col.linear_multiply(0.06),
                        );
                        draw_icon_image(
                            ui.painter(),
                            r.center(),
                            16.0,
                            text_col.linear_multiply(0.35),
                        );
                        if let Some(u) = item_url {
                            let resp = resp
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(u);
                            if resp.clicked() {
                                let _ = open_external_url(u);
                            }
                        }
                    }
                }
            }
        });
        if let Some(u) = item_url {
            let row_click = ui.interact(
                row_resp.response.rect,
                Id::new(("oa_item", &msg.id, msg.ts, item_idx)),
                Sense::hover(),
            );
            if row_click.hovered() {
                ui.painter().rect_filled(
                    row_resp.response.rect.expand(2.0),
                    Rounding::same(6.0),
                    pal.primary.linear_multiply(0.06),
                );
            }
            let _ = u;
        }
        rendered_any_top = true;
    }

    let visible_buttons: Vec<&crate::chat::OaCardButton> = card
        .buttons
        .iter()
        .filter(|b| !b.label.trim().is_empty())
        .collect();
    if !visible_buttons.is_empty() {
        if rendered_any_top {
            ui.add_space(7.0);
            render_oa_divider(ui, card_width, pal);
            ui.add_space(7.0);
        }
        let compact_row = visible_buttons.len() <= 2
            && card_width >= 240.0
            && visible_buttons
                .iter()
                .all(|b| b.label.trim().chars().count() <= 18);
        if compact_row {
            let btn_w = if visible_buttons.len() == 1 {
                Some(card_width)
            } else {
                Some(((card_width - 6.0) * 0.5).max(80.0))
            };
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                for btn in &visible_buttons {
                    render_oa_action_button(ui, btn, primary_url, pal, btn_w);
                }
            });
        } else {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 5.0;
                for btn in &visible_buttons {
                    render_oa_action_button(ui, btn, primary_url, pal, Some(card_width));
                }
            });
        }
    } else if let Some(u) = primary_url {
        ui.add_space(5.0);
        let domain = extract_clean_domain(u);
        let dom_label = if domain.is_empty() {
            clean_display_url(u, 48)
        } else {
            format!("{} {}", lucide::EXTERNAL_LINK, domain)
        };
        let resp = ui
            .add(
                egui::Label::new(RichText::new(dom_label).size(12.0).color(pal.link_text))
                    .wrap()
                    .sense(Sense::click()),
            )
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(u);
        if resp.clicked() {
            let _ = open_external_url(u);
        }
        attach_url_copy_menu(&resp, u);
    }
}

fn render_oa_action_button(
    ui: &mut egui::Ui,
    btn: &crate::chat::OaCardButton,
    fallback_url: Option<&str>,
    pal: &ThemePalette,
    full_width: Option<f32>,
) {
    let label = truncate_chars(btn.label.trim(), 42);
    let target_url = btn
        .url
        .as_deref()
        .map(str::trim)
        .filter(|u| is_openable_oa_url(u))
        .or_else(|| {
            if btn
                .action
                .as_deref()
                .is_some_and(|a| a.eq_ignore_ascii_case("oa.open.url"))
            {
                fallback_url
            } else {
                None
            }
        });

    let (fill, stroke_col, txt_col) = if target_url.is_some() {
        (
            pal.primary,
            pal.primary_hover.gamma_multiply(0.35),
            pal.primary_fg,
        )
    } else {
        (pal.bg_elevated, pal.border, pal.text_muted)
    };
    let mut widget = egui::Button::new(RichText::new(label.as_ref()).size(12.4).color(txt_col).strong())
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, stroke_col))
        .rounding(Rounding::same(7.0));
    if let Some(w) = full_width {
        widget = widget.min_size(Vec2::new(w, 28.0));
    } else {
        widget = widget.min_size(Vec2::new(72.0, 28.0));
    }
    let resp = ui.add(widget);
    if let Some(u) = target_url {
        let resp = resp
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(u);
        if resp.clicked() {
            let _ = open_external_url(u);
        }
        attach_url_copy_menu(&resp, u);
    } else {
        let tip = btn
            .action
            .as_deref()
            .filter(|a| !a.trim().is_empty())
            .map(|a| {
                if ui_en() {
                    format!("Zalo OA action ({a}) — no direct web link")
                } else {
                    format!("Thao tác Zalo OA ({a}) — không có liên kết web trực tiếp")
                }
            })
            .unwrap_or_else(|| {
                mt(
                    "Thao tác Zalo OA — không có liên kết web trực tiếp",
                    "Zalo OA action — no direct web link",
                )
                .to_string()
            });
        resp.on_hover_text(tip);
    }
}

/// Classified attachment kind for the file/video/voice/doc bubble (#74 follow-up).
/// Pure filename + `link_src`/text-prefix heuristics; unknown extensions stay `GenericFile`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AttachmentKind {
    Image,
    Video,
    Voice,
    Audio,
    Pdf,
    Word,
    Excel,
    PowerPoint,
    Archive,
    Text,
    GenericFile,
}

pub(super) fn classify_attachment(msg: &crate::chat::ChatMessage) -> Option<AttachmentKind> {
    if !is_zalo_file_or_video_message(msg) {
        return None;
    }
    let trimmed = strip_recall_prefix(&msg.text);
    let is_video = msg.kind == crate::message_model::MessageKind::Video
        || msg.link_src.as_deref() == Some("Video Zalo")
        || trimmed.starts_with("[Video]")
        || msg.link_url.as_deref().is_some_and(|u| {
            let l = u.to_ascii_lowercase();
            l.contains("video") || l.contains(".dlmd.me")
        });
    if is_video {
        return Some(AttachmentKind::Video);
    }
    if msg.kind == crate::message_model::MessageKind::Voice
        || trimmed.starts_with("[Tin nhắn thoại]")
    {
        return Some(AttachmentKind::Voice);
    }
    let name = crate::chat::resolve_attachment_file_name(
        msg.link_title.as_deref(),
        trimmed,
        msg.link_url.as_deref().unwrap_or_default(),
    );
    let ext = crate::chat::attachment_file_extension(&name);
    if ext.is_empty() {
        return Some(AttachmentKind::GenericFile);
    }
    if crate::chat::is_video_file_extension(&ext) {
        return Some(AttachmentKind::Video);
    }
    Some(match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" | "jfif" | "tif" | "tiff"
        | "tga" | "qoi" | "pnm" | "avif" | "heic" | "heif" | "jxl" => AttachmentKind::Image,
        "amr" | "awb" | "opus" => AttachmentKind::Voice,
        "mp3" | "m4a" | "wav" | "ogg" | "flac" | "aac" => AttachmentKind::Audio,
        "pdf" => AttachmentKind::Pdf,
        "doc" | "docx" | "odt" | "rtf" => AttachmentKind::Word,
        "xls" | "xlsx" | "csv" | "ods" => AttachmentKind::Excel,
        "ppt" | "pptx" | "odp" | "key" => AttachmentKind::PowerPoint,
        "zip" | "rar" | "7z" | "tar" | "gz" => AttachmentKind::Archive,
        "txt" | "md" | "log" => AttachmentKind::Text,
        _ => AttachmentKind::GenericFile,
    })
}

pub(super) fn attachment_kind_label(kind: AttachmentKind) -> (&'static str, &'static str) {
    attachment_kind_label_lang(kind, ui_en())
}

fn attachment_kind_label_lang(kind: AttachmentKind, en: bool) -> (&'static str, &'static str) {
    match kind {
        AttachmentKind::Image => (
            crate::gui::lucide::IMAGE,
            crate::gui::theme::tr(en, "Hình ảnh", "Image"),
        ),
        AttachmentKind::Video => (crate::gui::lucide::FILM, "Video"),
        AttachmentKind::Voice => (
            crate::gui::lucide::MIC,
            crate::gui::theme::tr(en, "Tin nhắn thoại", "Voice message"),
        ),
        AttachmentKind::Audio => (
            crate::gui::lucide::MIC,
            crate::gui::theme::tr(en, "Âm thanh", "Audio"),
        ),
        AttachmentKind::Pdf => (
            crate::gui::lucide::FILE_TEXT,
            crate::gui::theme::tr(en, "Tài liệu PDF", "PDF document"),
        ),
        AttachmentKind::Word => (
            crate::gui::lucide::FILE_TEXT,
            crate::gui::theme::tr(en, "Tài liệu Word", "Word document"),
        ),
        AttachmentKind::Excel => (
            crate::gui::lucide::FILE_TEXT,
            crate::gui::theme::tr(en, "Bảng tính Excel", "Excel spreadsheet"),
        ),
        AttachmentKind::PowerPoint => (
            crate::gui::lucide::FILE_TEXT,
            crate::gui::theme::tr(en, "Bài thuyết trình", "Presentation"),
        ),
        AttachmentKind::Archive => (
            crate::gui::lucide::FILE_TEXT,
            crate::gui::theme::tr(en, "Tập tin nén", "Archive"),
        ),
        AttachmentKind::Text => (
            crate::gui::lucide::FILE_TEXT,
            crate::gui::theme::tr(en, "Tập tin văn bản", "Text file"),
        ),
        AttachmentKind::GenericFile => (
            crate::gui::lucide::PAPERCLIP,
            crate::gui::theme::tr(en, "Tập tin", "File"),
        ),
    }
}

/// Cache key for a video-bubble thumbnail derived from the attachment URL.
pub(super) fn video_thumb_key(url: &str) -> String {
    format!("vid_{}", crate::crypto::md5_hex(url))
}
/// Render one classified attachment bubble: video w/ thumbnail, voice w/ play, doc/file card.
#[allow(clippy::too_many_arguments)]
fn render_attachment_card(
    ui: &mut egui::Ui,
    msg: &ChatMessage,
    kind: AttachmentKind,
    file_name: &str,
    text_col: Color32,
    pal: &ThemePalette,
    max_text_width: f32,
    sticker_textures: &HashMap<String, TextureHandle>,
    loading_stickers: &mut HashSet<String>,
    failed_stickers: &HashMap<String, (u8, std::time::Instant)>,
    preview: Option<&str>,
    preview_loading: bool,
    preview_error: Option<&str>,
) -> Option<BubbleAction> {
    match kind {
        AttachmentKind::Image => render_image_file_card(
            ui,
            msg,
            file_name,
            text_col,
            pal,
            max_text_width,
            sticker_textures,
            loading_stickers,
            failed_stickers,
            preview,
            preview_loading,
            preview_error,
        ),
        AttachmentKind::Video => render_video_card(
            ui,
            msg,
            file_name,
            text_col,
            pal,
            max_text_width,
            sticker_textures,
            loading_stickers,
            failed_stickers,
        ),
        AttachmentKind::Voice | AttachmentKind::Audio => {
            render_voice_card(ui, msg, kind, file_name, text_col, pal, max_text_width)
        }
        _ => render_doc_card(
            ui,
            msg,
            kind,
            file_name,
            text_col,
            pal,
            preview,
            preview_loading,
            preview_error,
        ),
    }
}

/// Image sent as a file attachment (`chat.file` / `Tập tin · JPG/PNG/WebP/...`):
/// fetches and renders an inline preview thumbnail clickable to open `ImageViewerModal`,
/// keeping filename + `Mở` / `Lưu về máy` controls, and falls back to `render_doc_card`.
#[allow(clippy::too_many_arguments)]
fn render_image_file_card(
    ui: &mut egui::Ui,
    msg: &ChatMessage,
    file_name: &str,
    text_col: Color32,
    pal: &ThemePalette,
    max_text_width: f32,
    sticker_textures: &HashMap<String, TextureHandle>,
    loading_stickers: &mut HashSet<String>,
    failed_stickers: &HashMap<String, (u8, std::time::Instant)>,
    preview: Option<&str>,
    preview_loading: bool,
    preview_error: Option<&str>,
) -> Option<BubbleAction> {
    let preview_url = msg
        .link_thumb
        .as_deref()
        .filter(|u| !u.is_empty() && !u.to_ascii_lowercase().contains("/renewmedia"))
        .or_else(|| {
            msg.link_url
                .as_deref()
                .filter(|u| !u.is_empty() && !u.to_ascii_lowercase().contains("/renewmedia"))
        });

    if let Some(url) = preview_url {
        let key = crate::gui::thumb_cache_key(url);
        crate::gui::queue_sticker_fetch(
            sticker_textures,
            loading_stickers,
            failed_stickers,
            key.clone(),
            url.to_string(),
        );
        let tex = sticker_textures.get(&key).filter(|t| {
            let [tw, th] = t.size();
            tw > 2 && th > 2
        });
        if tex.is_some() {
            crate::gui::mark_texture_used(&key);
        }
        let loading = !sticker_textures.contains_key(&key) && !failed_stickers.contains_key(&key);
        if tex.is_some() || loading {
            let (thumb_w, thumb_h) = image_file_preview_size(max_text_width);
            let full_url = msg
                .link_url
                .as_deref()
                .filter(|u| !u.is_empty() && !u.to_ascii_lowercase().contains("/renewmedia"))
                .unwrap_or(url)
                .to_string();
            let mut action = None;
            let avail_w = ui.available_width();
            let left_offset = ((avail_w - thumb_w) * 0.5).max(0.0);
            let img_resp = ui
                .horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    if left_offset > 0.0 {
                        ui.add_space(left_offset);
                    }
                    let ppp = ui.ctx().pixels_per_point().max(1.0);
                    let size = Vec2::new(thumb_w, thumb_h);
                    match tex {
                        Some(base_tex) => {
                            let (render_tex, _) = resolve_crisp_display_texture(
                                &key,
                                base_tex,
                                &full_url,
                                thumb_w * ppp,
                                thumb_h * ppp,
                                sticker_textures,
                                loading_stickers,
                                failed_stickers,
                            );
                            let [tw, th] = render_tex.size();
                            ui.add(
                                egui::Image::new(render_tex)
                                    .uv(cover_uv_for(tw as f32, th as f32, thumb_w / thumb_h))
                                    .fit_to_exact_size(size)
                                    .maintain_aspect_ratio(false)
                                    .rounding(Rounding::same(8.0))
                                    .sense(Sense::click()),
                            )
                        }
                        None => {
                            let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                            ui.painter().rect_filled(
                                rect,
                                Rounding::same(8.0),
                                text_col.linear_multiply(0.06),
                            );
                            draw_icon_image(
                                ui.painter(),
                                rect.center(),
                                22.0,
                                text_col.linear_multiply(0.4),
                            );
                            resp
                        }
                    }
                })
                .inner
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(mt("Bấm để phóng to ảnh", "Click to zoom photo"));
                ui.painter().rect_stroke(
                    img_resp.rect,
                    Rounding::same(8.0),
                    Stroke::new(1.0_f32, pal.border),
                );
                if img_resp.clicked() {
                    action = Some(BubbleAction::OpenImagePopup {
                        tex_key: key.clone(),
                        full_url: full_url.clone(),
                        title: file_name.to_string(),
                        sender: msg.sender.clone(),
                        time: msg.time.clone(),
                    });
                }
                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(truncate_chars(file_name, 42))
                            .size(12.5)
                            .color(text_col)
                            .strong(),
                    )
                    .truncate(),
                )
                .on_hover_text(file_name);
                let ext = file_name
                    .rsplit('.')
                    .next()
                    .filter(|_| file_name.contains('.'))
                    .unwrap_or_default()
                    .to_ascii_uppercase();
                let meta = if ext.is_empty() {
                    mt("Hình ảnh", "Image").to_string()
                } else {
                    format!("{} · {ext}", mt("Hình ảnh", "Image"))
                };
                ui.label(
                    RichText::new(meta)
                        .size(11.0)
                        .color(text_col.linear_multiply(0.7)),
                );
                ui.add_space(6.0);
                let secondary_btn_fill = if pal.is_dark {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 14)
                } else {
                    pal.bg_elevated
                };
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 0.0);
                    let open_resp = ui
                        .add(
                            egui::Button::new(
                                RichText::new(mt("Mở", "Open"))
                                    .size(12.0)
                                    .color(Color32::WHITE)
                                    .strong(),
                            )
                            .fill(pal.primary)
                            .stroke(Stroke::NONE)
                            .rounding(Rounding::same(6.0))
                            .min_size(Vec2::new(64.0, 28.0)),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(mt(
                            "Xem ảnh phóng to trong ứng dụng",
                            "View full-size photo in app",
                        ));
                    if open_resp.clicked() {
                        action = Some(BubbleAction::OpenImagePopup {
                            tex_key: key,
                            full_url,
                            title: file_name.to_string(),
                            sender: msg.sender.clone(),
                            time: msg.time.clone(),
                        });
                    }
                    let save_resp = ui
                        .add(
                            egui::Button::new(
                                RichText::new(mt("Lưu về máy", "Save"))
                                    .size(12.0)
                                    .color(text_col),
                            )
                            .fill(secondary_btn_fill)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .rounding(Rounding::same(6.0))
                            .min_size(Vec2::new(98.0, 28.0)),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(mt(
                            "Tải ảnh về máy (thư mục Downloads)",
                            "Save photo to device (Downloads folder)",
                        ));
                    if save_resp.clicked() {
                        if let Some(dl_url) = msg.link_url.as_deref().filter(|u| !u.is_empty()) {
                            action = Some(BubbleAction::SaveMedia {
                                url: dl_url.to_string(),
                                file_name: file_name.to_string(),
                            });
                        }
                    }
                });
                return action;
        }
    }

    render_doc_card(
        ui,
        msg,
        AttachmentKind::Image,
        file_name,
        text_col,
        pal,
        preview,
        preview_loading,
        preview_error,
    )
}

pub fn compute_video_thumb_size(tw: usize, th: usize, max_text_width: f32) -> (f32, f32) {
    let src = Vec2::new((tw.max(1)) as f32, (th.max(1)) as f32);
    let (max_w, max_h) = if src.y > src.x {
        (max_text_width.max(24.0).min(220.0), 260.0_f32)
    } else {
        (max_text_width.max(24.0).min(280.0), 180.0_f32)
    };
    let (sz, _) = crate::gui::layout::fit_media_preserving_aspect(src, max_w, max_h, 48.0, true);
    (sz.x, sz.y)
}

/// Round download button over the top-right corner of a photo or video, shown while the
/// pointer is over `media_rect`. Registered after the media widget so it wins the click.
/// Returns `true` when it was clicked.
fn media_save_overlay(ui: &mut egui::Ui, media_rect: Rect, id: Id) -> bool {
    if !ui.rect_contains_pointer(media_rect) {
        return false;
    }
    let size = (media_rect.width().min(media_rect.height()) * 0.4).clamp(18.0, 30.0);
    let btn = Rect::from_min_size(
        Pos2::new(media_rect.right() - size - 6.0, media_rect.top() + 6.0),
        Vec2::splat(size),
    );
    let resp = ui
        .interact(btn, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(mt(
            "Tải về máy (thư mục Downloads)",
            "Save to device (Downloads folder)",
        ));
    let alpha = if resp.hovered() { 240 } else { 190 };
    ui.painter().circle_filled(
        btn.center(),
        size * 0.5,
        Color32::from_rgba_unmultiplied(15, 23, 42, alpha),
    );
    draw_lucide_icon(
        ui.painter(),
        btn.center(),
        lucide::DOWNLOAD,
        size * 0.55,
        Color32::WHITE,
    );
    resp.clicked()
}

/// Video thumbnail with a play overlay and the title below. With `tex` `None` it draws an
/// empty box of the declared video size, holding the space until the thumbnail loads.
pub(super) fn render_video_thumb_block(
    ui: &mut egui::Ui,
    tex: Option<&TextureHandle>,
    key: &str,
    msg: &ChatMessage,
    title_str: &str,
    text_col: Color32,
    max_text_width: f32,
) -> Option<BubbleAction> {
    let tex_size = tex.map(|t| t.size());
    if tex_size.is_some_and(|[tw, th]| tw <= 2 || th <= 2) {
        return None;
    }
    let src = media_source_size(msg, tex_size)?;
    let (thumb_w, img_h) = compute_video_thumb_size(src.x as usize, src.y as usize, max_text_width);
    let size = Vec2::new(thumb_w, img_h);
    let img_resp = match tex {
        Some(tex) => {
            let [tw, th] = tex.size();
            let target_aspect = (size.x / size.y.max(1.0)).max(0.01);
            ui.add(
                egui::Image::new(tex)
                    .fit_to_exact_size(size)
                    .uv(cover_uv_for(tw as f32, th as f32, target_aspect))
                    .maintain_aspect_ratio(false)
                    .rounding(Rounding::same(8.0))
                    .sense(Sense::click()),
            )
        }
        None => {
            let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
            ui.painter()
                .rect_filled(rect, Rounding::same(8.0), text_col.linear_multiply(0.06));
            resp
        }
    }
    .on_hover_cursor(CursorIcon::PointingHand)
    .on_hover_text(mt("Bấm để xem video", "Click to watch video"));
    let pill_r = egui::Rect::from_center_size(img_resp.rect.center(), Vec2::new(46.0, 46.0));
    ui.painter()
        .circle_filled(pill_r.center(), 23.0, Color32::from_black_alpha(140));
    draw_icon_play(
        ui.painter(),
        pill_r.center() + Vec2::new(2.0, 0.0),
        20.0,
        Color32::WHITE,
    );
    let save_clicked =
        media_save_overlay(ui, img_resp.rect, Id::new(("video_save", &msg.id, msg.ts)));
    ui.add_space(4.0);
    ui.label(
        RichText::new(truncate_chars(title_str, 60))
            .size(12.5)
            .color(text_col),
    );
    if save_clicked {
        if let Some(url) = msg.link_url.as_deref().filter(|u| !u.is_empty()) {
            return Some(BubbleAction::SaveMedia {
                url: url.to_string(),
                file_name: title_str.to_string(),
            });
        }
    }
    if img_resp.clicked() {
        if let Some(url) = msg.link_url.as_deref().filter(|u| !u.is_empty()) {
            return Some(BubbleAction::OpenVideoPlayer {
                url: url.to_string(),
                title: title_str.to_string(),
                sender: msg.sender.clone(),
                time: msg.time.clone(),
                thumb_key: Some(key.to_string()),
            });
        }
    }
    None
}

/// Video bubble: inline thumbnail (Zalo `link_thumb`, photo CDN, or ffmpeg frame) + play overlay.
/// Missing ffmpeg or missing thumbnail falls back to the plain clickable card, never a crash.
#[allow(clippy::too_many_arguments)]
fn render_video_card(
    ui: &mut egui::Ui,
    msg: &ChatMessage,
    file_name: &str,
    text_col: Color32,
    pal: &ThemePalette,
    max_text_width: f32,
    sticker_textures: &HashMap<String, TextureHandle>,
    loading_stickers: &mut HashSet<String>,
    failed_stickers: &HashMap<String, (u8, std::time::Instant)>,
) -> Option<BubbleAction> {
    let raw_title = msg
        .link_title
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(file_name);
    let title_str = if raw_title.len() > 20 && !raw_title.contains(' ') && !raw_title.contains('.') {
        "Video".to_string()
    } else {
        raw_title.to_string()
    };
    let thumb_url = msg
        .link_thumb
        .as_deref()
        .filter(|u| {
            !u.is_empty()
                && (u.starts_with("http://") || u.starts_with("https://"))
                && !u.to_ascii_lowercase().contains("/renewmedia")
        })
        .or_else(|| {
            msg.link_url
                .as_deref()
                .filter(|u| !u.is_empty() && crate::chat::is_zalo_photo_cdn_url(u))
        });
    if let Some(thumb_url) = thumb_url {
        let key = crate::gui::thumb_cache_key(thumb_url);
        crate::gui::queue_sticker_fetch(
            sticker_textures,
            loading_stickers,
            failed_stickers,
            key.clone(),
            thumb_url.to_string(),
        );
        let tex = sticker_textures.get(&key);
        if tex.is_some() {
            crate::gui::mark_texture_used(&key);
        }
        if tex.is_some() || (msg.media_size.is_some() && !failed_stickers.contains_key(&key)) {
            return render_video_thumb_block(
                ui,
                tex,
                &key,
                msg,
                &title_str,
                text_col,
                max_text_width,
            );
        }
    }
    if let Some(url) = msg.link_url.as_deref().filter(|u| !u.is_empty()) {
        let key = video_thumb_key(url);
        if !sticker_textures.contains_key(&key)
            && !failed_stickers.contains_key(&key)
            && loading_stickers.insert(key.clone())
        {
            if let Some(tx) = WORKER_TX.get() {
                let _ = tx.send(WorkerCmd::FetchVideoThumbnail {
                    key: key.clone(),
                    url: url.to_string(),
                });
            }
        }
        let tex = sticker_textures.get(&key);
        if tex.is_some() {
            crate::gui::mark_texture_used(&key);
        }
        if tex.is_some()
            || (msg.media_size.is_some()
                && loading_stickers.contains(&key)
                && !failed_stickers.contains_key(&key))
        {
            return render_video_thumb_block(
                ui,
                tex,
                &key,
                msg,
                &title_str,
                text_col,
                max_text_width,
            );
        }
    }
    render_video_fallback_card(ui, msg, &title_str, file_name, text_col, pal)
}

fn render_video_fallback_card(
    ui: &mut egui::Ui,
    msg: &ChatMessage,
    title_str: &str,
    _file_name: &str,
    text_col: Color32,
    pal: &ThemePalette,
) -> Option<BubbleAction> {
    let link_col = if pal.is_dark {
        Color32::from_rgb(97, 175, 239)
    } else {
        pal.primary
    };
    let (icon, kind_label) = attachment_kind_label(AttachmentKind::Video);
    ui.label(
        RichText::new(format!("{icon}  {}", truncate_chars(title_str, 48)))
            .size(13.8)
            .color(text_col)
            .strong(),
    );
    ui.add_space(2.0);
    let sub_resp = ui
        .add(
            egui::Label::new(
                RichText::new(format!(
                    "{kind_label} · {}",
                    mt("Bấm để xem", "Click to watch")
                ))
                .size(12.5)
                .color(link_col),
            )
            .sense(Sense::click()),
        )
        .on_hover_cursor(CursorIcon::PointingHand);
    if sub_resp.clicked() {
        if let Some(url) = msg.link_url.as_deref().filter(|u| !u.is_empty()) {
            return Some(BubbleAction::OpenVideoPlayer {
                url: url.to_string(),
                title: title_str.to_string(),
                sender: msg.sender.clone(),
                time: msg.time.clone(),
                thumb_key: None,
            });
        }
    }
    None
}

/// Voice bubble: play button + duration. Playback downloads bytes on the worker
/// then opens them in the OS default player (no new audio dep).
fn render_voice_card(
    ui: &mut egui::Ui,
    msg: &ChatMessage,
    kind: AttachmentKind,
    file_name: &str,
    text_col: Color32,
    pal: &ThemePalette,
    max_text_width: f32,
) -> Option<BubbleAction> {
    let (icon, kind_label) = attachment_kind_label(kind);
    let duration = voice_duration_secs(msg);
    let mut action = None;
    ui.horizontal(|ui| {
        let play_resp = ui
            .add(
                egui::Button::new("")
                    .min_size(Vec2::new(34.0, 34.0))
                    .rounding(Rounding::same(17.0))
                    .fill(pal.primary),
            )
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(mt(
                "Bấm để nghe tin nhắn thoại",
                "Click to play voice message",
            ));
        draw_icon_play(
            ui.painter(),
            play_resp.rect.center() + Vec2::new(1.5, 0.0),
            15.0,
            pal.primary_fg,
        );
        if play_resp.clicked() {
            if let Some(url) = msg.link_url.as_deref().filter(|u| !u.is_empty()) {
                action = Some(BubbleAction::PlayVoice {
                    url: url.to_string(),
                    file_name: file_name.to_string(),
                    msg_id: msg.id.clone(),
                });
            }
        }
        ui.vertical(|ui| {
            ui.label(
                RichText::new(format!("{icon}  {kind_label}"))
                    .size(12.8)
                    .color(text_col)
                    .strong(),
            );
            // Vector waveform bars deterministically seeded by message id
            let wave_w = (max_text_width - 52.0).clamp(56.0, 148.0);
            let bar_count = ((wave_w / 5.0) as usize).clamp(8, 24);
            let (wave_rect, _) = ui.allocate_exact_size(Vec2::new(wave_w, 16.0), Sense::hover());
            let mut seed = msg
                .id
                .bytes()
                .fold(0x9E37_79B9_7F4A_7C15_u64, |acc, b| acc.rotate_left(5) ^ (b as u64));
            for i in 0..bar_count {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                let amp = 0.25 + ((seed >> 48) as f32 / 65535.0) * 0.72;
                let bh = (14.0 * amp).max(3.5);
                let bx = wave_rect.left() + (i as f32) * 5.0 + 1.5;
                if bx + 2.5 <= wave_rect.right() {
                    let bar_r = Rect::from_center_size(
                        Pos2::new(bx, wave_rect.center().y),
                        Vec2::new(2.5, bh),
                    );
                    ui.painter().rect_filled(bar_r, Rounding::same(1.2), pal.primary);
                }
            }
            ui.label(
                RichText::new(format_duration_mmss(duration))
                    .size(11.5)
                    .color(text_col.linear_multiply(0.75)),
            );
        });
    });
    action
}

/// File/doc bubble: per-type icon + name + meta line + "Mở"/"Lưu về máy" buttons.
/// PDF first-page render was evaluated and deliberately skipped: no pdf-render dep exists
/// in the tree and adding a heavy renderer for a thumbnail is not worth it, so PDF/office
/// files get a classified card + open-outside instead. Preview text (when extracted)
/// renders inline below the buttons.
/// Extensions whose text can be extracted in-app (matches `doc_preview::extract_text`).
pub(super) fn previewable_ext(file_name: &str) -> bool {
    matches!(
        crate::chat::attachment_file_extension(file_name).as_str(),
        "pdf"
            | "doc"
            | "docx"
            | "xls"
            | "xlsx"
            | "xlsm"
            | "xlsb"
            | "ods"
            | "ppt"
            | "pptx"
            | "txt"
            | "csv"
            | "tsv"
            | "md"
            | "log"
            | "json"
            | "xml"
            | "yaml"
            | "yml"
            | "ini"
            | "toml"
            | "rtf"
    )
}

static UI_FRAME_TIME_BITS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
static ATTACHMENT_CACHE_GEN: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(1);

#[derive(Clone)]
struct CachedLocalAttachment {
    gen: u64,
    cached_at: f64,
    local_path_prop: String,
    expected_len: Option<u64>,
    resolved: Option<(std::path::PathBuf, Option<u64>)>,
}

#[derive(Clone, Copy)]
struct CachedNonEmptyFile {
    gen: u64,
    cached_at: f64,
    nonempty: bool,
}

thread_local! {
    static LOCAL_ATTACHMENT_CACHE: std::cell::RefCell<HashMap<String, CachedLocalAttachment>> =
        std::cell::RefCell::new(HashMap::new());
    static NONEMPTY_FILE_CACHE: std::cell::RefCell<HashMap<std::path::PathBuf, CachedNonEmptyFile>> =
        std::cell::RefCell::new(HashMap::new());
}

/// Records the current egui frame timestamp so disk-existence caches avoid OS calls across frames.
pub(crate) fn set_ui_frame_time(now_secs: f64) {
    UI_FRAME_TIME_BITS.store(now_secs.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

fn current_ui_frame_time() -> f64 {
    f64::from_bits(UI_FRAME_TIME_BITS.load(std::sync::atomic::Ordering::Relaxed))
}

/// Invalidates cached attachment file lookups immediately after downloads or migrations complete.
pub(crate) fn invalidate_local_attachment_cache() {
    ATTACHMENT_CACHE_GEN.fetch_add(1, std::sync::atomic::Ordering::Release);
}

fn resolve_local_attachment_uncached(
    msg: &ChatMessage,
    file_name: &str,
    uin: &str,
) -> Option<(std::path::PathBuf, Option<u64>)> {
    if let Some(lp) = msg
        .local_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let p = std::path::PathBuf::from(lp);
        if let Ok(meta) = std::fs::metadata(&p) {
            if meta.is_file() {
                return Some((p, Some(meta.len())));
            }
        }
    }
    let clean_name = crate::chat::resolve_attachment_file_name(Some(file_name), file_name, "");
    if clean_name == "tap_tin_zalo" || clean_name.is_empty() {
        return None;
    }
    let cat = crate::storage_manager::MediaCategory::from_filename(&clean_name);
    let candidate = crate::storage_manager::media_account_dir(uin)
        .join(cat.folder_name())
        .join(&clean_name);
    let meta = std::fs::metadata(&candidate).ok()?;
    if !meta.is_file() {
        return None;
    }
    let len = meta.len();
    if let Some(expected_len) = msg.file_size {
        if len != expected_len {
            return None;
        }
    }
    Some((candidate, Some(len)))
}

fn resolve_local_attachment_with_size(
    msg: &ChatMessage,
    file_name: &str,
) -> Option<(std::path::PathBuf, Option<u64>)> {
    let uin = crate::account_manager::active_uin();
    let now = current_ui_frame_time();
    if now <= 0.0 || !now.is_finite() {
        return resolve_local_attachment_uncached(msg, file_name, &uin);
    }

    let gen = ATTACHMENT_CACHE_GEN.load(std::sync::atomic::Ordering::Acquire);
    let lp_prop = msg.local_path.as_deref().unwrap_or("").trim();
    let key = format!("{uin}\0{}\0{file_name}", msg.id);
    if let Some(hit) = LOCAL_ATTACHMENT_CACHE.with(|cell| {
        let map = cell.borrow();
        let entry = map.get(&key)?;
        if entry.gen == gen
            && (now - entry.cached_at) >= 0.0
            && (now - entry.cached_at) < 3.0
            && entry.local_path_prop == lp_prop
            && entry.expected_len == msg.file_size
        {
            Some(entry.resolved.clone())
        } else {
            None
        }
    }) {
        return hit;
    }

    let resolved = resolve_local_attachment_uncached(msg, file_name, &uin);
    LOCAL_ATTACHMENT_CACHE.with(|cell| {
        let mut map = cell.borrow_mut();
        if map.len() > 2048 {
            map.clear();
        }
        map.insert(
            key,
            CachedLocalAttachment {
                gen,
                cached_at: now,
                local_path_prop: lp_prop.to_string(),
                expected_len: msg.file_size,
                resolved: resolved.clone(),
            },
        );
    });
    resolved
}

/// Checks whether a local media cache file exists and is non-empty, using the short UI TTL cache.
pub(crate) fn cached_file_is_nonempty(path: &std::path::Path) -> bool {
    let now = current_ui_frame_time();
    let gen = ATTACHMENT_CACHE_GEN.load(std::sync::atomic::Ordering::Acquire);
    if now > 0.0 && now.is_finite() {
        if let Some(hit) = NONEMPTY_FILE_CACHE.with(|cell| {
            let map = cell.borrow();
            let entry = map.get(path)?;
            if entry.gen == gen && (now - entry.cached_at) >= 0.0 && (now - entry.cached_at) < 3.0
            {
                Some(entry.nonempty)
            } else {
                None
            }
        }) {
            return hit;
        }
    }

    let nonempty = std::fs::metadata(path)
        .map(|m| m.is_file() && m.len() > 0)
        .unwrap_or(false);
    if now > 0.0 && now.is_finite() {
        NONEMPTY_FILE_CACHE.with(|cell| {
            let mut map = cell.borrow_mut();
            if map.len() > 1024 {
                map.clear();
            }
            map.insert(
                path.to_path_buf(),
                CachedNonEmptyFile {
                    gen,
                    cached_at: now,
                    nonempty,
                },
            );
        });
    }
    nonempty
}

/// Resolve an existing local file on disk for an attachment message: either the explicit
/// `msg.local_path` from sending/downloading, or the per-account media category directory.
pub(super) fn resolve_local_attachment_file(
    msg: &ChatMessage,
    file_name: &str,
) -> Option<std::path::PathBuf> {
    resolve_local_attachment_with_size(msg, file_name).map(|(p, _)| p)
}

fn render_doc_card(
    ui: &mut egui::Ui,
    msg: &ChatMessage,
    kind: AttachmentKind,
    file_name: &str,
    text_col: Color32,
    pal: &ThemePalette,
    preview: Option<&str>,
    preview_loading: bool,
    preview_error: Option<&str>,
) -> Option<BubbleAction> {
    let (icon, kind_label) = attachment_kind_label(kind);
    let mut action = None;
    let resolved_local = resolve_local_attachment_with_size(msg, file_name);
    let local_file = resolved_local.as_ref().map(|(p, _)| p.clone());
    let local_path_str = local_file.as_ref().map(|p| p.display().to_string());
    let http_url = msg
        .link_url
        .as_deref()
        .map(str::trim)
        .filter(|u| u.starts_with("https://") || u.starts_with("http://"));
    let is_pending = msg.delivery == crate::message_model::DeliveryState::Pending;
    let can_open = !is_pending && (local_file.is_some() || http_url.is_some());
    let effective_size = msg
        .file_size
        .or_else(|| resolved_local.as_ref().and_then(|(_, sz)| *sz));

    let mut open_clicked = false;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);
        let badge_sense = if can_open {
            Sense::click()
        } else {
            Sense::hover()
        };
        let (badge_rect, mut badge_resp) = ui.allocate_exact_size(Vec2::new(40.0, 40.0), badge_sense);
        if can_open {
            badge_resp = badge_resp
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(mt("Mở bằng ứng dụng mặc định", "Open with default app"));
            if badge_resp.clicked() {
                open_clicked = true;
            }
        }
        let badge_bg = if pal.is_dark {
            Color32::from_rgba_unmultiplied(255, 255, 255, 14)
        } else {
            pal.bg_elevated
        };
        ui.painter().rect_filled(badge_rect, Rounding::same(8.0), badge_bg);
        ui.painter().rect_stroke(badge_rect, Rounding::same(8.0), Stroke::new(1.0_f32, pal.border));

        let icon_col = match kind {
            AttachmentKind::Pdf => Color32::from_rgb(235, 87, 87),
            AttachmentKind::Word => Color32::from_rgb(45, 120, 240),
            AttachmentKind::Excel => Color32::from_rgb(39, 174, 96),
            AttachmentKind::PowerPoint => Color32::from_rgb(242, 153, 74),
            AttachmentKind::Archive => Color32::from_rgb(242, 201, 76),
            _ => pal.primary,
        };
        draw_lucide_icon(ui.painter(), badge_rect.center(), icon, 20.0, icon_col);

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);
            let display_name = truncate_chars(file_name, 50);
            let mut name_lbl = egui::Label::new(
                RichText::new(display_name)
                    .size(13.5)
                    .color(text_col)
                    .strong(),
            )
            .wrap();
            if can_open {
                name_lbl = name_lbl.sense(Sense::click());
            }
            let mut name_resp = ui.add(name_lbl).on_hover_text(file_name);
            if can_open {
                name_resp = name_resp.on_hover_cursor(CursorIcon::PointingHand);
                if name_resp.clicked() {
                    open_clicked = true;
                }
            }

            let ext = crate::chat::attachment_file_extension(file_name).to_ascii_uppercase();
            let mut meta = if ext.is_empty() {
                kind_label.to_string()
            } else {
                format!("{kind_label} · {ext}")
            };
            if let Some(sz) = effective_size {
                meta.push_str(" · ");
                meta.push_str(&crate::chat::format_file_size(sz));
            }
            if is_pending {
                meta.push_str(mt(" · Đang tải lên…", " · Uploading…"));
            } else if local_file.is_some() {
                meta.push_str(mt(" · Đã có trên máy", " · Downloaded"));
            } else if http_url.is_none() {
                meta.push_str(mt(" · Chưa có trên máy", " · Not downloaded"));
            }
            ui.label(
                RichText::new(meta)
                    .size(11.5)
                    .color(text_col.linear_multiply(0.7)),
            );
        });
    });

    ui.add_space(8.0);

    let secondary_btn_fill = if pal.is_dark {
        Color32::from_rgba_unmultiplied(255, 255, 255, 14)
    } else {
        pal.bg_elevated
    };
    let primary_btn_fill = if can_open {
        pal.primary
    } else {
        secondary_btn_fill
    };
    let secondary_btn_stroke = Stroke::new(1.0_f32, pal.border);

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
        if is_pending {
            ui.add_enabled(
                false,
                egui::Button::new(
                    RichText::new(mt("Đang gửi…", "Sending…"))
                        .size(12.0)
                        .color(text_col.linear_multiply(0.7)),
                )
                .fill(secondary_btn_fill)
                .stroke(secondary_btn_stroke)
                .rounding(Rounding::same(6.0))
                .min_size(Vec2::new(76.0, 28.0)),
            )
            .on_hover_text(mt(
                "Đang tải tập tin lên Zalo…",
                "Uploading file to Zalo…",
            ));
        } else {
            let open_text_col = if can_open { Color32::WHITE } else { text_col };
            let open_stroke = if can_open {
                Stroke::NONE
            } else {
                secondary_btn_stroke
            };
            let open_resp = ui
                .add(
                    egui::Button::new(
                        RichText::new(mt("Mở", "Open"))
                            .size(12.0)
                            .color(open_text_col)
                            .strong(),
                    )
                    .fill(primary_btn_fill)
                    .stroke(open_stroke)
                    .rounding(Rounding::same(6.0))
                    .min_size(Vec2::new(64.0, 28.0)),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(if local_file.is_some() {
                    mt(
                        "Mở ngay tập tin bằng ứng dụng mặc định",
                        "Open file now with default app",
                    )
                } else if http_url.is_some() {
                    mt(
                        "Tải về và mở bằng ứng dụng mặc định",
                        "Download and open with default app",
                    )
                } else if crate::history_sync::is_server_msg_id(&msg.id) {
                    mt(
                        "Nhấn để tải đường dẫn tập tin từ máy chủ Zalo",
                        "Click to fetch file link from Zalo server",
                    )
                } else {
                    mt(
                        "Tập tin từ lịch sử cũ không còn đường dẫn tải",
                        "File from old history no longer has a download link",
                    )
                });
            if open_resp.clicked() {
                open_clicked = true;
            }
        }
        if !is_pending {
            let save_resp = ui
                .add(
                    egui::Button::new(
                        RichText::new(mt("Lưu về máy", "Save"))
                            .size(12.0)
                            .color(text_col),
                    )
                    .fill(secondary_btn_fill)
                    .stroke(secondary_btn_stroke)
                    .rounding(Rounding::same(6.0))
                    .min_size(Vec2::new(96.0, 28.0)),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(mt(
                    "Lưu tập tin về thư mục Tải xuống",
                    "Save file to Downloads folder",
                ));
            if save_resp.clicked() {
                if local_file.is_some() || http_url.is_some() {
                    action = Some(BubbleAction::DownloadFile {
                        msg_id: msg.id.clone(),
                        url: http_url.unwrap_or_default().to_string(),
                        file_name: file_name.to_string(),
                        local_path: local_path_str.clone(),
                    });
                } else if crate::history_sync::is_server_msg_id(&msg.id) {
                    action = Some(BubbleAction::HydrateThreadHistory);
                } else {
                    action = Some(BubbleAction::ShowToast(
                        mt(
                            "Không có dữ liệu tập tin để lưu về máy",
                            "No file data available to save",
                        )
                        .to_string(),
                    ));
                }
            }
            if let Some(ref lp) = local_path_str {
                let folder_resp = ui
                    .add(
                        egui::Button::new(
                            RichText::new(mt("Mở thư mục", "Open folder"))
                                .size(12.0)
                                .color(text_col),
                        )
                        .fill(secondary_btn_fill)
                        .stroke(secondary_btn_stroke)
                        .rounding(Rounding::same(6.0))
                        .min_size(Vec2::new(92.0, 28.0)),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(mt(
                        "Hiển thị tập tin trong thư mục trên máy",
                        "Show file in folder",
                    ));
                if folder_resp.clicked() {
                    action = Some(BubbleAction::RevealLocalFile { path: lp.clone() });
                }
            }
        }
    });

    if open_clicked && action.is_none() {
        if can_open {
            action = Some(BubbleAction::OpenFile {
                msg_id: msg.id.clone(),
                url: http_url.unwrap_or_default().to_string(),
                file_name: file_name.to_string(),
                local_path: local_path_str.clone(),
            });
        } else if crate::history_sync::is_server_msg_id(&msg.id) {
            action = Some(BubbleAction::HydrateThreadHistory);
        } else {
            action = Some(BubbleAction::ShowToast(
                mt(
                    "Tập tin từ lịch sử đồng bộ cũ không còn đường dẫn tải trên máy chủ Zalo",
                    "File from old synced history no longer has a download link on Zalo server",
                )
                .to_string(),
            ));
        }
    }

    if let Some(text) = preview {
        let snippet = crate::doc_preview::snippet_lines(text, 6);
        ui.add_space(2.0);
        egui::Frame::none()
            .fill(pal.bg_elevated)
            .inner_margin(Margin::symmetric(8.0, 6.0))
            .stroke(Stroke::new(1.0_f32, pal.border))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(snippet)
                        .size(11.5)
                        .color(text_col.linear_multiply(0.75)),
                );
            });
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            let full_resp = ui
                .add(
                    egui::Button::new(
                        RichText::new(mt("Xem đầy đủ", "View full"))
                            .size(12.5)
                            .color(text_col),
                    )
                    .fill(secondary_btn_fill)
                    .stroke(secondary_btn_stroke)
                    .rounding(Rounding::same(6.0))
                    .min_size(Vec2::new(92.0, 26.0)),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(mt(
                    "Mở toàn bộ nội dung trong app",
                    "Open full content in app",
                ));
            if full_resp.clicked() {
                action = Some(BubbleAction::OpenDocViewer {
                    msg_id: msg.id.clone(),
                    file_name: file_name.to_string(),
                });
            }
        });
    } else if preview_loading {
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(
                RichText::new(mt("Đang trích nội dung…", "Extracting content…"))
                    .size(12.0)
                    .color(text_col.linear_multiply(0.7)),
            );
        });
    } else if let Some(err) = preview_error {
        ui.add_space(2.0);
        ui.label(
            RichText::new(format!("{}: {err}", mt("Lỗi", "Error")))
                .size(12.0)
                .color(pal.danger_text),
        );
    } else if previewable_ext(file_name) && can_open {
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            let prev_resp = ui
                .add(
                    egui::Button::new(
                        RichText::new(mt("Xem trước", "Preview"))
                            .size(12.5)
                            .color(text_col),
                    )
                    .fill(secondary_btn_fill)
                    .stroke(secondary_btn_stroke)
                    .rounding(Rounding::same(6.0))
                    .min_size(Vec2::new(92.0, 26.0)),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(mt(
                    "Đọc nội dung ngay trong app",
                    "Read content inside app",
                ));
            if prev_resp.clicked() {
                action = Some(BubbleAction::FetchDocPreview {
                    url: http_url.unwrap_or_default().to_string(),
                    file_name: file_name.to_string(),
                    msg_id: msg.id.clone(),
                    local_path: local_path_str,
                });
            }
        });
    }
    ui.add_space(4.0);
    action
}

/// Best-effort voice duration in seconds from `history_source` params (`duration`, `fileSize`).
/// Unknown durations render as `--:--`; never fabricates a value.
fn voice_duration_secs(msg: &ChatMessage) -> Option<u64> {
    let from_src = msg.history_source.as_ref().and_then(|v| {
        v.get("meta")
            .and_then(|m| m.get("attachsList"))
            .and_then(|a| a.as_array())
            .and_then(|a| a.first())
            .or(Some(v))
    });
    from_src.and_then(|node| {
        let raw: u64 = node
            .get("duration")
            .or_else(|| node.get("dur"))
            .or_else(|| node.get("time"))
            .and_then(|d| match d {
                serde_json::Value::Number(n) => {
                    n.as_u64().or_else(|| n.as_i64().map(|i| i.max(0) as u64))
                }
                serde_json::Value::String(s) => s.trim().parse::<u64>().ok(),
                _ => None,
            })?;
        // Params voice Zalo là ms (vd 1610); >3600 thì chắc chắn là ms.
        Some(if raw > 3600 { raw / 1000 } else { raw })
    })
}

fn format_duration_mmss(secs: Option<u64>) -> String {
    match secs {
        Some(s) => format!("{:02}:{:02}", s / 60, s % 60),
        None => "--:--".to_string(),
    }
}


pub(super) fn is_zalo_file_or_video_message(msg: &ChatMessage) -> bool {
    let trimmed = strip_recall_prefix(&msg.text);
    let explicit_photo = is_marked_zalo_photo(msg);
    let explicit_file = msg.kind == crate::message_model::MessageKind::File
        || msg.link_src.as_deref() == Some("Tập tin Zalo")
        || crate::chat::is_file_prefix_text(trimmed);
    msg.kind == crate::message_model::MessageKind::Video
        || explicit_file
        || msg.link_src.as_deref() == Some("Video Zalo")
        || trimmed.starts_with("[Video]")
        || trimmed.starts_with("[Tin nhắn thoại]")
        || (!explicit_photo
            && msg.link_url.as_deref().is_some_and(|u| {
                let l = u.to_ascii_lowercase();
                l.contains("/renewmedia") || l.contains("video-") || l.contains(".dlmd.me")
            }))
}

fn is_marked_zalo_photo(msg: &ChatMessage) -> bool {
    let trimmed = strip_recall_prefix(&msg.text);
    msg.kind == crate::message_model::MessageKind::Photo
        || msg.link_src.as_deref() == Some("Hình ảnh Zalo")
        || crate::chat::is_photo_prefix_text(trimmed)
        || crate::chat::is_device_local_image_uri(trimmed)
        || msg
            .link_url
            .as_deref()
            .is_some_and(crate::chat::is_device_local_image_uri)
}

/// Full-size URL the image viewer opens for a photo message (`photo_original_url`, then
/// `link_url`, then fallback `thumb_url`).
pub fn photo_open_target(msg: &ChatMessage, thumb_url: &str) -> String {
    msg.photo_original_url
        .as_deref()
        .filter(|u| !u.is_empty() && crate::chat::is_safe_external_image_url(u))
        .or_else(|| {
            msg.link_url
                .as_deref()
                .filter(|u| !u.is_empty() && crate::chat::is_safe_external_image_url(u))
        })
        .or(Some(thumb_url).filter(|u| crate::chat::is_safe_external_image_url(u)))
        .unwrap_or(thumb_url)
        .to_string()
}

/// Returns `(sr_key, scale)` (`2` or `3`) when a small texture renders larger than its pixels.
pub(crate) fn crisp_upscale_key_and_scale(
    base_key: &str,
    src_w: usize,
    src_h: usize,
    target_phys_w: f32,
    target_phys_h: f32,
) -> Option<(String, u32)> {
    if src_w <= 2 || src_h <= 2 || base_key.starts_with("ava_") || base_key.starts_with("avt_") {
        return None;
    }
    let long = src_w.max(src_h);
    if long > 960 {
        return None;
    }
    let rw = (target_phys_w / src_w as f32).max(target_phys_h / src_h as f32);
    if !rw.is_finite() || rw <= 1.05 {
        return None;
    }
    let desired = if rw > 2.15 && long * 3 <= 1920 { 3 } else { 2 };
    if long * desired > 1920 {
        return None;
    }
    Some((format!("sr{desired}_{base_key}"), desired as u32))
}

/// Resolves a sharpened hi-res texture when small images upscale cleanly off-thread.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_crisp_display_texture<'a>(
    base_key: &str,
    base_tex: &'a TextureHandle,
    source_url: &str,
    target_phys_w: f32,
    target_phys_h: f32,
    sticker_textures: &'a HashMap<String, TextureHandle>,
    loading_stickers: &mut HashSet<String>,
    failed_stickers: &HashMap<String, (u8, std::time::Instant)>,
) -> (&'a TextureHandle, Option<String>) {
    let [tw, th] = base_tex.size();
    let Some((sr_key, scale)) =
        crisp_upscale_key_and_scale(base_key, tw, th, target_phys_w, target_phys_h)
    else {
        return (base_tex, None);
    };
    if let Some(sr_tex) = sticker_textures.get(&sr_key) {
        crate::gui::mark_texture_used(&sr_key);
        return (sr_tex, Some(sr_key));
    }
    if !source_url.is_empty() {
        crate::gui::enqueue_fetch_cmd(
            loading_stickers,
            failed_stickers,
            sr_key.clone(),
            WorkerCmd::FetchCrispUpscale {
                sr_key: sr_key.clone(),
                src_key: base_key.to_string(),
                url: source_url.to_string(),
                scale,
            },
        );
    }
    (base_tex, Some(sr_key))
}

pub(super) fn photo_primary_url(msg: &ChatMessage) -> Option<&str> {
    let marked_photo = is_marked_zalo_photo(msg);
    let accepts_media_url = |u: &str| -> bool {
        !u.is_empty()
            && (crate::chat::is_zalo_photo_cdn_url(u)
                || (marked_photo && crate::chat::is_authoritative_photo_url(u)))
    };
    if let Some(th) = msg.link_thumb.as_deref().filter(|u| accepts_media_url(u)) {
        return Some(th);
    }
    if let Some(lu) = msg.link_url.as_deref().filter(|u| accepts_media_url(u)) {
        return Some(lu);
    }
    let t = strip_recall_prefix(&msg.text);
    if crate::chat::is_zalo_photo_cdn_url(t) {
        return Some(t);
    }
    if let Some(pos) = t.find("https://").or_else(|| t.find("http://")) {
        let after = &t[pos..];
        let end = after.find(char::is_whitespace).unwrap_or(after.len());
        let candidate =
            after[..end].trim_end_matches(|c: char| matches!(c, ')' | ']' | ',' | ';' | '>'));
        if crate::chat::is_zalo_photo_cdn_url(candidate) {
            return Some(candidate);
        }
    }
    None
}

pub(super) fn photo_effective_url<'a>(
    msg: &'a ChatMessage,
    failed_stickers: &HashMap<String, (u8, std::time::Instant)>,
) -> Option<&'a str> {
    let original = msg
        .photo_original_url
        .as_deref()
        .filter(|url| crate::chat::is_safe_external_image_url(url));
    let primary = photo_primary_url(msg).or(original)?;
    let mut current = primary;
    for candidate in [msg.link_url.as_deref(), original].into_iter().flatten() {
        let key = crate::gui::thumb_cache_key(current);
        if !crate::gui::is_sticker_fetch_exhausted(failed_stickers, &key) {
            break;
        }
        if candidate != primary
            && (crate::chat::is_zalo_photo_cdn_url(candidate)
                || crate::chat::is_safe_external_image_url(candidate))
        {
            current = candidate;
        }
    }
    Some(current)
}

/// For each message in display order: the album run length when it starts a run of two or
/// more consecutive photos from the same side and sender sharing a `media_group` id (or sent
/// consecutively within a short burst when `media_group` is absent), `0` when it belongs to a
/// run started earlier (not drawn on its own), and `1` otherwise.
pub(crate) fn album_run_lengths(msgs: &[&ChatMessage]) -> Vec<usize> {
    let is_eligible_photo = |m: &ChatMessage| -> bool {
        let text = m.text.trim();
        let recalled = text == "[Tin nhắn đã thu hồi]" || text.starts_with("[Đã thu hồi]");
        !recalled && is_zalo_photo_message(m)
    };
    let album_key = |m: &ChatMessage| -> Option<(String, bool, String)> {
        let group = m.media_group.as_ref()?;
        let sender_key = if m.is_outgoing {
            String::new()
        } else {
            m.sender.clone()
        };
        is_eligible_photo(m).then(|| (group.id.clone(), m.is_outgoing, sender_key))
    };
    let mut out = vec![1usize; msgs.len()];
    let mut i = 0;
    while i < msgs.len() {
        if let Some(key) = album_key(msgs[i]) {
            let mut end = i + 1;
            while end < msgs.len() && album_key(msgs[end]).as_ref() == Some(&key) {
                end += 1;
            }
            if end - i >= 2 {
                out[i] = end - i;
                for slot in &mut out[i + 1..end] {
                    *slot = 0;
                }
            }
            i = end;
            continue;
        }
        if is_eligible_photo(msgs[i]) && msgs[i].media_group.is_none() && msgs[i].ts > 0 {
            let mut end = i + 1;
            while end < msgs.len()
                && end - i < 9
                && is_eligible_photo(msgs[end])
                && msgs[end].media_group.is_none()
                && msgs[end].ts > 0
                && msgs[end].is_outgoing == msgs[i].is_outgoing
                && (msgs[end].is_outgoing || msgs[end].sender == msgs[i].sender)
                && (msgs[end].ts - msgs[end - 1].ts).abs() <= 15_000
            {
                end += 1;
            }
            if end - i >= 2 {
                out[i] = end - i;
                for slot in &mut out[i + 1..end] {
                    *slot = 0;
                }
            }
            i = end;
            continue;
        }
        i += 1;
    }
    out
}

/// On-screen size of a single photo whose source is `src` pixels: at most 360 pt wide (never
/// past the text area) and 340 pt tall, never upscaled, with floors so small images stay easy
/// to click.
pub fn photo_display_size(src: Vec2, max_text_width: f32) -> Vec2 {
    let max_w = max_text_width
        .min(360.0)
        .max(96.0_f32.min(max_text_width.max(24.0)));
    let max_h = 340.0_f32;
    crate::gui::layout::fit_media_preserving_aspect(src, max_w, max_h, 48.0, false).0
}

/// Source size to lay out a single photo or video with. The sender's declared size wins, so the
/// loading placeholder and the loaded thumbnail take the same space. Once the thumbnail (`texture` pixels)
/// is loaded, the declared size is kept only if its aspect ratio matches the thumbnail's, so a
/// wrong or rotated declaration never stretches the image. `None` when neither is known.
pub fn media_source_size(msg: &ChatMessage, texture: Option<[usize; 2]>) -> Option<Vec2> {
    let declared = msg
        .media_size
        .filter(|&[w, h]| w > 0 && h > 0)
        .map(|[w, h]| Vec2::new(w as f32, h as f32));
    let texture = texture
        .filter(|&[tw, th]| tw > 0 && th > 0)
        .map(|[tw, th]| Vec2::new(tw as f32, th as f32));
    match (declared, texture) {
        (Some(d), Some(t)) if ((d.x / d.y) / (t.x / t.y) - 1.0).abs() > 0.03 => Some(t),
        (Some(d), _) => Some(d),
        (None, t) => t,
    }
}

/// Width of an album grid: up to 360 pt, never wider than the bubble's text area.
fn album_grid_width(max_text_width: f32) -> f32 {
    max_text_width.min(360.0).floor()
}

/// Pre-measure exact rendered width of an album grid: sum of tile widths plus gaps.
pub(super) fn album_rendered_width(count: usize, max_text_width: f32) -> f32 {
    let cols = album_columns(count);
    let gap = 3.0_f32;
    let grid_w = album_grid_width(max_text_width);
    let tile = ((grid_w - gap * (cols as f32 - 1.0)) / cols as f32).floor();
    let actual_cols = count.min(cols);
    (tile * actual_cols as f32 + gap * (actual_cols.saturating_sub(1) as f32)).min(grid_w)
}

/// Columns for an album grid: pairs and quads read best two-wide, everything else three-wide.
fn album_columns(count: usize) -> usize {
    match count {
        0..=2 | 4 => 2,
        _ => 3,
    }
}

/// UV sub-rectangle that center-crops a `tw`×`th` texture to a square tile ("cover").
fn cover_uv(tw: f32, th: f32) -> Rect {
    cover_uv_for(tw, th, 1.0)
}

/// UV sub-rectangle that center-crops a `tw`×`th` texture to a box of aspect ratio `target`
/// (width / height), so it fills the box without stretching.
pub fn cover_uv_for(tw: f32, th: f32, target: f32) -> Rect {
    if tw <= 0.0 || th <= 0.0 || target <= 0.0 || !target.is_finite() {
        return Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    }
    let ratio = (tw / th) / target;
    if ratio > 1.0 {
        let span = 1.0 / ratio;
        let start = (1.0 - span) / 2.0;
        Rect::from_min_max(Pos2::new(start, 0.0), Pos2::new(start + span, 1.0))
    } else {
        let span = ratio;
        let start = (1.0 - span) / 2.0;
        Rect::from_min_max(Pos2::new(0.0, start), Pos2::new(1.0, start + span))
    }
}

/// Size of a link preview's thumbnail box. Zalo sends no size for these, so the box is fixed
/// and the thumbnail is center-cropped into it.
fn link_thumb_box_size(max_text_width: f32) -> Vec2 {
    let w = max_text_width.min(260.0);
    Vec2::new(w, (w * 0.56).min(132.0).round())
}

/// Size of an image file's preview: a fixed 4:3 box, since files carry no image size.
pub fn image_file_preview_size(max_text_width: f32) -> (f32, f32) {
    compute_video_thumb_size(4, 3, max_text_width)
}

/// Draw an album as a grid of square, center-cropped thumbnails; clicking a tile opens it.
#[allow(clippy::too_many_arguments)]
fn render_photo_album_grid(
    ui: &mut egui::Ui,
    album: &[(usize, &ChatMessage)],
    sender_label: &str,
    pal: &ThemePalette,
    text_col: Color32,
    max_text_width: f32,
    sticker_textures: &HashMap<String, TextureHandle>,
    loading_stickers: &mut HashSet<String>,
    failed_stickers: &HashMap<String, (u8, std::time::Instant)>,
    emoji_textures: &HashMap<String, TextureHandle>,
) -> Option<BubbleAction> {
    let mut action = None;
    let mut members: Vec<(usize, &ChatMessage)> = album.to_vec();
    members.sort_by_key(|(_, m)| m.media_group.as_ref().map(|g| g.index).unwrap_or(0));
    let cols = album_columns(members.len());
    let gap = 3.0_f32;
    let grid_w = album_grid_width(max_text_width);
    let tile = ((grid_w - gap * (cols as f32 - 1.0)) / cols as f32).floor();

    ui.spacing_mut().item_spacing = Vec2::splat(gap);
    for row in members.chunks(cols) {
        ui.horizontal(|ui| {
            for &(member_idx, m) in row {
                let Some(thumb_url) = photo_effective_url(m, failed_stickers) else {
                    let size = Vec2::splat(tile);
                    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                    let is_hover = resp.hovered();
                    ui.painter().rect_filled(
                        rect,
                        Rounding::same(6.0),
                        text_col.linear_multiply(if is_hover { 0.10 } else { 0.06 }),
                    );
                    ui.painter().rect_stroke(
                        rect,
                        Rounding::same(6.0),
                        Stroke::new(
                            1.0_f32,
                            if is_hover { pal.primary } else { pal.border },
                        ),
                    );
                    draw_icon_image(
                        ui.painter(),
                        rect.center() - Vec2::new(0.0, 9.0),
                        20.0,
                        text_col.linear_multiply(0.45),
                    );
                    let label_txt = format!("{} {}", lucide::REFRESH, mt("Tải ảnh", "Load photo"));
                    let clipped = ui.painter().with_clip_rect(rect.shrink(4.0));
                    clipped.text(
                        rect.center() + Vec2::new(0.0, 13.0),
                        egui::Align2::CENTER_CENTER,
                        label_txt,
                        FontId::proportional(10.5),
                        pal.link_text,
                    );
                    if let Some(tile_action) = bubble_context_menu(
                        ui,
                        &resp,
                        m,
                        member_idx,
                        pal,
                        emoji_textures,
                        true,
                        sender_label,
                        false,
                    ) {
                        action = Some(BubbleAction::AlbumMember {
                            idx: member_idx,
                            action: Box::new(tile_action),
                        });
                    }
                    if resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(mt(
                            "Hình ảnh chưa đồng bộ từ Zalo · Nhấn để tải từ máy chủ",
                            "Photo not synced from Zalo · Click to load from server",
                        ))
                        .clicked()
                    {
                        action = Some(BubbleAction::HydrateThreadHistory);
                    }
                    continue;
                };
                let key = crate::gui::thumb_cache_key(thumb_url);
                crate::gui::queue_sticker_fetch(
                    sticker_textures,
                    loading_stickers,
                    failed_stickers,
                    key.clone(),
                    thumb_url.to_string(),
                );
                let open_target = photo_open_target(m, thumb_url);
                let size = Vec2::splat(tile);
                let is_exhausted = !sticker_textures.contains_key(&key)
                    && crate::gui::is_sticker_fetch_exhausted(failed_stickers, &key);
                let resp = match sticker_textures.get(&key) {
                    Some(tex) => {
                        crate::gui::mark_texture_used(&key);
                        let [tw, th] = tex.size();
                        ui.add(
                            egui::Image::new(tex)
                                .uv(cover_uv(tw as f32, th as f32))
                                .fit_to_exact_size(size)
                                .maintain_aspect_ratio(false)
                                .rounding(Rounding::same(6.0))
                                .sense(Sense::click()),
                        )
                    }
                    None => {
                        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                        ui.painter().rect_filled(
                            rect,
                            Rounding::same(6.0),
                            text_col.linear_multiply(0.06),
                        );
                        draw_icon_image(
                            ui.painter(),
                            rect.center() - Vec2::new(0.0, if is_exhausted { 8.0 } else { 0.0 }),
                            20.0,
                            text_col.linear_multiply(0.4),
                        );
                        if is_exhausted {
                            ui.painter().text(
                                rect.center() + Vec2::new(0.0, 14.0),
                                egui::Align2::CENTER_CENTER,
                                mt("Lỗi ảnh", "Image error"),
                                FontId::proportional(10.5),
                                text_col.linear_multiply(0.65),
                            );
                        }
                        resp
                    }
                };
                if resp.hovered() {
                    ui.painter().rect_stroke(
                        resp.rect,
                        Rounding::same(6.0),
                        Stroke::new(1.6_f32, pal.primary),
                    );
                }
                let save_clicked =
                    media_save_overlay(ui, resp.rect, Id::new(("album_save", &m.id, m.ts)));
                // Each tile has its own menu so reply / delete / recall hit this photo,
                // not the album's first one.
                if let Some(tile_action) = bubble_context_menu(
                    ui,
                    &resp,
                    m,
                    member_idx,
                    pal,
                    emoji_textures,
                    true,
                    sender_label,
                    false,
                ) {
                    action = Some(BubbleAction::AlbumMember {
                        idx: member_idx,
                        action: Box::new(tile_action),
                    });
                }
                let open_clicked = resp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(if is_exhausted {
                        mt(
                            "Ảnh không khả dụng · Nhấn để thử tải lại",
                            "Photo unavailable · Click to retry",
                        )
                    } else {
                        mt(
                            "Bấm để xem ảnh phóng to trong ứng dụng",
                            "Click to view full-size photo in app",
                        )
                    })
                    .clicked();
                if save_clicked {
                    action = Some(BubbleAction::SaveMedia {
                        url: open_target,
                        file_name: mt("Hình ảnh", "Image").to_string(),
                    });
                } else if open_clicked {
                    if is_exhausted {
                        action = Some(BubbleAction::RetryMediaFetch {
                            key,
                            url: thumb_url.to_string(),
                        });
                    } else {
                        action = Some(BubbleAction::OpenImagePopup {
                            tex_key: key,
                            full_url: open_target,
                            title: mt("Hình ảnh", "Image").to_string(),
                            sender: sender_label.to_string(),
                            time: m.time.clone(),
                        });
                    }
                }
            }
        });
    }
    if let Some((album_msg, raw_cap)) = members
        .iter()
        .find_map(|(_, m)| extract_photo_user_caption(m).map(|c| (m, c)))
    {
        ui.add_space(5.0);
        let cap_shown = crate::chat::text_emoticons_to_emoji(raw_cap);
        if let Some(name) = with_mention_names(album_msg, raw_cap, || {
            render_chat_markdown_block(ui, &cap_shown, text_col, pal)
        }) {
            if action.is_none() {
                action = Some(BubbleAction::OpenMentionProfile { name });
            }
        }
    }
    action
}

pub(super) fn is_zalo_photo_message(msg: &ChatMessage) -> bool {
    if is_sticker_message(msg).is_some() || is_zalo_file_or_video_message(msg) {
        return false;
    }
    /* msgType photo, link_src, or [Photo]/[Hình ảnh] prefix is authoritative (#118). */
    if is_marked_zalo_photo(msg) {
        return true;
    }
    let trimmed = strip_recall_prefix(&msg.text);
    /* Non-image URLs on unmarked messages are rich link cards, not photo messages. */
    if let Some(lu) = msg.link_url.as_deref() {
        if !lu.is_empty() && !crate::chat::is_zalo_photo_cdn_url(lu) {
            return false;
        }
    }
    msg.link_url
        .as_deref()
        .is_some_and(crate::chat::is_zalo_photo_cdn_url)
        || msg
            .link_thumb
            .as_deref()
            .is_some_and(crate::chat::is_zalo_photo_cdn_url)
        || crate::chat::is_zalo_photo_cdn_url(trimmed)
        || photo_primary_url(msg).is_some()
}

pub(super) fn extract_photo_user_caption(msg: &ChatMessage) -> Option<&str> {
    let is_valid_caption = |s: &str| -> bool {
        let t = s.trim();
        if t.is_empty() || t == "[Hình ảnh]" || t == "[Photo]" {
            return false;
        }
        let lower = t.to_ascii_lowercase();
        if [
            ".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp", ".jfif", ".tiff",
        ]
        .iter()
        .any(|ext| lower.ends_with(ext))
        {
            return false;
        }
        !t.starts_with("http://")
            && !t.starts_with("https://")
            && !crate::chat::is_device_local_media_uri(t)
            && !t.ends_with(".zdn.vn")
            && !t.ends_with(".zadn.vn")
            && !t.ends_with(".dlfl.vn")
            && !t.contains("photo-stal")
            && !t.contains("zpcloud")
            && !t.contains("zpg-r")
            && Some(t) != msg.link_src.as_deref()
    };
    if let Some(desc) = msg
        .link_desc
        .as_deref()
        .map(crate::chat::strip_photo_prefix_tag)
    {
        if is_valid_caption(desc) {
            return Some(desc);
        }
    }
    let stripped = crate::chat::strip_photo_prefix_tag(&msg.text);
    if is_valid_caption(stripped) {
        Some(stripped)
    } else {
        None
    }
}
/// Badge `⏳ còn …` cho tin trong thread bật vanish. `None` = không hiển thị.
pub(super) fn vanish_badge_label(remain_ms: Option<i64>) -> Option<String> {
    let ms = remain_ms?;
    if ms <= 0 {
        return None;
    }
    Some(format!("⏳ {}", format_vanish_remaining(ms)))
}

/// Format thời gian còn lại ngắn gọn: `59p`, `23g`, `6ng`.
pub(super) fn format_vanish_remaining(remain_ms: i64) -> String {
    format_vanish_remaining_lang(remain_ms, ui_en())
}

fn format_vanish_remaining_lang(remain_ms: i64, en: bool) -> String {
    if remain_ms <= 0 {
        return crate::gui::theme::tr(en, "hết hạn", "expired").to_string();
    }
    let secs = remain_ms / 1000;
    if secs < 3600 {
        let m = (secs / 60).max(1);
        if en {
            format!("{m}m")
        } else {
            format!("{m}p")
        }
    } else if secs < 86_400 {
        let h = secs / 3600;
        if en {
            format!("{h}h")
        } else {
            format!("{h}g")
        }
    } else {
        let d = secs / 86_400;
        if en {
            format!("{d}d")
        } else {
            format!("{d}ng")
        }
    }
}

/// Detect primary double-click on a bubble without nesting `egui::Context` locks.
fn check_bubble_double_click_reply(
    ui: &egui::Ui,
    bubble_rect: Rect,
    has_interactive_card: bool,
    vanished: bool,
) -> bool {
    if has_interactive_card || vanished {
        return false;
    }
    let (dbl_reply_enabled, modal_open) = ui.ctx().data(|d| {
        (
            d.get_temp::<bool>(Id::new("pref_double_click_to_reply"))
                .unwrap_or(true),
            d.get_temp::<bool>(Id::new("chat_overlay_modal_open"))
                .unwrap_or(false),
        )
    });
    if !dbl_reply_enabled || modal_open {
        return false;
    }
    let (dbl_clicked, interact_pos) = ui.input(|i| {
        (
            i.pointer.button_double_clicked(egui::PointerButton::Primary),
            i.pointer.interact_pos(),
        )
    });
    if !dbl_clicked {
        return false;
    }
    let Some(pos) = interact_pos else {
        return false;
    };
    if !bubble_rect.contains(pos) {
        return false;
    }
    ui.ctx()
        .layer_id_at(pos)
        .is_none_or(|layer| layer == ui.layer_id())
}

/// Reserves the 30 px avatar gutter for incoming messages via `allocate_space` on both
/// branches so `item_spacing.x` advances identically whether or not the avatar is painted.
fn allocate_incoming_avatar_slot(ui: &mut egui::Ui, show_avatar: bool) -> Option<egui::Rect> {
    if show_avatar {
        Some(ui.allocate_exact_size(Vec2::new(30.0, 30.0), Sense::hover()).0)
    } else {
        let _ = ui.allocate_space(Vec2::new(30.0, 0.0));
        None
    }
}

pub(super) fn render_chat_bubble(
    ui: &mut egui::Ui,
    msg: &ChatMessage,
    prev_same_sender: bool,
    next_same_sender: bool,
    is_latest_outgoing: bool,
    is_group: bool,
    thread_name: &str,
    sender_avatar: Option<&str>,
    pal: &ThemePalette,
    sticker_textures: &HashMap<String, TextureHandle>,
    loading_stickers: &mut HashSet<String>,
    failed_stickers: &HashMap<String, (u8, std::time::Instant)>,
    emoji_textures: &HashMap<String, TextureHandle>,
    idx: usize,
    album: &[(usize, &ChatMessage)],
    quoted_target: Option<&ChatMessage>,
    vanish_remain: Option<i64>,
    pending_translate: bool,
    preview: Option<&str>,
    preview_loading: bool,
    preview_error: Option<&str>,
    md: MdOptions,
) -> Option<BubbleAction> {
    let (_max_bubble_width, max_text_width) =
        crate::gui::layout::compute_bubble_widths(ui.available_width(), msg.is_outgoing);
    // Tin đã biến mất: vô hiệu mọi media/link card — chỉ render text hệ thống.
    let vanished = msg.text.trim() == crate::chat::VANISH_EXPIRED_TEXT;
    let recalled_plain = msg.text.trim() == "[Tin nhắn đã thu hồi]"
        || (msg.is_outgoing && msg.text.trim().starts_with("[Đã thu hồi]"));
    let is_anti_recalled_msg = !msg.is_outgoing && msg.text.trim().starts_with("[Đã thu hồi]");
    let suppress_cards = vanished || recalled_plain;
    let has_sticker = !suppress_cards && is_sticker_message(msg).is_some();
    let call_card_opt = if suppress_cards {
        None
    } else {
        extract_call_card_view(msg)
    };
    let is_call_card = call_card_opt.is_some();
    let is_photo_card = !suppress_cards && !has_sticker && !is_call_card && is_zalo_photo_message(msg);
    let is_file_card =
        !suppress_cards && !has_sticker && !is_call_card && is_zalo_file_or_video_message(msg);
    let oa_card_opt =
        if suppress_cards || has_sticker || is_call_card || is_photo_card || is_file_card {
            None
        } else {
            extract_oa_card_view(msg)
        };
    let is_oa_card = oa_card_opt.is_some();
    let has_link_card = !suppress_cards
        && !has_sticker
        && !is_call_card
        && !is_photo_card
        && !is_file_card
        && !is_oa_card
        && extract_message_link_view(msg).is_some();
    let has_interactive_card =
        is_call_card || is_oa_card || has_link_card || is_photo_card || is_file_card;

    let show_timestamp = !msg.time.is_empty()
        && (!next_same_sender
            || is_latest_outgoing
            || has_interactive_card
            || !msg.reactions.is_empty()
            || msg.is_starred);

    let quote_view = resolve_quote_view(msg, quoted_target);
    let quote_w = if let Some(ref qv) = quote_view {
        let has_thumb_tex = quote_active_thumb_key(qv, failed_stickers).is_some_and(|(tkey, _)| {
            sticker_textures
                .get(&tkey)
                .is_some_and(|tex| tex.size()[0] > 2 && tex.size()[1] > 2)
        });
        let thumb_extra = if has_thumb_tex || qv.is_media_quote {
            42.0_f32
        } else {
            0.0_f32
        };
        let q_disp = localize_placeholder_display(&qv.text, ui_en());
        let q_body_w = ui.fonts(|f| {
            f.layout(
                truncate_chars(&q_disp, 80).into_owned(),
                FontId::proportional(12.0),
                Color32::WHITE,
                (max_text_width - 28.0 - thumb_extra).max(60.0),
            )
            .size()
            .x
        });
        let who = msg
            .reply_to_sender
            .as_deref()
            .filter(|sn| !sn.is_empty() && !sn.chars().all(|c| c.is_ascii_digit()))
            .unwrap_or_else(|| mt("Tin nhắn trích dẫn", "Quoted message"));
        let q_who_w = ui.fonts(|f| {
            f.layout_no_wrap(who.to_string(), FontId::proportional(11.5), Color32::WHITE)
                .size()
                .x
        });
        (q_body_w.max(q_who_w) + 30.0 + thumb_extra).min(max_text_width)
    } else {
        0.0_f32
    };

    let photo_caption = if is_photo_card {
        extract_photo_user_caption(msg)
    } else {
        None
    };
    let has_photo_caption = photo_caption.is_some();
    let is_frameless_photo = is_photo_card
        && !has_photo_caption
        && !is_anti_recalled_msg
        && quote_view.is_none()
        && (msg.is_outgoing || !is_group);

    let sender_is_name = !msg.sender.is_empty()
        && msg.sender != "0"
        && !msg.sender.chars().all(|c| c.is_ascii_digit());
    let show_group_sender = !msg.is_outgoing && !prev_same_sender && is_group && sender_is_name;

    // Pre-measure exact content width for both outgoing and incoming bubbles so every bubble,
    // photo, and call card hugs its content tightly without horizontal overflow or inner/outer frame mismatch.
    let anti_recall_min_w = if is_anti_recalled_msg {
        160.0_f32
    } else {
        0.0_f32
    };
    let content_width = (if has_sticker {
        116.0_f32
    } else if is_call_card {
        max_text_width.min(256.0)
    } else if let Some(oa_card) = &oa_card_opt {
        compute_oa_card_width(
            max_text_width,
            oa_card_has_banner(oa_card),
            !oa_card.items.is_empty(),
        )
    } else if is_photo_card && album.len() >= 2 {
        album_rendered_width(album.len(), max_text_width)
    } else if is_photo_card {
        let thumb_u = photo_effective_url(msg, failed_stickers).unwrap_or("");
        let tkey = crate::gui::thumb_cache_key(thumb_u);
        let open_target = photo_open_target(msg, thumb_u);
        let hd_key = format!("hd_{}", crate::crypto::md5_hex(&open_target));
        let size_tex = sticker_textures
            .get(&hd_key)
            .map(|tex| (hd_key.as_str(), tex))
            .or_else(|| sticker_textures.get(&tkey).map(|tex| (tkey.as_str(), tex)));
        let photo_w = if let Some((used_key, tex)) = size_tex {
            crate::gui::mark_texture_used(used_key);
            let [tw, th] = tex.size();
            if tw <= 2 || th <= 2 {
                max_text_width.min(260.0).max(110.0_f32.min(max_text_width))
            } else {
                let src = media_source_size(msg, Some([tw, th])).unwrap_or(Vec2::splat(1.0));
                photo_display_size(src, max_text_width).x
            }
        } else if let Some(src) = media_source_size(msg, None) {
            photo_display_size(src, max_text_width).x
        } else {
            photo_placeholder_width(max_text_width)
        };
        if let Some(cap_str) = photo_caption {
            let cap_w = ui.fonts(|f| {
                f.layout(
                    cap_str.to_string(),
                    FontId::proportional(14.2),
                    Color32::WHITE,
                    max_text_width,
                )
                .size()
                .x
            });
            photo_w.max(cap_w + 4.0).min(max_text_width).ceil()
        } else {
            photo_w
        }
    } else if is_file_card || has_link_card {
        let att_kind = classify_attachment(msg);
        let is_visual_att = matches!(
            att_kind,
            Some(AttachmentKind::Video) | Some(AttachmentKind::Image)
        );
        let video_thumb_dim = if is_visual_att {
            let thumb_url = msg
                .link_thumb
                .as_deref()
                .filter(|u| {
                    !u.is_empty()
                        && (u.starts_with("http://") || u.starts_with("https://"))
                        && !u.to_ascii_lowercase().contains("/renewmedia")
                })
                .or_else(|| {
                    msg.link_url.as_deref().filter(|u| {
                        !u.is_empty()
                            && !u.to_ascii_lowercase().contains("/renewmedia")
                            && (att_kind == Some(AttachmentKind::Image)
                                || crate::chat::is_zalo_photo_cdn_url(u))
                    })
                });
            let key = thumb_url
                .map(crate::gui::thumb_cache_key)
                .or_else(|| {
                    msg.link_url
                        .as_deref()
                        .filter(|u| !u.is_empty())
                        .map(video_thumb_key)
                });
            let tex_size = key
                .as_ref()
                .and_then(|k| sticker_textures.get(k))
                .map(|t| t.size());
            if let Some(ref k) = key {
                if tex_size.is_some() {
                    crate::gui::mark_texture_used(k);
                }
            }
            let failed = key
                .as_ref()
                .is_some_and(|k| failed_stickers.contains_key(k));
            if att_kind == Some(AttachmentKind::Image) {
                let loaded = tex_size.is_some_and(|[tw, th]| tw > 2 && th > 2);
                let loading = key.is_some() && tex_size.is_none() && !failed;
                (loaded || loading).then(|| image_file_preview_size(max_text_width))
            } else if key.is_none()
                || (tex_size.is_none() && failed)
                || tex_size.is_some_and(|[tw, th]| tw <= 2 || th <= 2)
            {
                None
            } else {
                media_source_size(msg, tex_size).map(|src| {
                    compute_video_thumb_size(src.x as usize, src.y as usize, max_text_width)
                })
            }
        } else {
            None
        };
        if let Some((vw, _)) = video_thumb_dim {
            let min_att_w = if att_kind == Some(AttachmentKind::Image) {
                212.0_f32
            } else {
                0.0_f32
            };
            vw.max(min_att_w).min(max_text_width)
        } else {
            let has_thumb_box = msg
                .link_thumb
                .as_deref()
                .filter(|u| !u.is_empty())
                .map(|u| {
                    let key = crate::gui::thumb_cache_key(u);
                    let is_remote = u.starts_with("http://") || u.starts_with("https://");
                    sticker_textures.contains_key(&key)
                        || (is_remote && !failed_stickers.contains_key(&key))
                })
                .unwrap_or(false);
            if has_thumb_box {
                max_text_width.min(260.0)
            } else {
                let (cap, url, dom) = extract_message_link_view(msg).unwrap_or_default();
                let title = msg
                    .link_title
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| {
                        if !url.is_empty() {
                            &url
                        } else {
                            msg.text.trim()
                        }
                    });
                let desc = msg.link_desc.as_deref().unwrap_or("");
                let measure = |s: &str, sz: f32| -> f32 {
                    if s.is_empty() {
                        0.0
                    } else {
                        ui.fonts(|f| {
                            f.layout(
                                truncate_chars(s, 110).into_owned(),
                                FontId::proportional(sz),
                                Color32::WHITE,
                                max_text_width.min(340.0),
                            )
                            .size()
                            .x
                        })
                    }
                };
                let w = if is_file_card {
                    (measure(title, 13.5) + 58.0).max(180.0)
                } else {
                    measure(title, 13.8)
                        .max(measure(&cap, 13.8))
                        .max(measure(desc, 12.3))
                        .max(measure(&dom, 12.6))
                        + 8.0
                };
                let max_w = if is_file_card { max_text_width.min(380.0) } else { max_text_width.min(360.0) };
                let safe_max_w = max_w.max(0.0);
                let preferred_min = if is_file_card { 280.0_f32 } else { 160.0_f32 };
                let min_card_w = preferred_min.min(safe_max_w);
                w.clamp(min_card_w, safe_max_w.max(min_card_w))
                    .min(max_text_width.max(0.0))
                    .ceil()
            }
        }
    } else {
        let display_str = if vanished {
            vanished_display_label(ui_en())
        } else if recalled_plain {
            recalled_display_label(ui_en())
        } else if let Some(stripped) = msg.text.strip_prefix("[Đã thu hồi] ") {
            let localized = localize_placeholder_display(stripped, ui_en());
            strip_markdown_syntax_for_width(&localized)
        } else {
            let localized = localize_placeholder_display(&msg.text, ui_en());
            strip_markdown_syntax_for_width(&localized)
        };
        let measure_sz = if vanished || recalled_plain { 13.8 } else { 14.2 };
        let text_w = ui.fonts(|f| {
            f.layout(
                display_str,
                FontId::proportional(measure_sz),
                Color32::WHITE,
                max_text_width,
            )
            .size()
            .x
        });
        let sender_w = if show_group_sender {
            ui.fonts(|f| {
                f.layout_no_wrap(
                    truncate_chars(&msg.sender, 22).into_owned(),
                    FontId::proportional(12.0),
                    Color32::WHITE,
                )
                .size()
                .x
            }) + 8.0
        } else {
            0.0_f32
        };
        let marks_w = if !msg.reactions.is_empty() || msg.is_starred {
            78.0_f32
        } else {
            0.0_f32
        };
        let ts_min_w = if show_timestamp && is_latest_outgoing && msg.is_outgoing {
            96.0_f32
        } else {
            44.0_f32
        };
        text_w
            .max(quote_w)
            .max(sender_w)
            .max(marks_w)
            .max(ts_min_w)
            .min(max_text_width)
            .ceil()
            + 4.0
    })
    .max(anti_recall_min_w)
    .max(quote_w)
    .min(max_text_width);

    let h_margin = if has_sticker || is_frameless_photo {
        2.0_f32
    } else {
        12.0_f32
    };
    let v_margin = if has_sticker || is_frameless_photo {
        2.0_f32
    } else {
        10.0_f32
    };
    let total_bubble_w = content_width + h_margin * 2.0;

    if msg.is_outgoing {
        let out_resp = ui.vertical(|ui| {
            let row_resp = ui.horizontal(|ui| {
                // Zero horizontal spacing before the bubble so `left_pad + total_bubble_w`
                // never ratchets `ScrollArea` wider across frames.
                ui.spacing_mut().item_spacing.x = 0.0;
                let left_pad = (ui.available_width() - total_bubble_w - 4.0).max(0.0);
                if left_pad > 0.0 {
                    ui.add_space(left_pad);
                }

                let fill = if has_sticker || is_frameless_photo {
                    Color32::TRANSPARENT
                } else if let Some(card) = &call_card_opt {
                    if card.is_missed_or_failed {
                        if pal.is_dark {
                            Color32::from_rgb(38, 23, 30)
                        } else {
                            Color32::from_rgb(254, 242, 242)
                        }
                    } else {
                        pal.bg_elevated
                    }
                } else {
                    pal.bubble_out_bg
                };
                let stroke = if has_sticker || is_frameless_photo {
                    Stroke::NONE
                } else if is_anti_recalled_msg {
                    Stroke::new(1.2_f32, pal.warning)
                } else if let Some(card) = &call_card_opt {
                    let border_col = if card.is_missed_or_failed {
                        Color32::from_rgb(239, 68, 68).linear_multiply(0.55)
                    } else {
                        Color32::from_rgb(34, 197, 94).linear_multiply(0.55)
                    };
                    Stroke::new(1.2_f32, border_col)
                } else if !pal.is_dark {
                    Stroke::new(1.0_f32, Color32::from_rgb(199, 224, 255))
                } else {
                    Stroke::NONE
                };
                let rounding = Rounding::same(12.0);

                let mut card_action = None;
                let mut quote_action = None;
                let mut reaction_action = None;
                let mut failed_action: Option<BubbleAction> = None;
                let fr = egui::Frame::none()
                    .fill(fill)
                    .stroke(stroke)
                    .rounding(rounding)
                    .inner_margin(Margin::symmetric(h_margin, v_margin))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = ui.ctx().style().spacing.item_spacing;
                        ui.set_min_width(content_width);
                        ui.set_max_width(content_width);
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            quote_action = render_quote_block_with_media(
                                ui,
                                msg,
                                pal,
                                true,
                                content_width,
                                quoted_target,
                                Some(sticker_textures),
                                Some(loading_stickers),
                                Some(failed_stickers),
                            );
                            if let Some(card) = &call_card_opt {
                                card_action = render_call_card_widget(ui, card, pal, content_width);
                            } else if !render_sticker_widget(
                                ui,
                                msg,
                                sticker_textures,
                                loading_stickers,
                                failed_stickers,
                            ) {
                                card_action = render_message_body(
                                    ui,
                                    msg,
                                    thread_name,
                                    pal,
                                    true,
                                    content_width,
                                    sticker_textures,
                                    loading_stickers,
                                    emoji_textures,
                                    album,
                                    failed_stickers,
                                    preview,
                                    preview_loading,
                                    preview_error,
                                    md,
                                );
                            }
                            render_translation(ui, msg, pal);
                            if let Some(act) = render_reactions(ui, msg, pal, emoji_textures) {
                                reaction_action = Some(act);
                            }
                            let is_pending_or_failed = matches!(
                                msg.delivery,
                                crate::message_model::DeliveryState::Pending
                                    | crate::message_model::DeliveryState::Failed
                            );
                            if (show_timestamp || is_pending_or_failed)
                                && !has_sticker
                                && !is_frameless_photo
                            {
                                ui.add_space(if has_interactive_card { 8.0 } else { 3.5 });
                                let status_col = match msg.delivery {
                                    crate::message_model::DeliveryState::Pending => pal.text_muted,
                                    crate::message_model::DeliveryState::Failed => pal.danger_text,
                                    crate::message_model::DeliveryState::Read if is_latest_outgoing => {
                                        pal.primary
                                    }
                                    _ => pal.bubble_out_meta,
                                };
                                // Nhãn "(đã sửa)": tooltip liệt kê bản cũ; click handled
                                // qua menu "Xem lịch sử sửa" (BubbleAction::ShowEditHistory).
                                let status_str = format_delivery_status_label(
                                    &msg.time,
                                    msg.delivery,
                                    is_latest_outgoing,
                                    msg.edited,
                                    ui_en(),
                                );
                                let status_resp = ui.label(
                                    RichText::new(status_str).size(11.0).color(status_col),
                                );
                                if msg.edited {
                                    status_resp.on_hover_text(mt(
                                        "Tin này đã được sửa (thu hồi + gửi lại). Mở menu chuột phải → Xem lịch sử sửa.",
                                        "This message was edited (recalled + resent). Right-click → View edit history.",
                                    ));
                                }
                            }
                            if msg.delivery == crate::message_model::DeliveryState::Failed
                                && !msg.client_message_id.trim().is_empty()
                            {
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    let retry_lbl = mt("Thử lại", "Retry");
                                    if crate::gui::theme::a11y_compact_button(
                                        ui,
                                        RichText::new(retry_lbl).size(11.0).color(pal.primary).strong(),
                                        retry_lbl,
                                        crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                    )
                                    .clicked()
                                    {
                                        failed_action = Some(BubbleAction::RetryFailed);
                                    }
                                    if matches!(msg.kind, crate::message_model::MessageKind::Text)
                                        && !msg.text.trim().is_empty()
                                    {
                                        let edit_lbl = mt("Sửa", "Edit");
                                        if crate::gui::theme::a11y_compact_button(
                                            ui,
                                            RichText::new(edit_lbl).size(11.0).color(pal.text_secondary),
                                            edit_lbl,
                                            crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                        )
                                        .clicked()
                                        {
                                            failed_action = Some(BubbleAction::EditFailed);
                                        }
                                    }
                                    let discard_lbl = mt("Xóa", "Remove");
                                    if crate::gui::theme::a11y_compact_button(
                                        ui,
                                        RichText::new(discard_lbl).size(11.0).color(pal.danger_text),
                                        discard_lbl,
                                        crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                                    )
                                    .clicked()
                                    {
                                        failed_action = Some(BubbleAction::DiscardFailed);
                                    }
                                });
                            }
                            if !vanished {
                                if let Some(badge) = vanish_badge_label(vanish_remain) {
                                    if show_timestamp && !has_sticker && !is_frameless_photo {
                                        ui.add_space(1.0);
                                    }
                                    ui.label(
                                        RichText::new(badge).size(10.5).color(pal.text_muted).italics(),
                                    );
                                }
                            }
                        });
                    });
                if check_bubble_double_click_reply(
                    ui,
                    fr.response.rect,
                    has_interactive_card,
                    vanished,
                ) {
                    return Some(BubbleAction::Reply);
                }
                let hover_action = if !vanished && album.len() < 2 {
                    render_hover_reaction_bar(
                        ui,
                        fr.response.rect,
                        msg,
                        idx,
                        true,
                        pal,
                        emoji_textures,
                    )
                } else {
                    None
                };
                reaction_action
                    .or(quote_action)
                    .or(card_action)
                    .or(failed_action)
                    .or(hover_action)
                    // Album tiles open their own menus; a row-wide one would target photo 1.
                    .or_else(|| if album.len() >= 2 { None } else {
                        bubble_context_menu(
                            ui,
                            &fr.response,
                            msg,
                            idx,
                            pal,
                            emoji_textures,
                            has_interactive_card,
                            mt("Bạn", "You"),
                            pending_translate,
                        )
                    })
            });

            row_resp.inner
        });
        out_resp.inner
    } else {
        ui.horizontal_top(|ui| {
            let display_sender = if sender_is_name {
                &msg.sender
            } else {
                thread_name
            };
            let sender_accent = avatar_color_for(display_sender, false);

            // Sender Avatar (only on first message of a consecutive group)
            if let Some(av_rect) = allocate_incoming_avatar_slot(ui, !prev_same_sender) {
                paint_user_avatar(
                    ui.painter(),
                    av_rect.center(),
                    15.0,
                    display_sender,
                    false,
                    sender_avatar,
                    sticker_textures,
                    loading_stickers,
                );
            }

            let fill = if has_sticker || is_frameless_photo {
                Color32::TRANSPARENT
            } else if let Some(card) = &call_card_opt {
                if card.is_missed_or_failed {
                    if pal.is_dark {
                        Color32::from_rgb(38, 23, 30)
                    } else {
                        Color32::from_rgb(254, 242, 242)
                    }
                } else {
                    pal.bg_elevated
                }
            } else {
                pal.bubble_in_bg
            };
            let stroke = if has_sticker || is_frameless_photo {
                Stroke::NONE
            } else if is_anti_recalled_msg {
                Stroke::new(1.2_f32, pal.warning)
            } else if let Some(card) = &call_card_opt {
                let border_col = if card.is_missed_or_failed {
                    Color32::from_rgb(239, 68, 68).linear_multiply(0.55)
                } else {
                    Color32::from_rgb(34, 197, 94).linear_multiply(0.55)
                };
                Stroke::new(1.2_f32, border_col)
            } else {
                Stroke::new(1.0_f32, pal.bubble_in_border)
            };
            let rounding = Rounding::same(12.0);

            ui.vertical(|ui| {
                ui.set_max_width(total_bubble_w);
                let mut card_action = None;
                let mut quote_action = None;
                let mut sender_action = None;
                let mut reaction_action = None;
                let fr = egui::Frame::none()
                    .fill(fill)
                    .stroke(stroke)
                    .rounding(rounding)
                    .inner_margin(Margin::symmetric(h_margin, v_margin))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = ui.ctx().style().spacing.item_spacing;
                        ui.set_min_width(content_width);
                        ui.set_max_width(content_width);
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            if show_group_sender {
                                let sender_resp = ui
                                    .add(
                                        egui::Label::new(
                                            RichText::new(truncate_chars(display_sender, 22))
                                                .color(sender_accent)
                                                .size(12.0)
                                                .strong(),
                                        )
                                        .sense(Sense::click()),
                                    )
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(if ui_en() {
                                        format!("View {display_sender}'s profile")
                                    } else {
                                        format!("Xem thông tin {display_sender}")
                                    });
                                if sender_resp.clicked() {
                                    sender_action = Some(BubbleAction::OpenMentionProfile {
                                        name: display_sender.to_string(),
                                    });
                                }
                                ui.add_space(2.0);
                            }
                            quote_action = render_quote_block_with_media(
                                ui,
                                msg,
                                pal,
                                false,
                                content_width,
                                quoted_target,
                                Some(sticker_textures),
                                Some(loading_stickers),
                                Some(failed_stickers),
                            );
                            if let Some(card) = &call_card_opt {
                                card_action = render_call_card_widget(ui, card, pal, content_width);
                            } else if !render_sticker_widget(
                                ui,
                                msg,
                                sticker_textures,
                                loading_stickers,
                                failed_stickers,
                            ) {
                                card_action = render_message_body(
                                    ui,
                                    msg,
                                    thread_name,
                                    pal,
                                    false,
                                    content_width,
                                    sticker_textures,
                                    loading_stickers,
                                    emoji_textures,
                                    album,
                                    failed_stickers,
                                    preview,
                                    preview_loading,
                                    preview_error,
                                    md,
                                );
                            }
                            render_translation(ui, msg, pal);
                            if let Some(act) = render_reactions(ui, msg, pal, emoji_textures) {
                                reaction_action = Some(act);
                            }
                            if show_timestamp && !has_sticker && !is_frameless_photo {
                                ui.add_space(if has_interactive_card { 8.0 } else { 3.5 });
                                let ts = if msg.edited {
                                    format!("{} · {}", msg.time, mt("(đã sửa)", "(edited)"))
                                } else {
                                    msg.time.clone()
                                };
                                ui.label(
                                    RichText::new(ts)
                                        .color(pal.bubble_in_meta)
                                        .size(11.0),
                                );
                            }
                            if !vanished {
                                if let Some(badge) = vanish_badge_label(vanish_remain) {
                                    if show_timestamp && !has_sticker && !is_frameless_photo {
                                        ui.add_space(1.0);
                                    }
                                    ui.label(
                                        RichText::new(badge).size(10.5).color(pal.bubble_in_meta).italics(),
                                    );
                                }
                            }
                        });
                    });
                if check_bubble_double_click_reply(
                    ui,
                    fr.response.rect,
                    has_interactive_card,
                    vanished,
                ) {
                    return Some(BubbleAction::Reply);
                }
                let hover_action = if !vanished && album.len() < 2 {
                    render_hover_reaction_bar(
                        ui,
                        fr.response.rect,
                        msg,
                        idx,
                        false,
                        pal,
                        emoji_textures,
                    )
                } else {
                    None
                };
                reaction_action
                    .or(quote_action)
                    .or(sender_action)
                    .or(card_action)
                    .or(hover_action)
                    // Album tiles open their own menus; a row-wide one would target photo 1.
                    .or_else(|| if album.len() >= 2 { None } else {
                        bubble_context_menu(
                            ui,
                            &fr.response,
                            msg,
                            idx,
                            pal,
                            emoji_textures,
                            has_interactive_card,
                            display_sender,
                            pending_translate,
                        )
                    })
            })
            .inner
        })
        .inner
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum BubbleAction {
    Reply,
    JumpToQuoted(String),
    Forward,
    /// Open the "who reacted" dialog for this message.
    ShowReactions,
    React(&'static str),
    TogglePin,
    ToggleStar,
    ScheduleReminder,
    /// Mở editor sửa tin (chỉ text của mình, trong 15 phút).
    EditMessage,
    /// Mở modal lịch sử các bản cũ của tin đã sửa.
    ShowEditHistory,
    /// WaveA1: nhắc về tin này (modal chọn giờ). Xử lý ở workspace.
    RemindMessage,
    DeleteForMe,
    RecallForEveryone,
    CallAgain {
        is_video: bool,
    },
    OpenImagePopup {
        tex_key: String,
        full_url: String,
        title: String,
        sender: String,
        time: String,
    },
    OpenVideoPlayer {
        url: String,
        title: String,
        sender: String,
        time: String,
        thumb_key: Option<String>,
    },
    OpenFile {
        msg_id: String,
        url: String,
        file_name: String,
        local_path: Option<String>,
    },
    DownloadFile {
        msg_id: String,
        url: String,
        file_name: String,
        local_path: Option<String>,
    },
    RevealLocalFile {
        path: String,
    },
    ShowToast(String),
    /// Save a photo or video into the OS user's Downloads folder.
    SaveMedia {
        url: String,
        file_name: String,
    },
    RetryMediaFetch {
        key: String,
        url: String,
    },
    OpenMentionProfile {
        name: String,
    },
    /// An action picked on one photo of an album row; `idx` is that photo's message index.
    AlbumMember {
        idx: usize,
        action: Box<BubbleAction>,
    },
    /// Tải + trích text xem trước tài liệu trong app (chỉ khi bấm, không tự fetch).
    FetchDocPreview {
        url: String,
        file_name: String,
        msg_id: String,
        local_path: Option<String>,
    },
    /// Mở popup xem đầy đủ text đã trích (session-only).
    OpenDocViewer {
        msg_id: String,
        file_name: String,
    },
    PlayVoice {
        url: String,
        file_name: String,
        msg_id: String,
    },
    HydrateThreadHistory,
    Translate,
    TranslateFrom(&'static str),
    RetryFailed,
    EditFailed,
    DiscardFailed,
}

/// Borderless context-menu row: icon column + label, rounded hover fill only.
fn menu_item(ui: &mut egui::Ui, icon: &str, label: &str, text_color: Color32) -> egui::Response {
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
    if ui.is_rect_visible(rect) {
        if resp.hovered() {
            ui.painter().rect_filled(
                rect,
                Rounding::same(6.0),
                ui.visuals().widgets.hovered.weak_bg_fill,
            );
        }
        menu_item_paint(ui, rect, icon, label, text_color);
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

fn menu_item_paint(ui: &egui::Ui, rect: Rect, icon: &str, label: &str, text_color: Color32) {
    let painter = ui.painter();
    let font = FontId::proportional(13.0);
    painter.text(
        Pos2::new(rect.left() + 18.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        icon,
        font.clone(),
        text_color,
    );
    painter.text(
        Pos2::new(rect.left() + 36.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        text_color,
    );
}

/// Text-only flyout row (no icon column).
fn menu_text_item(ui: &mut egui::Ui, label: &str, text_color: Color32) -> egui::Response {
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
    if ui.is_rect_visible(rect) {
        if resp.hovered() {
            ui.painter().rect_filled(
                rect,
                Rounding::same(6.0),
                ui.visuals().widgets.hovered.weak_bg_fill,
            );
        }
        ui.painter().text(
            Pos2::new(rect.left() + 10.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            FontId::proportional(13.0),
            text_color,
        );
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

const BUBBLE_CTX_MENU_KEY: &str = "active_bubble_context_menu";
const BUBBLE_CTX_OPEN_TIME_KEY: &str = "bubble_context_menu_open_time";
const BUBBLE_TRANSLATE_SUB_KEY: &str = "bubble_translate_submenu";
const BUBBLE_FLYOUT_RECT_KEY: &str = "bubble_translate_flyout_rect";

#[derive(Debug, Clone, Copy, PartialEq)]
struct ContextMenuMetrics {
    inner_w: f32,
    outer_w: f32,
    outer_h: f32,
}

/// Compute context menu dimensions from rendered rows alone so hover flyouts never shift size.
fn compute_context_menu_metrics(msg: &ChatMessage, now_ms: i64) -> ContextMenuMetrics {
    let vanished = msg.text.trim() == crate::chat::VANISH_EXPIRED_TEXT;
    let has_reactions = !msg.reaction_summaries.is_empty() || !msg.reactions.is_empty();
    let inner_w = if has_reactions { 220.0_f32 } else { 196.0_f32 };
    let mut rows = 0_usize;
    if has_reactions && !vanished {
        rows += 1;
    }
    if !vanished {
        rows += 3;
    }
    if !vanished && !msg.text.trim().is_empty() {
        rows += 1;
    }
    rows += 2;
    if !vanished {
        rows += 2;
    }
    if !vanished && is_zalo_photo_message(msg) && photo_primary_url(msg).is_some() {
        rows += 2;
    }
    if !vanished && is_zalo_file_or_video_message(msg) {
        if msg.link_url.as_deref().is_some_and(|u| !u.is_empty()) {
            if matches!(
                classify_attachment(msg),
                Some(AttachmentKind::Voice | AttachmentKind::Audio)
            ) {
                rows += 1;
            }
            rows += 1;
        }
    }
    if crate::chat::can_edit_message(msg, now_ms) {
        rows += 1;
    }
    if msg.is_outgoing && msg.edited {
        rows += 1;
    }
    if !vanished
        && msg.is_outgoing
        && msg.text.trim() != "[Tin nhắn đã thu hồi]"
        && !msg.text.starts_with("[Đã thu hồi]")
    {
        rows += 1;
    }
    rows += 1;
    let outer_w = inner_w + 22.0;
    let outer_h = 76.0 + rows as f32 * 31.0;
    ContextMenuMetrics {
        inner_w,
        outer_w,
        outer_h,
    }
}

/// Clamp the context menu position within `screen` using its full outer width and height.
fn clamp_context_menu_pos(menu_pos: Pos2, screen: Rect, outer_w: f32, outer_h: f32) -> Pos2 {
    let min_x = screen.left() + 8.0;
    let max_x = (screen.right() - outer_w - 8.0).max(min_x);
    let min_y = screen.top() + 8.0;
    let max_y = (screen.bottom() - outer_h - 8.0).max(min_y);
    Pos2::new(menu_pos.x.clamp(min_x, max_x), menu_pos.y.clamp(min_y, max_y))
}

/// Compute screen-clamped position for the translate language flyout beside `outer_menu_rect`.
fn translate_flyout_pos(
    outer_menu_rect: Rect,
    row: Rect,
    screen: Rect,
    fly_w: f32,
    fly_h: f32,
) -> Pos2 {
    let fly_outer_w = fly_w + 14.0;
    let right_x = outer_menu_rect.right() + 4.0;
    let x = if right_x + fly_outer_w + 8.0 <= screen.right() {
        right_x
    } else {
        (outer_menu_rect.left() - 4.0 - fly_outer_w).max(screen.left() + 8.0)
    };
    let min_y = screen.top() + 8.0;
    let max_y = (screen.bottom() - fly_h - 8.0).max(min_y);
    let y = (row.top() - 6.0).clamp(min_y, max_y);
    Pos2::new(x, y)
}

/// True while `pos` travels horizontally or diagonally across the margin and gap toward `flyout`.
fn translate_corridor_contains(
    outer_menu_rect: Rect,
    row: Rect,
    flyout: Rect,
    pos: Pos2,
) -> bool {
    let full_y_min = row.top().min(flyout.top()) - 4.0;
    let full_y_max = row.bottom().max(flyout.bottom()) + 4.0;
    let pad_y_max = (row.bottom() + 20.0).min(full_y_max);
    if flyout.center().x >= outer_menu_rect.center().x {
        let in_gap = pos.x >= outer_menu_rect.right() - 1.0
            && pos.x <= flyout.left() + 1.0
            && pos.y >= full_y_min
            && pos.y <= full_y_max;
        let in_pad = pos.x >= row.right() - 1.0
            && pos.x <= outer_menu_rect.right()
            && pos.y >= full_y_min
            && pos.y <= pad_y_max;
        in_gap || in_pad
    } else {
        let in_gap = pos.x >= flyout.right() - 1.0
            && pos.x <= outer_menu_rect.left() + 1.0
            && pos.y >= full_y_min
            && pos.y <= full_y_max;
        let in_pad = pos.x >= outer_menu_rect.left()
            && pos.x <= row.left() + 1.0
            && pos.y >= full_y_min
            && pos.y <= pad_y_max;
        in_gap || in_pad
    }
}

/// Decide whether the translate submenu stays open across row hover, corridor travel, and flyout hover.
fn should_keep_translate_flyout_open(
    sub_open: bool,
    translate_hovered: bool,
    pointer_pos: Option<Pos2>,
    outer_menu_rect: Rect,
    translate_row: Option<Rect>,
    flyout_rect: Option<Rect>,
) -> bool {
    let Some(row) = translate_row else {
        return false;
    };
    if translate_hovered {
        return true;
    }
    if !sub_open {
        return false;
    }
    let Some(pos) = pointer_pos else {
        return true;
    };
    let in_row_band = pos.y >= row.top()
        && pos.y <= row.bottom()
        && pos.x >= outer_menu_rect.left()
        && pos.x <= outer_menu_rect.right();
    if in_row_band {
        return true;
    }
    if let Some(fr) = flyout_rect {
        if fr.expand(4.0).contains(pos) || translate_corridor_contains(outer_menu_rect, row, fr, pos)
        {
            return true;
        }
    }
    false
}

/// Dismiss the context menu when a pointer press/click lands outside both menu frame and open flyout.
fn should_dismiss_context_menu_on_pointer(
    now_time: f64,
    open_time: f64,
    pointer_pressed_or_clicked: bool,
    pointer_pos: Option<Pos2>,
    outer_menu_rect: Rect,
    flyout_rect: Option<Rect>,
    sub_open: bool,
) -> bool {
    if !pointer_pressed_or_clicked || now_time <= open_time + 0.05 {
        return false;
    }
    let Some(pos) = pointer_pos else {
        return false;
    };
    let in_main = outer_menu_rect.expand(2.0).contains(pos);
    let in_flyout = sub_open && flyout_rect.is_some_and(|r| r.expand(2.0).contains(pos));
    !in_main && !in_flyout
}

/// Open the bubble context menu from either right-click or the hover bar `...` button with synced keys.
fn open_bubble_context_menu(
    ctx: &egui::Context,
    msg_key: String,
    anchor_pos: Pos2,
    idx: usize,
    open_time: f64,
) {
    let hover_id = Id::new("active_hover_reaction_bubble");
    ctx.data_mut(|d| {
        d.insert_temp(Id::new(BUBBLE_CTX_MENU_KEY), (msg_key, anchor_pos, idx));
        d.insert_temp(Id::new(BUBBLE_CTX_OPEN_TIME_KEY), open_time);
        d.remove::<String>(hover_id);
        d.remove::<(String, Rect, u64)>(hover_id.with("state"));
        d.remove::<bool>(Id::new(BUBBLE_TRANSLATE_SUB_KEY));
        d.remove::<Rect>(Id::new(BUBBLE_FLYOUT_RECT_KEY));
    });
    ctx.request_repaint();
}

pub(super) fn bubble_context_menu(
    ui: &mut egui::Ui,
    bubble: &egui::Response,
    msg: &ChatMessage,
    idx: usize,
    pal: &ThemePalette,
    emoji_textures: &HashMap<String, TextureHandle>,
    _has_interactive_card: bool,
    display_sender: &str,
    pending_translate: bool,
) -> Option<BubbleAction> {
    let ctx_menu_key = Id::new(BUBBLE_CTX_MENU_KEY);
    let open_time_key = Id::new(BUBBLE_CTX_OPEN_TIME_KEY);
    let translate_sub_key = Id::new(BUBBLE_TRANSLATE_SUB_KEY);
    let flyout_rect_key = Id::new(BUBBLE_FLYOUT_RECT_KEY);
    let this_key = format!("{}_{}", msg.id, msg.ts);

    let bubble_focus_resp = ui.interact(
        bubble.rect,
        Id::new(("msg_bubble_focus", idx, msg.ts, &msg.id)),
        Sense::focusable_noninteractive(),
    );
    let trimmed_text = msg.text.trim();
    let bubble_summary = if trimmed_text == "[Tin nhắn đã thu hồi]"
        || (msg.is_outgoing && trimmed_text.starts_with("[Đã thu hồi]"))
    {
        recalled_display_label(ui_en())
    } else if !trimmed_text.is_empty() {
        truncate_chars(trimmed_text, 60).into_owned()
    } else {
        format!("{:?}", msg.kind)
    };
    let bubble_a11y = format!("{display_sender}: {bubble_summary}");
    bubble_focus_resp.widget_info({
        let bubble_a11y = bubble_a11y.clone();
        move || egui::WidgetInfo::labeled(egui::WidgetType::Other, true, bubble_a11y.clone())
    });
    ui.ctx().accesskit_node_builder(bubble_focus_resp.id, |b| {
        b.set_role(egui::accesskit::Role::ListBoxOption);
        b.set_name(bubble_a11y.clone());
    });
    if bubble_focus_resp.has_focus() {
        crate::gui::theme::draw_focus_ring(
            ui.painter(),
            bubble.rect,
            Rounding::same(12.0),
            pal,
            false,
        );
    }

    let (pointer_pos, secondary_clicked, current_time) = ui.ctx().input(|i| {
        (
            i.pointer.hover_pos().or(i.pointer.interact_pos()),
            i.pointer.button_clicked(egui::PointerButton::Secondary)
                || (i.pointer.button_clicked(egui::PointerButton::Primary)
                    && (i.modifiers.ctrl || i.modifiers.command)),
            i.time,
        )
    });
    let in_bubble = pointer_pos.map_or(false, |p| bubble.rect.contains(p));
    let kb_ctx_trigger =
        crate::gui::theme::a11y_context_menu_shortcut(ui, &bubble_focus_resp);

    if (in_bubble && secondary_clicked) || kb_ctx_trigger {
        let click_pos = if in_bubble && secondary_clicked {
            pointer_pos.unwrap_or(bubble.rect.left_top())
        } else {
            bubble.rect.center()
        };
        open_bubble_context_menu(ui.ctx(), this_key.clone(), click_pos, idx, current_time);
    }

    let active_menu: Option<(String, Pos2, usize)> = ui.ctx().data(|d| d.get_temp(ctx_menu_key));
    let Some((_, menu_pos, _)) = active_menu.filter(|(k, _, _)| k == &this_key) else {
        return None;
    };
    let mut action = None;
    let mut close_menu = false;

    let has_reactions = !msg.reaction_summaries.is_empty() || !msg.reactions.is_empty();
    let now_ms = crate::login::unix_now() * 1000;
    let metrics = compute_context_menu_metrics(msg, now_ms);
    let screen = ui.ctx().screen_rect();
    let menu_w = metrics.inner_w;
    let pos = clamp_context_menu_pos(menu_pos, screen, metrics.outer_w, metrics.outer_h);

    let mut translate_row: Option<Rect> = None;
    let mut translate_hovered = false;
    let area_resp = egui::Area::new(Id::new(("active_ctx_menu_area", idx, msg.ts, &msg.id)))
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .show(ui.ctx(), |ui| {
            let frame_resp = egui::Frame::none()
                .fill(if pal.is_dark {
                    Color32::from_rgb(33, 37, 43)
                } else {
                    Color32::WHITE
                })
                .stroke(Stroke::new(1.0_f32, pal.border))
                .rounding(Rounding::same(8.0))
                .shadow(egui::epaint::Shadow {
                    offset: Vec2::new(0.0, 4.0),
                    blur: 16.0,
                    spread: 0.0,
                    color: Color32::from_black_alpha(if pal.is_dark { 130 } else { 45 }),
                })
                .inner_margin(Margin::symmetric(10.0, 10.0))
                .show(ui, |ui| {
                    ui.set_width(menu_w);
                    ui.spacing_mut().item_spacing = Vec2::new(0.0, 1.0);
                    // No outlines on anything inside the menu; hover shows a soft fill.
                    {
                        let w = &mut ui.visuals_mut().widgets;
                        w.inactive.bg_stroke = Stroke::NONE;
                        w.inactive.weak_bg_fill = Color32::TRANSPARENT;
                        w.hovered.bg_stroke = Stroke::NONE;
                        w.active.bg_stroke = Stroke::NONE;
                    }

                    // Tin đã biến mất: vô hiệu mọi thao tác media/link (chỉ cho xoá).
                    let vanished =
                        msg.text.trim() == crate::chat::VANISH_EXPIRED_TEXT;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                        for &(code, key, tooltip) in &REACTION_LIST {
                            let btn_resp = if let Some(tex) = emoji_textures.get(key) {
                                let img =
                                    egui::Image::new(tex).fit_to_exact_size(Vec2::splat(18.0));
                                ui.add(egui::ImageButton::new(img).rounding(Rounding::same(4.0)))
                            } else {
                                ui.add(
                                    egui::Button::new(RichText::new(code).size(15.0))
                                        .fill(Color32::TRANSPARENT)
                                        .rounding(Rounding::same(4.0)),
                                )
                            };
                            let clicked = btn_resp.clicked();
                            btn_resp.on_hover_text(reaction_tooltip(key, tooltip, ui_en()));
                            if clicked {
                                action = Some(BubbleAction::React(code));
                                close_menu = true;
                            }
                        }
                        let clear_tip = mt("Bỏ thả cảm xúc", "Remove reaction");
                        if has_reactions {
                            let clear_resp = ui.add(
                                egui::Button::new(
                                    RichText::new(lucide::X).size(13.0).color(pal.text_muted),
                                )
                                .fill(Color32::TRANSPARENT)
                                .min_size(Vec2::splat(28.0))
                                .rounding(Rounding::same(6.0)),
                            );
                            let clear_resp = clear_resp.on_hover_text(clear_tip);
                            let (_, clear_act) = crate::gui::theme::a11y_button(
                                ui,
                                clear_resp,
                                clear_tip,
                                true,
                                pal,
                                Rounding::same(6.0),
                                false,
                            );
                            if clear_act {
                                action = Some(BubbleAction::React(
                                    crate::chat::CLEAR_REACTION_CODE,
                                ));
                                close_menu = true;
                            }
                        }
                    });
                    ui.separator();
                    if has_reactions
                        && !vanished
                        && menu_item(
                            ui,
                            lucide::X,
                            mt("Bỏ thả cảm xúc", "Remove reaction"),
                            pal.danger_text,
                        )
                        .clicked()
                    {
                        action = Some(BubbleAction::React(crate::chat::CLEAR_REACTION_CODE));
                        close_menu = true;
                    }
                    if !vanished
                        && menu_item(ui, lucide::QUOTE, mt("Trả lời", "Reply"), pal.text_primary)
                            .clicked()
                    {
                        action = Some(BubbleAction::Reply);
                        close_menu = true;
                    }

                    if !vanished
                        && menu_item(
                            ui,
                            lucide::FORWARD,
                            mt("Chia sẻ", "Forward"),
                            pal.text_primary,
                        )
                        .clicked()
                    {
                        action = Some(BubbleAction::Forward);
                        close_menu = true;
                    }

                    if !vanished
                        && menu_item(
                            ui,
                            lucide::COPY,
                            mt("Copy tin nhắn", "Copy message"),
                            pal.text_primary,
                        )
                        .clicked()
                    {
                        ui.ctx().copy_text(msg.text.clone());
                        close_menu = true;
                    }
                    // dịch"; đang pending → disable; còn lại chọn nguồn
                    // ("Tự động" = heuristic; Latin ngoài en nên chọn tay vì
                    // MyMemory autodetect không đáng tin).
                    if !vanished && !msg.text.trim().is_empty() {
                        if msg.translation.is_some() {
                            if menu_item(
                                ui,
                                lucide::GLOBE,
                                mt("Ẩn bản dịch", "Hide translation"),
                                pal.text_primary,
                            )
                            .clicked()
                            {
                                action = Some(BubbleAction::Translate);
                                close_menu = true;
                            }
                        } else if pending_translate {
                            ui.add_enabled_ui(false, |ui| {
                                menu_item(
                                    ui,
                                    lucide::GLOBE,
                                    mt("Đang dịch…", "Translating…"),
                                    pal.text_muted,
                                );
                            });
                        } else {
                            let sub_open: bool = ui
                                .ctx()
                                .data(|d| d.get_temp(translate_sub_key).unwrap_or(false));
                            let translate_label = mt("Dịch tin nhắn", "Translate message");
                            let resp =
                                menu_item(ui, lucide::GLOBE, translate_label, pal.text_primary);
                            if sub_open && !resp.hovered() {
                                // Keep the row highlighted while its flyout is open.
                                ui.painter().rect_filled(
                                    resp.rect,
                                    Rounding::same(6.0),
                                    ui.visuals().widgets.hovered.weak_bg_fill,
                                );
                                menu_item_paint(
                                    ui,
                                    resp.rect,
                                    lucide::GLOBE,
                                    translate_label,
                                    pal.text_primary,
                                );
                            }
                            ui.painter().text(
                                Pos2::new(resp.rect.right() - 12.0, resp.rect.center().y),
                                egui::Align2::CENTER_CENTER,
                                lucide::CHEVRON_RIGHT,
                                FontId::proportional(12.0),
                                pal.text_muted,
                            );
                            if resp.clicked() {
                                action = Some(BubbleAction::TranslateFrom("auto"));
                                close_menu = true;
                            }
                            // Hover opens the source-language flyout beside the menu.
                            if resp.hovered() {
                                translate_hovered = true;
                                ui.ctx().data_mut(|d| {
                                    d.insert_temp(translate_sub_key, true);
                                });
                            }
                            translate_row = Some(resp.rect);
                        }
                    }

                    let pin_label = if msg.is_pinned {
                        mt("Bỏ ghim tin nhắn", "Unpin message")
                    } else {
                        mt("Ghim tin nhắn", "Pin message")
                    };
                    if menu_item(ui, lucide::PIN, pin_label, pal.text_primary).clicked() {
                        action = Some(BubbleAction::TogglePin);
                        close_menu = true;
                    }

                    let star_label = if msg.is_starred {
                        mt("Bỏ lưu tin nhắn", "Unsave message")
                    } else {
                        mt("Lưu tin nhắn", "Save message")
                    };
                    if menu_item(ui, lucide::STAR, star_label, pal.text_primary).clicked() {
                        action = Some(BubbleAction::ToggleStar);
                        close_menu = true;
                    }

                    if !vanished
                        && menu_item(
                            ui,
                            lucide::BELL,
                            mt("Nhắc tôi về tin này", "Remind me about this"),
                            pal.text_primary,
                        )
                        .clicked()
                    {
                        action = Some(BubbleAction::RemindMessage);
                        close_menu = true;
                    }

                    if !vanished
                        && menu_item(
                            ui,
                            lucide::BELL,
                            mt("Hẹn giờ / Nhắc hẹn", "Schedule / Reminder"),
                            pal.text_primary,
                        )
                        .clicked()
                    {
                        action = Some(BubbleAction::ScheduleReminder);
                        close_menu = true;
                    }

                    if !vanished && is_zalo_photo_message(msg) {
                        if let Some(thumb_url) = photo_primary_url(msg) {
                            if menu_item(
                                ui,
                                lucide::SEARCH,
                                mt("Xem ảnh phóng to", "View full photo"),
                                pal.text_primary,
                            )
                            .clicked()
                            {
                                action = Some(BubbleAction::OpenImagePopup {
                                    tex_key: crate::gui::thumb_cache_key(thumb_url),
                                    full_url: msg
                                        .link_url
                                        .clone()
                                        .filter(|u| !u.is_empty())
                                        .unwrap_or_else(|| thumb_url.to_string()),
                                    title: msg
                                        .link_title
                                        .clone()
                                        .filter(|t| {
                                            !t.is_empty()
                                                && !t.starts_with("http://")
                                                && !t.starts_with("https://")
                                        })
                                        .unwrap_or_else(|| mt("Hình ảnh", "Image").to_string()),
                                    sender: if msg.is_outgoing {
                                        mt("Bạn", "You").to_string()
                                    } else {
                                        msg.sender.clone()
                                    },
                                    time: msg.time.clone(),
                                });
                                close_menu = true;
                            }
                            if menu_item(
                                ui,
                                lucide::DOWNLOAD,
                                mt("Tải ảnh về máy", "Download photo"),
                                pal.text_primary,
                            )
                            .clicked()
                            {
                                action = Some(BubbleAction::SaveMedia {
                                    url: msg
                                        .link_url
                                        .clone()
                                        .filter(|u| !u.is_empty())
                                        .unwrap_or_else(|| thumb_url.to_string()),
                                    file_name: msg.link_title.clone().unwrap_or_default(),
                                });
                                close_menu = true;
                            }
                        }
                    }

                    if !vanished && is_zalo_file_or_video_message(msg) {
                        let url_opt = msg.link_url.as_deref().filter(|u| !u.is_empty());
                        let url_str = url_opt.unwrap_or_default();
                        let resolved_name = crate::chat::resolve_attachment_file_name(
                            msg.link_title.as_deref(),
                            msg.text.trim(),
                            url_str,
                        );
                        let local_file = resolve_local_attachment_file(msg, &resolved_name);
                        if url_opt.is_some() || local_file.is_some() {
                            let save_verb = mt("Lưu", "Save");
                            let label = if resolved_name.chars().count() > 18 {
                                format!("{save_verb} \"{}…\"", truncate_chars(&resolved_name, 16))
                            } else {
                                format!("{save_verb} \"{resolved_name}\"")
                            };
                            if let Some(url) = url_opt {
                                if matches!(
                                    classify_attachment(msg),
                                    Some(AttachmentKind::Voice | AttachmentKind::Audio)
                                ) && menu_item(
                                    ui,
                                    lucide::MIC,
                                    mt("Nghe tin nhắn thoại", "Play voice message"),
                                    pal.text_primary,
                                )
                                .clicked()
                                {
                                    action = Some(BubbleAction::PlayVoice {
                                        url: url.to_string(),
                                        file_name: resolved_name.clone(),
                                        msg_id: msg.id.clone(),
                                    });
                                    close_menu = true;
                                }
                            }
                            let is_media = matches!(
                                classify_attachment(msg),
                                Some(AttachmentKind::Image | AttachmentKind::Video)
                            );
                            if is_media {
                                if let Some(url) = url_opt {
                                    if menu_item(
                                        ui,
                                        lucide::DOWNLOAD,
                                        mt("Tải về máy", "Download"),
                                        pal.text_primary,
                                    )
                                    .clicked()
                                    {
                                        action = Some(BubbleAction::SaveMedia {
                                            url: url.to_string(),
                                            file_name: resolved_name,
                                        });
                                        close_menu = true;
                                    }
                                }
                            } else if menu_item(ui, lucide::PAPERCLIP, &label, pal.text_primary)
                                .clicked()
                            {
                                action = Some(BubbleAction::DownloadFile {
                                    msg_id: msg.id.clone(),
                                    url: url_str.to_string(),
                                    file_name: resolved_name,
                                    local_path: local_file.map(|p| p.display().to_string()),
                                });
                                close_menu = true;
                            }
                        }
                    }

                    ui.separator();

                    // recall + gửi mới (hạn chế: bên kia thấy thu hồi + tin mới).
                    {
                        if crate::chat::can_edit_message(msg, now_ms)
                            && menu_item(ui, lucide::SLIDERS, mt("Sửa", "Edit"), pal.text_primary)
                                .clicked()
                        {
                            action = Some(BubbleAction::EditMessage);
                            close_menu = true;
                        }
                        if msg.is_outgoing
                            && msg.edited
                            && menu_item(
                                ui,
                                "🕘",
                                mt("Xem lịch sử sửa", "View edit history"),
                                pal.text_primary,
                            )
                            .clicked()
                        {
                            action = Some(BubbleAction::ShowEditHistory);
                            close_menu = true;
                        }
                    }

                    ui.separator();
                    if !vanished
                        && msg.is_outgoing
                        && msg.delivery != crate::message_model::DeliveryState::Failed
                        && msg.text.trim() != "[Tin nhắn đã thu hồi]"
                        && !msg.text.starts_with("[Đã thu hồi]")
                    {
                        if menu_item(
                            ui,
                            lucide::BAN,
                            mt("Thu hồi", "Recall"),
                            Color32::from_rgb(249, 115, 22),
                        )
                        .clicked()
                        {
                            action = Some(BubbleAction::RecallForEveryone);
                            close_menu = true;
                        }
                    }

                    if menu_item(
                        ui,
                        lucide::TRASH_2,
                        mt("Xóa chỉ ở phía tôi", "Delete for me"),
                        Color32::from_rgb(239, 68, 68),
                    )
                    .clicked()
                    {
                        action = Some(BubbleAction::DeleteForMe);
                        close_menu = true;
                    }
                });
            frame_resp.response.rect
        });
    let outer_menu_rect = area_resp.inner;

    let (hover_pos, interact_pos, pointer_pressed_or_clicked, esc_pressed, now_time) =
        ui.ctx().input(|i| {
            (
                i.pointer.hover_pos(),
                i.pointer.interact_pos(),
                i.pointer.any_pressed() || i.pointer.any_click(),
                i.key_pressed(egui::Key::Escape),
                i.time,
            )
        });
    let (prev_sub_open, prev_flyout_rect, open_time): (bool, Option<Rect>, f64) =
        ui.ctx().data(|d| {
            (
                d.get_temp(translate_sub_key).unwrap_or(false),
                d.get_temp(flyout_rect_key),
                d.get_temp(open_time_key).unwrap_or(0.0),
            )
        });

    let next_sub_open = if close_menu {
        false
    } else {
        should_keep_translate_flyout_open(
            prev_sub_open,
            translate_hovered,
            hover_pos,
            outer_menu_rect,
            translate_row,
            prev_flyout_rect,
        )
    };
    if next_sub_open != prev_sub_open {
        ui.ctx().data_mut(|d| {
            if next_sub_open {
                d.insert_temp(translate_sub_key, true);
            } else {
                d.remove::<bool>(translate_sub_key);
            }
        });
        ui.ctx().request_repaint();
    }

    let mut current_flyout_rect: Option<Rect> = None;
    match (next_sub_open && !close_menu, translate_row) {
        (true, Some(row)) => {
            const FLY_W: f32 = 150.0;
            const FLY_H: f32 = 314.0;
            let fly_pos = translate_flyout_pos(outer_menu_rect, row, screen, FLY_W, FLY_H);
            let shown = egui::Area::new(Id::new(("bubble_translate_flyout", idx, msg.ts, &msg.id)))
                .order(egui::Order::Foreground)
                .fixed_pos(fly_pos)
                .show(ui.ctx(), |ui| {
                    egui::Frame::none()
                        .fill(if pal.is_dark {
                            Color32::from_rgb(33, 37, 43)
                        } else {
                            Color32::WHITE
                        })
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .rounding(Rounding::same(8.0))
                        .shadow(egui::epaint::Shadow {
                            offset: Vec2::new(0.0, 4.0),
                            blur: 16.0,
                            spread: 0.0,
                            color: Color32::from_black_alpha(if pal.is_dark { 130 } else { 45 }),
                        })
                        .inner_margin(Margin::same(6.0))
                        .show(ui, |ui| {
                            ui.set_width(FLY_W);
                            ui.spacing_mut().item_spacing = Vec2::new(0.0, 1.0);
                            ui.label(
                                RichText::new(mt("Dịch từ ngôn ngữ", "Translate from"))
                                    .size(11.5)
                                    .color(pal.text_muted),
                            );
                            for (code, label) in [
                                ("auto", mt("Tự động nhận diện", "Auto-detect")),
                                ("en", mt("Tiếng Anh", "English")),
                                ("zh", mt("Tiếng Trung", "Chinese")),
                                ("ja", mt("Tiếng Nhật", "Japanese")),
                                ("ko", mt("Tiếng Hàn", "Korean")),
                                ("fr", mt("Tiếng Pháp", "French")),
                                ("es", mt("Tây Ban Nha", "Spanish")),
                                ("de", mt("Tiếng Đức", "German")),
                                ("ru", mt("Tiếng Nga", "Russian")),
                            ] {
                                if menu_text_item(ui, label, pal.text_primary).clicked() {
                                    action = Some(BubbleAction::TranslateFrom(code));
                                    close_menu = true;
                                }
                            }
                        });
                });
            let r = shown.response.rect;
            current_flyout_rect = Some(r);
            ui.ctx().data_mut(|d| d.insert_temp(flyout_rect_key, r));
        }
        _ => {
            ui.ctx().data_mut(|d| d.remove::<Rect>(flyout_rect_key));
        }
    }

    if !close_menu {
        let dismiss_pos = interact_pos.or(hover_pos);
        if esc_pressed
            || should_dismiss_context_menu_on_pointer(
                now_time,
                open_time,
                pointer_pressed_or_clicked,
                dismiss_pos,
                outer_menu_rect,
                current_flyout_rect,
                next_sub_open,
            )
        {
            close_menu = true;
        }
    }

    if close_menu {
        ui.ctx().data_mut(|d| {
            d.remove::<Rect>(flyout_rect_key);
            d.remove::<(String, Pos2, usize)>(ctx_menu_key);
            d.remove::<bool>(translate_sub_key);
            d.remove::<f64>(open_time_key);
        });
        ui.ctx().request_repaint();
    }

    action
}

pub(super) struct ResolvedQuoteView {
    pub(super) text: String,
    pub(super) thumb_url: Option<String>,
    pub(super) thumb_fallback_url: Option<String>,
    pub(super) sticker_key_url: Option<(String, String)>,
    pub(super) is_video: bool,
    pub(super) is_media_quote: bool,
}

fn quote_active_thumb_key(
    qv: &ResolvedQuoteView,
    failed_stickers: &HashMap<String, (u8, std::time::Instant)>,
) -> Option<(String, String)> {
    if let Some(ref primary) = qv.thumb_url {
        let pkey = crate::gui::thumb_cache_key(primary);
        if crate::gui::is_sticker_fetch_exhausted(failed_stickers, &pkey) {
            if let Some(ref fallback) = qv.thumb_fallback_url {
                return Some((
                    crate::gui::thumb_cache_key(fallback),
                    fallback.clone(),
                ));
            }
        }
        return Some((pkey, primary.clone()));
    }
    qv.sticker_key_url.clone()
}

/// Resolve display text and optional thumbnail URL for a quoted message block.
pub(super) fn resolve_quote_view(
    msg: &ChatMessage,
    quoted_target: Option<&ChatMessage>,
) -> Option<ResolvedQuoteView> {
    let wire_q = msg
        .wire_ref
        .fields
        .get("quote")
        .or_else(|| msg.history_source.as_ref().and_then(|v| v.pointer("/meta/quote")));
    let wire_parsed = wire_q.map(crate::chat::extract_quote_reply_fields);
    let wire_thumb = wire_q.and_then(crate::chat::extract_quote_thumb_url);

    let mut text = msg
        .reply_to_text
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|t| {
            if !crate::chat::is_missing_or_raw_quote_text(Some(t)) {
                Some(t.to_string())
            } else if let Some((_, _, Some(wt))) = &wire_parsed {
                Some(wt.clone())
            } else {
                crate::chat::normalize_quote_raw_msg(t)
            }
        });

    if text.is_none() {
        text = wire_parsed.and_then(|(_, _, wt)| wt);
    }
    if text.is_none() {
        if let Some(target) = quoted_target {
            let preview = crate::chat::quote_preview_text(target);
            if !preview.trim().is_empty() {
                text = Some(preview);
            }
        }
    }

    let mut final_text = text?;
    if crate::chat::is_device_local_image_uri(final_text.trim()) {
        final_text = "[Hình ảnh]".to_string();
    } else {
        let converted = crate::chat::text_emoticons_to_emoji(&final_text);
        if let std::borrow::Cow::Owned(s) = converted {
            final_text = s;
        }
    }
    let is_recalled_quote = matches!(
        final_text.trim(),
        "[Tin nhắn đã thu hồi]" | "[Tin nhắn đã bị xóa]" | "[Tin nhắn đã tự xóa]"
    );
    let is_video = !is_recalled_quote
        && (wire_thumb.as_ref().is_some_and(|(_, v)| *v)
            || quoted_target.is_some_and(|t| {
                classify_attachment(t) == Some(AttachmentKind::Video)
                    || t.kind == crate::message_model::MessageKind::Video
            }));
    let thumb_url = if is_recalled_quote {
        None
    } else {
        wire_thumb
            .map(|(u, _)| u)
            .or_else(|| {
                msg.reply_to_thumb
                    .as_deref()
                    .filter(|u| !u.is_empty())
                    .map(str::to_string)
            })
            .or_else(|| {
                quoted_target.and_then(|target| {
                    photo_primary_url(target)
                        .map(str::to_string)
                        .or_else(|| target.link_thumb.clone().filter(|u| !u.is_empty()))
                })
            })
    };
    let thumb_fallback_url = if is_recalled_quote {
        None
    } else {
        quoted_target
            .and_then(|t| t.link_url.as_deref())
            .filter(|u| {
                !u.is_empty()
                    && Some(*u) != thumb_url.as_deref()
                    && (crate::chat::is_zalo_photo_cdn_url(u)
                        || crate::chat::is_safe_external_image_url(u))
            })
            .map(str::to_string)
    };
    let sticker_key_url = if !is_recalled_quote && thumb_url.is_none() {
        quoted_target.and_then(|t| {
            let (sid, cid) = is_sticker_message(t)?;
            let url = t.sticker_image_url()?;
            Some((format!("stk_{cid}_{sid}"), url))
        })
    } else {
        None
    };
    let is_media_quote = !is_recalled_quote
        && (thumb_url.is_some()
            || sticker_key_url.is_some()
            || is_video
            || final_text.starts_with("[Hình ảnh]")
            || final_text.starts_with("[Photo]")
            || final_text.starts_with("[Ảnh]")
            || final_text.starts_with("[Video]")
            || final_text.starts_with("[Nhãn dán]"));

    Some(ResolvedQuoteView {
        text: final_text,
        thumb_url,
        thumb_fallback_url,
        sticker_key_url,
        is_video,
        is_media_quote,
    })
}

/// Quoted-message block shown at the top of a reply bubble,
/// with optional thumbnail fetching and `ResourceLru` protection.
pub(super) fn render_quote_block_with_media(
    ui: &mut egui::Ui,
    msg: &ChatMessage,
    pal: &ThemePalette,
    outgoing: bool,
    max_w: f32,
    quoted_target: Option<&ChatMessage>,
    sticker_textures: Option<&HashMap<String, TextureHandle>>,
    mut loading_stickers: Option<&mut HashSet<String>>,
    failed_stickers: Option<&HashMap<String, (u8, std::time::Instant)>>,
) -> Option<BubbleAction> {
    let qv = resolve_quote_view(msg, quoted_target)?;
    let (_text_col, meta_col) = if outgoing {
        (pal.bubble_out_text, pal.bubble_out_meta)
    } else {
        (pal.bubble_in_text, pal.bubble_in_meta)
    };
    let bar_col = Color32::from_rgb(102, 166, 255);
    let bg_col = if outgoing && pal.is_dark {
        Color32::from_rgba_unmultiplied(0, 0, 0, 42)
    } else if outgoing {
        Color32::from_rgba_unmultiplied(255, 255, 255, 150)
    } else if pal.is_dark {
        Color32::from_rgba_unmultiplied(0, 0, 0, 42)
    } else {
        Color32::from_rgb(229, 241, 255)
    };

    let empty_failed = HashMap::new();
    let failed_ref = failed_stickers.unwrap_or(&empty_failed);
    let mut thumb_tex: Option<TextureHandle> = None;
    if let (Some((tkey, url)), Some(textures)) = (quote_active_thumb_key(&qv, failed_ref), sticker_textures) {
        if let Some(loading) = loading_stickers.as_deref_mut() {
            crate::gui::queue_sticker_fetch(
                textures,
                loading,
                failed_ref,
                tkey.clone(),
                url,
            );
        }
        if let Some(tex) = textures.get(&tkey) {
            crate::gui::mark_texture_used(&tkey);
            let [tw, th] = tex.size();
            if tw > 2 && th > 2 {
                thumb_tex = Some(tex.clone());
            }
        }
    }

    let thumb_reserved = if thumb_tex.is_some() || qv.is_media_quote {
        42.0_f32
    } else {
        0.0_f32
    };
    let inner_col_w = (max_w - 28.0 - thumb_reserved).max(60.0);
    let frame = egui::Frame::none()
        .fill(bg_col)
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::symmetric(8.0, 5.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(3.0, 28.0), Sense::hover());
                ui.painter()
                    .rect_filled(bar_rect, Rounding::same(1.5), bar_col);
                if let Some(ref tex) = thumb_tex {
                    let thumb_img = egui::Image::new(tex)
                        .fit_to_exact_size(Vec2::splat(36.0))
                        .maintain_aspect_ratio(false)
                        .rounding(Rounding::same(5.0))
                        .sense(Sense::hover());
                    let img_resp = ui.add(thumb_img);
                    if qv.is_video {
                        ui.painter().circle_filled(
                            img_resp.rect.center(),
                            8.0,
                            Color32::from_rgba_unmultiplied(0, 0, 0, 145),
                        );
                        let c = img_resp.rect.center();
                        ui.painter().add(egui::Shape::convex_polygon(
                            vec![
                                Pos2::new(c.x - 2.5, c.y - 4.0),
                                Pos2::new(c.x - 2.5, c.y + 4.0),
                                Pos2::new(c.x + 4.0, c.y),
                            ],
                            Color32::WHITE,
                            Stroke::NONE,
                        ));
                    }
                } else if qv.is_media_quote {
                    let (box_r, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                    ui.painter().rect_filled(box_r, Rounding::same(5.0), pal.bg_hover);
                    ui.painter().rect_stroke(
                        box_r,
                        Rounding::same(5.0),
                        Stroke::new(1.0_f32, pal.border),
                    );
                    let ic = if qv.is_video {
                        lucide::FILM
                    } else if qv.sticker_key_url.is_some() || qv.text.starts_with("[Nhãn dán]") {
                        lucide::SMILE
                    } else {
                        lucide::IMAGE
                    };
                    draw_lucide_icon(
                        ui.painter(),
                        box_r.center(),
                        ic,
                        16.0,
                        pal.text_secondary,
                    );
                }
                ui.vertical(|ui| {
                    ui.set_width(inner_col_w);
                    let who = msg
                        .reply_to_sender
                        .as_deref()
                        .filter(|sn| !sn.is_empty() && !sn.chars().all(|c| c.is_ascii_digit()))
                        .unwrap_or_else(|| mt("Tin nhắn trích dẫn", "Quoted message"));
                    ui.label(RichText::new(who).color(bar_col).size(11.5).strong());
                    let q_disp = localize_placeholder_display(&qv.text, ui_en());
                    ui.add(
                        egui::Label::new(
                            RichText::new(truncate_chars(&q_disp, 84))
                                .color(meta_col)
                                .size(12.0),
                        )
                        .wrap(),
                    );
                });
            });
        });
    let reference = crate::message_navigation::message_reply_reference(msg);
    let response = ui.interact(
        frame.response.rect,
        frame.response.id.with("quote_jump"),
        Sense::click(),
    );
    let clicked = response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(mt(
            "Đi tới tin nhắn gốc đã tải",
            "Jump to original message",
        ))
        .clicked();
    ui.add_space(5.0);
    clicked.then(|| BubbleAction::JumpToQuoted(reference.unwrap_or_default()))
}

fn top_non_tooltip_layer_at(ctx: &egui::Context, pos: Pos2) -> Option<egui::LayerId> {
    let fast = ctx.layer_id_at(pos)?;
    if fast.order != egui::Order::Tooltip {
        return Some(fast);
    }
    let candidates: Vec<egui::LayerId> = ctx.memory(|m| {
        m.layer_ids()
            .filter(|l| l.order != egui::Order::Tooltip && m.areas().is_visible(l))
            .collect()
    });
    candidates.into_iter().rev().find(|l| {
        egui::AreaState::load(ctx, l.id)
            .is_some_and(|st| st.interactable && st.rect().contains(pos))
    })
}

fn point_in_reaction_hover_zone(bubble_rect: Rect, bar_rect: Rect, p: Pos2) -> bool {
    if bubble_rect.expand2(Vec2::new(6.0, 2.5)).contains(p)
        || bar_rect.expand2(Vec2::new(8.0, 6.0)).contains(p)
    {
        return true;
    }
    if bar_rect.right() <= bubble_rect.left() {
        Rect::from_min_max(
            Pos2::new(bar_rect.right() - 2.0, bar_rect.top() - 4.0),
            Pos2::new(bubble_rect.left() + 2.0, bar_rect.bottom() + 4.0),
        )
        .contains(p)
    } else if bar_rect.left() >= bubble_rect.right() {
        Rect::from_min_max(
            Pos2::new(bubble_rect.right() - 2.0, bar_rect.top() - 4.0),
            Pos2::new(bar_rect.left() + 2.0, bar_rect.bottom() + 4.0),
        )
        .contains(p)
    } else if bar_rect.bottom() <= bubble_rect.top() {
        Rect::from_min_max(
            Pos2::new(bar_rect.left() - 6.0, bar_rect.bottom() - 2.0),
            Pos2::new(bar_rect.right() + 6.0, bubble_rect.top() + 2.0),
        )
        .contains(p)
    } else if bar_rect.top() >= bubble_rect.bottom() {
        Rect::from_min_max(
            Pos2::new(bar_rect.left() - 6.0, bubble_rect.bottom() - 2.0),
            Pos2::new(bar_rect.right() + 6.0, bar_rect.top() + 2.0),
        )
        .contains(p)
    } else {
        false
    }
}

pub(super) fn render_hover_reaction_bar(
    ui: &mut egui::Ui,
    bubble_rect: Rect,
    msg: &ChatMessage,
    idx: usize,
    outgoing: bool,
    pal: &ThemePalette,
    emoji_textures: &HashMap<String, TextureHandle>,
) -> Option<BubbleAction> {
    let hover_id = Id::new("active_hover_reaction_bubble");
    let hover_state_id = hover_id.with("state");
    let modal_open = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(Id::new("chat_overlay_modal_open")))
        .unwrap_or(false);
    let ctx_menu_open: bool = ui.ctx().data(|d| {
        d.get_temp::<(String, Pos2, usize)>(Id::new("active_bubble_context_menu"))
            .is_some()
    });
    if ctx_menu_open || modal_open || ui.memory(|m| m.any_popup_open()) {
        ui.ctx().data_mut(|d| {
            d.remove::<String>(hover_id);
            d.remove::<(String, Rect, u64)>(hover_state_id);
        });
        return None;
    }

    let bar_w = 119.0_f32;
    let bar_h = 28.0_f32;

    let clip_right = ui.clip_rect().right();
    let clip_left = ui.clip_rect().left();
    let lo = clip_left + 8.0;
    let hi = (clip_right - bar_w - 8.0).max(lo);
    let side_gap = 6.0_f32;
    let fits_left = outgoing && bubble_rect.left() - side_gap - bar_w >= lo;
    let fits_right = !outgoing && bubble_rect.right() + side_gap + bar_w <= clip_right - 8.0;

    let (x, y) = if fits_left {
        (
            bubble_rect.left() - side_gap - bar_w,
            (bubble_rect.center().y - bar_h * 0.5)
                .clamp(ui.clip_rect().top() + 4.0, (ui.clip_rect().bottom() - bar_h - 4.0).max(ui.clip_rect().top() + 4.0)),
        )
    } else if fits_right {
        (
            bubble_rect.right() + side_gap,
            (bubble_rect.center().y - bar_h * 0.5)
                .clamp(ui.clip_rect().top() + 4.0, (ui.clip_rect().bottom() - bar_h - 4.0).max(ui.clip_rect().top() + 4.0)),
        )
    } else {
        let fx = if outgoing {
            (bubble_rect.right() - bar_w).clamp(lo, hi)
        } else {
            let desired_x = (bubble_rect.right() - bar_w).max(bubble_rect.left());
            desired_x.clamp(lo, hi)
        };
        let fy = if bubble_rect.top() >= ui.clip_rect().top() + bar_h + 6.0 {
            bubble_rect.top() - bar_h - 4.0
        } else {
            bubble_rect.bottom() + 4.0
        };
        (fx, fy)
    };

    let bar_rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(bar_w, bar_h));

    let msg_key = format!("{}_{}_{}", msg.id, msg.ts, idx);
    let bar_area_id = Id::new(("hover_reaction_bar", idx, msg.ts, &msg.id));
    let bar_layer_id = egui::LayerId::new(egui::Order::Foreground, bar_area_id);

    let pointer_pos = ui
        .ctx()
        .input(|i| i.pointer.hover_pos().or(i.pointer.interact_pos()));
    let top_layer = pointer_pos.and_then(|p| top_non_tooltip_layer_at(ui.ctx(), p));
    let pointer_hits_chat = top_layer.is_none_or(|l| l == ui.layer_id());
    let pointer_hits_chat_or_bar =
        top_layer.is_none_or(|l| l == ui.layer_id() || l == bar_layer_id);
    let in_hover_zone = pointer_hits_chat_or_bar
        && pointer_pos.is_some_and(|p| point_in_reaction_hover_zone(bubble_rect, bar_rect, p));
    let bubble_hit_rect = bubble_rect.expand2(Vec2::new(4.0, 2.0));
    let in_bubble = pointer_hits_chat
        && pointer_pos.is_some_and(|p| bubble_hit_rect.contains(p));

    let frame_now = ui.ctx().cumulative_pass_nr();
    let active_state: Option<(String, Rect, u64)> = ui.ctx().data(|d| d.get_temp(hover_state_id));
    let active_key: Option<String> = ui.ctx().data(|d| d.get_temp(hover_id));

    let claimed_this_frame = active_state
        .as_ref()
        .is_some_and(|(key, _, seen)| *seen == frame_now && key != &msg_key);
    let pointer_on_other_bar = match (&active_state, pointer_pos) {
        (Some((key, rect, seen)), Some(p)) => {
            key != &msg_key
                && frame_now.saturating_sub(*seen) <= 2
                && rect.expand2(Vec2::new(8.0, 6.0)).contains(p)
        }
        _ => false,
    };

    let should_show = if active_key.as_deref() == Some(&msg_key) {
        if in_hover_zone {
            true
        } else {
            ui.ctx().data_mut(|d| {
                d.remove::<String>(hover_id);
                d.remove::<(String, Rect, u64)>(hover_state_id);
            });
            false
        }
    } else if in_bubble && !claimed_this_frame && !pointer_on_other_bar {
        ui.ctx()
            .data_mut(|d| d.insert_temp(hover_id, msg_key.clone()));
        true
    } else {
        false
    };

    if !should_show {
        return None;
    }
    ui.ctx()
        .data_mut(|d| d.insert_temp(hover_state_id, (msg_key.clone(), bar_rect, frame_now)));

    let mut action = None;

    egui::Area::new(bar_area_id)
        .order(egui::Order::Foreground)
        .movable(false)
        .default_pos(Pos2::new(x, y))
        .default_size(Vec2::new(bar_w, bar_h))
        .fixed_pos(Pos2::new(x, y))
        .show(ui.ctx(), |ui| {
            egui::Frame::none()
                .fill(if pal.is_dark {
                    Color32::from_rgb(33, 37, 43)
                } else {
                    Color32::WHITE
                })
                .stroke(Stroke::new(1.0_f32, pal.border))
                .rounding(Rounding::same(8.0))
                .shadow(egui::epaint::Shadow {
                    offset: Vec2::new(0.0, 2.0),
                    blur: 8.0,
                    spread: 0.0,
                    color: Color32::from_black_alpha(if pal.is_dark { 100 } else { 28 }),
                })
                .inner_margin(Margin::symmetric(5.0, 2.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(3.0, 0.0);

                        let (h_rect, h_resp) =
                            ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                        if h_resp.hovered() {
                            ui.painter().rect_filled(h_rect, Rounding::same(6.0), pal.bg_hover);
                        }
                        if let Some(tex) = emoji_textures.get("heart") {
                            let icon = Rect::from_center_size(
                                h_rect.center(),
                                Vec2::splat(15.0),
                            );
                            ui.painter().image(
                                tex.id(),
                                icon,
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        } else {
                            ui.painter().text(
                                h_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                "❤",
                                FontId::proportional(13.0),
                                pal.danger_text,
                            );
                        }
                        let heart_lbl = mt(
                            "Thả tim · chuột phải vào tin để chọn cảm xúc khác",
                            "React with heart · right-click message for more reactions",
                        );
                        let h_resp = h_resp
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(heart_lbl);
                        let (_, h_act) = crate::gui::theme::a11y_button(
                            ui,
                            h_resp,
                            mt("Thả tim", "React with heart"),
                            true,
                            pal,
                            Rounding::same(6.0),
                            false,
                        );
                        if h_act {
                            action = Some(BubbleAction::React("❤️"));
                        }

                        let (r_rect, r_resp) =
                            ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                        if r_resp.hovered() {
                            ui.painter().rect_filled(r_rect, Rounding::same(6.0), pal.bg_hover);
                        }
                        ui.painter().text(
                            r_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            lucide::QUOTE,
                            FontId::proportional(13.5),
                            if r_resp.hovered() { pal.text_primary } else { pal.text_secondary },
                        );
                        let rep_lbl = mt("Trả lời", "Reply");
                        let r_resp = r_resp
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(rep_lbl);
                        let (_, r_act) = crate::gui::theme::a11y_button(
                            ui,
                            r_resp,
                            rep_lbl,
                            true,
                            pal,
                            Rounding::same(6.0),
                            false,
                        );
                        if r_act {
                            action = Some(BubbleAction::Reply);
                        }

                        let (f_rect, f_resp) =
                            ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                        if f_resp.hovered() {
                            ui.painter().rect_filled(f_rect, Rounding::same(6.0), pal.bg_hover);
                        }
                        ui.painter().text(
                            f_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            lucide::FORWARD,
                            FontId::proportional(13.5),
                            if f_resp.hovered() { pal.text_primary } else { pal.text_secondary },
                        );
                        let fwd_lbl = mt("Chia sẻ", "Forward");
                        let f_resp = f_resp
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(fwd_lbl);
                        let (_, f_act) = crate::gui::theme::a11y_button(
                            ui,
                            f_resp,
                            fwd_lbl,
                            true,
                            pal,
                            Rounding::same(6.0),
                            false,
                        );
                        if f_act {
                            action = Some(BubbleAction::Forward);
                        }

                        // 3. More Options (`...` -> crisp vector dots, opens full message menu)
                        let (m_rect, m_resp) =
                            ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                        if m_resp.hovered() {
                            ui.painter().rect_filled(m_rect, Rounding::same(6.0), pal.bg_hover);
                        }
                        let dot_col = if m_resp.hovered() {
                            pal.text_primary
                        } else {
                            pal.text_secondary
                        };
                        let mc = m_rect.center();
                        for dx in [-4.2_f32, 0.0, 4.2] {
                            ui.painter()
                                .circle_filled(Pos2::new(mc.x + dx, mc.y), 1.4, dot_col);
                        }
                        let menu_anchor = m_rect.left_bottom();
                        let more_lbl = mt("Thêm tùy chọn", "More options");
                        let m_resp = m_resp
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(more_lbl);
                        let (m_resp, m_key_act) = crate::gui::theme::a11y_button(
                            ui,
                            m_resp,
                            more_lbl,
                            true,
                            pal,
                            Rounding::same(6.0),
                            false,
                        );
                        if m_resp.clicked() || m_key_act {
                            let current_time = ui.ctx().input(|i| i.time);
                            open_bubble_context_menu(
                                ui.ctx(),
                                msg_key.clone(),
                                menu_anchor,
                                idx,
                                current_time,
                            );
                        }
                    });
                });
        });

    if action.is_some() {
        ui.ctx().data_mut(|d| d.remove::<String>(hover_id));
        ui.ctx().request_repaint();
    }

    action
}

/// Vẽ bản dịch dưới tin gốc: đường kẻ + text nghiêng màu muted.
pub(super) fn render_translation(ui: &mut egui::Ui, msg: &ChatMessage, pal: &ThemePalette) {
    let Some(tr) = msg.translation.as_deref().filter(|t| !t.trim().is_empty()) else {
        return;
    };
    ui.add_space(4.0);
    ui.separator();
    ui.label(
        RichText::new(format!("🌐 {tr}"))
            .size(12.5)
            .color(pal.text_muted)
            .italics(),
    );
}

pub(super) fn render_reactions(
    ui: &mut egui::Ui,
    msg: &ChatMessage,
    pal: &ThemePalette,
    emoji_textures: &HashMap<String, TextureHandle>,
) -> Option<BubbleAction> {
    // Pin badge display parked until server-side pinning is fully integrated (avoid showing mock data).
    let has_pin = false;
    let has_star = msg.is_starred;
    let has_react = !msg.reactions.is_empty() || !msg.reaction_summaries.is_empty();

    if !has_pin && !has_star && !has_react {
        return None;
    }

    // Clicking the summary pill opens the "who reacted" dialog.
    let mut action: Option<BubbleAction> = None;
    ui.add_space(3.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 2.0);

        if has_star {
            egui::Frame::none()
                .fill(pal.soft_tint(pal.reaction_star))
                .stroke(Stroke::new(1.0_f32, pal.reaction_star))
                .rounding(Rounding::same(8.0))
                .inner_margin(Margin::symmetric(5.0, 2.0))
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(lucide::STAR)
                                .size(11.0)
                                .color(pal.reaction_star)
                                .strong(),
                        )
                        .selectable(false)
                        .wrap_mode(egui::TextWrapMode::Extend),
                    )
                    .on_hover_text(mt("Tin nhắn đã đánh dấu", "Starred message"));
                });
        }

        if has_react {
            let mut items: Vec<(String, u64)> = Vec::new();
            if !msg.reaction_summaries.is_empty() {
                for s in &msg.reaction_summaries {
                    if s.count > 0 {
                        if let Some(pos) = items.iter().position(|(e, _)| e == &s.emoji) {
                            items[pos].1 = items[pos].1.saturating_add(s.count);
                        } else {
                            items.push((s.emoji.clone(), s.count));
                        }
                    }
                }
            } else {
                for r in &msg.reactions {
                    if let Some(pos) = items.iter().position(|(e, _)| e == r) {
                        items[pos].1 = items[pos].1.saturating_add(1);
                    } else {
                        items.push((r.clone(), 1));
                    }
                }
            }
            // Most used first, so the pill shows the dominant icons.
            items.sort_by(|a, b| b.1.cmp(&a.1));
            let total: u64 = items.iter().map(|(_, c)| *c).sum();

            if total > 0 {
                // One compact pill like Zalo: up to 3 icons + the total. Separate pills per icon
                // grew wider than a sticker bubble and were clipped at the window edge.
            let fr_resp = egui::Frame::none()
                .fill(pal.bg_elevated)
                .stroke(Stroke::new(1.0_f32, pal.border))
                .rounding(Rounding::same(17.5))
                .inner_margin(Margin::symmetric(8.0, 3.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(2.0, 0.0);
                            for (emoji, _) in items.iter().take(3) {
                                let key = emoji_to_tex_key(emoji);
                                if let Some(tex) = emoji_textures.get(key) {
                                    ui.add(
                                        egui::Image::new(tex).fit_to_exact_size(Vec2::splat(15.0)),
                                    );
                                } else {
                                    ui.label(RichText::new(emoji).size(12.5));
                                }
                            }
                            ui.add_space(2.0);
                            ui.label(
                                RichText::new(total.to_string())
                                    .size(11.0)
                                    .color(pal.text_primary)
                                    .strong(),
                            );
                        });
                    })
                    .response;
                let pill_resp = ui.interact(
                    fr_resp.rect,
                    Id::new(("react_pill", &msg.id, msg.ts)),
                    Sense::click(),
                );
                if pill_resp.clicked() {
                    action = Some(BubbleAction::ShowReactions);
                } else if pill_resp.secondary_clicked() {
                    action = Some(BubbleAction::React(crate::chat::CLEAR_REACTION_CODE));
                }
                pill_resp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_ui(|ui| {
                        // Per-reaction breakdown with the real icons instead of plain text.
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);
                            for (emoji, count) in &items {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(3.0, 0.0);
                                    match emoji_textures.get(emoji_to_tex_key(emoji)) {
                                        Some(tex) => {
                                            ui.add(
                                                egui::Image::new(tex)
                                                    .fit_to_exact_size(Vec2::splat(18.0)),
                                            );
                                        }
                                        None => {
                                            ui.label(RichText::new(emoji).size(14.0));
                                        }
                                    }
                                    ui.label(RichText::new(count.to_string()).size(12.5).strong());
                                });
                            }
                        });
                    });
            }
        }
    });

    action
}

#[cfg(test)]
mod preview_tests {
    use super::*;

    #[test]
    fn doc_preview_card_shows_limit_error_and_opens_next_document() {
        let ctx = egui::Context::default();
        let palette = ThemePalette::dark();
        let msg = ChatMessage {
            id: "preview-message".to_string(),
            ..Default::default()
        };

        let render = |events, preview, error| {
            let mut action = None;
            let output = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        action = render_doc_card(
                            ui,
                            &msg,
                            AttachmentKind::Word,
                            "example.docx",
                            Color32::WHITE,
                            &palette,
                            preview,
                            false,
                            error,
                        );
                    });
                },
            );
            (output, action)
        };
        let find_text = |output: &egui::FullOutput, text: &str| {
            output.shapes.iter().find_map(|clip| match &clip.shape {
                egui::Shape::Text(shape) if shape.galley.text() == text => {
                    Some(shape.pos + shape.galley.rect.center().to_vec2())
                }
                _ => None,
            })
        };

        let (failed, _) = render(vec![], None, Some("File quá lớn để xem trước"));
        assert!(find_text(&failed, "Lỗi: File quá lớn để xem trước").is_some());

        let (ready, _) = render(vec![], Some("Hello"), None);
        assert!(find_text(&ready, "Hello").is_some());
        let button = find_text(&ready, "Xem đầy đủ").unwrap();
        let click = |pressed| egui::Event::PointerButton {
            pos: button,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let (_, action) = render(
            vec![egui::Event::PointerMoved(button), click(true), click(false)],
            Some("Hello"),
            None,
        );
        assert!(matches!(
            action,
            Some(BubbleAction::OpenDocViewer { msg_id, file_name })
                if msg_id == "preview-message" && file_name == "example.docx"
        ));
    }

    #[test]
    fn clipboard_paste_gate_deduplicates_win32_edge_then_egui_paste() {
        let mut gate = ClipboardPasteGate::default();
        assert!(gate.poll(true, 10.000, false, Some(true)));
        assert!(!gate.poll(true, 10.016, true, Some(true)));
        assert!(!gate.poll(true, 10.032, true, Some(false)));
    }

    #[test]
    fn clipboard_paste_gate_deduplicates_egui_paste_then_win32_edge() {
        let mut gate = ClipboardPasteGate::default();
        assert!(gate.poll(true, 20.000, true, Some(false)));
        assert!(!gate.poll(true, 20.016, false, Some(true)));
        assert!(!gate.poll(true, 20.050, false, Some(true)));
    }

    #[test]
    fn clipboard_paste_gate_allows_second_deliberate_paste_after_window() {
        let mut gate = ClipboardPasteGate::default();
        assert!(gate.poll(true, 30.000, false, Some(true)));
        assert!(!gate.poll(true, 30.016, true, Some(true)));
        assert!(!gate.poll(true, 30.100, false, Some(false)));
        assert!(gate.poll(true, 30.300, false, Some(true)));
    }

    #[test]
    fn clipboard_paste_gate_resets_win32_edge_when_unfocused() {
        let mut gate = ClipboardPasteGate::default();
        assert!(gate.poll(true, 40.000, false, Some(true)));
        assert!(!gate.poll(false, 40.100, false, None));
        assert!(gate.poll(true, 40.400, false, Some(true)));
    }

    #[test]
    fn clipboard_paste_ignores_key_repeat_events() {
        let ctx = egui::Context::default();
        let ctrl_v = |repeat| egui::Event::Key {
            key: Key::V,
            physical_key: Some(Key::V),
            pressed: true,
            repeat,
            modifiers: egui::Modifiers {
                ctrl: true,
                ..Default::default()
            },
        };
        let mut first = false;
        let _ = ctx.run(
            egui::RawInput {
                focused: true,
                time: Some(50.0),
                events: vec![ctrl_v(false)],
                ..Default::default()
            },
            |ctx| {
                first = ctx.input(egui_paste_event_triggered);
            },
        );
        assert!(first, "initial Ctrl+V press must trigger");

        let mut repeated = true;
        let _ = ctx.run(
            egui::RawInput {
                focused: true,
                time: Some(50.4),
                events: vec![ctrl_v(true)],
                ..Default::default()
            },
            |ctx| {
                repeated = ctx.input(egui_paste_event_triggered);
            },
        );
        assert!(!repeated, "OS key-repeat Ctrl+V must not re-trigger paste");
    }

    #[test]
    fn classify_and_preview_doc_handles_size_suffixed_outgoing_titles() {
        let pdf_msg = ChatMessage {
            id: "pdf-1".to_string(),
            text: "[Tập tin] Flight Booking CTA Preference Test Report.pdf".to_string(),
            kind: crate::message_model::MessageKind::File,
            link_url: Some("https://cdn.example.com/flight.pdf".to_string()),
            link_title: Some("Flight Booking CTA Preference Test Report.pdf (183.1 KB)".to_string()),
            link_src: Some("Tập tin Zalo".to_string()),
            ..Default::default()
        };
        assert!(matches!(classify_attachment(&pdf_msg), Some(AttachmentKind::Pdf)));

        let ppt_msg = ChatMessage {
            id: "ppt-1".to_string(),
            text: "[Tập tin] 4B-Trees2.ppt".to_string(),
            kind: crate::message_model::MessageKind::File,
            link_url: Some("https://cdn.example.com/trees.ppt".to_string()),
            link_title: Some("4B-Trees2.ppt (1.4 MB)".to_string()),
            link_src: Some("Tập tin Zalo".to_string()),
            ..Default::default()
        };
        assert!(matches!(classify_attachment(&ppt_msg), Some(AttachmentKind::PowerPoint)));

        assert!(previewable_ext("Flight Booking CTA Preference Test Report.pdf"));
        assert!(previewable_ext("Flight Booking CTA Preference Test Report.pdf (183.1 KB)"));
        assert!(previewable_ext("4B-Trees2.ppt"));
        assert!(previewable_ext("4B-Trees2.ppt (1.4 MB)"));
        assert!(!previewable_ext("pdf"));

        let resolved_ppt = crate::chat::resolve_attachment_file_name(
            ppt_msg.link_title.as_deref(),
            &ppt_msg.text,
            ppt_msg.link_url.as_deref().unwrap_or_default(),
        );
        assert_eq!(resolved_ppt, "4B-Trees2.ppt");

        let ctx = egui::Context::default();
        let palette = ThemePalette::dark();
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = render_doc_card(
                    ui,
                    &ppt_msg,
                    classify_attachment(&ppt_msg).expect("classified ppt"),
                    &resolved_ppt,
                    Color32::WHITE,
                    &palette,
                    None,
                    false,
                    None,
                );
            });
        });
        let texts: Vec<String> = output
            .shapes
            .iter()
            .filter_map(|clip| match &clip.shape {
                egui::Shape::Text(shape) => Some(shape.galley.text().to_string()),
                _ => None,
            })
            .collect();
        assert!(
            texts.iter().any(|t| t == "Bài thuyết trình · PPT"),
            "expected PowerPoint subtitle, got {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t == "Xem trước"),
            "expected Xem trước button, got {texts:?}"
        );
        assert!(
            !texts.iter().any(|t| t.contains("4 MB)")),
            "must not leak truncated size as extension, got {texts:?}"
        );
    }

    #[test]
    fn normalize_external_http_url_accepts_http_and_safe_domains_only() {
        assert_eq!(
            normalize_external_http_url("  https://zalo.me/abc?x=1#y  "),
            Ok("https://zalo.me/abc?x=1#y".to_string())
        );
        assert_eq!(
            normalize_external_http_url("HTTP://example.com:8080/path"),
            Ok("http://example.com:8080/path".to_string())
        );
        assert_eq!(
            normalize_external_http_url("www.example.com/a/b"),
            Ok("https://www.example.com/a/b".to_string())
        );
        assert_eq!(
            normalize_external_http_url("example.com:8443/path"),
            Ok("https://example.com:8443/path".to_string())
        );
        assert_eq!(
            normalize_external_http_url("en.wikipedia.org/wiki/Portal:Contents"),
            Ok("https://en.wikipedia.org/wiki/Portal:Contents".to_string())
        );

        for rejected in [
            "",
            "   ",
            "file:///C:/Windows/System32/calc.exe",
            "file://server/share/payload.exe",
            r"C:\Windows\System32\calc.exe",
            "C:/Windows/calc.exe",
            "D:calc.exe",
            r"\\server\share\file.exe",
            "/etc/passwd",
            "//server/share/file",
            "javascript:alert(1.0)",
            "vbscript:foo.bar",
            "data:text/html,1.0",
            "mailto:user@example.com",
            "user@example.com",
            "https:///etc/passwd",
            r"https://\evil\share",
            "https://example.com\ncalc",
            "https://example .com/foo",
            "foo/bar.com",
            ".hidden",
            "example.com:99999/foo",
            "evil.scheme:payload",
        ] {
            assert!(
                normalize_external_http_url(rejected).is_err(),
                "expected rejection for {rejected:?}"
            );
        }
    }

    #[test]
    fn validate_local_media_file_rejects_unc_missing_and_executables() {
        let base = std::env::temp_dir().join(format!(
            "ctdozlite_media_guard_test_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&base);

        let good_mp4 = base.join("clip.mp4");
        assert!(std::fs::write(&good_mp4, b"mp4").is_ok());
        assert!(validate_local_media_file(&good_mp4).is_ok());

        let no_ext = base.join("clip");
        assert!(std::fs::write(&no_ext, b"raw").is_ok());
        assert!(validate_local_media_file(&no_ext).is_err());

        for ext in [
            "exe", "EXE", "bat", "cmd", "ps1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "hta",
            "scr", "msi", "msp", "com", "pif", "lnk", "url", "scf", "jar", "cpl", "reg", "dll",
            "inf", "chm",
        ] {
            let bad = base.join(format!("payload.{ext}"));
            assert!(std::fs::write(&bad, b"x").is_ok());
            assert!(
                validate_local_media_file(&bad).is_err(),
                "expected extension .{ext} to be rejected"
            );
        }

        assert!(validate_local_media_file(std::path::Path::new("")).is_err());
        assert!(validate_local_media_file(std::path::Path::new(r"\\server\share\v.mp4")).is_err());
        assert!(validate_local_media_file(std::path::Path::new("//server/share/v.mp4")).is_err());
        assert!(
            validate_local_media_file(std::path::Path::new(r"\\?\UNC\server\share\v.mp4")).is_err()
        );
        assert!(validate_local_media_file(std::path::Path::new("bad\0path.mp4")).is_err());
        assert!(validate_local_media_file(&base).is_err());
        assert!(validate_local_media_file(&base.join("missing.mp4")).is_err());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn render_markdown_inline_rich_ignores_non_http_links_with_mentions() {
        let ctx = egui::Context::default();
        let palette = ThemePalette::dark();
        let mut mention_hit = None;
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                mention_hit = render_markdown_inline_rich_opts(
                    ui,
                    "@Alice [calc](file:///C:/Windows/System32/calc.exe) [xss](javascript:alert(1.0))",
                    14.0,
                    Color32::WHITE,
                    &palette,
                    true,
                );
            });
        });
        assert!(mention_hit.is_none());
        let texts: Vec<String> = output
            .shapes
            .iter()
            .filter_map(|clip| match &clip.shape {
                egui::Shape::Text(shape) => Some(shape.galley.text().to_string()),
                _ => None,
            })
            .collect();
        assert!(texts.iter().any(|t| t.contains("calc")));
        assert!(texts.iter().any(|t| t.contains("xss")));
    }

    #[test]
    fn english_file_prefix_and_sent_local_pdf_render_and_open_like_zalo() {
        let legacy_msg = ChatMessage {
            id: "en-file-1".to_string(),
            text: "[File] CSE_Research_Group.pdf".to_string(),
            kind: crate::message_model::MessageKind::Text,
            ..Default::default()
        };
        assert!(matches!(classify_attachment(&legacy_msg), Some(AttachmentKind::Pdf)));
        let legacy_name = crate::chat::resolve_attachment_file_name(
            legacy_msg.link_title.as_deref(),
            &legacy_msg.text,
            "",
        );
        assert_eq!(legacy_name, "CSE_Research_Group.pdf");

        let ctx = egui::Context::default();
        let palette = ThemePalette::dark();
        let legacy_out = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = render_doc_card(
                    ui,
                    &legacy_msg,
                    AttachmentKind::Pdf,
                    &legacy_name,
                    Color32::WHITE,
                    &palette,
                    None,
                    false,
                    None,
                );
            });
        });
        let legacy_texts: Vec<String> = legacy_out
            .shapes
            .iter()
            .filter_map(|clip| match &clip.shape {
                egui::Shape::Text(shape) => Some(shape.galley.text().to_string()),
                _ => None,
            })
            .collect();
        assert!(
            legacy_texts.iter().any(|t| t == "CSE_Research_Group.pdf"),
            "expected clean filename, got {legacy_texts:?}"
        );
        assert!(
            legacy_texts
                .iter()
                .any(|t| t == "Tài liệu PDF · PDF · Chưa có trên máy"),
            "expected PDF metadata with missing-url status, got {legacy_texts:?}"
        );

        let base = std::env::temp_dir().join(format!(
            "ctdozlite_doc_card_test_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&base);
        let local_pdf = base.join("CSE_Research_Group.pdf");
        std::fs::write(&local_pdf, b"%PDF-1.4\n").expect("write temp pdf");

        let sent_msg = ChatMessage {
            id: "sent-file-1".to_string(),
            text: "[Tập tin] CSE_Research_Group.pdf".to_string(),
            kind: crate::message_model::MessageKind::File,
            link_url: Some("https://cdn.example.com/renewMedia?id=1".to_string()),
            link_title: Some("CSE_Research_Group.pdf".to_string()),
            link_src: Some("Tập tin Zalo".to_string()),
            file_size: Some(2048),
            local_path: Some(local_pdf.display().to_string()),
            ..Default::default()
        };

        let render_sent = |events| {
            let mut action = None;
            let output = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        action = render_doc_card(
                            ui,
                            &sent_msg,
                            AttachmentKind::Pdf,
                            "CSE_Research_Group.pdf",
                            Color32::WHITE,
                            &palette,
                            None,
                            false,
                            None,
                        );
                    });
                },
            );
            (output, action)
        };

        let (sent_out, _) = render_sent(vec![]);
        let sent_texts: Vec<String> = sent_out
            .shapes
            .iter()
            .filter_map(|clip| match &clip.shape {
                egui::Shape::Text(shape) => Some(shape.galley.text().to_string()),
                _ => None,
            })
            .collect();
        assert!(
            sent_texts
                .iter()
                .any(|t| t == "Tài liệu PDF · PDF · 2.0 KB · Đã có trên máy"),
            "expected local size and cached status, got {sent_texts:?}"
        );
        assert!(
            sent_texts.iter().any(|t| t == "Mở thư mục"),
            "expected reveal-folder button when local file exists, got {sent_texts:?}"
        );

        let open_pos = sent_out
            .shapes
            .iter()
            .find_map(|clip| match &clip.shape {
                egui::Shape::Text(shape) if shape.galley.text() == "Mở" => {
                    Some(shape.pos + shape.galley.rect.center().to_vec2())
                }
                _ => None,
            })
            .expect("Open button text");
        let click = |pressed| egui::Event::PointerButton {
            pos: open_pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let (_, clicked_action) = render_sent(vec![
            egui::Event::PointerMoved(open_pos),
            click(true),
            click(false),
        ]);
        assert!(
            matches!(
                clicked_action,
                Some(BubbleAction::OpenFile {
                    ref msg_id,
                    ref file_name,
                    local_path: Some(_),
                    ..
                }) if msg_id == "sent-file-1" && file_name == "CSE_Research_Group.pdf"
            ),
            "expected OpenFile action with local_path, got {clicked_action:?}"
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn english_photo_prefix_with_caption_and_non_allowlisted_url_renders_like_zalo() {
        let caption = "Mình coi lại thì thấy có một số bạn có group seminar và group project khác nhau.";
        let msg = ChatMessage {
            id: "en-photo-1".to_string(),
            text: format!("[Photo] @All {caption}"),
            kind: crate::message_model::MessageKind::Photo,
            link_url: Some("https://f48-zpc.zdn.vn/renewMedia?p=abc123".to_string()),
            link_thumb: Some("https://f48-zpc.zdn.vn/thumb_img?p=abc123".to_string()),
            link_src: Some("Hình ảnh Zalo".to_string()),
            ..Default::default()
        };

        assert!(!is_zalo_file_or_video_message(&msg));
        assert!(is_zalo_photo_message(&msg));
        assert_eq!(
            photo_primary_url(&msg),
            Some("https://f48-zpc.zdn.vn/thumb_img?p=abc123")
        );
        assert_eq!(
            extract_photo_user_caption(&msg),
            Some(format!("@All {caption}").as_str())
        );

        let ctx = egui::Context::default();
        let palette = ThemePalette::dark();
        let sticker_textures = HashMap::new();
        let mut loading_stickers = HashSet::new();
        let emoji_textures = HashMap::new();
        let failed_stickers = HashMap::new();
        let out = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = render_message_body(
                    ui,
                    &msg,
                    "Seminar Group",
                    &palette,
                    false,
                    360.0,
                    &sticker_textures,
                    &mut loading_stickers,
                    &emoji_textures,
                    &[],
                    &failed_stickers,
                    None,
                    false,
                    None,
                    MdOptions::default(),
                );
            });
        });

        let expected_key = crate::gui::thumb_cache_key("https://f48-zpc.zdn.vn/thumb_img?p=abc123");
        assert!(
            loading_stickers.contains(&expected_key),
            "expected photo thumb fetch to be queued, got {loading_stickers:?}"
        );
        let texts: Vec<String> = out
            .shapes
            .iter()
            .filter_map(|clip| match &clip.shape {
                egui::Shape::Text(shape) => Some(shape.galley.text().to_string()),
                _ => None,
            })
            .collect();
        assert!(
            !texts.iter().any(|t| t.contains("[Photo]")),
            "rendered photo caption must strip [Photo] prefix, got {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t.contains("@All")),
            "expected mention inside caption, got {texts:?}"
        );
    }

    #[test]
    fn urlless_photo_stub_renders_zalo_placeholder_and_emits_hydrate_on_click() {
        let msg = ChatMessage {
            id: "photo-stub-1".to_string(),
            text: "[Photo] @All Mình coi lại thì thấy có một số bạn...".to_string(),
            kind: crate::message_model::MessageKind::Text,
            ..Default::default()
        };

        assert!(is_zalo_photo_message(&msg));
        let failed_stickers = HashMap::new();
        assert!(photo_effective_url(&msg, &failed_stickers).is_none());

        let ctx = egui::Context::default();
        let palette = ThemePalette::dark();
        let sticker_textures = HashMap::new();
        let emoji_textures = HashMap::new();
        let render = |events| {
            let mut loading = HashSet::new();
            let mut action = None;
            let output = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        action = render_message_body(
                            ui,
                            &msg,
                            "Seminar Group",
                            &palette,
                            false,
                            360.0,
                            &sticker_textures,
                            &mut loading,
                            &emoji_textures,
                            &[],
                            &failed_stickers,
                            None,
                            false,
                            None,
                            MdOptions::default(),
                        );
                    });
                },
            );
            (output, action)
        };

        let (initial, _) = render(vec![]);
        let texts: Vec<String> = initial
            .shapes
            .iter()
            .filter_map(|clip| match &clip.shape {
                egui::Shape::Text(shape) => Some(shape.galley.text().to_string()),
                _ => None,
            })
            .collect();
        assert!(
            texts.iter().any(|t| t == "Hình ảnh chưa đồng bộ từ Zalo"),
            "expected Zalo placeholder box, got {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t.contains("@All")),
            "expected @All caption below placeholder, got {texts:?}"
        );
        assert!(
            !texts.iter().any(|t| t.contains("[Photo]")),
            "must never leak raw [Photo] prefix, got {texts:?}"
        );

        let expected_cta = format!("{} Nhấn để tải ảnh từ máy chủ", crate::gui::lucide::REFRESH);
        let retry_pos = initial
            .shapes
            .iter()
            .find_map(|clip| match &clip.shape {
                egui::Shape::Text(shape) if shape.galley.text() == expected_cta => {
                    Some(shape.pos + shape.galley.rect.center().to_vec2())
                }
                _ => None,
            })
            .expect("hydrate button text");
        let click = |pressed| egui::Event::PointerButton {
            pos: retry_pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let (_, action) = render(vec![
            egui::Event::PointerMoved(retry_pos),
            click(true),
            click(false),
        ]);
        assert!(
            matches!(action, Some(BubbleAction::HydrateThreadHistory)),
            "expected HydrateThreadHistory action, got {action:?}"
        );
    }

    #[test]
    fn parse_inline_md_runs_for_message_resolves_mentions_after_photo_prefix_strip() {
        let mut msg = ChatMessage {
            id: "mention-photo-1".to_string(),
            text: "[Photo] @All Mình coi lại".to_string(),
            kind: crate::message_model::MessageKind::Photo,
            ..Default::default()
        };
        msg.wire_ref.fields.insert(
            "mentions".into(),
            serde_json::json!([{"uid": "-1", "pos": 0, "len": 4}]),
        );
        let cap = extract_photo_user_caption(&msg).expect("stripped caption");
        assert_eq!(cap, "@All Mình coi lại");
        let runs = parse_inline_md_runs_for_message(&msg, cap, true);
        assert!(
            runs.iter().any(|r| matches!(r, InlineMdRun::Mention(m) if m == "@All")),
            "expected @All mention run, got {runs:?}"
        );
    }

    #[test]
    fn local_attachment_cache_observes_invalidation_and_file_changes() {
        let dir = std::env::temp_dir().join(format!("ctdozlite_att_cache_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("sample.bin");

        let msg = ChatMessage {
            id: "att-cache-test".to_string(),
            local_path: Some(file.to_string_lossy().into_owned()),
            ..Default::default()
        };

        set_ui_frame_time(10.0);
        invalidate_local_attachment_cache();
        assert!(!cached_file_is_nonempty(&file));
        assert!(resolve_local_attachment_file(&msg, "sample.bin").is_none());

        std::fs::write(&file, b"hello").unwrap();
        set_ui_frame_time(10.5);
        assert!(!cached_file_is_nonempty(&file));
        invalidate_local_attachment_cache();
        assert!(cached_file_is_nonempty(&file));
        assert_eq!(resolve_local_attachment_file(&msg, "sample.bin"), Some(file));

        set_ui_frame_time(0.0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn album_missing_urls_renders_clickable_hydrate_tiles_with_caption() {
        let m1 = ChatMessage {
            id: "50010".to_string(),
            text: "content://media/external/images/media/1000004975".to_string(),
            is_outgoing: true,
            ts: 1_700_000_001_000,
            ..Default::default()
        };
        let m2 = ChatMessage {
            id: "50011".to_string(),
            text: "Mn đóng tiền điện nước tháng 11 nha".to_string(),
            kind: crate::message_model::MessageKind::Photo,
            link_src: Some("Hình ảnh Zalo".to_string()),
            is_outgoing: true,
            ts: 1_700_000_002_000,
            ..Default::default()
        };
        assert!(is_zalo_photo_message(&m1));
        assert!(extract_photo_user_caption(&m1).is_none());
        assert_eq!(
            extract_photo_user_caption(&m2),
            Some("Mn đóng tiền điện nước tháng 11 nha")
        );

        let ctx = egui::Context::default();
        let palette = ThemePalette::dark();
        let sticker_textures = HashMap::new();
        let emoji_textures = HashMap::new();
        let failed_stickers = HashMap::new();
        let album = vec![(0usize, &m1), (1usize, &m2)];
        let render = |events| {
            let mut loading = HashSet::new();
            let mut action = None;
            let output = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        action = render_message_body(
                            ui,
                            &m1,
                            "Roommates",
                            &palette,
                            true,
                            360.0,
                            &sticker_textures,
                            &mut loading,
                            &emoji_textures,
                            &album,
                            &failed_stickers,
                            None,
                            false,
                            None,
                            MdOptions::default(),
                        );
                    });
                },
            );
            (output, action)
        };

        let (initial, _) = render(vec![]);
        let texts: Vec<String> = initial
            .shapes
            .iter()
            .filter_map(|clip| match &clip.shape {
                egui::Shape::Text(shape) => Some(shape.galley.text().to_string()),
                _ => None,
            })
            .collect();
        let expected_tile_cta = format!("{} Tải ảnh", crate::gui::lucide::REFRESH);
        let tile_positions: Vec<egui::Pos2> = initial
            .shapes
            .iter()
            .filter_map(|clip| match &clip.shape {
                egui::Shape::Text(shape) if shape.galley.text() == expected_tile_cta => {
                    Some(shape.pos + shape.galley.rect.center().to_vec2())
                }
                _ => None,
            })
            .collect();
        assert_eq!(tile_positions.len(), 2, "expected 2 album placeholder tiles, got {texts:?}");
        assert!(
            texts.iter().any(|t| t.contains("Mn đóng tiền điện nước tháng 11 nha")),
            "expected album caption, got {texts:?}"
        );

        let hit = tile_positions[0];
        let click = |pressed| egui::Event::PointerButton {
            pos: hit,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let (_, action) = render(vec![
            egui::Event::PointerMoved(hit),
            click(true),
            click(false),
        ]);
        assert!(
            matches!(action, Some(BubbleAction::HydrateThreadHistory)),
            "expected HydrateThreadHistory action on placeholder tile click, got {action:?}"
        );
    }

    #[test]
    fn cursor_move_zero_widget_expansion_and_tooltip_safe_reaction_bar() {
        for pal in [ThemePalette::dark(), ThemePalette::light()] {
            let ctx = egui::Context::default();
            pal.apply_to_ctx_with_anim(&ctx, true, 1.0);
            let style = ctx.style();
            for w in [
                style.visuals.widgets.noninteractive,
                style.visuals.widgets.inactive,
                style.visuals.widgets.hovered,
                style.visuals.widgets.active,
                style.visuals.widgets.open,
            ] {
                assert_eq!(w.expansion, 0.0);
                assert_eq!(w.bg_stroke.width, 1.0);
                assert_eq!(w.fg_stroke.width, 1.0);
            }
        }

        let pal = ThemePalette::dark();
        let emoji_textures = HashMap::new();
        let m0 = ChatMessage {
            id: "m0".into(),
            ts: 1_700_000_000_000,
            is_outgoing: true,
            text: "first clustered".into(),
            ..Default::default()
        };
        let m1 = ChatMessage {
            id: "m1".into(),
            ts: 1_700_000_005_000,
            is_outgoing: true,
            text: "second clustered".into(),
            ..Default::default()
        };

        for ppp in [1.0_f32, 1.25, 1.5] {
            let ctx = egui::Context::default();
            ctx.set_pixels_per_point(ppp);
            pal.apply_to_ctx_with_anim(&ctx, true, 1.0);
            let mut input_text = "steady".to_string();
            let mut step = |events: Vec<egui::Event>, show_tooltip: bool| {
                let mut btn_rect = Rect::NOTHING;
                let mut edit_rect = Rect::NOTHING;
                let mut b0_rect = Rect::NOTHING;
                let mut b1_rect = Rect::NOTHING;
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 480.0))),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            btn_rect = ui.button("Steady button").rect;
                            edit_rect = ui.text_edit_singleline(&mut input_text).rect;
                            ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                let (r0, _) = ui.allocate_exact_size(Vec2::new(140.0, 32.0), Sense::hover());
                                b0_rect = r0;
                                ui.add_space(6.0);
                                let (r1, _) = ui.allocate_exact_size(Vec2::new(140.0, 32.0), Sense::hover());
                                b1_rect = r1;
                                if show_tooltip {
                                    egui::Area::new(Id::new(("test_tip_layer", ppp.to_bits())))
                                        .order(egui::Order::Tooltip)
                                        .fixed_pos(b1_rect.center() - Vec2::new(20.0, 10.0))
                                        .sense(Sense::hover())
                                        .show(ctx, |ui| {
                                            ui.label("tooltip overlay");
                                        });
                                }
                                render_hover_reaction_bar(ui, b0_rect, &m0, 0, true, &pal, &emoji_textures);
                                render_hover_reaction_bar(ui, b1_rect, &m1, 1, true, &pal, &emoji_textures);
                            });
                        });
                    },
                );
                let active: Option<String> =
                    ctx.data(|d| d.get_temp(Id::new("active_hover_reaction_bubble")));
                (btn_rect, edit_rect, b0_rect, b1_rect, active)
            };

            let _ = step(vec![], false);
            let (base_btn, base_edit, b0_rect, b1_rect, init_active) = step(vec![], false);
            assert!((ctx.pixels_per_point() - ppp).abs() < 1e-4);
            assert!(init_active.is_none());

            let assert_same_rect = |a: Rect, b: Rect| {
                assert!((a.min.x - b.min.x).abs() < 1e-4);
                assert!((a.min.y - b.min.y).abs() < 1e-4);
                assert!((a.width() - b.width()).abs() < 1e-4);
                assert!((a.height() - b.height()).abs() < 1e-4);
            };

            for _ in 0..2 {
                let (btn_r, edit_r, _, _, _) =
                    step(vec![egui::Event::PointerMoved(base_btn.center())], false);
                assert_same_rect(btn_r, base_btn);
                assert_same_rect(edit_r, base_edit);
            }
            for _ in 0..2 {
                let (btn_r, edit_r, _, _, _) =
                    step(vec![egui::Event::PointerMoved(base_edit.center())], false);
                assert_same_rect(btn_r, base_btn);
                assert_same_rect(edit_r, base_edit);
            }

            let (_, _, _, _, active_b0) =
                step(vec![egui::Event::PointerMoved(b0_rect.center())], false);
            assert_eq!(active_b0.as_deref(), Some("m0_1700000000000_0"));

            let (_, _, _, _, active_gap) = step(
                vec![egui::Event::PointerMoved(Pos2::new(
                    b0_rect.center().x,
                    b0_rect.bottom() + 2.0,
                ))],
                false,
            );
            assert_eq!(active_gap.as_deref(), Some("m0_1700000000000_0"));

            for step_idx in 0..4 {
                let pos = b1_rect.center() + Vec2::new(step_idx as f32 * 0.5, 0.0);
                let (_, _, _, _, active_b1) =
                    step(vec![egui::Event::PointerMoved(pos)], step_idx >= 1);
                assert_eq!(
                    active_b1.as_deref(),
                    Some("m1_1700000005000_1"),
                    "hover bar dropped at step {step_idx} (ppp={ppp})"
                );
            }
        }
    }

    #[test]
    fn windows_folder_picker_script_uses_env_var_without_interpolation() {
        assert_eq!(WINDOWS_FOLDER_PICKER_TITLE_ENV, "CTDOZLITE_PICKER_TITLE");
        assert!(WINDOWS_FOLDER_PICKER_PS_SCRIPT
            .contains("$d.Description = $env:CTDOZLITE_PICKER_TITLE;"));
        assert!(WINDOWS_FOLDER_PICKER_PS_SCRIPT.contains("FolderBrowserDialog"));
        assert!(WINDOWS_FOLDER_PICKER_PS_SCRIPT.contains("$d.SelectedPath"));
        assert!(!WINDOWS_FOLDER_PICKER_PS_SCRIPT.contains("'{"));
        assert!(!WINDOWS_FOLDER_PICKER_PS_SCRIPT.contains("title_esc"));
    }

    #[test]
    fn recalled_vanished_and_placeholder_display_labels_support_vi_and_en() {
        assert_eq!(
            recalled_display_label(false),
            format!("{} Tin nhắn đã được thu hồi", lucide::BAN)
        );
        assert_eq!(
            recalled_display_label(true),
            format!("{} Message recalled", lucide::BAN)
        );
        assert_eq!(
            vanished_display_label(false),
            format!("{} {}", lucide::BAN, crate::chat::VANISH_EXPIRED_TEXT)
        );
        assert_eq!(
            vanished_display_label(true),
            format!("{} [Message disappeared]", lucide::BAN)
        );

        assert_eq!(
            localize_placeholder_display("[Tin nhắn đã thu hồi]", false),
            "[Tin nhắn đã thu hồi]"
        );
        assert_eq!(
            localize_placeholder_display("[Tin nhắn đã thu hồi]", true),
            "[Message recalled]"
        );
        assert_eq!(
            localize_placeholder_display("[Tin nhắn đã bị xóa]", true),
            "[Message deleted]"
        );
        assert_eq!(
            localize_placeholder_display("[Tin nhắn đã tự xóa]", true),
            "[Message expired]"
        );
        assert_eq!(
            localize_placeholder_display("Bạn đã thu hồi tin nhắn", true),
            "You recalled a message"
        );
        assert_eq!(localize_placeholder_display("[Hình ảnh]", true), "[Photo]");
        assert_eq!(
            localize_placeholder_display("[Tập tin] report.pdf", true),
            "[File] report.pdf"
        );
        assert_eq!(localize_placeholder_display("[Nhãn dán]", true), "[Sticker]");
        assert_eq!(
            localize_placeholder_display("[Tin nhắn thoại]", true),
            "[Voice message]"
        );
        assert_eq!(localize_placeholder_display("hello world", true), "hello world");
        assert_eq!(strip_recall_prefix("[Đã thu hồi] xin chào"), "xin chào");
    }

    #[test]
    fn delivery_status_label_supports_vi_and_en() {
        use crate::message_model::DeliveryState;
        assert_eq!(
            format_delivery_status_label("09:15", DeliveryState::Pending, true, false, false),
            "09:15 · Đang gửi…"
        );
        assert_eq!(
            format_delivery_status_label("09:15", DeliveryState::Pending, true, false, true),
            "09:15 · Sending…"
        );
        assert_eq!(
            format_delivery_status_label("09:15", DeliveryState::Failed, false, false, false),
            "09:15 · Lỗi gửi"
        );
        assert_eq!(
            format_delivery_status_label("09:15", DeliveryState::Failed, false, false, true),
            "09:15 · Failed to send"
        );
        assert_eq!(
            format_delivery_status_label("09:15", DeliveryState::Read, true, false, false),
            "09:15 · Đã xem"
        );
        assert_eq!(
            format_delivery_status_label("09:15", DeliveryState::Read, true, false, true),
            "09:15 · Seen"
        );
        assert_eq!(
            format_delivery_status_label("09:15", DeliveryState::Delivered, true, true, false),
            "09:15 · Đã nhận · (đã sửa)"
        );
        assert_eq!(
            format_delivery_status_label("09:15", DeliveryState::Delivered, true, true, true),
            "09:15 · Delivered · (edited)"
        );
        assert_eq!(
            format_delivery_status_label("09:15", DeliveryState::Read, false, true, true),
            "09:15 · (edited)"
        );
    }

    #[test]
    fn time_divider_vanish_and_system_notice_support_vi_and_en() {
        let now_unix = 1_700_050_000_i64;
        let mut msg = ChatMessage::default();
        assert_eq!(format_time_divider_label_at(&msg, now_unix, false), "Cuộc trò chuyện");
        assert_eq!(format_time_divider_label_at(&msg, now_unix, true), "Conversation");

        msg.time = "10:30".to_string();
        assert_eq!(format_time_divider_label_at(&msg, now_unix, false), "Hôm nay • 10:30");
        assert_eq!(format_time_divider_label_at(&msg, now_unix, true), "Today • 10:30");

        msg.ts = now_unix * 1000;
        assert!(format_time_divider_label_at(&msg, now_unix, false).starts_with("Hôm nay • "));
        assert!(format_time_divider_label_at(&msg, now_unix, true).starts_with("Today • "));

        msg.ts = (now_unix - 86_400) * 1000;
        assert!(format_time_divider_label_at(&msg, now_unix, false).starts_with("Hôm qua • "));
        assert!(format_time_divider_label_at(&msg, now_unix, true).starts_with("Yesterday • "));

        msg.ts = (now_unix - 3 * 86_400) * 1000;
        assert_eq!(
            format_time_divider_label_at(&msg, now_unix, false),
            format_time_divider_label_at(&msg, now_unix, true)
        );

        assert_eq!(format_vanish_remaining_lang(0, false), "hết hạn");
        assert_eq!(format_vanish_remaining_lang(0, true), "expired");
        assert_eq!(format_vanish_remaining_lang(15 * 60 * 1000, false), "15p");
        assert_eq!(format_vanish_remaining_lang(15 * 60 * 1000, true), "15m");
        assert_eq!(format_vanish_remaining_lang(3 * 3600 * 1000, false), "3g");
        assert_eq!(format_vanish_remaining_lang(3 * 3600 * 1000, true), "3h");
        assert_eq!(format_vanish_remaining_lang(2 * 86_400 * 1000, false), "2ng");
        assert_eq!(format_vanish_remaining_lang(2 * 86_400 * 1000, true), "2d");

        assert_eq!(
            display_system_notice_text("[Hệ thống] Đã bật", false),
            "[Hệ thống] Đã bật"
        );
        assert_eq!(
            display_system_notice_text("[Hệ thống] test", true),
            "[System] test"
        );
        assert_eq!(
            display_system_notice_text("[Thông báo] test", true),
            "[Notice] test"
        );
        assert_eq!(
            display_system_notice_text("Bạn và An đã trở thành bạn bè", true),
            "You and An are now friends"
        );
        assert_eq!(
            display_system_notice_text("An đã tham gia nhóm", true),
            "An joined the group"
        );
        assert_eq!(
            display_system_notice_text("An đã đổi tên nhóm thành Team", true),
            "An renamed the group to Team"
        );
    }

    #[test]
    fn call_card_attachment_and_reaction_labels_support_vi_and_en() {
        let cancelled = ChatMessage {
            id: "call_1".to_string(),
            text: "Bạn đã hủy".to_string(),
            is_outgoing: true,
            ..Default::default()
        };
        let c_vi = extract_call_card_view_lang(&cancelled, false).unwrap();
        let c_en = extract_call_card_view_lang(&cancelled, true).unwrap();
        assert_eq!(c_vi.title, "Bạn đã hủy");
        assert_eq!(c_vi.status_badge, "↗ Cuộc gọi thoại");
        assert_eq!(c_en.title, "You cancelled");
        assert_eq!(c_en.status_badge, "↗ Voice call");

        let done_long = ChatMessage {
            id: "call_2".to_string(),
            text: "Cuộc gọi video đến (3665s)".to_string(),
            is_outgoing: false,
            ..Default::default()
        };
        let d_vi = extract_call_card_view_lang(&done_long, false).unwrap();
        let d_en = extract_call_card_view_lang(&done_long, true).unwrap();
        assert_eq!(d_vi.title, "Cuộc gọi video đến");
        assert_eq!(d_vi.status_badge, "↙ 1 giờ 1 phút 5 giây");
        assert_eq!(d_en.title, "Incoming video call");
        assert_eq!(d_en.status_badge, "↙ 1h 1m 5s");

        let missed_reason = ChatMessage {
            id: "call_3".to_string(),
            text: "Cuộc gọi đi - Người nhận đang bận".to_string(),
            is_outgoing: true,
            ..Default::default()
        };
        let m_en = extract_call_card_view_lang(&missed_reason, true).unwrap();
        assert_eq!(m_en.title, "Outgoing voice call");
        assert_eq!(m_en.status_badge, "↗ Recipient busy or declined");

        assert_eq!(attachment_kind_label_lang(AttachmentKind::Pdf, false).1, "Tài liệu PDF");
        assert_eq!(attachment_kind_label_lang(AttachmentKind::Pdf, true).1, "PDF document");
        assert_eq!(attachment_kind_label_lang(AttachmentKind::Voice, true).1, "Voice message");
        assert_eq!(attachment_kind_label_lang(AttachmentKind::GenericFile, true).1, "File");

        assert_eq!(reaction_tooltip("like", "Thích", false), "Thích");
        assert_eq!(reaction_tooltip("like", "Thích", true), "Like");
        assert_eq!(reaction_tooltip("heart", "Yêu thích", true), "Love");
        assert_eq!(reaction_tooltip("cry", "Buồn", true), "Sad");
        assert_eq!(reaction_tooltip("rage", "Phẫn nộ", true), "Angry");
    }

    #[test]
    fn consecutive_incoming_bubbles_align_identically_with_first_message() {
        let ctx = egui::Context::default();
        let mut first_bubble_x = None;
        let mut second_bubble_x = None;

        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    let av = allocate_incoming_avatar_slot(ui, true);
                    assert!(av.is_some());
                    let resp = ui.vertical(|ui| {
                        ui.label("First incoming message");
                    });
                    first_bubble_x = Some(resp.response.rect.min.x);
                });
                ui.horizontal_top(|ui| {
                    let av = allocate_incoming_avatar_slot(ui, false);
                    assert!(av.is_none());
                    let resp = ui.vertical(|ui| {
                        ui.label("Second consecutive message from same sender");
                    });
                    second_bubble_x = Some(resp.response.rect.min.x);
                });
            });
        });

        let x1 = first_bubble_x.expect("first message should render");
        let x2 = second_bubble_x.expect("second message should render");
        assert!(
            (x1 - x2).abs() < 0.01,
            "consecutive incoming bubble X ({x2}) must match first bubble X ({x1})"
        );
    }
}

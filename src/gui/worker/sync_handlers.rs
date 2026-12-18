use super::super::*;
use super::{
    extract_msg_id, resp_error_code, session_matches_active, WorkerCmd, QR_LOGIN_ACTIVE, WORKER_TX,
};

struct SyncV2MsgBatch<'a> {
    sync_id: &'a str,
    url: &'a str,
    is_last: bool,
}

/// Download, decrypt, and import a single Sync V2 message batch (`batchType == 1`),
/// releasing `inflight` before computing final completion status.
async fn process_sync_v2_msg_batch(
    s: &Session,
    uin: &str,
    batch: SyncV2MsgBatch<'_>,
    gui_tx: &GuiTx,
    ctx: &egui::Context,
    inflight: Option<crate::history_sync::SyncV2InflightGuard>,
) {
    let SyncV2MsgBatch {
        sync_id,
        url,
        is_last,
    } = batch;
    let note = crate::i18n::tr(
        "📥 Đang tải và giải mã gói tin nhắn từ điện thoại…",
        "📥 Downloading and decrypting message batch from phone…",
    )
    .to_string();
    if !crate::history_sync::is_sync_v2_last_seen() {
        crate::history_sync::set_mobile_sync_state(
            crate::history_sync::MobileSyncPhase::Confirmed,
            Some(note.clone()),
        );
    }
    let _ = gui_tx.send(GuiEvent::StatusUpdate(note));
    ctx.request_repaint();

    crate::logger::log_sync(&format!("batch msg về: sync={} last={}", sync_id, is_last));
    match crate::history_sync::import_sync_v2_messages_inner(s, url, Some(sync_id), is_last).await {
        Ok(count) => {
            let total = crate::history_sync::add_sync_v2_imported_count(count);
            crate::logger::log_sync(&format!(
                "msg OK: sync={} count={} total={} last={}",
                sync_id, count, total, is_last
            ));
            if is_last {
                crate::history_sync::mark_sync_v2_last_seen();
            }
            drop(inflight);
            let all_done = crate::history_sync::is_sync_v2_last_seen()
                && crate::history_sync::sync_v2_inflight_count() == 0
                && crate::history_sync::pending_sync_v2_batch_count(sync_id) == 0;
            let en = crate::i18n::is_english();
            let fin = if all_done {
                if en {
                    format!(
                        "🎉 Decrypted & synced {total} messages from phone into the app!"
                    )
                } else {
                    format!(
                        "🎉 Đã giải mã & đồng bộ thành công {total} tin nhắn từ điện thoại vào ứng dụng!"
                    )
                }
            } else if crate::history_sync::is_sync_v2_last_seen() {
                if en {
                    format!(
                        "📥 Decrypted {total} messages (+{count}) — finishing final batches from phone…"
                    )
                } else {
                    format!(
                        "📥 Đã giải mã {total} tin nhắn (+{count} tin) — đang hoàn tất các gói cuối từ điện thoại…"
                    )
                }
            } else if en {
                format!(
                    "📥 Decrypted {total} messages (+{count}) — waiting for next batch from phone…"
                )
            } else {
                format!(
                    "📥 Đã giải mã {total} tin nhắn (+{count} tin) — đang chờ gói tin tiếp theo từ điện thoại…"
                )
            };
            let phase = if all_done {
                crate::history_sync::MobileSyncPhase::Completed
            } else {
                crate::history_sync::MobileSyncPhase::Confirmed
            };
            crate::history_sync::set_mobile_sync_state(phase, Some(fin.clone()));
            if session_matches_active(s) {
                let _ = gui_tx.send(GuiEvent::StatusUpdate(fin));
                let updated = crate::chat::load_threads_cache_for(uin);
                let _ = gui_tx.send(GuiEvent::ThreadsUpdated(updated));
            }
        }
        Err(e) => {
            drop(inflight);
            crate::logger::log_sync(&format!("msg FAIL: sync={} err={}", sync_id, e));
            let err = if crate::i18n::is_english() {
                format!("⚠️ Sync v2 message decryption error ({sync_id}): {e}")
            } else {
                format!("⚠️ Lỗi giải mã tin nhắn Sync v2 ({sync_id}): {e}")
            };
            crate::history_sync::set_mobile_sync_state(
                crate::history_sync::MobileSyncPhase::Error,
                Some(err.clone()),
            );
            let _ = gui_tx.send(GuiEvent::StatusUpdate(err));
        }
    }
    ctx.request_repaint();
}

/// Xử lý tuần tự các control event đồng bộ điện thoại (từ WebSocket hoặc `lp_ctl`).
/// Sắp xếp `SyncV2Batch { batch_type: 2 }` trước `batch_type: 1`, khoá bằng
/// `sync_v2_batch_lock()`, chống trùng URL giữa WS & `lp_ctl`, và xếp hàng
/// `batch_type: 1` nếu tới trước metadata để giải mã ngay khi metadata về.
pub(super) async fn handle_mobile_sync_controls(
    mut events: Vec<crate::chat::MobileSyncControlEvent>,
    s: Session,
    gui_tx: GuiTx,
    ctx: egui::Context,
    trigger_sync_on_login: bool,
) {
    if events.is_empty() || !session_matches_active(&s) {
        return;
    }
    let uin = s
        .login
        .as_ref()
        .map(|l| l.uin.as_str())
        .unwrap_or_default()
        .to_string();
    // Meta (batch_type == 2) luôn chạy trước message batch (batch_type == 1)
    // nếu cùng nằm trong 1 payload.
    events.sort_by_key(|ev| match ev {
        crate::chat::MobileSyncControlEvent::SyncV2Batch { batch_type: 2, .. } => 0u8,
        crate::chat::MobileSyncControlEvent::SyncV2Batch { batch_type: 1, .. } => 2u8,
        _ => 1u8,
    });

    for sync_ev in events {
        if !session_matches_active(&s) {
            return;
        }
        match sync_ev {
            crate::chat::MobileSyncControlEvent::TransferAfterLogin { temp_key } => {
                crate::history_sync::set_latest_mobile_temp_key(&temp_key);
                if trigger_sync_on_login
                    && crate::history_sync::mark_auto_sync_temp_key_handled(&temp_key)
                {
                    let known = crate::chat::load_threads_cache_for(&uin);
                    if let Some(wtx) = WORKER_TX.get() {
                        let _ = wtx.send(WorkerCmd::SyncPhoneMessages {
                            threads: known,
                            mode: crate::history_sync::PhoneSyncMode::AutoPhoneWithTempKey(
                                temp_key,
                            ),
                        });
                    }
                }
            }
            crate::chat::MobileSyncControlEvent::WaitingConfirmOnPhone { sync_id } => {
                if !sync_id.is_empty()
                    && crate::history_sync::active_v2_sync_id().as_deref()
                        != Some(sync_id.as_str())
                {
                    crate::logger::log_sync(&format!(
                        "bỏ qua WaitingConfirmOnPhone session cũ: sync={sync_id}"
                    ));
                    continue;
                }
                let note = crate::i18n::tr(
                    "📲 Đang chờ bạn bấm 'Đồng bộ' trên màn hình Zalo điện thoại…",
                    "📲 Waiting for you to tap 'Sync' on your phone's Zalo screen…",
                )
                .to_string();
                crate::history_sync::set_mobile_sync_state(
                    crate::history_sync::MobileSyncPhase::WaitingConfirm,
                    Some(note.clone()),
                );
                let _ = gui_tx.send(GuiEvent::StatusUpdate(note));
                ctx.request_repaint();
            }
            crate::chat::MobileSyncControlEvent::MobileBusyRestoring => {
                let note = if trigger_sync_on_login {
                    crate::i18n::tr(
                        "⚠️ Điện thoại đang bận sao lưu/khôi phục phiên trước — hãy mở Zalo trên điện thoại xác nhận hoặc thử lại sau ít phút",
                        "⚠️ Phone is busy backing up or restoring a previous session — open Zalo on your phone to confirm or try again in a few minutes",
                    )
                    .to_string()
                } else {
                    crate::i18n::tr(
                        "⏳ Điện thoại đang nén và chuẩn bị dữ liệu tin nhắn…",
                        "⏳ Phone is compressing and preparing message data…",
                    )
                    .to_string()
                };
                let phase = if trigger_sync_on_login {
                    crate::history_sync::MobileSyncPhase::WaitingConfirm
                } else {
                    crate::history_sync::MobileSyncPhase::Confirmed
                };
                crate::history_sync::set_mobile_sync_state(phase, Some(note.clone()));
                let _ = gui_tx.send(GuiEvent::StatusUpdate(note));
                ctx.request_repaint();
            }
            crate::chat::MobileSyncControlEvent::UserConfirmed => {
                let note = crate::i18n::tr(
                    "📲 Điện thoại đã xác nhận đồng bộ — đang nén và đóng gói tin nhắn…",
                    "📲 Phone confirmed sync — compressing and packaging messages…",
                )
                .to_string();
                crate::history_sync::set_mobile_sync_state(
                    crate::history_sync::MobileSyncPhase::Confirmed,
                    Some(note.clone()),
                );
                let _ = gui_tx.send(GuiEvent::StatusUpdate(note));
                ctx.request_repaint();
            }
            crate::chat::MobileSyncControlEvent::UserRejected => {
                let note = crate::i18n::tr(
                    "⚠️ Bạn đã từ chối yêu cầu đồng bộ tin nhắn trên điện thoại",
                    "⚠️ You declined the message sync request on your phone",
                )
                .to_string();
                crate::history_sync::set_mobile_sync_state(
                    crate::history_sync::MobileSyncPhase::Rejected,
                    Some(note.clone()),
                );
                let _ = gui_tx.send(GuiEvent::StatusUpdate(note));
                ctx.request_repaint();
            }
            crate::chat::MobileSyncControlEvent::BackupReady {
                url,
                file_name,
                encrypted_key,
                ..
            } => {
                if !crate::history_sync::mark_backup_url_seen(&url) {
                    crate::logger::log_sync(&format!("bỏ qua BackupReady trùng: {file_name}"));
                    continue;
                }
                let status_dl = if crate::i18n::is_english() {
                    format!(
                        "📥 Downloading and decrypting message sync package ({file_name})…"
                    )
                } else {
                    format!("📥 Đang tải và giải mã gói đồng bộ tin nhắn ({file_name})…")
                };
                crate::history_sync::set_mobile_sync_state(
                    crate::history_sync::MobileSyncPhase::Confirmed,
                    Some(status_dl.clone()),
                );
                let _ = gui_tx.send(GuiEvent::StatusUpdate(status_dl));
                ctx.request_repaint();

                match crate::history_sync::import_mobile_backup_container(&s, &url, &encrypted_key).await {
                    Ok(count) => {
                        let total = crate::history_sync::add_sync_v2_imported_count(count);
                        let note = if crate::i18n::is_english() {
                            format!(
                                "🎉 Decrypted & synced {total} messages from phone into the app!"
                            )
                        } else {
                            format!(
                                "🎉 Đã giải mã & đồng bộ thành công {total} tin nhắn từ điện thoại vào ứng dụng!"
                            )
                        };
                        crate::history_sync::set_mobile_sync_state(
                            crate::history_sync::MobileSyncPhase::Completed,
                            Some(note.clone()),
                        );
                        if session_matches_active(&s) {
                            let _ = gui_tx.send(GuiEvent::StatusUpdate(note));
                            let updated = crate::chat::load_threads_cache_for(&uin);
                            let _ = gui_tx.send(GuiEvent::ThreadsUpdated(updated));
                        }
                    }
                    Err(e) => {
                        let err_note = if crate::i18n::is_english() {
                            format!("⚠️ Could not decrypt sync package ({file_name}): {e}")
                        } else {
                            format!("⚠️ Không thể giải mã gói đồng bộ ({file_name}): {e}")
                        };
                        crate::history_sync::set_mobile_sync_state(
                            crate::history_sync::MobileSyncPhase::Error,
                            Some(err_note.clone()),
                        );
                        if session_matches_active(&s) {
                            let _ = gui_tx.send(GuiEvent::StatusUpdate(err_note));
                        }
                    }
                }
                ctx.request_repaint();
            }
            crate::chat::MobileSyncControlEvent::SyncV2Batch {
                url,
                sync_id,
                batch_type,
                is_last,
            } => {
                if crate::history_sync::active_v2_sync_id().as_deref() != Some(sync_id.as_str()) {
                    // Send `cmd 591` (OutDated) at most once per stale session; replayed `603_1`
                    // batches would otherwise flood the socket with duplicate dispose frames.
                    if crate::history_sync::mark_stale_sync_v2_disposed(&sync_id) {
                        crate::logger::log_sync(&format!(
                            "bỏ qua + dọn 591 batch cũ: sync={} type={}",
                            sync_id, batch_type
                        ));
                        crate::socket::send_sync_ack_delete(
                            &sync_id,
                            crate::socket::SYNC_DISPOSE_OUTDATED,
                        );
                    }
                    continue;
                }

                if !crate::history_sync::mark_sync_v2_batch_seen(&sync_id, batch_type, &url) {
                    crate::logger::log_sync(&format!(
                        "bỏ qua batch trùng: sync={} type={}",
                        sync_id, batch_type
                    ));
                    continue;
                }

                if batch_type == 2 {
                    let _guard = crate::history_sync::sync_v2_batch_lock().lock().await;
                    let note = crate::i18n::tr(
                        "📥 Đang giải mã thông tin phiên đồng bộ từ điện thoại…",
                        "📥 Decrypting sync session metadata from phone…",
                    )
                    .to_string();
                    crate::history_sync::set_mobile_sync_state(
                        crate::history_sync::MobileSyncPhase::Confirmed,
                        Some(note.clone()),
                    );
                    let _ = gui_tx.send(GuiEvent::StatusUpdate(note));
                    ctx.request_repaint();
                    crate::logger::log_sync(&format!("batch meta về: sync={}", sync_id));
                    match crate::history_sync::import_sync_v2_meta(&s, &url).await {
                        Ok(meta) => {
                            crate::history_sync::record_sync_v2_session(&sync_id, &meta.session_id);
                            crate::logger::log_sync(&format!(
                                "meta OK: sync={} session={}",
                                sync_id, meta.session_id
                            ));
                            let pending = crate::history_sync::drain_pending_sync_v2_batches(&sync_id);
                            if pending.is_empty() {
                                let ok_note = crate::i18n::tr(
                                    "📲 Đã giải mã thông tin phiên từ điện thoại — đang chờ gói tin nhắn…",
                                    "📲 Decrypted session metadata from phone — waiting for message batches…",
                                )
                                .to_string();
                                crate::history_sync::set_mobile_sync_state(
                                    crate::history_sync::MobileSyncPhase::Confirmed,
                                    Some(ok_note.clone()),
                                );
                                let _ = gui_tx.send(GuiEvent::StatusUpdate(ok_note));
                            } else {
                                let pending_len = pending.len();
                                crate::logger::log_sync(&format!(
                                    "meta OK -> giải mã {pending_len} batch msg đã xếp hàng: sync={sync_id}"
                                ));
                                let mut drain_inflight =
                                    Some(crate::history_sync::SyncV2InflightGuard::enter());
                                for (idx, (pending_url, pending_is_last)) in
                                    pending.into_iter().enumerate()
                                {
                                    let tail_guard = if idx + 1 == pending_len {
                                        drain_inflight.take()
                                    } else {
                                        None
                                    };
                                    process_sync_v2_msg_batch(
                                        &s,
                                        &uin,
                                        SyncV2MsgBatch {
                                            sync_id: &sync_id,
                                            url: &pending_url,
                                            is_last: pending_is_last,
                                        },
                                        &gui_tx,
                                        &ctx,
                                        tail_guard,
                                    )
                                    .await;
                                }
                            }
                        }
                        Err(e) => {
                            let err = if crate::i18n::is_english() {
                                format!("⚠️ Sync v2 session decryption error ({sync_id}): {e}")
                            } else {
                                format!("⚠️ Lỗi giải mã phiên Sync v2 ({sync_id}): {e}")
                            };
                            crate::logger::log_sync(&format!("meta FAIL: sync={} err={}", sync_id, e));
                            crate::history_sync::set_mobile_sync_state(
                                crate::history_sync::MobileSyncPhase::Error,
                                Some(err.clone()),
                            );
                            let _ = gui_tx.send(GuiEvent::StatusUpdate(err));
                        }
                    }
                    ctx.request_repaint();
                } else if batch_type == 1 {
                    let inflight = crate::history_sync::SyncV2InflightGuard::enter();
                    let _guard = crate::history_sync::sync_v2_batch_lock().lock().await;
                    if !crate::history_sync::has_sync_v2_session(&sync_id) {
                        let queued = crate::history_sync::enqueue_pending_sync_v2_batch(
                            &sync_id,
                            &url,
                            is_last,
                        );
                        crate::logger::log_sync(&format!(
                            "batch msg xếp hàng chờ meta: sync={} queued={} last={}",
                            sync_id, queued, is_last
                        ));
                        let wait_note = if crate::i18n::is_english() {
                            format!(
                                "⏳ Received {queued} message batch(es) from phone — waiting for session metadata…"
                            )
                        } else {
                            format!(
                                "⏳ Đã nhận {queued} gói tin nhắn từ điện thoại — đang chờ gói khóa phiên (metadata)…"
                            )
                        };
                        crate::history_sync::set_mobile_sync_state(
                            crate::history_sync::MobileSyncPhase::Confirmed,
                            Some(wait_note.clone()),
                        );
                        let _ = gui_tx.send(GuiEvent::StatusUpdate(wait_note));
                        ctx.request_repaint();
                        drop(inflight);
                        continue;
                    }
                    process_sync_v2_msg_batch(
                        &s,
                        &uin,
                        SyncV2MsgBatch {
                            sync_id: &sync_id,
                            url: &url,
                            is_last,
                        },
                        &gui_tx,
                        &ctx,
                        Some(inflight),
                    )
                    .await;
                } else {
                    crate::logger::log_sync(&format!(
                        "batch unknown type: sync={} type={} last={}",
                        sync_id, batch_type, is_last
                    ));
                }
            }
            crate::chat::MobileSyncControlEvent::SyncV2EmptyDone { sync_id } => {
                if !sync_id.is_empty()
                    && crate::history_sync::active_v2_sync_id().as_deref() != Some(sync_id.as_str())
                {
                    continue;
                }
                crate::logger::log_sync(&format!(
                    "sync v2 empty done (isLast=1, no url): sync={sync_id}"
                ));
                crate::history_sync::mark_sync_v2_last_seen();
                let fin = crate::i18n::tr(
                    "🎉 Đã đồng bộ thành công (không có tin nhắn mới cần tải thêm từ điện thoại)!",
                    "🎉 Sync completed (no additional messages needed from phone)!",
                )
                .to_string();
                crate::history_sync::set_mobile_sync_state(
                    crate::history_sync::MobileSyncPhase::Completed,
                    Some(fin.clone()),
                );
                let _ = gui_tx.send(GuiEvent::StatusUpdate(fin));
                ctx.request_repaint();
            }
            crate::chat::MobileSyncControlEvent::SyncV2MobileIdle { sync_id } => {
                if !sync_id.is_empty()
                    && crate::history_sync::active_v2_sync_id().as_deref() != Some(sync_id.as_str())
                {
                    continue;
                }
                let woke = if !sync_id.is_empty() {
                    crate::socket::send_mobile_wakeup(&sync_id)
                } else {
                    false
                };
                crate::logger::log_sync(&format!(
                    "phone idle (status=2): sync={sync_id} wakeup_592={woke}"
                ));
                let note = crate::i18n::tr(
                    "📱 Zalo trên điện thoại đang tạm nghỉ (nền) — hãy giữ màn hình Zalo trên điện thoại mở để tiếp tục gửi tin nhắn…",
                    "📱 Zalo on your phone is idle in the background — keep Zalo open on your phone screen to continue syncing…",
                )
                .to_string();
                crate::history_sync::set_mobile_sync_state(
                    crate::history_sync::MobileSyncPhase::WaitingConfirm,
                    Some(note.clone()),
                );
                let _ = gui_tx.send(GuiEvent::StatusUpdate(note));
                ctx.request_repaint();
            }
            crate::chat::MobileSyncControlEvent::SyncV1Status {
                pc_name,
                public_key,
                status,
            } => {
                use crate::chat::MobileSyncV1Status;

                if !crate::history_sync::PHONE_SYNC_V1_REQUESTED
                    .load(std::sync::atomic::Ordering::Acquire)
                    || pc_name != s.computer_name
                    || crate::history_sync::get_sync_public_key().as_deref()
                        != Some(public_key.as_str())
                {
                    continue;
                }
                crate::logger::log_sync(&format!("V1 phone status: {status:?}"));
                if let MobileSyncV1Status::Failed(code) = status {
                    let note = if crate::i18n::is_english() {
                        format!("⚠️ Phone V1 sync error (code {code})")
                    } else {
                        format!("⚠️ Lỗi đồng bộ V1 từ điện thoại (mã {code})")
                    };
                    crate::history_sync::set_mobile_sync_state(
                        crate::history_sync::MobileSyncPhase::Error,
                        Some(note.clone()),
                    );
                    let _ = gui_tx.send(GuiEvent::StatusUpdate(note));
                    ctx.request_repaint();
                }
            }
            crate::chat::MobileSyncControlEvent::SyncV2Error {
                sync_id,
                err,
                message,
                is_last,
            } => {
                if !sync_id.is_empty()
                    && crate::history_sync::active_v2_sync_id().as_deref() != Some(sync_id.as_str())
                {
                    crate::logger::log_sync(&format!(
                        "bỏ qua SyncV2Error session cũ: sync={sync_id} err={err} last={is_last}"
                    ));
                    continue;
                }
                // Unscoped V2 errors must not overwrite UI status when
                // no phone sync is active so they do not overwrite the UI status on reconnect.
                if sync_id.is_empty()
                    && !crate::history_sync::PHONE_SYNC_RUNNING
                        .load(std::sync::atomic::Ordering::Relaxed)
                {
                    continue;
                }
                crate::logger::log_sync(&format!(
                    "sync v2 error: sync={sync_id} err={err} last={is_last} msg={message}"
                ));
                let total = crate::history_sync::sync_v2_imported_count();
                let en = crate::i18n::is_english();
                let (phase, note) = if !is_last {
                    // Cảnh báo cục bộ 1 phân vùng (vd OA `errorCode: 502`, `isLast: 0`):
                    // không đặt chữ "Lỗi" để tiến trình đồng bộ tiếp tục chờ các batch thật phía sau.
                    let msg = if en {
                        format!(
                            "⏳ Phone skipped 1 partition (code {err}) — continuing remaining batches…"
                        )
                    } else {
                        format!(
                            "⏳ Điện thoại bỏ qua 1 phân vùng (mã {err}) — đang tiếp tục nhận các gói tin còn lại…"
                        )
                    };
                    (crate::history_sync::MobileSyncPhase::Confirmed, msg)
                } else if total > 0 {
                    let msg = if en {
                        format!(
                            "🎉 Decrypted & synced {total} messages from phone into the app!"
                        )
                    } else {
                        format!(
                            "🎉 Đã giải mã & đồng bộ thành công {total} tin nhắn từ điện thoại vào ứng dụng!"
                        )
                    };
                    (crate::history_sync::MobileSyncPhase::Completed, msg)
                } else if en {
                    (
                        crate::history_sync::MobileSyncPhase::Error,
                        format!("⚠️ Phone sync error (code {err}): {message}"),
                    )
                } else {
                    (
                        crate::history_sync::MobileSyncPhase::Error,
                        format!("⚠️ Lỗi đồng bộ từ điện thoại (mã {err}): {message}"),
                    )
                };
                crate::history_sync::set_mobile_sync_state(phase, Some(note.clone()));
                let _ = gui_tx.send(GuiEvent::StatusUpdate(note));
                ctx.request_repaint();
            }
        }
    }
}

type PersistedMsgKey = (String, String, String, String, String, i64, bool, String);

fn thread_persisted_fingerprint(msgs: &[crate::chat::ChatMessage]) -> Vec<PersistedMsgKey> {
    msgs.iter()
        .map(|m| {
            let sm = crate::store::StoredMessage::from(m);
            (
                sm.msg_id,
                sm.sender_id,
                sm.sender_name,
                sm.text,
                sm.msg_type,
                sm.ts,
                sm.is_outgoing,
                sm.raw_json,
            )
        })
        .collect()
}

#[derive(Clone, Copy)]
struct HistoryLoadRequest {
    is_group: bool,
    have: usize,
    user_initiated: bool,
}

struct HistoryLoadInflightEntry {
    owner_id: u64,
    followup_explicit: Option<HistoryLoadRequest>,
    followup_refresh: Option<HistoryLoadRequest>,
}

type HistoryLoadInflightMap = std::sync::Arc<
    std::sync::Mutex<std::collections::HashMap<(u64, u64, String), HistoryLoadInflightEntry>>,
>;
type HistoryDbMinWindowMap =
    std::sync::Arc<std::sync::Mutex<std::collections::HashMap<(u64, u64, String), usize>>>;
type HistoryCloudResumeMap = std::sync::Arc<
    std::sync::Mutex<std::collections::HashMap<(u64, u64, String), (String, bool)>>,
>;
type HistoryPendingPersistMap =
    std::sync::Arc<std::sync::Mutex<std::collections::HashMap<(u64, u64, String), Thread>>>;
type MediaStubHydrateInflightSet = std::sync::Arc<
    std::sync::Mutex<std::collections::HashSet<(u64, u64, String, Option<String>)>>,
>;

pub(super) struct LoadGroupHistoryArgs {
    pub(super) group_id: String,
    pub(super) is_group: bool,
    pub(super) have: usize,
    pub(super) user_initiated: bool,
}

pub(super) struct HydrateMediaStubsArgs {
    pub(super) thread_id: String,
    pub(super) is_group: bool,
    pub(super) target_msg_id: Option<String>,
    pub(super) have: usize,
    pub(super) user_initiated: bool,
}

/// Tier 4 locks for LoadGroupHistory coalescing, DB window, cloud resume, and pending writes.
pub(super) struct HistorySyncState {
    load_seq: std::sync::Arc<std::sync::atomic::AtomicU64>,
    pub(super) wipe_gen: std::sync::Arc<std::sync::atomic::AtomicU64>,
    pub(super) wipe_gate: std::sync::Arc<std::sync::Mutex<()>>,
    load_inflight: HistoryLoadInflightMap,
    db_min_window: HistoryDbMinWindowMap,
    cloud_resume: HistoryCloudResumeMap,
    pending_persist: HistoryPendingPersistMap,
    media_stub_hydrate_inflight: MediaStubHydrateInflightSet,
}

impl HistorySyncState {
    pub(super) fn new() -> Self {
        Self {
            load_seq: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1)),
            wipe_gen: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            wipe_gate: std::sync::Arc::new(std::sync::Mutex::new(())),
            load_inflight: std::sync::Arc::new(std::sync::Mutex::new(
                std::collections::HashMap::new(),
            )),
            db_min_window: std::sync::Arc::new(std::sync::Mutex::new(
                std::collections::HashMap::new(),
            )),
            cloud_resume: std::sync::Arc::new(std::sync::Mutex::new(
                std::collections::HashMap::new(),
            )),
            pending_persist: std::sync::Arc::new(std::sync::Mutex::new(
                std::collections::HashMap::new(),
            )),
            media_stub_hydrate_inflight: std::sync::Arc::new(std::sync::Mutex::new(
                std::collections::HashSet::new(),
            )),
        }
    }

    pub(super) fn clear_caches(&self) {
        self.cloud_resume
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.db_min_window
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.pending_persist
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    pub(super) fn spawn_load_group_history(
        &self,
        args: LoadGroupHistoryArgs,
        session: &std::sync::Arc<tokio::sync::Mutex<Session>>,
        gui_tx: &GuiTx,
        egui_ctx: &egui::Context,
    ) {
        let LoadGroupHistoryArgs {
            group_id,
            is_group,
            have,
            user_initiated,
        } = args;
        let poll_epoch = crate::account_manager::account_epoch();
        let admission_wipe_gen =
            self.wipe_gen.load(std::sync::atomic::Ordering::SeqCst);
        let inflight_key =
            (poll_epoch, admission_wipe_gen, group_id.clone());
        let initial_req = HistoryLoadRequest {
            is_group,
            have,
            user_initiated,
        };
        let owner_id = self.load_seq
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        {
            let mut map = self.load_inflight
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(entry) = map.get_mut(&inflight_key) {
                if user_initiated {
                    entry.followup_explicit = Some(initial_req);
                } else {
                    entry.followup_refresh = Some(initial_req);
                }
                return;
            }
            map.insert(
                inflight_key.clone(),
                HistoryLoadInflightEntry {
                    owner_id,
                    followup_explicit: None,
                    followup_refresh: None,
                },
            );
        }
        struct HistoryLoadInflightGuard {
            map: HistoryLoadInflightMap,
            key: (u64, u64, String),
            owner_id: u64,
        }
        impl Drop for HistoryLoadInflightGuard {
            fn drop(&mut self) {
                let mut map = self
                    .map
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if map
                    .get(&self.key)
                    .is_some_and(|entry| entry.owner_id == self.owner_id)
                {
                    map.remove(&self.key);
                }
            }
        }
        let inflight_guard = HistoryLoadInflightGuard {
            map: std::sync::Arc::clone(&self.load_inflight),
            key: inflight_key.clone(),
            owner_id,
        };
        let inflight_map_clone = std::sync::Arc::clone(&self.load_inflight);
        let db_window_map_clone = std::sync::Arc::clone(&self.db_min_window);
        let cloud_resume_map_clone =
            std::sync::Arc::clone(&self.cloud_resume);
        let pending_persist_map_clone =
            std::sync::Arc::clone(&self.pending_persist);
        let wipe_gen_clone = std::sync::Arc::clone(&self.wipe_gen);
        let wipe_gate_clone = std::sync::Arc::clone(&self.wipe_gate);
        let session_clone = session.clone();
        let gui_tx_clone = gui_tx.clone();
        let ctx_clone = egui_ctx.clone();
        tokio::spawn(async move {
            let _inflight_guard = inflight_guard;
            let mut current_req = initial_req;
            let mut delivered_count = current_req.have;
            loop {
                let mut performed_open_refresh = false;
                let s = session_clone.lock().await.clone();
                let account_still_active = s.login.is_some()
                    && session_matches_active(&s)
                    && crate::account_manager::account_epoch() == poll_epoch
                    && wipe_gen_clone.load(std::sync::atomic::Ordering::SeqCst)
                        == admission_wipe_gen;
                if account_still_active {
                    let is_send2me = s
                        .login
                        .as_ref()
                        .map(|l| {
                            !l.send2me_id.is_empty()
                                && l.send2me_id == group_id
                        })
                        .unwrap_or(false);
                    let uin = s
                        .login
                        .as_ref()
                        .map(|l| l.uin.clone())
                        .unwrap_or_default();
                    let db_path = crate::store::db_path_for_account(&uin);
                    let min_window = db_window_map_clone
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .get(&inflight_key)
                        .copied()
                        .unwrap_or(0);
                    let load_limit =
                        crate::history_sync::compute_local_db_window(
                            current_req.have,
                            min_window,
                        );
                    let gid_db = group_id.clone();
                    let db_path_read = db_path.clone();
                    let req_is_group = current_req.is_group;
                    let db_join = tokio::task::spawn_blocking(move || {
                        let mut thread = Thread {
                            presentation: Default::default(),
                            unread: Default::default(),
                            id: gid_db.clone(),
                            name: String::new(),
                            preview: String::new(),
                            time: String::new(),
                            avatar: None,
                            is_group: req_is_group && !is_send2me,
                            messages: Vec::new(),
                            vanish: None,
                        };
                        let store =
                            crate::store::MessageStore::open(&db_path_read)
                                .map_err(|e| e.to_string())?;
                        let raw_rows = store
                            .hydrate_single_thread(&mut thread, load_limit)
                            .map_err(|e| e.to_string())?;
                        let oldest = store.oldest_msg_id(&gid_db);
                        Ok::<(Thread, usize, Option<String>), String>((
                            thread, raw_rows, oldest,
                        ))
                    })
                    .await;

                    let mut join_failed = false;
                    let (mut t, raw_db_rows, db_oldest, db_read_ok, local_db_err) =
                        match db_join {
                            Ok(Ok((thread, raw_rows, oldest))) => {
                                (thread, raw_rows, oldest, true, None)
                            }
                            Ok(Err(db_err)) => (
                                Thread {
                                    id: group_id.clone(),
                                    is_group: current_req.is_group
                                        && !is_send2me,
                                    ..Default::default()
                                },
                                0,
                                None,
                                false,
                                Some(db_err),
                            ),
                            Err(je) => {
                                join_failed = true;
                                let _wipe_lock = wipe_gate_clone
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner());
                                if session_matches_active(&s)
                                    && crate::account_manager::account_epoch()
                                        == poll_epoch
                                    && wipe_gen_clone.load(
                                        std::sync::atomic::Ordering::SeqCst,
                                    ) == admission_wipe_gen
                                {
                                    if current_req.user_initiated {
                                        let _ = gui_tx_clone.send(
                                            GuiEvent::HistoryStatusUpdate {
                                                text: format!(
                                                    "⚠️ Không thể đọc lịch sử trên máy ({je}) — bấm lại để thử lại"
                                                ),
                                                account_uin: uin.clone(),
                                            },
                                        );
                                    }
                                    let _ = gui_tx_clone.send(
                                        GuiEvent::HistoryLoadFinished {
                                            thread_id: group_id.clone(),
                                            account_uin: uin.clone(),
                                            completed: false,
                                        },
                                    );
                                    ctx_clone.request_repaint();
                                }
                                (
                                    Thread::default(),
                                    0,
                                    None,
                                    false,
                                    Some(je.to_string()),
                                )
                            }
                        };

                    if !join_failed {
                        let pending_unsaved = pending_persist_map_clone
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .get(&inflight_key)
                            .cloned();
                        let has_pending_unsaved = pending_unsaved.is_some();
                        if let Some(pending_t) = pending_unsaved {
                            crate::chat::merge_thread_into(
                                &mut t, pending_t, false,
                            );
                        }
                        let loaded_from_db = t.messages.len();
                        let before_remote_fp = thread_persisted_fingerprint(&t.messages);
                        let mut api_error: Option<String> = None;
                        let mut server_exhausted = false;
                        let mut hit_page_cap_with_more = false;
                        let mut ran_older_walk = false;
                        let mut older_walk_changed = false;
                        let mut pending_resume_checkpoint: Option<(String, bool)> =
                            None;
                        let is_cloud_backed =
                            current_req.is_group || is_send2me;
                        let has_unhydrated_stubs = is_cloud_backed
                            && t.messages
                                .iter()
                                .any(crate::chat::is_unhydrated_media_stub);

                        let cloud_open_refresh =
                            is_cloud_backed && !current_req.user_initiated;
                        if !is_cloud_backed
                            && !current_req.user_initiated
                            && db_read_ok
                        {
                            performed_open_refresh = true;
                        }

                        if loaded_from_db <= current_req.have
                            || cloud_open_refresh
                            || has_unhydrated_stubs
                        {
                            if !is_cloud_backed
                                && current_req.user_initiated
                                && loaded_from_db <= current_req.have
                            {
                                let mut one_list = vec![t.clone()];
                                let mut any_ok = false;
                                let mut last_err: Option<String> = None;
                                match crate::chat::get_last_msgs(
                                    &s,
                                    std::slice::from_ref(&group_id),
                                )
                                .await
                                {
                                    Ok(resp) => {
                                        any_ok = true;
                                        crate::chat::merge_previews(
                                            &mut one_list,
                                            &resp,
                                        );
                                    }
                                    Err(e) => {
                                        last_err = Some(e.to_string());
                                    }
                                }
                                match crate::chat::get_last_msgs(&s, &[]).await
                                {
                                    Ok(resp_all) => {
                                        any_ok = true;
                                        crate::chat::merge_previews(
                                            &mut one_list,
                                            &resp_all,
                                        );
                                    }
                                    Err(e) => {
                                        if last_err.is_none() {
                                            last_err = Some(e.to_string());
                                        }
                                    }
                                }
                                if !any_ok {
                                    api_error = last_err;
                                }
                                if let Some(updated) = one_list
                                    .into_iter()
                                    .find(|x| x.id == group_id)
                                {
                                    t = updated;
                                }
                            }
                            if is_cloud_backed {
                                const MAX_CLOUD_PAGES: usize = 10;
                                let mut remaining_pages = MAX_CLOUD_PAGES;
                                let saved_resume = if wipe_gen_clone
                                    .load(std::sync::atomic::Ordering::SeqCst)
                                    == admission_wipe_gen
                                {
                                    cloud_resume_map_clone
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .get(&inflight_key)
                                        .cloned()
                                } else {
                                    None
                                };
                                let (mut cursor_id, mut is_old) =
                                    if let Some((sc, sio)) = saved_resume {
                                        (Some(sc), sio)
                                    } else {
                                        let cid = crate::history_sync::oldest_server_msg_id(
                                            &t.messages,
                                        )
                                        .or_else(|| {
                                            db_oldest.filter(|id| {
                                                crate::history_sync::is_server_msg_id(id)
                                            })
                                        });
                                        (cid, false)
                                    };
                                let had_local_cursor = cursor_id.is_some();
                                let mut can_walk_back = had_local_cursor
                                    && loaded_from_db <= current_req.have;

                                if cursor_id.is_none()
                                    || cloud_open_refresh
                                    || has_unhydrated_stubs
                                {
                                    remaining_pages =
                                        remaining_pages.saturating_sub(1);
                                    match crate::chat::get_cloud_messages(
                                        &s,
                                        &group_id,
                                        "9223372036854775808",
                                        false,
                                        50,
                                    )
                                    .await
                                    {
                                        Ok(cm_resp) => {
                                            performed_open_refresh = true;
                                            crate::chat::merge_group_history(
                                                &mut t, &cm_resp,
                                            );
                                            let (
                                                has_more,
                                                next_is_old,
                                                server_cursor,
                                            ) = crate::chat::parse_cloud_page_meta(
                                                &cm_resp,
                                            );
                                            if has_unhydrated_stubs
                                                && (has_more || next_is_old)
                                                && t.messages.iter().any(
                                                    crate::chat::is_unhydrated_media_stub,
                                                )
                                            {
                                                let mut stub_cursor = server_cursor
                                                    .clone()
                                                    .filter(|id| crate::history_sync::is_server_msg_id(id))
                                                    .or_else(|| {
                                                        (next_is_old && has_more).then(|| "9223372036854775808".to_string())
                                                    });
                                                let mut stub_is_old = next_is_old;
                                                for _ in 0..2 {
                                                    let Some(cur) = stub_cursor.clone() else {
                                                        break;
                                                    };
                                                    if !session_matches_active(&s)
                                                        || crate::account_manager::account_epoch() != poll_epoch
                                                        || wipe_gen_clone.load(std::sync::atomic::Ordering::SeqCst) != admission_wipe_gen
                                                    {
                                                        break;
                                                    }
                                                    let Ok(page_resp) = crate::chat::get_cloud_messages(
                                                        &s, &group_id, &cur, stub_is_old, 50,
                                                    )
                                                    .await
                                                    else {
                                                        break;
                                                    };
                                                    crate::chat::merge_group_history(
                                                        &mut t, &page_resp,
                                                    );
                                                    let (more_p, old_p, next_c) =
                                                        crate::chat::parse_cloud_page_meta(&page_resp);
                                                    if !t.messages.iter().any(crate::chat::is_unhydrated_media_stub)
                                                        || (!more_p && !(!stub_is_old && old_p))
                                                    {
                                                        break;
                                                    }
                                                    let candidate = next_c.filter(|id| {
                                                        crate::history_sync::is_server_msg_id(id)
                                                            && id != &cur
                                                    });
                                                    if candidate.is_none() && !stub_is_old && old_p && more_p {
                                                        stub_is_old = true;
                                                    } else {
                                                        stub_cursor = candidate;
                                                        stub_is_old = old_p;
                                                    }
                                                }
                                            }
                                            if !had_local_cursor {
                                                is_old = next_is_old;
                                                cursor_id =
                                                    crate::history_sync::oldest_server_msg_id(
                                                        &t.messages,
                                                    )
                                                    .or_else(|| {
                                                        server_cursor.filter(|id| {
                                                            crate::history_sync::is_server_msg_id(id)
                                                        })
                                                    })
                                                    .or_else(|| {
                                                        (next_is_old && has_more).then(|| {
                                                            "9223372036854775808".to_string()
                                                        })
                                                    });
                                                can_walk_back = has_more
                                                    && cursor_id.is_some();
                                                if !has_more {
                                                    server_exhausted = true;
                                                } else if cursor_id.is_none() {
                                                    api_error = Some(
                                                        "Con trỏ phân trang từ máy chủ không hợp lệ"
                                                            .into(),
                                                    );
                                                }
                                            } else if !has_more
                                                && loaded_from_db == 0
                                            {
                                                server_exhausted = true;
                                                can_walk_back = false;
                                            } else if t.messages.len()
                                                > current_req.have
                                            {
                                                can_walk_back = false;
                                            }
                                        }
                                        Err(e)
                                            if crate::chat::is_cloud_stop_retry(
                                                &e,
                                            ) =>
                                        {
                                            performed_open_refresh = true;
                                            if !had_local_cursor {
                                                server_exhausted = true;
                                            }
                                            can_walk_back = false;
                                        }
                                        Err(e) => {
                                            api_error = Some(e.to_string());
                                            can_walk_back = false;
                                        }
                                    }
                                }

                                if api_error.is_none()
                                    && can_walk_back
                                    && remaining_pages > 0
                                {
                                    ran_older_walk = true;
                                    let before_walk_fp =
                                        thread_persisted_fingerprint(&t.messages);
                                    let page_offset =
                                        MAX_CLOUD_PAGES - remaining_pages;
                                    let mut cursor = cursor_id.unwrap_or_else(
                                        || "9223372036854775808".into(),
                                    );
                                    let mut walked_to_more = false;
                                    for page in 1..=remaining_pages {
                                        if !session_matches_active(&s)
                                            || crate::account_manager::account_epoch()
                                                != poll_epoch
                                            || wipe_gen_clone.load(
                                                std::sync::atomic::Ordering::SeqCst,
                                            ) != admission_wipe_gen
                                        {
                                            walked_to_more = false;
                                            break;
                                        }
                                        let prev_len = t.messages.len();
                                        let cm_old =
                                            match crate::chat::get_cloud_messages(
                                                &s,
                                                &group_id,
                                                &cursor,
                                                is_old,
                                                50,
                                            )
                                            .await
                                            {
                                                Ok(resp) => resp,
                                                Err(e)
                                                    if crate::chat::is_cloud_stop_retry(&e) =>
                                                {
                                                    server_exhausted = true;
                                                    walked_to_more = false;
                                                    break;
                                                }
                                                Err(e) => {
                                                    api_error =
                                                        Some(e.to_string());
                                                    walked_to_more = false;
                                                    break;
                                                }
                                            };
                                        crate::chat::merge_group_history(
                                            &mut t, &cm_old,
                                        );
                                        let new_len = t.messages.len();
                                        {
                                            let _wipe_lock = wipe_gate_clone
                                                .lock()
                                                .unwrap_or_else(|e| {
                                                    e.into_inner()
                                                });
                                            if session_matches_active(&s)
                                                && crate::account_manager::account_epoch()
                                                    == poll_epoch
                                                && wipe_gen_clone.load(
                                                    std::sync::atomic::Ordering::SeqCst,
                                                ) == admission_wipe_gen
                                            {
                                                let display_page =
                                                    page_offset + page;
                                                let _ = gui_tx_clone.send(
                                                    GuiEvent::HistoryStatusUpdate {
                                                        text: format!(
                                                            "⏳ Đang đồng bộ lịch sử cũ (trang {display_page}/{MAX_CLOUD_PAGES} — {new_len} tin nhắn)…"
                                                        ),
                                                        account_uin: uin.clone(),
                                                    },
                                                );
                                                ctx_clone.request_repaint();
                                            }
                                        }
                                        let (
                                            more_after,
                                            next_is_old,
                                            resp_cursor,
                                        ) = crate::chat::parse_cloud_page_meta(
                                            &cm_old,
                                        );
                                        let next_cursor = resp_cursor
                                            .filter(|nc| {
                                                crate::history_sync::is_server_msg_id(nc)
                                                    && nc != &cursor
                                            })
                                            .or_else(|| {
                                                crate::history_sync::oldest_server_msg_id(
                                                    &t.messages,
                                                )
                                                .filter(|nc| nc != &cursor)
                                            });
                                        match crate::history_sync::next_cloud_page_action(
                                            &cursor,
                                            is_old,
                                            prev_len,
                                            new_len,
                                            more_after,
                                            next_is_old,
                                            next_cursor,
                                        ) {
                                            crate::history_sync::CloudPageAction::SwitchToOldStorage => {
                                                is_old = true;
                                                walked_to_more = true;
                                            }
                                            crate::history_sync::CloudPageAction::Continue {
                                                next_cursor: nc,
                                                next_is_old: nio,
                                            } => {
                                                cursor = nc;
                                                is_old = nio;
                                                walked_to_more = true;
                                            }
                                            crate::history_sync::CloudPageAction::Stalled => {
                                                api_error = Some(
                                                    "Con trỏ phân trang từ máy chủ không tiến thêm"
                                                        .into(),
                                                );
                                                walked_to_more = false;
                                                break;
                                            }
                                            crate::history_sync::CloudPageAction::Exhausted => {
                                                server_exhausted = true;
                                                walked_to_more = false;
                                                break;
                                            }
                                        }
                                        tokio::time::sleep(
                                            std::time::Duration::from_millis(
                                                150,
                                            ),
                                        )
                                        .await;
                                    }
                                    older_walk_changed =
                                        thread_persisted_fingerprint(&t.messages)
                                            != before_walk_fp;
                                    if walked_to_more {
                                        hit_page_cap_with_more = true;
                                        pending_resume_checkpoint =
                                            Some((cursor, is_old));
                                    }
                                }
                            }
                        }
                        let mut metadata_resolved = false;
                        if current_req.is_group
                            && !is_send2me
                            && (crate::chat::is_generic_thread_name(&t.name)
                                || t.avatar.as_deref().unwrap_or("").is_empty())
                        {
                            let before_name = t.name.clone();
                            let before_avatar = t.avatar.clone();
                            crate::chat::resolve_thread_names(
                                &s,
                                std::slice::from_mut(&mut t),
                            )
                            .await;
                            metadata_resolved = t.name != before_name
                                || t.avatar != before_avatar;
                        }
                        let cnt = t.messages.len();
                        let has_thread_payload =
                            !t.messages.is_empty() || !t.name.is_empty();
                        let remote_msgs_changed =
                            thread_persisted_fingerprint(&t.messages) != before_remote_fp;
                        let needs_persist = has_thread_payload
                            && (remote_msgs_changed
                                || metadata_resolved
                                || has_pending_unsaved);
                        if !db_read_ok && cnt <= current_req.have {
                            api_error = api_error.or(local_db_err);
                        }
                        let mut persist_err: Option<String> = None;
                        if needs_persist {
                            let snapshot = t.clone();
                            let db_path_write = db_path.clone();
                            let wipe_gate_write =
                                std::sync::Arc::clone(&wipe_gate_clone);
                            let wipe_gen_write =
                                std::sync::Arc::clone(&wipe_gen_clone);
                            match tokio::task::spawn_blocking(move || {
                                let _wipe_lock = wipe_gate_write
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner());
                                if wipe_gen_write
                                    .load(std::sync::atomic::Ordering::SeqCst)
                                    != admission_wipe_gen
                                {
                                    return Ok::<(), String>(());
                                }
                                let mut store =
                                    crate::store::MessageStore::open(
                                        &db_path_write,
                                    )
                                    .map_err(|e| e.to_string())?;
                                crate::store::persist_received_messages(
                                    &mut store,
                                    std::slice::from_ref(&snapshot),
                                )
                                .map_err(|e| e.to_string())?;
                                Ok::<(), String>(())
                            })
                            .await
                            {
                                Ok(Ok(())) => {}
                                Ok(Err(e)) => persist_err = Some(e),
                                Err(e) => persist_err = Some(e.to_string()),
                            }
                        }
                        let _wipe_lock = wipe_gate_clone
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        let wipe_still_unchanged = wipe_gen_clone
                            .load(std::sync::atomic::Ordering::SeqCst)
                            == admission_wipe_gen;
                        if wipe_still_unchanged {
                            if persist_err.is_some() {
                                let mut pending_map = pending_persist_map_clone
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner());
                                pending_map
                                    .insert(inflight_key.clone(), t.clone());
                            } else {
                                pending_persist_map_clone
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .remove(&inflight_key);
                                {
                                    let mut win_map = db_window_map_clone
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner());
                                    if db_read_ok {
                                        if let Some(next_win) =
                                            crate::history_sync::next_escalated_db_window(
                                                load_limit,
                                                raw_db_rows,
                                                cnt,
                                                current_req.have,
                                            )
                                        {
                                            win_map.insert(
                                                inflight_key.clone(),
                                                next_win,
                                            );
                                        } else {
                                            win_map.remove(&inflight_key);
                                        }
                                    }
                                }
                                {
                                    let mut resume_map = cloud_resume_map_clone
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner());
                                    if let Some(cp) = pending_resume_checkpoint
                                    {
                                        resume_map
                                            .insert(inflight_key.clone(), cp);
                                    } else if server_exhausted
                                        || (ran_older_walk
                                            && older_walk_changed)
                                    {
                                        resume_map.remove(&inflight_key);
                                    }
                                }
                            }
                            if session_matches_active(&s)
                                && crate::account_manager::account_epoch()
                                    == poll_epoch
                            {
                                if has_thread_payload {
                                    delivered_count = delivered_count.max(cnt);
                                    let _ = gui_tx_clone.send(
                                        GuiEvent::HistoryThreadsLoaded {
                                            threads: vec![t],
                                            account_uin: uin.clone(),
                                        },
                                    );
                                }
                                let effective_raw_rows = if db_read_ok {
                                    raw_db_rows
                                } else {
                                    load_limit
                                };
                                let completed_ok = api_error.is_none()
                                    && persist_err.is_none()
                                    && db_read_ok
                                    && !(hit_page_cap_with_more
                                        && cnt <= current_req.have);
                                if let Some(err) = persist_err {
                                    let _ = gui_tx_clone.send(
                                        GuiEvent::HistoryStatusUpdate {
                                            text: format!(
                                                "⚠️ Không thể lưu lịch sử vào máy ({err}) — bấm lại để thử lại"
                                            ),
                                            account_uin: uin.clone(),
                                        },
                                    );
                                } else if hit_page_cap_with_more
                                    && cnt <= current_req.have
                                    && api_error.is_none()
                                {
                                    let _ = gui_tx_clone.send(
                                        GuiEvent::HistoryStatusUpdate {
                                            text: "⏳ Vẫn còn tin nhắn cũ hơn phía sau — bấm 'Tải thêm' để tiếp tục quét"
                                                .into(),
                                            account_uin: uin.clone(),
                                        },
                                    );
                                } else {
                                    match crate::history_sync::decide_history_load_outcome(
                                        is_cloud_backed,
                                        current_req.user_initiated,
                                        current_req.have,
                                        cnt,
                                        effective_raw_rows,
                                        load_limit,
                                        server_exhausted,
                                        api_error.is_some(),
                                    ) {
                                        crate::history_sync::HistoryLoadOutcome::LoadedMore {
                                            added,
                                        } => {
                                            let _ = gui_tx_clone.send(
                                                GuiEvent::HistoryStatusUpdate {
                                                    text: format!(
                                                        "✅ Đã tải thêm {added} tin nhắn cũ ({cnt} tin trong hội thoại)"
                                                    ),
                                                    account_uin: uin.clone(),
                                                },
                                            );
                                        }
                                        crate::history_sync::HistoryLoadOutcome::TransientError => {
                                            if let Some(err) = api_error {
                                                let _ = gui_tx_clone.send(
                                                    GuiEvent::HistoryStatusUpdate {
                                                        text: format!(
                                                            "⚠️ Không thể tải thêm tin nhắn cũ ({err}) — bấm lại để thử lại"
                                                        ),
                                                        account_uin: uin.clone(),
                                                    },
                                                );
                                            }
                                        }
                                        crate::history_sync::HistoryLoadOutcome::ReachedStart => {
                                            let _ = gui_tx_clone.send(
                                                GuiEvent::HistoryReachedStart {
                                                    thread_id: group_id.clone(),
                                                    account_uin: uin.clone(),
                                                },
                                            );
                                        }
                                        crate::history_sync::HistoryLoadOutcome::DirectChatLocalExhausted => {
                                            let _ = gui_tx_clone.send(
                                                GuiEvent::HistoryStatusUpdate {
                                                    text: "ℹ️ Đã hiển thị toàn bộ tin nhắn 1-1 đã lưu trên máy. Dùng 'Đồng bộ tin nhắn từ điện thoại' trong Cài đặt để lấy thêm tin cũ."
                                                        .into(),
                                                    account_uin: uin.clone(),
                                                },
                                            );
                                        }
                                        crate::history_sync::HistoryLoadOutcome::Silent => {}
                                    }
                                }
                                let _ = gui_tx_clone.send(
                                    GuiEvent::HistoryLoadFinished {
                                        thread_id: group_id.clone(),
                                        account_uin: uin,
                                        completed: completed_ok,
                                    },
                                );
                                ctx_clone.request_repaint();
                            }
                        }
                    }
                }
                // Atomic handoff: pop same-generation follow-up or remove entry under one lock.
                let next_req = {
                    let mut map = inflight_map_clone
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    let same_gen = crate::account_manager::account_epoch()
                        == poll_epoch
                        && wipe_gen_clone
                            .load(std::sync::atomic::Ordering::SeqCst)
                            == admission_wipe_gen;
                    let followup = if same_gen {
                        map.get_mut(&inflight_key)
                            .filter(|e| e.owner_id == owner_id)
                            .and_then(|entry| {
                                if performed_open_refresh {
                                    entry.followup_refresh = None;
                                }
                                entry
                                    .followup_explicit
                                    .take()
                                    .or_else(|| entry.followup_refresh.take())
                            })
                    } else {
                        None
                    };
                    if followup.is_none()
                        && map
                            .get(&inflight_key)
                            .is_some_and(|e| e.owner_id == owner_id)
                    {
                        map.remove(&inflight_key);
                    }
                    followup
                };
                match next_req {
                    Some(mut req) => {
                        req.have = req.have.max(delivered_count);
                        current_req = req;
                    }
                    None => break,
                }
            }
        });
    }

    pub(super) fn spawn_hydrate_media_stubs(
        &self,
        args: HydrateMediaStubsArgs,
        session: &std::sync::Arc<tokio::sync::Mutex<Session>>,
        gui_tx: &GuiTx,
        egui_ctx: &egui::Context,
    ) {
        let HydrateMediaStubsArgs {
            thread_id,
            is_group,
            target_msg_id,
            have,
            user_initiated,
        } = args;
        let poll_epoch = crate::account_manager::account_epoch();
        let admission_wipe_gen =
            self.wipe_gen.load(std::sync::atomic::Ordering::SeqCst);
        let inflight_key = (
            poll_epoch,
            admission_wipe_gen,
            thread_id.clone(),
            target_msg_id.clone(),
        );
        {
            let mut set = self.media_stub_hydrate_inflight
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if !set.insert(inflight_key.clone()) {
                return;
            }
        }
        struct MediaStubInflightGuard {
            set: MediaStubHydrateInflightSet,
            key: (u64, u64, String, Option<String>),
        }
        impl Drop for MediaStubInflightGuard {
            fn drop(&mut self) {
                let mut set = self
                    .set
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                set.remove(&self.key);
            }
        }
        let guard = MediaStubInflightGuard {
            set: std::sync::Arc::clone(&self.media_stub_hydrate_inflight),
            key: inflight_key,
        };
        let pending_persist_map_clone =
            std::sync::Arc::clone(&self.pending_persist);
        let wipe_gen_clone = std::sync::Arc::clone(&self.wipe_gen);
        let wipe_gate_clone = std::sync::Arc::clone(&self.wipe_gate);
        let session_clone = session.clone();
        let gui_tx_clone = gui_tx.clone();
        let ctx_clone = egui_ctx.clone();
        tokio::spawn(async move {
            let _guard = guard;
            let s = session_clone.lock().await.clone();
            let still_valid = |s: &crate::session::Session| {
                s.login.is_some()
                    && session_matches_active(s)
                    && crate::account_manager::account_epoch() == poll_epoch
                    && wipe_gen_clone.load(std::sync::atomic::Ordering::SeqCst)
                        == admission_wipe_gen
            };
            if !still_valid(&s) {
                return;
            }
            let is_send2me = s
                .login
                .as_ref()
                .is_some_and(|l| !l.send2me_id.is_empty() && l.send2me_id == thread_id);
            let uin = s
                .login
                .as_ref()
                .map(|l| l.uin.clone())
                .unwrap_or_default();
            let db_path = crate::store::db_path_for_account(&uin);
            let is_cloud_backed = is_group || is_send2me;
            let db_window = have.max(200);
            let gid_db = thread_id.clone();
            let db_path_read = db_path.clone();
            let db_join = tokio::task::spawn_blocking(move || {
                let mut thread = Thread {
                    presentation: Default::default(),
                    unread: Default::default(),
                    id: gid_db,
                    name: String::new(),
                    preview: String::new(),
                    time: String::new(),
                    avatar: None,
                    is_group: is_group && !is_send2me,
                    messages: Vec::new(),
                    vanish: None,
                };
                let store = crate::store::MessageStore::open(&db_path_read)
                    .map_err(|e| e.to_string())?;
                store
                    .hydrate_single_thread(&mut thread, db_window)
                    .map_err(|e| e.to_string())?;
                Ok::<Thread, String>(thread)
            })
            .await;

            let mut t = match db_join {
                Ok(Ok(thread)) => thread,
                Ok(Err(err)) => {
                    if user_initiated && still_valid(&s) {
                        let _ = gui_tx_clone.send(
                            GuiEvent::MediaStubHydrationFeedback {
                                account_uin: uin,
                                message: format!(
                                    "⚠️ Không thể đọc hội thoại trên máy ({err})"
                                ),
                            },
                        );
                        ctx_clone.request_repaint();
                    }
                    return;
                }
                Err(err) => {
                    if user_initiated && still_valid(&s) {
                        let _ = gui_tx_clone.send(
                            GuiEvent::MediaStubHydrationFeedback {
                                account_uin: uin,
                                message: format!(
                                    "⚠️ Không thể đọc hội thoại trên máy ({err})"
                                ),
                            },
                        );
                        ctx_clone.request_repaint();
                    }
                    return;
                }
            };

            let pending_key = (
                poll_epoch,
                admission_wipe_gen,
                thread_id.clone(),
            );
            if let Some(pending_t) = pending_persist_map_clone
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&pending_key)
                .cloned()
            {
                crate::chat::merge_thread_into(&mut t, pending_t, false);
            }

            let has_media_url = |m: &crate::chat::ChatMessage| {
                let valid_remote = |u: &str| {
                    !u.trim().is_empty()
                        && !crate::chat::is_device_local_media_uri(u)
                };
                m.link_url.as_deref().is_some_and(valid_remote)
                    || m.link_thumb.as_deref().is_some_and(valid_remote)
            };
            let needs_target_hydration = |t: &Thread| {
                target_msg_id.as_deref().is_some_and(|tid| {
                    t.messages
                        .iter()
                        .find(|m| m.id == tid)
                        .is_some_and(|m| !has_media_url(m))
                })
            };

            let before_fp = thread_persisted_fingerprint(&t.messages);
            let target_was_stub = needs_target_hydration(&t);
            let stub_ids_before: std::collections::HashSet<String> = t
                .messages
                .iter()
                .filter(|m| crate::chat::is_unhydrated_media_stub(m))
                .map(|m| m.id.clone())
                .collect();
            let mut api_error: Option<String> = None;

            if is_cloud_backed {
                if let Some(ref tid) = target_msg_id {
                    if crate::history_sync::is_server_msg_id(tid)
                        && still_valid(&s)
                    {
                        match crate::chat::get_cloud_messages_jump(
                            &s, &thread_id, tid, true, 50,
                        )
                        .await
                        {
                            Ok(resp) => {
                                crate::chat::merge_group_history(&mut t, &resp);
                            }
                            Err(e) if crate::chat::is_cloud_stop_retry(&e) => {}
                            Err(e) => {
                                api_error =
                                    api_error.or_else(|| Some(e.to_string()));
                            }
                        }
                        if needs_target_hydration(&t) && still_valid(&s) {
                            let cursor_above = tid
                                .parse::<u64>()
                                .ok()
                                .map(|n| n.saturating_add(1).to_string())
                                .unwrap_or_else(|| {
                                    "9223372036854775808".to_string()
                                });
                            match crate::chat::get_cloud_messages(
                                &s,
                                &thread_id,
                                &cursor_above,
                                true,
                                50,
                            )
                            .await
                            {
                                Ok(resp) => {
                                    crate::chat::merge_group_history(
                                        &mut t, &resp,
                                    );
                                }
                                Err(e)
                                    if crate::chat::is_cloud_stop_retry(&e) => {}
                                Err(e) => {
                                    api_error = api_error
                                        .or_else(|| Some(e.to_string()));
                                }
                            }
                        }
                    }
                }

                let still_missing = needs_target_hydration(&t)
                    || t.messages
                        .iter()
                        .any(crate::chat::is_unhydrated_media_stub);
                if still_missing && still_valid(&s) {
                    match crate::chat::get_cloud_messages(
                        &s,
                        &thread_id,
                        "9223372036854775808",
                        false,
                        50,
                    )
                    .await
                    {
                        Ok(cm_resp) => {
                            crate::chat::merge_group_history(&mut t, &cm_resp);
                            let (has_more, next_is_old, server_cursor) =
                                crate::chat::parse_cloud_page_meta(&cm_resp);
                            if (has_more || next_is_old)
                                && (needs_target_hydration(&t)
                                    || t.messages.iter().any(
                                        crate::chat::is_unhydrated_media_stub,
                                    ))
                            {
                                let mut cur_opt = server_cursor
                                    .filter(|id| {
                                        crate::history_sync::is_server_msg_id(
                                            id,
                                        )
                                    })
                                    .or_else(|| {
                                        next_is_old.then(|| {
                                            "9223372036854775808".to_string()
                                        })
                                    });
                                let mut cur_is_old = next_is_old;
                                for _ in 0..4 {
                                    if !still_valid(&s) {
                                        break;
                                    }
                                    let Some(cur) = cur_opt.clone() else {
                                        break;
                                    };
                                    let page_resp =
                                        match crate::chat::get_cloud_messages(
                                            &s,
                                            &thread_id,
                                            &cur,
                                            cur_is_old,
                                            50,
                                        )
                                        .await
                                        {
                                            Ok(r) => r,
                                            Err(e)
                                                if crate::chat::is_cloud_stop_retry(
                                                    &e,
                                                ) =>
                                            {
                                                break;
                                            }
                                            Err(e) => {
                                                api_error = api_error.or_else(
                                                    || Some(e.to_string()),
                                                );
                                                break;
                                            }
                                        };
                                    crate::chat::merge_group_history(
                                        &mut t, &page_resp,
                                    );
                                    let target_done = target_msg_id
                                        .is_some()
                                        && !needs_target_hydration(&t);
                                    if target_done
                                        || !t.messages.iter().any(
                                            crate::chat::is_unhydrated_media_stub,
                                        )
                                    {
                                        break;
                                    }
                                    let (more_p, old_p, next_c) =
                                        crate::chat::parse_cloud_page_meta(
                                            &page_resp,
                                        );
                                    if !more_p && !(!cur_is_old && old_p) {
                                        break;
                                    }
                                    let candidate = next_c.filter(|id| {
                                        crate::history_sync::is_server_msg_id(
                                            id,
                                        ) && id != &cur
                                    });
                                    if candidate.is_none()
                                        && !cur_is_old
                                        && old_p
                                        && more_p
                                    {
                                        cur_is_old = true;
                                    } else {
                                        cur_opt = candidate;
                                        cur_is_old = old_p;
                                    }
                                }
                            }
                        }
                        Err(e) if crate::chat::is_cloud_stop_retry(&e) => {}
                        Err(e) => {
                            api_error =
                                api_error.or_else(|| Some(e.to_string()));
                        }
                    }
                }

                if is_group
                    && !is_send2me
                    && (needs_target_hydration(&t)
                        || t.messages
                            .iter()
                            .any(crate::chat::is_unhydrated_media_stub))
                    && still_valid(&s)
                {
                    if let Ok(gh_resp) =
                        crate::chat::get_group_history_raw(&s, &thread_id, 50)
                            .await
                    {
                        crate::chat::merge_group_history(&mut t, &gh_resp);
                    }
                }
            } else if still_valid(&s) {
                let mut one = vec![t.clone()];
                match crate::chat::get_last_msgs(
                    &s,
                    std::slice::from_ref(&thread_id),
                )
                .await
                {
                    Ok(resp) => {
                        crate::chat::merge_previews(&mut one, &resp);
                        if let Some(updated) =
                            one.into_iter().find(|x| x.id == thread_id)
                        {
                            t = updated;
                        }
                    }
                    Err(e) => {
                        api_error = Some(e.to_string());
                    }
                }
            }

            let changed = thread_persisted_fingerprint(&t.messages) != before_fp;
            let target_now_hydrated =
                target_was_stub && !needs_target_hydration(&t);
            let any_stub_hydrated = t
                .messages
                .iter()
                .any(|m| stub_ids_before.contains(&m.id) && has_media_url(m));

            if changed {
                let snapshot = t.clone();
                let db_path_write = db_path;
                let wipe_gate_write = std::sync::Arc::clone(&wipe_gate_clone);
                let wipe_gen_write = std::sync::Arc::clone(&wipe_gen_clone);
                let _ = tokio::task::spawn_blocking(move || {
                    let _wipe_lock = wipe_gate_write
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if wipe_gen_write.load(std::sync::atomic::Ordering::SeqCst)
                        != admission_wipe_gen
                    {
                        return;
                    }
                    if let Ok(mut store) =
                        crate::store::MessageStore::open(&db_path_write)
                    {
                        let _ = crate::store::persist_received_messages(
                            &mut store,
                            std::slice::from_ref(&snapshot),
                        );
                    }
                })
                .await;
            }

            let _wipe_lock =
                wipe_gate_clone.lock().unwrap_or_else(|e| e.into_inner());
            if !still_valid(&s) {
                return;
            }
            if changed {
                let _ = gui_tx_clone.send(GuiEvent::HistoryThreadsLoaded {
                    threads: vec![t],
                    account_uin: uin.clone(),
                });
            }
            if user_initiated {
                let feedback = if target_now_hydrated || any_stub_hydrated {
                    "✅ Đã tải dữ liệu ảnh/tệp từ máy chủ Zalo".to_string()
                } else if !is_cloud_backed {
                    "ℹ️ Ảnh/tệp 1-1 cũ không lưu trên Cloud Zalo — hãy đồng bộ lại từ Zalo trên điện thoại để nạp đường dẫn gốc".to_string()
                } else if let Some(err) = api_error {
                    format!("⚠️ Không thể tải ảnh/tệp từ máy chủ ({err}) — bấm lại để thử lại")
                } else {
                    "⚠️ Máy chủ Zalo không còn trả đường dẫn cho ảnh/tệp này (có thể đã quá hạn lưu trữ)".to_string()
                };
                let _ = gui_tx_clone.send(
                    GuiEvent::MediaStubHydrationFeedback {
                        account_uin: uin,
                        message: feedback,
                    },
                );
            }
            ctx_clone.request_repaint();
        });
    }
}

pub(super) fn spawn_poll_messages(
    known_threads: Vec<(String, String, bool)>,
    session: &std::sync::Arc<tokio::sync::Mutex<Session>>,
    poll_state: &std::sync::Arc<tokio::sync::Mutex<crate::chat::PollState>>,
    gui_tx: &GuiTx,
    egui_ctx: &egui::Context,
) {
    static IS_POLLING: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    if IS_POLLING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }

    let session_clone = session.clone();
    let poll_clone = poll_state.clone();
    let gui_tx_clone = gui_tx.clone();
    let ctx_clone = egui_ctx.clone();
    tokio::spawn(async move {
        let s = session_clone.lock().await.clone();
        let poll_epoch = crate::account_manager::account_epoch();
        if s.login.is_some() && session_matches_active(&s) {
            let mut temp_threads: Vec<Thread> = known_threads
                .into_iter()
                .map(|(id, name, is_group)| Thread {
                    presentation: Default::default(),
                    unread: Default::default(),
                    id,
                    name,
                    preview: String::new(),
                    time: String::new(),
                    avatar: None,
                    is_group,
                    messages: Vec::new(),
                    vanish: None,
                })
                .collect();

            let mut poll_err: Option<anyhow::Error> = None;
            let mut poll_updated = false;
            for _ in 0..3 {
                if !session_matches_active(&s)
                    || crate::account_manager::account_epoch() != poll_epoch
                {
                    break;
                }
                let poll_res = {
                    let mut ps = poll_clone.lock().await;
                    crate::chat::get_chat_from_polling(&s, &mut ps).await
                };
                match poll_res {
                    Ok(lp_resp) => {
                        poll_updated = true;
                        crate::chat::merge_previews(
                            &mut temp_threads,
                            &lp_resp,
                        );
                        let data_node =
                            lp_resp.get("data").unwrap_or(&lp_resp);
                        let sync_evs =
                            crate::chat::extract_mobile_sync_controls(
                                data_node,
                            );
                        if !sync_evs.is_empty() {
                            let s_sync = s.clone();
                            let gui_tx_sync = gui_tx_clone.clone();
                            let ctx_sync = ctx_clone.clone();
                            tokio::spawn(async move {
                                handle_mobile_sync_controls(
                                    sync_evs,
                                    s_sync,
                                    gui_tx_sync,
                                    ctx_sync,
                                    false,
                                )
                                .await;
                            });
                        }
                        let more = data_node
                            .get("more")
                            .and_then(serde_json::Value::as_i64)
                            .unwrap_or(0);
                        let has_reset = data_node
                            .get("resetLastActionId")
                            .and_then(serde_json::Value::as_str)
                            .map(|r| r != "0" && !r.is_empty())
                            .unwrap_or(false);
                        if more == 0 && !has_reset {
                            break;
                        }
                    }
                    Err(e) => {
                        poll_err = Some(e);
                        break;
                    }
                }
            }

            if poll_updated && session_matches_active(&s) {
                let uin_save = s
                    .login
                    .as_ref()
                    .map(|l| l.uin.clone())
                    .unwrap_or_default();
                let ps_snap = poll_clone.lock().await.clone();
                tokio::task::spawn_blocking(move || ps_snap.save_for(&uin_save));
            }
            match poll_err {
                Some(e) => {
                    if !session_matches_active(&s)
                        || crate::account_manager::account_epoch() != poll_epoch
                    {
                        IS_POLLING.store(false, std::sync::atomic::Ordering::SeqCst);
                        return;
                    }
                    if crate::session::SessionStatus::from_error(&e)
                        == crate::session::SessionStatus::Expired
                    {
                        if QR_LOGIN_ACTIVE.load(std::sync::atomic::Ordering::SeqCst)
                            || !session_matches_active(&s)
                        {
                            IS_POLLING.store(false, std::sync::atomic::Ordering::SeqCst);
                            return;
                        }
                        let should_request_qr = {
                            let mut sl = session_clone.lock().await;
                            if sl.login.is_none() {
                                false
                            } else {
                                sl.mark_expired();
                                let _ = sl.save_to_file("session.json");
                                sl.logout();
                                true
                            }
                        };
                        if should_request_qr
                            && !QR_LOGIN_ACTIVE.swap(true, std::sync::atomic::Ordering::SeqCst)
                        {
                            let _ = gui_tx_clone.send(GuiEvent::SessionExpired(
                                "Phiên đăng nhập (zpw_sek) đã hết hạn".into(),
                            ));
                            ctx_clone.request_repaint();
                            if let Some(tx) = WORKER_TX.get() {
                                let _ = tx.send(WorkerCmd::RequestQr);
                            }
                        }
                    } else {
                        // The session is untouched: report and retry on
                        // the next poll instead of logging the user out.
                        crate::logger::log_error(
                            "gui::poll_messages",
                            &e.to_string(),
                        );
                        let _ = gui_tx_clone.send(
                            GuiEvent::SessionUnreachable(e.to_string()),
                        );
                        ctx_clone.request_repaint();
                    }
                }
                None => {
                    if !session_matches_active(&s)
                        || crate::account_manager::account_epoch() != poll_epoch
                    {
                        IS_POLLING.store(false, std::sync::atomic::Ordering::SeqCst);
                        return;
                    }
                    temp_threads.retain(|t| !t.messages.is_empty());
                    if !temp_threads.is_empty() {
                        // Skip UI churn when nothing actually changed (#135:
                        // every tick even with zero new messages).
                        let fingerprint = |ts: &[Thread]| -> u64 {
                            use std::hash::{Hash, Hasher};
                            let mut h = std::collections::hash_map::DefaultHasher::new();
                            for th in ts {
                                th.id.hash(&mut h);
                                th.preview.hash(&mut h);
                                th.messages.len().hash(&mut h);
                                th.messages
                                    .last()
                                    .map(|m| m.id.clone())
                                    .unwrap_or_default()
                                    .hash(&mut h);
                                th.unread.last_seen_id.hash(&mut h);
                                th.unread.unread_ids.len().hash(&mut h);
                                th.unread.marked_unread.hash(&mut h);
                            }
                            h.finish()
                        };
                        static LAST_SENT: std::sync::Mutex<(u64, u64)> =
                            std::sync::Mutex::new((0, 0));
                        let fp = fingerprint(&temp_threads);
                        let is_fresh = match LAST_SENT.lock() {
                            Ok(mut g) => {
                                if *g == (poll_epoch, fp) {
                                    false
                                } else {
                                    *g = (poll_epoch, fp);
                                    true
                                }
                            }
                            Err(_) => true,
                        };
                        if is_fresh && session_matches_active(&s) {
                            // Deliver polled messages to UI immediately without blocking on profile HTTP
                            let _ = gui_tx_clone
                                .send(GuiEvent::LiveThreadsUpdated(temp_threads.clone()));
                            ctx_clone.request_repaint();
                        }
                        let needs_resolve = temp_threads.iter().any(|t| {
                            !t.presentation.contact_name
                                && (t.name.is_empty()
                                    || crate::chat::is_placeholder_thread_name(&t.name, &t.id)
                                    || crate::chat::is_generic_thread_name(&t.name))
                        });
                        if needs_resolve {
                            crate::chat::resolve_thread_names(
                                &s,
                                &mut temp_threads,
                            )
                            .await;
                            if session_matches_active(&s)
                                && crate::account_manager::account_epoch() == poll_epoch
                            {
                                let _ = gui_tx_clone
                                    .send(GuiEvent::ThreadsUpdated(temp_threads.clone()));
                                ctx_clone.request_repaint();
                            }
                        }
                        let rules = crate::api_mcp::load_autoreply_rules();
                        if rules.iter().any(|r| r.enabled) {
                            for t in &temp_threads {
                                for m in &t.messages {
                                    if !m.is_outgoing {
                                        if let Some(matched) = crate::api_mcp::match_autoreply_rule(&rules, &m.text, t.is_group) {
                                            let reply_text = matched.reply_text;
                                            let client_id = crate::chat::next_client_message_id();
                                            let res = if t.is_group {
                                                crate::chat::send_group_message_with_client_id(&s, &t.id, &reply_text, client_id).await
                                            } else {
                                                crate::chat::send_message_with_client_id(&s, &t.id, &reply_text, client_id).await
                                            };
                                            if let Ok(resp) = res {
                                                if resp_error_code(&resp).is_none() {
                                                    let msg_id = extract_msg_id(&resp);
                                                    let _ = gui_tx_clone.send(GuiEvent::MessageSent {
                                                        account_uin: String::new(),
                                                        client_message_id: client_id.to_string(),
                                                        thread_id: t.id.clone(),
                                                        text: reply_text,
                                                        mentions: Vec::new(),
                                                        msg_id,
                                                        op_id: 0,
                                                        draft_revision: None,
                                                    });
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        IS_POLLING.store(false, std::sync::atomic::Ordering::SeqCst);
    });
}

pub(super) fn spawn_sync_history(
    threads: Vec<(String, String, bool)>,
    session: &std::sync::Arc<tokio::sync::Mutex<Session>>,
    gui_tx: &GuiTx,
    egui_ctx: &egui::Context,
) {
    use std::sync::atomic::Ordering;
    if crate::history_sync::RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    crate::history_sync::CANCEL.store(false, Ordering::Relaxed);
    let session_clone = session.clone();
    let gui_tx_clone = gui_tx.clone();
    let ctx_clone = egui_ctx.clone();
    tokio::spawn(async move {
        let s = session_clone.lock().await.clone();
        let uin = s
            .login
            .as_ref()
            .map(|l| l.uin.as_str())
            .unwrap_or_default()
            .to_string();
        let total = threads.len();
        let mut added = 0;
        let mut errors = Vec::new();
        let mut synced_threads = Vec::with_capacity(total);
        for (i, (id, name, is_group)) in threads.into_iter().enumerate() {
            if crate::history_sync::CANCEL.load(Ordering::Relaxed) {
                break;
            }
            let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                "Đang đồng bộ {}/{total} · {name}",
                i + 1
            )));
            ctx_clone.request_repaint();
            let mut t = Thread {
                id,
                name,
                preview: String::new(),
                time: String::new(),
                avatar: None,
                is_group,
                messages: Vec::new(),
                ..Default::default()
            };
            match crate::history_sync::sync_thread(&s, &mut t).await {
                Ok(n) => {
                    added += n;
                    if !t.messages.is_empty() {
                        synced_threads.push(t);
                    }
                }
                Err(e) => errors.push(format!("{}: {e}", t.name)),
            }
        }
        let db_path = crate::store::db_path_for_account(&uin);
        let uin_cache = uin.clone();
        if let Ok(updated_threads) = tokio::task::spawn_blocking(move || {
            let mut updated_threads = crate::chat::load_threads_cache_for(&uin_cache);
            crate::store::load_history_into_threads(
                &db_path,
                &mut updated_threads,
                crate::store::MessageStore::PRELOAD_MSGS,
            );
            for synced in synced_threads {
                if let Some(existing) =
                    updated_threads.iter_mut().find(|x| x.id == synced.id)
                {
                    crate::chat::merge_thread_into(existing, synced, false);
                } else {
                    updated_threads.push(synced);
                }
            }
            crate::chat::save_threads_cache_for(&uin_cache, &updated_threads);
            updated_threads
        })
        .await
        {
            if session_matches_active(&s) {
                let _ = gui_tx_clone.send(GuiEvent::ThreadsUpdated(updated_threads));
            }
        }
        if session_matches_active(&s) {
            let _ = gui_tx_clone.send(GuiEvent::SyncFinished {
                added,
                errors,
                cancelled: crate::history_sync::CANCEL.load(Ordering::Relaxed),
            });
            ctx_clone.request_repaint();
        }
        crate::history_sync::RUNNING.store(false, Ordering::SeqCst);
    });
}

struct PhoneSyncRunGuard;

impl Drop for PhoneSyncRunGuard {
    fn drop(&mut self) {
        use std::sync::atomic::Ordering;
        crate::history_sync::PHONE_SYNC_MANUAL_ACTIVE.store(false, Ordering::SeqCst);
        crate::history_sync::PHONE_SYNC_PROMPT_ACTIVE.store(false, Ordering::SeqCst);
        crate::history_sync::PHONE_SYNC_RUNNING.store(false, Ordering::SeqCst);
    }
}

pub(super) fn spawn_sync_phone_messages(
    mut threads: Vec<Thread>,
    mode: crate::history_sync::PhoneSyncMode,
    session: &std::sync::Arc<tokio::sync::Mutex<Session>>,
    poll_state: &std::sync::Arc<tokio::sync::Mutex<crate::chat::PollState>>,
    gui_tx: &GuiTx,
    egui_ctx: &egui::Context,
) {
    use std::sync::atomic::Ordering;
    let is_phone_sync = mode.is_phone_sync();
    let is_manual = mode.is_manual();
    let acquired_now = crate::history_sync::PHONE_SYNC_RUNNING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok();
    if !acquired_now {
        if !is_phone_sync {
            return;
        }
        if !is_manual && crate::history_sync::PHONE_SYNC_PROMPT_ACTIVE.load(Ordering::SeqCst) {
            return;
        }
        if is_manual && crate::history_sync::PHONE_SYNC_MANUAL_ACTIVE.load(Ordering::SeqCst) {
            let msg = crate::i18n::tr(
                "📲 Đang chờ điện thoại xác nhận yêu cầu đồng bộ — hãy mở Zalo trên điện thoại…",
                "📲 Waiting for your phone to confirm the sync request — check Zalo on your phone…",
            )
            .to_string();
            let _ = gui_tx.send(GuiEvent::StatusToast(msg));
            egui_ctx.request_repaint();
            return;
        }
    }
    let session_clone = session.clone();
    let poll_clone = poll_state.clone();
    let gui_tx_clone = gui_tx.clone();
    let ctx_clone = egui_ctx.clone();
    tokio::spawn(async move {
        if !acquired_now {
            crate::history_sync::PHONE_SYNC_CANCEL.store(true, Ordering::SeqCst);
            let mut acquired = false;
            for _ in 0..120 {
                if crate::history_sync::PHONE_SYNC_RUNNING
                    .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
                {
                    acquired = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            if !acquired {
                if is_manual {
                    let msg = crate::i18n::tr(
                        "⚠️ Tiến trình đồng bộ nền đang bận, vui lòng bấm đồng bộ lại sau vài giây…",
                        "⚠️ Background sync is still finishing, please click Sync again in a moment…",
                    )
                    .to_string();
                    let _ = gui_tx_clone.send(GuiEvent::StatusToast(msg));
                    ctx_clone.request_repaint();
                }
                return;
            }
        }
        crate::history_sync::PHONE_SYNC_PROMPT_ACTIVE.store(is_phone_sync, Ordering::SeqCst);
        crate::history_sync::PHONE_SYNC_MANUAL_ACTIVE.store(is_manual, Ordering::SeqCst);
        let _run_guard = PhoneSyncRunGuard;
        crate::history_sync::PHONE_SYNC_CANCEL.store(false, Ordering::SeqCst);

        let s = session_clone.lock().await.clone();
        let gui_tx_prog = gui_tx_clone.clone();
        let ctx_prog = ctx_clone.clone();
        let res = crate::history_sync::sync_phone_messages_with_mode(
            &s,
            &poll_clone,
            &mut threads,
            mode,
            move |progress, status| {
                let _ = gui_tx_prog.send(GuiEvent::PhoneSyncProgress {
                    progress,
                    status,
                });
                ctx_prog.request_repaint();
            },
        )
        .await;
        let cancelled = crate::history_sync::PHONE_SYNC_CANCEL
            .load(Ordering::Relaxed);
        let phone_error = crate::history_sync::last_phone_sync_error();
        if session_matches_active(&s) {
            match res {
                Ok(report) => {
                    let _ = gui_tx_clone.send(GuiEvent::PhoneSyncFinished {
                        threads,
                        added: report.added,
                        active_threads: report.active_threads,
                        cancelled,
                        error: None,
                        phone_error,
                        phone_confirmed: report.phone_confirmed,
                        phone_imported: report.phone_imported,
                        warnings: report.warnings,
                        manual: is_manual,
                    });
                }
                Err(e) => {
                    let _ = gui_tx_clone.send(GuiEvent::PhoneSyncFinished {
                        threads,
                        added: 0,
                        active_threads: 0,
                        cancelled,
                        error: Some(e.to_string()),
                        phone_error,
                        phone_confirmed: false,
                        phone_imported: 0,
                        warnings: Vec::new(),
                        manual: is_manual,
                    });
                }
            }
            ctx_clone.request_repaint();
        }
    });
}

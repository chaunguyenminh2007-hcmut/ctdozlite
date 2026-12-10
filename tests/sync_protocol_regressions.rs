//! Regression tests for native PC WebSocket queue cursors and Sync V2 payload/dedup rules.
//!
//! Uses only synthetic identifiers and offline payloads (no network, no real user data).

use serde_json::json;
use zalo_rust::chat::{extract_mobile_sync_controls, MobileSyncControlEvent, MobileSyncV1Status};
use zalo_rust::history_sync::{
    clear_pending_sync_v2_batches, drain_pending_sync_v2_batches, enqueue_pending_sync_v2_batch,
    mark_stale_sync_v2_disposed, pending_sync_v2_batch_count, pending_sync_v2_last_elapsed_secs,
    remove_sync_v2_session,
};
use zalo_rust::socket::{extract_queue_cursor, pull_frame_with_cursor, CMD_CTRL_PULL_CTRL};
use zalo_rust::store::{persist_threads, MessageStore, StoredMessage};
use zalo_rust::zproto_host::ZprotoHost;

#[test]
fn zproto_host_rejects_different_invalid_bytes_after_loading_a_module() {
    let wasm = [
        b"\0asm\x01\0\0\0\x01\x04\x01\x60\0\0".as_slice(),
        b"\x03\x03\x02\0\0\x05\x03\x01\0\x01",
        b"\x07\x36\x03\x06memory\x02\0",
        b"\x13__wbindgen_export_2\0\0\x13__wbindgen_export_1\0\x01",
        b"\x0a\x07\x02\x02\0\x0b\x02\0\x0b",
    ]
    .concat();
    assert!(ZprotoHost::load_from_bytes(&wasm).is_ok());
    assert!(ZprotoHost::load_from_bytes(b"invalid wasm").is_err());
    assert!(ZprotoHost::load_from_bytes(&wasm).is_ok());
}

#[test]
fn zproto_host_loads_installed_zalo_pc_wasm_and_generates_ed25519_keypair() {
    if !zalo_rust::zproto_host::has_installed_zalo_pc_app() {
        return;
    }
    let host = ZprotoHost::load().expect("installed Zalo PC libzproto WASM should load");
    let (pubk, privk) = host
        .generate_keypair()
        .expect("libzproto generate_keypair should succeed");
    assert_eq!(pubk.len(), 33, "expected 33-byte 0x05-prefixed public key");
    assert_eq!(privk.len(), 32, "expected 32-byte private key");
    assert_eq!(pubk[0], 0x05, "expected Curve25519 0x05 prefix byte");
    let (pubk2, privk2) = host
        .generate_keypair()
        .expect("second generate_keypair should succeed");
    assert_ne!(pubk, pubk2, "ephemeral keypairs must be distinct");
    assert_ne!(privk, privk2, "ephemeral private keys must be distinct");
    let agreement = host
        .calculate_agreement(&privk, &pubk2)
        .expect("calculate_agreement should succeed");
    assert_eq!(agreement.len(), 32);
    let agreement2 = host
        .calculate_agreement(&privk2, &pubk)
        .expect("symmetric calculate_agreement should succeed");
    assert_eq!(agreement, agreement2);
}

#[test]
fn photo_original_survives_history_hydration_and_persistence() {
    let mut store = MessageStore::open(":memory:").unwrap();
    let thread_id = "1000000000000000001";
    let original = "https://example.invalid/original.jpg";
    store.upsert_message(&StoredMessage {
        msg_id: "1000000000000000002".into(),
        thread_id: thread_id.into(),
        sender_id: thread_id.into(),
        sender_name: "User A".into(),
        text: "[Hình ảnh]".into(),
        msg_type: "chat.photo".into(),
        ts: 1700000000000,
        is_outgoing: false,
        raw_json: json!({
            "link_thumb": "https://example.invalid/thumb.jpg",
            "link_url": "https://example.invalid/full.jpg",
            "photo_original_url": original
        }).to_string(),
    }).unwrap();
    let mut threads = vec![zalo_rust::chat::Thread {
        id: thread_id.into(),
        ..Default::default()
    }];
    store.hydrate_threads(&mut threads, 10).unwrap();
    assert_eq!(threads[0].messages[0].photo_original_url.as_deref(), Some(original));

    let mut copy = MessageStore::open(":memory:").unwrap();
    persist_threads(&mut copy, &threads).unwrap();
    let messages = copy.messages_for(thread_id, 10).unwrap();
    let raw: serde_json::Value = serde_json::from_str(&messages[0].raw_json).unwrap();
    assert_eq!(raw["photo_original_url"], original);
}

#[test]
fn v1_transfer_error_distinguishes_phone_status_from_failure() {
    let payload = json!({
        "controls": [
            { "act_type": "syncmsgmb", "act": "transfer_error",
              "data": { "pc_name": "Test PC", "public_key": "test-key", "status": 1 } },
            { "act_type": "transfer_msg", "act": "transfer_error",
              "data": { "pc_name": "Test PC", "public_key": "test-key", "status": "2", "error_code": 0 } },
            { "act_type": "syncmsgmb", "act": "transfer_error",
              "data": { "pc_name": "Test PC", "public_key": "test-key", "error_code": "400" } },
            { "act_type": "syncmsgmb", "act": "transfer_error",
              "data": { "pc_name": "Test PC", "error_code": 400 } },
            { "act_type": "syncmsgmb", "act": "transfer_error",
              "data": { "pc_name": "Test PC", "public_key": "test-key", "error_code": 0 } }
        ]
    });

    let event = |status| MobileSyncControlEvent::SyncV1Status {
        pc_name: "Test PC".to_owned(),
        public_key: "test-key".to_owned(),
        status,
    };
    assert_eq!(
        extract_mobile_sync_controls(&payload),
        [
            event(MobileSyncV1Status::Active),
            event(MobileSyncV1Status::Idle),
            event(MobileSyncV1Status::Failed(400)),
        ]
    );
}

#[test]
fn extract_queue_cursor_reads_highest_control_action_id_when_last_action_id_absent() {
    let payload = json!({
        "data": {
            "controls": [
                { "actionId": "1000000000101", "content": { "act": "transfer_status" } },
                { "actionId": "1000000000250", "content": { "act": "upload_batch" } },
                { "actionId": "1000000000199", "content": { "act": "upload_batch" } }
            ]
        }
    });
    let cursor = extract_queue_cursor(CMD_CTRL_PULL_CTRL, 1, &payload);
    assert_eq!(cursor, Some(json!("1000000000250")));
}

#[test]
fn extract_queue_cursor_prefers_explicit_last_action_id_over_controls() {
    let payload = json!({
        "data": {
            "lastActionId": "1000000000999",
            "controls": [
                { "actionId": "1000000000250" }
            ]
        }
    });
    let cursor = extract_queue_cursor(CMD_CTRL_PULL_CTRL, 1, &payload);
    assert_eq!(cursor, Some(json!("1000000000999")));
}

#[test]
fn pull_frame_with_cursor_sets_first_false_when_resuming_after_reconnect() {
    let initial = pull_frame_with_cursor(CMD_CTRL_PULL_CTRL, 1, "req_0", None);
    let initial_body: serde_json::Value = serde_json::from_slice(&initial[4..]).unwrap();
    assert_eq!(initial_body["first"], json!(true));
    assert_eq!(initial_body["lastId"], json!(1));

    let cursor = json!("1000000000250");
    let resumed = pull_frame_with_cursor(CMD_CTRL_PULL_CTRL, 1, "req_1", Some(&cursor));
    let resumed_body: serde_json::Value = serde_json::from_slice(&resumed[4..]).unwrap();
    assert_eq!(resumed_body["first"], json!(false));
    assert_eq!(resumed_body["lastId"], json!("1000000000250"));
}

#[test]
fn mark_stale_sync_v2_disposed_fires_once_per_outdated_session() {
    let sid = "synthetic_stale_session_0001";
    assert!(mark_stale_sync_v2_disposed(sid));
    assert!(!mark_stale_sync_v2_disposed(sid));
    assert!(!mark_stale_sync_v2_disposed(sid));
}

#[test]
fn pending_sync_v2_batches_queue_dedup_and_drain_in_order() {
    let sid = "synthetic_pending_order_0001";
    clear_pending_sync_v2_batches(Some(sid));
    assert_eq!(
        enqueue_pending_sync_v2_batch(sid, "https://example.invalid/batch/1", false),
        1
    );
    assert_eq!(
        enqueue_pending_sync_v2_batch(sid, "https://example.invalid/batch/2", false),
        2
    );
    assert_eq!(
        enqueue_pending_sync_v2_batch(sid, "https://example.invalid/batch/2", true),
        2
    );
    assert_eq!(pending_sync_v2_batch_count(sid), 2);
    assert!(pending_sync_v2_last_elapsed_secs().is_some());

    let drained = drain_pending_sync_v2_batches(sid);
    assert_eq!(
        drained,
        vec![
            ("https://example.invalid/batch/1".to_string(), false),
            ("https://example.invalid/batch/2".to_string(), true),
        ]
    );
    assert_eq!(pending_sync_v2_batch_count(sid), 0);
    assert!(pending_sync_v2_last_elapsed_secs().is_none());
}

#[test]
fn remove_sync_v2_session_clears_pending_batches_only_for_that_session() {
    let sid_a = "synthetic_pending_clear_a";
    let sid_b = "synthetic_pending_clear_b";
    clear_pending_sync_v2_batches(Some(sid_a));
    clear_pending_sync_v2_batches(Some(sid_b));

    assert_eq!(
        enqueue_pending_sync_v2_batch(sid_a, "https://example.invalid/a/1", false),
        1
    );
    assert_eq!(
        enqueue_pending_sync_v2_batch(sid_b, "https://example.invalid/b/1", false),
        1
    );

    remove_sync_v2_session(sid_a);
    assert_eq!(pending_sync_v2_batch_count(sid_a), 0);
    assert_eq!(pending_sync_v2_batch_count(sid_b), 1);

    let drained_b = drain_pending_sync_v2_batches(sid_b);
    assert_eq!(
        drained_b,
        vec![("https://example.invalid/b/1".to_string(), false)]
    );
    assert_eq!(pending_sync_v2_batch_count(sid_b), 0);
}

#[test]
fn mobile_temp_key_expires_after_ten_minute_ttl() {
    use zalo_rust::history_sync::{
        latest_mobile_temp_key_at, set_latest_mobile_temp_key_at, MOBILE_TEMP_KEY_TTL_SECS,
    };

    assert_eq!(MOBILE_TEMP_KEY_TTL_SECS, 600);
    set_latest_mobile_temp_key_at("fresh_tk_123", 10_000);
    assert_eq!(latest_mobile_temp_key_at(10_000), "fresh_tk_123");
    assert_eq!(latest_mobile_temp_key_at(10_600), "fresh_tk_123");
    assert_eq!(latest_mobile_temp_key_at(10_601), "");

    set_latest_mobile_temp_key_at("", 10_000);
    assert_eq!(latest_mobile_temp_key_at(10_000), "");
}

#[test]
fn session_failover_retries_http_5xx_and_404_but_never_session_errors() {
    use zalo_rust::session::{Session, SessionError};

    for status in [404, 500, 502, 503, 504] {
        let err = anyhow::anyhow!("HTTP {status} from https://tt-files-wpa.chat.zalo.me/api/test");
        assert!(
            Session::should_failover_candidate(&err),
            "HTTP {status} should trigger candidate failover"
        );
    }
    let session_err: anyhow::Error = SessionError::new(600, "zpw_sek invalid").into();
    assert!(!Session::should_failover_candidate(&session_err));
}

#[test]
fn ws_cursors_update_from_live_push_detect_overflow_and_roundtrip_on_disk() {
    use std::collections::HashMap;
    use zalo_rust::socket::{
        extract_overflow_queues, load_ws_cursors_from_path, pull_frame_with_entry,
        save_ws_cursors_to_path, update_cursors_from_payload, WsQueueCursor, CMD_PULL_MSG_1_1,
        CMD_PULL_MSG_GROUP, CMD_PUSH_MSG_1_1, CMD_PUSH_MSG_GROUP,
    };

    let mut cursors: HashMap<(u16, u8), WsQueueCursor> = HashMap::new();

    let push_1_1 = json!({
        "data": {
            "queueStatus": {
                "510_0": {
                    "lastId": "2000000000100",
                    "ids": ["2000000000098", "2000000000100", "2000000000099"],
                    "evict": 0
                }
            }
        }
    });
    let (changed, overflow) = update_cursors_from_payload(CMD_PUSH_MSG_1_1, 0, &push_1_1, &mut cursors);
    assert!(changed, "initial queueStatus insert must mark cursors dirty");
    assert!(overflow.is_empty());
    assert!(
        !cursors.contains_key(&(CMD_PUSH_MSG_1_1, 0)),
        "live push 501 must update pull queue 510_0, not 501_0"
    );
    let c510 = cursors.get(&(CMD_PULL_MSG_1_1, 0)).expect("510_0 cursor present");
    assert_eq!(c510.last_id, "2000000000100");
    assert_eq!(
        c510.pre_ids,
        vec!["2000000000098", "2000000000099", "2000000000100"]
    );

    let older_1_1 = json!({
        "data": {
            "queueStatus": {
                "510_0": { "lastId": "2000000000050", "evict": 1 }
            }
        }
    });
    let (changed_old, overflow_old) =
        update_cursors_from_payload(CMD_PULL_MSG_1_1, 0, &older_1_1, &mut cursors);
    assert!(!changed_old, "older lastId must not regress newer cursor");
    assert_eq!(overflow_old, vec!["510_0".to_string()]);
    assert_eq!(extract_overflow_queues(&older_1_1), vec!["510_0".to_string()]);
    assert_eq!(cursors[&(CMD_PULL_MSG_1_1, 0)].last_id, "2000000000100");

    let push_grp = json!({
        "data": {
            "lastActionId": "3000000000777"
        }
    });
    let (changed_grp, _) = update_cursors_from_payload(CMD_PUSH_MSG_GROUP, 0, &push_grp, &mut cursors);
    assert!(changed_grp);
    assert_eq!(cursors[&(CMD_PULL_MSG_GROUP, 0)].last_id, "3000000000777");

    let reset_msg = json!({
        "data": {
            "resetLastActionId": "2000000000999"
        }
    });
    let (changed_rst, _) = update_cursors_from_payload(CMD_PULL_MSG_1_1, 0, &reset_msg, &mut cursors);
    assert!(changed_rst);
    assert_eq!(cursors[&(CMD_PULL_MSG_1_1, 0)].last_id, "2000000000999");
    assert!(cursors[&(CMD_PULL_MSG_1_1, 0)].pre_ids.is_empty());

    let frame_initial = pull_frame_with_entry(CMD_PULL_MSG_1_1, 0, "req_0", None);
    let body_initial: serde_json::Value = serde_json::from_slice(&frame_initial[4..]).unwrap();
    assert_eq!(body_initial["first"], json!(true));
    assert_eq!(body_initial["lastId"], json!(1));

    let cur_with_pre = WsQueueCursor {
        last_id: "2000000000999".into(),
        pre_ids: vec!["2000000000998".into(), "2000000000999".into()],
    };
    let frame_resumed = pull_frame_with_entry(CMD_PULL_MSG_1_1, 0, "req_1", Some(&cur_with_pre));
    let body_resumed: serde_json::Value = serde_json::from_slice(&frame_resumed[4..]).unwrap();
    assert_eq!(body_resumed["first"], json!(false));
    assert_eq!(body_resumed["lastId"], json!("2000000000999"));
    assert_eq!(
        body_resumed["preIds"],
        json!(["2000000000998", "2000000000999"])
    );

    let tmp_path = std::env::temp_dir().join(format!(
        "ctdozlite_ws_cursors_test_{}.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&tmp_path);
    save_ws_cursors_to_path(&tmp_path, &cursors).unwrap();
    let loaded = load_ws_cursors_from_path(&tmp_path);
    let _ = std::fs::remove_file(&tmp_path);
    assert_eq!(loaded, cursors);
}

#[test]
fn poll_state_persists_and_reloads_cleanly() {
    use zalo_rust::chat::PollState;

    let mut ps = PollState::default();
    ps.update_from_response(&json!({
        "data": {
            "lastActionId": "5000000000123",
            "lastActionIdOther": "5000000000456",
            "queueStatus": {
                "1": { "lastId": "5000000000123", "ids": ["5000000000121", "5000000000123"] }
            }
        }
    }));

    let tmp_path = std::env::temp_dir().join(format!(
        "ctdozlite_poll_state_test_{}.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&tmp_path);
    ps.save_to_path(&tmp_path).unwrap();
    let reloaded = PollState::load_from_path(&tmp_path);
    let _ = std::fs::remove_file(&tmp_path);

    assert_eq!(reloaded.last_action_id, "5000000000123");
    assert_eq!(reloaded.last_action_id_other, "5000000000456");
    assert_eq!(reloaded.queues["1"].last_id, "5000000000123");
    assert_eq!(
        reloaded.queues["1"].ids,
        vec!["5000000000121", "5000000000123"]
    );
}

#[test]
fn phone_sync_mode_and_auto_sync_temp_key_dedup() {
    use zalo_rust::history_sync::{
        clear_handled_auto_sync_temp_keys, mark_auto_sync_temp_key_handled, PhoneSyncMode,
    };

    assert!(!PhoneSyncMode::BackgroundServerOnly.is_phone_sync());
    assert!(!PhoneSyncMode::BackgroundServerOnly.is_manual());
    assert_eq!(PhoneSyncMode::BackgroundServerOnly.temp_key(), "");

    let auto = PhoneSyncMode::AutoPhoneWithTempKey("tk_login_xyz".into());
    assert!(auto.is_phone_sync());
    assert!(!auto.is_manual());
    assert_eq!(auto.temp_key(), "tk_login_xyz");

    assert!(PhoneSyncMode::ManualPhonePrompt.is_phone_sync());
    assert!(PhoneSyncMode::ManualPhonePrompt.is_manual());
    assert_eq!(PhoneSyncMode::ManualPhonePrompt.temp_key(), "");

    let tk = "synthetic_auto_sync_dedup_key_001";
    assert!(!mark_auto_sync_temp_key_handled(""));
    assert!(mark_auto_sync_temp_key_handled(tk));
    assert!(!mark_auto_sync_temp_key_handled(tk));
    clear_handled_auto_sync_temp_keys();
    assert!(mark_auto_sync_temp_key_handled(tk));
}

#[test]
fn apply_login_config_preserves_uid_and_captures_dkey_separately() {
    let mut sess = zalo_rust::session::Session::new(false, false, false).unwrap();
    zalo_rust::login::apply_login_config(
        &mut sess,
        &json!({
            "uid": "8012345678901234567",
            "dkey": "abcdef0123456789abcdef0123456789",
            "zpw_enk": "AAAAAAAAAAAAAAAAAAAAAA==",
            "zpw_sek": "sek_token_test"
        }),
    );
    let li = sess.login.as_ref().expect("login populated");
    assert_eq!(li.uin, "8012345678901234567");
    assert_eq!(li.dkey, "abcdef0123456789abcdef0123456789");
}

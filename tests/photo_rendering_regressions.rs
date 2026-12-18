use rusqlite::{params, Connection};
use serde_json::json;
use std::io::{Read, Write};
use std::net::TcpListener;
use zalo_rust::chat::{
    forward_content_for_message, get_cloud_messages, get_cloud_messages_jump,
    is_authoritative_photo_url, is_cloud_stop_retry, is_photo_prefix_text,
    is_unhydrated_media_stub, is_zalo_photo_cdn_url, load_threads_cache_for, merge_group_history,
    merge_previews, save_threads_cache_for, strip_photo_prefix_tag, ChatMessage, Thread,
};
use zalo_rust::crypto::encode_aes;
use zalo_rust::history_sync::{
    decode_sync_v2_proto_message, parse_sync_v1_bin_net, ParsedProtoAttach, ParsedProtoMsg,
};
use zalo_rust::message_model::MessageKind;
use zalo_rust::session::{LoginInfo, Session};
use zalo_rust::store::{MessageStore, StoredMessage, StoredThread};

#[test]
fn english_photo_prefixes_strip_and_detect_unhydrated_stubs_cleanly() {
    let caption = "Mình coi lại thì thấy có một số bạn có group seminar và group project khác nhau.";
    assert!(is_photo_prefix_text("[Photo]"));
    assert!(is_photo_prefix_text(&format!("[Photo] @All {caption}")));
    assert!(is_photo_prefix_text("[Hình ảnh]"));
    assert!(is_photo_prefix_text(&format!("[Hình ảnh] {caption}")));
    assert!(is_photo_prefix_text("[Đã thu hồi] [Photo] caption"));
    assert!(!is_photo_prefix_text("[Photogenic] caption"));
    assert!(!is_photo_prefix_text("Hello [Photo] world"));

    assert_eq!(strip_photo_prefix_tag("[Photo]"), "");
    assert_eq!(strip_photo_prefix_tag("[Hình ảnh]"), "");
    assert_eq!(
        strip_photo_prefix_tag(&format!("[Photo] @All {caption}")),
        format!("@All {caption}")
    );
    assert_eq!(
        strip_photo_prefix_tag("[Đã thu hồi] [Photo] @All note"),
        "@All note"
    );

    let stub = ChatMessage {
        id: "stub-1".into(),
        text: format!("[Photo] @All {caption}"),
        kind: MessageKind::Text,
        ..Default::default()
    };
    assert!(is_unhydrated_media_stub(&stub));

    let hydrated = ChatMessage {
        id: "photo-1".into(),
        text: format!("[Photo] @All {caption}"),
        kind: MessageKind::Photo,
        link_url: Some("https://f48-zpc.zdn.vn/photo/sample.jpg".into()),
        link_src: Some("Hình ảnh Zalo".into()),
        ..Default::default()
    };
    assert!(!is_unhydrated_media_stub(&hydrated));
    assert_eq!(
        forward_content_for_message(&hydrated),
        format!("@All {caption}\nhttps://f48-zpc.zdn.vn/photo/sample.jpg")
    );
}

#[test]
fn merge_group_history_extracts_meta_attachs_list_with_photo_prefix_and_archive_types() {
    let mut group = Thread {
        id: "grp-100".into(),
        name: "CS Seminar".into(),
        is_group: true,
        messages: vec![ChatMessage {
            id: "66001".into(),
            sender: "Lecturer".into(),
            text: "[Photo] @All Mình coi lại thì thấy có một số bạn...".into(),
            ts: 1700000001000,
            kind: MessageKind::Text,
            ..Default::default()
        }],
        ..Default::default()
    };

    let cloud_resp = json!({
        "error_code": 0,
        "data": {
            "msgs": [
                {
                    "msgId": "66001",
                    "cliMsgId": "1700000001000",
                    "uidFrom": "55001",
                    "dName": "Lecturer",
                    "idTo": "grp-100",
                    "ts": 1700000001000_i64,
                    "msgType": 31,
                    "content": "[Photo] @All Mình coi lại thì thấy có một số bạn...",
                    "meta": {
                        "attachsList": [
                            {
                                "href": "https://f48-zpc.zdn.vn/jpg/normal.jpg",
                                "thumb": "https://f48-zpc.zdn.vn/jpg/thumb.jpg",
                                "description": "@All Mình coi lại thì thấy có một số bạn...",
                                "params": "{\"hd\":\"https://f48-zpc.zdn.vn/jpg/hd.jpg\",\"width\":1200,\"height\":900}"
                            }
                        ]
                    }
                }
            ]
        }
    });

    merge_group_history(&mut group, &cloud_resp);
    assert_eq!(group.messages.len(), 1);
    let m = &group.messages[0];
    assert_eq!(m.kind, MessageKind::Photo);
    assert_eq!(m.link_src.as_deref(), Some("Hình ảnh Zalo"));
    assert_eq!(
        m.link_url.as_deref(),
        Some("https://f48-zpc.zdn.vn/jpg/normal.jpg")
    );
    assert_eq!(
        m.link_thumb.as_deref(),
        Some("https://f48-zpc.zdn.vn/jpg/thumb.jpg")
    );
    assert_eq!(
        m.photo_original_url.as_deref(),
        Some("https://f48-zpc.zdn.vn/jpg/hd.jpg")
    );
    assert_eq!(m.media_size, Some([1200, 900]));
    assert!(!is_unhydrated_media_stub(m));
}

#[test]
fn merge_previews_classifies_chat_photo_with_renewmedia_and_english_caption() {
    let mut threads = vec![Thread {
        id: "grp-200".into(),
        name: "CS Project".into(),
        is_group: true,
        ..Default::default()
    }];
    let resp = json!({
        "data": {
            "groupMsgs": [
                {
                    "grid": "grp-200",
                    "uidFrom": "55002",
                    "msgId": "66002",
                    "cliMsgId": "1700000002000",
                    "ts": 1700000002000_i64,
                    "msgType": "chat.photo",
                    "content": {
                        "href": "https://f48-zpc.zdn.vn/renewMedia?p=img_1",
                        "thumb": "https://f48-zpc.zdn.vn/thumb_1",
                        "description": "[Photo] @All Xem lịch nộp bài",
                        "params": "{\"fileSize\":102400}"
                    }
                }
            ]
        }
    });
    merge_previews(&mut threads, &resp);
    assert_eq!(threads[0].messages.len(), 1);
    let m = &threads[0].messages[0];
    assert_eq!(m.kind, MessageKind::Photo);
    assert_eq!(m.link_src.as_deref(), Some("Hình ảnh Zalo"));
    assert_eq!(
        m.link_url.as_deref(),
        Some("https://f48-zpc.zdn.vn/renewMedia?p=img_1")
    );
    assert_eq!(
        m.link_thumb.as_deref(),
        Some("https://f48-zpc.zdn.vn/thumb_1")
    );
}

#[test]
fn cdn_and_authoritative_photo_url_validation() {
    assert!(is_zalo_photo_cdn_url(
        "https://f48-zpc.zdn.vn/2026/05/abc_signed"
    ));
    assert!(is_zalo_photo_cdn_url(
        "https://b-f16-zpc.zdn.vn/media/abc"
    ));
    assert!(is_zalo_photo_cdn_url("https://s120-ava-talk.zadn.vn/a"));
    assert!(is_zalo_photo_cdn_url("https://dlfl.vn/photo/xyz"));
    assert!(!is_zalo_photo_cdn_url(
        "https://f48-zpc.zdn.vn/renewMedia?p=1"
    ));
    assert!(!is_zalo_photo_cdn_url(
        "https://f48-zpc.zdn.vn/docs/report.pdf"
    ));

    assert!(is_authoritative_photo_url(
        "https://f48-zpc.zdn.vn/renewMedia?p=1"
    ));
    assert!(is_authoritative_photo_url(
        "https://cdn.example.com/signed-image-token"
    ));
    assert!(!is_authoritative_photo_url(
        "https://cdn.example.com/docs/report.pdf"
    ));
    assert!(!is_authoritative_photo_url(
        "http://127.0.0.1/private.jpg"
    ));
}

#[test]
fn sync_v2_proto_decodes_multi_attach_photo_with_english_prefix_and_params_urls() {
    let msg = ParsedProtoMsg {
        sender_id: "55003".into(),
        client_id: 1700000003000,
        msg_status: 1,
        msg_type: 1,
        timestamp: 1700000003000,
        global_id: "66003".into(),
        content: "[Photo] @All Mình coi lại".into(),
        attaches: vec![
            ParsedProtoAttach {
                action: Some("rtf".into()),
                params: Some(r#"{"styles":[{"start":0,"len":4,"st":"b"}]}"#.into()),
                ..Default::default()
            },
            ParsedProtoAttach {
                href: Some("https://f48-zpc.zdn.vn/jpg/orig.jpg".into()),
                thumb: Some("https://f48-zpc.zdn.vn/jpg/thumb.jpg".into()),
                params: Some(r#"{"hd":"https://f48-zpc.zdn.vn/jpg/hd.jpg"}"#.into()),
                ..Default::default()
            },
        ],
        quote: None,
    };
    let stored = decode_sync_v2_proto_message(msg, "grp-300", "99999", "Tôi", "Lecturer");
    assert_eq!(stored.msg_type, "chat.photo");
    let raw: serde_json::Value = serde_json::from_str(&stored.raw_json).expect("raw json");
    assert_eq!(raw["link_src"], "Hình ảnh Zalo");
    assert_eq!(raw["link_url"], "https://f48-zpc.zdn.vn/jpg/hd.jpg");
    assert_eq!(raw["link_thumb"], "https://f48-zpc.zdn.vn/jpg/thumb.jpg");
    assert_eq!(
        raw["photo_original_url"],
        "https://f48-zpc.zdn.vn/jpg/orig.jpg"
    );
}

#[test]
fn sqlite_migration_v3_heals_legacy_english_photo_rows_and_cache_wire_ref() {
    let temp_dir = std::env::temp_dir().join(format!(
        "ctdozlite_photo_v3_migration_{}",
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(&temp_dir);
    let db_path = temp_dir.join("test_v2.db");
    let _ = std::fs::remove_file(&db_path);

    {
        let mut store = MessageStore::open(&db_path.to_string_lossy()).expect("init schema");
        store
            .upsert_thread(&StoredThread {
                thread_id: "grp-heal".into(),
                name: "Seminar".into(),
                is_group: true,
                last_ts: 1700000005000,
                ..Default::default()
            })
            .expect("upsert thread");
    }
    {
        let conn = Connection::open(&db_path).expect("reopen raw sqlite");
        conn.execute(
            "INSERT INTO messages (msg_id, thread_id, sender_id, sender_name, text, msg_type, ts, is_outgoing, raw_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                "heal-photo-1",
                "grp-heal",
                "u1",
                "Lecturer",
                "[Photo] @All Mình coi lại",
                "chat.text",
                1700000005000_i64,
                0_i64,
                ""
            ],
        )
        .expect("insert legacy v2 row");
        conn.execute_batch("PRAGMA user_version = 2;")
            .expect("set schema user_version = 2");
    }

    let reopened = MessageStore::open(&db_path.to_string_lossy()).expect("migrate v2 -> v3");
    let mut threads = vec![Thread {
        id: "grp-heal".into(),
        name: "Seminar".into(),
        is_group: true,
        ..Default::default()
    }];
    reopened
        .hydrate_threads(&mut threads, 20)
        .expect("hydrate migrated thread");
    assert_eq!(threads[0].messages.len(), 1);
    assert_eq!(threads[0].messages[0].kind, MessageKind::Photo);
    assert_eq!(
        threads[0].messages[0].link_src.as_deref(),
        Some("Hình ảnh Zalo")
    );
    drop(reopened);
    let conn_after = Connection::open(&db_path).expect("verify user_version");
    let ver: i64 = conn_after
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .expect("read user_version");
    assert!(ver >= 3, "expected user_version >= 3, got {ver}");
    drop(conn_after);
    let _ = std::fs::remove_dir_all(&temp_dir);

    let fake_uin = format!("9999888{}", std::process::id() % 10000);
    let mut cached_msg = ChatMessage {
        id: "wire-recover-1".into(),
        sender: "Lecturer".into(),
        text: "[Photo] @All Mình coi lại".into(),
        ts: 1700000006000,
        kind: MessageKind::Text,
        ..Default::default()
    };
    cached_msg.wire_ref.fields.insert("msgId".into(), json!("wire-recover-1"));
    cached_msg.wire_ref.fields.insert("msgType".into(), json!(31));
    cached_msg.wire_ref.fields.insert(
        "content".into(),
        json!("[Photo] @All Mình coi lại"),
    );
    cached_msg.wire_ref.fields.insert(
        "meta".into(),
        json!({
            "attachsList": [
                {
                    "href": "https://f48-zpc.zdn.vn/jpg/recovered.jpg",
                    "thumb": "https://f48-zpc.zdn.vn/jpg/recovered_t.jpg"
                }
            ]
        }),
    );
    let cache_thread = Thread {
        id: "grp-cache-recover".into(),
        name: "Seminar".into(),
        is_group: true,
        messages: vec![cached_msg],
        ..Default::default()
    };
    let had_accounts_dir = std::path::Path::new("accounts").exists();
    save_threads_cache_for(&fake_uin, &[cache_thread]);
    let loaded_cache = load_threads_cache_for(&fake_uin);
    let _ = std::fs::remove_file(format!("accounts/{fake_uin}_threads.json"));
    if !had_accounts_dir {
        let _ = std::fs::remove_dir("accounts");
    }
    let recovered = &loaded_cache[0].messages[0];
    assert_eq!(recovered.kind, MessageKind::Photo);
    assert_eq!(recovered.link_src.as_deref(), Some("Hình ảnh Zalo"));
    assert_eq!(
        recovered.link_url.as_deref(),
        Some("https://f48-zpc.zdn.vn/jpg/recovered.jpg")
    );
    assert_eq!(
        recovered.link_thumb.as_deref(),
        Some("https://f48-zpc.zdn.vn/jpg/recovered_t.jpg")
    );
}

fn push_tlv(buf: &mut Vec<u8>, key: u32, val: &[u8]) {
    buf.extend_from_slice(&key.to_be_bytes());
    buf.extend_from_slice(&(val.len() as u32).to_be_bytes());
    buf.extend_from_slice(val);
}

#[test]
fn sync_v1_bin_net_tlv_decodes_photo_and_file_urls_and_upsert_preserves_hydrated_urls() {
    let mut inner_attach = Vec::new();
    push_tlv(&mut inner_attach, 0x2d, b"ando");
    push_tlv(
        &mut inner_attach,
        0x2e,
        br#"{"hd":"https://f48-zpc.zdn.vn/jpg/seminar_hd.jpg","width":1280,"height":720}"#,
    );
    push_tlv(&mut inner_attach, 0x2f, "@All Mình coi lại".as_bytes());
    push_tlv(
        &mut inner_attach,
        0x30,
        b"https://f48-zpc.zdn.vn/jpg/seminar.jpg",
    );
    push_tlv(
        &mut inner_attach,
        0x31,
        b"https://f48-zpc.zdn.vn/jpg/seminar_t.jpg",
    );

    let mut outer = Vec::new();
    push_tlv(&mut outer, 0x06, &inner_attach);

    let (attaches, quote) = parse_sync_v1_bin_net(&outer).expect("decode Sync V1 BinNet");
    assert!(quote.is_none());
    assert_eq!(attaches.len(), 1);
    assert_eq!(attaches[0].action.as_deref(), Some("ando"));
    assert_eq!(attaches[0].title.as_deref(), Some("@All Mình coi lại"));
    assert_eq!(
        attaches[0].href.as_deref(),
        Some("https://f48-zpc.zdn.vn/jpg/seminar.jpg")
    );
    assert_eq!(
        attaches[0].thumb.as_deref(),
        Some("https://f48-zpc.zdn.vn/jpg/seminar_t.jpg")
    );
    assert_eq!(
        attaches[0].params.as_deref(),
        Some(r#"{"hd":"https://f48-zpc.zdn.vn/jpg/seminar_hd.jpg","width":1280,"height":720}"#)
    );

    let mut store = MessageStore::open(":memory:").expect("open memory store");
    let stub = StoredMessage {
        msg_id: "8547538634504".into(),
        thread_id: "1723407937667707689".into(),
        sender_id: "u_lecturer".into(),
        sender_name: "Lecturer".into(),
        text: "[Photo] @All Mình coi lại".into(),
        msg_type: "chat.photo".into(),
        ts: 1796085016542,
        is_outgoing: false,
        raw_json: r#"{"link_src":"Hình ảnh Zalo"}"#.into(),
    };
    assert!(store.upsert_message(&stub).expect("insert stub"));

    let hydrated = StoredMessage {
        raw_json: r#"{"link_src":"Hình ảnh Zalo","link_url":"https://f48-zpc.zdn.vn/jpg/seminar.jpg","link_thumb":"https://f48-zpc.zdn.vn/jpg/seminar_t.jpg","photo_original_url":"https://f48-zpc.zdn.vn/jpg/seminar_hd.jpg"}"#.into(),
        ..stub.clone()
    };
    assert!(!store.upsert_message(&hydrated).expect("upgrade stub"));

    assert!(!store.upsert_message(&stub).expect("replay stub"));

    let mut thread = Thread {
        id: "1723407937667707689".into(),
        is_group: true,
        ..Default::default()
    };
    store
        .hydrate_single_thread(&mut thread, 20)
        .expect("hydrate single thread");
    assert_eq!(thread.messages.len(), 1);
    assert_eq!(
        thread.messages[0].link_url.as_deref(),
        Some("https://f48-zpc.zdn.vn/jpg/seminar.jpg")
    );
    assert_eq!(
        thread.messages[0].link_thumb.as_deref(),
        Some("https://f48-zpc.zdn.vn/jpg/seminar_t.jpg")
    );
    assert_eq!(
        thread.messages[0].photo_original_url.as_deref(),
        Some("https://f48-zpc.zdn.vn/jpg/seminar_hd.jpg")
    );
}

#[tokio::test]
async fn get_cloud_messages_propagates_second_layer_error_and_rgetv2_jumps_to_target_msg() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind local cloud mock");
    let addr = listener.local_addr().expect("local mock addr");
    let host = format!("http://{addr}");
    let key = b"1111222233334444".to_vec();
    let key_for_srv = key.clone();

    let server_handle = std::thread::spawn(move || {
        let mut paths = Vec::new();
        for i in 0..2 {
            let (mut stream, _) = listener.accept().expect("accept request");
            let mut buf = [0u8; 8192];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let req_path = req
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or_default()
                .to_string();
            paths.push(req_path);

            let inner_json = if i == 0 {
                json!({
                    "error_code": -69,
                    "error_message": "Stop retry"
                })
                .to_string()
            } else {
                json!({
                    "error_code": 0,
                    "data": {
                        "hasMore": 0,
                        "isOld": 1,
                        "lastMsgId": "0",
                        "groupMsgs": [
                            {
                                "msgId": "8547538634504",
                                "cliMsgId": "1796085016000",
                                "msgType": "chat.photo",
                                "uidFrom": "u_lecturer",
                                "idTo": "1723407937667707689",
                                "dName": "Lecturer",
                                "ts": "1796085016542",
                                "content": {
                                    "title": "",
                                    "description": "@All Mình coi lại",
                                    "href": "https://f48-zpc.zdn.vn/jpg/seminar_live.jpg",
                                    "thumb": "https://f48-zpc.zdn.vn/jpg/seminar_live_t.jpg"
                                }
                            },
                            {
                                "msgId": "8547599717338",
                                "cliMsgId": "1796086621000",
                                "msgType": "share.file",
                                "uidFrom": "u_lecturer",
                                "idTo": "1723407937667707689",
                                "dName": "Lecturer",
                                "ts": "1796086621370",
                                "content": {
                                    "title": "CSE_Research_Group.pdf",
                                    "href": "https://f48-zpc.zdn.vn/file/CSE_Research_Group.pdf",
                                    "params": "{\"fileSize\":45012,\"fileExt\":\"pdf\"}"
                                }
                            }
                        ]
                    }
                })
                .to_string()
            };
            let enc = encode_aes(&key_for_srv, &inner_json).expect("encrypt mock envelope");
            let outer = json!({
                "error_code": 0,
                "data": enc
            })
            .to_string();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
                outer.len(),
                outer
            )
            .expect("write response");
        }
        paths
    });

    let mut session = Session::new(false, false, false).expect("create session");
    session.login = Some(LoginInfo {
        uin: "test_uin_cloud".into(),
        display_name: "Student".into(),
        avatar: "".into(),
        zpw_enk: "".into(),
        zpw_sek: "sek_test_token".into(),
        dkey: "".into(),
        send2me_id: "".into(),
        phone: "".into(),
    });
    session.imei = "test-imei-001".into();
    session.secret_key = Some(key);
    session.domains.cloud_msg = host;

    let stop_err = get_cloud_messages(&session, "1723407937667707689", "8547538634505", true, 50)
        .await
        .expect_err("second-layer -69 must surface as Err");
    assert!(
        is_cloud_stop_retry(&stop_err),
        "expected is_cloud_stop_retry(true), got {stop_err}"
    );

    let jump_resp = get_cloud_messages_jump(
        &session,
        "1723407937667707689",
        "8547538634504",
        true,
        50,
    )
    .await
    .expect("rgetv2 jump response");

    let paths = server_handle.join().expect("mock server thread");
    assert!(paths[0].starts_with("/api/cm/getoldv2?"));
    assert!(paths[1].starts_with("/api/cm/rgetv2?"));

    let mut thread = Thread {
        id: "1723407937667707689".into(),
        name: "CO2001_261".into(),
        is_group: true,
        messages: vec![
            ChatMessage {
                id: "8547538634504".into(),
                sender: "Lecturer".into(),
                text: "[Photo] @All Mình coi lại".into(),
                ts: 1796085016542,
                kind: MessageKind::Photo,
                link_src: Some("Hình ảnh Zalo".into()),
                ..Default::default()
            },
            ChatMessage {
                id: "8547599717338".into(),
                sender: "Lecturer".into(),
                text: "[File] CSE_Research_Group.pdf".into(),
                ts: 1796086621370,
                kind: MessageKind::File,
                link_src: Some("Tập tin Zalo".into()),
                link_title: Some("CSE_Research_Group.pdf".into()),
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    merge_group_history(&mut thread, &jump_resp);
    let photo_msg = thread
        .messages
        .iter()
        .find(|m| m.id == "8547538634504")
        .expect("photo msg");
    assert_eq!(
        photo_msg.link_url.as_deref(),
        Some("https://f48-zpc.zdn.vn/jpg/seminar_live.jpg")
    );
    assert_eq!(
        photo_msg.link_thumb.as_deref(),
        Some("https://f48-zpc.zdn.vn/jpg/seminar_live_t.jpg")
    );

    let file_msg = thread
        .messages
        .iter()
        .find(|m| m.id == "8547599717338")
        .expect("file msg");
    assert_eq!(
        file_msg.link_url.as_deref(),
        Some("https://f48-zpc.zdn.vn/file/CSE_Research_Group.pdf")
    );
}

#[test]
fn small_and_wide_screenshot_crisp_viewer_and_decode_invariants() {
    use eframe::egui::{Pos2, Vec2};
    use zalo_rust::gui::layout::compute_viewer_image_rect;
    use zalo_rust::gui::{
        downscale_decoded_for_key, photo_open_target, target_decode_max_dim,
        upscale_small_image_crisp,
    };

    // 1. 1655x332 table screenshot on 1920x1033 @ 150% DPI (1232x574 logical stage) must
    // map 1:1 to physical pixels at 100% without fractional upscale or half-pixel misalignment.
    let (rect_wide, fit_wide, _, _) = compute_viewer_image_rect(
        Pos2::new(640.0, 383.0),
        Vec2::ZERO,
        [1655, 332],
        1232.0,
        574.0,
        1.0,
        1.5,
    );
    assert!((fit_wide - 1.0).abs() < 1e-4, "expected 1:1 fit_scale, got {fit_wide}");
    assert!(
        (rect_wide.width() * 1.5 - 1655.0).abs() < 1e-3
            && (rect_wide.height() * 1.5 - 332.0).abs() < 1e-3,
        "expected exact 1655x332 physical size, got {}x{}",
        rect_wide.width() * 1.5,
        rect_wide.height() * 1.5
    );
    assert!(
        ((rect_wide.min.x * 1.5) - (rect_wide.min.x * 1.5).round()).abs() < 1e-3,
        "expected integer physical x alignment, got {}",
        rect_wide.min.x * 1.5
    );

    // 2. Small image (400x200) must never blindly upscale to 1.5x at fit zoom.
    let (rect_small, fit_small, _, _) = compute_viewer_image_rect(
        Pos2::new(640.0, 383.0),
        Vec2::ZERO,
        [400, 200],
        1232.0,
        574.0,
        1.0,
        1.5,
    );
    assert!((fit_small - 1.0).abs() < 1e-4);
    assert!((rect_small.width() * 1.5 - 400.0).abs() < 1e-3);

    // 3. Oversized image (4000x3000) fits cleanly inside stage while preserving aspect ratio.
    let (rect_big, fit_big, _, _) = compute_viewer_image_rect(
        Pos2::new(640.0, 383.0),
        Vec2::ZERO,
        [4000, 3000],
        1232.0,
        574.0,
        1.0,
        1.5,
    );
    assert!(fit_big < 1.0);
    assert!(rect_big.width() <= 1232.5 && rect_big.height() <= 574.5);
    let aspect_diff = ((rect_big.width() / rect_big.height()) / (4000.0 / 3000.0) - 1.0).abs();
    assert!(aspect_diff < 0.02);

    // 4. Pixel-budgeted decode preserves wide 1655x332 preview without crushing to 720x144.
    assert!(target_decode_max_dim("hd_abc") >= 4096);
    assert!(target_decode_max_dim("thumb_abc") >= 1920);
    let wide_src = image::DynamicImage::ImageRgb8(image::RgbImage::new(1655, 332));
    let wide_thumb = downscale_decoded_for_key(wide_src, "thumb_wide");
    assert_eq!((wide_thumb.width(), wide_thumb.height()), (1655, 332));

    let large_src = image::DynamicImage::ImageRgb8(image::RgbImage::new(4000, 3000));
    let scaled_thumb = downscale_decoded_for_key(large_src.clone(), "thumb_big");
    assert!(scaled_thumb.width() <= 1920 && scaled_thumb.height() <= 1920);
    let full_hd = downscale_decoded_for_key(large_src, "hd_big");
    assert_eq!((full_hd.width(), full_hd.height()), (4000, 3000));

    // 5. Crisp upscale enlarges small images smoothly while keeping transparent alpha clean.
    let mut small_rgba = image::RgbaImage::from_pixel(120, 60, image::Rgba([250, 250, 250, 255]));
    for y in 20..40 {
        for x in 40..80 {
            small_rgba.put_pixel(x, y, image::Rgba([20, 40, 200, 255]));
        }
    }
    for x in 0..10 {
        small_rgba.put_pixel(x, 0, image::Rgba([0, 0, 0, 0]));
    }
    let upscaled = upscale_small_image_crisp(&image::DynamicImage::ImageRgba8(small_rgba), 3);
    assert_eq!((upscaled.width(), upscaled.height()), (360, 180));
    let up_rgba = upscaled.to_rgba8();
    assert_eq!(up_rgba.get_pixel(0, 0)[3], 0);
    assert!(up_rgba.get_pixel(180, 90)[2] > 180);

    // 6. photo_open_target prefers photo_original_url before link_url and link_thumb.
    let msg = ChatMessage {
        link_thumb: Some("https://f48-zpc.zdn.vn/jpg/thumb.jpg".into()),
        link_url: Some("https://f48-zpc.zdn.vn/jpg/normal.jpg".into()),
        photo_original_url: Some("https://f48-zpc.zdn.vn/jpg/ori.jpg".into()),
        ..Default::default()
    };
    assert_eq!(
        photo_open_target(&msg, "https://f48-zpc.zdn.vn/jpg/thumb.jpg"),
        "https://f48-zpc.zdn.vn/jpg/ori.jpg"
    );
}

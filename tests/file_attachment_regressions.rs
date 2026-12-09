use serde_json::json;
use zalo_rust::chat::{
    extract_file_done_controls, is_file_prefix_text, merge_previews, resolve_attachment_file_name,
    strip_file_prefix_tag, ChatMessage, Thread,
};
use zalo_rust::history_sync::{decode_sync_v2_proto_message, ParsedProtoAttach, ParsedProtoMsg};
use zalo_rust::message_model::MessageKind;
use zalo_rust::store::{persist_threads, MessageStore, StoredMessage, StoredThread};

#[test]
fn english_and_vietnamese_file_prefixes_strip_cleanly() {
    assert!(is_file_prefix_text("[File] CSE_Research_Group.pdf"));
    assert!(is_file_prefix_text("[Tập tin] CSE_Research_Group.pdf"));
    assert!(is_file_prefix_text("[Đã thu hồi] [File] report.docx"));
    assert!(!is_file_prefix_text("Normal message mentions [File] inside"));

    assert_eq!(
        strip_file_prefix_tag("[File] CSE_Research_Group.pdf"),
        "CSE_Research_Group.pdf"
    );
    assert_eq!(
        strip_file_prefix_tag("[Tập tin] CSE_Research_Group.pdf"),
        "CSE_Research_Group.pdf"
    );

    assert_eq!(
        resolve_attachment_file_name(None, "[File] CSE_Research_Group.pdf", ""),
        "CSE_Research_Group.pdf"
    );
    assert_eq!(
        resolve_attachment_file_name(
            Some("CSE_Research_Group.pdf (183.1 KB)"),
            "[Tập tin] CSE_Research_Group.pdf",
            "https://cdn.zalo.me/renewMedia?foo=1",
        ),
        "CSE_Research_Group.pdf"
    );
}

#[test]
fn merge_previews_parses_share_file_params_and_english_file_prefix() {
    let mut threads = vec![Thread {
        id: "thread_file_1".into(),
        name: "Research".into(),
        ..Default::default()
    }];

    let resp = json!({
        "data": {
            "msgs": [
                {
                    "idTo": "thread_file_1",
                    "uidFrom": "999",
                    "msgId": "88001",
                    "cliMsgId": "1700000001000",
                    "ts": 1700000001000_i64,
                    "msgType": "share.file",
                    "content": {
                        "title": "CSE_Research_Group.pdf",
                        "params": "{\"fileUrl\":\"https://f1.zdn.vn/renewMedia?id=88001\",\"fileName\":\"CSE_Research_Group.pdf\",\"fileSize\":204800}"
                    }
                },
                {
                    "idTo": "thread_file_1",
                    "uidFrom": "999",
                    "msgId": "88002",
                    "cliMsgId": "1700000002000",
                    "ts": 1700000002000_i64,
                    "msgType": "chat.text",
                    "content": "[File] CSE_Research_Group.pdf"
                }
            ]
        }
    });

    merge_previews(&mut threads, &resp);
    assert_eq!(threads[0].messages.len(), 2);

    let full = &threads[0].messages[0];
    assert_eq!(full.kind, MessageKind::File);
    assert_eq!(
        full.link_url.as_deref(),
        Some("https://f1.zdn.vn/renewMedia?id=88001")
    );
    assert_eq!(full.link_title.as_deref(), Some("CSE_Research_Group.pdf"));
    assert_eq!(full.link_src.as_deref(), Some("Tập tin Zalo"));
    assert_eq!(full.file_size, Some(204_800));

    let preview_only = &threads[0].messages[1];
    assert_eq!(preview_only.kind, MessageKind::File);
    assert_eq!(
        preview_only.link_title.as_deref(),
        Some("CSE_Research_Group.pdf")
    );
    assert_eq!(preview_only.link_src.as_deref(), Some("Tập tin Zalo"));
}

#[test]
fn sync_v2_proto_decodes_file_with_params_and_bare_english_prefix() {
    let with_params = ParsedProtoMsg {
        sender_id: "12345".into(),
        client_id: 1700000003000,
        msg_status: 1,
        msg_type: 22,
        timestamp: 1700000003000,
        global_id: "99001".into(),
        content: "[File] CSE_Research_Group.pdf".into(),
        attaches: vec![ParsedProtoAttach {
            params: Some(
                r#"{"fileUrl":"https://f2.zdn.vn/renewMedia?id=99001","fileName":"CSE_Research_Group.pdf","fileSize":4096}"#
                    .into(),
            ),
            ..Default::default()
        }],
        quote: None,
    };

    let stored_with_params =
        decode_sync_v2_proto_message(with_params, "12345", "99999", "Tôi", "Peer");
    assert_eq!(stored_with_params.msg_type, "share.file");
    assert_eq!(
        stored_with_params.text,
        "[Tập tin] CSE_Research_Group.pdf"
    );
    let meta: serde_json::Value =
        serde_json::from_str(&stored_with_params.raw_json).expect("raw_json");
    assert_eq!(
        meta.get("link_url").and_then(|v| v.as_str()),
        Some("https://f2.zdn.vn/renewMedia?id=99001")
    );
    assert_eq!(
        meta.get("link_title").and_then(|v| v.as_str()),
        Some("CSE_Research_Group.pdf")
    );
    assert_eq!(meta.get("file_size").and_then(|v| v.as_u64()), Some(4096));

    let without_attaches = ParsedProtoMsg {
        sender_id: "12345".into(),
        client_id: 1700000004000,
        msg_status: 1,
        msg_type: 1,
        timestamp: 1700000004000,
        global_id: "99002".into(),
        content: "[File] CSE_Research_Group.pdf".into(),
        attaches: Vec::new(),
        quote: None,
    };
    let stored_bare =
        decode_sync_v2_proto_message(without_attaches, "12345", "99999", "Tôi", "Peer");
    assert_eq!(stored_bare.msg_type, "share.file");
    let bare_meta: serde_json::Value =
        serde_json::from_str(&stored_bare.raw_json).expect("bare raw_json");
    assert_eq!(
        bare_meta.get("link_title").and_then(|v| v.as_str()),
        Some("CSE_Research_Group.pdf")
    );
}

#[test]
fn sqlite_roundtrip_preserves_file_metadata_and_heals_legacy_english_rows() {
    let mut store = MessageStore::open(":memory:").expect("open in-memory db");
    store
        .upsert_thread(&StoredThread {
            thread_id: "t-files".into(),
            name: "Group".into(),
            is_group: false,
            last_ts: 1700000005000,
            ..Default::default()
        })
        .expect("upsert thread");

    let original = Thread {
        id: "t-files".into(),
        name: "Group".into(),
        messages: vec![ChatMessage {
            id: "f-msg-1".into(),
            sender: "Tôi".into(),
            text: "[Tập tin] CSE_Research_Group.pdf".into(),
            time: "07:57".into(),
            is_outgoing: true,
            ts: 1700000005000,
            kind: MessageKind::File,
            link_url: Some("https://f3.zdn.vn/renewMedia?id=1".into()),
            link_title: Some("CSE_Research_Group.pdf".into()),
            link_src: Some("Tập tin Zalo".into()),
            file_size: Some(65_536),
            local_path: Some(r"C:\Users\demo\Downloads\CSE_Research_Group.pdf".into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    persist_threads(&mut store, &[original]).expect("persist thread");

    store
        .upsert_message(&StoredMessage {
            msg_id: "f-msg-legacy".into(),
            thread_id: "t-files".into(),
            sender_id: "peer".into(),
            sender_name: "Peer".into(),
            text: "[File] CSE_Research_Group.pdf".into(),
            msg_type: "chat.text".into(),
            ts: 1700000004000,
            is_outgoing: false,
            raw_json: String::new(),
        })
        .expect("insert legacy row");

    let mut hydrated = vec![Thread {
        id: "t-files".into(),
        name: "Group".into(),
        ..Default::default()
    }];
    store
        .hydrate_threads(&mut hydrated, 50)
        .expect("hydrate threads");
    assert_eq!(hydrated[0].messages.len(), 2);

    let legacy = hydrated[0]
        .messages
        .iter()
        .find(|m| m.id == "f-msg-legacy")
        .expect("legacy row");
    assert_eq!(legacy.kind, MessageKind::File);
    assert_eq!(legacy.link_src.as_deref(), Some("Tập tin Zalo"));
    assert_eq!(
        legacy.link_title.as_deref(),
        Some("CSE_Research_Group.pdf")
    );

    let saved = hydrated[0]
        .messages
        .iter()
        .find(|m| m.id == "f-msg-1")
        .expect("saved row");
    assert_eq!(saved.kind, MessageKind::File);
    assert_eq!(saved.file_size, Some(65_536));
    assert_eq!(
        saved.local_path.as_deref(),
        Some(r"C:\Users\demo\Downloads\CSE_Research_Group.pdf")
    );
    assert_eq!(
        saved.link_url.as_deref(),
        Some("https://f3.zdn.vn/renewMedia?id=1")
    );
}

#[test]
fn extract_file_done_controls_handles_double_nested_data_envelopes() {
    let payload = json!({
        "data": {
            "data": {
                "controls": [
                    {
                        "content": {
                            "act_type": "file_done",
                            "fileId": 991,
                            "data": {
                                "url": "https://f.zdn.vn/doc.pdf"
                            }
                        }
                    }
                ]
            }
        }
    });
    assert_eq!(
        extract_file_done_controls(&payload),
        vec![("991".to_string(), "https://f.zdn.vn/doc.pdf".to_string())]
    );
}

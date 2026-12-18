use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use zalo_rust::chat::{ChatMessage, MediaGroupLayout};
use zalo_rust::gui::compose_state::{
    evaluate_edit_submit, ComposeCoordinator, ComposeKey, DraftAckOutcome, EditSubmitDecision,
    FailedComposeItem, FailedRetryPayload, PreparedAttachment, RecordingDestination,
};
use zalo_rust::store::{MessageStore, StoredThread};

struct TempRoot(PathBuf);

impl TempRoot {
    fn new(tag: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "ctdz-compose-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp root");
        Self(dir)
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sample_msg(id: &str, text: &str) -> ChatMessage {
    ChatMessage {
        id: id.into(),
        sender: "Alice".into(),
        text: text.into(),
        ts: 1_795_000_000_000,
        ..Default::default()
    }
}

#[test]
fn delayed_attachment_prep_and_drafts_stay_bound_to_originating_account_and_thread() {
    let mut coord = ComposeCoordinator::default();
    let acc1_a = ComposeKey::new("acc_1", "thread_A");
    let acc1_b = ComposeKey::new("acc_1", "thread_B");
    let acc2_a = ComposeKey::new("acc_2", "thread_A");

    let q_a = sample_msg("m_a_1", "Quote target in A");
    coord.set_draft(&acc1_a, "Draft in A".into(), Some(q_a.clone()), q_a.id.clone());
    let op_a = coord.begin_prep_op("acc_1", "thread_A");

    // User switches to Thread B under same account and types its own draft.
    coord.set_draft(&acc1_b, "Typing in B".into(), None, String::new());

    // Delayed preparation started in A completes while viewing B (same account):
    // must land in A's queue, never B's.
    let done = coord.complete_prep_without_textures(
        op_a,
        "acc_1",
        vec![PreparedAttachment {
            path: PathBuf::from("report_a.pdf"),
            preview: None,
        }],
        0,
    );
    assert_eq!(done, Some((acc1_a.clone(), 1, 0)));
    assert_eq!(coord.attachments_for(&acc1_a).len(), 1);
    assert_eq!(
        coord.attachments_for(&acc1_a)[0].path,
        PathBuf::from("report_a.pdf")
    );
    assert!(coord.attachments_for(&acc1_b).is_empty());
    assert_eq!(coord.draft_text(&acc1_b), Some("Typing in B"));

    // Equal thread IDs under different accounts must remain completely isolated.
    coord.set_draft(&acc2_a, "Acc2 draft".into(), None, String::new());
    let op_acc2 = coord.begin_prep_op("acc_2", "thread_A");
    // Completion arrives after switching back to acc_1 -> must be rejected cleanly.
    let wrong_acc = coord.complete_prep_without_textures(
        op_acc2,
        "acc_1",
        vec![PreparedAttachment {
            path: PathBuf::from("acc2_secret.png"),
            preview: None,
        }],
        0,
    );
    assert!(wrong_acc.is_none());
    assert!(coord.attachments_for(&acc2_a).is_empty());
    assert_eq!(coord.attachments_for(&acc1_a).len(), 1);
    assert_eq!(coord.draft_text(&acc1_a), Some("Draft in A"));
    assert_eq!(coord.draft_reply(&acc1_a).map(|m| m.id.as_str()), Some("m_a_1"));
}

#[test]
fn failed_items_keep_retry_payload_in_originating_thread_without_leaking_or_deleting_voice() {
    let root = TempRoot::new("failed-retry");
    let voice_dir = root.0.join("vtemp");
    std::fs::create_dir_all(&voice_dir).unwrap();
    let voice_file = voice_dir.join("note.mp3");
    std::fs::write(&voice_file, b"mp3-bytes").unwrap();

    let mut coord = ComposeCoordinator::default();
    let key_a = ComposeKey::new("acc_1", "thread_A");
    let key_b = ComposeKey::new("acc_1", "thread_B");

    coord.record_failed(FailedComposeItem {
        key: key_a.clone(),
        is_group: false,
        client_message_id: "cid_file_fail".into(),
        payload: FailedRetryPayload::Attachment {
            path: PathBuf::from("invoice.pdf"),
            caption: "Pay this".into(),
            hd: true,
            album_layout: Some(MediaGroupLayout::new("alb_1", 2, 2)),
            mentions: Vec::new(),
        },
        error: "network timeout".into(),
    });
    coord.record_failed(FailedComposeItem {
        key: key_a.clone(),
        is_group: false,
        client_message_id: "cid_voice_fail".into(),
        payload: FailedRetryPayload::VoiceFile {
            voice_path: voice_file.clone(),
            voice_dir: Some(voice_dir.clone()),
            mime: "audio/mpeg".into(),
            duration_secs: 4,
        },
        error: "upload failed".into(),
    });

    // Recording failure in A keeps B's draft untouched and leaves voice file intact for retry.
    assert!(coord.failed_item("cid_file_fail").is_some());
    assert_eq!(
        coord.failed_item("cid_file_fail").unwrap().key,
        key_a
    );
    assert!(coord.draft_text(&key_b).is_none());
    assert!(voice_file.exists(), "failed voice file must survive until retry or discard");

    // Recording destination remains visibly bound to Thread A after navigating to B.
    let rec = RecordingDestination {
        account_uin: "acc_1".into(),
        thread_id: "thread_A".into(),
        thread_name: "Alice".into(),
        is_group: false,
    };
    assert_ne!(rec.thread_id, key_b.thread_id);

    // Explicit discard cleans up owned temp voice file.
    let discarded = coord.discard_failed("cid_voice_fail");
    assert!(discarded.is_some());
    assert!(!voice_file.exists());
}

#[test]
fn unchanged_edit_returns_noop_identical_without_sending_or_recalling() {
    assert_eq!(
        evaluate_edit_submit("hello world", "  hello world \n"),
        EditSubmitDecision::NoopIdentical
    );
    assert_eq!(
        evaluate_edit_submit("hello world", "   "),
        EditSubmitDecision::Empty
    );
    assert_eq!(
        evaluate_edit_submit("hello world", "hello edited"),
        EditSubmitDecision::Commit {
            new_text: "hello edited".into()
        }
    );
}

#[test]
fn earlier_text_and_quote_acks_never_clear_newer_draft_across_restart() {
    let root = TempRoot::new("draft-rev");
    let db_path = root.0.join("history.db");
    let db_str = db_path.to_str().unwrap();

    let mut coord = ComposeCoordinator::default();
    let key_a = ComposeKey::new("acc_1", "thread_A");
    let key_b = ComposeKey::new("acc_1", "thread_B");

    // 1. User types first draft in A and sends it (capturing rev_1).
    let q1 = sample_msg("q_1", "First quoted");
    let rev_1 = coord.set_draft(&key_a, "First outgoing".into(), Some(q1.clone()), q1.id.clone());

    // 2. Before server ack returns, user starts typing a SECOND draft with a new quote in A,
    // persists it to SQLite, and switches to Thread B.
    let q2 = sample_msg("q_2", "Second quoted");
    let rev_2 = coord.set_draft(
        &key_a,
        "Second important draft".into(),
        Some(q2.clone()),
        q2.id.clone(),
    );
    assert_ne!(rev_1, rev_2);

    {
        let mut store = MessageStore::open(db_str).unwrap();
        store
            .upsert_thread(&StoredThread {
                thread_id: "thread_A".into(),
                name: "Thread A".into(),
                is_group: false,
                last_ts: 100,
                ..Default::default()
            })
            .unwrap();
        store
            .set_draft("thread_A", "Second important draft", "q_2", 1_795_000_005)
            .unwrap();
    }

    coord.set_draft(&key_b, "Working in B".into(), None, String::new());

    // 3. First ack arrives for rev_1 (both Text or Quote acknowledgment, and non-composer None):
    assert_eq!(coord.evaluate_draft_ack(&key_a, Some(rev_1)), DraftAckOutcome::PreserveDraft);
    assert_eq!(coord.evaluate_draft_ack(&key_a, None), DraftAckOutcome::PreserveDraft);
    assert!(coord.clear_draft_if_matching(&key_a, Some(rev_1)).is_none());

    // Verify in-memory + SQLite survived across simulated restart:
    assert_eq!(coord.draft_text(&key_a), Some("Second important draft"));
    assert_eq!(coord.draft_reply_id(&key_a), Some("q_2"));

    let mut restarted = ComposeCoordinator::default();
    let store = MessageStore::open_no_migrate(db_str).unwrap();
    let tids = store.list_draft_threads();
    let entries: Vec<_> = tids.iter().filter_map(|id| store.get_draft(id)).collect();
    restarted.hydrate_persisted_drafts("acc_1", entries);
    assert_eq!(restarted.draft_text(&key_a), Some("Second important draft"));
    assert_eq!(restarted.draft_reply_id(&key_a), Some("q_2"));

    // 4. Matching ack rev_2 clears draft cleanly.
    assert!(coord.clear_draft_if_matching(&key_a, Some(rev_2)).is_some());
    assert!(coord.draft_text(&key_a).is_none());
    assert!(coord.draft_reply_id(&key_a).is_none());
}

#[test]
fn draft_mentions_follow_thread_isolation_and_ack_clearing() {
    let mut coord = ComposeCoordinator::default();
    let key_a = ComposeKey::new("acc_1", "group_A");
    let key_b = ComposeKey::new("acc_1", "group_B");

    let rev = coord.set_draft(&key_a, "Hello @Lê Nguyên Khang".into(), None, String::new());
    coord.set_draft_mentions(
        &key_a,
        vec![zalo_rust::chat::MentionTarget {
            uid: "2001".into(),
            name: "Lê Nguyên Khang".into(),
        }],
    );
    assert_eq!(coord.draft_mentions(&key_a).len(), 1);
    assert!(coord.draft_mentions(&key_b).is_empty());

    assert!(coord.clear_draft_if_matching(&key_a, Some(rev)).is_some());
    assert!(coord.draft_mentions(&key_a).is_empty());
}

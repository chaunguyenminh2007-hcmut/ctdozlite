use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};

use chrono::{FixedOffset, TimeZone};
use zalo_rust::account_manager::{
    delete_saved_account_in, delete_saved_account_with_storage_in,
};
use zalo_rust::gui::compose_state::{DeleteAccountConfirmState, ScheduleEditorState};
use zalo_rust::scheduler::{
    resolve_schedule_preset_in_tz, schedule_status_label, SchedulePreset, ScheduledMessage,
};
use zalo_rust::scheduler::{
    claim_due_scheduled_messages, list_pending_scheduled, recover_stale_sending_messages,
    schedule_message, update_scheduled_message,
};
use zalo_rust::storage_manager::{relocate_storage_dirs, write_unique_file_atomic};

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "ctdz-ds-it-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_bytes(path: &Path, data: &[u8]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create parent dirs");
    }
    std::fs::write(path, data).expect("write test file");
}

#[test]
fn issue233_relocate_rejects_nested_and_parent_paths_preserving_source() {
    let base = TempDirGuard::new("233-nested");
    let old_root = base.path().join("current");
    let old_photo = old_root.join("media").join("100").join("photos").join("a.jpg");
    let old_cache = old_root.join("cache").join("100").join("thumb.bin");
    write_bytes(&old_photo, b"photo-bytes");
    write_bytes(&old_cache, b"cache-bytes");

    let nested_dest = old_root.join("media").join("sub");
    let err_nested = relocate_storage_dirs(&old_root, &nested_dest)
        .expect_err("nested destination inside current root must be rejected");
    assert!(!err_nested.is_empty());
    assert_eq!(std::fs::read(&old_photo).unwrap(), b"photo-bytes");
    assert_eq!(std::fs::read(&old_cache).unwrap(), b"cache-bytes");

    let err_parent = relocate_storage_dirs(&old_root, base.path())
        .expect_err("parent destination containing current root must be rejected");
    assert!(!err_parent.is_empty());
    assert_eq!(std::fs::read(&old_photo).unwrap(), b"photo-bytes");
    assert_eq!(std::fs::read(&old_cache).unwrap(), b"cache-bytes");
}

#[test]
fn issue233_relocate_preserves_source_and_dest_on_file_conflict() {
    let base = TempDirGuard::new("233-conflict");
    let old_root = base.path().join("old");
    let new_root = base.path().join("new");

    let src_photo = old_root.join("media").join("100").join("photos").join("pic.jpg");
    let src_cache = old_root.join("cache").join("100").join("c.bin");
    let dst_photo = new_root.join("media").join("100").join("photos").join("pic.jpg");

    write_bytes(&src_photo, b"new-source-photo");
    write_bytes(&src_cache, b"source-cache");
    write_bytes(&dst_photo, b"existing-dest-photo");

    let err = relocate_storage_dirs(&old_root, &new_root)
        .expect_err("existing destination file must abort relocation");
    assert!(!err.is_empty());

    assert_eq!(std::fs::read(&src_photo).unwrap(), b"new-source-photo");
    assert_eq!(std::fs::read(&src_cache).unwrap(), b"source-cache");
    assert_eq!(std::fs::read(&dst_photo).unwrap(), b"existing-dest-photo");
}

#[test]
fn issue233_relocate_moves_media_and_cache_cleanly() {
    let base = TempDirGuard::new("233-ok");
    let old_root = base.path().join("old");
    let new_root = base.path().join("new");

    let src_photo = old_root.join("media").join("100").join("photos").join("pic.jpg");
    let src_cache = old_root.join("cache").join("100").join("c.bin");
    write_bytes(&src_photo, b"photo-payload");
    write_bytes(&src_cache, b"cache-payload");

    relocate_storage_dirs(&old_root, &new_root).expect("valid relocation succeeds");

    assert_eq!(
        std::fs::read(new_root.join("media").join("100").join("photos").join("pic.jpg")).unwrap(),
        b"photo-payload"
    );
    assert_eq!(
        std::fs::read(new_root.join("cache").join("100").join("c.bin")).unwrap(),
        b"cache-payload"
    );
    assert!(!old_root.join("media").exists());
    assert!(!old_root.join("cache").exists());
}

#[test]
fn issue230_write_unique_file_atomic_handles_concurrent_same_name() {
    let base = TempDirGuard::new("230-concurrent");
    let target = base.path().join("files");
    std::fs::create_dir_all(&target).unwrap();

    const THREADS: usize = 10;
    let barrier = Arc::new(Barrier::new(THREADS));
    let mut handles = Vec::with_capacity(THREADS);

    for idx in 0..THREADS {
        let dir = target.clone();
        let bar = Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || {
            let payload = format!("payload-from-thread-{idx}").into_bytes();
            bar.wait();
            let (name, path) = write_unique_file_atomic(&dir, "report.pdf", &payload)
                .expect("atomic write must succeed");
            (name, path, payload)
        }));
    }

    let mut seen_names = HashSet::new();
    let mut seen_paths = HashSet::new();
    for handle in handles {
        let (name, path, payload) = handle.join().expect("thread join");
        assert!(seen_names.insert(name), "duplicate filename produced");
        assert!(seen_paths.insert(path.clone()), "duplicate file path produced");
        assert_eq!(std::fs::read(&path).unwrap(), payload);
    }
    assert_eq!(seen_names.len(), THREADS);
    assert_eq!(seen_paths.len(), THREADS);
}

#[test]
fn task3_delete_account_with_storage_keeps_peer_account_and_modal_cancels_safely() {
    struct LocalTempDir(std::path::PathBuf);
    impl Drop for LocalTempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    impl LocalTempDir {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!(
                "ctdozlite_task3_{tag}_{}_{}",
                std::process::id(),
                zalo_rust::param_cipher::random_hex(6)
            ));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    let root = LocalTempDir::new("root");
    let storage = LocalTempDir::new("storage");
    let accounts = root.path().join("accounts");
    std::fs::create_dir_all(accounts.join("111000111")).unwrap();
    std::fs::create_dir_all(accounts.join("222000222")).unwrap();
    std::fs::create_dir_all(storage.path().join("media").join("111000111")).unwrap();
    std::fs::create_dir_all(storage.path().join("cache").join("111000111")).unwrap();
    std::fs::create_dir_all(storage.path().join("media").join("222000222")).unwrap();

    std::fs::write(accounts.join("111000111.json"), r#"{"login":{"uin":"111000111"}}"#).unwrap();
    std::fs::write(accounts.join("111000111_friends.json"), "[]").unwrap();
    std::fs::write(accounts.join("222000222.json"), r#"{"login":{"uin":"222000222"}}"#).unwrap();
    std::fs::write(accounts.join("222000222_friends.json"), "[]").unwrap();
    std::fs::write(
        storage.path().join("media").join("111000111").join("pic.jpg"),
        b"media1",
    )
    .unwrap();
    std::fs::write(
        storage.path().join("cache").join("111000111").join("thumb.bin"),
        b"cache1",
    )
    .unwrap();
    std::fs::write(
        storage.path().join("media").join("222000222").join("keep.jpg"),
        b"media2",
    )
    .unwrap();
    // Root session belongs to 222000222 -> deleting 111000111 must preserve it.
    std::fs::write(
        root.path().join("session.json"),
        r#"{"login":{"uin":"222000222"}}"#,
    )
    .unwrap();

    let mut confirm = DeleteAccountConfirmState::default();
    confirm.request_open("111000111", "Account One", "0901000111");
    assert!(confirm.open);
    assert!(confirm.focus_cancel_pending);
    confirm.cancel();
    assert!(!confirm.open);
    assert!(accounts.join("111000111.json").exists());

    confirm.request_open("111000111", "Account One", "0901000111");
    assert_eq!(confirm.begin_submit().as_deref(), Some("111000111"));
    // Double submit while deleting must be rejected.
    assert_eq!(confirm.begin_submit(), None);

    // Failed delete retains confirmation error without clearing state prematurely.
    confirm.finish_result("111000111", Some("locked".to_string()));
    assert!(confirm.open);
    assert!(!confirm.deleting);
    assert_eq!(confirm.error.as_deref(), Some("locked"));

    delete_saved_account_with_storage_in(root.path(), Some(storage.path()), "111000111")
        .expect("delete 111000111 with separate storage");
    assert!(!accounts.join("111000111.json").exists());
    assert!(!accounts.join("111000111_friends.json").exists());
    assert!(!storage.path().join("media").join("111000111").exists());
    assert!(!storage.path().join("cache").join("111000111").exists());
    assert!(accounts.join("222000222.json").exists());
    assert!(accounts.join("222000222_friends.json").exists());
    assert!(storage.path().join("media").join("222000222").join("keep.jpg").exists());
    assert!(root.path().join("session.json").exists());

    // Now delete the account that owns root session.json -> root session.json is removed too.
    delete_saved_account_with_storage_in(root.path(), Some(storage.path()), "222000222")
        .expect("delete 222000222 including matching root session");
    assert!(!root.path().join("session.json").exists());
}

#[test]
fn task3_schedule_presets_resolve_honestly_and_editor_stays_isolated_on_failure() {
    let tz = FixedOffset::east_opt(7 * 3600).unwrap();
    let ts_10h = tz.with_ymd_and_hms(2026, 12, 11, 10, 0, 0).unwrap().timestamp();
    let ts_19h = tz.with_ymd_and_hms(2026, 12, 11, 19, 0, 0).unwrap().timestamp();
    let ts_22h = tz.with_ymd_and_hms(2026, 12, 11, 22, 0, 0).unwrap().timestamp();

    let p_morning = resolve_schedule_preset_in_tz(ts_10h, SchedulePreset::Today18h, &tz);
    assert_eq!(p_morning.label_en, "Today (18:00)");
    assert_eq!(
        p_morning.deliver_at,
        tz.with_ymd_and_hms(2026, 12, 11, 18, 0, 0).unwrap().timestamp()
    );

    let p_evening = resolve_schedule_preset_in_tz(ts_19h, SchedulePreset::Today18h, &tz);
    assert_eq!(p_evening.label_en, "Tonight (21:00)");
    assert_eq!(p_evening.label_vi, "Tối nay (21:00)");
    assert_eq!(
        p_evening.deliver_at,
        tz.with_ymd_and_hms(2026, 12, 11, 21, 0, 0).unwrap().timestamp()
    );

    let p_night = resolve_schedule_preset_in_tz(ts_22h, SchedulePreset::Today18h, &tz);
    assert_eq!(p_night.label_en, "Tomorrow (18:00)");
    assert_eq!(
        p_night.deliver_at,
        tz.with_ymd_and_hms(2026, 12, 12, 18, 0, 0).unwrap().timestamp()
    );

    assert_eq!(schedule_status_label("pending", true), "Pending");
    assert_eq!(schedule_status_label("failed", false), "Lỗi");

    let mut editor = ScheduleEditorState::default();
    editor.open_for_thread("t_a", "Alice", false, None);
    editor.draft_text = "Ping Alice".into();
    editor.apply_resolved_preset(&p_evening);
    assert_eq!(editor.pending_deliver_at, Some(p_evening.deliver_at));
    assert!(!editor.time_input.is_empty());

    // Switching chats clears previous chat's pending text/edit id cleanly.
    editor.open_for_thread("t_b", "Bob", false, None);
    assert_eq!(editor.target_thread_id, "t_b");
    assert!(editor.draft_text.is_empty());

    // Editing a pending item binds to its ID + thread without touching external strings.
    let item = ScheduledMessage {
        id: 42,
        thread_id: "t_c".into(),
        thread_name: "Team C".into(),
        is_group: true,
        text: "Standup reminder".into(),
        deliver_at: p_morning.deliver_at,
        created_at: ts_10h,
        status: "failed".into(),
        error_msg: "timeout".into(),
    };
    editor.begin_edit_item(&item);
    assert_eq!(editor.editing_id, Some(42));
    assert_eq!(editor.target_thread_name, "Team C");
    editor.draft_text = "Edited standup".into();
    editor.submit_in_flight = true;

    // Failed worker update keeps editing_id + edits + inline error intact.
    editor.on_sync_outcome(false, false, Some("Time must be in future"));
    assert_eq!(editor.editing_id, Some(42));
    assert_eq!(editor.draft_text, "Edited standup");
    assert!(!editor.submit_in_flight);
    assert_eq!(editor.inline_error.as_deref(), Some("Time must be in future"));

    // Successful worker update clears the modal editor cleanly.
    editor.on_sync_outcome(true, true, None);
    assert_eq!(editor.editing_id, None);
    assert!(editor.draft_text.is_empty());
    assert!(editor.inline_error.is_none());
}

#[test]
fn issue235_delete_saved_account_in_handles_absent_and_unlocked_accounts() {
    let base = TempDirGuard::new("235-unlocked");
    delete_saved_account_in(base.path(), "123456").expect("absent account returns Ok");

    let acc_dir = base.path().join("accounts");
    write_bytes(&acc_dir.join("123456.json"), b"{}");
    write_bytes(&acc_dir.join("123456_threads.json"), b"[]");
    write_bytes(&acc_dir.join("123456_friends.json"), b"[]");
    write_bytes(&acc_dir.join("123456_history.db"), b"db");
    write_bytes(&acc_dir.join("123456_history.db-wal"), b"wal");
    write_bytes(&acc_dir.join("123456_history.db-shm"), b"shm");
    write_bytes(&acc_dir.join("123456").join("sync_identity.json"), b"key");
    write_bytes(
        &base.path().join("session.json"),
        br#"{"imei":"i","login":{"uin":"123456","zpw_enk":"","zpw_sek":"","display_name":"A","send2me_id":""}}"#,
    );

    delete_saved_account_in(base.path(), "123456").expect("unlocked delete succeeds");

    assert!(!acc_dir.join("123456.json").exists());
    assert!(!acc_dir.join("123456_threads.json").exists());
    assert!(!acc_dir.join("123456_friends.json").exists());
    assert!(!acc_dir.join("123456_history.db").exists());
    assert!(!acc_dir.join("123456_history.db-wal").exists());
    assert!(!acc_dir.join("123456_history.db-shm").exists());
    assert!(!acc_dir.join("123456").exists());
    assert!(
        !base.path().join("session.json").exists(),
        "root session.json belonging to deleted account must be removed"
    );
}

#[cfg(windows)]
#[test]
fn issue235_delete_saved_account_in_returns_err_when_history_db_locked() {
    use std::os::windows::fs::OpenOptionsExt;

    let base = TempDirGuard::new("235-locked");
    let acc_dir = base.path().join("accounts");
    let json_path = acc_dir.join("999888.json");
    let db_path = acc_dir.join("999888_history.db");
    write_bytes(&json_path, b"{}");
    write_bytes(&acc_dir.join("999888_threads.json"), b"[]");
    write_bytes(&db_path, b"locked-db");
    write_bytes(&acc_dir.join("999888").join("sync_identity.json"), b"key");

    let lock_handle = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(&db_path)
        .expect("open history db exclusively");

    let err = delete_saved_account_in(base.path(), "999888")
        .expect_err("locked history db must surface deletion error");
    assert!(err.to_string().contains("999888"));
    assert!(!json_path.exists(), "credential snapshot must be removed first");
    assert!(db_path.exists());

    drop(lock_handle);
    delete_saved_account_in(base.path(), "999888")
        .expect("cleanup succeeds once lock is released");
    assert!(!db_path.exists());
}

#[test]
fn issue234_recover_stale_sending_messages_marks_failed_and_allows_edit() {
    let base = TempDirGuard::new("234-sched");
    let db_path = base.path().join("sched.db");
    let db_str = db_path.to_str().expect("utf8 db path");

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let msg = schedule_message(db_str, "thread-42", "Alice", false, "ping later", now + 1_000, now)
        .expect("schedule message");
    assert_eq!(msg.status, "pending");

    let claimed = claim_due_scheduled_messages(db_str, now + 1_500).expect("claim due");
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].id, msg.id);

    let recovered = recover_stale_sending_messages(db_str).expect("recover stale sending");
    assert_eq!(recovered, 1);

    let items = list_pending_scheduled(db_str, None).expect("list pending/failed");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].status, "failed");
    assert!(!items[0].error_msg.is_empty());

    let claimed_again = claim_due_scheduled_messages(db_str, now + 2_000).expect("claim after recovery");
    assert!(claimed_again.is_empty(), "failed message must not be auto-claimed");

    let updated = update_scheduled_message(db_str, msg.id, "ping updated", now + 3_000)
        .expect("update failed scheduled message");
    assert!(updated);

    let after_edit = list_pending_scheduled(db_str, None).expect("list after edit");
    assert_eq!(after_edit.len(), 1);
    assert_eq!(after_edit[0].status, "pending");
    assert!(after_edit[0].error_msg.is_empty());
    assert_eq!(after_edit[0].text, "ping updated");
}

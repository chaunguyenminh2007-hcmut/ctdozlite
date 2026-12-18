use super::*;

mod sync_handlers;
use sync_handlers::{
    handle_mobile_sync_controls, spawn_poll_messages, spawn_sync_history,
    spawn_sync_phone_messages, HistorySyncState, HydrateMediaStubsArgs, LoadGroupHistoryArgs,
};

/// Thread (id, name, is_group) list the poll timer maps incoming messages onto; the GUI
/// republishes it whenever its threads change.
pub(super) static KNOWN_THREADS: std::sync::Mutex<Vec<(String, String, bool)>> =
    std::sync::Mutex::new(Vec::new());

/// Cache thread-id có bật vanish (memory-only) để sweep tick 2s early-return ngay
/// khi không thread nào bật — KHÔNG query DB mỗi tick.
pub(super) static VANISH_THREADS: std::sync::Mutex<Vec<String>> =
    std::sync::Mutex::new(Vec::new());

static VIDEO_THUMB_SEM: std::sync::LazyLock<tokio::sync::Semaphore> =
    std::sync::LazyLock::new(|| tokio::sync::Semaphore::new(2));

static STICKER_PREFETCH_SEM: std::sync::LazyLock<tokio::sync::Semaphore> =
    std::sync::LazyLock::new(|| tokio::sync::Semaphore::new(8));

/// True when `s` belongs to the currently active account in `account_manager::active_uin()`.
pub(super) fn session_matches_active(s: &Session) -> bool {
    let uin = s.login.as_ref().map(|l| l.uin.as_str()).unwrap_or_default();
    !uin.is_empty() && uin == crate::account_manager::active_uin()
}

pub enum WorkerCmd {
    /// Read OS authorization without prompting.
    ReadNotificationAuthorization {
        request_id: u64,
    },
    /// Request OS authorization following an explicit Settings click.
    RequestNotificationAuthorization {
        request_id: u64,
    },
    RequestQr,
    LoginPassword {
        phone: String,
        pass: String,
    },
    RefreshThreads,
    RefreshThreadsManual,
    PollMessages {
        known_threads: Vec<(String, String, bool)>,
    },
    LoadGroupHistory {
        group_id: String,
        is_group: bool,
        /// Messages the GUI already holds. SQLite is read `have + 300` deep, so each
        /// "Tải thêm" reaches further back instead of re-reading the same newest 500.
        have: usize,
        /// `true` when triggered by an explicit user click ("Tải thêm" / "Đồng bộ"),
        /// `false` for background auto-hydration on thread open.
        user_initiated: bool,
    },
    /// Jump to or backfill cloud history specifically to recover missing URLs on media stubs.
    HydrateMediaStubs {
        thread_id: String,
        is_group: bool,
        target_msg_id: Option<String>,
        have: usize,
        user_initiated: bool,
    },
    /// Page group / Cloud history back from the server into SQLite: (id, name, is_group).
    SyncHistory {
        threads: Vec<(String, String, bool)>,
    },
    SendMessage {
        account_uin: String,
        to_id: String,
        text: String,
        mentions: Vec<crate::chat::MentionTarget>,
        is_group: bool,
        op_id: u64,
        draft_revision: Option<u64>,
    },
    SendQuote {
        account_uin: String,
        to_id: String,
        text: String,
        mentions: Vec<crate::chat::MentionTarget>,
        quoted: ChatMessage,
        is_group: bool,
        op_id: u64,
        draft_revision: Option<u64>,
    },
    Forward {
        target_id: String,
        target_is_group: bool,
        msg: ChatMessage,
        target_name: String,
    },
    React {
        to_id: String,
        is_group: bool,
        msg: ChatMessage,
        reaction: String,
    },
    DeleteForMe {
        to_id: String,
        is_group: bool,
        msg: ChatMessage,
    },
    RecallMessage {
        to_id: String,
        is_group: bool,
        msg: ChatMessage,
    },
    /// Sửa tin (WaveA3): recall tin cũ rồi gửi tin mới; worker báo
    /// `GuiEvent::MessageEdited` để GUI gắn cờ + lưu bản cũ.
    EditMessageCommit {
        account_uin: String,
        to_id: String,
        is_group: bool,
        old_msg: ChatMessage,
        new_text: String,
        op_id: u64,
        draft_revision: Option<u64>,
    },
    SendSticker {
        account_uin: String,
        to_id: String,
        sticker_id: u64,
        cate_id: u64,
        sticker_type: u32,
        is_group: bool,
        op_id: u64,
    },
    /// Open a native picker and queue the chosen files in the composer.
    PickAttachments {
        mode: super::attachments::PickMode,
        account_uin: String,
        thread_id: String,
        op_id: u64,
    },
    /// Decode previews for already-known paths (clipboard file list, drag-and-drop).
    PrepareAttachments {
        paths: Vec<std::path::PathBuf>,
        account_uin: String,
        thread_id: String,
        op_id: u64,
    },
    /// Upload and send queued files one after another. Still photos are moved together to
    /// the first photo's position (see `attachments::album_send_order`) so they form one
    /// album; everything else keeps its order. `caption` goes on the first photo, or, when
    /// the queue has no photo, is sent as a text message after the files.
    SendAttachments {
        account_uin: String,
        to_id: String,
        is_group: bool,
        paths: Vec<std::path::PathBuf>,
        caption: String,
        hd: bool,
        mentions: Vec<crate::chat::MentionTarget>,
        op_id: u64,
        draft_revision: Option<u64>,
    },
    /// Retry one failed attachment without duplicating already-sent siblings.
    RetryAttachment {
        account_uin: String,
        to_id: String,
        is_group: bool,
        path: std::path::PathBuf,
        caption: String,
        hd: bool,
        album_layout: Option<crate::chat::MediaGroupLayout>,
        mentions: Vec<crate::chat::MentionTarget>,
        op_id: u64,
    },
    TriggerScreenshot {
        account_uin: String,
        thread_id: String,
        op_id: u64,
    },
    SendVoice {
        account_uin: String,
        to_id: String,
        is_group: bool,
        voice_path: std::path::PathBuf,
        voice_dir: Option<std::path::PathBuf>,
        mime: String,
        duration_secs: u64,
        op_id: u64,
    },
    SendVoicePcm {
        account_uin: String,
        to_id: String,
        is_group: bool,
        samples: Vec<f32>,
        duration_secs: u64,
        op_id: u64,
    },
    SendTyping {
        thread_id: String,
        is_group: bool,
    },
    FetchStickerImage {
        key: String,
        url: String,
    },
    FetchCrispUpscale {
        sr_key: String,
        src_key: String,
        url: String,
        scale: u32,
    },
    FetchZInstantCard {
        msg_id: String,
        url: String,
        base_card: crate::chat::OaRichCard,
    },
    FetchStickerStore,
    FetchStickerPack {
        cate_id: u64,
        name: String,
    },
    SearchStickers {
        request_id: u64,
        keyword: String,
    },
    SuggestComposerStickers {
        keyword: String,
    },
    ParseLinkPreview {
        url: String,
    },
    TranslateMessage {
        thread_id: String,
        msg_id: String,
        text: String,
        target_lang: String,
        /// Nguồn do user chọn ("auto" = heuristic), đi kèm để worker báo đúng.
        source_lang: String,
        /// Generation do GUI cấp, tăng mỗi lần bấm Dịch trên cùng tin.
        generation: u64,
    },
    LookupPhone {
        request_id: u64,
        phone: String,
    },
    StartCall {
        partner_id: String,
        partner_name: String,
        partner_avatar: Option<String>,
        is_video: bool,
        is_group: bool,
    },
    AnswerCall {
        accept: bool,
        cam_start_off: bool,
    },
    SetCallMediaState {
        is_on_mic: bool,
        is_on_cam: bool,
    },
    InviteGroupCallMembers {
        user_ids: Vec<String>,
    },
    EndCall,
    AddFriend {
        user_id: String,
        user_name: String,
    },
    CheckFriendStatus {
        user_id: String,
    },
    AcceptFriend {
        user_id: String,
        user_name: String,
    },
    RejectFriend {
        user_id: String,
        user_name: String,
    },
    UndoFriend {
        user_id: String,
        user_name: String,
    },
    PersistThreads {
        uin: String,
        threads: Vec<Thread>,
    },
    SaveDraft {
        uin: String,
        thread_id: String,
        text: String,
        reply_ref: String,
        updated_at: i64,
    },
    DeleteDraft {
        uin: String,
        thread_id: String,
    },
    RefreshDraftsAndReminders {
        uin: String,
    },
    SaveMessageEdit {
        uin: String,
        old_msg_id: String,
        thread_id: String,
        old_text: String,
        edited_at: i64,
    },
    LoadMessageEdits {
        uin: String,
        msg_id: String,
    },
    MarkOutgoingRecalled {
        uin: String,
        thread_id: String,
        msg_id: String,
        ts: i64,
    },
    MarkThreadRead {
        uin: String,
        thread_id: String,
        msg_id: String,
    },
    DeleteLocalThread {
        uin: String,
        thread_id: String,
    },
    SaveGroupNote {
        uin: String,
        thread_id: String,
        draft: String,
        updated_at: i64,
        en: bool,
    },
    AddGroupWatch {
        uin: String,
        thread_id: String,
        keyword: String,
        en: bool,
    },
    RemoveGroupWatch {
        uin: String,
        thread_id: String,
        keyword: String,
    },
    LoadThreadVanish {
        uin: String,
        thread_id: String,
    },
    SyncSavedItems {
        uin: String,
        claim_due: bool,
        mutation: SavedItemsMutation,
    },
    SyncScheduledItems {
        uin: String,
        notify_auto_sent: bool,
        mutation: ScheduledMutation,
    },
    SearchSidebarMessages {
        uin: String,
        query: String,
    },
    SetGroupLlmPrivacy {
        uin: String,
        thread_id: String,
        allow: bool,
    },
    CheckForUpdates {
        silent: bool,
    },
    DownloadAndApplyUpdate {
        download_url: String,
        asset_name: String,
        target_version: String,
        expected_sha256: Option<String>,
    },
    Logout,
    /// Clear active credentials, `app_lock.json`, and all multi-account session snapshots,
    /// then sign out without preserving credentials (`Forgot passcode` flow).
    ForgetLockAndSignOutAll,
    /// Delete local message data (`zalo_history.db` + `threads_cache.json`) without
    /// touching credentials. Separate from [`WorkerCmd::Logout`] by design (#21).
    WipeLocalData,
    PinThread {
        thread_id: String,
        is_group: bool,
        pin: bool,
    },
    /// Reload pinned board items for one conversation (server is the source of truth).
    RefreshBoardPins {
        thread_id: String,
        is_group: bool,
    },
    /// Fetch one group poll (`/api/poll/detail`); answered by `GuiEvent::PollDetailLoaded`.
    FetchPoll {
        poll_id: String,
    },
    /// Submit the full new selection for a poll, then re-read it. Answered by
    /// `GuiEvent::PollVoted`, followed by `GuiEvent::PollDetailLoaded` when the vote succeeded.
    VotePoll {
        poll_id: String,
        option_ids: Vec<i64>,
    },
    /// Pin/unpin a single chat message through the group-board API (#119 follow-up).
    PinMessage {
        thread_id: String,
        is_group: bool,
        msg: crate::chat::ChatMessage,
        pin: bool,
        /// Board topic id, required to unpin a previously pinned message.
        topic_id: String,
    },
    MarkThreadUnread {
        thread_id: String,
        is_group: bool,
        unread: bool,
    },
    MuteThread {
        thread_id: String,
        is_group: bool,
        duration_sec: i64,
        mute: bool,
    },
    HideThread {
        thread_id: String,
        is_group: bool,
        hide: bool,
    },
    /// Bật/tắt tin nhắn tự xoá local-only (`duration_sec <= 0` = tắt).
    SetThreadVanish {
        thread_id: String,
        duration_sec: i64,
    },
    DeleteThread {
        thread_id: String,
        is_group: bool,
        last_cli_msg_id: String,
    },
    /// Rời nhóm Zalo (endpoint `/api/group/leave`, cmd 11189)
    LeaveGroup {
        group_id: String,
        silent: bool,
    },
    FetchSocialProfile {
        target_uid: String,
    },
    FetchGroupMembers {
        group_id: String,
    },
    FetchMySocialAvatars {
        page: u32,
        count: u32,
    },
    FetchTimelineFeed {
        friend_uids: Vec<String>,
        shared_media_by_uid: std::collections::HashMap<String, Vec<crate::feed::FeedMedia>>,
    },
    SyncPhoneMessages {
        threads: Vec<Thread>,
        mode: crate::history_sync::PhoneSyncMode,
    },
    SetProxy {
        proxy_url: String,
    },
    DownloadFile {
        msg_id: String,
        url: String,
        file_name: String,
        download_dir: String,
        local_path: Option<String>,
        open_after: bool,
    },
    /// Save a photo or video into the OS user's Downloads folder
    /// ([`crate::account_manager::os_downloads_dir`]); answered with `GuiEvent::MediaSaved`.
    SaveMedia {
        url: String,
        /// Display name or title; used as the file name when it looks like one.
        file_name: String,
    },
    /// Tải bytes tài liệu (giới hạn 10MB) + trích text xem trước trong app.
    FetchDocPreview {
        msg_id: String,
        url: String,
        file_name: String,
        local_path: Option<String>,
    },
    FetchVideoThumbnail {
        key: String,
        url: String,
    },
    SendSeen {
        thread_id: String,
        is_group: bool,
        last_msg_id: String,
    },
    SwitchAccount {
        target_uin: String,
    },
    DeleteSavedAccount {
        target_uin: String,
    },
    DownloadVideoForPlayback {
        url: String,
        target_path: std::path::PathBuf,
    },
    PlayVoiceAttachment {
        url: String,
        file_name: String,
        msg_id: String,
    },
    PickDownloadDir,
    PickAndRelocateStorageRoot,
    PickAndImportHistory {
        pick_folder: bool,
        db_path: String,
        account_uin: String,
    },
    MigrateFromZaloPc {
        account_uin: String,
        db_path: String,
        copy_received_files: bool,
    },
}

pub(super) static WORKER_TX: std::sync::OnceLock<tokio::sync::mpsc::UnboundedSender<WorkerCmd>> =
    std::sync::OnceLock::new();

static QR_LOGIN_ACTIVE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Cached idle auto-lock timeout in seconds (`0` suppresses non-wake watchdog repaints).
static IDLE_LOCK_TIMEOUT_SECS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// Update the worker watchdog's cached idle auto-lock timeout (`0` disables idle ticks).
pub(super) fn set_idle_lock_timeout_secs(secs: u64) {
    IDLE_LOCK_TIMEOUT_SECS.store(secs, std::sync::atomic::Ordering::Relaxed);
}

/// Monotonic generation counter bumped whenever poll cursors are reset or a new login starts.
static POLL_RESET_EPOCH: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// Increment and return the current poll-cursor reset generation.
fn bump_poll_reset_epoch() -> u64 {
    POLL_RESET_EPOCH
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        .wrapping_add(1)
}

/// Return the current poll-cursor reset generation.
fn current_poll_reset_epoch() -> u64 {
    POLL_RESET_EPOCH.load(std::sync::atomic::Ordering::SeqCst)
}

static QR_COOLDOWN_UNTIL: std::sync::OnceLock<std::sync::Mutex<Option<std::time::Instant>>> =
    std::sync::OnceLock::new();

fn qr_cooldown_remaining_secs() -> Option<u64> {
    let lock = QR_COOLDOWN_UNTIL.get_or_init(|| std::sync::Mutex::new(None));
    let mut guard = lock.lock().ok()?;
    let until = (*guard)?;
    let now = std::time::Instant::now();
    if until > now {
        Some((until - now).as_secs().max(1))
    } else {
        *guard = None;
        None
    }
}

fn set_qr_cooldown(secs: u64) {
    let lock = QR_COOLDOWN_UNTIL.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(mut guard) = lock.lock() {
        *guard = Some(std::time::Instant::now() + std::time::Duration::from_secs(secs.max(1)));
    }
}

fn build_qr_color_image(q: &crate::qr::QrLogin) -> Option<egui::ColorImage> {
    if let Some(payload) = q.payload() {
        if let Ok(code) = qrcode::QrCode::new(payload.as_bytes()) {
            let w = code.width();
            let quiet_zone = 4;
            let total_w = w + quiet_zone * 2;
            let mut pixels = Vec::with_capacity(total_w * total_w * 4);
            for y in 0..total_w {
                for x in 0..total_w {
                    let in_qr = x >= quiet_zone
                        && x < quiet_zone + w
                        && y >= quiet_zone
                        && y < quiet_zone + w;
                    let dark = in_qr
                        && (code[(x - quiet_zone, y - quiet_zone)] == qrcode::Color::Dark);
                    let c = if dark {
                        [15, 23, 42, 255]
                    } else {
                        [255, 255, 255, 255]
                    };
                    pixels.extend_from_slice(&c);
                }
            }
            return Some(egui::ColorImage::from_rgba_unmultiplied(
                [total_w, total_w],
                &pixels,
            ));
        }
    }
    if let Some(b64_raw) = q.base64_png.as_deref() {
        use base64::{engine::general_purpose::STANDARD as B64, Engine};
        let b64 = b64_raw
            .trim()
            .strip_prefix("data:image/png;base64,")
            .unwrap_or(b64_raw.trim());
        if let Ok(bytes) = B64.decode(b64) {
            if let Ok(dyn_img) = image::load_from_memory(&bytes) {
                let rgba = dyn_img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                return Some(egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()));
            }
        }
    }
    None
}

pub(super) fn extract_msg_id(resp: &serde_json::Value) -> String {
    resp.get("data")
        .and_then(|d| d.get("msgId"))
        .and_then(|v| match v {
            serde_json::Value::String(s) => Some(s.clone()),
            serde_json::Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .unwrap_or_default()
}

pub(super) fn resp_error_code(resp: &serde_json::Value) -> Option<i64> {
    resp.get("error_code")
        .and_then(|v| {
            v.as_i64()
                .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
        })
        .filter(|c| *c != 0)
}

/// Fetch `/api/social/profile/getmute`, merge into `threads`, and emit `MuteSnapshotSynced`
/// only when `getmute` succeeds (`error_code == 0`) for the currently active account.
pub(super) async fn sync_mute_snapshot_for_session(
    s: &Session,
    threads: &mut [crate::chat::Thread],
    gui_tx: &GuiTx,
) {
    if let Ok(mute_resp) = crate::chat::get_mute_conversations(s).await {
        if resp_error_code(&mute_resp).is_none() {
            crate::unread::merge_mute_metadata(threads, &mute_resp);
            if session_matches_active(s) {
                if let Some(mute_map) = crate::unread::extract_mute_map(
                    &mute_resp,
                    crate::login::unix_now() as i64,
                ) {
                    let _ = gui_tx.send(GuiEvent::MuteSnapshotSynced(mute_map));
                }
            }
        }
    }
}

/// Immediately decode any disk-cached sticker thumbnails (`<media cache>/stk_{cid}_{sid}.png`)
/// and push `GuiEvent::StickerImageReady` *before* sending sticker list metadata, returning any
/// missing `(key, url, cache_path)` entries for concurrent network prefetching.
pub(super) fn preload_disk_sticker_thumbnails(
    items: &[crate::chat::StickerItem],
    gui_tx: &GuiTx,
    limit: usize,
) -> Vec<(String, String, std::path::PathBuf)> {
    let cache_dir = crate::account_manager::ensure_media_cache_dir();

    let mut missing = Vec::new();
    for item in items.iter().take(limit) {
        let key = format!("stk_{}_{}", item.cate_id, item.sticker_id);
        let cache_path = cache_dir.join(format!("{key}.png"));
        if let Ok(disk_bytes) = std::fs::read(&cache_path) {
            if let Ok(dyn_img) = image::load_from_memory(&disk_bytes) {
                let rgba = dyn_img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                let pixels = rgba.as_flat_samples();
                let color_img = egui::ColorImage::from_rgba_unmultiplied(size, pixels.as_slice());
                let _ = gui_tx.send(GuiEvent::StickerImageReady {
                    key,
                    image: color_img,
                });
                continue;
            } else {
                let _ = std::fs::remove_file(&cache_path);
            }
        }
        let url = if item.cate_id == 0 && (1..=30).contains(&item.sticker_id) {
            format!(
                "https://stc-chat.zdn.vn/images/stickers/default/thumb/{}.png",
                item.sticker_id
            )
        } else {
            format!(
                "https://api.zaloapp.com/api/emoticon/sticker/webpc?eid={}&size=130",
                item.sticker_id
            )
        };
        missing.push((key, url, cache_path));
    }
    missing
}

/// Concurrently download, cache, and decode missing sticker thumbnails so the popover and search
/// grid render smoothly without waiting for frame-by-frame lazy requests.
async fn prefetch_missing_sticker_thumbnails(
    http: &reqwest::Client,
    missing: Vec<(String, String, std::path::PathBuf)>,
    gui_tx: &GuiTx,
    egui_ctx: &egui::Context,
) {
    if missing.is_empty() {
        return;
    }
    let futs = missing.into_iter().map(|(key, url, cache_path)| {
        let client = http.clone();
        let tx = gui_tx.clone();
        let ctx = egui_ctx.clone();
        async move {
            if !crate::chat::is_safe_external_url(&url) {
                return;
            }
            let Ok(_permit) = STICKER_PREFETCH_SEM.acquire().await else {
                return;
            };
            if let Ok(resp) = client
                .get(&url)
                .timeout(std::time::Duration::from_secs(30))
                .send()
                .await
            {
                if resp.status().is_success() {
                    if let Ok(vec) = crate::media_resources::read_bounded_response(
                        resp,
                        crate::media_resources::PREVIEW_LIMIT,
                    )
                    .await
                    {
                        if let Ok(dyn_img) = image::load_from_memory(&vec) {
                            let _ = std::fs::write(&cache_path, &vec);
                            let rgba = dyn_img.to_rgba8();
                            let size = [rgba.width() as usize, rgba.height() as usize];
                            let pixels = rgba.as_flat_samples();
                            let color_img =
                                egui::ColorImage::from_rgba_unmultiplied(size, pixels.as_slice());
                            let _ = tx.send(GuiEvent::StickerImageReady {
                                key,
                                image: color_img,
                            });
                            ctx.request_repaint();
                        }
                    }
                }
            }
        }
    });
    futures_util::future::join_all(futs).await;
}

/// Abort any in-flight QR or password login background task.
fn abort_pending_login_tasks(
    current_qr_task: &mut Option<tokio::task::JoinHandle<()>>,
    current_password_task: &mut Option<tokio::task::JoinHandle<()>>,
) {
    if let Some(task) = current_qr_task.take() {
        task.abort();
    }
    if let Some(task) = current_password_task.take() {
        task.abort();
    }
}

/// Clear in-memory thread caches, history sync state, and legacy root caches under `data_dir`.
fn clear_thread_and_legacy_caches_in(data_dir: &std::path::Path) {
    if let Ok(mut kt) = KNOWN_THREADS.lock() {
        kt.clear();
    }
    crate::history_sync::reset_for_account_switch();
    crate::account_manager::remove_legacy_shared_caches_in(data_dir);
}

/// Clear in-memory thread caches, history sync state, legacy root caches, and poll cursors.
async fn reset_poll_and_thread_caches(
    poll_state: &tokio::sync::Mutex<crate::chat::PollState>,
    ctrl_poll_state: &tokio::sync::Mutex<crate::call::CtrlPollState>,
) {
    clear_thread_and_legacy_caches_in(std::path::Path::new("."));
    bump_poll_reset_epoch();
    {
        let mut ps = poll_state.lock().await;
        *ps = crate::chat::PollState::default();
    }
    {
        let mut cps = ctrl_poll_state.lock().await;
        *cps = crate::call::CtrlPollState::default();
    }
}

/// Reset worker session state, cached thread lists, legacy root caches, and poll cursors.
async fn reset_worker_session_state(
    session: &tokio::sync::Mutex<Session>,
    poll_state: &tokio::sync::Mutex<crate::chat::PollState>,
    ctrl_poll_state: &tokio::sync::Mutex<crate::call::CtrlPollState>,
) {
    {
        let mut s = session.lock().await;
        s.logout();
    }
    reset_poll_and_thread_caches(poll_state, ctrl_poll_state).await;
}

/// Clear call session, caches, active identity, memory session, and disk credentials under
/// `data_dir`, then emit `GuiEvent::ForgotLockSignedOut` immediately without waiting on
/// 35-second HTTP long-poll mutexes.
#[allow(clippy::too_many_arguments)]
async fn forget_lock_and_sign_out_all_in(
    data_dir: &std::path::Path,
    current_qr_task: &mut Option<tokio::task::JoinHandle<()>>,
    current_password_task: &mut Option<tokio::task::JoinHandle<()>>,
    call_bridge: &crate::call::CallBridge,
    session: &tokio::sync::Mutex<Session>,
    poll_state: &std::sync::Arc<tokio::sync::Mutex<crate::chat::PollState>>,
    ctrl_poll_state: &std::sync::Arc<tokio::sync::Mutex<crate::call::CtrlPollState>>,
    gui_tx: &GuiTx,
    egui_ctx: &egui::Context,
) {
    QR_LOGIN_ACTIVE.store(false, std::sync::atomic::Ordering::SeqCst);
    abort_pending_login_tasks(current_qr_task, current_password_task);
    clear_thread_and_legacy_caches_in(data_dir);
    call_bridge.end_call();
    crate::account_manager::set_active_uin("");
    {
        let mut s = session.lock().await;
        s.logout();
    }
    let _ = crate::account_manager::wipe_all_saved_session_credentials_in(data_dir);
    crate::background_accounts::request_reconcile();

    let reset_epoch = bump_poll_reset_epoch();
    let poll_cleared = if let Ok(mut ps) = poll_state.try_lock() {
        *ps = crate::chat::PollState::default();
        true
    } else {
        false
    };
    let ctrl_cleared = if let Ok(mut cps) = ctrl_poll_state.try_lock() {
        *cps = crate::call::CtrlPollState::default();
        true
    } else {
        false
    };
    if !poll_cleared || !ctrl_cleared {
        let poll_clone = std::sync::Arc::clone(poll_state);
        let ctrl_clone = std::sync::Arc::clone(ctrl_poll_state);
        tokio::spawn(async move {
            if !poll_cleared {
                let mut ps = poll_clone.lock().await;
                if current_poll_reset_epoch() == reset_epoch {
                    *ps = crate::chat::PollState::default();
                }
            }
            if !ctrl_cleared {
                let mut cps = ctrl_clone.lock().await;
                if current_poll_reset_epoch() == reset_epoch {
                    *cps = crate::call::CtrlPollState::default();
                }
            }
        });
    }

    let _ = gui_tx.send(GuiEvent::ForgotLockSignedOut);
    egui_ctx.request_repaint();
}

/// Clear active call, caches, identity, in-memory session, and disk credentials, then emit
/// `GuiEvent::ForgotLockSignedOut` without blocking behind long-poll mutexes.
#[allow(clippy::too_many_arguments)]
async fn forget_lock_and_sign_out_all(
    current_qr_task: &mut Option<tokio::task::JoinHandle<()>>,
    current_password_task: &mut Option<tokio::task::JoinHandle<()>>,
    call_bridge: &crate::call::CallBridge,
    session: &tokio::sync::Mutex<Session>,
    poll_state: &std::sync::Arc<tokio::sync::Mutex<crate::chat::PollState>>,
    ctrl_poll_state: &std::sync::Arc<tokio::sync::Mutex<crate::call::CtrlPollState>>,
    gui_tx: &GuiTx,
    egui_ctx: &egui::Context,
) {
    forget_lock_and_sign_out_all_in(
        std::path::Path::new("."),
        current_qr_task,
        current_password_task,
        call_bridge,
        session,
        poll_state,
        ctrl_poll_state,
        gui_tx,
        egui_ctx,
    )
    .await;
}

#[cfg(windows)]
pub enum SettingsRequest {
    Save(String),
    Flush,
}

#[cfg(windows)]
static SETTINGS_TX: std::sync::OnceLock<std::sync::mpsc::Sender<SettingsRequest>> =
    std::sync::OnceLock::new();

#[cfg(windows)]
pub fn save_app_settings_with(
    slot: &std::sync::OnceLock<std::sync::mpsc::Sender<SettingsRequest>>,
    json: String,
    fallback_path: &std::path::Path,
) {
    let mut unsent_json = Some(json);
    if let Some(tx) = slot.get() {
        if let Some(payload) = unsent_json.take() {
            match tx.send(SettingsRequest::Save(payload)) {
                Ok(()) => return,
                Err(std::sync::mpsc::SendError(SettingsRequest::Save(returned))) => {
                    unsent_json = Some(returned);
                }
                Err(_) => {}
            }
        }
    }
    if let Some(payload) = unsent_json {
        if let Err(err) = crate::data_dir::write_private_atomic(fallback_path, payload.as_bytes()) {
            crate::logger::log_error("gui::save_app_settings", &err.to_string());
        }
    }
}

/// Queue a complete settings snapshot for ordered persistence on Windows.
#[cfg(windows)]
pub(super) fn save_app_settings(json: String) {
    save_app_settings_with(&SETTINGS_TX, json, std::path::Path::new("app_settings.json"));
}

#[cfg(windows)]
pub fn flush_app_settings_with(
    slot: &std::sync::OnceLock<std::sync::mpsc::Sender<SettingsRequest>>,
) -> bool {
    slot.get()
        .is_some_and(|tx| tx.send(SettingsRequest::Flush).is_ok())
}

/// Request an acknowledgment after the settings writer drains its queued saves.
#[cfg(windows)]
pub(super) fn flush_app_settings() -> bool {
    flush_app_settings_with(&SETTINGS_TX)
}

#[cfg(windows)]
pub fn write_app_settings(
    requests: std::sync::mpsc::Receiver<SettingsRequest>,
    gui_tx: GuiTx,
    path: &std::path::Path,
) {
    for request in requests {
        match request {
            SettingsRequest::Save(json) => {
                if crate::data_dir::write_private_atomic(path, json.as_bytes()).is_err() {
                    crate::logger::log_error("gui::save_app_settings", "Could not persist settings");
                    let _ = gui_tx.send(GuiEvent::SettingsSaveFailed);
                }
            }
            SettingsRequest::Flush => {
                let _ = gui_tx.send(GuiEvent::SettingsFlushed);
                break;
            }
        }
    }
}

#[cfg(windows)]
pub fn start_settings_writer_with(
    slot: &std::sync::OnceLock<std::sync::mpsc::Sender<SettingsRequest>>,
    gui_tx: &GuiTx,
    path: std::path::PathBuf,
) {
    if slot.get().is_some() {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let writer_tx = gui_tx.clone();
    match std::thread::Builder::new()
        .name("zalo-settings".into())
        .spawn(move || write_app_settings(rx, writer_tx, &path))
    {
        Ok(_) => {
            let _ = slot.set(tx);
        }
        Err(err) => {
            crate::logger::log_error("gui::start_settings_writer", &err.to_string());
            let _ = gui_tx.send(GuiEvent::SettingsSaveFailed);
        }
    }
}

/// Start the Windows settings writer once at GUI startup; subsequent calls are no-ops.
#[cfg(windows)]
pub(super) fn start_settings_writer(gui_tx: &GuiTx) {
    start_settings_writer_with(
        &SETTINGS_TX,
        gui_tx,
        std::path::PathBuf::from("app_settings.json"),
    );
}

/// Resolve the logged-in account's Zalo PC SQLCipher DB key (`dkey` from `getLoginInfo`),
/// refreshing `getLoginInfo` once if an older saved `session.json` predates `dkey` storage.
async fn resolve_zalo_db_keys(
    session: &std::sync::Arc<tokio::sync::Mutex<Session>>,
) -> Vec<String> {
    let mut snap = session.lock().await.clone();
    let Some(ref li) = snap.login else {
        return Vec::new();
    };
    let mut keys = Vec::new();
    let mut dkey = li.dkey.trim().to_string();
    let uin = li.uin.trim().to_string();
    if dkey.is_empty() {
        if let Ok(info) = crate::login::get_login_info(&snap).await {
            if let Some(cfg) = info.get("data").filter(|v| v.is_object()) {
                crate::login::apply_login_config(&mut snap, cfg);
                if let Some(fresh_dkey) = snap
                    .login
                    .as_ref()
                    .map(|l| l.dkey.trim().to_string())
                    .filter(|s| !s.is_empty())
                {
                    dkey = fresh_dkey.clone();
                    let mut sl = session.lock().await;
                    if let Some(ref mut cur) = sl.login {
                        if cur.uin == uin {
                            cur.dkey = fresh_dkey;
                            let _ = sl.save_to_file("session.json");
                        }
                    }
                }
            }
        }
    }
    if !dkey.is_empty() {
        keys.push(dkey);
    }
    if !uin.is_empty() && !keys.iter().any(|k| k == &uin) {
        keys.push(uin);
    }
    keys
}

pub(super) fn spawn_session_worker(session: Session, gui_tx: GuiTx, egui_ctx: egui::Context) {
    let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel::<WorkerCmd>();
    let _ = WORKER_TX.set(cmd_tx);
    #[cfg(windows)]
    start_settings_writer(&gui_tx);

    let session = std::sync::Arc::new(tokio::sync::Mutex::new(session));
    let poll_state =
        std::sync::Arc::new(tokio::sync::Mutex::new(crate::chat::PollState::default()));
    let ctrl_poll_state = std::sync::Arc::new(tokio::sync::Mutex::new(
        crate::call::CtrlPollState::default(),
    ));

    let gui_tx_spawn_err = gui_tx.clone();
    if let Err(err) = std::thread::Builder::new()
        .name("zalo-worker".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(err) => {
                    let _ = gui_tx.send(GuiEvent::StatusUpdate(format!(
                        "Không thể khởi tạo runtime nền: {err}"
                    )));
                    return;
                }
            };

            rt.block_on(async move {
                {
                    let s = session.lock().await.clone();
                    if let Some(li) = s.login.as_ref() {
                        if !li.uin.is_empty() {
                            crate::account_manager::set_active_uin(&li.uin);
                            let loaded_ps = crate::chat::PollState::load_for(&li.uin);
                            *poll_state.lock().await = loaded_ps;
                        }
                    }
                    let _ = crate::login::get_server_info(&s).await;
                }
                // Message poll timer (HTTP `lp_chat` fallback). Match Zalo PC native behavior:
                // when the real-time `zpw_ws` WebSocket is connected & authenticated, let WS
                // carry live/offline pushes instead of hammering HTTP `lp_chat` every 1.2 s.
                tokio::spawn(async {
                    let mut tick = tokio::time::interval(Duration::from_millis(1200));
                    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                    loop {
                        tick.tick().await;
                        if crate::socket::is_connected() {
                            continue;
                        }
                        let known_threads =
                            KNOWN_THREADS.lock().map(|k| k.clone()).unwrap_or_default();
                        if let Some(tx) = WORKER_TX.get() {
                            let _ = tx.send(WorkerCmd::PollMessages { known_threads });
                        }
                    }
                });

                // Scheduled messages worker (#38) + optional HTTP REST API server (#35)
                if let Ok(port_str) = std::env::var("CTDOZLITE_API_PORT") {
                    if let Ok(port) = port_str.parse::<u16>() {
                        if port > 0 {
                            let s_api = session.clone();
                            tokio::spawn(async move {
                                let _ = crate::api_mcp::run_local_http_server(
                                    s_api,
                                    port,
                                    String::new(),
                                )
                                .await;
                            });
                        }
                    }
                }
                {
                    let s_sched = session.clone();
                    let gui_tx_sched = gui_tx.clone();
                    let ctx_sched = egui_ctx.clone();
                    tokio::spawn(async move {
                        let mut tick = tokio::time::interval(Duration::from_secs(2));
                        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                        let mut recovered_dbs = std::collections::HashSet::<String>::new();
                        loop {
                            tick.tick().await;
                            let cur_uin = crate::account_manager::active_uin();
                            if cur_uin.is_empty() {
                                continue;
                            }
                            let db_path = crate::store::db_path_for_account(&cur_uin);
                            if recovered_dbs.insert(db_path.clone())
                                && crate::scheduler::recover_stale_sending_messages(&db_path)
                                    .unwrap_or(0)
                                    > 0
                            {
                                let _ = gui_tx_sched.send(GuiEvent::ScheduledListUpdated);
                                ctx_sched.request_repaint();
                            }
                            let now_ts = crate::login::unix_now() as i64;
                            let due = crate::scheduler::claim_due_scheduled_messages(
                                &db_path,
                                now_ts,
                            )
                            .unwrap_or_default();
                            if due.is_empty() {
                                continue;
                            }
                            let s = s_sched.lock().await.clone();
                            if s.login.is_none() || !session_matches_active(&s) {
                                for item in due {
                                    let _ = crate::scheduler::mark_scheduled_failed(
                                        &db_path,
                                        item.id,
                                        "Chưa đăng nhập phiên Zalo",
                                    );
                                }
                                let _ = gui_tx_sched.send(GuiEvent::ScheduledListUpdated);
                                ctx_sched.request_repaint();
                                continue;
                            }
                            for item in due {
                                let client_id = crate::chat::next_client_message_id();
                                let send_res = if item.is_group {
                                    crate::chat::send_group_message_with_client_id(&s, &item.thread_id, &item.text, client_id)
                                        .await
                                } else {
                                    crate::chat::send_message_with_client_id(&s, &item.thread_id, &item.text, client_id).await
                                };
                                match send_res {
                                    Ok(resp) => {
                                        if let Some(code) = resp_error_code(&resp) {
                                            let _ = crate::scheduler::mark_scheduled_failed(
                                                &db_path,
                                                item.id,
                                                &format!("Mã lỗi Zalo {code}"),
                                            );
                                        } else {
                                            let msg_id = extract_msg_id(&resp);
                                            let _ = crate::scheduler::mark_scheduled_sent(
                                                &db_path,
                                                item.id,
                                            );
                                            let _ = gui_tx_sched.send(GuiEvent::MessageSent {
                                                account_uin: cur_uin.clone(),
                                                client_message_id: client_id.to_string(),
                                                thread_id: item.thread_id.clone(),
                                                text: item.text.clone(),
                                                mentions: Vec::new(),
                                                msg_id,
                                                op_id: 0,
                                                draft_revision: None,
                                            });
                                        }
                                    }
                                    Err(e) => {
                                        let _ = crate::scheduler::mark_scheduled_failed(
                                            &db_path,
                                            item.id,
                                            &e.to_string(),
                                        );
                                    }
                                }
                            }
                            let _ = gui_tx_sched.send(GuiEvent::ScheduledListUpdated);
                            ctx_sched.request_repaint();
                        }
                    });
                }
                {
                    // Vanish sweep (tin nhắn tự xoá local-only): nhịp tick 2s riêng.
                    // RẺ: early-return ngay khi `VANISH_THREADS` rỗng (cache memory, không
                    // query DB mỗi tick). Chỉ thread có vanish mới đọc SQLite + gửi event.
                    let gui_tx_vanish = gui_tx.clone();
                    let ctx_vanish = egui_ctx.clone();
                    tokio::spawn(async move {
                        let mut tick = tokio::time::interval(Duration::from_secs(2));
                        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                        loop {
                            tick.tick().await;
                            let cur_uin = crate::account_manager::active_uin();
                            if cur_uin.is_empty() {
                                continue;
                            }
                            let watch: Vec<String> = VANISH_THREADS
                                .lock()
                                .map(|v| v.clone())
                                .unwrap_or_default();
                            if watch.is_empty() {
                                continue;
                            }
                            let db_path = crate::store::db_path_for_account(&cur_uin);
                            let now_ms = crate::login::unix_now().saturating_mul(1000);
                            let swept: Vec<(String, Vec<String>)> =
                                tokio::task::spawn_blocking(move || {
                                    let mut out = Vec::new();
                                    let Ok(store) =
                                        crate::store::MessageStore::open(&db_path)
                                    else {
                                        return out;
                                    };
                                    for tid in watch {
                                        let Ok(msgs) = store.messages_for(&tid, 500) else {
                                            continue;
                                        };
                                        if msgs.is_empty() {
                                            continue;
                                        }
                                        let Some((dur, start)) =
                                            store.load_thread_vanish(&tid)
                                        else {
                                            continue;
                                        };
                                        let setting = crate::chat::VanishSetting {
                                            duration_sec: dur,
                                            started_at_sec: start,
                                        };
                                        let dur_ms = dur.saturating_mul(1000);
                                        let start_ms = start.saturating_mul(1000);
                                        let mut expired_ids = Vec::new();
                                        for sm in msgs {
                                            // Tombstone đã persist (text + marker): bỏ qua,
                                            // không gửi event lại mỗi 2s (#1908).
                                            if sm.text.trim()
                                                == crate::chat::VANISH_EXPIRED_TEXT
                                                || sm.raw_json.trim()
                                                    == crate::store::VANISH_TOMBSTONE_JSON
                                            {
                                                continue;
                                            }
                                            let ts =
                                                crate::clock::normalize_ts_ms(sm.ts);
                                            if ts < start_ms {
                                                continue;
                                            }
                                            if now_ms.saturating_sub(ts) >= dur_ms
                                                && setting.is_expired(ts, now_ms)
                                            {
                                                expired_ids.push(sm.msg_id.clone());
                                            }
                                        }
                                        if !expired_ids.is_empty() {
                                            out.push((tid, expired_ids));
                                        }
                                    }
                                    out
                                })
                                .await
                                .unwrap_or_default();
                            if swept.is_empty() {
                                continue;
                            }
                            for (tid, ids) in swept {
                                let _ = gui_tx_vanish.send(GuiEvent::VanishExpired {
                                    thread_id: tid,
                                    expired_ids: ids,
                                });
                            }
                            ctx_vanish.request_repaint();
                        }
                    });
                }
                {
                    // Reminder tick (WaveA1): ké nhịp 2s của vanish sweep — claim
                    // message_reminders tới hạn qua mọi DB acc rồi bắn ReminderDue 1 lần.
                    // Không early-return theo VANISH_THREADS (reminder độc lập vanish).
                    let gui_tx_rem = gui_tx.clone();
                    let ctx_rem = egui_ctx.clone();
                    tokio::spawn(async move {
                        let mut tick = tokio::time::interval(Duration::from_secs(2));
                        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                        loop {
                            tick.tick().await;
                            let cur_uin = crate::account_manager::active_uin();
                            if cur_uin.is_empty() {
                                continue;
                            }
                            let now_sec = crate::login::unix_now() as i64;
                            let due: Vec<crate::store::ReminderItem> =
                                tokio::task::spawn_blocking(move || {
                                    let mut out = Vec::new();
                                    let db = crate::store::db_path_for_account(&cur_uin);
                                    if let Ok(mut store) = crate::store::MessageStore::open(&db) {
                                        out.extend(store.claim_due_reminders(now_sec));
                                    }
                                    out.sort_by_key(|r| r.due_at);
                                    out
                                })
                                .await
                                .unwrap_or_default();
                            if due.is_empty() {
                                continue;
                            }
                            let _ = gui_tx_rem.send(GuiEvent::ReminderDue(due));
                            ctx_rem.request_repaint();
                        }
                    });
                }
                {
                    // Script per-thread trigger on_interval: nhịp 60s, chỉ DB acc đang dùng.
                    // RẺ: mở DB 1 lần/tick, chỉ chạy script tới hạn; outbox drain qua SendMessage.
                    let gui_tx_script = gui_tx.clone();
                    let ctx_script = egui_ctx.clone();
                    tokio::spawn(async move {
                        let mut tick = tokio::time::interval(Duration::from_secs(60));
                        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                        loop {
                            tick.tick().await;
                            let login_uin = crate::account_manager::active_uin();
                            if login_uin.is_empty() {
                                continue;
                            }
                            let now_sec = crate::login::unix_now();
                            let due: Vec<(
                                String,
                                String,
                                Vec<crate::chat::Thread>,
                                Vec<crate::thread_script::ThreadScript>,
                            )> = tokio::task::spawn_blocking({
                                let login_uin = login_uin.clone();
                                move || {
                                    let mut out = Vec::new();
                                    // DB của acc đang dùng (per-acc path).
                                    let db = crate::store::db_path_for_account(&login_uin);
                                    {
                                        let store = match crate::store::MessageStore::open(&db) {
                                            Ok(s) => s,
                                            Err(_) => return out,
                                        };
                                        let enabled = store.all_enabled_scripts();
                                        if enabled.is_empty() {
                                            return out;
                                        }
                                        // RAM snapshot threads từ cache disk (không block UI).
                                        let threads = crate::chat::load_threads_cache_for(&login_uin);
                                        // Gom theo thread: chỉ script interval + tới hạn.
                                        let mut by_thread: std::collections::HashMap<
                                            String,
                                            Vec<crate::thread_script::ThreadScript>,
                                        > = std::collections::HashMap::new();
                                        for s in enabled {
                                            if let crate::thread_script::TriggerKind::OnInterval(
                                                every,
                                            ) = crate::thread_script::parse_trigger(
                                                &s.trigger,
                                                &s.trigger_arg,
                                            ) {
                                                let last: i64 = store
                                                    .thread_kv_get(
                                                        &s.thread_id,
                                                        &crate::thread_script::last_run_key(s.id),
                                                    )
                                                    .and_then(|v| v.parse().ok())
                                                    .unwrap_or(0);
                                                if crate::thread_script::interval_due(
                                                    last, every, now_sec,
                                                ) {
                                                    by_thread
                                                        .entry(s.thread_id.clone())
                                                        .or_default()
                                                        .push(s);
                                                }
                                            }
                                        }
                                        for (tid, scripts) in by_thread {
                                            out.push((db.clone(), tid, threads.clone(), scripts));
                                        }
                                    }
                                    out
                                }
                            })
                            .await
                            .unwrap_or_default();
                            for (db, tid, snapshot, scripts) in due {
                                let ev = crate::thread_script::ScriptEvent::interval();
                                for s in &scripts {
                                    match crate::thread_script::run_script(
                                        &db, &snapshot, &tid, s, &ev,
                                    ) {
                                        Ok(res) => {
                                            for o in res.outbox {
                                                if let Some(wtx) = WORKER_TX.get() {
                                                    let is_group = snapshot
                                                        .iter()
                                                        .find(|t| t.id == o.thread_id)
                                                        .map(|t| t.is_group)
                                                        .unwrap_or(false);
                                                    let _ = wtx.send(WorkerCmd::SendMessage {
                                                        account_uin: login_uin.clone(),
                                                        to_id: o.thread_id.clone(),
                                                        text: o.text.clone(),
                                                        mentions: Vec::new(),
                                                        is_group,
                                                        op_id: 0,
                                                        draft_revision: None,
                                                    });
                                                }
                                            }
                                            for t in res.toasts {
                                                let _ = gui_tx_script.send(
                                                    GuiEvent::ScriptToast {
                                                        thread_id: tid.clone(),
                                                        message: t,
                                                    },
                                                );
                                            }
                                            let _ = gui_tx_script.send(
                                                GuiEvent::ScriptLogsUpdated { thread_id: tid.clone() },
                                            );
                                            ctx_script.request_repaint();
                                        }
                                        Err(e) => {
                                            crate::thread_script::persist_error_log(
                                                &db,
                                                &tid,
                                                &s.name,
                                                &e.to_string(),
                                            );
                                            let _ = gui_tx_script.send(
                                                GuiEvent::ScriptLogsUpdated { thread_id: tid.clone() },
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    });
                }
                {
                    let s_kw = session.clone();
                    let gui_tx_kw = gui_tx.clone();
                    let ctx_kw = egui_ctx.clone();
                    tokio::spawn(async move {
                        let s = s_kw.lock().await.clone();
                        if s.login.is_some() {
                            if let Some(tx) = WORKER_TX.get() {
                                let _ = tx.send(WorkerCmd::RefreshThreads);
                            }
                            if let Ok(kws) = crate::chat::fetch_sticker_suggest_keywords(&s).await {
                                if !kws.is_empty() {
                                    let _ = gui_tx_kw
                                        .send(GuiEvent::StickerSuggestKeywordsLoaded(kws));
                                    ctx_kw.request_repaint();
                                }
                            }
                        }
                    });
                }

                let call_bridge = std::sync::Arc::new(crate::call::CallBridge::spawn(
                    session.clone(),
                    gui_tx.clone(),
                    egui_ctx.clone(),
                ));

                // 1) Real-time `zpw_ws` WebSocket loop for instant chat messages + VoIP events
                {
                    let s_ws = session.clone();
                    let cb = call_bridge.clone();
                    let gui_tx_ws = gui_tx.clone();
                    let ctx_ws = egui_ctx.clone();
                    tokio::spawn(async move {
                        let mut ws_rx: Option<
                            tokio::sync::mpsc::UnboundedReceiver<crate::socket::WsEvent>,
                        > = None;
                        let mut ws_sek = String::new();
                        let mut ws_uin = String::new();
                        let mut ws_authed_count = 0u64;
                        let mut last_reconnect_refresh_ts = 0i64;
                        let mut last_overflow_sync_ts = 0i64;
                        loop {
                            let s_snap = s_ws.lock().await.clone();
                            if s_snap.login.is_some() {
                                let cur_sek = s_snap.effective_zpw_sek().unwrap_or_default();
                                let cur_uin = s_snap
                                    .login
                                    .as_ref()
                                    .map(|l| l.uin.as_str())
                                    .unwrap_or_default()
                                    .to_string();
                                if !cur_sek.is_empty()
                                    && (ws_rx.is_none() || ws_sek != cur_sek || ws_uin != cur_uin)
                                {
                                    if ws_uin != cur_uin {
                                        ws_authed_count = 0;
                                        last_reconnect_refresh_ts = 0;
                                        last_overflow_sync_ts = 0;
                                    }
                                    ws_sek = cur_sek;
                                    ws_uin = cur_uin;
                                    crate::chat::set_file_done_listener_active(true);
                                    ws_rx = Some(crate::socket::spawn(s_snap.clone()));
                                }
                                if let Some(rx) = ws_rx.as_mut() {
                                    match tokio::time::timeout(
                                        Duration::from_millis(1500),
                                        rx.recv(),
                                    )
                                    .await
                                    {
                                        Ok(Some(ev)) => {
                                            if ev.cmd == crate::socket::CMD_AUTHEN
                                                && session_matches_active(&s_snap)
                                            {
                                                ws_authed_count = ws_authed_count.saturating_add(1);
                                                let now_ts = crate::login::unix_now();
                                                if ws_authed_count > 1
                                                    && now_ts.saturating_sub(last_reconnect_refresh_ts) >= 60
                                                {
                                                    last_reconnect_refresh_ts = now_ts;
                                                    if let Some(wtx) = WORKER_TX.get() {
                                                        let _ = wtx.send(WorkerCmd::RefreshThreads);
                                                    }
                                                }
                                            }
                                            let overflow_msg_queues: Vec<String> =
                                                crate::socket::extract_overflow_queues(&ev.payload)
                                                    .into_iter()
                                                    .filter(|q| {
                                                        q.starts_with("510_")
                                                            || q.starts_with("511_")
                                                            || q.starts_with("513_")
                                                            || q.starts_with("514_")
                                                            || q.starts_with("515_")
                                                            || q.starts_with("517_")
                                                            || q.starts_with("518_")
                                                    })
                                                    .collect();
                                            if !overflow_msg_queues.is_empty()
                                                && session_matches_active(&s_snap)
                                            {
                                                let now_ts = crate::login::unix_now();
                                                if now_ts.saturating_sub(last_overflow_sync_ts) >= 300 {
                                                    last_overflow_sync_ts = now_ts;
                                                    crate::logger::log_sync(&format!(
                                                        "WS queue overflow detected ({}) -> triggering Cloud/Group catch-up",
                                                        overflow_msg_queues.join(",")
                                                    ));
                                                    let cached =
                                                        crate::chat::load_threads_cache_for(&ws_uin);
                                                    if let Some(wtx) = WORKER_TX.get() {
                                                        let _ = wtx.send(
                                                            WorkerCmd::SyncPhoneMessages {
                                                                threads: cached,
                                                                mode: crate::history_sync::PhoneSyncMode::BackgroundServerOnly,
                                                            },
                                                        );
                                                    }
                                                    let note = crate::i18n::tr(
                                                        "🔄 Hàng đợi ngoại tuyến đầy sau thời gian dài đóng app — Nhóm/Cloud đang tự cập nhật; bấm Đồng bộ nếu cần kéo thêm tin nhắn 1-1 cũ từ điện thoại.",
                                                        "🔄 Offline queue overflowed while closed — Groups/Cloud are auto-updating; click Sync to pull older 1-1 messages from your phone.",
                                                    )
                                                    .to_string();
                                                    let _ = gui_tx_ws
                                                        .send(GuiEvent::StatusToast(note));
                                                    ctx_ws.request_repaint();
                                                }
                                            }
                                            crate::reactions::trace_ws_payload(
                                                ev.cmd,
                                                ev.sub_cmd,
                                                &ev.payload,
                                            );
                                            let mut data_node = ev
                                                .payload
                                                .get("data")
                                                .unwrap_or(&ev.payload);
                                            if let Some(inner) = data_node
                                                .get("data")
                                                .filter(|v| v.is_object() && v.get("controls").is_some())
                                            {
                                                data_node = inner;
                                            }
                                            for voip_ev in
                                                crate::call::extract_voip_controls(data_node)
                                            {
                                                cb.handle_control_event(voip_ev);
                                            }
                                            crate::chat::dispatch_file_done_controls(data_node);
                                            let mute_evs = crate::chat::extract_mute_controls(
                                                data_node,
                                                crate::login::unix_now() as i64,
                                            );
                                            if !mute_evs.is_empty() {
                                                let _ = gui_tx_ws
                                                    .send(GuiEvent::MuteEventsReceived(mute_evs));
                                                ctx_ws.request_repaint();
                                            }
                                            let (typing_evs, seen_evs) =
                                                crate::chat::extract_typing_and_seen_controls(data_node);
                                            if !typing_evs.is_empty() {
                                                let _ = gui_tx_ws.send(GuiEvent::TypingEventsReceived(typing_evs));
                                                ctx_ws.request_repaint();
                                            }
                                            if !seen_evs.is_empty() {
                                                let _ = gui_tx_ws.send(GuiEvent::SeenEventsReceived(seen_evs));
                                                ctx_ws.request_repaint();
                                            }
                                            let react_evs =
                                                crate::reactions::parse_reaction_events(data_node);
                                            if !react_evs.is_empty() {
                                                let _ = gui_tx_ws
                                                    .send(GuiEvent::ReactionEventsReceived(react_evs));
                                                ctx_ws.request_repaint();
                                            }

                                            let sync_evs =
                                                crate::chat::extract_mobile_sync_controls(data_node);
                                            if !sync_evs.is_empty() {
                                                let s_sync = s_snap.clone();
                                                let gui_tx_sync = gui_tx_ws.clone();
                                                let ctx_sync = ctx_ws.clone();
                                                tokio::spawn(async move {
                                                    handle_mobile_sync_controls(
                                                        sync_evs,
                                                        s_sync,
                                                        gui_tx_sync,
                                                        ctx_sync,
                                                        true,
                                                    )
                                                    .await;
                                                });
                                            }
                                            if ev.is_chat_ish() {
                                                let mut ws_threads = Vec::new();
                                                if let Some(li) = s_snap.login.as_ref() {
                                                    if !li.send2me_id.is_empty() {
                                                        ws_threads.push(Thread {
                                                            presentation: crate::chat::SidebarPresentation {
                                                                is_cloud: true,
                                                                pinned: true,
                                                                is_oa: Some(false),
                                                                ..Default::default()
                                                            },
                                                            unread: Default::default(),
                                                            id: li.send2me_id.clone(),
                                                            name: "Cloud của tôi (Lưu trữ)"
                                                                .into(),
                                                            preview: String::new(),
                                                            time: String::new(),
                                                            avatar: None,
                                                            is_group: false,
                                                            messages: Vec::new(),
                                                            vanish: None,
                                                        });
                                                    }
                                                }
                                                if let Ok(known) = KNOWN_THREADS.lock() {
                                                    for (id, name, is_group) in known.iter() {
                                                        if !ws_threads.iter().any(|t| &t.id == id) {
                                                            ws_threads.push(Thread {
                                                                presentation: Default::default(),
                                                                unread: Default::default(),
                                                                id: id.clone(),
                                                                name: name.clone(),
                                                                preview: String::new(),
                                                                time: String::new(),
                                                                avatar: None,
                                                                is_group: *is_group,
                                                                messages: Vec::new(),
                                                                vanish: None,
                                                            });
                                                        }
                                                    }
                                                }
                                                crate::chat::merge_previews(
                                                    &mut ws_threads,
                                                    &ev.payload,
                                                );
                                                ws_threads.retain(|t| !t.messages.is_empty());
                                                if !ws_threads.is_empty() && session_matches_active(&s_snap) {
                                                    let _ = gui_tx_ws.send(
                                                        GuiEvent::LiveThreadsUpdated(ws_threads.clone()),
                                                    );
                                                    ctx_ws.request_repaint();
                                                    if !ws_uin.is_empty() {
                                                        let db_path =
                                                            crate::store::db_path_for_account(&ws_uin);
                                                        let to_persist = ws_threads.clone();
                                                        tokio::task::spawn_blocking(move || {
                                                            if let Ok(mut store) =
                                                                crate::store::MessageStore::open(&db_path)
                                                            {
                                                                let _ = store
                                                                    .conn
                                                                    .busy_timeout(Duration::from_secs(5));
                                                                let _ = crate::store::persist_received_messages(
                                                                    &mut store,
                                                                    &to_persist,
                                                                );
                                                            }
                                                        });
                                                    }
                                                    let needs_resolve = ws_threads.iter().any(|t| {
                                                        !t.presentation.contact_name
                                                            && (t.name.is_empty()
                                                                || crate::chat::is_placeholder_thread_name(&t.name, &t.id)
                                                                || crate::chat::is_generic_thread_name(&t.name))
                                                    });
                                                    if needs_resolve {
                                                        let s_bg = s_snap.clone();
                                                        let gui_tx_bg = gui_tx_ws.clone();
                                                        let ctx_bg = ctx_ws.clone();
                                                        tokio::spawn(async move {
                                                            let mut resolved = ws_threads;
                                                            crate::chat::resolve_thread_names(
                                                                &s_bg,
                                                                &mut resolved,
                                                            )
                                                            .await;
                                                            if session_matches_active(&s_bg) {
                                                                let _ = gui_tx_bg.send(
                                                                    GuiEvent::ThreadsUpdated(resolved),
                                                                );
                                                                ctx_bg.request_repaint();
                                                            }
                                                        });
                                                    }
                                                }
                                            }
                                        }
                                        Ok(None) => {
                                            ws_rx = None;
                                            tokio::time::sleep(Duration::from_secs(2)).await;
                                        }
                                        Err(_) => {}
                                    }
                                } else {
                                    tokio::time::sleep(Duration::from_secs(2)).await;
                                }
                            } else {
                                ws_rx = None;
                                ws_sek.clear();
                                ws_uin.clear();
                                ws_authed_count = 0;
                                last_reconnect_refresh_ts = 0;
                                last_overflow_sync_ts = 0;
                                tokio::time::sleep(Duration::from_secs(3)).await;
                            }
                        }
                    });
                }

                // 2) Background HTTP long-poll fallback for VoIP & mute control events (`lp_control`)
                {
                    let s_ctrl = session.clone();
                    let cps = ctrl_poll_state.clone();
                    let cb = call_bridge.clone();
                    let gui_tx_ctrl = gui_tx.clone();
                    let ctx_ctrl = egui_ctx.clone();
                    tokio::spawn(async move {
                        crate::chat::set_file_done_listener_active(true);
                        let mut last_ctrl_uin = String::new();
                        let mut last_ctrl_epoch = current_poll_reset_epoch();
                        loop {
                            let cur_epoch = current_poll_reset_epoch();
                            if cur_epoch != last_ctrl_epoch {
                                last_ctrl_epoch = cur_epoch;
                                last_ctrl_uin.clear();
                            }
                            let s_snap = s_ctrl.lock().await.clone();
                            if s_snap.login.is_some() {
                                let cur_uin = s_snap
                                    .login
                                    .as_ref()
                                    .map(|l| l.uin.as_str())
                                    .unwrap_or_default()
                                    .to_string();
                                if cur_uin != last_ctrl_uin {
                                    last_ctrl_uin = cur_uin;
                                    *cps.lock().await = crate::call::CtrlPollState::default();
                                }
                                let ctrl_res = {
                                    let mut st = cps.lock().await;
                                    crate::call::poll_control_events(&s_snap, &mut st).await
                                };
                                if let Ok((events, mute_evs, typing_evs, seen_evs, sync_evs)) = ctrl_res {
                                    for ev in events {
                                        cb.handle_control_event(ev);
                                    }
                                    if !mute_evs.is_empty() && session_matches_active(&s_snap) {
                                        let _ = gui_tx_ctrl
                                            .send(GuiEvent::MuteEventsReceived(mute_evs));
                                        ctx_ctrl.request_repaint();
                                    }
                                    if !typing_evs.is_empty() && session_matches_active(&s_snap) {
                                        let _ = gui_tx_ctrl
                                            .send(GuiEvent::TypingEventsReceived(typing_evs));
                                        ctx_ctrl.request_repaint();
                                    }
                                    if !seen_evs.is_empty() && session_matches_active(&s_snap) {
                                        let _ = gui_tx_ctrl
                                            .send(GuiEvent::SeenEventsReceived(seen_evs));
                                        ctx_ctrl.request_repaint();
                                    }
                                    if !sync_evs.is_empty() && session_matches_active(&s_snap) {
                                        let s_sync = s_snap.clone();
                                        let gui_tx_sync = gui_tx_ctrl.clone();
                                        let ctx_sync = ctx_ctrl.clone();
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
                                } else {
                                    tokio::time::sleep(Duration::from_secs(5)).await;
                                }
                            } else {
                                last_ctrl_uin.clear();
                                *cps.lock().await = crate::call::CtrlPollState::default();
                                tokio::time::sleep(Duration::from_secs(3)).await;
                            }
                        }
                    });
                }

                // 3) Periodic GitHub Releases API update checker (polls every 30 minutes)
                {
                    let gui_tx_upd = gui_tx.clone();
                    let ctx_upd = egui_ctx.clone();
                    tokio::spawn(async move {
                        let mut ticker = tokio::time::interval(Duration::from_secs(30 * 60));
                        // First tick fires immediately; skip it because ZaloGuiApp::new already
                        // dispatches an initial CheckForUpdates on startup.
                        ticker.tick().await;
                        loop {
                            ticker.tick().await;
                            let res = super::updater_worker::fetch_github_latest_release().await;
                            let _ = gui_tx_upd.send(GuiEvent::UpdateCheckFinished {
                                result: res,
                                silent: true,
                            });
                            ctx_upd.request_repaint();
                        }
                    });
                }

                // Inactive accounts keep a passive socket so they still notify (multi-account).
                {
                    let gui_tx_bg = gui_tx.clone();
                    let ctx_bg = egui_ctx.clone();
                    let sink: crate::background_accounts::ActivitySink =
                        std::sync::Arc::new(move |activity| {
                            // A closed UI channel means the app is shutting down.
                            let _ = gui_tx_bg.send(GuiEvent::BackgroundAccountActivity(activity));
                            ctx_bg.request_repaint();
                        });
                    tokio::spawn(crate::background_accounts::supervise(session.clone(), sink));
                }

                {
                    let gui_tx_lock = gui_tx.clone();
                    let ctx_lock = egui_ctx.clone();
                    tokio::spawn(async move {
                        let mut tick = tokio::time::interval(Duration::from_secs(5));
                        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                        tick.tick().await;
                        let mut last_wall = crate::login::unix_now();
                        loop {
                            tick.tick().await;
                            let now_wall = crate::login::unix_now();
                            if let Some(jump_secs) =
                                crate::app_lock::classify_sleep_jump(last_wall, now_wall, true)
                            {
                                let _ = gui_tx_lock.send(GuiEvent::SystemWakeDetected { jump_secs });
                                ctx_lock.request_repaint();
                            } else if IDLE_LOCK_TIMEOUT_SECS
                                .load(std::sync::atomic::Ordering::Relaxed)
                                > 0
                            {
                                let _ = gui_tx_lock.send(GuiEvent::LockWatchdogTick);
                                ctx_lock.request_repaint();
                            }
                            last_wall = now_wall;
                        }
                    });
                }

                let mut current_qr_task: Option<tokio::task::JoinHandle<()>> = None;
                let mut current_password_task: Option<tokio::task::JoinHandle<()>> = None;

                let media_decode_sem = std::sync::Arc::new(tokio::sync::Semaphore::new(
                    crate::media_resources::ACTIVE_JOBS,
                ));
                let media_fetch_sem = std::sync::Arc::new(tokio::sync::Semaphore::new(16));
                let history_sync = HistorySyncState::new();
                let store_write_tx = spawn_store_writer_actor(
                    gui_tx.clone(),
                    egui_ctx.clone(),
                    std::sync::Arc::clone(&history_sync.wipe_gate),
                    std::sync::Arc::clone(&history_sync.wipe_gen),
                );
                while let Some(cmd) = cmd_rx.recv().await {
                    match cmd {
                        WorkerCmd::ReadNotificationAuthorization { request_id }
                        | WorkerCmd::RequestNotificationAuthorization { request_id } => {
                            let request = matches!(
                                cmd, WorkerCmd::RequestNotificationAuthorization { .. }
                            );
                            let tx = gui_tx.clone();
                            tokio::spawn(async move {
                                let result = if request {
                                    crate::native_notifications::request_if_user_action(true).await
                                } else {
                                    crate::native_notifications::status().await
                                };
                                // Closing the UI receiver is normal during shutdown.
                                let _ = tx.send(GuiEvent::NotificationAuthorization {
                                    request_id, result,
                                });
                            });
                        }
                        WorkerCmd::PersistThreads {
                            uin,
                            threads: threads_snapshot,
                        } => {
                            if uin.is_empty() || uin != crate::account_manager::active_uin() {
                                continue;
                            }
                            let _ = store_write_tx.send(StoreWriteOp::PersistThreads {
                                uin,
                                threads: threads_snapshot,
                                wipe_gen: history_sync.wipe_gen.load(std::sync::atomic::Ordering::SeqCst),
                            });
                        }
                        WorkerCmd::SaveDraft {
                            uin,
                            thread_id,
                            text,
                            reply_ref,
                            updated_at,
                        } => {
                            let _ = store_write_tx.send(StoreWriteOp::SaveDraft {
                                uin,
                                thread_id,
                                text,
                                reply_ref,
                                updated_at,
                                wipe_gen: history_sync.wipe_gen.load(std::sync::atomic::Ordering::SeqCst),
                            });
                        }
                        WorkerCmd::DeleteDraft { uin, thread_id } => {
                            let _ = store_write_tx.send(StoreWriteOp::DeleteDraft {
                                uin,
                                thread_id,
                                wipe_gen: history_sync.wipe_gen.load(std::sync::atomic::Ordering::SeqCst),
                            });
                        }
                        WorkerCmd::RefreshDraftsAndReminders { uin } => {
                            let _ = store_write_tx.send(StoreWriteOp::RefreshDraftsAndReminders {
                                uin,
                                wipe_gen: history_sync.wipe_gen.load(std::sync::atomic::Ordering::SeqCst),
                            });
                        }
                        WorkerCmd::SaveMessageEdit {
                            uin,
                            old_msg_id,
                            thread_id,
                            old_text,
                            edited_at,
                        } => {
                            let _ = store_write_tx.send(StoreWriteOp::SaveMessageEdit {
                                uin,
                                old_msg_id,
                                thread_id,
                                old_text,
                                edited_at,
                                wipe_gen: history_sync.wipe_gen.load(std::sync::atomic::Ordering::SeqCst),
                            });
                        }
                        WorkerCmd::LoadMessageEdits { uin, msg_id } => {
                            let _ = store_write_tx.send(StoreWriteOp::LoadMessageEdits {
                                uin,
                                msg_id,
                                wipe_gen: history_sync.wipe_gen.load(std::sync::atomic::Ordering::SeqCst),
                            });
                        }
                        WorkerCmd::MarkOutgoingRecalled {
                            uin,
                            thread_id,
                            msg_id,
                            ts,
                        } => {
                            let _ = store_write_tx.send(StoreWriteOp::MarkOutgoingRecalled {
                                uin,
                                thread_id,
                                msg_id,
                                ts,
                                wipe_gen: history_sync.wipe_gen.load(std::sync::atomic::Ordering::SeqCst),
                            });
                        }
                        WorkerCmd::MarkThreadRead {
                            uin,
                            thread_id,
                            msg_id,
                        } => {
                            let _ = store_write_tx.send(StoreWriteOp::MarkThreadRead {
                                uin,
                                thread_id,
                                msg_id,
                                wipe_gen: history_sync.wipe_gen.load(std::sync::atomic::Ordering::SeqCst),
                            });
                        }
                        WorkerCmd::DeleteLocalThread { uin, thread_id } => {
                            let _ = store_write_tx.send(StoreWriteOp::DeleteLocalThread {
                                uin,
                                thread_id,
                                wipe_gen: history_sync.wipe_gen.load(std::sync::atomic::Ordering::SeqCst),
                            });
                        }
                        WorkerCmd::SaveGroupNote {
                            uin,
                            thread_id,
                            draft,
                            updated_at,
                            en,
                        } => {
                            let _ = store_write_tx.send(StoreWriteOp::SaveGroupNote {
                                uin,
                                thread_id,
                                draft,
                                updated_at,
                                en,
                                wipe_gen: history_sync.wipe_gen.load(std::sync::atomic::Ordering::SeqCst),
                            });
                        }
                        WorkerCmd::AddGroupWatch {
                            uin,
                            thread_id,
                            keyword,
                            en,
                        } => {
                            let _ = store_write_tx.send(StoreWriteOp::AddGroupWatch {
                                uin,
                                thread_id,
                                keyword,
                                en,
                                wipe_gen: history_sync.wipe_gen.load(std::sync::atomic::Ordering::SeqCst),
                            });
                        }
                        WorkerCmd::RemoveGroupWatch {
                            uin,
                            thread_id,
                            keyword,
                        } => {
                            let _ = store_write_tx.send(StoreWriteOp::RemoveGroupWatch {
                                uin,
                                thread_id,
                                keyword,
                                wipe_gen: history_sync.wipe_gen.load(std::sync::atomic::Ordering::SeqCst),
                            });
                        }
                        WorkerCmd::LoadThreadVanish { uin, thread_id } => {
                            let _ = store_write_tx.send(StoreWriteOp::LoadThreadVanish {
                                uin,
                                thread_id,
                                wipe_gen: history_sync.wipe_gen.load(std::sync::atomic::Ordering::SeqCst),
                            });
                        }
                        WorkerCmd::SyncSavedItems {
                            uin,
                            claim_due,
                            mutation,
                        } => {
                            if uin.is_empty() || uin != crate::account_manager::active_uin() {
                                continue;
                            }
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            let wipe_gate_clone = std::sync::Arc::clone(&history_sync.wipe_gate);
                            let wipe_gen_clone = std::sync::Arc::clone(&history_sync.wipe_gen);
                            let admission_wipe_gen =
                                history_sync.wipe_gen.load(std::sync::atomic::Ordering::SeqCst);
                            let db_path = crate::store::db_path_for_account(&uin);
                            tokio::task::spawn_blocking(move || {
                                let _wipe_lock =
                                    wipe_gate_clone.lock().unwrap_or_else(|e| e.into_inner());
                                if wipe_gen_clone.load(std::sync::atomic::Ordering::SeqCst)
                                    != admission_wipe_gen
                                    || uin != crate::account_manager::active_uin()
                                {
                                    return;
                                }
                                let needs_write =
                                    claim_due || !matches!(mutation, SavedItemsMutation::None);
                                let opened = if needs_write {
                                    crate::store::MessageStore::open(&db_path)
                                } else {
                                    crate::store::MessageStore::open_no_migrate(&db_path)
                                };
                                let Ok(mut st) = opened else {
                                    return;
                                };
                                match mutation {
                                    SavedItemsMutation::None => {}
                                    SavedItemsMutation::Save {
                                        msg_id,
                                        thread_id,
                                        created_at,
                                    } => {
                                        let _ = st.save_message_item(
                                            &msg_id,
                                            &thread_id,
                                            created_at,
                                        );
                                    }
                                    SavedItemsMutation::Unsave { msg_id } => {
                                        let _ = st.unsave_message_item(&msg_id);
                                    }
                                    SavedItemsMutation::SetNoteDue {
                                        msg_id,
                                        thread_id,
                                        note,
                                        due_at,
                                    } => {
                                        let _ = st.set_saved_note_due(
                                            &msg_id, &thread_id, &note, due_at,
                                        );
                                    }
                                }
                                let due_items = if claim_due {
                                    let now = chrono::Local::now().timestamp();
                                    st.claim_due_saved_items(now)
                                } else {
                                    Vec::new()
                                };
                                let items = st.list_saved_items();
                                let _ = gui_tx_clone.send(GuiEvent::SavedItemsSynced {
                                    account_uin: uin,
                                    items,
                                    due_items,
                                });
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::SyncScheduledItems {
                            uin,
                            notify_auto_sent,
                            mutation,
                        } => {
                            if uin.is_empty() || uin != crate::account_manager::active_uin() {
                                continue;
                            }
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            let wipe_gate_clone = std::sync::Arc::clone(&history_sync.wipe_gate);
                            let wipe_gen_clone = std::sync::Arc::clone(&history_sync.wipe_gen);
                            let admission_wipe_gen =
                                history_sync.wipe_gen.load(std::sync::atomic::Ordering::SeqCst);
                            let db_path = crate::store::db_path_for_account(&uin);
                            tokio::task::spawn_blocking(move || {
                                let _wipe_lock =
                                    wipe_gate_clone.lock().unwrap_or_else(|e| e.into_inner());
                                if wipe_gen_clone.load(std::sync::atomic::Ordering::SeqCst)
                                    != admission_wipe_gen
                                    || uin != crate::account_manager::active_uin()
                                {
                                    return;
                                }
                                let outcome =
                                    super::execute_scheduled_mutation(&db_path, mutation);
                                let _ = gui_tx_clone.send(GuiEvent::ScheduledItemsSynced {
                                    account_uin: uin,
                                    items: outcome.items,
                                    notify_auto_sent,
                                    toast: outcome.toast,
                                    clear_composer: outcome.clear_composer,
                                    mutation_succeeded: outcome.mutation_succeeded,
                                    error: outcome.error,
                                    send_now: outcome.send_now,
                                });
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::SearchSidebarMessages { uin, query } => {
                            if uin.is_empty() || uin != crate::account_manager::active_uin() {
                                continue;
                            }
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            let wipe_gate_clone = std::sync::Arc::clone(&history_sync.wipe_gate);
                            let wipe_gen_clone = std::sync::Arc::clone(&history_sync.wipe_gen);
                            let admission_wipe_gen =
                                history_sync.wipe_gen.load(std::sync::atomic::Ordering::SeqCst);
                            tokio::task::spawn_blocking(move || {
                                let _wipe_lock =
                                    wipe_gate_clone.lock().unwrap_or_else(|e| e.into_inner());
                                if wipe_gen_clone.load(std::sync::atomic::Ordering::SeqCst)
                                    != admission_wipe_gen
                                    || uin != crate::account_manager::active_uin()
                                {
                                    return;
                                }
                                let hits = super::run_sidebar_db_search_sync(&uin, &query);
                                let _ = gui_tx_clone.send(GuiEvent::SidebarMessageHitsReady {
                                    uin,
                                    query,
                                    hits,
                                });
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::SetGroupLlmPrivacy {
                            uin,
                            thread_id,
                            allow,
                        } => {
                            if uin.is_empty() || uin != crate::account_manager::active_uin() {
                                continue;
                            }
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            let wipe_gate_clone = std::sync::Arc::clone(&history_sync.wipe_gate);
                            let wipe_gen_clone = std::sync::Arc::clone(&history_sync.wipe_gen);
                            let admission_wipe_gen =
                                history_sync.wipe_gen.load(std::sync::atomic::Ordering::SeqCst);
                            tokio::task::spawn_blocking(move || {
                                let _wipe_lock =
                                    wipe_gate_clone.lock().unwrap_or_else(|e| e.into_inner());
                                if wipe_gen_clone.load(std::sync::atomic::Ordering::SeqCst)
                                    != admission_wipe_gen
                                    || uin != crate::account_manager::active_uin()
                                {
                                    return;
                                }
                                let res =
                                    super::write_group_llm_privacy_sync(&uin, &thread_id, allow);
                                let _ = gui_tx_clone.send(GuiEvent::GroupLlmPrivacySaved {
                                    uin,
                                    thread_id,
                                    allow,
                                    error: res.err(),
                                });
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::Logout => {
                            let cur_uin = {
                                let s = session.lock().await;
                                s.login.as_ref().map(|l| l.uin.clone()).unwrap_or_default()
                            };
                            if !cur_uin.is_empty() {
                                // Snapshot acc cũ vào accounts/ trước khi QR acc mới đè session.json (#1008).
                                let _ = crate::account_manager::save_current_account_snapshot(&cur_uin);
                            }
                            abort_pending_login_tasks(
                                &mut current_qr_task,
                                &mut current_password_task,
                            );
                            let _ = std::fs::remove_file("session.json");
                            reset_worker_session_state(&session, &poll_state, &ctrl_poll_state)
                                .await;
                            crate::account_manager::set_active_uin("");
                            let _ = gui_tx.send(GuiEvent::LoggedOut);
                            egui_ctx.request_repaint();
                        }
                        WorkerCmd::ForgetLockAndSignOutAll => {
                            forget_lock_and_sign_out_all(
                                &mut current_qr_task,
                                &mut current_password_task,
                                &call_bridge,
                                &session,
                                &poll_state,
                                &ctrl_poll_state,
                                &gui_tx,
                                &egui_ctx,
                            )
                            .await;
                        }
                        WorkerCmd::DeleteSavedAccount { target_uin } => {
                            let active_uin_now = crate::account_manager::active_uin();
                            let deleting_active =
                                !active_uin_now.is_empty() && active_uin_now == target_uin;
                            if deleting_active {
                                history_sync
                                    .wipe_gen
                                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                            }
                            let deleting_active_now = deleting_active;
                            let wipe_gate_clone = std::sync::Arc::clone(&history_sync.wipe_gate);
                            let uin_for_delete = target_uin.clone();
                            let active_for_list = active_uin_now.clone();
                            let delete_res = tokio::task::spawn_blocking(move || {
                                let _wipe_lock =
                                    wipe_gate_clone.lock().unwrap_or_else(|e| e.into_inner());
                                let res =
                                    crate::account_manager::delete_saved_account(&uin_for_delete);
                                let next_active = if res.is_ok() && deleting_active_now {
                                    ""
                                } else {
                                    active_for_list.as_str()
                                };
                                let accounts = crate::account_manager::list_saved_accounts(next_active);
                                (res, accounts)
                            })
                            .await;
                            let (error, accounts, deleted) = match delete_res {
                                Ok((Ok(()), accounts)) => (None, accounts, true),
                                Ok((Err(e), accounts)) => (Some(e.to_string()), accounts, false),
                                Err(e) => (
                                    Some(format!("Delete task failed: {e}")),
                                    crate::account_manager::list_saved_accounts(&active_uin_now),
                                    false,
                                ),
                            };
                            if deleted && deleting_active {
                                reset_worker_session_state(
                                    &session,
                                    &poll_state,
                                    &ctrl_poll_state,
                                )
                                .await;
                                crate::account_manager::set_active_uin("");
                                let _ = gui_tx.send(GuiEvent::LoggedOut);
                            }
                            let _ = gui_tx.send(GuiEvent::SavedAccountDeleted {
                                uin: target_uin,
                                error,
                                accounts,
                                signed_out_active: deleted && deleting_active,
                            });
                            egui_ctx.request_repaint();
                        }
                        WorkerCmd::SwitchAccount { target_uin } => {
                            // A login left pending by "add account" must not sign in
                            // after the user went back to an existing account.
                            QR_LOGIN_ACTIVE.store(false, std::sync::atomic::Ordering::SeqCst);
                            if let Some(task) = current_qr_task.take() {
                                task.abort();
                            }
                            if let Some(task) = current_password_task.take() {
                                task.abort();
                            }
                            let cur_uin = {
                                let s = session.lock().await;
                                s.login.as_ref().map(|l| l.uin.clone()).unwrap_or_default()
                            };
                            if let Err(e) = crate::account_manager::switch_to_account(&cur_uin, &target_uin) {
                                let _ = gui_tx.send(GuiEvent::StatusUpdate(format!("⚠️ Lỗi chuyển tài khoản: {e}")));
                                egui_ctx.request_repaint();
                            } else {
                                if let Ok(mut kt) = KNOWN_THREADS.lock() {
                                    kt.clear();
                                }
                                crate::history_sync::reset_for_account_switch();
                                let mut s = session.lock().await;
                                if s.load_from_file("session.json").is_ok() {
                                    let uin = s.login.as_ref().map(|l| l.uin.clone()).unwrap_or_default();
                                    let send2me_id = s.login.as_ref().map(|l| l.send2me_id.clone()).unwrap_or_default();
                                    let name = s.login.as_ref().map(|l| l.display_name.clone()).unwrap_or_default();
                                    let ava = s.login.as_ref().and_then(|l| if l.avatar.is_empty() { None } else { Some(l.avatar.clone()) });
                                    crate::account_manager::set_active_uin(&uin);
                                    let mut threads = crate::chat::load_threads_cache_for(&uin);
                                    let db_path = crate::store::db_path_for_account(&uin);
                                    if let Ok(store) = crate::store::MessageStore::open(&db_path) {
                                        let _ = store.hydrate_threads(&mut threads, 50);
                                    }
                                    crate::chat::migrate_legacy_cloud_thread(&mut threads, &send2me_id);
                                    drop(s);
                                    bump_poll_reset_epoch();
                                    *poll_state.lock().await =
                                        crate::chat::PollState::load_for(&uin);
                                    *ctrl_poll_state.lock().await = crate::call::CtrlPollState::default();
                                    crate::background_accounts::request_reconcile();
                                    let _ = gui_tx.send(GuiEvent::AccountSwitched {
                                        uin,
                                        send2me_id,
                                        name,
                                        avatar: ava,
                                        threads,
                                    });
                                    if let Some(wtx) = WORKER_TX.get() {
                                        let _ = wtx.send(WorkerCmd::RefreshThreads);
                                    }
                                }
                                egui_ctx.request_repaint();
                            }
                        }
                        WorkerCmd::WipeLocalData => {
                            let cur_uin = {
                                let s = session.lock().await;
                                s.login.as_ref().map(|l| l.uin.clone()).unwrap_or_default()
                            };
                            {
                                let _wipe_lock = history_sync.wipe_gate
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner());
                                history_sync.wipe_gen
                                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                                if crate::account_manager::is_safe_uin(&cur_uin) {
                                    let db = crate::store::db_path_for_account(&cur_uin);
                                    let _ = std::fs::remove_file(&db);
                                    let _ = std::fs::remove_file(format!("{db}-wal"));
                                    let _ = std::fs::remove_file(format!("{db}-shm"));
                                    let _ = std::fs::remove_file(
                                        crate::account_manager::threads_snapshot_path(&cur_uin),
                                    );
                                    let _ = std::fs::remove_file(
                                        crate::account_manager::ws_cursors_path_for(&cur_uin),
                                    );
                                    let _ = std::fs::remove_file(
                                        crate::account_manager::poll_state_path_for(&cur_uin),
                                    );
                                }
                                crate::account_manager::remove_legacy_shared_caches();
                                history_sync.clear_caches();
                                let _ = gui_tx.send(GuiEvent::LocalDataWiped);
                            }
                            egui_ctx.request_repaint();
                        }
                        WorkerCmd::RefreshBoardPins {
                            thread_id,
                            is_group,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let result =
                                    crate::chat::list_board_topics(&s, &thread_id, is_group).await;
                                let (topics, error) = match result {
                                    Ok(list) => (list, None),
                                    Err(e) => (Vec::new(), Some(e.to_string())),
                                };
                                let _ = gui_tx_clone.send(GuiEvent::BoardPinsUpdated {
                                    thread_id,
                                    topics,
                                    error,
                                });
                            });
                        }
                        WorkerCmd::FetchPoll { poll_id } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let result = tokio::time::timeout(
                                    Duration::from_secs(20),
                                    crate::chat::get_poll_detail(&s, &poll_id),
                                )
                                .await
                                .unwrap_or_else(|_| Err(anyhow::anyhow!("hết thời gian chờ")))
                                .map_err(|e| e.to_string());
                                let _ =
                                    gui_tx_clone.send(GuiEvent::PollDetailLoaded { poll_id, result });
                                ctx.request_repaint();
                            });
                        }
                        WorkerCmd::VotePoll {
                            poll_id,
                            option_ids,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                // A vote is not retried: resending after a timeout could
                                // apply a selection the user has since changed.
                                let result = tokio::time::timeout(
                                    Duration::from_secs(20),
                                    crate::chat::vote_poll(&s, &poll_id, &option_ids),
                                )
                                .await
                                .unwrap_or_else(|_| Err(anyhow::anyhow!("hết thời gian chờ")))
                                .map_err(|e| e.to_string());
                                let voted = result.is_ok();
                                let _ = gui_tx_clone.send(GuiEvent::PollVoted {
                                    poll_id: poll_id.clone(),
                                    result,
                                });
                                ctx.request_repaint();
                                if voted {
                                    let result = tokio::time::timeout(
                                        Duration::from_secs(20),
                                        crate::chat::get_poll_detail(&s, &poll_id),
                                    )
                                    .await
                                    .unwrap_or_else(|_| Err(anyhow::anyhow!("hết thời gian chờ")))
                                    .map_err(|e| e.to_string());
                                    let _ = gui_tx_clone
                                        .send(GuiEvent::PollDetailLoaded { poll_id, result });
                                    ctx.request_repaint();
                                }
                            });
                        }
                        WorkerCmd::PinMessage {
                            thread_id,
                            is_group,
                            msg,
                            pin,
                            topic_id,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let result = if pin {
                                    crate::chat::pin_message(&s, &thread_id, is_group, &msg).await
                                } else {
                                    crate::chat::unpin_message(&s, &thread_id, is_group, &topic_id)
                                        .await
                                };
                                match result {
                                    Ok(v) => {
                                        // The server answers with the board topic; keep its id so a
                                        // later unpin targets the right item. `data` may be a JSON
                                        // object or a JSON string, depending on the endpoint.
                                        let data = match v.get("data") {
                                            Some(serde_json::Value::String(txt)) => {
                                                serde_json::from_str::<serde_json::Value>(txt)
                                                    .unwrap_or(serde_json::Value::Null)
                                            }
                                            Some(other) => other.clone(),
                                            None => serde_json::Value::Null,
                                        };
                                        let pick = |val: &serde_json::Value| {
                                            val.as_str()
                                                .map(str::to_string)
                                                .or_else(|| val.as_i64().map(|n| n.to_string()))
                                        };
                                        let topic = pick(&data)
                                            .or_else(|| data.pointer("/topic/id").and_then(pick))
                                            .or_else(|| data.pointer("/id").and_then(pick))
                                            .or_else(|| data.pointer("/topicId").and_then(pick))
                                            .unwrap_or_default();
                                        let _ = gui_tx_clone.send(GuiEvent::MessagePinResult {
                                            thread_id,
                                            msg_id: msg.id.clone(),
                                            pin,
                                            topic_id: topic,
                                            error: None,
                                        });
                                    }
                                    Err(e) => {
                                        let _ = gui_tx_clone.send(GuiEvent::MessagePinResult {
                                            thread_id,
                                            msg_id: msg.id.clone(),
                                            pin,
                                            topic_id: String::new(),
                                            error: Some(e.to_string()),
                                        });
                                    }
                                }
                            });
                        }
                        WorkerCmd::PinThread {
                            thread_id,
                            is_group,
                            pin,
                        } => {
                            let session_clone = session.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let _ = crate::chat::update_pinned_conversation(
                                    &s, &thread_id, is_group, pin,
                                )
                                .await;
                            });
                        }
                        WorkerCmd::MarkThreadUnread {
                            thread_id,
                            is_group,
                            unread,
                        } => {
                            let session_clone = session.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let _ =
                                    crate::chat::set_unread_mark(&s, &thread_id, is_group, unread)
                                        .await;
                            });
                        }
                        WorkerCmd::MuteThread {
                            thread_id,
                            is_group,
                            duration_sec,
                            mute,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let action_now = crate::login::unix_now() as i64;
                                let set_ok = match crate::chat::set_mute_conversation(
                                    &s,
                                    &thread_id,
                                    is_group,
                                    duration_sec,
                                    mute,
                                )
                                .await
                                {
                                    Ok(resp) => {
                                        if let Some(code) = resp_error_code(&resp) {
                                            let msg = format!(
                                                "Cập nhật thông báo thất bại (mã {code})"
                                            );
                                            crate::logger::log_error("gui::mute", &msg);
                                            let _ = gui_tx_clone
                                                .send(GuiEvent::StatusUpdate(msg));
                                            ctx_clone.request_repaint();
                                            false
                                        } else {
                                            true
                                        }
                                    }
                                    Err(err) => {
                                        let msg = format!("Cập nhật thông báo thất bại: {err}");
                                        crate::logger::log_error("gui::mute", &msg);
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(msg));
                                        ctx_clone.request_repaint();
                                        false
                                    }
                                };
                                if let Ok(mute_resp) = crate::chat::get_mute_conversations(&s).await
                                {
                                    if resp_error_code(&mute_resp).is_none() && session_matches_active(&s) {
                                        let sync_now = crate::login::unix_now() as i64;
                                        if let Some(mut mute_map) = crate::unread::extract_mute_map(
                                            &mute_resp,
                                            sync_now,
                                        ) {
                                            if set_ok {
                                                crate::unread::reconcile_post_setmute_snapshot(
                                                    &mut mute_map,
                                                    &thread_id,
                                                    is_group,
                                                    mute,
                                                    duration_sec,
                                                    action_now,
                                                );
                                            }
                                            let _ = gui_tx_clone
                                                .send(GuiEvent::MuteSnapshotSynced(mute_map));
                                            ctx_clone.request_repaint();
                                        }
                                    }
                                }
                            });
                        }
                        WorkerCmd::HideThread {
                            thread_id,
                            is_group,
                            hide,
                        } => {
                            let session_clone = session.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let _ = crate::chat::set_hidden_conversation(
                                    &s, &thread_id, is_group, hide,
                                )
                                .await;
                            });
                        }
                        WorkerCmd::SetThreadVanish {
                            thread_id,
                            duration_sec,
                        } => {
                            // Vanish là local-only: không gọi server, chỉ persist SQLite + báo GUI
                            // để apply ngay vào thread đang hiển thị. Ghi vào BOTH DB:
                            // account DB (theo uin, nguồn thật cho sweep/hydrate) VÀ
                            // active `zalo_history.db` (worker sweep/hydrate đọc path này;
                            // chỉ ghi history DB thì sweep skip vì active DB không có
                            // setting → tin đủ hạn vẫn hiển thị, #1156). Lỗi persist
                            // chỉ log, GUI vẫn giữ trạng thái RAM.
                            let db_path = {
                                let s = session.lock().await;
                                let uin =
                                    s.login.as_ref().map(|l| l.uin.clone()).unwrap_or_default();
                                crate::store::db_path_for_account(&uin)
                            };
                            let now_sec = crate::login::unix_now();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::task::spawn_blocking(move || {
                                if let Ok(mut store) =
                                    crate::store::MessageStore::open(&db_path)
                                {
                                    if duration_sec > 0 {
                                        let _ = store.upsert_thread_vanish(
                                            &thread_id,
                                            duration_sec,
                                            now_sec,
                                        );
                                    } else {
                                        let _ = store
                                            .upsert_thread_vanish(&thread_id, 0, 0);
                                    }
                                }
                                let _ = gui_tx_clone.send(GuiEvent::VanishSettingChanged {
                                    thread_id,
                                    duration_sec,
                                    started_at_sec: if duration_sec > 0 {
                                        now_sec
                                    } else {
                                        0
                                    },
                                });
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::DeleteThread {
                            thread_id,
                            is_group,
                            last_cli_msg_id,
                        } => {
                            let session_clone = session.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let _ = crate::chat::delete_conversation(
                                    &s,
                                    &thread_id,
                                    is_group,
                                    &last_cli_msg_id,
                                )
                                .await;
                            });
                        }
                        WorkerCmd::LeaveGroup { group_id, silent } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let egui_ctx_clone = egui_ctx.clone();
                            let gid = group_id.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                match crate::chat::leave_group(&s, &gid, silent).await {
                                    Ok(_) => {
                                        let _ = gui_tx_clone.send(GuiEvent::GroupLeft {
                                            group_id: gid.clone(),
                                            success: true,
                                            error: None,
                                        });
                                        egui_ctx_clone.request_repaint();
                                    }
                                    Err(e) => {
                                        let _ = gui_tx_clone.send(GuiEvent::GroupLeft {
                                            group_id: gid.clone(),
                                            success: false,
                                            error: Some(e.to_string()),
                                        });
                                        egui_ctx_clone.request_repaint();
                                    }
                                }
                            });
                        }
                        WorkerCmd::RequestQr => {
                            if let Some(rem) = qr_cooldown_remaining_secs() {
                                let _ = gui_tx.send(GuiEvent::LoginFailed(format!(
                                    "Zalo đang giới hạn tạo mã QR — vui lòng đợi {rem} giây rồi thử lại (18012)"
                                )));
                                egui_ctx.request_repaint();
                                continue;
                            }
                            QR_LOGIN_ACTIVE.store(true, std::sync::atomic::Ordering::SeqCst);
                            crate::account_manager::set_active_uin("");
                            if let Some(task) = current_qr_task.take() {
                                task.abort();
                            }
                            let session_clone = session.clone();
                            let poll_clone = poll_state.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();

                            let handle = tokio::spawn(async move {
                                {
                                    let mut s = session_clone.lock().await;
                                    s.logout();
                                }
                                {
                                    let mut ps = poll_clone.lock().await;
                                    *ps = crate::chat::PollState::default();
                                }
                                let _ = gui_tx_clone
                                    .send(GuiEvent::StatusUpdate("Đang xin mã QR mới…".into()));
                                ctx_clone.request_repaint();

                                let s_snap = { session_clone.lock().await.clone() };
                                let q_res = crate::qr::request_qr(&s_snap, "vi").await;

                                match q_res {
                                    Ok(q) => {
                                        let Some(img) = build_qr_color_image(&q) else {
                                            let _ = gui_tx_clone.send(GuiEvent::LoginFailed(
                                                "Không thể tạo ảnh mã QR từ phản hồi máy chủ".into(),
                                            ));
                                            ctx_clone.request_repaint();
                                            return;
                                        };
                                        let _ = gui_tx_clone.send(GuiEvent::QrReady {
                                            qr_login: q.clone(),
                                            qr_image: img,
                                        });
                                        ctx_clone.request_repaint();

                                        match crate::qr::wait_for_scan(&s_snap, &q).await {
                                            Ok(scanned) => {
                                                let scanned_name = scanned
                                                    .get("display_name")
                                                    .or_else(|| scanned.get("displayName"))
                                                    .and_then(|v| v.as_str())
                                                    .map(str::trim)
                                                    .unwrap_or_default()
                                                    .to_string();
                                                let scanned_avatar = scanned
                                                    .get("avatar")
                                                    .and_then(|v| v.as_str())
                                                    .map(str::trim)
                                                    .unwrap_or_default()
                                                    .to_string();
                                                let name = if scanned_name.is_empty() {
                                                    "Zalo User"
                                                } else {
                                                    scanned_name.as_str()
                                                };
                                                let _ =
                                                    gui_tx_clone.send(GuiEvent::QrScanned {
                                                        name: name.to_string(),
                                                    });
                                                ctx_clone.request_repaint();

                                                match crate::qr::confirm(&s_snap, &q).await {
                                                    Ok(resp) => {
                                                        QR_LOGIN_ACTIVE.store(false, std::sync::atomic::Ordering::SeqCst);
                                                        bump_poll_reset_epoch();
                                                        let mut s = session_clone.lock().await;
                                                        if let Some(sek) =
                                                            crate::qr::extract_zpw_sek(&resp)
                                                        {
                                                            s.set_zpw_sek(sek);
                                                        }
                                                        if let Some(data) = resp.get("data") {
                                                            crate::login::apply_login_config(
                                                                &mut s, data,
                                                            );
                                                        }
                                                        let _ = s.save_to_file("session.json");

                                                        if let Ok(info) =
                                                            crate::login::get_login_info(&s).await
                                                        {
                                                            if let Some(cfg) = info.get("data") {
                                                                crate::login::apply_login_config(
                                                                    &mut s, cfg,
                                                                );
                                                                s.apply_server_info(cfg);
                                                            }
                                                        }
                                                        let _ = s.sync_profile_me().await;
                                                        // name; the scan result already named the
                                                        // account, so keep it rather than leaving
                                                        // the account labelled by its id.
                                                        if let Some(ref mut li) = s.login {
                                                            if li.display_name.trim().is_empty() {
                                                                li.display_name = scanned_name.clone();
                                                            }
                                                            if li.avatar.trim().is_empty() {
                                                                li.avatar = scanned_avatar.clone();
                                                            }
                                                        }
                                                        let _ = s.save_to_file("session.json");

                                                        let uin = s
                                                            .login
                                                            .as_ref()
                                                            .map(|l| l.uin.clone())
                                                            .unwrap_or_default();
                                                        crate::account_manager::set_active_uin(&uin);
                                                        crate::history_sync::reset_for_account_switch();
                                                        if let Ok(mut kt) = KNOWN_THREADS.lock() {
                                                            kt.clear();
                                                        }
                                                        // Best effort: list the account in the
                                                        // account menu before its first switch.
                                                        let _ = crate::account_manager::save_current_account_snapshot(&uin);
                                                        crate::background_accounts::request_reconcile();
                                                        let dname = s
                                                            .login
                                                            .as_ref()
                                                            .map(|l| l.display_name.clone())
                                                            .unwrap_or_default();
                                                        let u_ava = s
                                                            .login
                                                            .as_ref()
                                                            .map(|l| l.avatar.clone())
                                                            .filter(|a| !a.is_empty());
                                                        let u_s2m = s
                                                            .login
                                                            .as_ref()
                                                            .map(|l| l.send2me_id.clone())
                                                            .unwrap_or_default();
                                                        let _ = gui_tx_clone.send(
                                                            GuiEvent::LoginSuccess {
                                                                name: dname,
                                                                uin: uin.clone(),
                                                                send2me_id: u_s2m,
                                                                avatar: u_ava,
                                                            },
                                                        );
                                                        ctx_clone.request_repaint();

                                                        let mut list: Vec<Thread> = Vec::new();
                                                        if let Ok((friends, friend_ids)) =
                                                            crate::chat::get_friends_with_ids(&s).await
                                                        {
                                                            if session_matches_active(&s) {
                                                                crate::chat::save_friend_ids_cache_for(&uin, &friend_ids);
                                                                emit_friends_loaded(&gui_tx_clone, &uin, friend_ids);
                                                            }
                                                            for ft in friends {
                                                                if let Some(ex) = list
                                                                    .iter_mut()
                                                                    .find(|t| t.id == ft.id)
                                                                {
                                                                    crate::chat::adopt_thread_name(
                                                                        ex,
                                                                        ft.name,
                                                                        ft.presentation.contact_name,
                                                                    );
                                                                    if crate::chat::should_replace_avatar(
                                                                        ex.avatar.as_deref(),
                                                                        ft.avatar.as_deref(),
                                                                    ) {
                                                                        ex.avatar = ft.avatar;
                                                                    }
                                                                    ex.is_group =
                                                                        ex.is_group || ft.is_group;
                                                                } else {
                                                                    list.push(ft);
                                                                }
                                                            }
                                                        }
                                                        if let Ok(groups) =
                                                            crate::chat::get_groups(&s).await
                                                        {
                                                            for gt in groups {
                                                                if let Some(ex) = list
                                                                    .iter_mut()
                                                                    .find(|t| t.id == gt.id)
                                                                {
                                                                    if !gt.name.is_empty() {
                                                                        ex.name = gt.name;
                                                                    }
                                                                    if crate::chat::should_replace_avatar(
                                                                        ex.avatar.as_deref(),
                                                                        gt.avatar.as_deref(),
                                                                    ) {
                                                                        ex.avatar = gt.avatar;
                                                                    }
                                                                    ex.presentation.posting_restricted = gt.presentation.posting_restricted;
                                                                    ex.is_group = true;
                                                                } else {
                                                                    list.push(gt);
                                                                }
                                                            }
                                                        }
                                                        let db_path = crate::store::db_path_for_account(&uin);
                                                        crate::store::load_history_into_threads(
                                                            &db_path,
                                                            &mut list,
                                                            crate::store::MessageStore::PRELOAD_MSGS,
                                                        );
                                                        {
                                                            let mut ps = poll_clone.lock().await;
                                                            let _ = crate::chat::poll_new_messages(
                                                                &s, &mut ps, &mut list,
                                                            )
                                                            .await;
                                                        }
                                                        sync_mute_snapshot_for_session(
                                                            &s,
                                                            &mut list,
                                                            &gui_tx_clone,
                                                        )
                                                        .await;
                                                        if let Ok(pinned_resp) = crate::chat::get_pinned(&s).await {
                                                            let pids = crate::chat::parse_pinned_conversations(&pinned_resp);
                                                            crate::chat::apply_pinned_threads(&mut list, &pids);
                                                            let _ = gui_tx_clone.send(GuiEvent::PinnedSnapshotSynced(pids));
                                                        }
                                                        let sync_snapshot = list.clone();
                                                        if session_matches_active(&s) {
                                                            let _ = gui_tx_clone
                                                                .send(GuiEvent::ThreadsUpdated(list));
                                                            ctx_clone.request_repaint();

                                                            if let Some(wtx) = WORKER_TX.get() {
                                                                let _ = wtx.send(
                                                                    WorkerCmd::SyncPhoneMessages {
                                                                        threads: sync_snapshot,
                                                                        mode: crate::history_sync::PhoneSyncMode::BackgroundServerOnly,
                                                                    },
                                                                );
                                                            }
                                                        }

                                                        let s_kw = s.clone();
                                                        let tx_kw = gui_tx_clone.clone();
                                                        let ctx_kw = ctx_clone.clone();
                                                        tokio::spawn(async move {
                                                            if let Ok(kws) = crate::chat::fetch_sticker_suggest_keywords(&s_kw).await {
                                                                if !kws.is_empty() {
                                                                    let _ = tx_kw.send(GuiEvent::StickerSuggestKeywordsLoaded(kws));
                                                                    ctx_kw.request_repaint();
                                                                }
                                                            }
                                                        });
                                                    }
                                                    Err(e) => {
                                                        let _ = gui_tx_clone.send(GuiEvent::LoginFailed(
                                                            format!("Xác nhận đăng nhập QR thất bại: {e}"),
                                                        ));
                                                        ctx_clone.request_repaint();
                                                    }
                                                }
                                            }
                                            Err(e) => {
                                                let _ = gui_tx_clone.send(GuiEvent::LoginFailed(
                                                    format!("Quét QR thất bại hoặc hết hạn: {e}"),
                                                ));
                                                ctx_clone.request_repaint();
                                            }
                                        }
                                    }
                                    Err(e) => {
                                        let err_str = e.to_string();
                                        if let Some(secs) = crate::qr::parse_rate_limit_wait_secs(&err_str) {
                                            set_qr_cooldown(secs);
                                        }
                                        let _ = gui_tx_clone
                                            .send(GuiEvent::LoginFailed(err_str));
                                        ctx_clone.request_repaint();
                                    }
                                }
                            });
                            current_qr_task = Some(handle);
                        }
                        ref cmd @ (WorkerCmd::RefreshThreads | WorkerCmd::RefreshThreadsManual) => {
                            let manual = matches!(cmd, WorkerCmd::RefreshThreadsManual);
                            let session_clone = session.clone();
                            let poll_clone = poll_state.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let mut s = session_clone.lock().await.clone();
                                if s.login.is_some() && session_matches_active(&s) {
                                    match s.session_status().await {
                                        crate::session::SessionStatus::Valid => {}
                                        crate::session::SessionStatus::Expired => {
                                            if QR_LOGIN_ACTIVE.load(std::sync::atomic::Ordering::SeqCst)
                                                || !session_matches_active(&s)
                                            {
                                                return;
                                            }
                                            // Keep `session.json`: the old credentials stay
                                            // readable until a new login replaces the file (#21).
                                            {
                                                let mut sl = session_clone.lock().await;
                                                if sl.login.is_none() {
                                                    return;
                                                }
                                                sl.mark_expired();
                                                let _ = sl.save_to_file("session.json");
                                                sl.logout();
                                            }
                                            if !QR_LOGIN_ACTIVE.swap(true, std::sync::atomic::Ordering::SeqCst) {
                                                let _ = gui_tx_clone.send(GuiEvent::SessionExpired(
                                                    "Phiên đăng nhập (zpw_sek) đã hết hạn trên máy chủ Zalo"
                                                        .into(),
                                                ));
                                                ctx_clone.request_repaint();
                                                if let Some(tx) = WORKER_TX.get() {
                                                    let _ = tx.send(WorkerCmd::RequestQr);
                                                }
                                            }
                                            return;
                                        }
                                        crate::session::SessionStatus::Unreachable => {
                                            if !session_matches_active(&s) {
                                                return;
                                            }
                                            // Offline: keep the session, say so, and let the
                                            // next poll retry.
                                            crate::logger::log_error(
                                                "gui::refresh_threads",
                                                "không kết nối được máy chủ Zalo",
                                            );
                                            let _ = gui_tx_clone.send(GuiEvent::SessionUnreachable(
                                                "Không kết nối được máy chủ Zalo".into(),
                                            ));
                                            ctx_clone.request_repaint();
                                            return;
                                        }
                                    }
                                    if !session_matches_active(&s) {
                                        return;
                                    }
                                    if let Some((uid, name)) = s.sync_profile_me().await {
                                        if !session_matches_active(&s) {
                                            return;
                                        }
                                        // `s` is a snapshot: copy every synced profile field
                                        // back, or the avatar and phone never reach the
                                        // saved session and the account stays unlabelled.
                                        let synced = s.login.clone().unwrap_or_default();
                                        {
                                            let mut sl = session_clone.lock().await;
                                            if let Some(ref mut li) = sl.login {
                                                li.uin = uid.clone();
                                                if !name.is_empty() {
                                                    li.display_name = name.clone();
                                                }
                                                if !synced.avatar.is_empty() {
                                                    li.avatar = synced.avatar.clone();
                                                }
                                                if !synced.phone.is_empty() {
                                                    li.phone = synced.phone.clone();
                                                }
                                            }
                                            let _ = sl.save_to_file("session.json");
                                        }
                                        // An empty name must not blank the one already shown.
                                        let name = if name.is_empty() {
                                            synced.display_name.clone()
                                        } else {
                                            name
                                        };
                                        let u_ava = s
                                            .login
                                            .as_ref()
                                            .map(|l| l.avatar.clone())
                                            .filter(|a| !a.is_empty());
                                        let u_s2m = s
                                            .login
                                            .as_ref()
                                            .map(|l| l.send2me_id.clone())
                                            .unwrap_or_default();
                                        let _ = gui_tx_clone.send(GuiEvent::LoginSuccess {
                                            name,
                                            uin: uid,
                                            send2me_id: u_s2m,
                                            avatar: u_ava,
                                        });
                                    }
                                    if !session_matches_active(&s) {
                                        return;
                                    }
                                    let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(
                                        "⏳ Đang làm mới danh bạ & nhóm từ máy chủ Zalo (1/3)…".into(),
                                    ));
                                    ctx_clone.request_repaint();
                                    let refresh_uin = s
                                        .login
                                        .as_ref()
                                        .map(|l| l.uin.as_str())
                                        .unwrap_or_default()
                                        .to_string();
                                    let mut list = crate::chat::load_threads_cache_for(&refresh_uin);
                                    let mut errors = Vec::new();
                                    match crate::chat::get_friends_with_ids(&s).await {
                                        Ok((friends, friend_ids)) => {
                                            if session_matches_active(&s) {
                                                crate::chat::save_friend_ids_cache_for(&refresh_uin, &friend_ids);
                                                emit_friends_loaded(&gui_tx_clone, &refresh_uin, friend_ids);
                                            }
                                            for ft in friends {
                                                if let Some(ex) = list.iter_mut().find(|t| t.id == ft.id) {
                                                    crate::chat::adopt_thread_name(
                                                        ex,
                                                        ft.name,
                                                        ft.presentation.contact_name,
                                                    );
                                                    if crate::chat::should_replace_avatar(
                                                        ex.avatar.as_deref(),
                                                        ft.avatar.as_deref(),
                                                    ) {
                                                        ex.avatar = ft.avatar;
                                                    }
                                                    ex.is_group = ex.is_group || ft.is_group;
                                                } else {
                                                    list.push(ft);
                                                }
                                            }
                                        }
                                        Err(e) => {
                                            crate::logger::log_error("gui::refresh_friends", &e.to_string());
                                            errors.push(format!("Danh bạ: {e}"));
                                        }
                                    }
                                    let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(
                                        "⏳ Đang tải danh sách nhóm Zalo (2/3)…".into(),
                                    ));
                                    ctx_clone.request_repaint();
                                    match crate::chat::get_groups(&s).await {
                                        Ok(groups) => {
                                            for gt in groups {
                                                if let Some(ex) = list.iter_mut().find(|t| t.id == gt.id) {
                                                    if !gt.name.is_empty() {
                                                        ex.name = gt.name;
                                                    }
                                                    if crate::chat::should_replace_avatar(
                                                        ex.avatar.as_deref(),
                                                        gt.avatar.as_deref(),
                                                    ) {
                                                        ex.avatar = gt.avatar;
                                                    }
                                                    ex.presentation.posting_restricted = gt.presentation.posting_restricted;
                                                    ex.is_group = true;
                                                } else {
                                                    list.push(gt);
                                                }
                                            }
                                        }
                                        Err(e) => {
                                            crate::logger::log_error("gui::refresh_groups", &e.to_string());
                                            errors.push(format!("Nhóm: {e}"));
                                        }
                                    }
                                    let uin = s.login.as_ref().map(|l| l.uin.as_str()).unwrap_or_default();
                                    let db_path = crate::store::db_path_for_account(uin);
                                    crate::store::load_history_into_threads(
                                        &db_path,
                                        &mut list,
                                        crate::store::MessageStore::PRELOAD_MSGS,
                                    );
                                    let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(
                                        format!("⏳ Đang làm mới tin nhắn cho {} hội thoại (3/3)…", list.len()),
                                    ));
                                    ctx_clone.request_repaint();
                                    let mut fresh_ps = {
                                        let cur = poll_clone.lock().await.clone();
                                        if cur.last_action_id == "1" {
                                            crate::chat::PollState::load_for(&refresh_uin)
                                        } else {
                                            cur
                                        }
                                    };
                                    if let Err(e) =
                                        crate::chat::poll_new_messages(&s, &mut fresh_ps, &mut list)
                                            .await
                                    {
                                        crate::logger::log_error("gui::refresh_poll", &e.to_string());
                                        errors.push(format!("Tin nhắn: {e}"));
                                    }
                                    {
                                        let mut ps = poll_clone.lock().await;
                                        *ps = fresh_ps;
                                    }
                                    sync_mute_snapshot_for_session(
                                        &s,
                                        &mut list,
                                        &gui_tx_clone,
                                    )
                                    .await;
                                    if let Ok(pinned_resp) = crate::chat::get_pinned(&s).await {
                                        let pids = crate::chat::parse_pinned_conversations(&pinned_resp);
                                        crate::chat::apply_pinned_threads(&mut list, &pids);
                                        let _ = gui_tx_clone.send(GuiEvent::PinnedSnapshotSynced(pids));
                                    }
                                    let total_msgs: usize =
                                        list.iter().map(|t| t.messages.len()).sum();
                                    let n_threads = list.len();
                                    if session_matches_active(&s) {
                                        let _ = gui_tx_clone.send(GuiEvent::ThreadsUpdated(list));
                                        let _ = gui_tx_clone.send(GuiEvent::RefreshFinished {
                                            threads: n_threads,
                                            messages: total_msgs,
                                            errors,
                                            manual,
                                        });
                                        ctx_clone.request_repaint();
                                    }
                                }
                            });
                        }
                        WorkerCmd::PollMessages { known_threads } => {
                            spawn_poll_messages(
                                known_threads,
                                &session,
                                &poll_state,
                                &gui_tx,
                                &egui_ctx,
                            );
                        }
                        WorkerCmd::SyncHistory { threads } => {
                            spawn_sync_history(threads, &session, &gui_tx, &egui_ctx);
                        }
                        WorkerCmd::LoadGroupHistory {
                            group_id,
                            is_group,
                            have,
                            user_initiated,
                        } => {
                            history_sync.spawn_load_group_history(
                                LoadGroupHistoryArgs {
                                    group_id,
                                    is_group,
                                    have,
                                    user_initiated,
                                },
                                &session,
                                &gui_tx,
                                &egui_ctx,
                            );
                        }
                        WorkerCmd::HydrateMediaStubs {
                            thread_id,
                            is_group,
                            target_msg_id,
                            have,
                            user_initiated,
                        } => {
                            history_sync.spawn_hydrate_media_stubs(
                                HydrateMediaStubsArgs {
                                    thread_id,
                                    is_group,
                                    target_msg_id,
                                    have,
                                    user_initiated,
                                },
                                &session,
                                &gui_tx,
                                &egui_ctx,
                            );
                        }
                        WorkerCmd::SendMessage {
                            account_uin,
                            to_id,
                            text,
                            mentions,
                            is_group,
                            op_id,
                            draft_revision,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let client_id = crate::chat::next_client_message_id();
                                if let Some(err_s) = account_mismatch_error(&s, &account_uin) {
                                    let _ = gui_tx_clone.send(GuiEvent::SendFailed {
                                        account_uin,
                                        thread_id: to_id,
                                        client_message_id: Some(client_id.to_string()),
                                        op_id,
                                        draft_revision,
                                        text: text.clone(),
                                        error: err_s,
                                        retry: Some(super::compose_state::FailedRetryPayload::Text {
                                            text,
                                            mentions,
                                        }),
                                    });
                                    ctx_clone.request_repaint();
                                    return;
                                }
                                if let Some(found_url) = crate::chat::extract_first_url(&text) {
                                    let meta = crate::chat::parse_link_metadata(&s, &found_url)
                                        .await
                                        .unwrap_or_else(|_| crate::chat::LinkMetadata {
                                            url: found_url.clone(),
                                            title: found_url.clone(),
                                            desc: String::new(),
                                            thumb: String::new(),
                                            src: "Liên kết".into(),
                                        });
                                    let _ =
                                        gui_tx_clone.send(GuiEvent::LinkPreviewReady(meta.clone()));
                                    match crate::chat::send_link_message_with_mentions_client_id(
                                        &s,
                                        &to_id,
                                        &text,
                                        &meta,
                                        is_group,
                                        client_id,
                                        if is_group { &mentions } else { &[] },
                                    )
                                    .await
                                    {
                                        Ok(resp) => {
                                            let msg_id = extract_msg_id(&resp);
                                            let now = crate::ui::clock();
                                            let final_id = if msg_id.is_empty() {
                                                format!("out_{client_id}")
                                            } else {
                                                msg_id
                                            };
                                            let mut msg = ChatMessage {
                                                id: final_id,
                                                client_message_id: client_id.to_string(),
                                                sender: "Tôi".into(),
                                                text,
                                                time: now,
                                                is_outgoing: true,
                                                ts: (crate::login::unix_now() * 1000) as i64,
                                                delivery: crate::message_model::DeliveryState::ServerAccepted,
                                                link_url: Some(meta.url),
                                                link_title: if meta.title.is_empty() {
                                                    None
                                                } else {
                                                    Some(meta.title)
                                                },
                                                link_desc: if meta.desc.is_empty() {
                                                    None
                                                } else {
                                                    Some(meta.desc)
                                                },
                                                link_thumb: if meta.thumb.is_empty() {
                                                    None
                                                } else {
                                                    Some(meta.thumb)
                                                },
                                                link_src: if meta.src.is_empty() {
                                                    None
                                                } else {
                                                    Some(meta.src)
                                                },
                                                ..Default::default()
                                            };
                                            if is_group && !mentions.is_empty() {
                                                crate::chat::apply_mention_targets_to_message(
                                                    &mut msg, &mentions,
                                                );
                                            }
                                            let _ = gui_tx_clone.send(GuiEvent::AttachmentSent {
                                                account_uin,
                                                thread_id: to_id,
                                                msg,
                                                op_id,
                                                draft_revision,
                                            });
                                            ctx_clone.request_repaint();
                                            return;
                                        }
                                        Err(e) => {
                                            let err_s = e.to_string();
                                            crate::logger::log_error("gui::send_link", &err_s);
                                            let _ = gui_tx_clone.send(GuiEvent::SendFailed {
                                                account_uin,
                                                thread_id: to_id,
                                                client_message_id: Some(client_id.to_string()),
                                                op_id,
                                                draft_revision,
                                                text: text.clone(),
                                                error: err_s,
                                                retry: Some(super::compose_state::FailedRetryPayload::Text {
                                                    text,
                                                    mentions,
                                                }),
                                            });
                                            ctx_clone.request_repaint();
                                            return;
                                        }
                                    }
                                }

                                let res = if is_group {
                                    crate::chat::send_group_message_with_mentions_client_id(
                                        &s, &to_id, &text, client_id, &mentions,
                                    )
                                    .await
                                } else {
                                    crate::chat::send_message_with_client_id(&s, &to_id, &text, client_id).await
                                };
                                match res {
                                    Ok(resp) => {
                                        let msg_id = extract_msg_id(&resp);
                                        let out_mentions = if is_group && !mentions.is_empty() {
                                            crate::chat::resolve_outgoing_mentions(&text, &mentions)
                                        } else {
                                            Vec::new()
                                        };
                                        let _ = gui_tx_clone.send(GuiEvent::MessageSent {
                                            account_uin,
                                            client_message_id: client_id.to_string(),
                                            thread_id: to_id,
                                            text,
                                            mentions: out_mentions,
                                            msg_id,
                                            op_id,
                                            draft_revision,
                                        });
                                        ctx_clone.request_repaint();
                                    }
                                    Err(e) => {
                                        let err_s = e.to_string();
                                        crate::logger::log_error("gui::send_message", &err_s);
                                        let _ = gui_tx_clone.send(GuiEvent::SendFailed {
                                            account_uin,
                                            thread_id: to_id,
                                            client_message_id: Some(client_id.to_string()),
                                            op_id,
                                            draft_revision,
                                            text: text.clone(),
                                            error: err_s.clone(),
                                            retry: Some(super::compose_state::FailedRetryPayload::Text {
                                                text,
                                                mentions,
                                            }),
                                        });
                                        if crate::session::SessionStatus::from_error(&e)
                                            == crate::session::SessionStatus::Expired
                                        {
                                            if !QR_LOGIN_ACTIVE.load(std::sync::atomic::Ordering::SeqCst)
                                                && session_matches_active(&s)
                                            {
                                                let had_login = {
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
                                                if had_login
                                                    && !QR_LOGIN_ACTIVE.swap(true, std::sync::atomic::Ordering::SeqCst)
                                                {
                                                    let _ = gui_tx_clone.send(GuiEvent::SessionExpired(
                                                        "Không thể gửi vì phiên zpw_sek đã hết hạn".into(),
                                                    ));
                                                    if let Some(tx) = WORKER_TX.get() {
                                                        let _ = tx.send(WorkerCmd::RequestQr);
                                                    }
                                                }
                                            }
                                        }
                                        ctx_clone.request_repaint();
                                    }
                                }
                            });
                        }
                        WorkerCmd::SendQuote {
                            account_uin,
                            to_id,
                            text,
                            mentions,
                            quoted,
                            is_group,
                            op_id,
                            draft_revision,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let client_id = crate::chat::next_client_message_id();
                                if let Some(err_s) = account_mismatch_error(&s, &account_uin) {
                                    let _ = gui_tx_clone.send(GuiEvent::SendFailed {
                                        account_uin,
                                        thread_id: to_id,
                                        client_message_id: Some(client_id.to_string()),
                                        op_id,
                                        draft_revision,
                                        text: text.clone(),
                                        error: err_s,
                                        retry: Some(super::compose_state::FailedRetryPayload::Quote {
                                            text,
                                            quoted,
                                            mentions,
                                        }),
                                    });
                                    ctx_clone.request_repaint();
                                    return;
                                }
                                match crate::chat::send_quote_message_with_mentions_client_id(
                                    &s,
                                    &to_id,
                                    &text,
                                    &quoted,
                                    is_group,
                                    client_id,
                                    if is_group { &mentions } else { &[] },
                                )
                                .await
                                {
                                    Ok(resp) => {
                                        let out_mentions = if is_group && !mentions.is_empty() {
                                            crate::chat::resolve_outgoing_mentions(&text, &mentions)
                                        } else {
                                            Vec::new()
                                        };
                                        let _ = gui_tx_clone.send(GuiEvent::QuoteSent {
                                            account_uin,
                                            client_message_id: client_id.to_string(),
                                            thread_id: to_id,
                                            text,
                                            mentions: out_mentions,
                                            msg_id: extract_msg_id(&resp),
                                            quoted,
                                            op_id,
                                            draft_revision,
                                        });
                                    }
                                    Err(e) => {
                                        let err_s = e.to_string();
                                        crate::logger::log_error("gui::send_quote", &err_s);
                                        let _ = gui_tx_clone.send(GuiEvent::SendFailed {
                                            account_uin,
                                            thread_id: to_id,
                                            client_message_id: Some(client_id.to_string()),
                                            op_id,
                                            draft_revision,
                                            text: text.clone(),
                                            error: err_s,
                                            retry: Some(super::compose_state::FailedRetryPayload::Quote {
                                                text,
                                                quoted,
                                                mentions,
                                            }),
                                        });
                                    }
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::Forward {
                            target_id,
                            target_is_group,
                            msg,
                            target_name,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let client_id = crate::chat::next_client_message_id();
                                let res = crate::chat::forward_message_with_client_id(
                                    &s,
                                    &target_id,
                                    target_is_group,
                                    &msg, client_id)
                                .await;
                                match res {
                                    Ok(resp) if resp_error_code(&resp).is_none() => {
                                        let fwd_uin = s
                                            .login
                                            .as_ref()
                                            .map(|l| l.uin.clone())
                                            .unwrap_or_default();
                                        let msg_id = extract_msg_id(&resp);
                                        if let Some(sid) = msg.sticker_id.filter(|v| *v > 0) {
                                            let _ = gui_tx_clone.send(GuiEvent::StickerSent {
                                                account_uin: fwd_uin,
                                                client_message_id: client_id.to_string(),
                                                thread_id: target_id.clone(),
                                                msg_id,
                                                sticker_id: sid,
                                                cate_id: msg.sticker_cate_id.unwrap_or(0),
                                                sticker_type: msg.sticker_type.unwrap_or(7),
                                                op_id: 0,
                                            });
                                        } else if msg.link_url.is_some() {
                                            let clean_text = if let Some(stripped) = msg.text.strip_prefix("[Đã thu hồi] ") {
                                                stripped
                                            } else {
                                                &msg.text
                                            };
                                            let out_msg = ChatMessage {
                                                id: if msg_id.is_empty() { format!("out_{client_id}") } else { msg_id },
                                                client_message_id: client_id.to_string(),
                                                sender: "Tôi".into(),
                                                text: clean_text.to_string(),
                                                time: crate::ui::clock(),
                                                is_outgoing: true,
                                                ts: (crate::login::unix_now() * 1000) as i64,
                                                delivery: crate::message_model::DeliveryState::ServerAccepted,
                                                kind: msg.kind,
                                                link_url: msg.link_url.clone(),
                                                link_title: msg.link_title.clone(),
                                                link_desc: msg.link_desc.clone(),
                                                link_thumb: msg.link_thumb.clone(),
                                                link_src: msg.link_src.clone(),
                                                file_size: msg.file_size,
                                                local_path: msg.local_path.clone(),
                                                ..Default::default()
                                            };
                                            let _ = gui_tx_clone.send(GuiEvent::AttachmentSent {
                                                account_uin: fwd_uin,
                                                thread_id: target_id.clone(),
                                                msg: out_msg,
                                                op_id: 0,
                                                draft_revision: None,
                                            });
                                        } else {
                                            let clean_text = if let Some(stripped) = msg.text.strip_prefix("[Đã thu hồi] ") {
                                                stripped
                                            } else {
                                                &msg.text
                                            };
                                            let _ = gui_tx_clone.send(GuiEvent::MessageSent {
                                                account_uin: fwd_uin,
                                                client_message_id: client_id.to_string(),
                                                thread_id: target_id.clone(),
                                                text: clean_text.to_string(),
                                                mentions: Vec::new(),
                                                msg_id,
                                                op_id: 0,
                                                draft_revision: None,
                                            });
                                        }
                                        let _ = gui_tx_clone.send(GuiEvent::ForwardFinished {
                                            target_name: target_name.clone(),
                                            error: None,
                                        });
                                    }
                                    Ok(resp) => {
                                        let err_s = format!(
                                            "server error {}",
                                            resp_error_code(&resp).unwrap_or(0)
                                        );
                                        crate::logger::log_error("gui::forward", &err_s);
                                        let _ = gui_tx_clone.send(GuiEvent::ForwardFinished {
                                            target_name,
                                            error: Some(err_s),
                                        });
                                    }
                                    Err(e) => {
                                        let err_s = e.to_string();
                                        crate::logger::log_error("gui::forward", &err_s);
                                        let _ = gui_tx_clone.send(GuiEvent::ForwardFinished {
                                            target_name,
                                            error: Some(err_s),
                                        });
                                    }
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::React {
                            to_id,
                            is_group,
                            msg,
                            reaction,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let res = crate::chat::send_reaction(
                                    &s, &to_id, is_group, &msg, &reaction,
                                )
                                .await;
                                match res {
                                    Ok(resp) if resp_error_code(&resp).is_none() => {
                                        let _ = gui_tx_clone.send(GuiEvent::Reacted {
                                            thread_id: to_id,
                                            msg_id: msg.id.clone(),
                                            ts: msg.ts,
                                            reaction,
                                        });
                                    }
                                    Ok(resp) => {
                                        let err_s = format!(
                                            "server error {}",
                                            resp_error_code(&resp).unwrap_or(0)
                                        );
                                        crate::logger::log_error("gui::react", &err_s);
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Thả cảm xúc thất bại: {err_s}"
                                        )));
                                    }
                                    Err(e) => {
                                        crate::logger::log_error("gui::react", &e.to_string());
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Thả cảm xúc thất bại: {e}"
                                        )));
                                    }
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::DeleteForMe {
                            to_id,
                            is_group,
                            msg,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let local_only = msg.id.is_empty()
                                    || msg.id.starts_with("out_")
                                    || msg.id.starts_with("local_");
                                let res: anyhow::Result<serde_json::Value> = if local_only {
                                    Ok(serde_json::json!({}))
                                } else {
                                    crate::chat::delete_message_for_me(&s, &to_id, is_group, &msg)
                                        .await
                                };
                                match res {
                                    Ok(resp) if resp_error_code(&resp).is_none() => {
                                        let uin = s.login.as_ref().map(|l| l.uin.as_str()).unwrap_or_default();
                                        let db_path = crate::store::db_path_for_account(uin);
                                        let (tid, mid, ts) =
                                            (to_id.clone(), msg.id.clone(), msg.ts);
                                        let _ = tokio::task::spawn_blocking(move || {
                                            if let Ok(mut store) =
                                                crate::store::MessageStore::open(&db_path)
                                            {
                                                let _ = store.delete_message(&tid, &mid, ts);
                                            }
                                        })
                                        .await;
                                        if session_matches_active(&s) {
                                            let _ = gui_tx_clone.send(GuiEvent::MessageDeleted {
                                                thread_id: to_id,
                                                msg_id: msg.id.clone(),
                                                ts: msg.ts,
                                            });
                                        }
                                    }
                                    Ok(resp) => {
                                        let err_s = format!(
                                            "server error {}",
                                            resp_error_code(&resp).unwrap_or(0)
                                        );
                                        crate::logger::log_error("gui::delete", &err_s);
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Xóa tin nhắn thất bại: {err_s}"
                                        )));
                                    }
                                    Err(e) => {
                                        crate::logger::log_error("gui::delete", &e.to_string());
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Xóa tin nhắn thất bại: {e}"
                                        )));
                                    }
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::RecallMessage {
                            to_id,
                            is_group,
                            msg,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let local_only = msg.id.is_empty()
                                    || msg.id.starts_with("out_")
                                    || msg.id.starts_with("local_");
                                if local_only {
                                    let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(
                                        "Không thể thu hồi: tin nhắn chưa có mã máy chủ, vui lòng thử lại sau vài giây"
                                            .into(),
                                    ));
                                    ctx_clone.request_repaint();
                                    return;
                                }
                                match crate::chat::recall_message(&s, &to_id, is_group, &msg).await
                                {
                                    Ok(resp) if resp_error_code(&resp).is_none() => {
                                        let _ = gui_tx_clone.send(GuiEvent::MessageRecalled {
                                            thread_id: to_id,
                                            msg_id: msg.id.clone(),
                                            ts: msg.ts,
                                        });
                                    }
                                    Ok(resp) => {
                                        let err_s = format!(
                                            "server error {}",
                                            resp_error_code(&resp).unwrap_or(-1)
                                        );
                                        crate::logger::log_error("gui::recall", &err_s);
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Thu hồi thất bại trên máy chủ: {err_s}"
                                        )));
                                    }
                                    Err(e) => {
                                        let err_s = e.to_string();
                                        crate::logger::log_error("gui::recall", &err_s);
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Thu hồi thất bại trên máy chủ: {err_s}"
                                        )));
                                    }
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::EditMessageCommit {
                            account_uin,
                            to_id,
                            is_group,
                            old_msg,
                            new_text,
                            op_id,
                            draft_revision,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                if let Some(err_s) = account_mismatch_error(&s, &account_uin) {
                                    let _ = gui_tx_clone.send(GuiEvent::SendFailed {
                                        account_uin,
                                        thread_id: to_id,
                                        client_message_id: Some(format!("edit_{op_id}")),
                                        op_id,
                                        draft_revision,
                                        text: new_text.clone(),
                                        error: err_s,
                                        retry: Some(super::compose_state::FailedRetryPayload::EditCommit {
                                            old_msg,
                                            new_text,
                                        }),
                                    });
                                    ctx_clone.request_repaint();
                                    return;
                                }
                                let old_id = old_msg.id.clone();
                                let old_text = old_msg.text.clone();
                                let local_only = old_id.is_empty()
                                    || old_id.starts_with("out_")
                                    || old_id.starts_with("local_");
                                if !local_only {
                                    let _ =
                                        crate::chat::recall_message(&s, &to_id, is_group, &old_msg)
                                            .await;
                                }
                                let client_id = crate::chat::next_client_message_id();
                                let res = if is_group {
                                    crate::chat::send_group_message_with_client_id(
                                        &s, &to_id, &new_text, client_id,
                                    )
                                    .await
                                } else {
                                    crate::chat::send_message_with_client_id(
                                        &s, &to_id, &new_text, client_id,
                                    )
                                    .await
                                };
                                match res {
                                    Ok(resp) if resp_error_code(&resp).is_none() => {
                                        let msg_id = extract_msg_id(&resp);
                                        let final_id = if msg_id.is_empty() {
                                            format!("out_{client_id}")
                                        } else {
                                            msg_id
                                        };
                                        let _ = gui_tx_clone.send(GuiEvent::MessageEdited {
                                            account_uin,
                                            thread_id: to_id,
                                            old_msg_id: old_id,
                                            old_text,
                                            new_text,
                                            new_msg_id: final_id,
                                            new_ts: (crate::login::unix_now() * 1000) as i64,
                                            op_id,
                                            draft_revision,
                                        });
                                    }
                                    Ok(resp) => {
                                        let err_s = format!(
                                            "server error {}",
                                            resp_error_code(&resp).unwrap_or(0)
                                        );
                                        crate::logger::log_error("gui::edit", &err_s);
                                        let _ = gui_tx_clone.send(GuiEvent::SendFailed {
                                            account_uin,
                                            thread_id: to_id,
                                            client_message_id: Some(client_id.to_string()),
                                            op_id,
                                            draft_revision,
                                            text: new_text.clone(),
                                            error: format!("Sửa tin nhắn thất bại: {err_s}"),
                                            retry: Some(super::compose_state::FailedRetryPayload::EditCommit {
                                                old_msg,
                                                new_text,
                                            }),
                                        });
                                    }
                                    Err(e) => {
                                        let err_s = e.to_string();
                                        crate::logger::log_error("gui::edit", &err_s);
                                        let _ = gui_tx_clone.send(GuiEvent::SendFailed {
                                            account_uin,
                                            thread_id: to_id,
                                            client_message_id: Some(client_id.to_string()),
                                            op_id,
                                            draft_revision,
                                            text: new_text.clone(),
                                            error: format!("Sửa tin nhắn thất bại: {err_s}"),
                                            retry: Some(super::compose_state::FailedRetryPayload::EditCommit {
                                                old_msg,
                                                new_text,
                                            }),
                                        });
                                    }
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::SendSticker {
                            account_uin,
                            to_id,
                            sticker_id,
                            cate_id,
                            sticker_type,
                            is_group,
                            op_id,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            if cate_id == AMI_FAT_CAT_CATE_ID {
                                if let Some((_lbl, png_bytes, gif_bytes)) =
                                    get_ami_fat_cat_gif(sticker_id)
                                {
                                    tokio::spawn(async move {
                                        let idx = sticker_id.saturating_sub(999000);
                                        let gif_path =
                                            crate::account_manager::ensure_media_cache_dir()
                                                .join(format!("ami_fat_cat_{idx:02}.gif"));
                                        if !gif_path.exists() {
                                            let _ = std::fs::write(&gif_path, gif_bytes);
                                        }
                                        let key = format!("stk_{cate_id}_{sticker_id}");
                                        if let Ok(dyn_img) = image::load_from_memory(png_bytes) {
                                            let rgba = dyn_img.to_rgba8();
                                            let size =
                                                [rgba.width() as usize, rgba.height() as usize];
                                            let pixels = rgba.as_flat_samples();
                                            let color_img =
                                                egui::ColorImage::from_rgba_unmultiplied(
                                                    size,
                                                    pixels.as_slice(),
                                                );
                                            let _ = gui_tx_clone
                                                .send(GuiEvent::StickerImageReady {
                                                    key,
                                                    image: color_img,
                                                });
                                        }
                                        let s = session_clone.lock().await.clone();
                                        let client_id = crate::chat::next_client_message_id();
                                        if let Some(err_s) = account_mismatch_error(&s, &account_uin) {
                                            let _ = gui_tx_clone.send(GuiEvent::SendFailed {
                                                account_uin,
                                                thread_id: to_id,
                                                client_message_id: Some(client_id.to_string()),
                                                op_id,
                                                draft_revision: None,
                                                text: "[Nhãn dán]".into(),
                                                error: err_s,
                                                retry: None,
                                            });
                                            ctx_clone.request_repaint();
                                            return;
                                        }
                                        let ami_tag = format!("#ami_fat_cat_{idx:02}");
                                        match crate::chat::send_attachment(
                                            &s, &to_id, is_group, &gif_path, &ami_tag,
                                        )
                                        .await
                                        {
                                            Ok((_resp, cm)) => {
                                                let _ = gui_tx_clone.send(GuiEvent::StickerSent {
                                                    account_uin,
                                                    client_message_id: cm.client_message_id,
                                                    thread_id: to_id,
                                                    msg_id: cm.id,
                                                    sticker_id,
                                                    cate_id,
                                                    sticker_type,
                                                    op_id,
                                                });
                                            }
                                            Err(e) => {
                                                let err_s = e.to_string();
                                                crate::logger::log_error(
                                                    "gui::send_ami_sticker",
                                                    &err_s,
                                                );
                                                let _ = gui_tx_clone.send(GuiEvent::SendFailed {
                                                    account_uin,
                                                    thread_id: to_id,
                                                    client_message_id: Some(client_id.to_string()),
                                                    op_id,
                                                    draft_revision: None,
                                                    text: "[Nhãn dán]".into(),
                                                    error: err_s,
                                                    retry: None,
                                                });
                                            }
                                        }
                                        ctx_clone.request_repaint();
                                    });
                                    continue;
                                }
                            }
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let client_id = crate::chat::next_client_message_id();
                                if let Some(err_s) = account_mismatch_error(&s, &account_uin) {
                                    let _ = gui_tx_clone.send(GuiEvent::SendFailed {
                                        account_uin,
                                        thread_id: to_id,
                                        client_message_id: Some(client_id.to_string()),
                                        op_id,
                                        draft_revision: None,
                                        text: "[Nhãn dán]".into(),
                                        error: err_s,
                                        retry: None,
                                    });
                                    ctx_clone.request_repaint();
                                    return;
                                }
                                let res = crate::chat::send_sticker_with_client_id(
                                    &s,
                                    &to_id,
                                    sticker_id,
                                    cate_id,
                                    sticker_type,
                                    is_group, client_id)
                                .await;
                                match res {
                                    Ok(resp) => {
                                        let msg_id = resp
                                            .get("data")
                                            .and_then(|d| d.get("msgId"))
                                            .and_then(|v| match v {
                                                serde_json::Value::String(s) => Some(s.clone()),
                                                serde_json::Value::Number(n) => Some(n.to_string()),
                                                _ => None,
                                            })
                                            .unwrap_or_default();
                                        let _ = gui_tx_clone.send(GuiEvent::StickerSent {
                                            account_uin,
                                            client_message_id: client_id.to_string(),
                                            thread_id: to_id,
                                            msg_id,
                                            sticker_id,
                                            cate_id,
                                            sticker_type,
                                            op_id,
                                        });
                                        ctx_clone.request_repaint();
                                    }
                                    Err(e) => {
                                        let err_s = e.to_string();
                                        crate::logger::log_error("gui::send_sticker", &err_s);
                                        let _ = gui_tx_clone.send(GuiEvent::SendFailed {
                                            account_uin,
                                            thread_id: to_id,
                                            client_message_id: Some(client_id.to_string()),
                                            op_id,
                                            draft_revision: None,
                                            text: String::new(),
                                            error: err_s.clone(),
                                            retry: None,
                                        });
                                        if crate::session::SessionStatus::from_error(&e)
                                            == crate::session::SessionStatus::Expired
                                        {
                                            if !QR_LOGIN_ACTIVE.load(std::sync::atomic::Ordering::SeqCst)
                                                && session_matches_active(&s)
                                            {
                                                let had_login = {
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
                                                if had_login
                                                    && !QR_LOGIN_ACTIVE.swap(true, std::sync::atomic::Ordering::SeqCst)
                                                {
                                                    let _ = gui_tx_clone.send(GuiEvent::SessionExpired(
                                                        "Không thể gửi nhãn dán vì phiên zpw_sek đã hết hạn"
                                                            .into(),
                                                    ));
                                                    if let Some(tx) = WORKER_TX.get() {
                                                        let _ = tx.send(WorkerCmd::RequestQr);
                                                    }
                                                }
                                            }
                                        }
                                        ctx_clone.request_repaint();
                                    }
                                }
                            });
                        }
                        WorkerCmd::FetchZInstantCard {
                            msg_id,
                            url,
                            base_card,
                        } => {
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let fetched = if crate::chat::is_allowed_zinstant_url(&url) {
                                    fetch_and_parse_zinstant_card(&url, &base_card).await
                                } else {
                                    None
                                };
                                if let Some(card) = fetched {
                                    let uin = crate::account_manager::active_uin();
                                    let db_path = crate::store::db_path_for_account(&uin);
                                    let msg_id_db = msg_id.clone();
                                    let card_db = card.clone();
                                    let _ = tokio::task::spawn_blocking(move || {
                                        if let Ok(store) = crate::store::MessageStore::open(&db_path) {
                                            let _ = store.update_message_oa_card(&msg_id_db, &card_db);
                                        }
                                    })
                                    .await;
                                    let _ = gui_tx_clone.send(GuiEvent::ZInstantCardLoaded {
                                        msg_id,
                                        card,
                                    });
                                } else {
                                    let _ = gui_tx_clone.send(GuiEvent::StickerImageFailed {
                                        key: format!("zinst_{msg_id}"),
                                        permanent: false,
                                    });
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::FetchStickerImage { key, url } => {
                            if key.starts_with("stk_99901_") {
                                if let Some(sid) = key
                                    .strip_prefix("stk_99901_")
                                    .and_then(|s| s.parse::<u64>().ok())
                                {
                                    if let Some((_lbl, png_bytes, _gif)) = get_ami_fat_cat_gif(sid)
                                    {
                                        if let Ok(dyn_img) = image::load_from_memory(png_bytes) {
                                            let rgba = dyn_img.to_rgba8();
                                            let size =
                                                [rgba.width() as usize, rgba.height() as usize];
                                            let pixels = rgba.as_flat_samples();
                                            let color_img =
                                                egui::ColorImage::from_rgba_unmultiplied(
                                                    size,
                                                    pixels.as_slice(),
                                                );
                                            let _ = gui_tx.send(GuiEvent::StickerImageReady {
                                                key,
                                                image: color_img,
                                            });
                                            egui_ctx.request_repaint();
                                        }
                                        continue;
                                    }
                                }
                            }
                            spawn_image_decode_task(
                                session.clone(),
                                gui_tx.clone(),
                                egui_ctx.clone(),
                                media_decode_sem.clone(),
                                media_fetch_sem.clone(),
                                key.clone(),
                                key,
                                url,
                                None,
                            );
                        }
                        WorkerCmd::FetchCrispUpscale {
                            sr_key,
                            src_key,
                            url,
                            scale,
                        } => {
                            spawn_image_decode_task(
                                session.clone(),
                                gui_tx.clone(),
                                egui_ctx.clone(),
                                media_decode_sem.clone(),
                                media_fetch_sem.clone(),
                                sr_key,
                                src_key,
                                url,
                                Some(scale),
                            );
                        }
                        WorkerCmd::FetchStickerStore => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                match crate::chat::fetch_sticker_store_packs(&s).await {
                                    Ok(packs) => {
                                        let _ = gui_tx_clone
                                            .send(GuiEvent::StickerStoreLoaded(packs));
                                    }
                                    Err(e) => {
                                        crate::logger::log_error(
                                            "gui::fetch_sticker_store",
                                            &e.to_string(),
                                        );
                                        let _ = gui_tx_clone
                                            .send(GuiEvent::StickerStoreLoaded(Vec::new()));
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Không tải được kho nhãn dán: {e}"
                                        )));
                                    }
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::FetchStickerPack { cate_id, name } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                match crate::chat::fetch_sticker_pack_items(&s, cate_id, &name)
                                    .await
                                {
                                    Ok(items) => {
                                        let _ = gui_tx_clone.send(
                                            GuiEvent::StickerPackItemsLoaded {
                                                cate_id,
                                                name,
                                                items,
                                            },
                                        );
                                    }
                                    Err(e) => {
                                        crate::logger::log_error(
                                            "gui::fetch_sticker_pack",
                                            &e.to_string(),
                                        );
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Không tải được bộ nhãn \"{name}\": {e}"
                                        )));
                                    }
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::SearchStickers { request_id, keyword } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                match crate::chat::search_stickers_by_keyword(&s, &keyword).await {
                                    Ok(items) => {
                                        let missing = preload_disk_sticker_thumbnails(
                                            &items,
                                            &gui_tx_clone,
                                            24,
                                        );
                                        let _ = gui_tx_clone.send(GuiEvent::StickerSearchResults {
                                            request_id,
                                            keyword,
                                            result: Ok(items),
                                        });
                                        ctx_clone.request_repaint();
                                        prefetch_missing_sticker_thumbnails(
                                            &s.http,
                                            missing,
                                            &gui_tx_clone,
                                            &ctx_clone,
                                        )
                                        .await;
                                    }
                                    Err(e) => {
                                        crate::logger::log_error(
                                            "gui::search_stickers",
                                            &e.to_string(),
                                        );
                                        let _ = gui_tx_clone.send(GuiEvent::StickerSearchResults {
                                            request_id,
                                            keyword,
                                            result: Err(e.to_string()),
                                        });
                                        ctx_clone.request_repaint();
                                    }
                                }
                            });
                        }
                        WorkerCmd::SuggestComposerStickers { keyword } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let items = crate::chat::search_stickers_by_keyword(&s, &keyword)
                                    .await
                                    .unwrap_or_default();
                                let missing =
                                    preload_disk_sticker_thumbnails(&items, &gui_tx_clone, 16);
                                let _ =
                                    gui_tx_clone.send(GuiEvent::ComposerStickerSuggestions {
                                        keyword,
                                        items,
                                    });
                                ctx_clone.request_repaint();
                                prefetch_missing_sticker_thumbnails(
                                    &s.http,
                                    missing,
                                    &gui_tx_clone,
                                    &ctx_clone,
                                )
                                .await;
                            });
                        }
                        WorkerCmd::ParseLinkPreview { url } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                if let Ok(meta) = crate::chat::parse_link_metadata(&s, &url).await {
                                    let _ = gui_tx_clone.send(GuiEvent::LinkPreviewReady(meta));
                                    ctx_clone.request_repaint();
                                }
                            });
                        }
                        WorkerCmd::TranslateMessage {
                            thread_id,
                            msg_id,
                            text,
                            target_lang,
                            source_lang,
                            generation,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let target_norm = target_lang.trim();
                                let target_norm = if target_norm.is_empty() { "vi" } else { target_norm };
                                let manual_src = {
                                    let m = source_lang.trim();
                                    if m.is_empty() || m.eq_ignore_ascii_case("auto") {
                                        None
                                    } else {
                                        Some(m.to_ascii_lowercase())
                                    }
                                };
                                // Tách 2 nhánh để tránh Box::leak lifetime: manual dùng
                                // String sở hữu riêng, auto dùng &'static từ heuristic.
                                let send_result = if let Some(m) = manual_src {
                                    if m.eq_ignore_ascii_case(target_norm) {
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(
                                            "Tin nhắn đã đúng ngôn ngữ đích, không cần dịch".into(),
                                        ));
                                        ctx_clone.request_repaint();
                                        return;
                                    }
                                    crate::chat::translate_via_mymemory(&s.http, &text, &m, target_norm).await
                                } else {
                                    let Some(source) = crate::chat::translate_source_for_target(&text, target_norm)
                                    else {
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(
                                            "Tin nhắn đã đúng ngôn ngữ đích (hoặc quá ngắn), không cần dịch".into(),
                                        ));
                                        ctx_clone.request_repaint();
                                        return;
                                    };
                                    if source.eq_ignore_ascii_case(target_norm) {
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(
                                            "Tin nhắn đã đúng ngôn ngữ đích, không cần dịch".into(),
                                        ));
                                        ctx_clone.request_repaint();
                                        return;
                                    }
                                    crate::chat::translate_via_mymemory(&s.http, &text, source, target_norm).await
                                };
                                match send_result {
                                    Ok(translated) => {
                                        let _ = gui_tx_clone.send(GuiEvent::MessageTranslated {
                                            thread_id,
                                            msg_id,
                                            text: translated,
                                            generation,
                                        });
                                    }
                                    Err(e) => {
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "⚠️ Lỗi dịch: {e}"
                                        )));
                                    }
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::PickAttachments {
                            mode,
                            account_uin,
                            thread_id,
                            op_id,
                        } => {
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::task::spawn_blocking(move || {
                                let Some(paths) = super::attachments::pick_attachments(mode) else {
                                    return;
                                };
                                let batch = super::attachments::prepare_batch(paths);
                                let _ = gui_tx_clone.send(GuiEvent::AttachmentsPrepared {
                                    account_uin,
                                    thread_id,
                                    op_id,
                                    batch,
                                });
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::PrepareAttachments {
                            paths,
                            account_uin,
                            thread_id,
                            op_id,
                        } => {
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::task::spawn_blocking(move || {
                                let batch = super::attachments::prepare_batch(paths);
                                let _ = gui_tx_clone.send(GuiEvent::AttachmentsPrepared {
                                    account_uin,
                                    thread_id,
                                    op_id,
                                    batch,
                                });
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::SendAttachments {
                            account_uin,
                            to_id,
                            is_group,
                            paths,
                            caption,
                            hd,
                            mentions,
                            op_id,
                            draft_revision,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let paths = super::attachments::album_send_order(paths);
                                let total = paths.len();
                                let album_slots = super::attachments::plan_album_slots(&paths);
                                let caption_idx = paths.iter().position(|p| {
                                    super::attachments::is_image_path(p)
                                        || super::attachments::is_video_path(p)
                                });
                                let album_id = std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .map(|d| d.as_millis())
                                    .unwrap_or(0)
                                    .to_string();
                                for (idx, path) in paths.into_iter().enumerate() {
                                    let fname = path
                                        .file_name()
                                        .and_then(|n| n.to_str())
                                        .unwrap_or("tập tin")
                                        .to_string();
                                    let progress = if total > 1 {
                                        format!(" ({}/{total})", idx + 1)
                                    } else {
                                        String::new()
                                    };
                                    let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                        "⏳ Đang tải lên và gửi '{fname}'{progress}…"
                                    )));
                                    ctx_clone.request_repaint();
                                    let item_caption =
                                        if Some(idx) == caption_idx { caption.as_str() } else { "" };
                                    let item_mentions = if Some(idx) == caption_idx && is_group {
                                        mentions.clone()
                                    } else {
                                        Vec::new()
                                    };
                                    let layout = album_slots[idx].map(|(slot, of)| {
                                        crate::chat::MediaGroupLayout::new(album_id.clone(), slot, of)
                                    });
                                    execute_send_attachment_item(
                                        &session_clone,
                                        &gui_tx_clone,
                                        &ctx_clone,
                                        &account_uin,
                                        &to_id,
                                        is_group,
                                        path,
                                        item_caption.to_string(),
                                        hd,
                                        layout,
                                        item_mentions,
                                        op_id,
                                        draft_revision,
                                    )
                                    .await;
                                }
                                if caption_idx.is_none() && !caption.trim().is_empty() {
                                    let s = session_clone.lock().await.clone();
                                    let client_id = crate::chat::next_client_message_id();
                                    if let Some(err_s) = account_mismatch_error(&s, &account_uin) {
                                        let _ = gui_tx_clone.send(GuiEvent::SendFailed {
                                            account_uin,
                                            thread_id: to_id,
                                            client_message_id: Some(client_id.to_string()),
                                            op_id,
                                            draft_revision,
                                            text: caption.clone(),
                                            error: err_s,
                                            retry: Some(super::compose_state::FailedRetryPayload::Text {
                                                text: caption,
                                                mentions,
                                            }),
                                        });
                                        ctx_clone.request_repaint();
                                        return;
                                    }
                                    let res = if is_group {
                                        crate::chat::send_group_message_with_mentions_client_id(
                                            &s, &to_id, &caption, client_id, &mentions,
                                        )
                                        .await
                                    } else {
                                        crate::chat::send_message_with_client_id(
                                            &s, &to_id, &caption, client_id,
                                        )
                                        .await
                                    };
                                    match res {
                                        Ok(resp) => {
                                            let out_mentions = if is_group && !mentions.is_empty() {
                                                crate::chat::resolve_outgoing_mentions(
                                                    &caption, &mentions,
                                                )
                                            } else {
                                                Vec::new()
                                            };
                                            let _ = gui_tx_clone.send(GuiEvent::MessageSent {
                                                account_uin,
                                                client_message_id: client_id.to_string(),
                                                thread_id: to_id,
                                                text: caption,
                                                mentions: out_mentions,
                                                msg_id: extract_msg_id(&resp),
                                                op_id,
                                                draft_revision,
                                            });
                                        }
                                        Err(e) => {
                                            let err_s = e.to_string();
                                            crate::logger::log_error("gui::send_caption", &err_s);
                                            let _ = gui_tx_clone.send(GuiEvent::SendFailed {
                                                account_uin,
                                                thread_id: to_id,
                                                client_message_id: Some(client_id.to_string()),
                                                op_id,
                                                draft_revision,
                                                text: caption.clone(),
                                                error: err_s,
                                                retry: Some(super::compose_state::FailedRetryPayload::Text {
                                                    text: caption,
                                                    mentions,
                                                }),
                                            });
                                        }
                                    }
                                    ctx_clone.request_repaint();
                                }
                            });
                        }
                        WorkerCmd::RetryAttachment {
                            account_uin,
                            to_id,
                            is_group,
                            path,
                            caption,
                            hd,
                            album_layout,
                            mentions,
                            op_id,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                execute_send_attachment_item(
                                    &session_clone,
                                    &gui_tx_clone,
                                    &ctx_clone,
                                    &account_uin,
                                    &to_id,
                                    is_group,
                                    path,
                                    caption,
                                    hd,
                                    album_layout,
                                    mentions,
                                    op_id,
                                    None,
                                )
                                .await;
                            });
                        }
                        WorkerCmd::TriggerScreenshot {
                            account_uin,
                            thread_id,
                            op_id,
                        } => {
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::task::spawn_blocking(move || {
                                capture_screen_interactive(
                                    gui_tx_clone,
                                    ctx_clone,
                                    account_uin,
                                    thread_id,
                                    op_id,
                                );
                            });
                        }
                        WorkerCmd::SendVoice {
                            account_uin,
                            to_id,
                            is_group,
                            voice_path,
                            voice_dir,
                            mime,
                            duration_secs,
                            op_id,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                execute_send_voice_record(
                                    &session_clone,
                                    &gui_tx_clone,
                                    &ctx_clone,
                                    account_uin,
                                    to_id,
                                    is_group,
                                    voice_path,
                                    voice_dir,
                                    mime,
                                    duration_secs,
                                    op_id,
                                )
                                .await;
                            });
                        }
                        WorkerCmd::SendVoicePcm {
                            account_uin,
                            to_id,
                            is_group,
                            samples,
                            duration_secs,
                            op_id,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let client_id = crate::chat::next_client_message_id();
                                {
                                    let s = session_clone.lock().await;
                                    if let Some(err_s) = account_mismatch_error(&s, &account_uin) {
                                        let _ = gui_tx_clone.send(GuiEvent::SendFailed {
                                            account_uin,
                                            thread_id: to_id,
                                            client_message_id: Some(client_id.to_string()),
                                            op_id,
                                            draft_revision: None,
                                            text: String::new(),
                                            error: err_s,
                                            retry: Some(super::compose_state::FailedRetryPayload::VoicePcm {
                                                samples,
                                                duration_secs,
                                            }),
                                        });
                                        ctx_clone.request_repaint();
                                        return;
                                    }
                                }
                                let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(
                                    "⏳ Đang xử lý và nén tin nhắn thoại…".into(),
                                ));
                                ctx_clone.request_repaint();
                                let samples_for_enc = samples.clone();
                                let encoded = tokio::task::spawn_blocking(move || {
                                    crate::audio::encode_pcm_to_voice_record(
                                        &samples_for_enc,
                                        duration_secs,
                                    )
                                })
                                .await;
                                let rec = match encoded {
                                    Ok(Ok(r)) => r,
                                    Ok(Err(e)) => {
                                        let err_s = e.to_string();
                                        crate::logger::log_error("gui::encode_voice_pcm", &err_s);
                                        let _ = gui_tx_clone.send(GuiEvent::SendFailed {
                                            account_uin,
                                            thread_id: to_id,
                                            client_message_id: Some(client_id.to_string()),
                                            op_id,
                                            draft_revision: None,
                                            text: String::new(),
                                            error: format!("Lỗi xử lý thoại: {err_s}"),
                                            retry: Some(super::compose_state::FailedRetryPayload::VoicePcm {
                                                samples,
                                                duration_secs,
                                            }),
                                        });
                                        ctx_clone.request_repaint();
                                        return;
                                    }
                                    Err(e) => {
                                        let err_s = e.to_string();
                                        crate::logger::log_error("gui::encode_voice_pcm_join", &err_s);
                                        let _ = gui_tx_clone.send(GuiEvent::SendFailed {
                                            account_uin,
                                            thread_id: to_id,
                                            client_message_id: Some(client_id.to_string()),
                                            op_id,
                                            draft_revision: None,
                                            text: String::new(),
                                            error: format!("Lỗi xử lý thoại: {err_s}"),
                                            retry: Some(super::compose_state::FailedRetryPayload::VoicePcm {
                                                samples,
                                                duration_secs,
                                            }),
                                        });
                                        ctx_clone.request_repaint();
                                        return;
                                    }
                                };
                                execute_send_voice_record(
                                    &session_clone,
                                    &gui_tx_clone,
                                    &ctx_clone,
                                    account_uin,
                                    to_id,
                                    is_group,
                                    rec.path,
                                    rec.dir,
                                    rec.mime,
                                    rec.duration_secs,
                                    op_id,
                                )
                                .await;
                            });
                        }
                        WorkerCmd::StartCall {
                            partner_id,
                            partner_name,
                            partner_avatar,
                            is_video,
                            is_group,
                        } => {
                            let kind_label = if is_video { "Gọi video" } else { "Gọi thoại" };
                            call_bridge.make_call(
                                &partner_id,
                                &partner_name,
                                partner_avatar.as_deref(),
                                is_video,
                                is_group,
                            );
                            let status_msg = format!(
                                "📞 Đang khởi tạo {kind_label} trực tiếp (Pure-Rust) tới {partner_name} ({partner_id})…"
                            );
                            let _ = gui_tx.send(GuiEvent::StatusUpdate(status_msg));
                            egui_ctx.request_repaint();
                        }
                        WorkerCmd::AnswerCall {
                            accept,
                            cam_start_off,
                        } => {
                            call_bridge.answer_call(accept, cam_start_off);
                            egui_ctx.request_repaint();
                        }
                        WorkerCmd::SetCallMediaState {
                            is_on_mic,
                            is_on_cam,
                        } => {
                            call_bridge.set_media_state(is_on_mic, is_on_cam);
                            egui_ctx.request_repaint();
                        }
                        WorkerCmd::InviteGroupCallMembers { user_ids } => {
                            call_bridge.invite_group_members(user_ids);
                            egui_ctx.request_repaint();
                        }
                        WorkerCmd::EndCall => {
                            call_bridge.end_call();
                            let _ = gui_tx.send(GuiEvent::CallStateChanged("free".into()));
                            let _ = gui_tx.send(GuiEvent::StatusUpdate(
                                "Đã kết thúc cuộc gọi".into(),
                            ));
                            egui_ctx.request_repaint();
                        }
                        WorkerCmd::CheckFriendStatus { user_id } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                static FRIEND_STATUS_SEM: std::sync::LazyLock<
                                    tokio::sync::Semaphore,
                                > = std::sync::LazyLock::new(|| tokio::sync::Semaphore::new(3));
                                let Ok(_permit) = FRIEND_STATUS_SEM.acquire().await else {
                                    return;
                                };
                                let s = session_clone.lock().await.clone();
                                if let Ok((status, is_oa)) =
                                    crate::chat::check_friendship_or_oa(&s, &user_id).await
                                {
                                    if !session_matches_active(&s) {
                                        return;
                                    }
                                    let online_opt = if is_oa {
                                        None
                                    } else {
                                        crate::chat::get_user_online_status(&s, &user_id).await.ok()
                                    };
                                    if session_matches_active(&s) {
                                        let _ = gui_tx_clone.send(GuiEvent::FriendStatusChecked {
                                            user_id,
                                            status,
                                            online: online_opt,
                                            is_oa,
                                        });
                                        ctx_clone.request_repaint();
                                    }
                                }
                            });
                        }
                        WorkerCmd::AcceptFriend { user_id, user_name } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                match crate::chat::accept_friend_request(&s, &user_id).await {
                                    Ok(_) => {
                                        let _ = gui_tx_clone.send(GuiEvent::FriendStatusChecked {
                                            user_id,
                                            status: crate::chat::FriendshipStatus::Friend,
                                            online: None,
                                            is_oa: false,
                                        });
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Đã đồng ý kết bạn với {user_name}!"
                                        )));
                                    }
                                    Err(e) => {
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Không thể đồng ý kết bạn với {user_name}: {e}"
                                        )));
                                    }
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::RejectFriend { user_id, user_name } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                if crate::chat::reject_friend_request(&s, &user_id)
                                    .await
                                    .is_ok()
                                {
                                    let _ = gui_tx_clone.send(GuiEvent::FriendStatusChecked {
                                        user_id,
                                        status: crate::chat::FriendshipStatus::Stranger,
                                        online: None,
                                        is_oa: false,
                                    });
                                    let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                        "Đã từ chối lời mời kết bạn của {user_name}."
                                    )));
                                    ctx_clone.request_repaint();
                                }
                            });
                        }
                        WorkerCmd::UndoFriend { user_id, user_name } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                if crate::chat::undo_friend_request(&s, &user_id).await.is_ok() {
                                    let _ = gui_tx_clone.send(GuiEvent::FriendStatusChecked {
                                        user_id,
                                        status: crate::chat::FriendshipStatus::Stranger,
                                        online: None,
                                        is_oa: false,
                                    });
                                    let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                        "Đã hủy lời mời kết bạn tới {user_name}."
                                    )));
                                    ctx_clone.request_repaint();
                                }
                            });
                        }
                        WorkerCmd::AddFriend { user_id, user_name } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                // Check if there is an incoming request we can accept directly
                                if crate::chat::accept_friend_request(&s, &user_id).await.is_ok() {
                                    let _ = gui_tx_clone.send(GuiEvent::FriendStatusChecked {
                                        user_id,
                                        status: crate::chat::FriendshipStatus::Friend,
                                        online: None,
                                        is_oa: false,
                                    });
                                    let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                        "Đã đồng ý kết bạn với {user_name}! Bạn có thể gọi lại ngay."
                                    )));
                                    ctx_clone.request_repaint();
                                    return;
                                }
                                match crate::chat::send_friend_request(
                                    &s,
                                    &user_id,
                                    "Xin chào, kết bạn với mình nhé!",
                                )
                                .await
                                {
                                    Ok(_) => {
                                        let _ = gui_tx_clone.send(GuiEvent::FriendStatusChecked {
                                            user_id: user_id.clone(),
                                            status: crate::chat::FriendshipStatus::OutgoingPending,
                                            online: None,
                                            is_oa: false,
                                        });
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Đã gửi lời mời kết bạn tới {user_name} ({user_id})."
                                        )));
                                    }
                                    Err(e) => {
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Không thể gửi lời mời kết bạn tới {user_name}: {e}"
                                        )));
                                    }
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::LookupPhone { request_id, phone } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                match crate::chat::find_user_by_phone(&s, &phone).await {
                                    Ok(profile) => {
                                        let _ = gui_tx_clone.send(GuiEvent::PhoneLookupSuccess {
                                            request_id,
                                            result: profile,
                                        });
                                    }
                                    Err(e) => {
                                        crate::logger::log_error(
                                            "gui::lookup_phone",
                                            &e.to_string(),
                                        );
                                        let _ = gui_tx_clone.send(GuiEvent::PhoneLookupFailed {
                                            request_id,
                                            error: e.to_string(),
                                        });
                                    }
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::LoginPassword { phone, pass } => {
                            let session_clone = session.clone();
                            let poll_clone = poll_state.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            if let Some(task) = current_password_task.take() {
                                task.abort();
                            }
                            current_password_task = Some(tokio::spawn(async move {
                                let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(
                                    "Đang xác thực tài khoản…".into(),
                                ));
                                ctx_clone.request_repaint();
                                let mut s = session_clone.lock().await;
                                match crate::login::login_by_password(&mut s, &phone, &pass, "VN")
                                    .await
                                {
                                    Ok(_) => {
                                        QR_LOGIN_ACTIVE.store(false, std::sync::atomic::Ordering::SeqCst);
                                        bump_poll_reset_epoch();
                                        if let Ok(info) = crate::login::get_login_info(&s).await {
                                            if let Some(cfg) = info.get("data") {
                                                crate::login::apply_login_config(&mut s, cfg);
                                                s.apply_server_info(cfg);
                                                // Labels the account when no profile name is known.
                                                if let Some(ref mut li) = s.login {
                                                    li.phone = crate::session::display_phone(&phone);
                                                }
                                                let _ = s.save_to_file("session.json");

                                                let uin = s
                                                    .login
                                                    .as_ref()
                                                    .map(|l| l.uin.clone())
                                                    .unwrap_or_default();
                                                crate::account_manager::set_active_uin(&uin);
                                                crate::history_sync::reset_for_account_switch();
                                                if let Ok(mut kt) = KNOWN_THREADS.lock() {
                                                    kt.clear();
                                                }
                                                let _ = crate::account_manager::save_current_account_snapshot(&uin);
                                                let name = s
                                                    .login
                                                    .as_ref()
                                                    .map(|l| l.display_name.clone())
                                                    .unwrap_or_default();
                                                let u_ava = s
                                                    .login
                                                    .as_ref()
                                                    .map(|l| l.avatar.clone())
                                                    .filter(|a| !a.is_empty());
                                                let u_s2m = s
                                                    .login
                                                    .as_ref()
                                                    .map(|l| l.send2me_id.clone())
                                                    .unwrap_or_default();
                                                let _ = gui_tx_clone.send(GuiEvent::LoginSuccess {
                                                    name,
                                                    uin: uin.clone(),
                                                    send2me_id: u_s2m,
                                                    avatar: u_ava,
                                                });
                                                ctx_clone.request_repaint();

                                                let mut list: Vec<Thread> = Vec::new();
                                                if let Ok((friends, friend_ids)) =
                                                    crate::chat::get_friends_with_ids(&s).await
                                                {
                                                    if session_matches_active(&s) {
                                                        crate::chat::save_friend_ids_cache_for(&uin, &friend_ids);
                                                        emit_friends_loaded(&gui_tx_clone, &uin, friend_ids);
                                                    }
                                                    for ft in friends {
                                                        if let Some(ex) =
                                                            list.iter_mut().find(|t| t.id == ft.id)
                                                        {
                                                            crate::chat::adopt_thread_name(
                                                                ex,
                                                                ft.name,
                                                                ft.presentation.contact_name,
                                                            );
                                                            if crate::chat::should_replace_avatar(
                                                                ex.avatar.as_deref(),
                                                                ft.avatar.as_deref(),
                                                            ) {
                                                                ex.avatar = ft.avatar;
                                                            }
                                                            ex.is_group =
                                                                ex.is_group || ft.is_group;
                                                        } else {
                                                            list.push(ft);
                                                        }
                                                    }
                                                }
                                                if let Ok(groups) =
                                                    crate::chat::get_groups(&s).await
                                                {
                                                    for gt in groups {
                                                        if let Some(ex) =
                                                            list.iter_mut().find(|t| t.id == gt.id)
                                                        {
                                                            if !gt.name.is_empty() {
                                                                ex.name = gt.name;
                                                            }
                                                            if crate::chat::should_replace_avatar(
                                                                ex.avatar.as_deref(),
                                                                gt.avatar.as_deref(),
                                                            ) {
                                                                ex.avatar = gt.avatar;
                                                            }
                                                            ex.presentation.posting_restricted = gt.presentation.posting_restricted;
                                                            ex.is_group = true;
                                                        } else {
                                                            list.push(gt);
                                                        }
                                                    }
                                                }
                                                let db_path = crate::store::db_path_for_account(&uin);
                                                crate::store::load_history_into_threads(
                                                    &db_path,
                                                    &mut list,
                                                    crate::store::MessageStore::PRELOAD_MSGS,
                                                );
                                                {
                                                    let mut ps = poll_clone.lock().await;
                                                    *ps = crate::chat::PollState::default();
                                                    let _ = crate::chat::poll_new_messages(
                                                        &s, &mut ps, &mut list,
                                                    )
                                                    .await;
                                                }
                                                sync_mute_snapshot_for_session(
                                                    &s,
                                                    &mut list,
                                                    &gui_tx_clone,
                                                )
                                                .await;
                                                let sync_snapshot = list.clone();
                                                if session_matches_active(&s) {
                                                    let _ = gui_tx_clone
                                                        .send(GuiEvent::ThreadsUpdated(list));
                                                    ctx_clone.request_repaint();

                                                    if let Some(wtx) = WORKER_TX.get() {
                                                        let _ = wtx.send(
                                                            WorkerCmd::SyncPhoneMessages {
                                                                threads: sync_snapshot,
                                                                mode: crate::history_sync::PhoneSyncMode::BackgroundServerOnly,
                                                            },
                                                        );
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    Err(e) => {
                                        let _ = gui_tx_clone
                                            .send(GuiEvent::LoginFailed(e.to_string()));
                                        ctx_clone.request_repaint();
                                    }
                                }
                            }));
                        }
                        WorkerCmd::CheckForUpdates { silent } => {
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let res = super::updater_worker::fetch_github_latest_release().await;
                                let _ = gui_tx_clone.send(GuiEvent::UpdateCheckFinished {
                                    result: res,
                                    silent,
                                });
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::DownloadAndApplyUpdate {
                            download_url,
                            asset_name,
                            target_version,
                            expected_sha256,
                        } => {
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let _ = gui_tx_clone.send(GuiEvent::UpdateDownloadStatus {
                                    downloading: true,
                                    message: if crate::i18n::is_english() {
                                        format!("Downloading update v{target_version}…")
                                    } else {
                                        format!("Đang tải bản cập nhật v{target_version}…")
                                    },
                                });
                                ctx_clone.request_repaint();
                                match super::updater_worker::apply_github_release_update(
                                    &download_url,
                                    &asset_name,
                                    &target_version,
                                    expected_sha256.as_deref(),
                                    &gui_tx_clone,
                                    &ctx_clone,
                                )
                                .await
                                {
                                    Ok(restarting) => {
                                        if restarting {
                                            let _ = gui_tx_clone.send(
                                                GuiEvent::UpdateAppliedAndRestarting(target_version),
                                            );
                                        } else {
                                            let _ = gui_tx_clone.send(
                                                GuiEvent::UpdateDownloadStatus {
                                                    downloading: false,
                                                    message: if crate::i18n::is_english() {
                                                        format!(
                                                            "Downloaded and launched installer {asset_name} (v{target_version})"
                                                        )
                                                    } else {
                                                        format!(
                                                            "Đã tải và mở bộ cài đặt {asset_name} (v{target_version})"
                                                        )
                                                    },
                                                },
                                            );
                                        }
                                    }
                                    Err(e) => {
                                        let _ = gui_tx_clone.send(GuiEvent::UpdateDownloadStatus {
                                            downloading: false,
                                            message: if crate::i18n::is_english() {
                                                format!("Update error: {e}")
                                            } else {
                                                format!("Lỗi cập nhật: {e}")
                                            },
                                        });
                                    }
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::FetchSocialProfile { target_uid } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let res = s
                                    .get_friend_social_profile(&target_uid)
                                    .await
                                    .map_err(|e| e.to_string());
                                let _ = gui_tx_clone.send(GuiEvent::SocialProfileLoaded(res));
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::FetchGroupMembers { group_id } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                if let Ok((info_map, _)) = crate::chat::fetch_group_profiles(&s, &[group_id.clone()]).await {
                                    if let Some(info) = info_map.get(&group_id) {
                                        let mut member_uids: Vec<String> = Vec::new();
                                        if let Some(arr) = info.get("memVerList").and_then(serde_json::Value::as_array) {
                                            for item in arr {
                                                if let Some(s_val) = item.as_str() {
                                                    let uid = s_val.split('_').next().unwrap_or("").trim();
                                                    if !uid.is_empty() && !member_uids.contains(&uid.to_string()) {
                                                        member_uids.push(uid.to_string());
                                                    }
                                                }
                                            }
                                        }
                                        let creator_id = crate::chat::pick_str(info, &["creatorId"]).unwrap_or_default();
                                        if !creator_id.is_empty() && !member_uids.contains(&creator_id) {
                                            member_uids.insert(0, creator_id.clone());
                                        }
                                        let mut admin_ids: Vec<String> = Vec::new();
                                        if let Some(admins) = info.get("adminIds").and_then(serde_json::Value::as_array) {
                                            for a in admins {
                                                if let Some(aid) = a.as_str() {
                                                    let aid_s = aid.to_string();
                                                    if !member_uids.contains(&aid_s) {
                                                        member_uids.push(aid_s.clone());
                                                    }
                                                    if !admin_ids.contains(&aid_s) {
                                                        admin_ids.push(aid_s);
                                                    }
                                                }
                                            }
                                        }
                                        let mut profiles = serde_json::Map::new();
                                        for chunk in member_uids.chunks(50) {
                                            if let Ok(mp) = crate::chat::get_mini_profiles(&s, chunk).await {
                                                for (k, v) in mp {
                                                    profiles.insert(k, v);
                                                }
                                            }
                                        }
                                        let mut members = Vec::new();
                                        for uid in &member_uids {
                                            let mut m_name = "Thành viên".to_string();
                                            let mut m_ava = None;
                                            if let Some(p) = profiles.get(uid) {
                                                if let Some(n) = crate::chat::pick_str(p, &["displayName", "zaloName", "name"]) {
                                                    if !n.is_empty() {
                                                        m_name = n;
                                                    }
                                                }
                                                if let Some(a) = crate::chat::pick_str(p, &["avatar", "avt"]) {
                                                    if !a.is_empty() && !a.ends_with("/default") {
                                                        m_ava = Some(a);
                                                    }
                                                }
                                            }
                                            let role = if uid == &creator_id {
                                                "creator".to_string()
                                            } else if admin_ids.contains(uid) {
                                                "admin".to_string()
                                            } else {
                                                "member".to_string()
                                            };
                                            members.push(crate::chat::SidebarMember {
                                                id: uid.clone(),
                                                name: m_name,
                                                avatar: m_ava,
                                                role,
                                            });
                                        }
                                        let _ = gui_tx_clone.send(GuiEvent::GroupMembersLoaded {
                                            group_id,
                                            members,
                                        });
                                        ctx_clone.request_repaint();
                                        return;
                                    }
                                }
                                let _ = gui_tx_clone.send(GuiEvent::GroupMembersLoaded {
                                    group_id,
                                    members: Vec::new(),
                                });
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::FetchMySocialAvatars { page, count } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let res = s
                                    .get_my_social_avatar_list(page, count)
                                    .await
                                    .map_err(|e| e.to_string());
                                let _ = gui_tx_clone.send(GuiEvent::SocialAvatarsLoaded(res));
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::FetchTimelineFeed {
                            friend_uids,
                            shared_media_by_uid,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let res = s
                                    .fetch_timeline_feed(&friend_uids, &shared_media_by_uid)
                                    .await
                                    .map_err(|e| e.to_string());
                                let _ = gui_tx_clone.send(GuiEvent::SocialTimelineLoaded(res));
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::SyncPhoneMessages { threads, mode } => {
                            spawn_sync_phone_messages(
                                threads,
                                mode,
                                &session,
                                &poll_state,
                                &gui_tx,
                                &egui_ctx,
                            );
                        }
                        WorkerCmd::SetProxy { proxy_url } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let res = {
                                    let mut s = session_clone.lock().await;
                                    let r = s
                                        .set_proxy(Some(&proxy_url))
                                        .map_err(|e| e.to_string());
                                    if r.is_ok() {
                                        let _ = s.save_to_file("session.json");
                                    }
                                    r
                                };
                                let _ = gui_tx_clone.send(GuiEvent::ProxyUpdated(res));
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::DownloadFile {
                            msg_id,
                            url,
                            file_name,
                            download_dir,
                            local_path,
                            open_after,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let (client, uin) = {
                                    let s = session_clone.lock().await;
                                    (
                                        s.http.clone(),
                                        s.login.as_ref().map(|l| l.uin.clone()).unwrap_or_default(),
                                    )
                                };
                                let res = download_attachment_with_target(
                                    &client,
                                    &url,
                                    &file_name,
                                    &download_dir,
                                    &uin,
                                    local_path.as_deref(),
                                    open_after,
                                )
                                .await;
                                let _ = gui_tx_clone.send(GuiEvent::FileDownloaded {
                                    msg_id,
                                    open_after,
                                    res,
                                });
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::SaveMedia { url, file_name } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let client = session_clone.lock().await.http.clone();
                                let result =
                                    save_media_to_downloads(&client, &url, &file_name).await;
                                let _ = gui_tx_clone.send(GuiEvent::MediaSaved { url, result });
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::FetchDocPreview {
                            msg_id,
                            url,
                            file_name,
                            local_path,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let res = if let Some(lp) =
                                    local_path.as_deref().filter(|s| !s.trim().is_empty())
                                {
                                    read_local_preview_bytes(std::path::PathBuf::from(lp)).await
                                } else {
                                    let client = { session_clone.lock().await.http.clone() };
                                    download_preview_bytes(&client, &url).await
                                };
                                match res {
                                    Ok(bytes) => {
                                        let ext = crate::chat::attachment_file_extension(&file_name);
                                        // Extract trên blocking thread (zip/pdf CPU-bound).
                                        let extracted = tokio::task::spawn_blocking(move || {
                                            crate::doc_preview::extract_text(&bytes, &ext)
                                        })
                                        .await
                                        .map_err(|e| format!("Lỗi tác vụ trích text: {e}"))
                                        .and_then(|r| r);
                                        match extracted {
                                            Ok(text) => {
                                                let _ = gui_tx_clone.send(
                                                    GuiEvent::DocPreviewReady { msg_id, text },
                                                );
                                            }
                                            Err(err) => {
                                                let _ = gui_tx_clone.send(
                                                    GuiEvent::DocPreviewFailed { msg_id, err },
                                                );
                                            }
                                        }
                                    }
                                    Err(err) => {
                                        let _ = gui_tx_clone
                                            .send(GuiEvent::DocPreviewFailed { msg_id, err });
                                    }
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::FetchVideoThumbnail { key, url } => {
                            const MAX_VIDEO_THUMB_BYTES: usize = 4 * 1024 * 1024;
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                if !crate::media::is_ffmpeg_available()
                                    || !crate::chat::is_safe_external_url(&url)
                                {
                                    let _ = gui_tx_clone.send(GuiEvent::StickerImageFailed {
                                        key,
                                        permanent: false,
                                    });
                                    ctx_clone.request_repaint();
                                    return;
                                }
                                let Ok(_permit) = VIDEO_THUMB_SEM.acquire().await else {
                                    let _ = gui_tx_clone.send(GuiEvent::StickerImageFailed {
                                        key,
                                        permanent: false,
                                    });
                                    ctx_clone.request_repaint();
                                    return;
                                };
                                let client = { session_clone.lock().await.http.clone() };
                                let bytes = match client
                                    .get(&url)
                                    .timeout(std::time::Duration::from_secs(30))
                                    .header(reqwest::header::RANGE, "bytes=0-4194303")
                                    .send()
                                    .await
                                {
                                    Ok(mut resp) if resp.status().is_success() => {
                                        let mut buf = Vec::new();
                                        loop {
                                            match resp.chunk().await {
                                                Ok(Some(chunk)) => {
                                                    let remaining = MAX_VIDEO_THUMB_BYTES
                                                        .saturating_sub(buf.len());
                                                    if remaining == 0 {
                                                        break;
                                                    }
                                                    let take = chunk.len().min(remaining);
                                                    buf.extend_from_slice(&chunk[..take]);
                                                    if buf.len() >= MAX_VIDEO_THUMB_BYTES {
                                                        break;
                                                    }
                                                }
                                                Ok(None) => break,
                                                Err(_) => {
                                                    buf.clear();
                                                    break;
                                                }
                                            }
                                        }
                                        if buf.is_empty() {
                                            None
                                        } else {
                                            Some(buf)
                                        }
                                    }
                                    _ => None,
                                };
                                let Some(bytes) = bytes else {
                                    let _ = gui_tx_clone.send(GuiEvent::StickerImageFailed {
                                        key,
                                        permanent: false,
                                    });
                                    ctx_clone.request_repaint();
                                    return;
                                };
                                let frame = tokio::task::spawn_blocking(move || {
                                    extract_first_video_frame(&bytes)
                                })
                                .await
                                .ok()
                                .flatten();
                                let Some(rgba) = frame else {
                                    let _ = gui_tx_clone.send(GuiEvent::StickerImageFailed {
                                        key,
                                        permanent: false,
                                    });
                                    ctx_clone.request_repaint();
                                    return;
                                };
                                let size = [rgba.width() as usize, rgba.height() as usize];
                                let pixels = rgba.as_flat_samples();
                                let color_img = egui::ColorImage::from_rgba_unmultiplied(
                                    size,
                                    pixels.as_slice(),
                                );
                                let _ = gui_tx_clone.send(GuiEvent::StickerImageReady {
                                    key,
                                    image: color_img,
                                });
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::DownloadVideoForPlayback { url, target_path } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let result = if !crate::chat::is_safe_external_url(&url) {
                                    Err("URL video không hợp lệ hoặc không an toàn".to_string())
                                } else {
                                    let client = session_clone.lock().await.http.clone();
                                    download_video_for_playback(&client, &url, target_path).await
                                };
                                let _ = gui_tx_clone
                                    .send(GuiEvent::VideoDownloadFinished { url, result });
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::PlayVoiceAttachment {
                            url,
                            file_name,
                            msg_id,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                if !crate::chat::is_safe_external_url(&url) {
                                    let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(
                                        "⚠️ URL tin nhắn thoại không hợp lệ hoặc không an toàn"
                                            .to_string(),
                                    ));
                                    ctx_clone.request_repaint();
                                    return;
                                }
                                let (client, uin) = {
                                    let s = session_clone.lock().await;
                                    (
                                        s.http.clone(),
                                        s.login
                                            .as_ref()
                                            .map(|l| l.uin.clone())
                                            .unwrap_or_else(crate::account_manager::active_uin),
                                    )
                                };
                                if let Err(err) = download_and_play_voice(
                                    &client,
                                    &uin,
                                    &url,
                                    &file_name,
                                    &msg_id,
                                )
                                .await
                                {
                                    let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                        "⚠️ {err}"
                                    )));
                                    ctx_clone.request_repaint();
                                }
                            });
                        }
                        WorkerCmd::PickDownloadDir => {
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let res = tokio::task::spawn_blocking(|| {
                                    match super::messages::pick_native_folder_dialog_result(
                                        "Chọn thư mục lưu file tải về",
                                    ) {
                                        super::messages::FolderPick::Picked(dir) => Ok(Some(dir)),
                                        super::messages::FolderPick::Cancelled => Ok(None),
                                        super::messages::FolderPick::LaunchFailed(e) => Err(e),
                                    }
                                })
                                .await
                                .unwrap_or_else(|e| {
                                    Err(format!("Lỗi mở hộp thoại chọn thư mục: {e}"))
                                });
                                let _ = gui_tx_clone.send(GuiEvent::DownloadDirPicked(res));
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::PickAndRelocateStorageRoot => {
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let res = tokio::task::spawn_blocking(|| {
                                    match super::messages::pick_native_folder_dialog_result(
                                        "Chọn vị trí lưu trữ dữ liệu Zalo (Media & Bộ nhớ đệm)",
                                    ) {
                                        super::messages::FolderPick::Picked(dir) => {
                                            crate::storage_manager::relocate_storage_root(&dir)
                                                .map(|()| Some(dir))
                                        }
                                        super::messages::FolderPick::Cancelled => Ok(None),
                                        super::messages::FolderPick::LaunchFailed(e) => Err(e),
                                    }
                                })
                                .await
                                .unwrap_or_else(|e| {
                                    Err(format!("Lỗi chuyển vị trí lưu trữ: {e}"))
                                });
                                let _ = gui_tx_clone.send(GuiEvent::StorageRootRelocated(res));
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::PickAndImportHistory {
                            pick_folder,
                            db_path,
                            account_uin,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let extra_keys = resolve_zalo_db_keys(&session_clone).await;
                                let db_for_task = db_path.clone();
                                let result = tokio::task::spawn_blocking(
                                    move || -> Result<Option<crate::store::ImportReport>, String> {
                                        let src = if pick_folder {
                                            match super::messages::pick_native_folder_dialog_result(
                                                "Chọn thư mục dữ liệu Zalo để nhập",
                                            ) {
                                                super::messages::FolderPick::Picked(dir) => {
                                                    Some(dir)
                                                }
                                                super::messages::FolderPick::Cancelled => None,
                                                super::messages::FolderPick::LaunchFailed(e) => {
                                                    return Err(e)
                                                }
                                            }
                                        } else {
                                            super::attachments::pick_single_file()
                                        };
                                        let Some(src_path) = src else {
                                            return Ok(None);
                                        };
                                        let summary =
                                            crate::store::import_history_from_path_for_account_with_keys(
                                                &src_path,
                                                &db_for_task,
                                                &account_uin,
                                                &extra_keys,
                                            )
                                            .map_err(|e| e.to_string())?;
                                        Ok(Some(summary))
                                    },
                                )
                                .await
                                .unwrap_or_else(|e| {
                                    Err(format!("Lỗi tác vụ nhập lịch sử: {e}"))
                                });
                                let _ = gui_tx_clone
                                    .send(GuiEvent::HistoryImportFinished { db_path, result });
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::MigrateFromZaloPc {
                            account_uin,
                            db_path,
                            copy_received_files,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let extra_keys = resolve_zalo_db_keys(&session_clone).await;
                                let db_for_task = db_path.clone();
                                let result = tokio::task::spawn_blocking(move || {
                                    crate::store::migrate_from_zalo_pc_with_keys(
                                        &account_uin,
                                        &db_for_task,
                                        copy_received_files,
                                        &extra_keys,
                                    )
                                    .map_err(|e| e.to_string())
                                })
                                .await
                                .unwrap_or_else(|e| {
                                    Err(format!("Lỗi tác vụ di chuyển Zalo PC: {e}"))
                                });
                                let _ = gui_tx_clone.send(GuiEvent::ZaloPcMigrationFinished {
                                    db_path,
                                    result,
                                });
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::SendTyping {
                            thread_id,
                            is_group,
                        } => {
                            let session_clone = session.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let _ = crate::chat::send_typing_indicator(&s, &thread_id, is_group).await;
                            });
                        }
                        WorkerCmd::SendSeen {
                            thread_id,
                            is_group,
                            last_msg_id,
                        } => {
                            let session_clone = session.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let _ = crate::chat::send_seen_v2(&s, &thread_id, is_group, &last_msg_id).await;
                            });
                        }
                    }
                }
            });
        })
    {
        let _ = gui_tx_spawn_err.send(GuiEvent::StatusUpdate(format!(
            "Không thể khởi tạo luồng nền zalo-worker: {err}"
        )));
    }
}

fn emit_friends_loaded(gui_tx: &GuiTx, account_uin: &str, friend_ids: Vec<String>) {
    let _ = gui_tx.send(GuiEvent::FriendsLoaded {
        account_uin: account_uin.to_string(),
        friend_ids,
    });
}

/// Stream an HTTP response body chunk-by-chunk directly into a newly created unique file on disk,
/// using a bounded channel so RAM stays O(1) regardless of file size.
/// Automatically removes the partial file if any network or disk I/O error occurs.
pub(crate) async fn stream_response_to_unique_file(
    resp: &mut reqwest::Response,
    target_dir: std::path::PathBuf,
    file_name: String,
) -> Result<(String, std::path::PathBuf), String> {
    let (file, final_name, dest_path) = tokio::task::spawn_blocking(move || {
        crate::storage_manager::create_unique_file_atomic(&target_dir, &file_name)
    })
    .await
    .map_err(|e| format!("Lỗi tác vụ tạo file: {e}"))??;

    let (tx, mut rx) = tokio::sync::mpsc::channel::<Option<Vec<u8>>>(4);
    let writer_path = dest_path.clone();
    let writer_task = tokio::task::spawn_blocking(move || -> Result<(), String> {
        use std::io::Write;
        let _io_guard = crate::storage_manager::acquire_storage_write_guard();

        let mut writer = std::io::BufWriter::with_capacity(64 * 1024, file);
        let mut completed = false;
        while let Some(msg) = rx.blocking_recv() {
            match msg {
                Some(chunk) => {
                    if let Err(e) = writer.write_all(&chunk) {
                        drop(writer);
                        let _ = std::fs::remove_file(&writer_path);
                        return Err(format!("Không thể ghi tập tin: {e}"));
                    }
                }
                None => {
                    completed = true;
                    break;
                }
            }
        }
        if !completed {
            drop(writer);
            let _ = std::fs::remove_file(&writer_path);
            return Err("Quá trình tải tập tin bị gián đoạn.".to_string());
        }
        if let Err(e) = writer.flush() {
            drop(writer);
            let _ = std::fs::remove_file(&writer_path);
            return Err(format!("Không thể ghi tập tin: {e}"));
        }
        Ok(())
    });

    let mut stream_err: Option<String> = None;
    loop {
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                if tx.send(Some(chunk.to_vec())).await.is_err() {
                    break;
                }
            }
            Ok(None) => {
                let _ = tx.send(None).await;
                break;
            }
            Err(e) => {
                stream_err = Some(format!("Lỗi đọc dữ liệu tập tin: {e}"));
                break;
            }
        }
    }
    drop(tx);

    let writer_res = writer_task
        .await
        .map_err(|e| format!("Lỗi tác vụ lưu file: {e}"));
    if let Some(err) = stream_err {
        return Err(err);
    }
    writer_res??;
    Ok((final_name, dest_path))
}

/// Stream a playback video directly into a `.mp4.part` file bounded at 512 MiB and rename
/// into `target_path` only after full transfer completes.
async fn download_video_for_playback(
    client: &reqwest::Client,
    url: &str,
    target_path: std::path::PathBuf,
) -> Result<std::path::PathBuf, String> {
    if !crate::chat::is_safe_external_url(url) {
        return Err("Đường dẫn video không an toàn hoặc không hợp lệ".to_string());
    }
    const MAX_VIDEO_PLAYBACK_BYTES: u64 = 512 * 1024 * 1024;
    let mut resp = client
        .get(url)
        .timeout(std::time::Duration::from_secs(180))
        .send()
        .await
        .map_err(|e| format!("Không thể tải video: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Máy chủ trả về mã HTTP {}", resp.status()));
    }
    if resp
        .content_length()
        .is_some_and(|len| len > MAX_VIDEO_PLAYBACK_BYTES)
    {
        return Err("Video vượt quá giới hạn 512 MB".to_string());
    }

    let (tx, mut rx) = tokio::sync::mpsc::channel::<Option<Vec<u8>>>(4);
    let target_clone = target_path.clone();
    let writer_task = tokio::task::spawn_blocking(move || -> Result<std::path::PathBuf, String> {
        use std::io::Write;
        let _io_guard = crate::storage_manager::acquire_storage_write_guard();
        let part_path = target_clone.with_extension("mp4.part");
        if let Some(parent) = part_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Không thể tạo thư mục video: {e}"))?;
        }
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&part_path)
            .map_err(|e| format!("Không thể tạo tệp video tạm: {e}"))?;
        let mut writer = std::io::BufWriter::with_capacity(64 * 1024, file);
        let mut total_written: u64 = 0;
        let mut completed = false;
        while let Some(msg) = rx.blocking_recv() {
            match msg {
                Some(chunk) => {
                    let next_total = total_written.saturating_add(chunk.len() as u64);
                    if next_total > MAX_VIDEO_PLAYBACK_BYTES {
                        drop(writer);
                        let _ = std::fs::remove_file(&part_path);
                        return Err("Video vượt quá giới hạn 512 MB".to_string());
                    }
                    if let Err(e) = writer.write_all(&chunk) {
                        drop(writer);
                        let _ = std::fs::remove_file(&part_path);
                        return Err(format!("Không thể ghi video: {e}"));
                    }
                    total_written = next_total;
                }
                None => {
                    completed = true;
                    break;
                }
            }
        }
        if !completed {
            drop(writer);
            let _ = std::fs::remove_file(&part_path);
            return Err("Quá trình tải video bị gián đoạn.".to_string());
        }
        if total_written == 0 {
            drop(writer);
            let _ = std::fs::remove_file(&part_path);
            return Err("Tệp video tải về rỗng.".to_string());
        }
        if let Err(e) = writer.flush() {
            drop(writer);
            let _ = std::fs::remove_file(&part_path);
            return Err(format!("Không thể ghi video: {e}"));
        }
        drop(writer);
        if let Err(e) = std::fs::rename(&part_path, &target_clone) {
            let _ = std::fs::remove_file(&part_path);
            return Err(format!("Không thể lưu video: {e}"));
        }
        Ok(target_clone)
    });

    let mut streamed_bytes: u64 = 0;
    let mut stream_err: Option<String> = None;
    loop {
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                let next_total = streamed_bytes.saturating_add(chunk.len() as u64);
                if next_total > MAX_VIDEO_PLAYBACK_BYTES {
                    stream_err = Some("Video vượt quá giới hạn 512 MB".to_string());
                    break;
                }
                streamed_bytes = next_total;
                if tx.send(Some(chunk.to_vec())).await.is_err() {
                    break;
                }
            }
            Ok(None) => {
                let _ = tx.send(None).await;
                break;
            }
            Err(e) => {
                stream_err = Some(format!("Lỗi đọc dữ liệu video: {e}"));
                break;
            }
        }
    }
    drop(tx);

    let writer_res = writer_task
        .await
        .map_err(|e| format!("Lỗi tác vụ lưu video: {e}"));
    if let Some(err) = stream_err {
        return Err(err);
    }
    writer_res?
}

/// Sanitize a voice message id and attachment filename into a safe single-segment ASCII name.
fn sanitize_voice_file_name(msg_id: &str, file_name: &str, url: &str) -> String {
    let clean = crate::chat::resolve_attachment_file_name(Some(file_name), file_name, url);
    let safe_msg_id: String = msg_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    let safe_msg_id = if safe_msg_id.is_empty() {
        "voice".to_string()
    } else {
        safe_msg_id
    };
    let mut safe_clean: String = clean
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    while safe_clean.contains("..") {
        safe_clean = safe_clean.replace("..", "_");
    }
    let safe_clean = safe_clean.trim_matches('.');
    let bounded_clean = if safe_clean.len() > 120 {
        match safe_clean.rsplit_once('.') {
            Some((stem, ext)) if !ext.is_empty() && ext.len() <= 16 => {
                let stem_keep = 120usize.saturating_sub(ext.len() + 1);
                let stem_part: String = stem.chars().take(stem_keep).collect();
                if stem_part.is_empty() {
                    format!("audio.{ext}")
                } else {
                    format!("{stem_part}.{ext}")
                }
            }
            _ => safe_clean.chars().take(120).collect(),
        }
    } else {
        safe_clean.to_string()
    };
    if bounded_clean.is_empty() {
        format!("voice_{safe_msg_id}.m4a")
    } else {
        format!("voice_{safe_msg_id}_{bounded_clean}")
    }
}

/// Stream a voice attachment bounded at 16 MiB, write atomically inside `Voices`, and open it.
async fn download_and_play_voice(
    client: &reqwest::Client,
    uin: &str,
    url: &str,
    file_name: &str,
    msg_id: &str,
) -> Result<(), String> {
    if !crate::chat::is_safe_external_url(url) {
        return Err("Đường dẫn tin nhắn thoại không an toàn hoặc không hợp lệ".to_string());
    }
    const MAX_VOICE_BYTES: usize = 16 * 1024 * 1024;
    let mut resp = client
        .get(url)
        .timeout(std::time::Duration::from_secs(60))
        .send()
        .await
        .map_err(|e| format!("Không thể tải tin nhắn thoại: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Máy chủ trả về mã HTTP {}", resp.status()));
    }
    if resp
        .content_length()
        .is_some_and(|len| len > MAX_VOICE_BYTES as u64)
    {
        return Err("Tin nhắn thoại vượt quá giới hạn 16 MB".to_string());
    }
    let cap = resp
        .content_length()
        .map(|len| len.min(MAX_VOICE_BYTES as u64) as usize)
        .unwrap_or(0);
    let mut bytes = Vec::with_capacity(cap);
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("Lỗi đọc dữ liệu thoại: {e}"))?
    {
        if bytes.len().saturating_add(chunk.len()) > MAX_VOICE_BYTES {
            return Err("Tin nhắn thoại vượt quá giới hạn 16 MB".to_string());
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.is_empty() {
        return Err("Tệp tin nhắn thoại rỗng".to_string());
    }

    let safe_name = sanitize_voice_file_name(msg_id, file_name, url);
    let uin_owned = uin.to_string();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        use std::io::Write;
        let voices_dir = crate::storage_manager::ensure_media_category_dir(
            &uin_owned,
            crate::storage_manager::MediaCategory::Voices,
        );
        let voice_path = voices_dir.join(&safe_name);
        let part_path = voices_dir.join(format!("{safe_name}.part"));
        if voice_path.parent() != Some(voices_dir.as_path())
            || part_path.parent() != Some(voices_dir.as_path())
        {
            return Err("Tên tệp thoại không hợp lệ".to_string());
        }
        {
            let _io_guard = crate::storage_manager::acquire_storage_write_guard();
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(&part_path)
                .map_err(|e| format!("Không thể tạo tệp thoại: {e}"))?;
            if let Err(e) = file.write_all(&bytes).and_then(|()| file.flush()) {
                drop(file);
                let _ = std::fs::remove_file(&part_path);
                return Err(format!("Không thể ghi tệp thoại: {e}"));
            }
            drop(file);
            if let Err(e) = std::fs::rename(&part_path, &voice_path) {
                let _ = std::fs::remove_file(&part_path);
                return Err(format!("Không thể lưu tệp thoại: {e}"));
            }
        }
        super::messages::open_local_media_file(&voice_path)
    })
    .await
    .map_err(|e| format!("Lỗi tác vụ phát thoại: {e}"))?
}

/// Download a Zalo file attachment (`share.file` / `chat.file` / `/renewMedia`) using the
/// sender's original filename instead of `renewMedia.doc` (#74).
///
/// When `open_after` is true ("Mở"), saves into the per-account media category directory for
/// direct OS launch; when `open_after` is false ("Lưu về máy"), saves into `download_dir` (or OS
/// Downloads), copying directly from `local_path` when already present on disk.
async fn download_attachment_with_target(
    client: &reqwest::Client,
    url: &str,
    file_name: &str,
    download_dir: &str,
    account_uin: &str,
    local_path: Option<&str>,
    open_after: bool,
) -> Result<(String, String), String> {
    let clean_name = crate::chat::resolve_attachment_file_name(Some(file_name), file_name, url);
    let category = crate::storage_manager::MediaCategory::from_filename(&clean_name);
    let cache_dir = crate::storage_manager::ensure_media_category_dir(account_uin, category);
    let target_dir = if open_after {
        cache_dir.clone()
    } else if !download_dir.trim().is_empty() {
        std::path::PathBuf::from(download_dir.trim())
    } else {
        crate::account_manager::os_downloads_dir()
    };

    if !open_after {
        if let Some(lp) = local_path.map(str::trim).filter(|s| !s.is_empty()) {
            let src = std::path::PathBuf::from(lp);
            if src.is_file() {
                let copy_dir = target_dir.clone();
                let copy_name = clean_name.clone();
                let copied = tokio::task::spawn_blocking(move || -> Result<(String, String), String> {
                    let (mut dst_file, final_name, dest_path) =
                        crate::storage_manager::create_unique_file_atomic(&copy_dir, &copy_name)?;
                    let mut src_file = std::fs::File::open(&src)
                        .map_err(|e| format!("Không thể đọc tập tin cục bộ: {e}"))?;
                    if let Err(e) = std::io::copy(&mut src_file, &mut dst_file) {
                        drop(dst_file);
                        let _ = std::fs::remove_file(&dest_path);
                        return Err(format!("Không thể sao chép tập tin: {e}"));
                    }
                    Ok((final_name, dest_path.display().to_string()))
                })
                .await
                .map_err(|e| format!("Lỗi tác vụ lưu tập tin: {e}"))??;
                return Ok(copied);
            }
        }
    }

    if url.trim().is_empty() {
        return Err("Không có đường dẫn tập tin để tải".to_string());
    }
    if !crate::chat::is_safe_external_url(url) {
        return Err("Đường dẫn tập tin không an toàn hoặc không hợp lệ".to_string());
    }

    let mut resp = client
        .get(url)
        .timeout(std::time::Duration::from_secs(120))
        .send()
        .await
        .map_err(|e| format!("Không thể tải tập tin: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Máy chủ trả về mã HTTP {}", resp.status()));
    }

    let (final_name, dest_path) =
        stream_response_to_unique_file(&mut resp, target_dir, clean_name.clone()).await?;
    if !open_after {
        let copy_src = dest_path.clone();
        let copy_dir = cache_dir;
        let cache_name = clean_name;
        let _ = tokio::task::spawn_blocking(move || {
            let media_copy = copy_dir.join(&cache_name);
            if !media_copy.exists() {
                let _ = std::fs::copy(&copy_src, &media_copy);
            }
        })
        .await;
    }
    Ok((final_name, dest_path.display().to_string()))
}

/// Download a photo or video and save it straight into the OS Downloads folder (no
/// per-account subfolder), streaming directly to disk so large videos do not spike RAM.
async fn save_media_to_downloads(
    client: &reqwest::Client,
    url: &str,
    hint: &str,
) -> Result<(String, String), String> {
    if !crate::chat::is_safe_external_url(url) {
        return Err("Đường dẫn tập tin không an toàn hoặc không hợp lệ".to_string());
    }
    let mut resp = client
        .get(url)
        .timeout(std::time::Duration::from_secs(120))
        .send()
        .await
        .map_err(|e| format!("Không thể tải tập tin: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Máy chủ trả về mã HTTP {}", resp.status()));
    }
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let name = media_file_name(hint, url, &content_type, crate::login::unix_now());
    let uin = crate::account_manager::active_uin();
    let category = crate::storage_manager::MediaCategory::from_filename(&name);
    let media_dir = crate::storage_manager::ensure_media_category_dir(&uin, category);
    let target_dir = crate::account_manager::os_downloads_dir();
    let (final_name, dest_path) =
        stream_response_to_unique_file(&mut resp, target_dir, name.clone()).await?;
    let copy_src = dest_path.clone();
    let _ = tokio::task::spawn_blocking(move || {
        let media_copy = media_dir.join(&name);
        if !media_copy.exists() {
            let _ = std::fs::copy(&copy_src, &media_copy);
        }
    })
    .await;
    Ok((final_name, dest_path.display().to_string()))
}

const MEDIA_EXTENSIONS: [&str; 12] = [
    "jpg", "jpeg", "png", "webp", "gif", "bmp", "heic", "mp4", "mov", "webm", "mkv", "m4v",
];

/// Pick a safe file name for saved media: the hint when it already carries a media extension,
/// else the URL's last path segment, else `zalo_<ts>`; the extension comes from the
/// `Content-Type` when neither source has one.
fn media_file_name(hint: &str, url: &str, content_type: &str, ts: i64) -> String {
    fn media_ext(name: &str) -> Option<&str> {
        let (stem, ext) = name.rsplit_once('.')?;
        (!stem.is_empty() && MEDIA_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
            .then_some(ext)
    }
    fn sanitize(name: &str) -> String {
        let cleaned: String = name
            .chars()
            .map(|c| match c {
                '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
                c if c.is_control() => '_',
                c => c,
            })
            .collect();
        cleaned.trim().trim_matches('.').to_string()
    }

    let hint = sanitize(hint);
    if media_ext(&hint).is_some() {
        return hint;
    }
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let segment = sanitize(path.rsplit('/').next().unwrap_or_default());
    if media_ext(&segment).is_some() {
        return segment;
    }
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let ext = match mime.as_str() {
        "image/png" => "png",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/bmp" => "bmp",
        "image/heic" => "heic",
        "video/quicktime" => "mov",
        "video/webm" => "webm",
        m if m.starts_with("video/") => "mp4",
        _ => "jpg",
    };
    format!("zalo_{ts}.{ext}")
}

/// Download attachment bytes for in-app preview, bounded at 10 MiB (no disk write).
async fn fetch_and_parse_zinstant_card(
    url: &str,
    base: &crate::chat::OaRichCard,
) -> Option<crate::chat::OaRichCard> {
    if !crate::chat::is_safe_external_url(url) {
        return None;
    }
    const MAX_ZINSTANT_HTML_BYTES: usize = 512 * 1024;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()?;
    let mut resp = client
        .get(url)
        .header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64)")
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    if resp
        .content_length()
        .is_some_and(|len| len > MAX_ZINSTANT_HTML_BYTES as u64)
    {
        return None;
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp.chunk().await.ok()? {
        if buf.len().saturating_add(chunk.len()) > MAX_ZINSTANT_HTML_BYTES {
            return None;
        }
        buf.extend_from_slice(&chunk);
    }
    let html = String::from_utf8_lossy(&buf);
    crate::chat::parse_zinstant_html(&html, base)
}

async fn read_local_preview_bytes(path: std::path::PathBuf) -> Result<Vec<u8>, String> {
    tokio::task::spawn_blocking(move || {
        let meta = std::fs::metadata(&path)
            .map_err(|e| format!("Không thể đọc tập tin cục bộ: {e}"))?;
        if meta.len() > crate::doc_preview::MAX_PREVIEW_BYTES as u64 {
            return Err("File quá lớn để xem trước (>10MB), hãy mở bằng ứng dụng ngoài.".to_string());
        }
        std::fs::read(&path).map_err(|e| format!("Không thể đọc tập tin cục bộ: {e}"))
    })
    .await
    .map_err(|e| format!("Lỗi tác vụ đọc tập tin: {e}"))?
}

async fn download_preview_bytes(
    client: &reqwest::Client,
    url: &str,
) -> Result<Vec<u8>, String> {
    if !crate::chat::is_safe_external_url(url) {
        return Err("Đường dẫn tập tin không an toàn hoặc không hợp lệ".to_string());
    }
    let mut resp = client
        .get(url)
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| format!("Không thể tải tập tin: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Máy chủ trả về mã HTTP {}", resp.status()));
    }
    if resp
        .content_length()
        .is_some_and(|len| len > crate::doc_preview::MAX_PREVIEW_BYTES as u64)
    {
        return Err("File quá lớn để xem trước (>10MB), hãy tải về.".to_string());
    }
    let cap = resp
        .content_length()
        .map(|len| len.min(crate::doc_preview::MAX_PREVIEW_BYTES as u64) as usize)
        .unwrap_or(0);
    let mut buf = Vec::with_capacity(cap);
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("Lỗi đọc dữ liệu tập tin: {e}"))?
    {
        if buf.len().saturating_add(chunk.len()) > crate::doc_preview::MAX_PREVIEW_BYTES {
            return Err("File quá lớn để xem trước (>10MB), hãy tải về.".to_string());
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

/// Maximum pixel dimension for decoded GUI textures by key prefix.
pub fn target_decode_max_dim(key: &str) -> u32 {
    if key.starts_with("avt_") || key.starts_with("ava_") {
        128
    } else if key.starts_with("hd_") {
        4096
    } else {
        1920
    }
}

/// Downscale oversized decoded images cleanly with `Lanczos3` within per-key side and pixel budgets.
pub fn downscale_decoded_for_key(
    dyn_img: image::DynamicImage,
    key: &str,
) -> image::DynamicImage {
    if key.starts_with("ava_") {
        return dyn_img;
    }
    let max_side = target_decode_max_dim(key);
    let max_pixels: u64 = if key.starts_with("avt_") {
        128 * 128
    } else if key.starts_with("hd_") {
        4096 * 3072
    } else {
        1440 * 1080
    };
    let (w, h) = (dyn_img.width(), dyn_img.height());
    if w == 0 || h == 0 {
        return dyn_img;
    }
    let cur_pixels = u64::from(w).saturating_mul(u64::from(h));
    if w <= max_side && h <= max_side && cur_pixels <= max_pixels {
        return dyn_img;
    }
    let side_scale = max_side as f64 / w.max(h) as f64;
    let area_scale = (max_pixels as f64 / cur_pixels as f64).sqrt();
    let scale = side_scale.min(area_scale).min(1.0);
    let nw = ((w as f64) * scale).round().max(1.0) as u32;
    let nh = ((h as f64) * scale).round().max(1.0) as u32;
    dyn_img.resize(nw, nh, image::imageops::FilterType::Lanczos3)
}

const CRISP_UPSCALE_MAX_SIDE: u32 = 1920;

/// Smoothly upscales a small image (`scale` in `2..=3`, capped at `CRISP_UPSCALE_MAX_SIDE`)
/// using `CatmullRom` resampling followed by clamped Contrast-Adaptive Sharpening (CAS).
pub fn upscale_small_image_crisp(
    dyn_img: &image::DynamicImage,
    scale: u32,
) -> image::DynamicImage {
    let (w, h) = (dyn_img.width(), dyn_img.height());
    let long = w.max(h);
    if w <= 2 || h <= 2 || long >= CRISP_UPSCALE_MAX_SIDE || scale <= 1 {
        return dyn_img.clone();
    }
    let clamped_scale = scale.clamp(2, 3);
    let max_factor = CRISP_UPSCALE_MAX_SIDE as f64 / long as f64;
    let eff_scale = (clamped_scale as f64).min(max_factor);
    if eff_scale <= 1.05 {
        return dyn_img.clone();
    }
    let new_w = ((w as f64) * eff_scale).round().max(1.0) as u32;
    let new_h = ((h as f64) * eff_scale).round().max(1.0) as u32;
    let rgba = dyn_img.to_rgba8();
    let upscaled =
        image::imageops::resize(&rgba, new_w, new_h, image::imageops::FilterType::CatmullRom);
    let mut out = upscaled.clone();
    let (uw, uh) = (upscaled.width(), upscaled.height());
    if uw < 3 || uh < 3 {
        return image::DynamicImage::ImageRgba8(upscaled);
    }
    let src_raw = upscaled.as_raw();
    let dst_raw = out.as_mut();
    let stride = (uw as usize) * 4;
    const SHARP_GAIN: f32 = 0.55;
    for y in 1..(uh as usize - 1) {
        let row = y * stride;
        for x in 1..(uw as usize - 1) {
            let idx = row + x * 4;
            if src_raw[idx + 3] == 0 {
                continue;
            }
            let n_idx = idx - stride;
            let s_idx = idx + stride;
            let w_idx = idx - 4;
            let e_idx = idx + 4;
            for c in 0..3 {
                let m = src_raw[idx + c] as f32;
                let n = if src_raw[n_idx + 3] > 0 {
                    src_raw[n_idx + c] as f32
                } else {
                    m
                };
                let s = if src_raw[s_idx + 3] > 0 {
                    src_raw[s_idx + c] as f32
                } else {
                    m
                };
                let w_p = if src_raw[w_idx + 3] > 0 {
                    src_raw[w_idx + c] as f32
                } else {
                    m
                };
                let e_p = if src_raw[e_idx + 3] > 0 {
                    src_raw[e_idx + c] as f32
                } else {
                    m
                };
                let min5 = m.min(n).min(s).min(w_p).min(e_p);
                let max5 = m.max(n).max(s).max(w_p).max(e_p);
                let avg4 = (n + s + w_p + e_p) * 0.25;
                let contrast = (max5 - min5) / 255.0;
                let edge_gate = ((contrast - 0.02) / 0.08).clamp(0.0, 1.0);
                let sharpened = m + SHARP_GAIN * edge_gate * (m - avg4);
                let clamped = if sharpened < min5 {
                    min5
                } else if sharpened > max5 {
                    max5
                } else {
                    sharpened
                };
                dst_raw[idx + c] = clamped.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    image::DynamicImage::ImageRgba8(out)
}

#[allow(clippy::too_many_arguments)]
fn spawn_image_decode_task(
    session_clone: std::sync::Arc<tokio::sync::Mutex<Session>>,
    gui_tx_clone: GuiTx,
    ctx_clone: egui::Context,
    decode_sem: std::sync::Arc<tokio::sync::Semaphore>,
    fetch_sem: std::sync::Arc<tokio::sync::Semaphore>,
    out_key: String,
    disk_key: String,
    url: String,
    upscale_factor: Option<u32>,
) {
    tokio::spawn(async move {
        let cache_dir = if disk_key.starts_with("hd_") {
            crate::storage_manager::ensure_media_category_dir(
                &crate::account_manager::active_uin(),
                crate::storage_manager::MediaCategory::Photos,
            )
        } else {
            crate::account_manager::ensure_media_cache_dir()
        };
        let cache_path = cache_dir.join(format!("{disk_key}.png"));

        let (bytes_opt, from_network, permanent_fail, decode_hint) =
            if let Ok(disk_bytes) = std::fs::read(&cache_path) {
                (Some(disk_bytes), false, false, url.clone())
            } else if !url.starts_with("http://") && !url.starts_with("https://") {
                let file_path = url.strip_prefix("local://").unwrap_or(&url);
                (std::fs::read(file_path).ok(), false, false, url.clone())
            } else {
                let fetch_url = crate::store::jxl_to_jpg_url(&url);
                if !crate::chat::is_safe_external_url(&fetch_url) {
                    let _ = gui_tx_clone.send(GuiEvent::StickerImageFailed {
                        key: out_key,
                        permanent: true,
                    });
                    ctx_clone.request_repaint();
                    return;
                }
                let Ok(_fetch_permit) = fetch_sem.acquire_owned().await else {
                    return;
                };
                let client = { session_clone.lock().await.http.clone() };
                let photo_preview = disk_key.starts_with("thumb_");
                let log_response = |status: reqwest::StatusCode| {
                    if photo_preview {
                        crate::logger::log_sync(&format!(
                            "image preview request failed: HTTP {}",
                            status.as_u16()
                        ));
                    }
                };
                let mut permanent = false;
                let mut hint = fetch_url.clone();
                let mut body: Option<Vec<u8>> = match client
                    .get(&fetch_url)
                    .timeout(std::time::Duration::from_secs(12))
                    .header("Accept", "image/avif,image/webp,image/apng,image/*,*/*;q=0.8")
                    .header("Referer", "https://chat.zalo.me/")
                    .send()
                    .await
                {
                    Ok(resp) if resp.status().is_success() => {
                        crate::media_resources::read_bounded_response(
                            resp,
                            crate::media_resources::PREVIEW_LIMIT,
                        )
                        .await
                        .ok()
                    }
                    Ok(resp) => {
                        log_response(resp.status());
                        if matches!(resp.status().as_u16(), 403 | 404 | 410) {
                            permanent = true;
                        }
                        None
                    }
                    Err(err) => {
                        if photo_preview {
                            crate::logger::log_sync(if err.is_timeout() {
                                "image preview request timed out"
                            } else {
                                "image preview request failed before HTTP response"
                            });
                        }
                        None
                    }
                };
                if body.is_none() && fetch_url != url && crate::chat::is_safe_external_url(&url) {
                    hint = url.clone();
                    body = match client
                        .get(&url)
                        .timeout(std::time::Duration::from_secs(12))
                        .header("Accept", "image/avif,image/webp,image/apng,image/*,*/*;q=0.8")
                        .header("Referer", "https://chat.zalo.me/")
                        .send()
                        .await
                    {
                        Ok(resp) if resp.status().is_success() => {
                            permanent = false;
                            crate::media_resources::read_bounded_response(
                                resp,
                                crate::media_resources::PREVIEW_LIMIT,
                            )
                            .await
                            .ok()
                        }
                        Ok(resp) => {
                            log_response(resp.status());
                            if !matches!(resp.status().as_u16(), 403 | 404 | 410) {
                                permanent = false;
                            }
                            None
                        }
                        Err(_) => {
                            permanent = false;
                            None
                        }
                    };
                }
                (body, true, permanent, hint)
            };
        let Some(bytes) = bytes_opt else {
            let _ = gui_tx_clone.send(GuiEvent::StickerImageFailed {
                key: out_key,
                permanent: permanent_fail,
            });
            ctx_clone.request_repaint();
            return;
        };

        let Ok(_decode_permit) = decode_sem.acquire_owned().await else {
            return;
        };
        let _ = tokio::task::spawn_blocking(move || {
            let _permit_guard = _decode_permit;
            let is_svg = bytes.len() >= 5
                && (bytes.starts_with(b"<svg")
                    || bytes.starts_with(b"<?xml")
                    || bytes.windows(5).any(|w| w == b"<svg "));
            if is_svg {
                let _ = gui_tx_clone.send(GuiEvent::StickerImageFailed {
                    key: out_key,
                    permanent: true,
                });
                ctx_clone.request_repaint();
                return;
            }
            let decoded = decode_image_with_fallback(&bytes, &decode_hint);
            let Some((dyn_img, transcoded_png)) = decoded else {
                if disk_key.starts_with("thumb_") {
                    crate::logger::log_sync("image preview decode failed");
                }
                if !from_network {
                    let _ = std::fs::remove_file(&cache_path);
                }
                let _ = gui_tx_clone.send(GuiEvent::StickerImageFailed {
                    key: out_key,
                    permanent: false,
                });
                ctx_clone.request_repaint();
                return;
            };
            if from_network {
                let to_cache = transcoded_png.as_deref().unwrap_or(&bytes);
                let _ = std::fs::write(&cache_path, to_cache);
            }
            let mut dyn_img = downscale_decoded_for_key(dyn_img, &disk_key);
            if let Some(scale) = upscale_factor {
                dyn_img = upscale_small_image_crisp(&dyn_img, scale);
            }
            let mut rgba = dyn_img.to_rgba8();
            if upscale_factor.is_none() && disk_key.starts_with("ava_") {
                let side = rgba.width().min(rgba.height()).clamp(32, 160);
                let x0 = (rgba.width() - side) / 2;
                let y0 = (rgba.height() - side) / 2;
                let cropped = image::imageops::crop_imm(&rgba, x0, y0, side, side).to_image();
                rgba = if side > 128 {
                    image::imageops::resize(
                        &cropped,
                        128,
                        128,
                        image::imageops::FilterType::Lanczos3,
                    )
                } else {
                    cropped
                };
                let w = rgba.width() as f32;
                let h = rgba.height() as f32;
                let cx = (w - 1.0) * 0.5;
                let cy = (h - 1.0) * 0.5;
                let r = w.min(h) * 0.5;
                for (x, y, px) in rgba.enumerate_pixels_mut() {
                    let dx = x as f32 - cx;
                    let dy = y as f32 - cy;
                    let dist = (dx * dx + dy * dy).sqrt();
                    if dist > r {
                        px[3] = 0;
                    } else if dist > r - 1.4 {
                        let cov = ((r - dist) / 1.4).clamp(0.0, 1.0);
                        px[3] = (px[3] as f32 * cov) as u8;
                    }
                }
            }
            let size = [rgba.width() as usize, rgba.height() as usize];
            let pixels = rgba.as_flat_samples();
            let color_img = egui::ColorImage::from_rgba_unmultiplied(size, pixels.as_slice());
            let _ = gui_tx_clone.send(GuiEvent::StickerImageReady {
                key: out_key,
                image: color_img,
            });
            ctx_clone.request_repaint();
        })
        .await;
    });
}

/// Extract the first video frame via the system `ffmpeg` into a downscaled RGBA thumbnail.
/// Called on a blocking thread; returns `None` on any failure (no ffmpeg, bad bytes,
/// decode error) so the caller can keep the fallback card.
/// Decode an image in memory using `image::load_from_memory` (PNG/JPEG/GIF/WebP/BMP/ICO/TIFF/QOI/PNM),
/// then extension-hinted `load_from_memory_with_format` (e.g. TGA), falling back to `ffmpeg` pipe
/// transcoding (e.g. AVIF/HEIC/JXL) when available.
fn decode_image_with_fallback(
    bytes: &[u8],
    hint_url_or_path: &str,
) -> Option<(image::DynamicImage, Option<Vec<u8>>)> {
    if let Ok(img) = image::load_from_memory(bytes) {
        return Some((img, None));
    }
    let clean_hint = hint_url_or_path
        .split(['?', '#'])
        .next()
        .unwrap_or(hint_url_or_path);
    if let Some(ext) = std::path::Path::new(clean_hint)
        .extension()
        .and_then(|e| e.to_str())
    {
        if let Some(fmt) = image::ImageFormat::from_extension(ext) {
            if let Ok(img) = image::load_from_memory_with_format(bytes, fmt) {
                return Some((img, None));
            }
        }
    }
    if !crate::media::is_ffmpeg_available() {
        return None;
    }
    let png_bytes = transcode_pipe_to_png_with_ffmpeg(bytes, None)?;
    let img = image::load_from_memory(&png_bytes).ok()?;
    Some((img, Some(png_bytes)))
}

/// Transcode stdin media bytes to PNG via `ffmpeg` without flashing a console window on Windows.
fn transcode_pipe_to_png_with_ffmpeg(bytes: &[u8], vf: Option<&str>) -> Option<Vec<u8>> {
    let mut cmd = crate::media::ffmpeg_command();
    cmd.args(["-hide_banner", "-loglevel", "error", "-i", "pipe:0", "-vframes", "1"]);
    if let Some(filter) = vf {
        cmd.args(["-vf", filter]);
    }
    cmd.args(["-f", "image2pipe", "-vcodec", "png", "pipe:1"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let mut child = cmd.spawn().ok()?;
    use std::io::Write;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(bytes);
    }
    let out = child.wait_with_output().ok()?;
    if !out.status.success() || out.stdout.is_empty() {
        return None;
    }
    Some(out.stdout)
}

fn extract_first_video_frame(bytes: &[u8]) -> Option<image::RgbaImage> {
    // Lấy kích thước frame đã scale trực tiếp từ header PNG của ffmpeg
    // (image2pipe + png): không còn lệch 480x360 vs 320x240 (#4226).
    let png_bytes = transcode_pipe_to_png_with_ffmpeg(bytes, Some("scale=480:-1"))?;
    image::load_from_memory(&png_bytes).ok().map(|d| d.to_rgba8())
}


#[cfg(any(not(target_os = "windows"), test))]
struct TempFileGuard(std::path::PathBuf);

#[cfg(any(not(target_os = "windows"), test))]
impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[cfg(any(not(target_os = "windows"), test))]
fn create_private_screenshot_temp_file(
    base_dir: &std::path::Path,
) -> std::io::Result<TempFileGuard> {
    static SCREENSHOT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = base_dir.join("tmp_screenshots");
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)?;
        let meta = std::fs::symlink_metadata(&dir)?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "screenshot temp directory is not a regular directory",
            ));
        }
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(&dir)?;
    }

    let pid = std::process::id();
    for _ in 0..32 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = SCREENSHOT_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut rand_bytes = [0u8; 8];
        let _ = getrandom::fill(&mut rand_bytes);
        let rand_hex = u64::from_ne_bytes(rand_bytes);
        let path = dir.join(format!(
            "ctdozlite_screenshot_{pid}_{nanos}_{seq}_{rand_hex:016x}.png"
        ));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&path) {
            Ok(file) => {
                drop(file);
                return Ok(TempFileGuard(path));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "failed to allocate unique screenshot temp file",
    ))
}

pub(crate) fn capture_screen_interactive(
    gui_tx: crate::gui::GuiTx,
    ctx: egui::Context,
    account_uin: String,
    thread_id: String,
    op_id: u64,
) {
    #[cfg(target_os = "windows")]
    {
        let _ = (&account_uin, &thread_id, op_id);
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", "Start-Process ms-screenclip:"])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .status();
        let _ = gui_tx.send(crate::gui::GuiEvent::StatusUpdate(
            "Đã mở công cụ chụp ảnh màn hình — sau khi chụp hãy nhấn Ctrl+V để dán".into(),
        ));
        ctx.request_repaint();
    }

    #[cfg(not(target_os = "windows"))]
    {
        let base_dir = std::env::current_dir()
            .unwrap_or_else(|_| crate::account_manager::ensure_media_cache_dir());
        let Ok(temp_guard) = create_private_screenshot_temp_file(&base_dir) else {
            let _ = gui_tx.send(crate::gui::GuiEvent::StatusUpdate(
                "Không tạo được tệp tạm chụp màn hình".into(),
            ));
            ctx.request_repaint();
            return;
        };
        let temp_path = &temp_guard.0;

        #[cfg(target_os = "macos")]
        let status = std::process::Command::new("/usr/sbin/screencapture")
            .args(["-i", "-x"])
            .arg(temp_path)
            .status();

        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let status = std::process::Command::new("flameshot")
            .args(["gui", "-r", "-p"])
            .arg(temp_path)
            .status()
            .or_else(|_| {
                std::process::Command::new("gnome-screenshot")
                    .args(["-a", "-f"])
                    .arg(temp_path)
                    .status()
            })
            .or_else(|_| {
                std::process::Command::new("spectacle")
                    .args(["-b", "-r", "-o"])
                    .arg(temp_path)
                    .status()
            })
            .or_else(|_| {
                std::process::Command::new("scrot")
                    .args(["-s"])
                    .arg(temp_path)
                    .status()
            });

        if let Ok(st) = status {
            if st.success() {
                if let Ok(meta) = std::fs::symlink_metadata(temp_path) {
                    if !meta.file_type().is_symlink() && meta.is_file() && meta.len() > 0 {
                        if let Ok(bytes) = std::fs::read(temp_path) {
                            if let Ok(dyn_img) = image::load_from_memory(&bytes) {
                                if let Some((final_path, w, h, col_img)) =
                                    crate::gui::messages::finalize_clipboard_rgba_image(
                                        dyn_img.to_rgba8(),
                                    )
                                {
                                    let _ = gui_tx.send(crate::gui::GuiEvent::ScreenshotCaptured {
                                        account_uin,
                                        thread_id,
                                        op_id,
                                        path: final_path,
                                        width: w,
                                        height: h,
                                        image: col_img,
                                    });
                                    ctx.request_repaint();
                                    return;
                                }
                            }
                        }
                    }
                }
            }
        }
        let _ = gui_tx.send(crate::gui::GuiEvent::StatusUpdate(
            "Đã huỷ chụp màn hình".into(),
        ));
        ctx.request_repaint();
    }
}

/// Check that the locked session UIN matches `expected_uin` before sending over the wire.
fn account_mismatch_error(s: &Session, expected_uin: &str) -> Option<String> {
    let active = s.login.as_ref().map(|l| l.uin.as_str()).unwrap_or_default();
    if !expected_uin.is_empty() && active != expected_uin {
        Some("Tài khoản đang hoạt động đã thay đổi trước khi gửi".to_string())
    } else {
        None
    }
}

/// Shared worker helper that uploads a prepared voice file and notifies `AttachmentSent` or `SendFailed`.
#[allow(clippy::too_many_arguments)]
async fn execute_send_voice_record(
    session_clone: &tokio::sync::Mutex<Session>,
    gui_tx_clone: &GuiTx,
    ctx_clone: &egui::Context,
    account_uin: String,
    to_id: String,
    is_group: bool,
    voice_path: std::path::PathBuf,
    voice_dir: Option<std::path::PathBuf>,
    mime: String,
    duration_secs: u64,
    op_id: u64,
) {
    let s = session_clone.lock().await.clone();
    let client_id = crate::chat::next_client_message_id();
    if let Some(err_s) = account_mismatch_error(&s, &account_uin) {
        let _ = gui_tx_clone.send(GuiEvent::SendFailed {
            account_uin,
            thread_id: to_id,
            client_message_id: Some(client_id.to_string()),
            op_id,
            draft_revision: None,
            text: String::new(),
            error: err_s,
            retry: Some(super::compose_state::FailedRetryPayload::VoiceFile {
                voice_path,
                voice_dir,
                mime,
                duration_secs,
            }),
        });
        ctx_clone.request_repaint();
        return;
    }
    let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(
        "⏳ Đang tải lên và gửi tin nhắn thoại…".into(),
    ));
    ctx_clone.request_repaint();
    let path_clone = voice_path.clone();
    match crate::chat::send_voice_message(
        &s,
        &to_id,
        is_group,
        &path_clone,
        &mime,
        duration_secs,
    )
    .await
    {
        Ok((_resp, mut cm)) => {
            if cm.client_message_id.is_empty() {
                cm.client_message_id = client_id.to_string();
            }
            let _ = gui_tx_clone.send(GuiEvent::AttachmentSent {
                account_uin,
                thread_id: to_id,
                msg: cm,
                op_id,
                draft_revision: None,
            });
            let _ = std::fs::remove_file(&voice_path);
            if let Some(d) = voice_dir.as_ref() {
                let _ = std::fs::remove_dir(d);
            }
        }
        Err(e) => {
            let err_s = e.to_string();
            crate::logger::log_error("gui::send_voice", &err_s);
            let _ = gui_tx_clone.send(GuiEvent::SendFailed {
                account_uin,
                thread_id: to_id,
                client_message_id: Some(client_id.to_string()),
                op_id,
                draft_revision: None,
                text: String::new(),
                error: format!("Lỗi gửi thoại: {err_s}"),
                retry: Some(super::compose_state::FailedRetryPayload::VoiceFile {
                    voice_path,
                    voice_dir,
                    mime,
                    duration_secs,
                }),
            });
        }
    }
    ctx_clone.request_repaint();
}

/// Shared worker helper for uploading/sending one attachment and reporting `AttachmentSent` or
/// `SendFailed` with an item-scoped retry payload.
#[allow(clippy::too_many_arguments)]
async fn execute_send_attachment_item(
    session_clone: &tokio::sync::Mutex<Session>,
    gui_tx_clone: &GuiTx,
    ctx_clone: &egui::Context,
    account_uin: &str,
    to_id: &str,
    is_group: bool,
    path: std::path::PathBuf,
    item_caption: String,
    hd: bool,
    layout: Option<crate::chat::MediaGroupLayout>,
    mentions: Vec<crate::chat::MentionTarget>,
    op_id: u64,
    draft_revision: Option<u64>,
) {
    let fname = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("tập tin")
        .to_string();
    let client_id = crate::chat::next_client_message_id();
    let is_img = super::attachments::is_image_path(&path);
    let is_vid = super::attachments::is_video_path(&path);
    let s = session_clone.lock().await.clone();
    if let Some(err_s) = account_mismatch_error(&s, account_uin) {
        let _ = gui_tx_clone.send(GuiEvent::SendFailed {
            account_uin: account_uin.to_string(),
            thread_id: to_id.to_string(),
            client_message_id: Some(client_id.to_string()),
            op_id,
            draft_revision,
            text: item_caption.clone(),
            error: format!("Lỗi gửi '{fname}': {err_s}"),
            retry: Some(super::compose_state::FailedRetryPayload::Attachment {
                path,
                caption: item_caption,
                hd,
                album_layout: layout,
                mentions,
            }),
        });
        ctx_clone.request_repaint();
        return;
    }
    if !is_img {
        let kind_label = if is_vid { "Video" } else { "Tập tin" };
        let file_size = std::fs::metadata(&path).ok().map(|m| m.len());
        let pending_msg = ChatMessage {
            id: format!("out_{client_id}"),
            client_message_id: client_id.to_string(),
            sender: "Tôi".into(),
            text: format!("[{kind_label}] {fname}"),
            time: crate::ui::clock(),
            is_outgoing: true,
            ts: client_id as i64,
            delivery: crate::message_model::DeliveryState::Pending,
            kind: if is_vid {
                crate::message_model::MessageKind::Video
            } else {
                crate::message_model::MessageKind::File
            },
            link_title: Some(fname.clone()),
            link_src: Some(format!("{kind_label} Zalo")),
            file_size,
            local_path: Some(path.display().to_string()),
            ..Default::default()
        };
        let _ = gui_tx_clone.send(GuiEvent::AttachmentSent {
            account_uin: account_uin.to_string(),
            thread_id: to_id.to_string(),
            msg: pending_msg,
            op_id,
            draft_revision,
        });
        ctx_clone.request_repaint();
    }
    match crate::chat::send_attachment_in_layout_with_client_id_and_mentions(
        &s,
        to_id,
        is_group,
        &path,
        &item_caption,
        hd,
        layout.as_ref(),
        Some(client_id),
        if is_group { &mentions } else { &[] },
    )
    .await
    {
        Ok((_resp, cm)) => {
            let _ = gui_tx_clone.send(GuiEvent::AttachmentSent {
                account_uin: account_uin.to_string(),
                thread_id: to_id.to_string(),
                msg: cm,
                op_id,
                draft_revision,
            });
        }
        Err(e) => {
            let err_s = e.to_string();
            crate::logger::log_error("gui::send_attachment", &err_s);
            let _ = gui_tx_clone.send(GuiEvent::SendFailed {
                account_uin: account_uin.to_string(),
                thread_id: to_id.to_string(),
                client_message_id: Some(client_id.to_string()),
                op_id,
                draft_revision,
                text: item_caption.clone(),
                error: format!("Lỗi gửi '{fname}': {err_s}"),
                retry: Some(super::compose_state::FailedRetryPayload::Attachment {
                    path,
                    caption: item_caption,
                    hd,
                    album_layout: layout,
                    mentions,
                }),
            });
        }
    }
    ctx_clone.request_repaint();
}

/// Ordered local SQLite write/read operations executed off the UI thread.
enum StoreWriteOp {
    PersistThreads {
        uin: String,
        threads: Vec<Thread>,
        wipe_gen: u64,
    },
    SaveDraft {
        uin: String,
        thread_id: String,
        text: String,
        reply_ref: String,
        updated_at: i64,
        wipe_gen: u64,
    },
    DeleteDraft {
        uin: String,
        thread_id: String,
        wipe_gen: u64,
    },
    RefreshDraftsAndReminders {
        uin: String,
        wipe_gen: u64,
    },
    SaveMessageEdit {
        uin: String,
        old_msg_id: String,
        thread_id: String,
        old_text: String,
        edited_at: i64,
        wipe_gen: u64,
    },
    LoadMessageEdits {
        uin: String,
        msg_id: String,
        wipe_gen: u64,
    },
    MarkOutgoingRecalled {
        uin: String,
        thread_id: String,
        msg_id: String,
        ts: i64,
        wipe_gen: u64,
    },
    MarkThreadRead {
        uin: String,
        thread_id: String,
        msg_id: String,
        wipe_gen: u64,
    },
    DeleteLocalThread {
        uin: String,
        thread_id: String,
        wipe_gen: u64,
    },
    SaveGroupNote {
        uin: String,
        thread_id: String,
        draft: String,
        updated_at: i64,
        en: bool,
        wipe_gen: u64,
    },
    AddGroupWatch {
        uin: String,
        thread_id: String,
        keyword: String,
        en: bool,
        wipe_gen: u64,
    },
    RemoveGroupWatch {
        uin: String,
        thread_id: String,
        keyword: String,
        wipe_gen: u64,
    },
    LoadThreadVanish {
        uin: String,
        thread_id: String,
        wipe_gen: u64,
    },
}

impl StoreWriteOp {
    fn meta(&self) -> (&str, u64) {
        match self {
            Self::PersistThreads { uin, wipe_gen, .. }
            | Self::SaveDraft { uin, wipe_gen, .. }
            | Self::DeleteDraft { uin, wipe_gen, .. }
            | Self::RefreshDraftsAndReminders { uin, wipe_gen }
            | Self::SaveMessageEdit { uin, wipe_gen, .. }
            | Self::LoadMessageEdits { uin, wipe_gen, .. }
            | Self::MarkOutgoingRecalled { uin, wipe_gen, .. }
            | Self::MarkThreadRead { uin, wipe_gen, .. }
            | Self::DeleteLocalThread { uin, wipe_gen, .. }
            | Self::SaveGroupNote { uin, wipe_gen, .. }
            | Self::AddGroupWatch { uin, wipe_gen, .. }
            | Self::RemoveGroupWatch { uin, wipe_gen, .. }
            | Self::LoadThreadVanish { uin, wipe_gen, .. } => (uin.as_str(), *wipe_gen),
        }
    }
}

/// Single-thread FIFO actor serializing composer, draft, recall, read-point, note, and thread persistence.
fn spawn_store_writer_actor(
    gui_tx: GuiTx,
    ctx: egui::Context,
    wipe_gate: std::sync::Arc<std::sync::Mutex<()>>,
    wipe_gen: std::sync::Arc<std::sync::atomic::AtomicU64>,
) -> std::sync::mpsc::Sender<StoreWriteOp> {
    let (tx, rx) = std::sync::mpsc::channel::<StoreWriteOp>();
    let _ = std::thread::Builder::new()
        .name("ctdoz-sqlite-writer".to_string())
        .spawn(move || {
            while let Ok(op) = rx.recv() {
                let (uin, op_wipe_gen) = op.meta();
                if uin.is_empty() {
                    continue;
                }
                let _wipe_guard = wipe_gate.lock().unwrap_or_else(|e| e.into_inner());
                if wipe_gen.load(std::sync::atomic::Ordering::SeqCst) != op_wipe_gen
                    || uin != crate::account_manager::active_uin()
                {
                    continue;
                }
                let db = crate::store::db_path_for_account(uin);
                match op {
                    StoreWriteOp::PersistThreads { uin, threads, .. } => {
                        if let Ok(mut st) = crate::store::MessageStore::open(&db) {
                            let _ = crate::store::persist_threads(&mut st, &threads);
                        }
                        crate::chat::save_threads_cache_for(&uin, &threads);
                    }
                    StoreWriteOp::SaveDraft {
                        thread_id,
                        text,
                        reply_ref,
                        updated_at,
                        ..
                    } => {
                        if let Ok(mut st) = crate::store::MessageStore::open(&db) {
                            let _ = st.set_draft(&thread_id, &text, &reply_ref, updated_at);
                        }
                    }
                    StoreWriteOp::DeleteDraft { thread_id, .. } => {
                        if let Ok(mut st) = crate::store::MessageStore::open(&db) {
                            let _ = st.delete_draft(&thread_id);
                        }
                    }
                    StoreWriteOp::RefreshDraftsAndReminders { uin, .. } => {
                        if let Ok(st) = crate::store::MessageStore::open_no_migrate(&db) {
                            let tids = st.list_draft_threads();
                            let drafts = tids.iter().filter_map(|id| st.get_draft(id)).collect();
                            let reminders = st.list_reminders();
                            let _ = gui_tx.send(GuiEvent::DraftsAndRemindersLoaded {
                                account_uin: uin,
                                drafts,
                                reminders,
                            });
                            ctx.request_repaint();
                        }
                    }
                    StoreWriteOp::SaveMessageEdit {
                        old_msg_id,
                        thread_id,
                        old_text,
                        edited_at,
                        ..
                    } => {
                        if let Ok(mut st) = crate::store::MessageStore::open(&db) {
                            let _ = st.save_message_edit(
                                &old_msg_id,
                                &thread_id,
                                &old_text,
                                edited_at,
                            );
                        }
                    }
                    StoreWriteOp::LoadMessageEdits { uin, msg_id, .. } => {
                        if let Ok(st) = crate::store::MessageStore::open_no_migrate(&db) {
                            let records = st.list_message_edits(&msg_id);
                            let _ = gui_tx.send(GuiEvent::MessageEditsLoaded {
                                account_uin: uin,
                                msg_id,
                                records,
                            });
                            ctx.request_repaint();
                        }
                    }
                    StoreWriteOp::MarkOutgoingRecalled {
                        thread_id,
                        msg_id,
                        ts,
                        ..
                    } => {
                        if let Ok(mut st) = crate::store::MessageStore::open(&db) {
                            let _ = st.mark_outgoing_recalled(&thread_id, &msg_id, ts);
                        }
                    }
                    StoreWriteOp::MarkThreadRead {
                        thread_id, msg_id, ..
                    } => {
                        if let Ok(mut st) = crate::store::MessageStore::open(&db) {
                            let _ = st.set_thread_read(&thread_id, &msg_id);
                        }
                    }
                    StoreWriteOp::DeleteLocalThread { thread_id, .. } => {
                        if let Ok(mut st) = crate::store::MessageStore::open(&db) {
                            let _ = st.delete_thread(&thread_id);
                        }
                    }
                    StoreWriteOp::SaveGroupNote {
                        thread_id,
                        draft,
                        updated_at,
                        en,
                        ..
                    } => {
                        let res = crate::store::MessageStore::open(&db)
                            .and_then(|mut st| st.set_group_note(&thread_id, &draft, updated_at));
                        match res {
                            Ok(()) => {
                                let saved_at = crate::clock::message_time(
                                    chrono::Local::now().timestamp_millis(),
                                );
                                let _ = gui_tx.send(GuiEvent::GroupNoteSaved {
                                    thread_id,
                                    saved_at_label: format!(
                                        "{} {saved_at}",
                                        crate::gui::theme::tr(en, "Đã lưu", "Saved")
                                    ),
                                    error: None,
                                });
                            }
                            Err(e) => {
                                let _ = gui_tx.send(GuiEvent::GroupNoteSaved {
                                    thread_id,
                                    saved_at_label: String::new(),
                                    error: Some(e.to_string()),
                                });
                            }
                        }
                        ctx.request_repaint();
                    }
                    StoreWriteOp::AddGroupWatch {
                        uin,
                        thread_id,
                        keyword,
                        en,
                        ..
                    } => {
                        let (keywords, err_msg) = match crate::store::MessageStore::open(&db) {
                            Ok(mut st) => match st.add_group_watch(&thread_id, &keyword) {
                                Ok(true) => (st.list_group_watch(&thread_id), None),
                                _ => (
                                    st.list_group_watch(&thread_id),
                                    Some(
                                        crate::gui::theme::tr(
                                            en,
                                            "Từ khóa đã có hoặc lưu thất bại",
                                            "Keyword already exists or failed to save",
                                        )
                                        .to_string(),
                                    ),
                                ),
                            },
                            Err(e) => (Vec::new(), Some(e.to_string())),
                        };
                        let _ = gui_tx.send(GuiEvent::GroupWatchUpdated {
                            account_uin: uin,
                            thread_id,
                            keywords,
                            clear_input: err_msg.is_none(),
                            error: err_msg,
                        });
                        ctx.request_repaint();
                    }
                    StoreWriteOp::RemoveGroupWatch {
                        uin,
                        thread_id,
                        keyword,
                        ..
                    } => {
                        if let Ok(mut st) = crate::store::MessageStore::open(&db) {
                            let _ = st.remove_group_watch(&thread_id, &keyword);
                            let keywords = st.list_group_watch(&thread_id);
                            let _ = gui_tx.send(GuiEvent::GroupWatchUpdated {
                                account_uin: uin,
                                thread_id,
                                keywords,
                                clear_input: false,
                                error: None,
                            });
                            ctx.request_repaint();
                        }
                    }
                    StoreWriteOp::LoadThreadVanish { thread_id, .. } => {
                        if let Ok(st) = crate::store::MessageStore::open_no_migrate(&db) {
                            if let Some((duration_sec, started_at_sec)) =
                                st.load_thread_vanish(&thread_id)
                            {
                                if duration_sec > 0 {
                                    let _ = gui_tx.send(GuiEvent::VanishSettingChanged {
                                        thread_id,
                                        duration_sec,
                                        started_at_sec,
                                    });
                                    ctx.request_repaint();
                                }
                            }
                        }
                    }
                }
            }
        });
    tx
}

#[cfg(test)]
mod streaming_download_tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    fn unique_temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ctdozlite_stream_test_{}_{}_{}",
            tag,
            std::process::id(),
            crate::login::unix_now()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn stream_response_to_unique_file_writes_multi_chunk_and_deduplicates_name() {
        let _serial = crate::storage_manager::lock_storage_test_serial();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let payload: Vec<u8> = (0..(256 * 1024)).map(|i| (i % 251) as u8).collect();
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();

            let server_payload = payload.clone();
            let server = tokio::spawn(async move {
                for _ in 0..2 {
                    let (mut sock, _) = listener.accept().await.unwrap();
                    let mut req_buf = [0u8; 1024];
                    let _ = tokio::io::AsyncReadExt::read(&mut sock, &mut req_buf).await;
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        server_payload.len()
                    );
                    sock.write_all(header.as_bytes()).await.unwrap();
                    for part in server_payload.chunks(16 * 1024) {
                        sock.write_all(part).await.unwrap();
                    }
                    sock.shutdown().await.unwrap();
                }
            });

            let dir = unique_temp_dir("ok");
            let client = reqwest::Client::new();
            let url = format!("http://{addr}/file.bin");

            let mut resp1 = client.get(&url).send().await.unwrap();
            let (name1, path1) =
                stream_response_to_unique_file(&mut resp1, dir.clone(), "report.pdf".into())
                    .await
                    .unwrap();
            assert_eq!(name1, "report.pdf");
            assert_eq!(std::fs::read(&path1).unwrap(), payload);

            let mut resp2 = client.get(&url).send().await.unwrap();
            let (name2, path2) =
                stream_response_to_unique_file(&mut resp2, dir.clone(), "report.pdf".into())
                    .await
                    .unwrap();
            assert_eq!(name2, "report (1).pdf");
            assert_eq!(std::fs::read(&path2).unwrap(), payload);

            server.await.unwrap();
            let _ = std::fs::remove_dir_all(&dir);
        });
    }

    #[test]
    fn stream_response_to_unique_file_removes_partial_file_on_truncated_stream() {
        let _serial = crate::storage_manager::lock_storage_test_serial();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();

            let server = tokio::spawn(async move {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut req_buf = [0u8; 1024];
                let _ = tokio::io::AsyncReadExt::read(&mut sock, &mut req_buf).await;
                let header = "HTTP/1.1 200 OK\r\nContent-Length: 500000\r\nConnection: close\r\n\r\n";
                sock.write_all(header.as_bytes()).await.unwrap();
                sock.write_all(&vec![b'A'; 4096]).await.unwrap();
                let _ = sock.shutdown().await;
            });

            let dir = unique_temp_dir("truncated");
            let client = reqwest::Client::new();
            let mut resp = client
                .get(format!("http://{addr}/broken.bin"))
                .send()
                .await
                .unwrap();
            let res = stream_response_to_unique_file(&mut resp, dir.clone(), "broken.bin".into()).await;
            assert!(res.is_err(), "truncated HTTP body must return error");

            let leftover: Vec<_> = std::fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .map(|e| e.file_name())
                .collect();
            assert!(
                leftover.is_empty(),
                "partial download file must be cleaned up on stream error, found: {leftover:?}"
            );

            server.await.unwrap();
            let _ = std::fs::remove_dir_all(&dir);
        });
    }

    #[test]
    fn playback_and_voice_downloads_reject_ssrf_urls_immediately() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let client = reqwest::Client::new();
            let dir = unique_temp_dir("ssrf");
            let video_dst = dir.join("clip.mp4");
            for bad in [
                "http://127.0.0.1:8080/internal.mp4",
                "http://169.254.169.254/latest/meta-data/",
            ] {
                let v_err = download_video_for_playback(&client, bad, video_dst.clone())
                    .await
                    .expect_err("SSRF video URL must be rejected");
                assert!(v_err.contains("không an toàn"), "{v_err}");

                let a_err = download_and_play_voice(&client, "test-uin", bad, "v.m4a", "m1")
                    .await
                    .expect_err("SSRF voice URL must be rejected");
                assert!(a_err.contains("không an toàn"), "{a_err}");
            }
            let _ = std::fs::remove_dir_all(&dir);
        });
    }

    #[test]
    fn collect_friend_ids_filters_groups_and_empty_ids() {
        let mk = |id: &str, name: &str, is_group: bool| Thread {
            presentation: Default::default(),
            unread: Default::default(),
            id: id.into(),
            name: name.into(),
            preview: String::new(),
            time: String::new(),
            avatar: None,
            is_group,
            messages: Vec::new(),
            vanish: None,
        };
        let list = vec![
            mk("1001", "Alice", false),
            mk("", "Empty", false),
            mk("g999", "Team", true),
            mk("1002", "Bob", false),
        ];
        assert_eq!(crate::chat::extract_server_friend_ids(&list), vec!["1001", "1002"]);
    }

    #[test]
    fn private_screenshot_temp_file_is_unique_and_cleaned_up_on_drop() {
        let base = unique_temp_dir("screenshot");
        let g1 = create_private_screenshot_temp_file(&base).unwrap();
        let g2 = create_private_screenshot_temp_file(&base).unwrap();
        let p1 = g1.0.clone();
        let p2 = g2.0.clone();

        assert_ne!(p1, p2, "concurrent screenshot temp paths must not collide");
        assert!(p1.starts_with(base.join("tmp_screenshots")));
        assert!(p1.exists() && p2.exists());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir_mode = std::fs::metadata(base.join("tmp_screenshots"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            let file_mode = std::fs::metadata(&p1).unwrap().permissions().mode() & 0o777;
            assert_eq!(dir_mode, 0o700);
            assert_eq!(file_mode, 0o600);
        }

        std::fs::write(&p1, b"not-a-valid-png").unwrap();
        assert!(image::load_from_memory(&std::fs::read(&p1).unwrap()).is_err());
        drop(g1);
        drop(g2);
        assert!(!p1.exists(), "temp file must be deleted on drop after decode error");
        assert!(!p2.exists(), "second temp file must be deleted on drop");
        let _ = std::fs::remove_dir_all(&base);
    }
}

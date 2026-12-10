//! Paged history sync for groups, "Cloud của tôi", and mobile message sync (`Đồng bộ tin nhắn từ điện thoại`, #19, #23, #68).
//!
//! - Group & Cloud history walks `/api/cm/getoldv2` backwards 50 messages at a time from the oldest
//!   message already in `zalo_history.db`, so a second run resumes where the first stopped.
//! - Phone message sync (`sync_phone_messages`, #68) triggers Zalo's mobile pull endpoints
//!   (`/api/message/pull_mobile_msg` cmd `12000` & `/api/transfer-sync-v2/request-sync` cmd `12888`),
//!   drains `lp_chat` multi-batch queues (`getChatFromPolling`), batch-queries `/api/preloadconvers/get-last-msgs`
//!   across all 1-1 and group threads in 25-thread chunks, and syncs recent cloud/group history into `zalo_history.db`.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::Result;

use crate::chat::{self, Thread};
use crate::session::Session;
use crate::store::{self, MessageStore};

const PAGE: u32 = 50;
/// Pages per thread per run (1 000 messages); run again to go further back.
const MAX_PAGES: usize = 20;
const PAUSE: Duration = Duration::from_millis(400);

/// Set by the GUI's "Dừng" button; checked between pages.
pub static CANCEL: AtomicBool = AtomicBool::new(false);
/// True while a Cloud/Group sync runs, so a second click doesn't start a parallel one.
pub static RUNNING: AtomicBool = AtomicBool::new(false);

/// Set by the GUI's "Dừng đồng bộ điện thoại" button (#68).
pub static PHONE_SYNC_CANCEL: AtomicBool = AtomicBool::new(false);
/// True while a phone message sync (`sync_phone_messages`) is active (#68).
pub static PHONE_SYNC_RUNNING: AtomicBool = AtomicBool::new(false);
/// True while a phone-contacting sync (`ManualPhonePrompt` or `AutoPhoneWithTempKey`) owns `PHONE_SYNC_RUNNING`.
pub static PHONE_SYNC_PROMPT_ACTIVE: AtomicBool = AtomicBool::new(false);
/// True while an explicit user-initiated manual sync owns `PHONE_SYNC_RUNNING`.
pub static PHONE_SYNC_MANUAL_ACTIVE: AtomicBool = AtomicBool::new(false);
pub(crate) static PHONE_SYNC_V1_REQUESTED: AtomicBool = AtomicBool::new(false);

/// Execution mode for `WorkerCmd::SyncPhoneMessages` / [`sync_phone_messages_with_mode`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhoneSyncMode {
    /// Drain server pinned list, previews, and Cloud/Group history without contacting the phone.
    BackgroundServerOnly,
    /// Post-login automatic phone sync using the phone's fresh `transfer_after_login` `temp_key`
    /// (`BypassConfirmed = 5` — no manual tap required on the phone).
    AutoPhoneWithTempKey(String),
    /// User-initiated manual sync (`tempKey: ""` -> phone shows confirmation prompt).
    ManualPhonePrompt,
}

impl PhoneSyncMode {
    /// True when this run should request history from the user's phone (Sync V2 / V1).
    pub fn is_phone_sync(&self) -> bool {
        !matches!(self, Self::BackgroundServerOnly)
    }

    /// True only when explicitly triggered by the user clicking Sync.
    pub fn is_manual(&self) -> bool {
        matches!(self, Self::ManualPhonePrompt)
    }

    /// `tempKey` to send in Sync V2 (`cmd 590`) / Sync V1 (`pull_mobile_msg`).
    pub fn temp_key(&self) -> &str {
        match self {
            Self::AutoPhoneWithTempKey(tk) => tk.as_str(),
            Self::BackgroundServerOnly | Self::ManualPhonePrompt => "",
        }
    }
}

struct PhoneSyncV1Request;

impl Drop for PhoneSyncV1Request {
    fn drop(&mut self) {
        PHONE_SYNC_V1_REQUESTED.store(false, Ordering::Release);
    }
}

async fn persist_thread_snapshot(db_path: &str, snapshot: Thread) -> Result<usize> {
    let acc_db = db_path.to_string();
    tokio::task::spawn_blocking(move || {
        let n = store::persist_threads(
            &mut MessageStore::open(&acc_db)?,
            std::slice::from_ref(&snapshot),
        )?;
        Ok(n)
    })
    .await?
}

/// Fetch older pages for `t` until the server has nothing older, `MAX_PAGES` is hit, or the user
/// cancels. Each page is committed immediately so a crash or cancel loses nothing. SQLite work
/// runs on the blocking pool; no connection is held across an await.
/// Returns how many messages were new to the database.
pub async fn sync_thread(s: &Session, t: &mut Thread) -> Result<usize> {
    let id = t.id.clone();
    let uin = s
        .login
        .as_ref()
        .map(|l| l.uin.as_str())
        .unwrap_or_default()
        .to_string();
    let db_path = store::db_path_for_account(&uin);

    let db_for_load = db_path.clone();
    let id_for_load = id.clone();
    let mut loaded_thread = t.clone();
    let (loaded_thread, oldest_db) = tokio::task::spawn_blocking(move || {
        let oldest = MessageStore::open(&db_for_load).ok().and_then(|st| {
            let _ = st.hydrate_single_thread(&mut loaded_thread, 1000);
            st.oldest_msg_id(&id_for_load)
        });
        (loaded_thread, oldest)
    })
    .await?;
    *t = loaded_thread;

    let mut added = 0;
    let mut is_old = false;
    let mut cursor = oldest_db.unwrap_or_default();

    if t.messages.is_empty() {
        let resp = match chat::get_cloud_messages(s, &t.id, "0", false, PAGE).await {
            Ok(r) => r,
            Err(e) if chat::is_cloud_stop_retry(&e) => return Ok(0),
            Err(e) => return Err(e),
        };
        let before = t.messages.len();
        chat::merge_group_history(t, &resp);
        if t.messages.len() > before {
            added += persist_thread_snapshot(&db_path, t.clone()).await?;
        }
        let (has_more, next_is_old, resp_cursor) = chat::parse_cloud_page_meta(&resp);
        if !has_more {
            return Ok(added);
        }
        is_old = next_is_old;
        cursor = require_next_cursor(resp_cursor.or_else(|| next_cursor(t, "")), "")?;
        tokio::time::sleep(PAUSE).await;
    } else if cursor.is_empty() {
        cursor = next_cursor(t, "").unwrap_or_else(|| "0".to_string());
    }

    for _ in 0..MAX_PAGES {
        if CANCEL.load(Ordering::Relaxed) {
            break;
        }
        let resp = match chat::get_cloud_messages(s, &t.id, &cursor, is_old, PAGE).await {
            Ok(r) => r,
            Err(e) if chat::is_cloud_stop_retry(&e) => break,
            Err(e) => return Err(e),
        };
        let (has_more, next_is_old, resp_cursor) = chat::parse_cloud_page_meta(&resp);
        let before = t.messages.len();
        chat::merge_group_history(t, &resp);
        if t.messages.len() > before {
            added += persist_thread_snapshot(&db_path, t.clone()).await?;
        }
        if t.messages.len() == before && !is_old && next_is_old && has_more {
            // Server signaled cold-storage pagination (`isOld = 1`) for this cursor; retry page once via getoldv2.
            is_old = true;
            tokio::time::sleep(PAUSE).await;
            continue;
        }
        is_old = next_is_old;
        if !has_more {
            break;
        }
        cursor = require_next_cursor(resp_cursor.or_else(|| next_cursor(t, &cursor)), &cursor)?;
        tokio::time::sleep(PAUSE).await;
    }
    Ok(added)
}

fn sync_error_summary(error: &anyhow::Error) -> String {
    if let Some(error) = error.downcast_ref::<crate::session::SessionError>() {
        format!("Zalo trả mã lỗi {}", error.code)
    } else if let Some(error) = error.downcast_ref::<reqwest::Error>() {
        if error.is_timeout() {
            "hết thời gian chờ kết nối".into()
        } else {
            "lỗi kết nối đến Zalo".into()
        }
    } else {
        "lỗi đồng bộ; xem log --dev".into()
    }
}

/// Returns `true` for numeric server message IDs accepted as `/api/cm/getoldv2` cursors.
/// Local synthetic IDs (`out_*`, `msg_*`, `{thread}_{ts}`) and `"0"` are rejected by the server.
pub fn is_server_msg_id(id: &str) -> bool {
    !id.is_empty() && id != "0" && id.bytes().all(|b| b.is_ascii_digit())
}

/// Scan `messages` (assumed sorted oldest-first) for the oldest valid numeric server message ID.
pub fn oldest_server_msg_id(messages: &[chat::ChatMessage]) -> Option<String> {
    messages
        .iter()
        .map(|m| m.id.as_str())
        .find(|id| is_server_msg_id(id))
        .map(str::to_string)
}

/// Next pagination step after merging one cloud history page (`/api/cm/getrecentv2` or `getoldv2`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloudPageAction {
    /// Retry the same cursor against cold storage (`isOld = 1` / `getoldv2`).
    SwitchToOldStorage,
    /// Advance to `next_cursor` and request the next older page.
    Continue {
        next_cursor: String,
        next_is_old: bool,
    },
    /// Server reported `more_after = true` but did not return a distinct valid cursor.
    /// Treated as a retryable failure so the thread is never permanently locked out.
    Stalled,
    /// Server explicitly reported `more_after = false` (no older history).
    Exhausted,
}

/// Decide the next cloud pagination step from the merged page metadata.
///
/// Unlike a naive `new_len == prev_len` check, a page containing only already-persisted or
/// filtered messages still advances when `more_after` is `true` and the cursor moves to a
/// distinct valid server message ID; the caller bounds total iterations via `MAX_CLOUD_PAGES`.
pub fn next_cloud_page_action(
    cursor: &str,
    is_old: bool,
    prev_len: usize,
    new_len: usize,
    more_after: bool,
    next_is_old: bool,
    next_cursor: Option<String>,
) -> CloudPageAction {
    if new_len == prev_len && !is_old && next_is_old && more_after {
        return CloudPageAction::SwitchToOldStorage;
    }
    if !more_after {
        return CloudPageAction::Exhausted;
    }
    match next_cursor.filter(|nc| is_server_msg_id(nc) && nc != cursor) {
        Some(nc) => CloudPageAction::Continue {
            next_cursor: nc,
            next_is_old,
        },
        None => CloudPageAction::Stalled,
    }
}

/// Compute the SQLite read window for a `LoadGroupHistory` request, respecting any prior
/// window escalation (`min_window`) when earlier clicks hit a full raw window of duplicate rows.
pub fn compute_local_db_window(have: usize, min_window: usize) -> usize {
    have.saturating_add(300).max(min_window).max(500)
}

/// Compute the escalated minimum SQLite window for the next click when a full raw window
/// (`raw_db_rows >= load_limit`) yielded no additional deduplicated messages (`loaded_len <= have`).
/// Returns `None` when the window should reset (more messages were delivered or DB is exhausted).
pub fn next_escalated_db_window(
    load_limit: usize,
    raw_db_rows: usize,
    loaded_len: usize,
    have: usize,
) -> Option<usize> {
    if raw_db_rows >= load_limit && loaded_len <= have {
        Some(load_limit.saturating_add(300))
    } else {
        None
    }
}

/// Final UI notification outcome after a `LoadGroupHistory` request finishes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryLoadOutcome {
    /// Delivered `added` older messages to the thread.
    LoadedMore { added: usize },
    /// Transient network or API failure; never lock out the load-more button.
    TransientError,
    /// Group/Cloud history is exhausted both locally and on the server.
    ReachedStart,
    /// User explicitly requested older 1-1 DM history and local SQLite is exhausted.
    DirectChatLocalExhausted,
    /// Silent completion (for example, auto-hydrate on a 1-1 DM with no extra local rows).
    Silent,
}

/// Decide which UI event to emit after a `LoadGroupHistory` run completes.
///
/// Local exhaustion is determined by comparing `raw_db_rows < load_limit` (raw SQLite rows
/// returned before in-memory deduplication) instead of comparing deduped `loaded_len >= COUNT(*)`,
/// which can stay false forever if any near-duplicate pair was merged in RAM.
#[allow(clippy::too_many_arguments)]
pub fn decide_history_load_outcome(
    is_cloud_backed: bool,
    user_initiated: bool,
    have: usize,
    loaded_len: usize,
    raw_db_rows: usize,
    load_limit: usize,
    server_exhausted: bool,
    has_api_error: bool,
) -> HistoryLoadOutcome {
    if loaded_len > have {
        return HistoryLoadOutcome::LoadedMore {
            added: loaded_len - have,
        };
    }
    if has_api_error {
        return HistoryLoadOutcome::TransientError;
    }
    let local_db_exhausted = raw_db_rows < load_limit;
    if is_cloud_backed && server_exhausted && local_db_exhausted {
        return HistoryLoadOutcome::ReachedStart;
    }
    if !is_cloud_backed && user_initiated && local_db_exhausted {
        return HistoryLoadOutcome::DirectChatLocalExhausted;
    }
    HistoryLoadOutcome::Silent
}

/// Returns `true` when selecting a thread should trigger a one-shot hydration from SQLite
/// (and cloud for groups / Cloud của tôi).
///
/// `already_hydrated` is tracked separately from `reached_start` so 1-1 DMs with `<= preload_limit`
/// messages are hydrated once instead of re-triggering on every conversation switch.
pub fn should_auto_hydrate_thread(
    switched_thread: bool,
    current_len: usize,
    preload_limit: usize,
    already_hydrated: bool,
    reached_start: bool,
) -> bool {
    (switched_thread || current_len == 0)
        && current_len <= preload_limit
        && !already_hydrated
        && !reached_start
}

/// The oldest server message id after a merge, or `None` when the page didn't move the cursor
/// back (the server returned only messages we already had); continuing would loop forever.
/// Local echoes (`out_*`) are not valid cursors, hence the digits-only filter.
fn next_cursor(t: &Thread, current: &str) -> Option<String> {
    oldest_server_msg_id(&t.messages).filter(|oldest| oldest != current)
}

fn require_next_cursor(candidate: Option<String>, current: &str) -> Result<String> {
    candidate
        .filter(|cursor| !cursor.is_empty() && cursor != current)
        .ok_or_else(|| {
            anyhow::anyhow!("server indicated more history but the cursor did not advance")
        })
}

/// Lifetime of a login-issued `temp_key` from `transfer_after_login` (`main-startup.js`: `6e5` ms).
pub const MOBILE_TEMP_KEY_TTL_SECS: u64 = 600;

static LATEST_MOBILE_TEMP_KEY: std::sync::Mutex<(String, u64)> =
    std::sync::Mutex::new((String::new(), 0));
static HANDLED_AUTO_SYNC_TEMP_KEYS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashSet<String>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashSet::new()));

/// Clear deduplicated auto-sync `temp_key` history (called on account switch/logout).
pub fn clear_handled_auto_sync_temp_keys() {
    if let Ok(mut set) = HANDLED_AUTO_SYNC_TEMP_KEYS.lock() {
        set.clear();
    }
}

/// Record `temp_key` as handled for post-login auto-sync; returns `true` only once per key.
pub fn mark_auto_sync_temp_key_handled(temp_key: &str) -> bool {
    let trimmed = temp_key.trim();
    if trimmed.is_empty() {
        return false;
    }
    if let Ok(mut set) = HANDLED_AUTO_SYNC_TEMP_KEYS.lock() {
        if set.len() > 64 {
            set.clear();
        }
        return set.insert(trimmed.to_string());
    }
    false
}

/// Record a fresh `temp_key` received from a `transfer_after_login` control event with a 10-minute TTL.
pub fn set_latest_mobile_temp_key(temp_key: &str) {
    let trimmed = temp_key.trim().to_string();
    let issued_at = if trimmed.is_empty() {
        0
    } else {
        u64::try_from(crate::login::unix_now()).unwrap_or(0)
    };
    set_latest_mobile_temp_key_at(&trimmed, issued_at);
}

/// Record a `temp_key` with an explicit unix-seconds timestamp (for deterministic TTL testing).
pub fn set_latest_mobile_temp_key_at(temp_key: &str, issued_at_secs: u64) {
    if let Ok(mut g) = LATEST_MOBILE_TEMP_KEY.lock() {
        *g = (temp_key.trim().to_string(), issued_at_secs);
    }
}

/// Return the recorded `temp_key` only if it is still within [`MOBILE_TEMP_KEY_TTL_SECS`] at `now_secs`.
pub fn latest_mobile_temp_key_at(now_secs: u64) -> String {
    LATEST_MOBILE_TEMP_KEY
        .lock()
        .ok()
        .and_then(|g| {
            let (ref key, issued_at) = *g;
            if key.is_empty() || issued_at == 0 {
                None
            } else if now_secs.saturating_sub(issued_at) <= MOBILE_TEMP_KEY_TTL_SECS {
                Some(key.clone())
            } else {
                None
            }
        })
        .unwrap_or_default()
}

/// Return the most recent non-expired `temp_key` issued by the user's phone on login (if any).
pub fn latest_mobile_temp_key() -> String {
    let now = u64::try_from(crate::login::unix_now()).unwrap_or(0);
    latest_mobile_temp_key_at(now)
}
/// Language-independent phone sync lifecycle phase emitted by WebSocket/`lp_ctl` handlers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum MobileSyncPhase {
    None = 0,
    WaitingConfirm = 1,
    Confirmed = 2,
    Completed = 3,
    Rejected = 4,
    Error = 5,
}

impl MobileSyncPhase {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::WaitingConfirm,
            2 => Self::Confirmed,
            3 => Self::Completed,
            4 => Self::Rejected,
            5 => Self::Error,
            _ => Self::None,
        }
    }

    /// Infers a lifecycle phase from legacy status strings across Vietnamese and English UI modes.
    pub fn infer_from_status(st: &str) -> Self {
        let lower = st.to_lowercase();
        if lower.contains("từ chối") || lower.contains("declined") || lower.contains("rejected") {
            Self::Rejected
        } else if lower.contains("lỗi")
            || lower.contains("không thể")
            || lower.contains("thất bại")
            || lower.contains("error")
            || lower.contains("could not")
            || lower.contains("failed")
        {
            Self::Error
        } else if lower.contains("thành công")
            || lower.contains("sync completed")
            || lower.contains("decrypted & synced")
        {
            Self::Completed
        } else if lower.contains("đã xác nhận")
            || lower.contains("confirmed")
            || lower.contains("đang nén")
            || lower.contains("compressing")
            || lower.contains("giải mã")
            || lower.contains("decrypt")
            || lower.contains("bỏ qua 1 phân vùng")
            || lower.contains("skipped 1 partition")
            || lower.contains("chờ gói khóa phiên")
            || lower.contains("waiting for session metadata")
            || lower.contains("đã nhận gói đồng bộ")
        {
            Self::Confirmed
        } else if !st.trim().is_empty() {
            Self::WaitingConfirm
        } else {
            Self::None
        }
    }
}

static LAST_MOBILE_SYNC_STATUS: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
static LAST_MOBILE_SYNC_PHASE: std::sync::atomic::AtomicU8 =
    std::sync::atomic::AtomicU8::new(MobileSyncPhase::None as u8);

/// Record both the typed lifecycle phase and display status returned by the user's phone.
pub fn set_mobile_sync_state(phase: MobileSyncPhase, status: Option<String>) {
    LAST_MOBILE_SYNC_PHASE.store(phase as u8, Ordering::Release);
    if let Ok(mut g) = LAST_MOBILE_SYNC_STATUS.lock() {
        *g = status;
    }
}

/// Read the latest language-independent phone sync lifecycle phase.
pub fn last_mobile_sync_phase() -> MobileSyncPhase {
    MobileSyncPhase::from_u8(LAST_MOBILE_SYNC_PHASE.load(Ordering::Acquire))
}

/// Record the latest status returned by the user's phone (`WaitingConfirmOnPhone`, `MobileBusyRestoring`, etc.).
pub fn set_last_mobile_sync_status(status: Option<String>) {
    let phase = status
        .as_deref()
        .map(MobileSyncPhase::infer_from_status)
        .unwrap_or(MobileSyncPhase::None);
    set_mobile_sync_state(phase, status);
}

static LAST_PHONE_SYNC_ERROR: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

fn set_last_phone_sync_error(error: Option<String>) {
    if let Ok(mut g) = LAST_PHONE_SYNC_ERROR.lock() {
        *g = error;
    }
}

/// Why the phone (Sync V2) step of the last `sync_phone_messages` run could not start,
/// e.g. no Zalo PC WASM on this machine. `None` when it started or was not attempted.
pub fn last_phone_sync_error() -> Option<String> {
    LAST_PHONE_SYNC_ERROR.lock().ok().and_then(|g| g.clone())
}

/// Read the latest status returned by the user's phone during `sync_phone_messages`.
pub fn last_mobile_sync_status() -> Option<String> {
    LAST_MOBILE_SYNC_STATUS.lock().ok().and_then(|g| g.clone())
}


static CURRENT_SYNC_KEYS: std::sync::Mutex<Option<(rsa::RsaPrivateKey, String)>> =
    std::sync::Mutex::new(None);

/// Retrieve the active RSA 2048 keys used for mobile sync decryption without consuming them.
pub fn get_sync_keys() -> Option<(rsa::RsaPrivateKey, String)> {
    CURRENT_SYNC_KEYS.lock().ok().and_then(|g| g.clone())
}

/// Retrieve the active RSA 2048 public key.
pub fn get_sync_public_key() -> Option<String> {
    CURRENT_SYNC_KEYS.lock().ok().and_then(|g| g.as_ref().map(|(_, pub_k)| pub_k.clone()))
}
/// Clear the active sync keys once sync is finalized.
pub fn clear_sync_keys() {
    if let Ok(mut g) = CURRENT_SYNC_KEYS.lock() {
        *g = None;
    }
}

/// Load (hoặc gen 1 lần + lưu `accounts/<uin>/sync_rsa_identity.json`) RSA-2048 key cố định của
/// tài khoản cho V1 `pullMobileMsg` (`cmd 12000`). Đúng Zalo PC: phone match
/// `pc_name`+`public_key` khi gửi `user_confirm` về — key mới mỗi lần khiến
/// phone thấy thiết bị lạ, bấm vào thông báo không mở được.
pub fn generate_sync_public_key_for(uin: &str) -> String {
    use rsa::pkcs8::{DecodePrivateKey, EncodePrivateKey, EncodePublicKey};
    use rsa::{RsaPrivateKey, RsaPublicKey};
    use base64::Engine;

    let path = crate::account_manager::sync_rsa_path_for(uin);
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(raw) = std::fs::read_to_string(&path) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(pem) = v.get("private_pem").and_then(|x| x.as_str()) {
                if let Ok(priv_key) = RsaPrivateKey::from_pkcs8_pem(pem) {
                    let pub_key = RsaPublicKey::from(&priv_key);
                    if let Ok(der) = pub_key.to_public_key_der() {
                        let b64 = base64::engine::general_purpose::STANDARD.encode(der.as_bytes());
                        if let Ok(mut g) = CURRENT_SYNC_KEYS.lock() {
                            *g = Some((priv_key, b64.clone()));
                        }
                        crate::logger::log_sync("rsa: dùng key đã lưu");
                        return b64;
                    }
                }
            }
        }
    }
    let mut rng = rsa::rand_core::OsRng;
    if let Ok(priv_key) = RsaPrivateKey::new(&mut rng, 2048) {
        let pub_key = RsaPublicKey::from(&priv_key);
        if let Ok(der) = pub_key.to_public_key_der() {
            let b64 = base64::engine::general_purpose::STANDARD.encode(der.as_bytes());
            if let Ok(pem) = priv_key.to_pkcs8_pem(rsa::pkcs8::LineEnding::LF) {
                let doc = serde_json::json!({ "private_pem": pem.as_str() });
                let text = serde_json::to_string_pretty(&doc).unwrap_or_default();
                let _ = crate::data_dir::write_private_atomic(&path, text.as_bytes());
            }
            if let Ok(mut g) = CURRENT_SYNC_KEYS.lock() {
                *g = Some((priv_key, b64.clone()));
            }
            crate::logger::log_sync("rsa: đã gen key mới + lưu");
            return b64;
        }
    }
    String::new()
}

/// Synchronize 1-1 and group messages from the user's phone and Zalo cloud (`Đồng bộ tin nhắn từ điện thoại`, #68).
///
/// Workflow:
/// 1. Sends mobile pull signal (tries Sync V2 `cmd 590` first for iOS, and automatically falls back
///    to Sync V1 `/api/message/pull_mobile_msg` `cmd 12000` for Android if V2 receives no response).
/// 2. Drains `lp_chat` (`get_chat_from_polling`) across multiple batches to collect queued 1-1 & group messages.
/// 3. Queries `/api/preloadconvers/get-last-msgs` (`get_last_msgs`) in 25-thread batches across all
///    1-1 and group conversations and merges messages into `threads`.
/// 4. Fetches recent & older pages via `/api/cm/getrecentv2` and `/api/cm/getoldv2` for Cloud & groups.
/// 5. Persists all merged messages to per-account SQLite (`accounts/<uin>_history.db`) and cache.
///
/// Returns `(added_messages, synced_threads_count)`.
pub async fn sync_phone_messages<F>(
    s: &Session,
    poll_state: &tokio::sync::Mutex<chat::PollState>,
    threads: &mut Vec<Thread>,
    on_progress: F,
) -> Result<(usize, usize)>
where
    F: FnMut(f32, String),
{
    sync_phone_messages_opts(s, poll_state, threads, true, on_progress).await
}

/// Detailed result for the GUI so partial fetch failures are not reported as success.
#[derive(Debug, Default)]
pub(crate) struct PhoneSyncReport {
    pub(crate) added: usize,
    pub(crate) active_threads: usize,
    pub(crate) phone_confirmed: bool,
    pub(crate) phone_imported: usize,
    pub(crate) warnings: Vec<String>,
}

/// Synchronize messages with explicit control over whether to send a wake-up/pull prompt
/// (`send_phone_prompt`) to the user's phone or only drain server/cloud queues.
pub async fn sync_phone_messages_opts<F>(
    s: &Session,
    poll_state: &tokio::sync::Mutex<chat::PollState>,
    threads: &mut Vec<Thread>,
    send_phone_prompt: bool,
    on_progress: F,
) -> Result<(usize, usize)>
where
    F: FnMut(f32, String),
{
    let report =
        sync_phone_messages_with_report(s, poll_state, threads, send_phone_prompt, on_progress)
            .await?;
    Ok((report.added, report.active_threads))
}

/// Dispatch an already-opened Sync V2 session over the live authenticated WebSocket (`cmd 590`).
/// Waits briefly if the WebSocket is still establishing or reconnecting, because Zalo's HTTP
/// `/api/transfer-sync-v2/request-sync` route returns 404 in production.
/// Returns `(active_sync_id, sent_via_ws, ws_ack_gen, failure_reason)`.
async fn dispatch_sync_v2_session(
    s: &Session,
    sync_id: String,
    partitions: &[String],
    temp_key: &str,
) -> (Option<String>, bool, u64, Option<String>) {
    if !crate::socket::wait_until_connected(Duration::from_secs(5)).await {
        set_active_v2_sync_id(None);
        crate::logger::log_sync("V2 WS chưa kết nối sau 5s — chuyển sang V1 HTTP");
        return (
            None,
            false,
            0,
            Some(
                crate::i18n::tr(
                    "WebSocket chưa kết nối để gửi Sync V2",
                    "WebSocket not connected for Sync V2",
                )
                .to_string(),
            ),
        );
    }
    let ack_gen = crate::socket::sync_request_ack_gen();
    match chat::send_sync_v2_request_with_temp_key(s, &sync_id, partitions, temp_key) {
        Ok(true) => (Some(sync_id), true, ack_gen, None),
        Ok(false) => {
            set_active_v2_sync_id(None);
            crate::logger::log_sync("V2 gửi WS cmd 590 thất bại (socket ngắt kết nối)");
            (
                None,
                false,
                ack_gen,
                Some(
                    crate::i18n::tr(
                        "WebSocket ngắt kết nối khi gửi Sync V2",
                        "WebSocket disconnected while sending Sync V2",
                    )
                    .to_string(),
                ),
            )
        }
        Err(e) => {
            set_active_v2_sync_id(None);
            crate::logger::log_sync(&format!("V2 tạo gói cmd 590 FAIL: {e}"));
            (None, false, ack_gen, Some(e.to_string()))
        }
    }
}

/// Open a Sync V2 session and dispatch the request over the live WebSocket (`cmd 590`).
async fn start_sync_v2_session(s: &Session, partitions: &[String], temp_key: &str) -> Option<String> {
    match chat::wake_phone_sync_v2(s).await {
        Ok(sync_id) => dispatch_sync_v2_session(s, sync_id, partitions, temp_key)
            .await
            .0,
        Err(e) => {
            set_active_v2_sync_id(None);
            crate::logger::log_sync(&format!("V2 mở session FAIL: {e}"));
            None
        }
    }
}

/// Synchronize messages and retain non-fatal endpoint failures for the completion event.
///
/// # Errors
/// Returns an error when there is no active login or required local persistence fails.
pub(crate) async fn sync_phone_messages_with_report<F>(
    s: &Session,
    poll_state: &tokio::sync::Mutex<chat::PollState>,
    threads: &mut Vec<Thread>,
    send_phone_prompt: bool,
    on_progress: F,
) -> Result<PhoneSyncReport>
where
    F: FnMut(f32, String),
{
    let mode = if send_phone_prompt {
        PhoneSyncMode::ManualPhonePrompt
    } else {
        PhoneSyncMode::BackgroundServerOnly
    };
    sync_phone_messages_with_mode(s, poll_state, threads, mode, on_progress).await
}

/// Synchronize messages under an explicit [`PhoneSyncMode`] (background server-only,
/// post-login auto-sync with `temp_key`, or user-initiated manual sync).
///
/// # Errors
/// Returns an error when there is no active login or required local persistence fails.
pub(crate) async fn sync_phone_messages_with_mode<F>(
    s: &Session,
    poll_state: &tokio::sync::Mutex<chat::PollState>,
    threads: &mut Vec<Thread>,
    mode: PhoneSyncMode,
    mut on_progress: F,
) -> Result<PhoneSyncReport>
where
    F: FnMut(f32, String),
{
    if s.login.is_none() {
        anyhow::bail!("chưa đăng nhập");
    }
    let send_phone_prompt = mode.is_phone_sync();
    let is_auto_phone = matches!(mode, PhoneSyncMode::AutoPhoneWithTempKey(_));
    let req_temp_key = mode.temp_key();
    let uin = s
        .login
        .as_ref()
        .map(|l| l.uin.as_str())
        .unwrap_or_default()
        .to_string();
    let pub_key = generate_sync_public_key_for(&uin);
    let before_total: usize = threads.iter().map(|t| t.messages.len()).sum();
    let mut warnings = Vec::new();

    let mut phone_confirmed_any = false;
    if send_phone_prompt {
        set_last_mobile_sync_status(None);
        set_last_phone_sync_error(None);
        reset_sync_v2_imported_count();

        on_progress(
            0.10,
            if is_auto_phone {
                crate::i18n::tr(
                    "🔄 Đang tự động đồng bộ tin nhắn từ điện thoại sau khi đăng nhập…",
                    "🔄 Auto-syncing messages from your phone after login…",
                )
                .to_string()
            } else {
                crate::i18n::tr(
                    "📲 Đang gửi yêu cầu đồng bộ tới Zalo trên điện thoại (hãy mở Zalo trên điện thoại và bấm 'Đồng bộ ngay')…",
                    "📲 Sending sync request to Zalo on your phone (open Zalo on your phone and tap 'Sync now')…",
                )
                .to_string()
            },
        );
        let mut partitions = Vec::new();
        let (mut v2_sync_id, mut v2_via_ws, mut ws_ack_gen, mut v2_fail_reason) =
            match chat::wake_phone_sync_v2(s).await {
                Ok(sync_id) => {
                    partitions = chat::resolve_thread_partitions(s, threads).await;
                    crate::logger::log_sync(&format!(
                        "Tìm được {} partitions cho sync (auto={is_auto_phone}, has_temp_key={})",
                        partitions.len(),
                        !req_temp_key.is_empty()
                    ));
                    dispatch_sync_v2_session(s, sync_id, &partitions, req_temp_key).await
                }
                Err(e) => {
                    set_active_v2_sync_id(None);
                    crate::logger::log_sync(&format!(
                        "V2 mở session FAIL (chuyển sang V1 ngay): {e}"
                    ));
                    (None, false, 0, Some(e.to_string()))
                }
            };

        let mut v2_got_response = false;
        let mut v2_conv_fallback_tried = partitions.is_empty();
        let probe_start = std::time::Instant::now();
        if v2_sync_id.is_some() {
            for step in 0..36 {
                if PHONE_SYNC_CANCEL.load(Ordering::Relaxed) {
                    if let Some(sid) = v2_sync_id.as_deref() {
                        crate::socket::send_sync_ack_delete(
                            sid,
                            crate::socket::SYNC_DISPOSE_USER_CANCEL,
                        );
                        remove_sync_v2_session(sid);
                    }
                    set_active_v2_sync_id(None);
                    return Ok(PhoneSyncReport::default());
                }
                if last_mobile_sync_phase() != MobileSyncPhase::None
                    || last_mobile_sync_status().is_some()
                {
                    v2_got_response = true;
                    break;
                }
                if v2_via_ws {
                    if let Some((err_code, err_msg)) =
                        crate::socket::sync_request_ack_detail_since(ws_ack_gen)
                    {
                        v2_via_ws = false;
                        if err_code == 0 {
                            on_progress(
                                0.14,
                                if is_auto_phone {
                                    crate::i18n::tr(
                                        "🔄 Đã gửi yêu cầu tự động đồng bộ tới điện thoại…",
                                        "🔄 Sent automatic sync request to your phone…",
                                    )
                                    .to_string()
                                } else {
                                    crate::i18n::tr(
                                        "📲 Đã gửi yêu cầu đồng bộ tới điện thoại — hãy mở Zalo trên điện thoại và bấm 'Đồng bộ'…",
                                        "📲 Sent sync request to your phone — open Zalo on your phone and tap 'Sync'…",
                                    )
                                    .to_string()
                                },
                            );
                        } else {
                            let detail = if err_msg.is_empty() {
                                format!("WS cmd 590 error_code={err_code}")
                            } else {
                                format!("WS cmd 590 error_code={err_code} ({err_msg})")
                            };
                            crate::logger::log_sync(&format!("V2 {detail}"));
                            if !v2_conv_fallback_tried {
                                v2_conv_fallback_tried = true;
                                if let Some(old_sid) = v2_sync_id.take() {
                                    crate::socket::send_sync_ack_delete(
                                        &old_sid,
                                        crate::socket::SYNC_DISPOSE_ERROR,
                                    );
                                    remove_sync_v2_session(&old_sid);
                                }
                                set_active_v2_sync_id(None);
                                if let Ok(new_sid) = chat::wake_phone_sync_v2(s).await {
                                    let (next_sid, next_ws, next_gen, next_err) =
                                        dispatch_sync_v2_session(s, new_sid, &[], req_temp_key)
                                            .await;
                                    v2_sync_id = next_sid;
                                    v2_via_ws = next_ws;
                                    ws_ack_gen = next_gen;
                                    if v2_sync_id.is_some() {
                                        continue;
                                    }
                                    v2_fail_reason = next_err.or(Some(detail));
                                } else {
                                    v2_fail_reason = Some(detail);
                                }
                            } else {
                                v2_fail_reason = Some(detail);
                            }
                            break;
                        }
                    }
                }
                if step == 6 || step == 18 {
                    if let Some(sid) = v2_sync_id.as_deref() {
                        let woke = crate::socket::send_mobile_wakeup(sid);
                        crate::logger::log_sync(&format!(
                            "V2 chưa phản hồi ở bước {step} -> gửi wake-up cmd 592: woke={woke}"
                        ));
                    }
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }

        let mut v1_request = None;
        if !v2_got_response {
            if let Some(sid) = v2_sync_id.take() {
                crate::logger::log_sync(&format!(
                    "V2 chưa có phản hồi từ điện thoại sau {:.1}s; chuyển sang V1",
                    probe_start.elapsed().as_secs_f64()
                ));
                crate::socket::send_sync_ack_delete(&sid, crate::socket::SYNC_DISPOSE_OUTDATED);
                remove_sync_v2_session(&sid);
            } else {
                crate::logger::log_sync("V2 không gửi được yêu cầu; chuyển sang V1");
            }
            set_active_v2_sync_id(None);
            set_last_phone_sync_error(None);
            set_last_mobile_sync_status(None);
            if !pub_key.is_empty() {
                PHONE_SYNC_V1_REQUESTED.store(true, Ordering::Release);
                let request = PhoneSyncV1Request;
                match chat::request_phone_sync_with_temp_key(s, &pub_key, req_temp_key).await {
                    Ok(resp) => {
                        let ec = resp
                            .get("error_code")
                            .and_then(serde_json::Value::as_i64);
                        let code = ec.map_or_else(|| "missing".to_owned(), |code| code.to_string());
                        crate::logger::log_sync(&format!(
                            "V1 pull_mobile_msg response: error_code={code}"
                        ));
                        if ec == Some(0) {
                            v1_request = Some(request);
                            on_progress(
                                0.15,
                                if is_auto_phone {
                                    crate::i18n::tr(
                                        "🔄 Đã gửi yêu cầu tự động đồng bộ tới điện thoại…",
                                        "🔄 Sent automatic sync request to your phone…",
                                    )
                                    .to_string()
                                } else {
                                    crate::i18n::tr(
                                        "📲 Đã gửi yêu cầu đồng bộ tới Zalo trên điện thoại — hãy mở Zalo trên điện thoại và bấm 'Đồng bộ'…",
                                        "📲 Sent sync request to Zalo on your phone — open Zalo on your phone and tap 'Sync'…",
                                    )
                                    .to_string()
                                },
                            );
                        } else {
                            let em = resp
                                .get("error_message")
                                .and_then(|v| v.as_str())
                                .unwrap_or(crate::i18n::tr(
                                    "máy chủ từ chối yêu cầu đồng bộ V1",
                                    "server rejected V1 sync request",
                                ));
                            let v2_note = v2_fail_reason
                                .as_deref()
                                .map(|r| format!("; V2: {r}"))
                                .unwrap_or_default();
                            let err = if crate::i18n::is_english() {
                                format!("⚠️ Phone sync V1 request failed (code {code}): {em}{v2_note}")
                            } else {
                                format!("⚠️ Yêu cầu đồng bộ V1 thất bại (code {code}): {em}{v2_note}")
                            };
                            if !is_auto_phone {
                                set_last_phone_sync_error(Some(err.clone()));
                                on_progress(0.15, err);
                            } else {
                                crate::logger::log_sync(&format!("Auto-sync V1 skipped error toast: {err}"));
                            }
                        }
                    }
                    Err(e) => {
                        crate::logger::log_sync(&format!("V1 pull_mobile_msg FAIL: {e}"));
                        let v2_note = v2_fail_reason
                            .as_deref()
                            .map(|r| format!("; V2: {r}"))
                            .unwrap_or_default();
                        let err = if crate::i18n::is_english() {
                            format!("⚠️ Could not send sync request to phone: {e}{v2_note}")
                        } else {
                            format!("⚠️ Không gửi được yêu cầu đồng bộ tới điện thoại: {e}{v2_note}")
                        };
                        if !is_auto_phone {
                            set_last_phone_sync_error(Some(err.clone()));
                            on_progress(0.15, err);
                        } else {
                            crate::logger::log_sync(&format!("Auto-sync V1 skipped error toast: {err}"));
                        }
                    }
                }
            } else if !is_auto_phone {
                let err = crate::i18n::tr(
                    "⚠️ Không tạo được khoá RSA đồng bộ cho điện thoại",
                    "⚠️ Could not generate RSA sync key for phone",
                )
                .to_string();
                set_last_phone_sync_error(Some(err.clone()));
                on_progress(0.15, err);
            }
        }

        let v1_active = v1_request.is_some();
        let max_confirm_secs = if is_auto_phone { 35 } else { 90 };
        let confirm_window = if v2_sync_id.is_some() {
            Duration::from_secs(max_confirm_secs).saturating_sub(probe_start.elapsed())
        } else if v1_active {
            Duration::from_secs(max_confirm_secs)
        } else {
            Duration::ZERO
        };
        let deadline = std::time::Instant::now() + confirm_window;
        let mut confirmed = false;
        let mut rejected = false;
        let mut had_error = false;
        while std::time::Instant::now() < deadline {
            if PHONE_SYNC_CANCEL.load(Ordering::Relaxed) {
                if let Some(sid) = v2_sync_id.as_deref() {
                    crate::socket::send_sync_ack_delete(
                        sid,
                        crate::socket::SYNC_DISPOSE_USER_CANCEL,
                    );
                    remove_sync_v2_session(sid);
                }
                if v1_active {
                    let _ = chat::cancel_phone_sync(s, &pub_key).await;
                }
                set_active_v2_sync_id(None);
                return Ok(PhoneSyncReport::default());
            }
            let phase = last_mobile_sync_phase();
            let status_opt = last_mobile_sync_status();
            match phase {
                MobileSyncPhase::Error => {
                    let msg = status_opt.unwrap_or_else(|| {
                        crate::i18n::tr(
                            "⚠️ Điện thoại báo lỗi đồng bộ",
                            "⚠️ Phone reported a sync error",
                        )
                        .to_string()
                    });
                    had_error = true;
                    set_last_phone_sync_error(Some(msg.clone()));
                    on_progress(1.0, msg);
                    break;
                }
                MobileSyncPhase::Rejected => {
                    let msg = status_opt.unwrap_or_else(|| {
                        crate::i18n::tr(
                            "⚠️ Bạn đã từ chối yêu cầu đồng bộ tin nhắn trên điện thoại",
                            "⚠️ You declined the message sync request on your phone",
                        )
                        .to_string()
                    });
                    rejected = true;
                    set_last_phone_sync_error(Some(msg.clone()));
                    on_progress(1.0, msg);
                    break;
                }
                MobileSyncPhase::Confirmed | MobileSyncPhase::Completed => {
                    let msg = status_opt.unwrap_or_else(|| {
                        crate::i18n::tr(
                            "📲 Điện thoại đã xác nhận đồng bộ…",
                            "📲 Phone confirmed sync…",
                        )
                        .to_string()
                    });
                    confirmed = true;
                    on_progress(0.40, msg);
                    break;
                }
                MobileSyncPhase::WaitingConfirm => {
                    if let Some(st) = status_opt {
                        on_progress(0.20, st);
                    }
                }
                MobileSyncPhase::None => {}
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        if rejected {
            if let Some(sid) = v2_sync_id.as_deref() {
                crate::socket::send_sync_ack_delete(sid, crate::socket::SYNC_DISPOSE_USER_CANCEL);
                remove_sync_v2_session(sid);
            }
            if v1_active {
                let _ = chat::cancel_phone_sync(s, &pub_key).await;
            }
            set_active_v2_sync_id(None);
            return Ok(PhoneSyncReport::default());
        }

        if confirmed {
            phone_confirmed_any = true;
            // Đã xác nhận → chỉ chờ batch / BackupReady, không gửi lại request.
            on_progress(
                0.50,
                crate::i18n::tr(
                    "📲 Đã xác nhận — chờ điện thoại nén & gửi gói tin…",
                    "📲 Confirmed — waiting for phone to compress & upload batches…",
                )
                .to_string(),
            );
            let mut finish_deadline = std::time::Instant::now() + Duration::from_secs(180);
            let mut v2_meta_retry_used = false;
            let mut ok = false;
            while std::time::Instant::now() < finish_deadline {
                if PHONE_SYNC_CANCEL.load(Ordering::Relaxed) {
                    break;
                }
                let v2_done = v2_sync_id.is_some()
                    && is_sync_v2_last_seen()
                    && sync_v2_inflight_count() == 0
                    && v2_sync_id
                        .as_deref()
                        .is_none_or(|sid| pending_sync_v2_batch_count(sid) == 0);
                if v2_done {
                    let count = sync_v2_imported_count();
                    let done_msg = last_mobile_sync_status()
                        .filter(|_| last_mobile_sync_phase() == MobileSyncPhase::Completed)
                        .unwrap_or_else(|| {
                            if crate::i18n::is_english() {
                                format!("🎉 Decrypted & synced {count} messages from phone into the app!")
                            } else {
                                format!("🎉 Đã giải mã & đồng bộ thành công {count} tin nhắn từ điện thoại vào ứng dụng!")
                            }
                        });
                    ok = true;
                    on_progress(0.95, done_msg);
                    tokio::time::sleep(Duration::from_millis(1200)).await;
                    let _ = sync_v2_batch_lock().lock().await;
                    break;
                }
                let missing_meta_stalled = v2_sync_id.as_deref().is_some_and(|sid| {
                    !has_sync_v2_session(sid)
                        && pending_sync_v2_batch_count(sid) > 0
                        && pending_sync_v2_last_elapsed_secs().is_some_and(|secs| secs >= 12)
                });
                if missing_meta_stalled {
                    if !v2_meta_retry_used {
                        v2_meta_retry_used = true;
                        if let Some(old_sid) = v2_sync_id.take() {
                            crate::socket::send_sync_ack_delete(
                                &old_sid,
                                crate::socket::SYNC_DISPOSE_ERROR,
                            );
                            remove_sync_v2_session(&old_sid);
                        }
                        set_active_v2_sync_id(None);
                        reset_sync_v2_imported_count();
                        set_last_mobile_sync_status(None);
                        crate::logger::log_sync(
                            "V2 thiếu metadata sau isLast=1 (12s) -> dọn phiên cũ & tự động yêu cầu phiên Sync V2 mới",
                        );
                        on_progress(
                            0.55,
                            crate::i18n::tr(
                                "🔄 Điện thoại thiếu gói khóa phiên (metadata) — đang tự động thử lại phiên đồng bộ…",
                                "🔄 Phone missed session metadata packet — automatically retrying sync session…",
                            )
                            .to_string(),
                        );
                        if let Some(new_sid) = start_sync_v2_session(s, &partitions, req_temp_key).await {
                            v2_sync_id = Some(new_sid);
                            finish_deadline = std::time::Instant::now() + Duration::from_secs(120);
                            tokio::time::sleep(Duration::from_millis(500)).await;
                            continue;
                        } else {
                            let err = crate::i18n::tr(
                                "⚠️ Đồng bộ thất bại: điện thoại không gửi gói khóa phiên (metadata) và không thể mở phiên mới — vui lòng thử lại.",
                                "⚠️ Sync failed: phone did not send session metadata and a new session could not be opened — please try again.",
                            )
                            .to_string();
                            set_last_phone_sync_error(Some(err.clone()));
                            on_progress(1.0, err);
                            break;
                        }
                    } else {
                        let err = crate::i18n::tr(
                            "⚠️ Đồng bộ thất bại: điện thoại không gửi gói khóa phiên (metadata) — hãy mở lại Zalo trên điện thoại rồi thử đồng bộ lại.",
                            "⚠️ Sync failed: phone did not send session metadata — reopen Zalo on your phone and try again.",
                        )
                        .to_string();
                        set_last_phone_sync_error(Some(err.clone()));
                        on_progress(1.0, err);
                        break;
                    }
                }
                match last_mobile_sync_phase() {
                    MobileSyncPhase::Completed => {
                        ok = true;
                        if let Some(st) = last_mobile_sync_status() {
                            on_progress(0.95, st);
                        }
                        if v2_sync_id.is_some() {
                            tokio::time::sleep(Duration::from_millis(1200)).await;
                            let _ = sync_v2_batch_lock().lock().await;
                        }
                        break;
                    }
                    MobileSyncPhase::Error => {
                        let err = last_mobile_sync_status().unwrap_or_else(|| {
                            crate::i18n::tr(
                                "⚠️ Lỗi đồng bộ từ điện thoại",
                                "⚠️ Phone sync error",
                            )
                            .to_string()
                        });
                        set_last_phone_sync_error(Some(err.clone()));
                        on_progress(1.0, err);
                        break;
                    }
                    _ => {
                        if let Some(st) = last_mobile_sync_status() {
                            on_progress(0.70, st);
                        }
                    }
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            let cancelled = PHONE_SYNC_CANCEL.load(Ordering::Relaxed);
            if !ok && !cancelled && last_phone_sync_error().is_none() {
                set_last_phone_sync_error(Some(
                    crate::i18n::tr(
                        "⚠️ Hết thời gian chờ gói tin nhắn từ điện thoại (hãy giữ Zalo trên điện thoại mở)",
                        "⚠️ Timed out waiting for message batches from phone (keep Zalo open on your phone)",
                    )
                    .to_string(),
                ));
            }
            if v1_active && !ok && !cancelled && last_phone_sync_error().is_none() {
                let error = crate::i18n::tr(
                    "⚠️ Hết thời gian chờ dữ liệu đồng bộ V1 từ điện thoại",
                    "⚠️ Timed out waiting for V1 sync data from phone",
                )
                .to_string();
                set_last_phone_sync_error(Some(error.clone()));
                on_progress(1.0, error);
            }
            // Xong (hoặc hết chờ) → 591 dọn session V2 hoặc clean/cancel V1.
            if let Some(sid) = v2_sync_id.as_deref() {
                let reason = if ok {
                    crate::socket::SYNC_DISPOSE_SUCCESS
                } else if cancelled {
                    crate::socket::SYNC_DISPOSE_USER_CANCEL
                } else {
                    crate::socket::SYNC_DISPOSE_ERROR
                };
                crate::socket::send_sync_ack_delete(sid, reason);
                remove_sync_v2_session(sid);
            }
            set_active_v2_sync_id(None);
            if cancelled && v1_active {
                let _ = chat::cancel_phone_sync(s, &pub_key).await;
            } else if let Some(pub_k) = get_sync_public_key() {
                let _ = crate::chat::clean_sync(s, &pub_k).await;
            }
            clear_sync_keys();
        } else if v2_sync_id.is_some() || v1_active {
            if !is_auto_phone && !had_error && last_phone_sync_error().is_none() {
                set_last_phone_sync_error(Some(
                    crate::i18n::tr(
                        "⚠️ Hết thời gian chờ xác nhận đồng bộ trên điện thoại",
                        "⚠️ Timed out waiting for sync confirmation on your phone",
                    )
                    .to_string(),
                ));
            } else if is_auto_phone {
                crate::logger::log_sync("Auto-sync phone confirmation window elapsed without response; continuing server catch-up");
            }
            if let Some(sid) = v2_sync_id.as_deref() {
                crate::socket::send_sync_ack_delete(sid, crate::socket::SYNC_DISPOSE_ERROR);
                remove_sync_v2_session(sid);
            }
            if v1_active {
                let _ = chat::cancel_phone_sync(s, &pub_key).await;
            }
            set_active_v2_sync_id(None);
        }
    }
    // Phase 1b: Synchronize pinned conversations from server (/api/pinconvers/list, #87)
    on_progress(
        0.18,
        "📌 Đang đồng bộ danh sách hội thoại đã ghim từ máy chủ Zalo…".to_string(),
    );
    if let Ok(pinned_val) = chat::get_pinned(s).await {
        let pinned_ids = chat::parse_pinned_conversations(&pinned_val);
        chat::apply_pinned_threads(threads, &pinned_ids);
    }

    if PHONE_SYNC_CANCEL.load(Ordering::Relaxed) {
        if send_phone_prompt {
            let _ = chat::cancel_phone_sync(s, &pub_key).await;
        }
        return Ok(PhoneSyncReport::default());
    }

    // Phase 2: Drain `lp_chat` only when native WebSocket is offline (matches Zalo PC,
    // which relies on WS 510/511 pull instead of web HTTP long-polling when socket is open).
    if !crate::socket::is_connected() {
        on_progress(
            0.22,
            "📥 WebSocket ngoại tuyến — nhận hàng đợi tin nhắn dự phòng qua HTTP…".to_string(),
        );
        for batch_idx in 0..5 {
            if PHONE_SYNC_CANCEL.load(Ordering::Relaxed) {
                if send_phone_prompt {
                    let _ = chat::cancel_phone_sync(s, &pub_key).await;
                }
                return Ok(PhoneSyncReport {
                    warnings,
                    ..PhoneSyncReport::default()
                });
            }
            let lp_res = {
                let mut ps = poll_state.lock().await;
                chat::get_chat_from_polling(s, &mut ps).await
            };
            let lp_resp = match lp_res {
                Ok(response) => response,
                Err(error) => {
                    warnings.push(format!("Hàng đợi tin nhắn: {}", sync_error_summary(&error)));
                    break;
                }
            };
            chat::merge_previews(threads, &lp_resp);
            if let Some(data_node) = lp_resp.get("data") {
                crate::unread::merge_read_points(threads, data_node);
            }
            let data_node = lp_resp.get("data").unwrap_or(&lp_resp);
            let more = data_node
                .get("more")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let has_reset = data_node
                .get("resetLastActionId")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|r| !r.is_empty() && r != "0");
            on_progress(
                0.22 + (batch_idx as f32 + 1.0) * 0.04,
                format!("📥 Đã nhận lô hàng đợi #{} từ điện thoại…", batch_idx + 1),
            );
            if more == 0 && !has_reset {
                break;
            }
        }
    }

    // Phase 3: Batch-query `/api/preloadconvers/get-last-msgs` across all 1-1 and group conversations
    on_progress(
        0.45,
        "🔄 Đang đồng bộ tin nhắn các cuộc trò chuyện 1-1 & nhóm…".to_string(),
    );
    match chat::get_last_msgs(s, &[]).await {
        Ok(response) => chat::merge_previews(threads, &response),
        Err(error) => warnings.push(format!(
            "Tải danh sách hội thoại: {}",
            sync_error_summary(&error)
        )),
    }
    let known_ids: Vec<String> = threads
        .iter()
        .filter(|t| !t.id.is_empty())
        .map(|t| {
            if t.is_group && !t.id.starts_with('g') && !t.id.starts_with("group_") {
                format!("g{}", t.id)
            } else {
                t.id.clone()
            }
        })
        .collect();
    let chunks: Vec<&[String]> = known_ids.chunks(25).collect();
    let total_chunks = chunks.len().max(1);
    for (idx, chunk) in chunks.into_iter().enumerate() {
        if PHONE_SYNC_CANCEL.load(Ordering::Relaxed) {
            if send_phone_prompt {
                let _ = chat::cancel_phone_sync(s, &pub_key).await;
            }
            return Ok(PhoneSyncReport {
                warnings,
                ..PhoneSyncReport::default()
            });
        }
        match chat::get_last_msgs(s, chunk).await {
            Ok(response) => chat::merge_previews(threads, &response),
            Err(error) => warnings.push(format!(
                "Tải tin nhắn xem trước lô {}: {}",
                idx + 1,
                sync_error_summary(&error)
            )),
        }
        let frac = 0.45 + 0.25 * ((idx + 1) as f32 / total_chunks as f32);
        on_progress(
            frac,
            format!(
                "🔄 Đang đồng bộ hội thoại 1-1 & nhóm ({}/{total_chunks} nhóm lô)…",
                idx + 1
            ),
        );
        tokio::time::sleep(Duration::from_millis(120)).await;
    }

    // Phase 4: Sync Cloud & group conversations via `/api/cm/getrecentv2` + `/api/cm/getoldv2`
    let send2me_id = s
        .login
        .as_ref()
        .map(|l| l.send2me_id.clone())
        .unwrap_or_default();
    let cm_targets: Vec<usize> = threads
        .iter()
        .enumerate()
        .filter(|(_, t)| {
            !t.id.is_empty()
                && (t.is_group
                    || t.name.contains("Cloud của tôi")
                    || (!send2me_id.is_empty() && t.id == send2me_id))
        })
        .map(|(i, _)| i)
        .collect();
    let total_cm = cm_targets.len().max(1);
    for (pos, tidx) in cm_targets.into_iter().enumerate() {
        if PHONE_SYNC_CANCEL.load(Ordering::Relaxed) {
            if send_phone_prompt {
                let _ = chat::cancel_phone_sync(s, &pub_key).await;
            }
            return Ok(PhoneSyncReport {
                warnings,
                ..PhoneSyncReport::default()
            });
        }
        let (tid, tname) = {
            let t = &threads[tidx];
            (t.id.clone(), t.name.clone())
        };
        let frac = 0.70 + 0.25 * ((pos + 1) as f32 / total_cm as f32);
        on_progress(
            frac,
            format!("☁️ Đang đồng bộ lịch sử: {tname} ({}/{total_cm})…", pos + 1),
        );
        match chat::get_cloud_messages(s, &tid, "0", false, PAGE).await {
            Ok(response) => {
                chat::merge_group_history(&mut threads[tidx], &response);
                let (has_more, is_old, last_msg_id) = chat::parse_cloud_page_meta(&response);
                if has_more {
                    if let Some(oldest) = last_msg_id.or_else(|| next_cursor(&threads[tidx], "")) {
                        match chat::get_cloud_messages(s, &tid, &oldest, is_old, PAGE).await {
                            Ok(old_response) => {
                                chat::merge_group_history(&mut threads[tidx], &old_response);
                            }
                            Err(error) if chat::is_cloud_stop_retry(&error) => {}
                            Err(error) => warnings.push(format!(
                                "Tải trang lịch sử Cloud/Nhóm: {}",
                                sync_error_summary(&error)
                            )),
                        }
                    } else {
                        warnings.push(
                            "Cloud/Nhóm: máy chủ báo còn lịch sử nhưng không có mốc phân trang"
                                .into(),
                        );
                    }
                }
            }
            Err(error) if chat::is_cloud_stop_retry(&error) => {}
            Err(error) => warnings.push(format!(
                "Tải lịch sử Cloud/Nhóm: {}",
                sync_error_summary(&error)
            )),
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }

    if PHONE_SYNC_CANCEL.load(Ordering::Relaxed) {
        if send_phone_prompt {
            let _ = chat::cancel_phone_sync(s, &pub_key).await;
        }
        return Ok(PhoneSyncReport {
            warnings,
            ..PhoneSyncReport::default()
        });
    }
    let uin_str = s.login.as_ref().map(|l| l.uin.clone()).unwrap_or_default();
    let db_path = store::db_path_for_account(&uin_str);
    on_progress(
        0.96,
        format!("💾 Đang lưu tin nhắn đã đồng bộ vào cơ sở dữ liệu {db_path}…"),
    );
    chat::resolve_thread_names(s, threads).await;
    chat::deduplicate_threads(threads, None);

    let mut snapshot = threads.clone();
    let db_path_clone = db_path.clone();
    let uin_for_cache = uin_str.clone();
    let (db_added, hydrated_threads) = tokio::task::spawn_blocking(move || -> Result<(usize, Vec<Thread>)> {
        let mut st = MessageStore::open(&db_path_clone)?;
        let n = store::persist_threads(&mut st, &snapshot)?;
        // Hydrate ngược từ SQLite để nạp toàn bộ tin nhắn 1-1 & nhóm vừa giải mã
        // từ Sync V2/V1 trước khi ghi `accounts/<uin>_threads.json`.
        let _ = st.hydrate_threads(&mut snapshot, 100);
        chat::save_threads_cache_for(&uin_for_cache, &snapshot);
        Ok((n, snapshot))
    })
    .await??;
    *threads = hydrated_threads;
    chat::resolve_thread_names(s, threads).await;
    chat::deduplicate_threads(threads, None);
    chat::save_threads_cache_for(&uin_str, threads);
    let after_total: usize = threads.iter().map(|t| t.messages.len()).sum();
    let mobile_added = sync_v2_imported_count();
    let added = (db_added + mobile_added).max(after_total.saturating_sub(before_total));
    let active_threads = threads.iter().filter(|t| !t.messages.is_empty()).count();
    let final_msg = if !warnings.is_empty() {
        format!(
            "⚠️ Đồng bộ chưa đầy đủ: +{added} tin nhắn ({active_threads} hội thoại), {} lỗi tải dữ liệu (vd. {})",
            warnings.len(),
            warnings[0]
        )
    } else if let Some(phone_note) = last_mobile_sync_status() {
        format!(
            "{phone_note} · Đã đồng bộ Cloud/Nhóm: +{added} tin nhắn ({active_threads} hội thoại)"
        )
    } else {
        format!("✅ Đã gửi yêu cầu tới điện thoại & đồng bộ Cloud/Nhóm: +{added} tin nhắn ({active_threads} hội thoại). Hãy mở Zalo trên điện thoại để xác nhận nếu muốn kéo tin nhắn 1-1 cũ.")
    };
    on_progress(1.0, final_msg);
    Ok(PhoneSyncReport {
        added,
        active_threads,
        phone_confirmed: phone_confirmed_any,
        phone_imported: mobile_added,
        warnings,
    })
}

/// Allowed apex domains for authenticated Sync V1/V2 payload downloads.
const ALLOWED_ZALO_SYNC_DOMAINS: &[&str] = &[
    "zalo.me",
    "zaloapp.com",
    "zdn.vn",
    "zadn.vn",
    "dlfl.vn",
];
/// Maximum response size accepted for authenticated Sync V1/V2 payload downloads (64 MiB).
const MAX_SYNC_DOWNLOAD_BYTES: usize = MAX_SYNC_PAYLOAD_DECOMPRESSED_BYTES;
/// Maximum response size accepted for Sync V2 metadata downloads (16 MiB).
const MAX_SYNC_V2_META_DOWNLOAD_BYTES: usize = 16 * 1024 * 1024;
/// Number of Sync V1 messages grouped into each SQLite transaction.
const SYNC_V1_TX_BATCH_SIZE: usize = 500;

/// Validate that `raw` is an HTTPS URL on an allowlisted Zalo sync domain without userinfo,
/// backslashes, or ASCII control characters before attaching session cookies.
fn validate_zalo_sync_url(raw: &str) -> Result<reqwest::Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        anyhow::bail!("empty sync url");
    }
    if trimmed.contains('\\') || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f) {
        anyhow::bail!("invalid character in sync url");
    }
    let parsed =
        reqwest::Url::parse(trimmed).map_err(|e| anyhow::anyhow!("invalid sync url: {e}"))?;
    if parsed.scheme() != "https" {
        anyhow::bail!("sync url must use https scheme");
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        anyhow::bail!("sync url must not contain userinfo");
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| anyhow::anyhow!("sync url missing host"))?
        .to_ascii_lowercase();
    if host.is_empty() || host.starts_with('.') || host.ends_with('.') || host.contains("..") {
        anyhow::bail!("invalid sync url host: {host}");
    }
    let allowed = ALLOWED_ZALO_SYNC_DOMAINS.iter().any(|&domain| {
        host.strip_suffix(domain)
            .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with('.'))
    });
    if !allowed {
        anyhow::bail!("sync url host is not allowlisted: {host}");
    }
    Ok(parsed)
}

/// Build a redirect policy allowing at most `max_hops` hops strictly inside `ALLOWED_ZALO_SYNC_DOMAINS`.
fn zalo_sync_redirect_policy(max_hops: usize) -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() > max_hops {
            return attempt.error("too many sync redirects");
        }
        if validate_zalo_sync_url(attempt.url().as_str()).is_err() {
            return attempt.error("blocked redirect outside allowlisted Zalo sync domains");
        }
        attempt.follow()
    })
}

fn build_zalo_sync_http_client(proxy_url: Option<&str>) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(60))
        .redirect(zalo_sync_redirect_policy(
            crate::session::DEFAULT_SAFE_REDIRECT_HOPS,
        ));
    let mut has_proxy = false;
    if let Some(raw_proxy) = proxy_url.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(norm) = crate::session::normalize_proxy_url(raw_proxy)? {
            let mut proxy = reqwest::Proxy::all(&norm)?;
            if let Ok(parsed) = reqwest::Url::parse(&norm) {
                let user = parsed.username();
                if !user.is_empty() {
                    let pass = parsed.password().unwrap_or("");
                    proxy = proxy.basic_auth(user, pass);
                }
            }
            builder = builder.proxy(proxy);
            has_proxy = true;
        }
    }
    if !has_proxy {
        builder = builder.dns_resolver(std::sync::Arc::new(crate::session::PublicDnsResolver));
    }
    Ok(builder.build()?)
}

fn zalo_sync_http_client(proxy_url: Option<&str>) -> Result<reqwest::Client> {
    static DIRECT_SYNC_CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    let trimmed = proxy_url.map(str::trim).filter(|s| !s.is_empty());
    if let Some(proxy) = trimmed {
        return build_zalo_sync_http_client(Some(proxy));
    }
    if let Some(client) = DIRECT_SYNC_CLIENT.get() {
        return Ok(client.clone());
    }
    let built = build_zalo_sync_http_client(None)?;
    Ok(DIRECT_SYNC_CLIENT.get_or_init(|| built).clone())
}

/// Download an authenticated Sync V1/V2 payload with strict URL allowlisting, per-hop redirect
/// validation, HTTP status check, and a hard streaming byte ceiling.
async fn download_zalo_sync_bytes(
    s: &Session,
    url: &str,
    label: &str,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    let parsed = validate_zalo_sync_url(url)?;
    let uin = s.login.as_ref().map(|l| l.uin.clone()).unwrap_or_default();
    let sek = s.zpw_sek.clone().unwrap_or_default();
    let cookie_hdr = format!("zpw_sek={sek}; zpw_uin={uin}");

    let client = zalo_sync_http_client(s.proxy_url.as_deref())?;
    let mut resp = client
        .get(parsed)
        .header("Cookie", cookie_hdr)
        .header("User-Agent", "ZaloPC-win32-26.11.12")
        .send()
        .await?;

    if !resp.status().is_success() {
        anyhow::bail!("failed to download {label}: HTTP {}", resp.status());
    }
    if let Some(content_len) = resp.content_length() {
        if content_len > max_bytes as u64 {
            anyhow::bail!(
                "failed to download {label}: response size {content_len} exceeds limit ({max_bytes} bytes)"
            );
        }
    }

    let initial_cap = resp
        .content_length()
        .and_then(|n| usize::try_from(n).ok())
        .map_or(0, |n| n.min(max_bytes).min(1024 * 1024));
    let mut out = Vec::with_capacity(initial_cap);
    while let Some(chunk) = resp.chunk().await? {
        if out.len().saturating_add(chunk.len()) > max_bytes {
            anyhow::bail!(
                "failed to download {label}: response exceeds limit ({max_bytes} bytes)"
            );
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

/// Derive the 32-byte uppercase-ASCII hex AES-256 key from decrypted Sync V1 RSA key bytes.
fn derive_sync_v1_aes_key(raw_key: &[u8]) -> Result<[u8; 32]> {
    let hex_key: String = raw_key.iter().map(|b| format!("{b:02X}")).collect();
    let key_slice = hex_key.as_bytes().get(..32).ok_or_else(|| {
        anyhow::anyhow!(
            "decrypted sync backup key too short: {} bytes (expected at least 16)",
            raw_key.len()
        )
    })?;
    let mut key = [0u8; 32];
    key.copy_from_slice(key_slice);
    Ok(key)
}

/// In-memory `std::io::Write` sink rejecting output beyond `max_bytes`.
struct BoundedWriter {
    buf: Vec<u8>,
    max_bytes: usize,
}

impl BoundedWriter {
    fn new(max_bytes: usize) -> Self {
        Self {
            buf: Vec::new(),
            max_bytes,
        }
    }

    fn into_inner(self) -> Vec<u8> {
        self.buf
    }
}

impl std::io::Write for BoundedWriter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let exceeds = self
            .buf
            .len()
            .checked_add(data.len())
            .is_none_or(|next| next > self.max_bytes);
        if exceeds {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "payload sync xz vượt quá giới hạn giải nén ({} bytes)",
                    self.max_bytes
                ),
            ));
        }
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// RAII guard that removes a temporary Sync V1 extraction directory on drop.
struct TempDirGuard(std::path::PathBuf);

impl TempDirGuard {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Create a temporary directory with owner-only (`0o700`) permissions on Unix.
fn create_private_temp_dir(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)?;
        let meta = std::fs::symlink_metadata(path)?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "temporary directory path is not a regular directory",
            ));
        }
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(path)?;
    }
    Ok(())
}

/// Compute a validated `[offset..end]` slice range within `total_len` without integer overflow.
fn checked_entry_range(offset: usize, size: usize, total_len: usize) -> Result<Option<usize>> {
    let end = offset
        .checked_add(size)
        .ok_or_else(|| anyhow::anyhow!("corrupted container: entry offset overflow"))?;
    Ok((end <= total_len).then_some(end))
}

/// Persist a batch of Sync V1 messages inside a single SQLite transaction, rolling back on error.
fn upsert_messages_in_tx(
    store: &mut MessageStore,
    batch: &[crate::store::StoredMessage],
) -> Result<usize> {
    if batch.is_empty() {
        return Ok(0);
    }
    store.conn.execute_batch("BEGIN")?;
    let mut inserted = 0usize;
    for sm in batch {
        match store.upsert_message(sm) {
            Ok(true) => inserted += 1,
            Ok(false) => {}
            Err(err) => {
                let _ = store.conn.execute_batch("ROLLBACK");
                return Err(err);
            }
        }
    }
    if let Err(err) = store.conn.execute_batch("COMMIT") {
        let _ = store.conn.execute_batch("ROLLBACK");
        return Err(err.into());
    }
    Ok(inserted)
}

/// Download, decrypt, decompress and ingest a mobile backup container (.db.crypt)
/// into `accounts/<uin>_history.db` and hydrate `accounts/<uin>_threads.json`.
pub async fn import_mobile_backup_container(
    s: &Session,
    url: &str,
    encrypted_key: &str,
) -> Result<usize> {
    use aes::cipher::{BlockDecryptMut, KeyIvInit};
    use base64::Engine;
    use rsa::Pkcs1v15Encrypt;
    use rusqlite::Connection;
    use serde_json::json;
    use std::collections::{HashMap, HashSet};
    use std::io::Cursor;
    use crate::store::StoredMessage;

    if url.is_empty() {
        anyhow::bail!("empty backup url");
    }
    validate_zalo_sync_url(url)?;

    let (priv_key, pub_key_b64) = get_sync_keys()
        .ok_or_else(|| anyhow::anyhow!("Không tìm thấy khoá RSA phiên đồng bộ hiện tại"))?;

    let raw_key = if !encrypted_key.is_empty() {
        let enc_bytes = base64::engine::general_purpose::STANDARD.decode(encrypted_key)?;
        priv_key.decrypt(Pkcs1v15Encrypt, &enc_bytes)?
    } else {
        anyhow::bail!("encrypted_key is empty");
    };
    let key_32 = derive_sync_v1_aes_key(&raw_key)?;

    let uin = s.login.as_ref().map(|l| l.uin.clone()).unwrap_or_default();
    let crypt_data =
        download_zalo_sync_bytes(s, url, "backup", MAX_SYNC_DOWNLOAD_BYTES).await?;
    if crypt_data.len() < 48 {
        anyhow::bail!("backup file too small: {} bytes", crypt_data.len());
    }

    type Aes256CbcDec = cbc::Decryptor<aes::Aes256>;

    let chunk_size = 65536;
    let iv_zero = [0u8; 16];
    let mut decrypted = Vec::with_capacity(crypt_data.len());

    for chunk in crypt_data.chunks(chunk_size) {
        let rem = chunk.len() % 16;
        let aligned_len = chunk.len() - rem;
        let mut buf = chunk[..aligned_len].to_vec();

        let dec = Aes256CbcDec::new(key_32.as_slice().into(), &iv_zero.into());
        dec.decrypt_padded_mut::<cipher::block_padding::NoPadding>(&mut buf)
            .map_err(|e| anyhow::anyhow!("{e:?}"))?;

        decrypted.extend_from_slice(&buf);
        if rem > 0 {
            decrypted.extend_from_slice(&chunk[aligned_len..]);
        }
    }

    let magic = decrypted.get(..7).unwrap_or_default();
    if magic != b"ZDB4.0\0" {
        anyhow::bail!("invalid backup container magic: {:?}", magic);
    }

    let mut offset = 14;
    if offset + 4 > decrypted.len() {
        anyhow::bail!("truncated container header");
    }
    let n_files = u32::from_be_bytes(decrypted[offset..offset + 4].try_into()?) as usize;
    offset += 4;

    let mut toc = Vec::new();
    let mut fids = Vec::new();
    let mut gids = Vec::new();

    for _ in 0..n_files {
        let Some(name_len_end) = checked_entry_range(offset, 4, decrypted.len())? else {
            break;
        };
        let name_len = u32::from_be_bytes(decrypted[offset..name_len_end].try_into()?) as usize;
        offset = name_len_end;
        let Some(name_end) = checked_entry_range(offset, name_len, decrypted.len())? else {
            break;
        };
        let raw_name = String::from_utf8_lossy(&decrypted[offset..name_end]).to_string();
        offset = name_end;
        let Some(size_end) = checked_entry_range(offset, 4, decrypted.len())? else {
            break;
        };
        let size = u32::from_be_bytes(decrypted[offset..size_end].try_into()?) as usize;
        offset = size_end;

        let safe_name = std::path::Path::new(&raw_name)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        if safe_name.is_empty() {
            toc.push((String::new(), size));
            continue;
        }
        let stem = safe_name.trim_end_matches(".db");
        if stem.starts_with("group_") {
            if let Ok(gid) = stem[6..].parse::<i64>() {
                gids.push(gid);
            }
        } else if let Ok(fid) = stem.parse::<i64>() {
            fids.push(fid);
        }

        toc.push((safe_name, size));
    }
    let toc_end = offset;

    if toc_end >= decrypted.len() {
        anyhow::bail!("corrupted container: toc extends beyond payload");
    }
    let xz_slice = &decrypted[toc_end..];
    let end_pos = xz_slice
        .windows(2)
        .rposition(|w| w == b"YZ")
        .ok_or_else(|| anyhow::anyhow!("XZ footer not found"))?
        + 2;

    let mut cursor = Cursor::new(&xz_slice[..end_pos]);
    let mut bounded = BoundedWriter::new(MAX_SYNC_PAYLOAD_DECOMPRESSED_BYTES);
    lzma_rs::xz_decompress(&mut cursor, &mut bounded)?;
    let payload = bounded.into_inner();

    let temp_dir_guard = TempDirGuard(std::env::temp_dir().join(format!(
        "ctdozlite_sync_{}",
        crate::param_cipher::random_hex(8)
    )));
    let temp_dir = temp_dir_guard.path();
    create_private_temp_dir(temp_dir)?;

    let mut curr_offset: usize = 0;
    let mut extracted_files: Vec<(String, std::path::PathBuf, Option<i64>, bool)> = Vec::new();
    let mut seen_fids: HashSet<i64> = fids.iter().copied().collect();
    let mut all_fids: Vec<i64> = fids.clone();

    for (name, size) in &toc {
        let Some(end) = checked_entry_range(curr_offset, *size, payload.len())? else {
            break;
        };
        let db_bytes = &payload[curr_offset..end];
        curr_offset = end;
        if name.is_empty() {
            continue;
        }
        let stem = name.trim_end_matches(".db");
        let is_group_db = stem.starts_with("group_");
        let file_fid = if is_group_db {
            None
        } else {
            stem.parse::<i64>().ok()
        };
        let temp_db_path = temp_dir.join(name);
        if crate::data_dir::write_private_atomic(&temp_db_path, db_bytes).is_err() {
            continue;
        }
        if let Ok(conn) = Connection::open(&temp_db_path) {
            let _ = conn.busy_timeout(std::time::Duration::from_millis(5000));
            if let Ok(mut stmt) =
                conn.prepare("SELECT DISTINCT SenderId FROM ChatContent WHERE SenderId > 0")
            {
                if let Ok(rows) = stmt.query_map([], |row| row.get::<_, i64>(0)) {
                    for sid in rows.flatten() {
                        if sid > 0 && seen_fids.insert(sid) {
                            all_fids.push(sid);
                        }
                    }
                }
            }
        }
        extracted_files.push((name.clone(), temp_db_path, file_fid, is_group_db));
    }

    let mut fid_to_uid: HashMap<i64, String> = HashMap::new();
    let mut id_map: HashMap<String, String> = HashMap::new();
    let fid_chunks: Vec<&[i64]> = if all_fids.is_empty() {
        Vec::new()
    } else {
        all_fids.chunks(200).collect()
    };
    let gid_chunks: Vec<&[i64]> = if gids.is_empty() {
        Vec::new()
    } else {
        gids.chunks(200).collect()
    };
    let n_calls = fid_chunks.len().max(gid_chunks.len());
    for i in 0..n_calls {
        let f_slice = fid_chunks.get(i).copied().unwrap_or(&[]);
        let g_slice = gid_chunks.get(i).copied().unwrap_or(&[]);
        let noise_body = json!({
            "fids": f_slice,
            "gids": g_slice
        });
        let enc_params = s.encoded_params(&noise_body)?;
        let znoise_url = format!("https://zwid.api.zalo.me/api/znoise?{}", s.common_params());
        let resp = s.post_form(&znoise_url, format!("params={enc_params}")).await?;
        let dec = s.maybe_decrypt(resp, s.session_key_bytes()).await;
        if let Some(data) = dec.get("data") {
            if let Some(arr) = data.get("fids").and_then(|v| v.as_array()) {
                for (fid, thread_id_val) in f_slice.iter().zip(arr.iter()) {
                    if let Some(tid) = thread_id_val.as_str() {
                        let tid_str = tid.trim().to_string();
                        if !tid_str.is_empty() {
                            fid_to_uid.insert(*fid, tid_str.clone());
                            if fids.contains(fid) {
                                id_map.insert(format!("{fid}.db"), tid_str);
                            }
                        }
                    }
                }
            }
            if let Some(arr) = data.get("gids").and_then(|v| v.as_array()) {
                for (gid, thread_id_val) in g_slice.iter().zip(arr.iter()) {
                    if let Some(tid) = thread_id_val.as_str() {
                        let tid_str = tid.trim().to_string();
                        if !tid_str.is_empty() {
                            id_map.insert(format!("group_{gid}.db"), tid_str);
                        }
                    }
                }
            }
        }
    }

    let db_path = crate::store::db_path_for_account(&uin);
    let mut store = crate::store::MessageStore::open(&db_path)?;

    let my_uid = s.login.as_ref().map(|l| l.uin.clone()).unwrap_or_default();
    let my_name = s.login.as_ref().map(|l| l.display_name.clone()).unwrap_or_else(|| "Tôi".into());
    let mut cached_threads = crate::chat::load_threads_cache_for(&uin);
    let mut total_imported = 0usize;
    let mut pending_batch: Vec<StoredMessage> = Vec::with_capacity(SYNC_V1_TX_BATCH_SIZE);

    for (name, temp_db_path, file_fid, is_group_db) in extracted_files {
        let Some(thread_id) = id_map.get(&name).cloned() else {
            continue;
        };

        if !thread_id.is_empty() && !cached_threads.iter().any(|t| t.id == thread_id) {
            let short: String = thread_id.chars().take(8).collect();
            cached_threads.push(Thread {
                id: thread_id.clone(),
                name: format!("Hội thoại {short}"),
                is_group: is_group_db,
                ..Default::default()
            });
        }

        let Ok(conn) = Connection::open(&temp_db_path) else {
            continue;
        };
        let _ = conn.busy_timeout(std::time::Duration::from_millis(5000));

        let Ok(mut stmt) = conn.prepare(
            "SELECT SenderId, CliMsgId, GlbMsgId, MsgStatus, MsgType, TimeStamp, MsgContent, BinNet 
             FROM ChatContent ORDER BY TimeStamp ASC",
        ) else {
            continue;
        };

        let Ok(rows) = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<Vec<u8>>>(7)?,
            ))
        }) else {
            continue;
        };

        for r in rows.flatten() {
            let (sender_id_num, cli_msg_id, glb_msg_id, _status, msg_type_num, ts, content_opt, bin_net_opt) = r;
            let mapped_sender = fid_to_uid.get(&sender_id_num);
            let is_outgoing = mapped_sender.is_some_and(|u| !my_uid.is_empty() && u == &my_uid)
                || (!is_group_db && file_fid.is_some_and(|f| sender_id_num > 0 && sender_id_num != f));
            let sender_id = if is_outgoing {
                my_uid.clone()
            } else if let Some(u) = mapped_sender {
                u.clone()
            } else if !is_group_db {
                thread_id.clone()
            } else {
                sender_id_num.to_string()
            };
            let sender_name = if is_outgoing { my_name.clone() } else { String::new() };

            let msg_id = if glb_msg_id > 0 {
                glb_msg_id.to_string()
            } else {
                cli_msg_id.to_string()
            };

            let bn_meta = bin_net_opt
                .as_deref()
                .and_then(|bn| parse_sync_v1_bin_net(bn).or_else(|| parse_proto_metadata(bn)))
                .and_then(|(atts, _)| select_primary_proto_attach(&atts));
            let mut text = content_opt.unwrap_or_default().trim().to_string();
            let mut msg_type = match msg_type_num {
                20 => "chat.system",
                26 => "group.poll",
                36 => "chat.undo",
                _ => crate::message_model::MessageKind::archive_wire_name(msg_type_num)
                    .unwrap_or("webchat"),
            }
            .to_string();
            let mut raw_meta = serde_json::Map::new();
            let bn_params_obj = bn_meta
                .as_ref()
                .and_then(|att| parse_json_obj(att.params.as_deref()));
            let bn_href = bn_meta.as_ref().and_then(|att| att.href.clone());
            let bn_thumb = bn_meta.as_ref().and_then(|att| att.thumb.clone());
            if let Some(att) = bn_meta {
                if let Some(href) = att
                    .href
                    .as_deref()
                    .map(str::trim)
                    .filter(|h| is_http_media_url(h))
                {
                    raw_meta.insert("link_url".into(), serde_json::json!(href));
                }
                if let Some(title) = att
                    .title
                    .as_deref()
                    .filter(|t| !t.is_empty() && *t != "sendBubbleMessage")
                {
                    raw_meta.insert("link_title".into(), serde_json::json!(title));
                }
                if let Some(thumb) = att
                    .thumb
                    .as_deref()
                    .map(str::trim)
                    .filter(|t| is_http_media_url(t))
                {
                    raw_meta.insert("link_thumb".into(), serde_json::json!(thumb));
                }
                if let Some(desc) = att.description.as_deref().filter(|d| !d.is_empty()) {
                    raw_meta.insert("link_desc".into(), serde_json::json!(desc));
                }
                if let Some(ref p_obj) = bn_params_obj {
                    let p_val = serde_json::Value::Object(p_obj.clone());
                    if !raw_meta.contains_key("link_url") {
                        if let Some(u) = pick_proto_http_url(
                            p_obj,
                            &[
                                "hd", "hdUrl", "href", "normalUrl", "oriUrl", "rawUrl", "fileUrl",
                                "fUrl", "url", "thumbUrl", "thumb",
                            ],
                        ) {
                            raw_meta.insert("link_url".into(), serde_json::json!(u));
                        }
                    }
                    if !raw_meta.contains_key("link_thumb") {
                        if let Some(th) = pick_proto_http_url(p_obj, &["thumb", "thumbUrl", "hd", "hdUrl"]) {
                            raw_meta.insert("link_thumb".into(), serde_json::json!(th));
                        }
                    }
                    if !raw_meta.contains_key("link_title") {
                        if let Some(fname) = p_obj
                            .get("fileName")
                            .or_else(|| p_obj.get("mediaTitle"))
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            raw_meta.insert("link_title".into(), serde_json::json!(fname));
                        }
                    }
                    if let Some(sz) = crate::chat::extract_file_size_from_value(&p_val) {
                        raw_meta.insert("file_size".into(), serde_json::json!(sz));
                    }
                }
            }

            if crate::chat::is_device_local_image_uri(&text)
                || bn_href
                    .as_deref()
                    .is_some_and(crate::chat::is_device_local_image_uri)
                || bn_thumb
                    .as_deref()
                    .is_some_and(crate::chat::is_device_local_image_uri)
            {
                msg_type = "chat.photo".to_string();
                raw_meta.insert("link_src".into(), serde_json::json!("Hình ảnh Zalo"));
                if text.trim().is_empty() || crate::chat::is_device_local_media_uri(&text) {
                    text = "[Hình ảnh]".to_string();
                }
            }

            if text.is_empty() {
                if let Some(bn) = &bin_net_opt {
                    let s_latin = String::from_utf8_lossy(bn);
                    if let Some(pos) = s_latin.find("maps.app.goo.gl") {
                        msg_type = "chat.link".to_string();
                        let sub = &s_latin[pos..];
                        let end_url = sub.find(['"', '}', '\\', ' ']).unwrap_or(sub.len());
                        let url = format!("https://{}", &sub[..end_url]);
                        text = format!("Tôi đang trên đường tới. Bạn có thể xem tiến độ đi đường và thời gian đến của tôi trên Maps: {url}");
                    } else if msg_type_num == 10 {
                        msg_type = "chat.sticker".to_string();
                        text = "[Nhãn dán]".to_string();
                    } else if msg_type_num == 3 {
                        msg_type = "chat.photo".to_string();
                        text = "[Hình ảnh]".to_string();
                    } else if msg_type_num == 12 {
                        msg_type = "chat.link".to_string();
                        text = "[Liên kết]".to_string();
                    }
                }
            }

            if text.is_empty() {
                if msg_type_num == 10 {
                    text = "[Nhãn dán]".to_string();
                } else if msg_type_num == 3 {
                    text = "[Hình ảnh]".to_string();
                } else if msg_type_num == 12 {
                    text = "[Liên kết]".to_string();
                }
            }

            if (msg_type == "chat.photo" || crate::chat::is_photo_prefix_text(&text))
                && !crate::chat::is_file_prefix_text(&text)
                && msg_type != "share.file"
            {
                msg_type = "chat.photo".to_string();
                apply_proto_photo_meta(
                    &mut raw_meta,
                    bn_href.as_deref(),
                    bn_thumb.as_deref(),
                    bn_params_obj.as_ref(),
                );
            }

            if msg_type == "share.file" || crate::chat::is_file_prefix_text(&text) {
                msg_type = "share.file".to_string();
                raw_meta.insert("link_src".into(), serde_json::json!("Tập tin Zalo"));
                let resolved = crate::chat::resolve_attachment_file_name(
                    raw_meta.get("link_title").and_then(|v| v.as_str()),
                    &text,
                    raw_meta
                        .get("link_url")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default(),
                );
                if resolved != "tap_tin_zalo" {
                    raw_meta.insert("link_title".into(), serde_json::json!(resolved.clone()));
                    text = format!("[Tập tin] {resolved}");
                } else if text.is_empty() || crate::chat::is_file_prefix_text(&text) {
                    text = "[Tập tin]".to_string();
                }
            }

            let raw_json = if raw_meta.is_empty() {
                String::new()
            } else {
                serde_json::Value::Object(raw_meta).to_string()
            };

            let sm = StoredMessage {
                msg_id,
                thread_id: thread_id.clone(),
                sender_id,
                sender_name,
                text,
                msg_type,
                ts,
                is_outgoing,
                raw_json,
            };

            pending_batch.push(sm);
            if pending_batch.len() >= SYNC_V1_TX_BATCH_SIZE {
                total_imported += upsert_messages_in_tx(&mut store, &pending_batch)?;
                pending_batch.clear();
            }
        }
    }
    if !pending_batch.is_empty() {
        total_imported += upsert_messages_in_tx(&mut store, &pending_batch)?;
        pending_batch.clear();
    }

    drop(temp_dir_guard);

    let _ = store.hydrate_threads(&mut cached_threads, 50);
    crate::chat::save_threads_cache_for(&uin, &cached_threads);

    // Notify Zalo server and phone that snapshot is downloaded, dismissing mobile spinner
    let _ = crate::chat::clean_sync(s, &pub_key_b64).await;
    clear_sync_keys();

    Ok(total_imported)
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct SyncV2Keys {
    pub ik_pub: String,
    pub ik_priv: String,
    pub ek_pub: String,
    pub ek_priv: String,
}

#[derive(Debug, Clone)]
struct SyncV2KeysRaw {
    ik_pub: Vec<u8>,
    ik_priv: Vec<u8>,
    ek_pub: Vec<u8>,
    ek_priv: Vec<u8>,
}

/// Khóa Sync V2 ed25519 của phiên hiện tại (raw bytes, giữ trong bộ nhớ).
static CURRENT_V2_KEYS: std::sync::Mutex<Option<SyncV2KeysRaw>> = std::sync::Mutex::new(None);

pub fn generate_sync_v2_keys_for(uin: &str) -> Result<SyncV2Keys> {
    // wasmtime host (không cần Node.js). scripts/sync_v2_helper.js chỉ còn
    // là tài liệu tham khảo cho luồng JS gốc (deprecated path).
    // QUAN TRỌNG (đúng Zalo PC `genSyncKeyPair`): ik là IDENTITY key cố định
    // của tài khoản (lưu `accounts/<uin>/sync_identity.json`, gen 1 lần duy nhất),
    // chỉ ek là ephemeral (gen mới mỗi lần sync). Gen ik mới mỗi lần khiến điện
    // thoại thấy key lạ → văng app khi bấm vào thông báo đồng bộ.
    let host = crate::zproto_host::ZprotoHost::load()?;
    let (ik_pub, ik_priv) = load_or_create_identity_key(&host, uin)?;
    let (ek_pub, ek_priv) = host.generate_keypair()?;
    use base64::Engine;
    let keys = SyncV2Keys {
        ik_pub: base64::engine::general_purpose::STANDARD.encode(&ik_pub),
        ik_priv: hex_encode(&ik_priv),
        ek_pub: base64::engine::general_purpose::STANDARD.encode(&ek_pub),
        ek_priv: hex_encode(&ek_priv),
    };
    if let Ok(mut g) = CURRENT_V2_KEYS.lock() {
        *g = Some(SyncV2KeysRaw { ik_pub, ik_priv, ek_pub: ek_pub.clone(), ek_priv });
    }
    Ok(keys)
}

pub fn generate_sync_v2_keys() -> Result<SyncV2Keys> {
    let uin = crate::account_manager::active_uin();
    generate_sync_v2_keys_for(&uin)
}

fn hex_encode(bytes: &[u8]) -> String {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(H[(b >> 4) as usize] as char);
        s.push(H[(b & 15) as usize] as char);
    }
    s
}

/// Đọc identity key từ `accounts/<uin>/sync_identity.json`, gen mới + lưu nếu chưa có.
fn load_or_create_identity_key(
    host: &crate::zproto_host::ZprotoHost,
    uin: &str,
) -> Result<(Vec<u8>, Vec<u8>)> {
    use base64::Engine;
    let path = crate::account_manager::sync_identity_path_for(uin);
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(raw) = std::fs::read_to_string(&path) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
            let dec = |k: &str| {
                v.get(k)
                    .and_then(|x| x.as_str())
                    .and_then(|s| base64::engine::general_purpose::STANDARD.decode(s).ok())
            };
            if let (Some(pubk), Some(privk)) = (dec("public_key"), dec("private_key")) {
                if pubk.len() == 33 && privk.len() == 32 {
                    crate::logger::log_sync("ik: dùng identity key đã lưu");
                    return Ok((pubk, privk));
                }
            }
        }
    }
    let (pubk, privk) = host.generate_keypair()?;
    let doc = serde_json::json!({
        "public_key": base64::engine::general_purpose::STANDARD.encode(&pubk),
        "private_key": base64::engine::general_purpose::STANDARD.encode(&privk),
    });
    let text = serde_json::to_string_pretty(&doc).unwrap_or_default();
    let _ = crate::data_dir::write_private_atomic(&path, text.as_bytes());
    crate::logger::log_sync("ik: đã gen identity key mới + lưu");
    Ok((pubk, privk))
}
/// Kết quả giải mã metadata Sync V2: session id để đối chiếu với event batch.
#[derive(Debug, Default)]
pub struct SyncV2Meta {
    pub session_id: String,
    pub sender_identity: String,
}

pub async fn import_sync_v2_meta(s: &Session, url: &str) -> Result<SyncV2Meta> {
    let bytes =
        download_zalo_sync_bytes(s, url, "v2 meta", MAX_SYNC_V2_META_DOWNLOAD_BYTES).await?;
    // wasmtime host (không cần Node.js). Keys phải tồn tại trong bộ nhớ tiến
    // trình (generate_sync_v2_keys đã chạy trước khi request sync).
    let keys = current_v2_keys_raw()?;
    let host = crate::zproto_host::ZprotoHost::load()?;
    let mut session_record: Option<Vec<u8>> = None;
    let mut last: Option<crate::zproto_host::DecryptedMeta> = None;
    for chunk in crate::zproto_host::split_frames(&bytes)? {
        let m = host.decrypt_metadata(&chunk, &keys.ik_pub, &keys.ik_priv, &keys.ek_priv, session_record.as_deref())?;
        session_record = Some(m.session_record.clone());
        last = Some(m);
    }
    let m = last.ok_or_else(|| anyhow::anyhow!("metadata rỗng"))?;
    store_v2_session(&m.session_record);
    Ok(SyncV2Meta {
        session_id: m.session_id,
        sender_identity: m.sender_identity,
    })
}


pub fn current_v2_keys() -> Result<SyncV2Keys> {
    use base64::Engine;
    let raw = current_v2_keys_raw()?;
    Ok(SyncV2Keys {
        ik_pub: base64::engine::general_purpose::STANDARD.encode(&raw.ik_pub),
        ik_priv: hex_encode(&raw.ik_priv),
        ek_pub: base64::engine::general_purpose::STANDARD.encode(&raw.ek_pub),
        ek_priv: hex_encode(&raw.ek_priv),
    })
}

fn current_v2_keys_raw() -> Result<SyncV2KeysRaw> {
    CURRENT_V2_KEYS
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .ok_or_else(|| anyhow::anyhow!("chưa có khóa Sync V2 — gọi generate_sync_v2_keys trước"))
}

/// Session record của metadata gần nhất (raw bytes, giữ trong bộ nhớ).
static CURRENT_V2_SESSION: std::sync::Mutex<Option<Vec<u8>>> = std::sync::Mutex::new(None);

fn store_v2_session(session_record: &[u8]) {
    if let Ok(mut g) = CURRENT_V2_SESSION.lock() {
        *g = Some(session_record.to_vec());
    }
}

fn current_v2_session() -> Result<Vec<u8>> {
    CURRENT_V2_SESSION
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .ok_or_else(|| anyhow::anyhow!("chưa giải mã metadata — gọi import_sync_v2_meta trước"))
}
/// Đăng ký session Sync V2 đã giải mã xong metadata, key theo sync_id của event.
/// Batch message chỉ được giải mã khi sync_id của nó đã có metadata — tránh
/// dùng nhầm session của phiên cũ (#116).
static SYNC_V2_SESSIONS: std::sync::Mutex<Vec<(String, String)>> =
    std::sync::Mutex::new(Vec::new());

static ACTIVE_V2_SYNC_ID: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
static SYNC_V2_IMPORTED_COUNT: AtomicUsize = AtomicUsize::new(0);
static SYNC_V2_LAST_SEEN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static SYNC_V2_INFLIGHT: AtomicUsize = AtomicUsize::new(0);
static PENDING_V2_BATCHES: std::sync::Mutex<Vec<(String, String, bool)>> =
    std::sync::Mutex::new(Vec::new());
static SYNC_V2_PENDING_LAST_AT_SECS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

pub struct SyncV2InflightGuard;

impl SyncV2InflightGuard {
    pub fn enter() -> Self {
        SYNC_V2_INFLIGHT.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for SyncV2InflightGuard {
    fn drop(&mut self) {
        let mut current = SYNC_V2_INFLIGHT.load(Ordering::SeqCst);
        loop {
            let next = current.saturating_sub(1);
            match SYNC_V2_INFLIGHT.compare_exchange_weak(
                current,
                next,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => break,
                Err(observed) => current = observed,
            }
        }
    }
}

pub fn mark_sync_v2_last_seen() {
    SYNC_V2_LAST_SEEN.store(true, Ordering::SeqCst);
}

pub fn is_sync_v2_last_seen() -> bool {
    SYNC_V2_LAST_SEEN.load(Ordering::SeqCst)
}

pub fn sync_v2_inflight_count() -> usize {
    SYNC_V2_INFLIGHT.load(Ordering::SeqCst)
}

pub fn reset_sync_v2_imported_count() {
    SYNC_V2_IMPORTED_COUNT.store(0, Ordering::Relaxed);
    SYNC_V2_LAST_SEEN.store(false, Ordering::SeqCst);
    SYNC_V2_INFLIGHT.store(0, Ordering::SeqCst);
    clear_pending_sync_v2_batches(None);
}

/// Queue an out-of-order Sync V2 message batch (`batchType=1`) waiting for `batchType=2` metadata.
pub fn enqueue_pending_sync_v2_batch(sync_id: &str, url: &str, is_last: bool) -> usize {
    let mut count = 0usize;
    if let Ok(mut q) = PENDING_V2_BATCHES.lock() {
        if q.len() >= 512 {
            let drop_n = q.len() - 511;
            q.drain(..drop_n);
        }
        if let Some(existing) = q.iter_mut().find(|(sid, u, _)| sid == sync_id && u == url) {
            if is_last {
                existing.2 = true;
            }
        } else {
            q.push((sync_id.to_string(), url.to_string(), is_last));
        }
        count = q.iter().filter(|(sid, _, _)| sid == sync_id).count();
    }
    if is_last {
        let now = u64::try_from(crate::login::unix_now()).unwrap_or(0);
        let _ = SYNC_V2_PENDING_LAST_AT_SECS.compare_exchange(
            0,
            now,
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
    }
    count
}

/// Drain all queued out-of-order message batches for `sync_id` in insertion order.
pub fn drain_pending_sync_v2_batches(sync_id: &str) -> Vec<(String, bool)> {
    let mut drained = Vec::new();
    let mut has_remaining_last = false;
    if let Ok(mut q) = PENDING_V2_BATCHES.lock() {
        let mut kept = Vec::with_capacity(q.len());
        for (sid, url, is_last) in q.drain(..) {
            if sid == sync_id {
                drained.push((url, is_last));
            } else {
                if is_last {
                    has_remaining_last = true;
                }
                kept.push((sid, url, is_last));
            }
        }
        *q = kept;
    }
    if !has_remaining_last {
        SYNC_V2_PENDING_LAST_AT_SECS.store(0, Ordering::SeqCst);
    }
    drained
}

/// Count how many out-of-order message batches are currently queued for `sync_id`.
pub fn pending_sync_v2_batch_count(sync_id: &str) -> usize {
    PENDING_V2_BATCHES
        .lock()
        .map(|q| q.iter().filter(|(sid, _, _)| sid == sync_id).count())
        .unwrap_or(0)
}

/// Elapsed seconds since a queued `is_last` Sync V2 batch arrived without metadata, if any.
pub fn pending_sync_v2_last_elapsed_secs() -> Option<u64> {
    let ts = SYNC_V2_PENDING_LAST_AT_SECS.load(Ordering::SeqCst);
    if ts == 0 {
        None
    } else {
        let now = u64::try_from(crate::login::unix_now()).unwrap_or(0);
        Some(now.saturating_sub(ts))
    }
}

/// Remove pending Sync V2 batches for `sync_id` (or all sessions when `None`).
pub fn clear_pending_sync_v2_batches(sync_id: Option<&str>) {
    let mut has_remaining_last = false;
    if let Ok(mut q) = PENDING_V2_BATCHES.lock() {
        match sync_id {
            Some(sid) => {
                q.retain(|(k, _, _)| k != sid);
                has_remaining_last = q.iter().any(|(_, _, is_last)| *is_last);
            }
            None => q.clear(),
        }
    }
    if !has_remaining_last {
        SYNC_V2_PENDING_LAST_AT_SECS.store(0, Ordering::SeqCst);
    }
}

pub fn add_sync_v2_imported_count(n: usize) -> usize {
    SYNC_V2_IMPORTED_COUNT.fetch_add(n, Ordering::Relaxed) + n
}

pub fn sync_v2_imported_count() -> usize {
    SYNC_V2_IMPORTED_COUNT.load(Ordering::Relaxed)
}

pub fn set_active_v2_sync_id(sync_id: Option<String>) {
    if let Ok(mut guard) = ACTIVE_V2_SYNC_ID.lock() {
        *guard = sync_id;
    }
}

pub fn active_v2_sync_id() -> Option<String> {
    ACTIVE_V2_SYNC_ID.lock().ok().and_then(|g| g.clone())
}

static SYNC_V2_BATCH_LOCK: std::sync::LazyLock<tokio::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

static PROCESSED_SYNC_V2_URLS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashSet::new()));

static PROCESSED_BACKUP_URLS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashSet::new()));

static NOISED_TO_THREAD_ID: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, (String, bool)>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// Xóa toàn bộ state/key đồng bộ điện thoại trong bộ nhớ khi chuyển/đăng xuất tài khoản.
pub fn reset_for_account_switch() {
    set_latest_mobile_temp_key("");
    set_last_mobile_sync_status(None);
    set_last_phone_sync_error(None);
    clear_sync_keys();
    if let Ok(mut g) = CURRENT_V2_KEYS.lock() {
        *g = None;
    }
    if let Ok(mut g) = CURRENT_V2_SESSION.lock() {
        *g = None;
    }
    if let Ok(mut m) = SYNC_V2_SESSIONS.lock() {
        m.clear();
    }
    clear_pending_sync_v2_batches(None);
    set_active_v2_sync_id(None);
    reset_sync_v2_imported_count();
    if let Ok(mut m) = NOISED_TO_THREAD_ID.lock() {
        m.clear();
    }
    if let Ok(mut s) = PROCESSED_SYNC_V2_URLS.lock() {
        s.clear();
    }
    if let Ok(mut s) = PROCESSED_BACKUP_URLS.lock() {
        s.clear();
    }
    clear_handled_auto_sync_temp_keys();
}

/// Kiểm tra + đánh dấu URL gói backup V1 đã tải/giải mã chưa (chống trùng giữa WS và `lp_control`).
pub fn mark_backup_url_seen(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return false;
    }
    if let Ok(mut set) = PROCESSED_BACKUP_URLS.lock() {
        if set.len() > 256 {
            set.clear();
        }
        return set.insert(trimmed.to_string());
    }
    true
}

pub fn sync_v2_batch_lock() -> &'static tokio::sync::Mutex<()> {
    &SYNC_V2_BATCH_LOCK
}

/// Ghi nhận ánh xạ `noised_id` <-> `real_thread_id` trả về từ `/api/znoise`.
pub fn record_sync_v2_partition_map(entries: &[(String, String, bool)]) {
    if let Ok(mut map) = NOISED_TO_THREAD_ID.lock() {
        for (noised_id, real_id, is_group) in entries {
            let nid = noised_id.trim();
            let rid = real_id.trim();
            if nid.is_empty() || rid.is_empty() {
                continue;
            }
            let prefix = if *is_group { "group/" } else { "oneone/" };
            map.insert(nid.to_string(), (rid.to_string(), *is_group));
            map.insert(format!("{prefix}{nid}"), (rid.to_string(), *is_group));
        }
    }
}

/// Ánh xạ `part.id` (`oneone/<noised_id>`, `group/<noised_id>`, hoặc `<noised_id>`)
/// về `(real_thread_id, is_group_hint)`.
pub fn map_sync_v2_partition_id(raw_part_id: &str) -> (String, Option<bool>) {
    let trimmed = raw_part_id.trim();
    let is_group_hint = if trimmed.starts_with("group/") {
        Some(true)
    } else if trimmed.starts_with("oneone/") {
        Some(false)
    } else {
        None
    };
    let bare = trimmed
        .strip_prefix("group/")
        .or_else(|| trimmed.strip_prefix("oneone/"))
        .unwrap_or(trimmed);
    if let Ok(map) = NOISED_TO_THREAD_ID.lock() {
        if let Some((real_id, is_grp)) = map.get(trimmed).or_else(|| map.get(bare)) {
            return (real_id.clone(), Some(*is_grp));
        }
    }
    (bare.to_string(), is_group_hint)
}

/// Kiểm tra + đánh dấu `(sync_id, batch_type, url)` đã xử lý chưa (tránh xử lý
/// trùng giữa WebSocket và `lp_ctl`, vốn sẽ làm hỏng ratchet giải mã).
pub fn mark_sync_v2_batch_seen(sync_id: &str, batch_type: u8, url: &str) -> bool {
    let key = format!("{sync_id}:{batch_type}:{url}");
    if let Ok(mut set) = PROCESSED_SYNC_V2_URLS.lock() {
        if set.len() > 2048 {
            set.clear();
        }
        return set.insert(key);
    }
    true
}

/// Record a stale `sync_id` as already disposed so `cmd 591` (`OutDated`) is sent at most once
/// per outdated session instead of once per replayed batch.
pub fn mark_stale_sync_v2_disposed(sync_id: &str) -> bool {
    // Reuses PROCESSED_SYNC_V2_URLS under a distinct prefix to keep lock count bounded.
    let key = format!("disposed:{sync_id}");
    if let Ok(mut set) = PROCESSED_SYNC_V2_URLS.lock() {
        if set.len() > 2048 {
            set.clear();
        }
        return set.insert(key);
    }
    true
}

pub fn record_sync_v2_session(sync_id: &str, session_id: &str) {
    if let Ok(mut m) = SYNC_V2_SESSIONS.lock() {
        m.retain(|(k, _)| k != sync_id);
        m.push((sync_id.to_string(), session_id.to_string()));
    }
    SYNC_V2_PENDING_LAST_AT_SECS.store(0, Ordering::SeqCst);
}

pub fn has_sync_v2_session(sync_id: &str) -> bool {
    SYNC_V2_SESSIONS
        .lock()
        .map(|m| m.iter().any(|(k, _)| k == sync_id))
        .unwrap_or(false)
}

pub fn remove_sync_v2_session(sync_id: &str) {
    if let Ok(mut m) = SYNC_V2_SESSIONS.lock() {
        m.retain(|(k, _)| k != sync_id);
    }
    clear_pending_sync_v2_batches(Some(sync_id));
}

#[derive(Debug, Default, Clone)]
pub struct ParsedProtoAttach {
    pub attach_type: Option<String>,
    pub ext_info: Option<String>,
    pub action: Option<String>,
    pub params: Option<String>,
    pub title: Option<String>,
    pub href: Option<String>,
    pub thumb: Option<String>,
    pub description: Option<String>,
    pub cat_id: Option<i32>,
    pub id: Option<i32>,
    pub child_number: Option<i32>,
    pub remains: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct ParsedProtoQuote {
    pub owner_id: String,
    pub from_d: String,
    pub cli_msg_id: u64,
    pub global_msg_id: String,
    pub msg: String,
}

#[derive(Debug, Default)]
pub struct ParsedProtoMsg {
    pub sender_id: String,
    pub client_id: u64,
    pub msg_status: i32,
    pub msg_type: i32,
    pub timestamp: u64,
    pub global_id: String,
    pub content: String,
    pub attaches: Vec<ParsedProtoAttach>,
    pub quote: Option<ParsedProtoQuote>,
}

#[derive(Debug, Default)]
pub struct ParsedProtoPartition {
    pub id: String,
    pub messages: Vec<ParsedProtoMsg>,
}

fn parse_vli(buf: &[u8], mut offset: usize) -> Option<(u64, usize)> {
    let mut result: u64 = 0;
    let mut shift = 0;
    while offset < buf.len() {
        let b = buf[offset];
        offset += 1;
        result |= ((b & 0x7F) as u64) << shift;
        if (b & 0x80) == 0 {
            return Some((result, offset));
        }
        shift += 7;
        if shift >= 64 { return None; }
    }
    None
}

fn parse_proto_attach(buf: &[u8]) -> Option<ParsedProtoAttach> {
    let mut att = ParsedProtoAttach::default();
    let mut offset = 0;
    while offset < buf.len() {
        let (tag, next) = parse_vli(buf, offset)?;
        offset = next;
        let field_num = tag >> 3;
        let wire_type = tag & 0x07;
        match wire_type {
            0 => {
                let (val, next) = parse_vli(buf, offset)?;
                offset = next;
                match field_num {
                    9 => att.cat_id = Some(val as i32),
                    10 => att.id = Some(val as i32),
                    11 => att.child_number = Some(val as i32),
                    _ => {}
                }
            }
            2 => {
                let (len, next) = parse_vli(buf, offset)?;
                offset = next;
                let len = len as usize;
                if offset + len > buf.len() { return None; }
                let s = String::from_utf8_lossy(&buf[offset..offset + len]).into_owned();
                offset += len;
                match field_num {
                    1 => att.attach_type = Some(s),
                    2 => att.ext_info = Some(s),
                    3 => att.action = Some(s),
                    4 => att.params = Some(s),
                    5 => att.title = Some(s),
                    6 => att.href = Some(s),
                    7 => att.thumb = Some(s),
                    8 => att.description = Some(s),
                    12 => att.remains = Some(s),
                    _ => {}
                }
            }
            1 => offset += 8,
            5 => offset += 4,
            _ => return None,
        }
    }
    Some(att)
}

fn parse_proto_quote(buf: &[u8]) -> Option<ParsedProtoQuote> {
    let mut q = ParsedProtoQuote::default();
    let mut offset = 0;
    while offset < buf.len() {
        let (tag, next) = parse_vli(buf, offset)?;
        offset = next;
        let field_num = tag >> 3;
        let wire_type = tag & 0x07;
        match wire_type {
            0 => {
                let (val, next) = parse_vli(buf, offset)?;
                offset = next;
                if field_num == 5 {
                    q.cli_msg_id = val;
                }
            }
            2 => {
                let (len, next) = parse_vli(buf, offset)?;
                offset = next;
                let len = len as usize;
                if offset + len > buf.len() {
                    return None;
                }
                let s = String::from_utf8_lossy(&buf[offset..offset + len]).into_owned();
                offset += len;
                match field_num {
                    2 => q.owner_id = s,
                    4 => q.from_d = s,
                    6 => q.global_msg_id = s,
                    7 => q.msg = s,
                    _ => {}
                }
            }
            1 => offset += 8,
            5 => offset += 4,
            _ => return None,
        }
    }
    Some(q)
}

fn parse_proto_metadata(buf: &[u8]) -> Option<(Vec<ParsedProtoAttach>, Option<ParsedProtoQuote>)> {
    let mut attaches = Vec::new();
    let mut quote = None;
    let mut offset = 0;
    while offset < buf.len() {
        let (tag, next) = parse_vli(buf, offset)?;
        offset = next;
        let field_num = tag >> 3;
        let wire_type = tag & 0x07;
        match wire_type {
            0 => {
                let (_, next) = parse_vli(buf, offset)?;
                offset = next;
            }
            2 => {
                let (len, next) = parse_vli(buf, offset)?;
                offset = next;
                let len = len as usize;
                if offset + len > buf.len() { return None; }
                if field_num == 1 {
                    if let Some(att) = parse_proto_attach(&buf[offset..offset + len]) {
                        attaches.push(att);
                    }
                } else if field_num == 4 {
                    if let Some(q) = parse_proto_quote(&buf[offset..offset + len]) {
                        quote = Some(q);
                    }
                }
                offset += len;
            }
            1 => offset += 8,
            5 => offset += 4,
            _ => return None,
        }
    }
    Some((attaches, quote))
}

fn iter_bin_net_tlv(buf: &[u8]) -> Option<Vec<(u32, &[u8])>> {
    let mut out = Vec::new();
    let mut offset = 0;
    while offset < buf.len() {
        if buf.len() - offset < 8 {
            return None;
        }
        let key = u32::from_be_bytes([buf[offset], buf[offset + 1], buf[offset + 2], buf[offset + 3]]);
        let len = u32::from_be_bytes([
            buf[offset + 4],
            buf[offset + 5],
            buf[offset + 6],
            buf[offset + 7],
        ]) as usize;
        offset += 8;
        if len > buf.len() - offset {
            return None;
        }
        out.push((key, &buf[offset..offset + len]));
        offset += len;
    }
    (offset == buf.len()).then_some(out)
}

fn bin_net_text(bytes: &[u8]) -> Option<String> {
    let s = String::from_utf8_lossy(bytes).trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn bin_net_i32(bytes: &[u8]) -> Option<i32> {
    if bytes.len() == 4 {
        Some(i32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    } else {
        std::str::from_utf8(bytes).ok()?.trim().parse::<i32>().ok()
    }
}

fn bin_net_u64(bytes: &[u8]) -> Option<u64> {
    if bytes.len() == 8 {
        Some(u64::from_be_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    } else if bytes.len() == 4 {
        Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as u64)
    } else {
        std::str::from_utf8(bytes).ok()?.trim().parse::<u64>().ok()
    }
}

fn parse_bin_net_attach(buf: &[u8]) -> Option<ParsedProtoAttach> {
    let entries = iter_bin_net_tlv(buf)?;
    let mut att = ParsedProtoAttach::default();
    let mut matched = false;
    for (key, val) in entries {
        match key {
            0x28 => {
                att.attach_type = bin_net_text(val);
                matched = true;
            }
            0x29 => {
                att.cat_id = bin_net_i32(val);
                matched = true;
            }
            0x2a => {
                att.id = bin_net_i32(val);
                matched = true;
            }
            0x2b => {
                att.ext_info = bin_net_text(val);
                matched = true;
            }
            0x2c => {
                att.child_number = bin_net_i32(val);
                matched = true;
            }
            0x2d => {
                att.action = bin_net_text(val);
                matched = true;
            }
            0x2e => {
                att.params = bin_net_text(val);
                matched = true;
            }
            0x2f => {
                att.title = bin_net_text(val);
                matched = true;
            }
            0x30 => {
                att.href = bin_net_text(val);
                matched = true;
            }
            0x31 => {
                att.thumb = bin_net_text(val);
                matched = true;
            }
            0x32 => {
                att.description = bin_net_text(val);
                matched = true;
            }
            0x42 => {
                att.remains = bin_net_text(val);
                matched = true;
            }
            _ => {}
        }
    }
    matched.then_some(att)
}

fn parse_bin_net_quote(buf: &[u8]) -> Option<ParsedProtoQuote> {
    let entries = iter_bin_net_tlv(buf)?;
    let mut q = ParsedProtoQuote::default();
    let mut matched = false;
    for (key, val) in entries {
        match key {
            0x57 => {
                if let Some(cid) = bin_net_u64(val) {
                    q.cli_msg_id = cid;
                    matched = true;
                }
            }
            0x58 => {
                if let Some(s) = bin_net_text(val) {
                    q.from_d = s;
                    matched = true;
                }
            }
            0x56 => {
                if let Some(s) = bin_net_text(val) {
                    q.msg = s;
                    matched = true;
                }
            }
            0x5a => {
                if let Some(s) = bin_net_text(val) {
                    q.owner_id = s;
                    matched = true;
                }
            }
            0x08 | 0x59 => {
                if let Some(s) = bin_net_text(val) {
                    q.global_msg_id = s;
                    matched = true;
                }
            }
            _ => {}
        }
    }
    matched.then_some(q)
}

/// Decode Sync V1 `ChatContent.BinNet` big-endian `[u32 key][u32 len][bytes]` TLV metadata.
pub fn parse_sync_v1_bin_net(buf: &[u8]) -> Option<(Vec<ParsedProtoAttach>, Option<ParsedProtoQuote>)> {
    if buf.is_empty() {
        return None;
    }
    let is_compressed = (buf.len() >= 4
        && buf[0] == 0x28
        && buf[1] == 0xb5
        && buf[2] == 0x2f
        && buf[3] == 0xfd)
        || (buf.len() >= 2 && buf[0] == 0x1f && buf[1] == 0x8b)
        || (buf.len() >= 2 && buf[0] == 0x78 && matches!(buf[1], 0x9c | 0x01 | 0xda));
    let owned = if is_compressed {
        try_decompress_sync_payload_with_limit(buf, 4 * 1024 * 1024).ok()?
    } else {
        Vec::new()
    };
    let data = if is_compressed { owned.as_slice() } else { buf };
    let entries = iter_bin_net_tlv(data)?;
    let mut attaches = Vec::new();
    let mut quote = None;
    for (key, val) in &entries {
        if *key == 0x06 {
            if let Some(att) = parse_bin_net_attach(val) {
                attaches.push(att);
            } else if let Some(inner) = iter_bin_net_tlv(val) {
                for (_, item) in inner {
                    if let Some(att) = parse_bin_net_attach(item) {
                        attaches.push(att);
                    }
                }
            }
        } else if *key == 0x0b && quote.is_none() {
            quote = parse_bin_net_quote(val);
        }
    }
    if attaches.is_empty() && entries.iter().any(|(k, _)| matches!(*k, 0x28..=0x32)) {
        if let Some(att) = parse_bin_net_attach(data) {
            attaches.push(att);
        }
    }
    (!attaches.is_empty() || quote.is_some()).then_some((attaches, quote))
}

fn parse_message(buf: &[u8]) -> Option<ParsedProtoMsg> {
    let mut msg = ParsedProtoMsg::default();
    let mut offset = 0;
    while offset < buf.len() {
        let (tag, next) = parse_vli(buf, offset)?;
        offset = next;
        let field_num = tag >> 3;
        let wire_type = tag & 0x07;
        match wire_type {
            0 => {
                let (val, next) = parse_vli(buf, offset)?;
                offset = next;
                match field_num {
                    2 => msg.client_id = val,
                    3 => msg.msg_status = val as i32,
                    4 => msg.msg_type = val as i32,
                    5 => msg.timestamp = val,
                    _ => {}
                }
            }
            2 => {
                let (len, next) = parse_vli(buf, offset)?;
                offset = next;
                let len = len as usize;
                if offset + len > buf.len() { return None; }
                let bytes = &buf[offset..offset + len];
                offset += len;
                match field_num {
                    1 => msg.sender_id = String::from_utf8_lossy(bytes).into_owned(),
                    6 => msg.global_id = String::from_utf8_lossy(bytes).into_owned(),
                    7 => msg.content = String::from_utf8_lossy(bytes).into_owned(),
                    8 => {
                        if let Some((atts, q)) = parse_proto_metadata(bytes) {
                            msg.attaches.extend(atts);
                            if q.is_some() {
                                msg.quote = q;
                            }
                        }
                    }
                    _ => {}
                }
            }
            1 => offset += 8,
            5 => offset += 4,
            _ => return None,
        }
    }
    Some(msg)
}

fn parse_partition(buf: &[u8]) -> Option<ParsedProtoPartition> {
    let mut part = ParsedProtoPartition::default();
    let mut offset = 0;
    while offset < buf.len() {
        let (tag, next) = parse_vli(buf, offset)?;
        offset = next;
        let field_num = tag >> 3;
        let wire_type = tag & 0x07;
        match (field_num, wire_type) {
            (1, 2) => {
                let (len, next) = parse_vli(buf, offset)?;
                offset = next;
                let len = len as usize;
                if offset + len > buf.len() { return None; }
                part.id = String::from_utf8_lossy(&buf[offset..offset + len]).into_owned();
                offset += len;
            }
            (2, 2) => {
                let (len, next) = parse_vli(buf, offset)?;
                offset = next;
                let len = len as usize;
                if offset + len > buf.len() { return None; }
                if let Some(m) = parse_message(&buf[offset..offset + len]) {
                    part.messages.push(m);
                }
                offset += len;
            }
            (_, 0) => {
                let (_, next) = parse_vli(buf, offset)?;
                offset = next;
            }
            (_, 2) => {
                let (len, next) = parse_vli(buf, offset)?;
                offset = next + len as usize;
            }
            _ => return None,
        }
    }
    Some(part)
}

/// Maximum decompressed size allowed for a single Sync V2 payload (64 MiB).
pub const MAX_SYNC_PAYLOAD_DECOMPRESSED_BYTES: usize = 64 * 1024 * 1024;

fn read_bounded_stream<R: std::io::Read>(
    mut reader: R,
    max_bytes: usize,
) -> Result<Vec<u8>, Option<usize>> {
    use std::io::Read;

    let cap = (max_bytes as u64).saturating_add(1);
    let mut out = Vec::new();
    match reader.by_ref().take(cap).read_to_end(&mut out) {
        Ok(_) => {
            if out.len() > max_bytes {
                Err(Some(max_bytes))
            } else {
                Ok(out)
            }
        }
        Err(_) => Err(None),
    }
}

/// Giải nén payload Sync V2 tự nhận dạng: zstd (`28 b5 2f fd`) / gzip (`1f 8b`) /
/// zlib (`78 xx`) / raw với giới hạn dung lượng đầu ra `max_bytes` để chặn decompression bomb.
/// Trả về `Err` khi payload nén vượt quá `max_bytes`.
pub fn try_decompress_sync_payload_with_limit(
    buf: &[u8],
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    if buf.len() >= 4 && buf[0] == 0x28 && buf[1] == 0xb5 && buf[2] == 0x2f && buf[3] == 0xfd {
        if let Ok(decoder) = zstd::stream::read::Decoder::new(std::io::Cursor::new(buf)) {
            match read_bounded_stream(decoder, max_bytes) {
                Ok(d) => return Ok(d),
                Err(Some(limit)) => {
                    return Err(format!(
                        "payload sync zstd vượt quá giới hạn giải nén ({limit} bytes)"
                    ));
                }
                Err(None) => return Ok(buf.to_vec()),
            }
        }
        return Ok(buf.to_vec());
    }
    if buf.len() >= 2 && buf[0] == 0x1f && buf[1] == 0x8b {
        match read_bounded_stream(flate2::read::GzDecoder::new(buf), max_bytes) {
            Ok(out) => return Ok(out),
            Err(Some(limit)) => {
                return Err(format!(
                    "payload sync gzip vượt quá giới hạn giải nén ({limit} bytes)"
                ));
            }
            Err(None) => return Ok(buf.to_vec()),
        }
    }
    if buf.len() >= 2 && buf[0] == 0x78 {
        match read_bounded_stream(flate2::read::ZlibDecoder::new(buf), max_bytes) {
            Ok(out) => return Ok(out),
            Err(Some(limit)) => {
                return Err(format!(
                    "payload sync zlib vượt quá giới hạn giải nén ({limit} bytes)"
                ));
            }
            Err(None) => {}
        }
    }
    Ok(buf.to_vec())
}

/// Giải nén payload Sync V2 tự nhận dạng: zstd (28 b5 2f fd) / gzip (1f 8b) /
/// zlib (78 xx) / raw, giới hạn đầu ra ở [`MAX_SYNC_PAYLOAD_DECOMPRESSED_BYTES`].
/// Trả về rỗng nếu payload nén vượt giới hạn, hoặc trả nguyên bytes khi không nhận ra định dạng nén.
pub fn decompress_sync_payload(buf: &[u8]) -> Vec<u8> {
    match try_decompress_sync_payload_with_limit(buf, MAX_SYNC_PAYLOAD_DECOMPRESSED_BYTES) {
        Ok(bytes) => bytes,
        Err(msg) => {
            crate::logger::log_error("history_sync::decompress_sync_payload", &msg);
            Vec::new()
        }
    }
}

pub fn parse_sync_chunk(buf: &[u8]) -> Option<Vec<ParsedProtoPartition>> {
    let mut parts = Vec::new();
    let mut offset = 0;
    while offset < buf.len() {
        let (tag, next) = parse_vli(buf, offset)?;
        offset = next;
        let field_num = tag >> 3;
        let wire_type = tag & 0x07;
        match (field_num, wire_type) {
            (2, 2) => {
                let (len, next) = parse_vli(buf, offset)?;
                offset = next;
                let len = len as usize;
                if offset + len > buf.len() { return None; }
                if let Some(p) = parse_partition(&buf[offset..offset + len]) {
                    parts.push(p);
                }
                offset += len;
            }
            (_, 0) => {
                let (_, next) = parse_vli(buf, offset)?;
                offset = next;
            }
            (_, 2) => {
                let (len, next) = parse_vli(buf, offset)?;
                offset = next + len as usize;
            }
            _ => return None,
        }
    }
    Some(parts)
}

/// Parse bare Sync V2 call duration strings like `"0:18"`, `"0:2"`, `"1:14"`, or `"1:02:03"`.
pub(crate) fn parse_colon_duration_secs(raw: &str) -> Option<u64> {
    let s = raw.trim();
    if s.is_empty() || !s.contains(':') {
        return None;
    }
    let parts: Vec<&str> = s.split(':').collect();
    if parts.len() != 2 && parts.len() != 3 {
        return None;
    }
    if !parts
        .iter()
        .all(|p| !p.is_empty() && p.len() <= 3 && p.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    if parts.len() == 2 {
        let mins: u64 = parts[0].parse().ok()?;
        let secs: u64 = parts[1].parse().ok()?;
        if secs >= 60 {
            return None;
        }
        Some(mins * 60 + secs)
    } else {
        let hrs: u64 = parts[0].parse().ok()?;
        let mins: u64 = parts[1].parse().ok()?;
        let secs: u64 = parts[2].parse().ok()?;
        if mins >= 60 || secs >= 60 {
            return None;
        }
        Some(hrs * 3600 + mins * 60 + secs)
    }
}

pub(crate) fn is_raw_call_duration_text(raw: &str) -> bool {
    parse_colon_duration_secs(raw).is_some()
}

fn parse_json_obj(raw: Option<&str>) -> Option<serde_json::Map<String, serde_json::Value>> {
    let s = raw?.trim();
    if s.is_empty() {
        return None;
    }
    match serde_json::from_str::<serde_json::Value>(s).ok()? {
        serde_json::Value::Object(map) => Some(map),
        _ => None,
    }
}

fn format_highlight_msg(obj: &serde_json::Map<String, serde_json::Value>) -> Option<String> {
    let msg_obj = obj.get("msg")?.as_object()?;
    let base = msg_obj
        .get("vi")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| msg_obj.get("en").and_then(|v| v.as_str()).filter(|s| !s.is_empty()))?;
    let mut out = base.to_string();
    if let Some(arr) = obj
        .get("highLightsV2")
        .or_else(|| obj.get("highLights"))
        .and_then(|v| v.as_array())
    {
        for (idx, item) in arr.iter().enumerate() {
            if let Some(dpn) = item
                .as_object()
                .and_then(|m| m.get("dpn"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            {
                out = out.replace(&format!("%{}$s", idx + 1), dpn);
            }
        }
    }
    Some(out)
}

/// Format canonical call bubble text (`📞 Cuộc gọi thoại ...` / `📹 Cuộc gọi video ...`)
/// from Sync V2 `Attach` metadata (`action`, `params`, `description`, and `m.content` like `"0:18"` or `""`).
pub(crate) fn format_sync_v2_call_text(
    content: &str,
    action: Option<&str>,
    params_raw: Option<&str>,
    description: Option<&str>,
    is_outgoing: bool,
) -> (String, bool, Option<u64>) {
    let params = parse_json_obj(params_raw);
    let param_u64 = |keys: &[&str]| -> Option<u64> {
        let p = params.as_ref()?;
        for k in keys {
            if let Some(v) = p.get(*k) {
                if let Some(n) = v.as_u64() {
                    return Some(n);
                }
                if let Some(i) = v.as_i64() {
                    if i >= 0 {
                        return Some(i as u64);
                    }
                }
                if let Some(s) = v.as_str().and_then(|s| s.trim().parse::<u64>().ok()) {
                    return Some(s);
                }
            }
        }
        None
    };

    let is_video = param_u64(&["calltype", "callType"]) == Some(1)
        || description.is_some_and(|d| d.to_lowercase().contains("video"))
        || content.to_lowercase().contains("video");

    let is_caller = params
        .as_ref()
        .and_then(|p| p.get("isCaller"))
        .and_then(|v| match v {
            serde_json::Value::Bool(b) => Some(*b),
            serde_json::Value::Number(n) => n.as_i64().map(|i| i != 0),
            serde_json::Value::String(s) => match s.trim() {
                "1" | "true" => Some(true),
                "0" | "false" => Some(false),
                _ => None,
            },
            _ => None,
        })
        .unwrap_or_else(|| match action {
            Some("recommened.calling") | Some("recommended.calling") => true,
            Some("recommened.receivecall") | Some("recommended.receivecall") => false,
            _ => is_outgoing,
        });

    let colon_secs = parse_colon_duration_secs(content);
    let dur_secs = param_u64(&["duration", "dur"]).or(colon_secs);
    let action_missed = action.is_some_and(|a| a.contains("misscall"));
    let reason_code = param_u64(&["reason"]);

    let is_missed = action_missed
        || matches!(dur_secs, Some(0))
        || (dur_secs.is_none() && content.trim().is_empty());

    let icon = if is_video { "📹" } else { "📞" };
    let kind_lbl = if is_video {
        "Cuộc gọi video"
    } else {
        "Cuộc gọi thoại"
    };
    let dir_lbl = if is_caller { "đi" } else { "đến" };

    let text = if is_missed {
        let reason_str = match reason_code {
            Some(1) => "Người nhận đang bận",
            Some(2) => {
                if is_caller {
                    "Người nhận không nghe máy"
                } else {
                    "Bạn bị nhỡ"
                }
            }
            Some(3) => {
                if is_caller {
                    "Người nhận từ chối"
                } else {
                    "Bạn đã từ chối"
                }
            }
            Some(4 | 5) => {
                if is_caller {
                    "Bạn đã hủy"
                } else {
                    "Bạn bị nhỡ"
                }
            }
            _ => {
                if is_caller {
                    "Bạn đã hủy"
                } else {
                    "Bạn bị nhỡ"
                }
            }
        };
        format!("{icon} {kind_lbl} {dir_lbl} (0s) — {reason_str}")
    } else if let Some(secs) = dur_secs {
        format!("{icon} {kind_lbl} {dir_lbl} ({secs}s)")
    } else {
        format!("{icon} {kind_lbl} {dir_lbl}")
    };

    (text, is_video, dur_secs)
}

fn proto_attach_has_media(att: &ParsedProtoAttach) -> bool {
    if att.href.as_deref().is_some_and(|s| !s.trim().is_empty())
        || att.thumb.as_deref().is_some_and(|s| !s.trim().is_empty())
        || att.id.is_some()
        || att.action.as_deref().is_some_and(|a| {
            let a = a.trim();
            a.contains("recommened.") || a.contains("recommended.")
        })
    {
        return true;
    }
    parse_json_obj(att.params.as_deref()).is_some_and(|p| {
        [
            "hd", "hdUrl", "href", "normalUrl", "oriUrl", "rawUrl", "fileUrl", "fUrl", "url",
            "thumbUrl", "thumb", "m4a", "voice",
        ]
        .iter()
        .any(|k| {
            p.get(*k)
                .and_then(|v| v.as_str())
                .is_some_and(|s| !s.trim().is_empty())
        })
    })
}

fn pick_proto_http_url<'a>(
    obj: &'a serde_json::Map<String, serde_json::Value>,
    keys: &[&str],
) -> Option<&'a str> {
    keys.iter()
        .filter_map(|k| obj.get(*k).and_then(|v| v.as_str()))
        .map(str::trim)
        .find(|s| !s.is_empty() && (s.starts_with("http://") || s.starts_with("https://")))
}

fn is_http_media_url(s: &str) -> bool {
    let t = s.trim();
    t.starts_with("http://") || t.starts_with("https://")
}

fn apply_proto_photo_meta(
    raw_meta: &mut serde_json::Map<String, serde_json::Value>,
    att_href: Option<&str>,
    att_thumb: Option<&str>,
    params_obj: Option<&serde_json::Map<String, serde_json::Value>>,
) {
    raw_meta.insert("link_src".into(), serde_json::json!("Hình ảnh Zalo"));
    if let Some(p_obj) = params_obj {
        if !raw_meta.contains_key("link_url") {
            if let Some(u) = pick_proto_http_url(
                p_obj,
                &[
                    "normalUrl",
                    "oriUrl",
                    "rawUrl",
                    "href",
                    "url",
                    "thumbUrl",
                    "thumb",
                ],
            ) {
                raw_meta.insert("link_url".into(), serde_json::json!(u));
            }
        }
        if !raw_meta.contains_key("link_thumb") {
            if let Some(th) = pick_proto_http_url(p_obj, &["thumb", "thumbUrl", "hd"]) {
                raw_meta.insert("link_thumb".into(), serde_json::json!(th));
            }
        }
        if let Some(hd) = pick_proto_http_url(p_obj, &["hd", "hdUrl"]) {
            if let Some(original) = att_href.filter(|u| {
                *u != hd
                    && att_thumb.is_some_and(|thumb| !thumb.is_empty() && thumb != *u)
                    && crate::chat::is_safe_external_image_url(u)
            }) {
                raw_meta.insert("photo_original_url".into(), serde_json::json!(original));
            }
            if !raw_meta.contains_key("link_thumb") {
                if let Some(prev_url) = raw_meta.get("link_url").cloned() {
                    raw_meta.insert("link_thumb".into(), prev_url);
                }
            }
            raw_meta.insert("link_url".into(), serde_json::json!(hd));
        }
    }
    if !raw_meta.contains_key("link_url") {
        if let Some(th) = raw_meta.get("link_thumb").cloned() {
            raw_meta.insert("link_url".into(), th);
        }
    }
    if !raw_meta.contains_key("link_thumb") {
        if let Some(u) = raw_meta.get("link_url").cloned() {
            raw_meta.insert("link_thumb".into(), u);
        }
    }
}

fn select_primary_proto_attach(attaches: &[ParsedProtoAttach]) -> Option<ParsedProtoAttach> {
    attaches
        .iter()
        .find(|att| proto_attach_has_media(att))
        .cloned()
        .or_else(|| attaches.first().cloned())
}

fn is_sync_v2_call_attach(att: &ParsedProtoAttach, content: &str) -> bool {
    if let Some(act) = att.action.as_deref().map(str::trim) {
        if matches!(
            act,
            "recommened.calltime"
                | "recommened.misscall"
                | "recommened.calling"
                | "recommened.receivecall"
                | "recommended.calltime"
                | "recommended.misscall"
                | "recommended.calling"
                | "recommended.receivecall"
        ) {
            return true;
        }
    }
    if att.title.as_deref().map(str::trim) == Some("sendBubbleMessage") {
        return true;
    }
    if att
        .description
        .as_deref()
        .is_some_and(|d| d.trim().starts_with("Cuộc gọi"))
        && (content.trim().is_empty() || parse_colon_duration_secs(content).is_some())
    {
        return true;
    }
    false
}

/// Convert a decoded Sync V2 protobuf `ParsedProtoMsg` into a `StoredMessage` using Zalo's
/// verified archive `xi` message-type table (`0=Text`, `2=Doodle`, `3|4|31=Photo`, `6=Voice`,
/// `10=Sticker`, `12=Contact/Call/Link`, `15=OA`, `18=Location`, `19|25=Video`, `20=ChatInfo`,
/// `21=ECard`, `22=File`, `23=Gif`, `24|53=Webcontent`, `26=Poll`, `33=Delete`, `36=Undo`).
pub(crate) fn proto_attach_to_json(att: &ParsedProtoAttach) -> serde_json::Value {
    let mut obj = serde_json::Map::new();
    if let Some(ref t) = att.attach_type {
        if !t.is_empty() {
            obj.insert("type".into(), serde_json::json!(t));
        }
    }
    if let Some(ref a) = att.action {
        if !a.is_empty() {
            obj.insert("action".into(), serde_json::json!(a));
        }
    }
    if let Some(ref t) = att.title {
        if !t.is_empty() {
            obj.insert("title".into(), serde_json::json!(t));
        }
    }
    if let Some(ref d) = att.description {
        if !d.is_empty() {
            obj.insert("description".into(), serde_json::json!(d));
        }
    }
    if let Some(ref th) = att.thumb {
        if !th.is_empty() {
            obj.insert("thumb".into(), serde_json::json!(th));
        }
    }
    if let Some(ref hr) = att.href {
        if !hr.is_empty() {
            obj.insert("href".into(), serde_json::json!(hr));
        }
    }
    if let Some(ref p) = att.params {
        if !p.is_empty() {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(p) {
                obj.insert("params".into(), v);
            } else {
                obj.insert("params".into(), serde_json::json!(p));
            }
        }
    }
    if let Some(ref ext) = att.ext_info {
        if !ext.is_empty() {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(ext) {
                if v.get("zinstant_msg").is_some() {
                    if let Some(zm) = v.get("zinstant_msg") {
                        obj.insert("zinstant_msg".into(), zm.clone());
                    }
                } else {
                    obj.insert("extInfo".into(), v);
                }
            }
        }
    }
    if let Some(ref rem) = att.remains {
        if !rem.is_empty() {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(rem) {
                if v.get("zinstant_msg").is_some() && !obj.contains_key("zinstant_msg") {
                    if let Some(zm) = v.get("zinstant_msg") {
                        obj.insert("zinstant_msg".into(), zm.clone());
                    }
                }
                obj.insert("remains".into(), v);
            } else {
                obj.insert("remains".into(), serde_json::json!(rem));
            }
        }
    }
    serde_json::Value::Object(obj)
}

fn extract_sync_v2_oa_card(
    msg_type: i32,
    msg_type_str: &str,
    raw_content: &str,
    attaches: &[ParsedProtoAttach],
) -> Option<crate::chat::OaRichCard> {
    if matches!(
        msg_type,
        2 | 3 | 4 | 6 | 10 | 18 | 19 | 20 | 22 | 23 | 25 | 26 | 31 | 33 | 36
    ) {
        return None;
    }
    let trimmed = raw_content.trim();
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) {
            if let Some(card) = crate::chat::extract_oa_rich_card(msg_type_str, Some(&v)) {
                return Some(card);
            }
        }
    }
    if attaches.is_empty() {
        return None;
    }
    if msg_type == 15 || attaches.len() > 1 {
        let arr = serde_json::Value::Array(attaches.iter().map(proto_attach_to_json).collect());
        if let Some(card) = crate::chat::extract_oa_rich_card(msg_type_str, Some(&arr)) {
            return Some(card);
        }
    }
    let single = proto_attach_to_json(&attaches[0]);
    crate::chat::extract_oa_rich_card(msg_type_str, Some(&single))
}

pub fn decode_sync_v2_proto_message(
    m: ParsedProtoMsg,
    thread_id: &str,
    uin: &str,
    my_name: &str,
    peer_thread_name: &str,
) -> crate::store::StoredMessage {
    let (mapped_sender, _) = map_sync_v2_partition_id(&m.sender_id);
    let is_outgoing = (!uin.is_empty()) && (mapped_sender == uin || m.sender_id == uin);
    let sender_name = if is_outgoing {
        my_name.to_string()
    } else {
        peer_thread_name.to_string()
    };
    let real_sender_id = if is_outgoing {
        uin.to_string()
    } else if !mapped_sender.trim().is_empty() {
        mapped_sender
    } else {
        thread_id.to_string()
    };
    let msg_id = if !m.global_id.is_empty() && m.global_id != "0" {
        m.global_id
    } else {
        m.client_id.to_string()
    };

    let mut msg_type_str = match m.msg_type {
        0 | 1 => "chat.text",
        2 => "chat.doodle",
        3 | 4 | 31 => "chat.photo",
        6 => "chat.voice",
        10 => "chat.sticker",
        12 => "chat.recommended",
        15 => "chat.list.action",
        18 => "chat.location.new",
        19 => "chat.video.msg",
        20 => "chat.system",
        21 | 24 => "chat.webcontent",
        22 => "share.file",
        23 => "chat.gif",
        25 => "chat.video.live.msg",
        26 => "group.poll",
        33 => "chat.delete",
        36 => "chat.undo",
        53 => "chat.webcontent.v2",
        _ => "chat.text",
    };

    let mut text = m.content;
    let attaches = m.attaches;
    let raw_content_snapshot = text.clone();
    let mut raw_meta = serde_json::Map::new();
    let att_opt = select_primary_proto_attach(&attaches);
    let mut is_call_bubble = false;

    if let Some(ref att) = att_opt {
        if is_sync_v2_call_attach(att, &text) {
            is_call_bubble = true;
            let (call_txt, is_video, dur_opt) = format_sync_v2_call_text(
                &text,
                att.action.as_deref(),
                att.params.as_deref(),
                att.description.as_deref(),
                is_outgoing,
            );
            text = call_txt;
            msg_type_str = "chat.ecall";
            raw_meta.insert("call_bubble".into(), serde_json::json!(true));
            raw_meta.insert("is_video".into(), serde_json::json!(is_video));
            if let Some(dur) = dur_opt {
                raw_meta.insert("duration".into(), serde_json::json!(dur));
            }
        } else {
            let params_obj = parse_json_obj(att.params.as_deref());
            if let Some(href) = att
                .href
                .as_deref()
                .map(str::trim)
                .filter(|h| is_http_media_url(h))
            {
                raw_meta.insert("link_url".into(), serde_json::json!(href));
            }
            if let Some(title) = att
                .title
                .as_deref()
                .filter(|t| !t.is_empty() && *t != "sendBubbleMessage")
            {
                raw_meta.insert("link_title".into(), serde_json::json!(title));
            }
            if let Some(thumb) = att
                .thumb
                .as_deref()
                .map(str::trim)
                .filter(|t| is_http_media_url(t))
            {
                raw_meta.insert("link_thumb".into(), serde_json::json!(thumb));
            }
            if let Some(desc) = att.description.as_deref().filter(|d| !d.is_empty()) {
                raw_meta.insert("link_desc".into(), serde_json::json!(desc));
            }
            if let Some(sid) = att.id {
                raw_meta.insert("stickerId".into(), serde_json::json!(sid));
                if let Some(cid) = att.cat_id {
                    raw_meta.insert("cateId".into(), serde_json::json!(cid));
                }
                let st_type = att
                    .attach_type
                    .as_deref()
                    .and_then(|t| t.trim().parse::<u32>().ok())
                    .unwrap_or(7);
                raw_meta.insert("type".into(), serde_json::json!(st_type));
            }

            if att.action.as_deref() == Some("rtf") && text.trim().is_empty() {
                if let Some(t) = att.title.as_deref().filter(|s| !s.is_empty()) {
                    text = t.to_string();
                }
            }

            let att_is_device_image = crate::chat::is_device_local_image_uri(&text)
                || att
                    .href
                    .as_deref()
                    .is_some_and(crate::chat::is_device_local_image_uri)
                || att
                    .thumb
                    .as_deref()
                    .is_some_and(crate::chat::is_device_local_image_uri);

            match m.msg_type {
                mt if matches!(mt, 2 | 3 | 4 | 23 | 31)
                    || (mt != 22 && att_is_device_image)
                    || (matches!(mt, 0 | 1)
                        && crate::chat::is_photo_prefix_text(&text)
                        && !crate::chat::is_file_prefix_text(&text)) =>
                {
                    if !matches!(mt, 2 | 3 | 4 | 23 | 31) {
                        msg_type_str = "chat.photo";
                    }
                    apply_proto_photo_meta(
                        &mut raw_meta,
                        att.href.as_deref(),
                        att.thumb.as_deref(),
                        params_obj.as_ref(),
                    );
                    if text.trim().is_empty()
                        || crate::chat::is_device_local_media_uri(&text)
                        || (text.len() > 20 && !text.contains(' ') && !text.starts_with('['))
                    {
                        text = "[Hình ảnh]".into();
                    }
                }
                6 => {
                    raw_meta.insert("link_src".into(), serde_json::json!("Thoại Zalo"));
                    if !raw_meta.contains_key("link_url") {
                        if let Some(m4a) = params_obj
                            .as_ref()
                            .and_then(|p| p.get("m4a").or_else(|| p.get("voice")))
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                        {
                            raw_meta.insert("link_url".into(), serde_json::json!(m4a));
                        }
                    }
                    if let Some(dur) = params_obj.as_ref().and_then(|p| p.get("duration")) {
                        raw_meta.insert("duration".into(), dur.clone());
                    }
                    text = "[Tin nhắn thoại]".into();
                }
                10 => {
                    text = match (att.cat_id, att.id) {
                        (Some(cid), Some(sid)) => format!("[^{cid},{sid}^]"),
                        _ => "[Nhãn dán]".into(),
                    };
                }
                12 => {
                    let act = att.action.as_deref().unwrap_or("");
                    if act == "recommened.user" || act == "recommended.user" {
                        msg_type_str = "chat.contact";
                        let name = att
                            .title
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .or_else(|| att.description.as_deref().filter(|s| !s.is_empty()))
                            .unwrap_or(text.trim());
                        text = if name.is_empty() {
                            "[Danh thiếp]".into()
                        } else {
                            format!("[Danh thiếp] {name}")
                        };
                    } else if text.trim().is_empty() {
                        if let Some(u) = raw_meta
                            .get("link_url")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                        {
                            text = u.to_string();
                        } else if let Some(t) = raw_meta
                            .get("link_title")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                        {
                            text = t.to_string();
                        }
                    }
                }
                18 => {
                    let loc_desc = att
                        .title
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .or_else(|| att.description.as_deref().filter(|s| !s.is_empty()))
                        .unwrap_or(text.trim());
                    if !text.trim().starts_with("[Vị trí]") {
                        text = if loc_desc.is_empty() {
                            "[Vị trí]".into()
                        } else {
                            format!("[Vị trí] {loc_desc}")
                        };
                    }
                }
                19 | 25 => {
                    raw_meta.insert("link_src".into(), serde_json::json!("Video Zalo"));
                    raw_meta.insert("link_title".into(), serde_json::json!("Video"));
                    text = "[Video]".into();
                }
                20 => {
                    if text.trim().is_empty() {
                        text = params_obj
                            .as_ref()
                            .and_then(format_highlight_msg)
                            .or_else(|| {
                                att.title
                                    .as_deref()
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string)
                            })
                            .or_else(|| {
                                att.description
                                    .as_deref()
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string)
                            })
                            .unwrap_or_default();
                    }
                    // System notifications should not carry link_title as a clickable card.
                    raw_meta.remove("link_title");
                }
                21 | 24 | 53 => {
                    if text.trim().is_empty() {
                        let preview = params_obj
                            .as_ref()
                            .and_then(|p| {
                                p.get("previewTxt")
                                    .and_then(|v| v.as_str())
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string)
                                    .or_else(|| {
                                        p.get("customMsg")
                                            .and_then(|v| v.as_object())
                                            .and_then(format_highlight_msg)
                                    })
                            })
                            .or_else(|| {
                                att.title
                                    .as_deref()
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string)
                            })
                            .or_else(|| {
                                att.description
                                    .as_deref()
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string)
                            });
                        if let Some(p) = preview {
                            text = p;
                        }
                    }
                }
                22 => {
                    raw_meta.insert("link_src".into(), serde_json::json!("Tập tin Zalo"));
                    if let Some(ref p_obj) = params_obj {
                        let p_val = serde_json::Value::Object(p_obj.clone());
                        if !raw_meta.contains_key("link_url") {
                            if let Some(u) = ["href", "fileUrl", "fUrl", "url"]
                                .iter()
                                .filter_map(|k| p_obj.get(*k).and_then(|v| v.as_str()))
                                .map(str::trim)
                                .find(|s| {
                                    !s.is_empty()
                                        && (s.starts_with("http://") || s.starts_with("https://"))
                                })
                            {
                                raw_meta.insert("link_url".into(), serde_json::json!(u));
                            }
                        }
                        if !raw_meta.contains_key("link_title") {
                            if let Some(fname) = p_obj
                                .get("fileName")
                                .or_else(|| p_obj.get("mediaTitle"))
                                .and_then(|v| v.as_str())
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                            {
                                raw_meta.insert("link_title".into(), serde_json::json!(fname));
                            }
                        }
                        if let Some(sz) = crate::chat::extract_file_size_from_value(&p_val) {
                            raw_meta.insert("file_size".into(), serde_json::json!(sz));
                        }
                    }
                    if let (Some(t_val), Some(fext)) = (
                        raw_meta
                            .get("link_title")
                            .and_then(|v| v.as_str())
                            .map(str::to_string),
                        params_obj
                            .as_ref()
                            .and_then(|p| p.get("fileExt"))
                            .and_then(|v| v.as_str())
                            .map(|s| s.trim().trim_start_matches('.')),
                    ) {
                        if !fext.is_empty()
                            && crate::chat::attachment_file_extension(&t_val).is_empty()
                        {
                            raw_meta.insert(
                                "link_title".into(),
                                serde_json::json!(format!("{t_val}.{fext}")),
                            );
                        }
                    }
                    let resolved = crate::chat::resolve_attachment_file_name(
                        raw_meta.get("link_title").and_then(|v| v.as_str()),
                        &text,
                        raw_meta
                            .get("link_url")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default(),
                    );
                    if resolved != "tap_tin_zalo" {
                        raw_meta.insert("link_title".into(), serde_json::json!(resolved.clone()));
                        text = format!("[Tập tin] {resolved}");
                    } else {
                        text = "[Tập tin]".into();
                    }
                }
                26 => {
                    let q = params_obj
                        .as_ref()
                        .and_then(|p| p.get("question"))
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .or_else(|| att.title.as_deref().filter(|s| !s.is_empty()))
                        .unwrap_or(text.trim());
                    text = if q.is_empty() {
                        "[Bình chọn]".into()
                    } else if q.starts_with("[Bình chọn]") || q.starts_with("[Khảo sát]") {
                        q.to_string()
                    } else {
                        format!("[Bình chọn] {q}")
                    };
                }
                36 => {
                    text = "[Tin nhắn đã thu hồi]".into();
                }
                _ => {}
            }
        }
    } else {
        match m.msg_type {
            3 | 4 | 31 | 2 | 23 => {
                if text.trim().is_empty() {
                    text = "[Hình ảnh]".into();
                }
                if !crate::chat::is_file_prefix_text(&text) {
                    raw_meta.insert("link_src".into(), serde_json::json!("Hình ảnh Zalo"));
                }
            }
            0 | 1
                if (crate::chat::is_photo_prefix_text(&text)
                    || crate::chat::is_device_local_image_uri(&text))
                    && !crate::chat::is_file_prefix_text(&text) =>
            {
                msg_type_str = "chat.photo";
                raw_meta.insert("link_src".into(), serde_json::json!("Hình ảnh Zalo"));
                if crate::chat::is_device_local_media_uri(&text) {
                    text = "[Hình ảnh]".into();
                }
            }
            6 => text = "[Tin nhắn thoại]".into(),
            10 if text.trim().is_empty() => text = "[Nhãn dán]".into(),
            19 | 25 => text = "[Video]".into(),
            22 => {
                raw_meta.insert("link_src".into(), serde_json::json!("Tập tin Zalo"));
                let resolved = crate::chat::resolve_attachment_file_name(None, &text, "");
                if resolved != "tap_tin_zalo" {
                    raw_meta.insert("link_title".into(), serde_json::json!(resolved.clone()));
                    text = format!("[Tập tin] {resolved}");
                } else {
                    text = "[Tập tin]".into();
                }
            }
            0 | 1 if crate::chat::is_file_prefix_text(&text) => {
                msg_type_str = "share.file";
                raw_meta.insert("link_src".into(), serde_json::json!("Tập tin Zalo"));
                let resolved = crate::chat::resolve_attachment_file_name(None, &text, "");
                if resolved != "tap_tin_zalo" {
                    raw_meta.insert("link_title".into(), serde_json::json!(resolved.clone()));
                    text = format!("[Tập tin] {resolved}");
                } else {
                    text = "[Tập tin]".into();
                }
            }
            36 => text = "[Tin nhắn đã thu hồi]".into(),
            _ => {}
        }
    }

    // Fallback URL-based video detection for non-call messages
    if msg_type_str != "chat.ecall"
        && raw_meta
            .get("link_url")
            .and_then(|v| v.as_str())
            .is_some_and(|u| {
                let l = u.to_ascii_lowercase();
                l.contains("video-") || l.contains(".dlmd.me") || l.ends_with(".mp4")
            })
    {
        msg_type_str = "chat.video.msg";
        raw_meta.insert("link_src".into(), serde_json::json!("Video Zalo"));
        raw_meta.insert("link_title".into(), serde_json::json!("Video"));
        text = "[Video]".into();
    }

    if !is_call_bubble && msg_type_str != "chat.ecall" {
        if let Some(card) = extract_sync_v2_oa_card(
            m.msg_type,
            msg_type_str,
            &raw_content_snapshot,
            &attaches,
        ) {
            if let Ok(val) = serde_json::to_value(&card) {
                raw_meta.insert("oa_card".into(), val);
            }
            let t_trim = text.trim();
            if t_trim.is_empty() || t_trim.starts_with('[') || t_trim.starts_with('{') {
                if let Some(fallback_title) = card
                    .title
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        card.items
                            .first()
                            .map(|i| i.title.as_str())
                            .filter(|s| !s.is_empty())
                    })
                    .or_else(|| card.description.as_deref().filter(|s| !s.is_empty()))
                {
                    text = fallback_title.to_string();
                }
            }
        }
    }

    if let Some(q) = m.quote {
        let q_id = if !q.global_msg_id.is_empty() && q.global_msg_id != "0" {
            Some(q.global_msg_id)
        } else if q.cli_msg_id > 0 {
            Some(q.cli_msg_id.to_string())
        } else {
            None
        };
        if let Some(id) = q_id {
            raw_meta.insert("reply_to_id".into(), serde_json::json!(id));
        }
        if !q.from_d.is_empty() {
            raw_meta.insert("reply_to_sender".into(), serde_json::json!(q.from_d));
        }
        if let Some(clean_q) = crate::chat::normalize_quote_raw_msg(&q.msg) {
            raw_meta.insert("reply_to_text".into(), serde_json::json!(clean_q));
        }
    }

    let raw_json = if raw_meta.is_empty() {
        String::new()
    } else {
        serde_json::Value::Object(raw_meta).to_string()
    };

    crate::store::StoredMessage {
        msg_id,
        thread_id: thread_id.to_string(),
        sender_id: real_sender_id,
        sender_name,
        text,
        msg_type: msg_type_str.into(),
        ts: m.timestamp as i64,
        is_outgoing,
        raw_json,
    }
}

/// Resolve empty/missing `reply_to_text` on Sync V2 rows using target messages in the same partition or cached thread.
pub(crate) fn backfill_sync_v2_partition_quotes(
    decoded: &mut [(crate::store::StoredMessage, u64)],
    cached_thread: Option<&Thread>,
) {
    let mut id_to_text: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    if let Some(th) = cached_thread {
        for m in &th.messages {
            let preview = crate::chat::quote_preview_text(m);
            let trimmed = preview.trim();
            if trimmed.is_empty() {
                continue;
            }
            if !m.id.is_empty() && m.id != "0" {
                id_to_text.insert(m.id.clone(), preview.clone());
            }
            if !m.client_message_id.is_empty() && m.client_message_id != "0" {
                id_to_text.insert(m.client_message_id.clone(), preview.clone());
            }
        }
    }
    for (sm, cli_id) in decoded.iter() {
        let trimmed = sm.text.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !sm.msg_id.is_empty() && sm.msg_id != "0" {
            id_to_text.insert(sm.msg_id.clone(), sm.text.clone());
        }
        if *cli_id > 0 {
            id_to_text.insert(cli_id.to_string(), sm.text.clone());
        }
    }
    for (sm, _) in decoded.iter_mut() {
        if !sm.raw_json.contains("reply_to_id") {
            continue;
        }
        let Ok(mut val) = serde_json::from_str::<serde_json::Value>(&sm.raw_json) else {
            continue;
        };
        let Some(obj) = val.as_object_mut() else {
            continue;
        };
        let existing_rtext = obj.get("reply_to_text").and_then(|v| v.as_str());
        if !crate::chat::is_missing_or_raw_quote_text(existing_rtext) {
            continue;
        }
        let Some(rid) = obj
            .get("reply_to_id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty() && !s.bytes().all(|b| b == b'0'))
        else {
            continue;
        };
        if let Some(resolved) = id_to_text.get(rid) {
            obj.insert("reply_to_text".into(), serde_json::json!(resolved));
            sm.raw_json = val.to_string();
        }
    }
}

pub(crate) async fn import_sync_v2_messages_inner(
    s: &Session,
    url: &str,
    sync_id: Option<&str>,
    is_last: bool,
) -> Result<usize> {
    let uin = s.login.as_ref().map(|l| l.uin.clone()).unwrap_or_default();
    let bytes =
        download_zalo_sync_bytes(s, url, "v2 messages", MAX_SYNC_DOWNLOAD_BYTES).await?;
    // wasmtime host (không cần Node.js). Multi-chunk: decrypt + unpack từng
    // chunk, nối protobuf bytes lại (đúng luồng HistoryCodec mẫu).
    let host = crate::zproto_host::ZprotoHost::load()?;
    let session_record = current_v2_session()?;
    let frames = crate::zproto_host::split_frames(&bytes)?;
    if frames.is_empty() {
        anyhow::bail!("gói sync rỗng (không có frame nào)");
    }
    let mut parts: Vec<u8> = Vec::new();
    for chunk in frames {
        let res = host.decrypt_message(&chunk, &session_record)?;
        if res.plaintext.is_empty() {
            anyhow::bail!("giải mã sync trả về rỗng (payload lỗi)");
        }
        let remaining = MAX_SYNC_PAYLOAD_DECOMPRESSED_BYTES.saturating_sub(parts.len());
        let unpacked = try_decompress_sync_payload_with_limit(&res.plaintext, remaining)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        if parts.len().saturating_add(unpacked.len()) > MAX_SYNC_PAYLOAD_DECOMPRESSED_BYTES {
            anyhow::bail!(
                "tổng dung lượng payload sync vượt quá giới hạn ({} bytes)",
                MAX_SYNC_PAYLOAD_DECOMPRESSED_BYTES
            );
        }
        parts.extend_from_slice(&unpacked);
    }
    let decrypted_bytes = parts;
    let decompressed =
        try_decompress_sync_payload_with_limit(&decrypted_bytes, MAX_SYNC_PAYLOAD_DECOMPRESSED_BYTES)
            .map_err(|e| anyhow::anyhow!("{e}"))?;

    let partitions = parse_sync_chunk(&decompressed).ok_or_else(|| {
        anyhow::anyhow!(
            "payload sync hỏng ({} bytes sau giải mã, parse thất bại)",
            decompressed.len()
        )
    })?;
    let db_path = crate::store::db_path_for_account(&uin);
    let mut store = crate::store::MessageStore::open(&db_path)?;
    let my_name = s.login.as_ref().map(|l| l.display_name.clone()).unwrap_or_else(|| "Tôi".into());
    let mut cached_threads = crate::chat::load_threads_cache_for(&uin);

    let mut imported = 0;
    for part in partitions {
        let part_msg_count = part.messages.len();
        let mut part_oa_cards = 0usize;
        let (mut thread_id, is_group_hint) = map_sync_v2_partition_id(&part.id);
        let thread_known = cached_threads.iter().any(|t| t.id == thread_id);
        if !thread_known && is_group_hint != Some(true) {
            if let Some(peer_uid) = part.messages.iter().find_map(|m| {
                let sid = m.sender_id.trim();
                (!sid.is_empty() && sid != uin && sid.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| sid.to_string())
            }) {
                thread_id = peer_uid;
            }
        }
        if !thread_id.is_empty() && !cached_threads.iter().any(|t| t.id == thread_id) {
            let short: String = thread_id.chars().take(8).collect();
            cached_threads.push(Thread {
                id: thread_id.clone(),
                name: format!("Hội thoại {short}"),
                is_group: is_group_hint.unwrap_or(false),
                ..Default::default()
            });
        }
        let peer_thread_name = cached_threads
            .iter()
            .find(|t| t.id == thread_id && !t.is_group)
            .map(|t| t.name.clone())
            .unwrap_or_default();
        let mut decoded_batch: Vec<(crate::store::StoredMessage, u64)> =
            Vec::with_capacity(part.messages.len());
        for m in part.messages {
            let cli_id = m.client_id;
            let mt_num = m.msg_type;
            let att_len = m.attaches.len();
            let content_len = m.content.len();
            let att0_diag = m
                .attaches
                .first()
                .map(|a| {
                    format!(
                        "t={:?} act={:?} p={} e={} r={}",
                        a.attach_type,
                        a.action,
                        a.params.as_ref().map_or(0, String::len),
                        a.ext_info.as_ref().map_or(0, String::len),
                        a.remains.as_ref().map_or(0, String::len)
                    )
                })
                .unwrap_or_default();
            let sm = decode_sync_v2_proto_message(
                m,
                &thread_id,
                &uin,
                &my_name,
                &peer_thread_name,
            );
            if sm.raw_json.contains("oa_card") {
                part_oa_cards += 1;
            } else if sm.raw_json.is_empty() && (mt_num != 0 || att_len > 0) {
                crate::logger::log_sync(&format!(
                    "v2_empty_raw tid={} mid={} mt={} clen={} atts={} {}",
                    thread_id, sm.msg_id, mt_num, content_len, att_len, att0_diag
                ));
            }
            decoded_batch.push((sm, cli_id));
        }
        let cached_ref = cached_threads.iter().find(|t| t.id == thread_id);
        backfill_sync_v2_partition_quotes(&mut decoded_batch, cached_ref);
        for (sm, _) in decoded_batch {
            if store.upsert_message(&sm).unwrap_or(false) {
                imported += 1;
            }
        }
        crate::logger::log_sync(&format!(
            "v2_part part={} -> tid={} msgs={} oa_cards={}",
            part.id, thread_id, part_msg_count, part_oa_cards
        ));
    }

    let _ = store.hydrate_threads(&mut cached_threads, 50);
    crate::chat::save_threads_cache_for(&uin, &cached_threads);

    // Không xoá `SYNC_V2_SESSIONS` ngay tại `is_last == true` vì các gói upload
    // song song có thể tới trễ hơn gói `isLast=1` vài trăm ms; việc dọn session
    // được thực hiện tập trung ở cuối Phase 1 sau khi gửi `cmd 591`.
    let _ = (sync_id, is_last);

    // Keys/session giữ trong bộ nhớ tiến trình (CURRENT_V2_KEYS/_SESSION),
    // không còn file temp sync_v2_*.bin/json của helper JS.

    Ok(imported)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_sync_v2_ignores_device_content_uri_and_extracts_http_urls() {
        let m = ParsedProtoMsg {
            global_id: "500001".to_string(),
            client_id: 42,
            sender_id: "1001".to_string(),
            timestamp: 1_700_000_000_000,
            msg_type: 1,
            content: "content://media/external/images/media/1000004975".to_string(),
            attaches: vec![ParsedProtoAttach {
                params: Some(
                    r#"{"hd":"https://photo-zpcloud.zdn.vn/hd.jpg","thumb":"https://photo-zpcloud.zdn.vn/th.jpg"}"#
                        .to_string(),
                ),
                href: Some("content://media/external/images/media/1000004975".to_string()),
                thumb: Some("content://media/external/images/media/1000004975".to_string()),
                ..Default::default()
            }],
            ..Default::default()
        };
        let sm = decode_sync_v2_proto_message(m, "thread_1", "1001", "Tôi", "Bạn");
        assert_eq!(sm.msg_type, "chat.photo");
        assert_eq!(sm.text, "[Hình ảnh]");
        let raw: serde_json::Value = serde_json::from_str(&sm.raw_json).unwrap();
        assert_eq!(
            raw.get("link_url").and_then(|v| v.as_str()),
            Some("https://photo-zpcloud.zdn.vn/hd.jpg")
        );
        assert_eq!(
            raw.get("link_thumb").and_then(|v| v.as_str()),
            Some("https://photo-zpcloud.zdn.vn/th.jpg")
        );
        assert_eq!(
            raw.get("link_src").and_then(|v| v.as_str()),
            Some("Hình ảnh Zalo")
        );
    }

    #[test]
    fn validate_zalo_sync_url_allows_official_https_hosts_and_rejects_untrusted() {
        for ok in [
            "https://f48-zpc.zdn.vn/sync/v2/batch.bin?sig=abc",
            "https://zcld.chat.zalo.me/api/sync/download",
            "https://zalo.me/sync/item",
            "https://tt-files-wpa.zaloapp.com/backup.crypt",
            "https://zalo-api.zadn.vn/sync/meta",
            "https://f1.dlfl.vn/backup.db.crypt",
        ] {
            assert!(
                validate_zalo_sync_url(ok).is_ok(),
                "expected allowlisted sync url: {ok}"
            );
        }

        for bad in [
            "",
            "   ",
            "http://f48-zpc.zdn.vn/backup.crypt",
            "ftp://f48-zpc.zdn.vn/backup.crypt",
            "https://evil.example/backup.crypt",
            "https://evilzalo.me/backup.crypt",
            "https://zalo.me.evil.example/backup.crypt",
            "https://evil.example\\.zadn.vn/backup.crypt",
            "https://f48-zpc.zdn.vn\\.evil.example/backup.crypt",
            "https://evil.example/?next=https://f48-zpc.zdn.vn/backup.crypt&cdn=dlfl.vn",
            "https://evil.example/#zalo.me",
            "https://user:pass@f48-zpc.zdn.vn/backup.crypt",
            "https://zalo.me@evil.example/backup.crypt",
            "https://127.0.0.1/backup.crypt",
            "https://[::1]/backup.crypt",
            "https://.zdn.vn/backup.crypt",
            "https://f48-zpc.zdn.vn./backup.crypt",
            "https://f48-zpc.zdn.vn/a\nb",
        ] {
            assert!(
                validate_zalo_sync_url(bad).is_err(),
                "expected rejected sync url: {bad}"
            );
        }
    }

    #[test]
    fn derive_sync_v1_aes_key_rejects_short_keys_without_panicking() {
        assert!(derive_sync_v1_aes_key(&[]).is_err());
        assert!(derive_sync_v1_aes_key(&[0xAB; 15]).is_err());

        let exact = derive_sync_v1_aes_key(&[0x0A; 16]).expect("16-byte key should succeed");
        assert_eq!(&exact, b"0A0A0A0A0A0A0A0A0A0A0A0A0A0A0A0A");

        let mut longer = vec![0x01; 16];
        longer.extend_from_slice(&[0xFF; 16]);
        let derived = derive_sync_v1_aes_key(&longer).expect("32-byte key should succeed");
        assert_eq!(&derived, b"01010101010101010101010101010101");
    }

    #[test]
    fn bounded_writer_caps_xz_decompression_and_allows_within_limit() {
        use std::io::Write;

        let mut writer = BoundedWriter::new(8);
        assert_eq!(writer.write(b"12345").unwrap(), 5);
        assert_eq!(writer.write(b"678").unwrap(), 3);
        assert_eq!(writer.write(b"").unwrap(), 0);
        assert!(writer.write(b"9").is_err());
        assert_eq!(writer.into_inner(), b"12345678");

        let raw = vec![0x42u8; 4096];
        let mut compressed = Vec::new();
        lzma_rs::xz_compress(&mut std::io::Cursor::new(&raw), &mut compressed).unwrap();

        let mut ok_out = BoundedWriter::new(raw.len());
        lzma_rs::xz_decompress(&mut std::io::Cursor::new(&compressed), &mut ok_out).unwrap();
        assert_eq!(ok_out.into_inner(), raw);

        let mut small_out = BoundedWriter::new(1024);
        assert!(
            lzma_rs::xz_decompress(&mut std::io::Cursor::new(&compressed), &mut small_out).is_err()
        );
    }

    #[test]
    fn checked_entry_range_detects_overflow_and_truncation() {
        assert_eq!(checked_entry_range(10, 5, 20).unwrap(), Some(15));
        assert_eq!(checked_entry_range(10, 11, 20).unwrap(), None);
        assert!(checked_entry_range(usize::MAX - 3, 10, usize::MAX).is_err());
    }

    #[test]
    fn temp_dir_guard_cleans_up_on_early_return() {
        let dir = std::env::temp_dir().join(format!(
            "ctdozlite_sync_guard_test_{}_{}",
            std::process::id(),
            crate::param_cipher::random_hex(6)
        ));
        let nested_file = dir.join("12345.db");
        let run = || -> Result<()> {
            let guard = TempDirGuard(dir.clone());
            std::fs::create_dir_all(guard.path())?;
            std::fs::write(&nested_file, b"plaintext sqlite")?;
            assert!(nested_file.is_file());
            anyhow::bail!("simulated early error");
        };
        assert!(run().is_err());
        assert!(!dir.exists());
    }

    #[test]
    fn create_private_temp_dir_and_write_private_atomic_store_valid_bytes() {
        let dir = std::env::temp_dir().join(format!(
            "ctdozlite_sync_priv_test_{}_{}",
            std::process::id(),
            crate::param_cipher::random_hex(8)
        ));
        let guard = TempDirGuard(dir.clone());
        create_private_temp_dir(guard.path()).unwrap();

        let db_path = guard.path().join("12345.db");
        let payload = b"SQLite format 3\0sync-v1-test";
        crate::data_dir::write_private_atomic(&db_path, payload).unwrap();

        assert_eq!(std::fs::read(&db_path).unwrap(), payload);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir_mode = std::fs::metadata(guard.path())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            let file_mode = std::fs::metadata(&db_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700);
            assert_eq!(file_mode, 0o600);
        }

        drop(guard);
        assert!(!dir.exists());
    }

    #[test]
    fn upsert_messages_in_tx_commits_batch_and_rolls_back_on_error() {
        let mut store = MessageStore::open(":memory:").unwrap();
        let make_msg = |id: &str, ts: i64| crate::store::StoredMessage {
            msg_id: id.to_string(),
            thread_id: "t1".to_string(),
            sender_id: "u1".to_string(),
            sender_name: "Alice".to_string(),
            text: format!("msg {id}"),
            msg_type: "webchat".to_string(),
            ts,
            is_outgoing: false,
            raw_json: String::new(),
        };

        let batch = vec![make_msg("m1", 100), make_msg("m2", 200), make_msg("m1", 100)];
        let inserted = upsert_messages_in_tx(&mut store, &batch).unwrap();
        assert_eq!(inserted, 2);
        assert_eq!(store.messages_for("t1", 10).unwrap().len(), 2);

        store
            .conn
            .execute_batch(
                "CREATE TRIGGER fail_on_bad_msg BEFORE INSERT ON messages
                 WHEN NEW.msg_id = 'bad'
                 BEGIN
                     SELECT RAISE(ABORT, 'injected failure');
                 END;",
            )
            .unwrap();
        let failing_batch = vec![make_msg("m3", 300), make_msg("bad", 400)];
        assert!(upsert_messages_in_tx(&mut store, &failing_batch).is_err());
        let rows = store.messages_for("t1", 10).unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|m| m.msg_id != "m3"));
    }

    #[tokio::test]
    async fn sync_http_client_blocks_redirects_outside_allowlisted_zalo_domains() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let secret_hit = std::sync::Arc::new(AtomicBool::new(false));
        let secret_hit_srv = std::sync::Arc::clone(&secret_hit);

        let targets = [
            "https://evil.example/exfil".to_string(),
            "http://f42.dlfl.vn/downgrade".to_string(),
            "https://user:pass@cdn.zdn.vn/leak".to_string(),
            format!("http://{addr}/secret"),
        ];
        let count = targets.len();
        let server = tokio::spawn(async move {
            for target in targets {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut req_buf = [0u8; 1024];
                let n = socket.read(&mut req_buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&req_buf[..n]);
                if req.starts_with("GET /secret ") {
                    secret_hit_srv.store(true, Ordering::SeqCst);
                }
                let resp = format!(
                    "HTTP/1.1 302 Found\r\nLocation: {target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = socket.write_all(resp.as_bytes()).await;
                let _ = socket.shutdown().await;
            }
        });

        let client = zalo_sync_http_client(None).unwrap();
        for idx in 0..count {
            let res = client
                .get(format!("http://{addr}/hop-{idx}"))
                .header("Cookie", "zpw_sek=secret")
                .send()
                .await;
            assert!(res.is_err(), "sync redirect case {idx} must be blocked");
        }
        server.await.unwrap();
        assert!(!secret_hit.load(Ordering::SeqCst));
    }

    #[test]
    fn mobile_sync_phase_tracks_typed_and_localized_english_and_vietnamese_statuses() {
        set_last_mobile_sync_status(None);
        assert_eq!(last_mobile_sync_phase(), MobileSyncPhase::None);

        set_last_mobile_sync_status(Some(
            "📲 Phone confirmed sync — compressing and packaging messages…".into(),
        ));
        assert_eq!(last_mobile_sync_phase(), MobileSyncPhase::Confirmed);

        set_last_mobile_sync_status(Some(
            "🎉 Decrypted & synced 42 messages from phone into the app!".into(),
        ));
        assert_eq!(last_mobile_sync_phase(), MobileSyncPhase::Completed);

        set_last_mobile_sync_status(Some(
            "⚠️ You declined the message sync request on your phone".into(),
        ));
        assert_eq!(last_mobile_sync_phase(), MobileSyncPhase::Rejected);

        set_last_mobile_sync_status(Some(
            "⚠️ Phone sync error (code 500): timeout".into(),
        ));
        assert_eq!(last_mobile_sync_phase(), MobileSyncPhase::Error);

        set_mobile_sync_state(MobileSyncPhase::WaitingConfirm, Some("waiting".into()));
        assert_eq!(last_mobile_sync_phase(), MobileSyncPhase::WaitingConfirm);

        set_last_mobile_sync_status(None);
        assert_eq!(last_mobile_sync_phase(), MobileSyncPhase::None);
    }
}

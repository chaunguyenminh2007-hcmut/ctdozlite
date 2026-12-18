//! Keep signed-in but inactive accounts listening so they still raise notifications.
//!
//! Every saved account other than the active one gets a passive `zpw_ws` socket
//! (`socket::spawn_passive`). Incoming chat frames are written to that account's own
//! history database and reported to the UI as a [`BackgroundActivity`].

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use crate::account_manager::{self, AccountProfile};
use crate::chat::Thread;
use crate::session::Session;

/// How often the supervisor compares running listeners with the saved accounts.
const RECONCILE_SECS: u64 = 3;
/// Wait before a listener that could not start is retried by the supervisor.
const START_RETRY_SECS: u64 = 30;
/// Messages older than this before the listener started are backlog, not news.
const FRESH_SLACK_MS: i64 = 60_000;
/// Upper bound of remembered message ids per listener.
const NOTIFIED_CAP: usize = 4_096;
/// Upper bound of remembered thread metadata entries per listener.
const KNOWN_THREADS_CAP: usize = 4_096;
/// Longest wait for resolving display names of threads first seen in the background.
const NAME_RESOLVE_SECS: u64 = 10;
/// How long a history write waits for another writer of the same database.
const DB_BUSY_SECS: u64 = 5;

/// One conversation of an inactive account that received new messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundBanner {
    pub thread_id: String,
    pub title: String,
    pub body: String,
}

/// New incoming messages received by an account that is not shown in the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundActivity {
    pub uin: String,
    pub account_name: String,
    /// One entry per conversation, newest message of that conversation.
    pub banners: Vec<BackgroundBanner>,
    /// Total number of new incoming messages across `banners`.
    pub incoming: usize,
}

/// Receives activity from listener tasks; must not block.
pub type ActivitySink = Arc<dyn Fn(BackgroundActivity) + Send + Sync>;

// Wakes the supervisor as soon as the worker changes the connected account, so the
/// account that became active does not keep a second socket until the next tick.
static RECONCILE: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// Ask the supervisor to re-evaluate its listeners now instead of at the next tick.
pub fn request_reconcile() {
    RECONCILE.notify_one();
}

/// Accounts that need a listener: every saved account except the connected one.
///
/// `ui_uin` is the account the UI belongs to and `connected_uin` the account the
/// worker session is signed in as. They differ while the login screen is open to add
/// an account: the worker session is signed out, so the UI's account listens too.
/// Nothing listens after an explicit logout (`ui_uin` empty).
fn accounts_to_listen(
    ui_uin: &str,
    connected_uin: &str,
    saved: Vec<AccountProfile>,
) -> Vec<AccountProfile> {
    if ui_uin.is_empty() {
        return Vec::new();
    }
    saved
        .into_iter()
        .filter(|a| a.uin != connected_uin && account_manager::is_safe_uin(&a.uin))
        .collect()
}

struct Listener {
    /// Snapshot modification time the listener was started from.
    snapshot_ts: i64,
    task: tokio::task::JoinHandle<()>,
}

/// Run listeners for inactive accounts until the worker runtime shuts down.
///
/// Owned by the worker: it polls on a fixed cadence, starts a listener for each saved
/// account that is not active, and aborts listeners whose account became active, was
/// removed, or signed in again (newer snapshot).
pub async fn supervise(session: Arc<tokio::sync::Mutex<Session>>, sink: ActivitySink) {
    let mut listeners: HashMap<String, Listener> = HashMap::new();
    let mut tick = tokio::time::interval(Duration::from_secs(RECONCILE_SECS));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = tick.tick() => {}
            _ = RECONCILE.notified() => {}
        }
        let wipe_epoch = account_manager::credential_wipe_epoch();
        let connected = session
            .lock()
            .await
            .login
            .as_ref()
            .map(|l| l.uin.clone())
            .unwrap_or_default();
        let ui_uin = account_manager::active_uin();
        let wanted = tokio::task::spawn_blocking(move || {
            if account_manager::is_safe_uin(&connected)
                && account_manager::credential_wipe_epoch() == wipe_epoch
            {
                let _ = account_manager::sync_background_account_snapshot(&connected, wipe_epoch);
            }
            if account_manager::credential_wipe_epoch() != wipe_epoch {
                return Vec::new();
            }
            let saved = account_manager::list_saved_accounts(&connected);
            accounts_to_listen(&ui_uin, &connected, saved)
        })
        .await
        .unwrap_or_default();

        listeners.retain(|uin, listener| {
            let keep = !listener.task.is_finished()
                && wanted
                    .iter()
                    .any(|a| &a.uin == uin && a.last_active_ts == listener.snapshot_ts);
            if !keep {
                listener.task.abort();
            }
            keep
        });
        for account in wanted {
            if listeners.contains_key(&account.uin) {
                continue;
            }
            let uin = account.uin.clone();
            let snapshot_ts = account.last_active_ts;
            let task = tokio::spawn(listen(account, sink.clone()));
            listeners.insert(uin, Listener { snapshot_ts, task });
        }
    }
}

/// Lightweight metadata cached per known thread to avoid cloning full `Thread`s per frame.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ThreadMeta {
    name: String,
    is_group: bool,
    muted: bool,
    is_cloud: bool,
}

impl ThreadMeta {
    fn from_thread(thread: &Thread) -> Self {
        Self {
            name: thread.name.clone(),
            is_group: thread.is_group,
            muted: thread.presentation.muted || thread.unread.is_muted(),
            is_cloud: crate::chat::is_cloud_thread(thread, ""),
        }
    }
}

/// Bounded thread metadata index used to name and classify incoming frames.
fn thread_meta_map(threads: Vec<Thread>, cap: usize) -> HashMap<String, ThreadMeta> {
    let mut map = HashMap::with_capacity(threads.len().min(cap));
    for thread in threads {
        insert_known_thread(&mut map, &thread, cap);
    }
    map
}

fn insert_known_thread(
    known: &mut HashMap<String, ThreadMeta>,
    thread: &Thread,
    cap: usize,
) -> bool {
    if thread.id.is_empty() {
        return false;
    }
    if let Some(existing) = known.get_mut(&thread.id) {
        if !thread.name.is_empty() {
            existing.name = thread.name.clone();
        }
        existing.is_group |= thread.is_group;
        existing.muted |= thread.presentation.muted || thread.unread.is_muted();
        existing.is_cloud |= crate::chat::is_cloud_thread(thread, "");
        return true;
    }
    if known.len() >= cap {
        return false;
    }
    known.insert(thread.id.clone(), ThreadMeta::from_thread(thread));
    true
}

fn hydrate_touched_threads(touched: &mut [Thread], known: &mut HashMap<String, ThreadMeta>) {
    for thread in touched {
        if let Some(meta) = known.get_mut(&thread.id) {
            if !meta.name.is_empty() {
                thread.name = meta.name.clone();
            }
            let is_group = thread.is_group || meta.is_group;
            thread.is_group = is_group;
            meta.is_group = is_group;
            if meta.muted {
                thread.presentation.muted = true;
            }
            if meta.is_cloud {
                thread.presentation.is_cloud = true;
            }
        }
    }
}

/// Seed an empty My Cloud thread shell so `(uidFrom=0, idTo=0)` self-cloud frames merge and persist.
fn seed_cloud_thread_shell(
    account_uin: &str,
    known: &HashMap<String, ThreadMeta>,
) -> Vec<Thread> {
    let cloud_seed = known
        .iter()
        .find(|(id, meta)| !id.is_empty() && !meta.is_group && (meta.is_cloud || id.starts_with("send2me_")))
        .map(|(id, meta)| (id.clone(), meta.name.clone(), meta.muted))
        .or_else(|| {
            (!account_uin.is_empty()).then(|| {
                (
                    account_uin.to_string(),
                    "Cloud của tôi".to_string(),
                    false,
                )
            })
        });
    let Some((id, name, muted)) = cloud_seed else {
        return Vec::new();
    };
    vec![Thread {
        id,
        name: if name.trim().is_empty() {
            "Cloud của tôi".to_string()
        } else {
            name
        },
        presentation: crate::chat::SidebarPresentation {
            muted,
            is_cloud: true,
            is_oa: Some(false),
            ..Default::default()
        },
        ..Thread::default()
    }]
}

fn merge_background_event_threads(
    account_uin: &str,
    known: &mut HashMap<String, ThreadMeta>,
    payload: &serde_json::Value,
) -> Vec<Thread> {
    let mut touched = seed_cloud_thread_shell(account_uin, known);
    crate::chat::merge_previews(&mut touched, payload);
    touched.retain(|t| !t.messages.is_empty());
    if !touched.is_empty() {
        hydrate_touched_threads(&mut touched, known);
    }
    touched
}

fn load_account(uin: &str) -> anyhow::Result<(Session, HashMap<String, ThreadMeta>)> {
    let mut session = Session::new(false, false, false)?;
    let path = account_manager::session_snapshot_path(uin);
    session.load_from_file(&path.to_string_lossy())?;
    // A missing or unreadable thread snapshot only costs placeholder names.
    let threads = std::fs::read_to_string(account_manager::threads_snapshot_path(uin))
        .ok()
        .and_then(|text| serde_json::from_str::<Vec<Thread>>(&text).ok())
        .unwrap_or_default();
    let mut map = thread_meta_map(threads, KNOWN_THREADS_CAP);
    if let Some(s2m) = session
        .login
        .as_ref()
        .map(|l| l.send2me_id.trim())
        .filter(|s| !s.is_empty())
    {
        map.entry(s2m.to_string())
            .and_modify(|m| m.is_cloud = true)
            .or_insert_with(|| ThreadMeta {
                name: "Cloud của tôi".to_string(),
                is_group: false,
                muted: false,
                is_cloud: true,
            });
    }
    Ok((session, map))
}

async fn listen(account: AccountProfile, sink: ActivitySink) {
    let uin = account.uin.clone();
    let loaded = {
        let uin = uin.clone();
        tokio::task::spawn_blocking(move || load_account(&uin)).await
    };
    let (session, mut known) = match loaded {
        Ok(Ok(pair)) => pair,
        _ => {
            // Finishing immediately would make the supervisor retry every tick.
            tokio::time::sleep(Duration::from_secs(START_RETRY_SECS)).await;
            return;
        }
    };
    let has_cookie = session.zpw_sek.as_deref().is_some_and(|s| !s.is_empty());
    if session.login.is_none() || !has_cookie {
        tokio::time::sleep(Duration::from_secs(START_RETRY_SECS)).await;
        return;
    }

    let started_ms = crate::clock::normalize_ts_ms(crate::login::unix_now());
    let mut notified: HashSet<String> = HashSet::new();
    let mut events = crate::socket::spawn_passive(session.clone());
    while let Some(event) = events.recv().await {
        if !event.is_chat_ish() {
            continue;
        }
        let mut touched = merge_background_event_threads(&account.uin, &mut known, &event.payload);
        if touched.is_empty() {
            continue;
        }

        let mut unknown_indices = Vec::new();
        let mut unknown_threads = Vec::new();
        for (idx, thread) in touched.iter_mut().enumerate() {
            if !known.contains_key(&thread.id) {
                if crate::chat::is_cloud_thread(thread, "") {
                    insert_known_thread(&mut known, thread, KNOWN_THREADS_CAP);
                    continue;
                }
                let messages = std::mem::take(&mut thread.messages);
                unknown_threads.push(thread.clone());
                thread.messages = messages;
                unknown_indices.push(idx);
            }
        }
        if !unknown_threads.is_empty() {
            // Best effort: on timeout the placeholder name ("Người dùng <id>") is kept.
            let _ = tokio::time::timeout(
                Duration::from_secs(NAME_RESOLVE_SECS),
                crate::chat::resolve_thread_names(&session, &mut unknown_threads),
            )
            .await;
            for (idx, resolved) in unknown_indices.into_iter().zip(unknown_threads) {
                let target = &mut touched[idx];
                if !resolved.name.is_empty() {
                    target.name = resolved.name;
                }
                target.is_group |= resolved.is_group;
                insert_known_thread(&mut known, target, KNOWN_THREADS_CAP);
            }
        }

        let realtime = matches!(
            event.cmd,
            crate::socket::CMD_PUSH_MSG_1_1 | crate::socket::CMD_PUSH_MSG_GROUP
        );
        let activity = collect_activity(&account, &touched, realtime, started_ms, &mut notified);

        let db_path = crate::store::db_path_for_account(&uin);
        let snapshot = account_manager::session_snapshot_path(&uin);
        // History writes fail open: a lost cache row must not stop notifications.
        let _ = tokio::task::spawn_blocking(move || {
            // The account may have been removed since this frame arrived; opening the
            // store would recreate its deleted database.
            if !snapshot.exists() {
                return;
            }
            if let Ok(mut store) = crate::store::MessageStore::open(&db_path) {
                // The active account may be writing the same file right after a switch.
                let _ = store.conn.busy_timeout(Duration::from_secs(DB_BUSY_SECS));
                let _ = crate::store::persist_received_messages(&mut store, &touched);
            }
        })
        .await;

        if let Some(activity) = activity {
            sink(activity);
        }
    }
}

fn is_fresh(ts: i64, started_ms: i64) -> bool {
    ts <= 0 || crate::clock::normalize_ts_ms(ts) >= started_ms - FRESH_SLACK_MS
}

/// Build the notification payload for the threads touched by one socket frame.
///
/// Only real-time push frames notify: queue pulls right after connecting replay
/// messages that arrived while the account was offline. Outgoing, muted, stale and
/// already-reported messages are skipped.
fn collect_activity(
    account: &AccountProfile,
    touched: &[Thread],
    realtime: bool,
    started_ms: i64,
    notified: &mut HashSet<String>,
) -> Option<BackgroundActivity> {
    if !realtime {
        return None;
    }
    if notified.len() > NOTIFIED_CAP {
        notified.clear();
    }
    let mut banners = Vec::new();
    let mut incoming = 0usize;
    for thread in touched {
        if thread.presentation.muted || thread.unread.is_muted() {
            continue;
        }
        let mut latest = None;
        for message in &thread.messages {
            if message.is_outgoing || !is_fresh(message.ts, started_ms) {
                continue;
            }
            let key = if message.id.is_empty() {
                format!("{}_{}", thread.id, message.ts)
            } else {
                message.id.clone()
            };
            if notified.insert(key) {
                incoming += 1;
                latest = Some(message);
            }
        }
        let Some(latest) = latest else { continue };
        let title = if thread.is_group && !latest.sender.is_empty() {
            format!("{} · {}", latest.sender, thread.name)
        } else {
            thread.name.clone()
        };
        let body = crate::os_notify::compact_text(&latest.text, 96);
        banners.push(BackgroundBanner {
            thread_id: thread.id.clone(),
            title,
            body: if body.is_empty() {
                "[ Đính kèm / Nhãn dán ]".to_string()
            } else {
                body
            },
        });
    }
    if banners.is_empty() {
        return None;
    }
    Some(BackgroundActivity {
        uin: account.uin.clone(),
        account_name: account.display_name.clone(),
        banners,
        incoming,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_profile(uin: &str) -> AccountProfile {
        AccountProfile {
            uin: uin.to_string(),
            display_name: format!("User {uin}"),
            phone: String::new(),
            avatar: None,
            last_active_ts: 1_750_000_000,
            is_current: false,
        }
    }

    #[test]
    fn accounts_to_listen_filters_empty_ui_active_and_unsafe_uins() {
        let saved = vec![
            sample_profile("1001"),
            sample_profile("2002"),
            sample_profile("../bad"),
        ];

        assert!(accounts_to_listen("", "1001", saved.clone()).is_empty());

        let kept = accounts_to_listen("1001", "1001", saved.clone());
        let kept_uins: Vec<&str> = kept.iter().map(|a| a.uin.as_str()).collect();
        assert_eq!(kept_uins, vec!["2002"]);

        let while_adding = accounts_to_listen("1001", "", saved);
        let adding_uins: Vec<&str> = while_adding.iter().map(|a| a.uin.as_str()).collect();
        assert_eq!(adding_uins, vec!["1001", "2002"]);
    }

    fn sample_thread(id: &str, name: &str, is_group: bool, muted: bool) -> Thread {
        Thread {
            presentation: crate::chat::SidebarPresentation {
                muted,
                ..Default::default()
            },
            id: id.to_string(),
            name: name.to_string(),
            is_group,
            ..Thread::default()
        }
    }

    #[test]
    fn hydrate_touched_threads_restores_known_metadata_and_promotes_group() {
        let mut known = thread_meta_map(
            vec![
                sample_thread("g1", "Core Team", true, true),
                sample_thread("g2", "Ops", false, false),
            ],
            KNOWN_THREADS_CAP,
        );
        let mut touched = vec![
            sample_thread("g1", "Người dùng g1", false, false),
            sample_thread("g2", "Nhóm g2", true, false),
            sample_thread("u3", "Người dùng u3", false, false),
        ];

        hydrate_touched_threads(&mut touched, &mut known);

        assert_eq!(touched[0].name, "Core Team");
        assert!(touched[0].is_group);
        assert!(touched[0].presentation.muted);

        assert_eq!(touched[1].name, "Ops");
        assert!(touched[1].is_group);
        assert!(known["g2"].is_group);
        assert!(!touched[1].presentation.muted);

        assert_eq!(touched[2].name, "Người dùng u3");
        assert!(!known.contains_key("u3"));
    }

    #[test]
    fn known_thread_meta_respects_cap_while_allowing_updates() {
        let mut known = thread_meta_map(
            vec![
                sample_thread("t1", "One", false, false),
                sample_thread("t2", "Two", false, true),
                sample_thread("t3", "Three", true, false),
            ],
            2,
        );
        assert_eq!(known.len(), 2);
        assert!(known.contains_key("t1"));
        assert!(known.contains_key("t2"));
        assert!(!known.contains_key("t3"));

        assert!(!insert_known_thread(
            &mut known,
            &sample_thread("t4", "Four", false, false),
            2,
        ));
        assert_eq!(known.len(), 2);

        assert!(insert_known_thread(
            &mut known,
            &sample_thread("t1", "One Renamed", true, true),
            2,
        ));
        assert_eq!(known.len(), 2);
        assert_eq!(known["t1"].name, "One Renamed");
        assert!(known["t1"].is_group);
        assert!(known["t1"].muted);
    }

    #[test]
    fn self_cloud_zero_zero_frame_merges_and_persists_into_cloud_thread() {
        let mut cloud_thread = sample_thread("cloud_999", "Cloud của tôi", false, false);
        cloud_thread.presentation.is_cloud = true;
        let mut known_with_cloud = thread_meta_map(
            vec![cloud_thread],
            KNOWN_THREADS_CAP,
        );
        let self_cloud_payload = serde_json::json!({
            "data": {
                "msgs": [{
                    "msgId": "55001",
                    "cliMsgId": "55001",
                    "uidFrom": "0",
                    "idTo": "0",
                    "msgType": "webchat",
                    "content": "ghi chú gửi vào cloud",
                    "ts": "1750000123000"
                }]
            }
        });

        let touched = merge_background_event_threads("1001", &mut known_with_cloud, &self_cloud_payload);
        assert_eq!(touched.len(), 1);
        assert_eq!(touched[0].id, "cloud_999");
        assert_eq!(touched[0].name, "Cloud của tôi");
        assert_eq!(touched[0].messages.len(), 1);
        assert_eq!(touched[0].messages[0].text, "ghi chú gửi vào cloud");

        let mut store = crate::store::MessageStore::open(":memory:").unwrap();
        let inserted = crate::store::persist_received_messages(&mut store, &touched).unwrap();
        assert_eq!(inserted, 1);
        let rows = store.recent_messages_for("cloud_999", 10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].text, "ghi chú gửi vào cloud");

        let mut empty_known = HashMap::new();
        let fallback_touched =
            merge_background_event_threads("1001", &mut empty_known, &self_cloud_payload);
        assert_eq!(fallback_touched.len(), 1);
        assert_eq!(fallback_touched[0].id, "1001");
        assert_eq!(fallback_touched[0].name, "Cloud của tôi");
        assert_eq!(fallback_touched[0].messages.len(), 1);

        let peer_payload = serde_json::json!({
            "data": {
                "msgs": [{
                    "msgId": "55002",
                    "cliMsgId": "55002",
                    "uidFrom": "2002",
                    "idTo": "0",
                    "msgType": "webchat",
                    "content": "tin từ bạn bè",
                    "ts": "1750000124000"
                }]
            }
        });
        let peer_touched = merge_background_event_threads("1001", &mut empty_known, &peer_payload);
        assert_eq!(peer_touched.len(), 1);
        assert_eq!(peer_touched[0].id, "2002");
    }
}

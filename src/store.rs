//! Local message and thread store backed by SQLite (rusqlite bundled).
//!
//! Persists every message seen via polling or group history so chat history accumulates locally.

use anyhow::Result;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::chat::{ChatMessage, Thread};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredMessage {
    pub msg_id: String,
    pub thread_id: String,
    pub sender_id: String,
    pub sender_name: String,
    pub text: String,
    pub msg_type: String,
    pub ts: i64,
    pub is_outgoing: bool,
    pub raw_json: String,
}
/// 1 tin trong hộp "Đã lưu" toàn cục (WaveA2). `due_at` epoch giây, 0 = không hẹn.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct SavedItem {
    pub msg_id: String,
    pub thread_id: String,
    pub note: String,
    pub due_at: i64,
    pub created_at: i64,
    pub text: String,
    pub sender_name: String,
    pub ts: i64,
    pub thread_name: String,
    pub is_group: bool,
}

/// 1 bản cũ của tin đã sửa (WaveA3). `edited_at`: epoch ms lúc sửa.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct MessageEditRecord {
    pub msg_id: String,
    pub thread_id: String,
    pub old_text: String,
    pub edited_at: i64,
}
/// Nháp composer theo hội thoại (WaveA1). `reply_ref`: id tin đang trả lời, "" = không.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct DraftEntry {
    pub thread_id: String,
    pub text: String,
    pub reply_ref: String,
    pub updated_at: i64,
}

/// 1 lần nhắc về tin nhắn (WaveA1). `due_at`/`created_at`: epoch giây.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ReminderItem {
    pub id: i64,
    pub thread_id: String,
    pub msg_id: String,
    pub due_at: i64,
    pub text_preview: String,
    pub created_at: i64,
}
/// Loại `has:` trong search nâng cao (WaveA2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchHas { Link, File, Image, Voice }

/// Kết quả parse query search: operators + từ tự do (WaveA2, thuần, có test).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchQuery {
    pub from: Option<String>,
    pub in_thread: Option<String>,
    pub has: Vec<SearchHas>,
    pub before_ms: Option<i64>,
    pub after_ms: Option<i64>,
    pub is_starred: bool,
    pub is_pinned: bool,
    pub phrases: Vec<String>,
    pub hashtags: Vec<String>,
    pub words: Vec<String>,
}

/// Ngày `YYYY-MM-DD` → epoch ms biên ngày (local). `end` = cuối ngày, else đầu ngày.
fn search_day_bound_ms(day: &str, end: bool) -> Option<i64> {
    use chrono::TimeZone;
    let mut it = day.split('-');
    let (y, mo, d): (i32, u32, u32) = (it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?);
    if it.next().is_some() { return None; }
    let date = chrono::NaiveDate::from_ymd_opt(y, mo, d)?;
    let dt = if end { date.and_hms_opt(23, 59, 59)? } else { date.and_hms_opt(0, 0, 0)? };
    let local = chrono::Local.from_local_datetime(&dt).single()?;
    Some(local.timestamp_millis())
}

/// Parser operator search.
pub fn parse_search_query(raw: &str) -> SearchQuery {
    let mut q = SearchQuery::default();
    let mut tokens: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    for ch in raw.chars() {
        if ch == '"' { in_q = !in_q; cur.push(ch); }
        else if ch.is_whitespace() && !in_q {
            if !cur.is_empty() { tokens.push(std::mem::take(&mut cur)); }
        } else { cur.push(ch); }
    }
    if !cur.is_empty() { tokens.push(cur); }
    for tok in tokens {
        if tok.len() >= 2 && tok.starts_with('"') && tok.ends_with('"') {
            let p = tok[1..tok.len()-1].trim();
            if !p.is_empty() { q.phrases.push(p.to_string()); }
            continue;
        }
        if let Some(v) = tok.strip_prefix("from:") {
            let v = v.trim(); if !v.is_empty() { q.from = Some(v.to_string()); }
            continue;
        }
        if let Some(v) = tok.strip_prefix("in:") {
            let v = v.trim(); if !v.is_empty() { q.in_thread = Some(v.to_string()); }
            continue;
        }
        if let Some(v) = tok.strip_prefix("has:") {
            match v.trim().to_lowercase().as_str() {
                "link" => q.has.push(SearchHas::Link),
                "file" => q.has.push(SearchHas::File),
                "image" | "img" | "photo" => q.has.push(SearchHas::Image),
                "voice" | "audio" => q.has.push(SearchHas::Voice),
                _ => q.words.push(tok.clone()),
            }
            continue;
        }
        if let Some(v) = tok.strip_prefix("before:") {
            if let Some(ms) = search_day_bound_ms(v.trim(), true) { q.before_ms = Some(ms); }
            else { q.words.push(tok.clone()); }
            continue;
        }
        if let Some(v) = tok.strip_prefix("after:") {
            if let Some(ms) = search_day_bound_ms(v.trim(), false) { q.after_ms = Some(ms); }
            else { q.words.push(tok.clone()); }
            continue;
        }
        if let Some(v) = tok.strip_prefix("is:") {
            match v.trim().to_lowercase().as_str() {
                "starred" | "star" | "saved" => q.is_starred = true,
                "pinned" | "pin" | "ghim" => q.is_pinned = true,
                _ => q.words.push(tok.clone()),
            }
            continue;
        }
        if let Some(tag) = tok.strip_prefix('#') {
            let t = tag.trim_matches(|c: char| ".,;:!?()[]".contains(c));
            if !t.is_empty() && t.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-') {
                q.hashtags.push(t.to_string());
            } else { q.words.push(tok.clone()); }
            continue;
        }
        q.words.push(tok);
    }
    q
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct StoredThread {
    pub thread_id: String,
    pub name: String,
    pub is_group: bool,
    pub last_ts: i64,
    #[serde(default)]
    pub vanish_duration_sec: i64,
    #[serde(default)]
    pub vanish_started_at_sec: i64,
    #[serde(default)]
    pub last_read_msg_id: String,
}
/// Non-empty raw_json marker for vanish-expiry tombstones. The hydrate path
/// treats `vanished: true` as authoritative: it never restores link/sticker
/// metadata or original text from this row (gui.rs:1908).
pub const VANISH_TOMBSTONE_JSON: &str = r#"{"vanished":true}"#;


pub struct MessageStore {
    pub conn: Connection,
}
/// Returns the database path scoped to the active account UIN.
/// If `uin` is a safe UIN: `accounts/<uin>_history.db`.
/// Otherwise falls back to `zalo_history.db`.
pub fn db_path_for_account(uin: &str) -> String {
    if !crate::account_manager::is_safe_uin(uin) {
        "zalo_history.db".to_string()
    } else {
        let _ = std::fs::create_dir_all("accounts");
        format!("accounts/{uin}_history.db")
    }
}

fn is_missing_json_field(val: Option<&serde_json::Value>) -> bool {
    match val {
        None | Some(serde_json::Value::Null) => true,
        Some(serde_json::Value::String(s)) => s.trim().is_empty(),
        _ => false,
    }
}

fn merge_stored_raw_json(existing_raw: &str, incoming_raw: &str) -> String {
    if existing_raw.trim().is_empty() || existing_raw.trim() == "{}" {
        return incoming_raw.to_string();
    }
    let Ok(serde_json::Value::Object(existing_obj)) =
        serde_json::from_str::<serde_json::Value>(existing_raw)
    else {
        return incoming_raw.to_string();
    };
    let Ok(serde_json::Value::Object(mut out)) =
        serde_json::from_str::<serde_json::Value>(incoming_raw)
    else {
        return incoming_raw.to_string();
    };
    const PRESERVED_MEDIA_KEYS: [&str; 15] = [
        "link_url",
        "link_thumb",
        "photo_original_url",
        "local_path",
        "link_title",
        "link_desc",
        "link_src",
        "file_size",
        "media_size",
        "media_group",
        "oa_card",
        "stickerId",
        "cateId",
        "type",
        "duration",
    ];
    for key in ["link_url", "link_thumb", "photo_original_url"] {
        if out
            .get(key)
            .and_then(|v| v.as_str())
            .is_some_and(crate::chat::is_device_local_media_uri)
        {
            out.remove(key);
        }
    }
    for key in PRESERVED_MEDIA_KEYS {
        if is_missing_json_field(out.get(key)) {
            if let Some(existing_val) = existing_obj.get(key) {
                let skip_device_uri = matches!(
                    key,
                    "link_url" | "link_thumb" | "photo_original_url"
                ) && existing_val
                    .as_str()
                    .is_some_and(crate::chat::is_device_local_media_uri);
                if !skip_device_uri && !is_missing_json_field(Some(existing_val)) {
                    out.insert(key.to_string(), existing_val.clone());
                }
            }
        }
    }
    serde_json::Value::Object(out).to_string()
}

impl MessageStore {
    /// Messages per thread loaded at startup / on refresh. The list only needs the newest one
    /// for ordering and preview; opening a thread reads deeper (`LoadGroupHistory`).
    pub const PRELOAD_MSGS: usize = 20;

    /// Mở SQLite mà KHÔNG chạy migration/khởi tạo schema (đọc đường nhanh).
    /// Dùng cho lookup nền (vd. watch keyword khi match tin mới): DB cũ thiếu
    /// bảng → các hàm đọc trả rỗng thay vì chờ `ALTER TABLE`.
    pub fn open_no_migrate(path: &str) -> Result<Self> {
        let conn = if path == ":memory:" {
            Connection::open_in_memory()?
        } else {
            Connection::open(path)?
        };
        Self::configure_connection(&conn);
        Ok(Self { conn })
    }

    /// Apply the per-connection settings from `docs/standards/database-and-migrations.md`.
    ///
    /// WAL lets the UI read while the worker commits a large history batch; in
    /// rollback-journal mode those reads waited out the full busy timeout and froze
    /// the window for seconds at a time during a first sync.
    fn configure_connection(conn: &Connection) {
        // Best effort: switching the journal needs a lock another writer may hold, and
        // the mode is persistent, so a later open applies it. `:memory:` stays "memory".
        let _ = conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;");
        let _ = conn.busy_timeout(std::time::Duration::from_millis(5000));
    }

     /// Open SQLite database at `path` and initialize table schemas and indices if absent.
     pub fn open(path: &str) -> Result<Self> {
        let conn = if path == ":memory:" {
            Connection::open_in_memory()?
        } else {
            Connection::open(path)?
        };
        Self::configure_connection(&conn);

        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS messages (
                msg_id TEXT PRIMARY KEY,
                thread_id TEXT NOT NULL,
                sender_id TEXT,
                sender_name TEXT,
                text TEXT,
                msg_type TEXT,
                ts INTEGER,
                is_outgoing INTEGER,
                raw_json TEXT
            );
            CREATE INDEX IF NOT EXISTS idx_thread_ts ON messages(thread_id, ts);
            CREATE TABLE IF NOT EXISTS threads (
                thread_id TEXT PRIMARY KEY,
                name TEXT,
                is_group INTEGER,
                last_ts INTEGER,
                vanish_duration_sec INTEGER NOT NULL DEFAULT 0,
                vanish_started_at_sec INTEGER NOT NULL DEFAULT 0,
                last_read_msg_id TEXT NOT NULL DEFAULT '',
                contact_name INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS thread_vanish (
                thread_id TEXT PRIMARY KEY,
                duration_sec INTEGER NOT NULL,
                started_at_sec INTEGER NOT NULL
            );",
        )?;
        // Migration: vanish columns / side table on DBs created before vanish slice.
        Self::ensure_vanish_schema(&conn)?;
        // Group workspace tables (notes + keyword watch): safe re-run on old DBs.
        Self::ensure_group_workspace_schema(&conn)?;
        // Saved items (WaveA2) → draft/reminder (WaveA1) → edit history (WaveA3).
        Self::ensure_saved_schema(&conn)?;
        // Nháp theo hội thoại + nhắc tin (WaveA1): bảng drafts, message_reminders.
        Self::ensure_draft_reminder_schema(&conn)?;
        // Lịch sử bản cũ của tin đã sửa (WaveA3): bảng message_edits.
        Self::ensure_edit_history_schema(&conn)?;
        // Per-thread mini script workspace: bảng thread_scripts + thread_data + logs.
        Self::ensure_script_schema(&conn)?;
        let user_ver = conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?;
        if user_ver < 1 {
            conn.execute_batch(
                "BEGIN;
                 DELETE FROM messages WHERE text = 'sendBubbleMessage';
                 PRAGMA user_version = 1;
                 COMMIT;",
            )?;
        }
        if user_ver < 2 {
            Self::heal_sync_v2_misdecoded_rows(&conn)?;
            conn.execute_batch("PRAGMA user_version = 2;")?;
        }
        if user_ver < 3 {
            Self::heal_english_tag_media_rows(&conn)?;
            conn.execute_batch("PRAGMA user_version = 3;")?;
        }
        if user_ver < 4 {
            Self::heal_device_uri_media_rows(&conn)?;
            conn.execute_batch("PRAGMA user_version = 4;")?;
        }

        Ok(Self { conn })
    }

    /// Persist an enriched [`crate::chat::OaRichCard`] into `messages.raw_json` for `msg_id`.
    pub fn update_message_oa_card(
        &self,
        msg_id: &str,
        card: &crate::chat::OaRichCard,
    ) -> Result<bool> {
        let mut stmt = self
            .conn
            .prepare("SELECT raw_json FROM messages WHERE msg_id = ?1 LIMIT 1")?;
        let mut rows = stmt.query_map(params![msg_id], |r| r.get::<_, Option<String>>(0))?;
        let Some(first_row) = rows.next() else {
            return Ok(false);
        };
        let existing_raw = first_row?.unwrap_or_default();
        let mut meta = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(
            existing_raw.trim(),
        )
        .unwrap_or_default();
        meta.insert("oa_card".into(), serde_json::to_value(card)?);
        let updated_raw = serde_json::Value::Object(meta).to_string();
        let changed = self.conn.execute(
            "UPDATE messages SET raw_json = ?1 WHERE msg_id = ?2",
            params![updated_raw, msg_id],
        )?;
        Ok(changed > 0)
    }

    /// One-time migration (`user_version = 2`): repairs Sync V2 messages that were previously
    /// imported with bare call durations (`"0:18"`, `""` + `sendBubbleMessage`), photos mislabeled
    /// as `[Tin nhắn thoại]`, empty-text link/photo rows, or `ChatInfo` pin notices marked `chat.undo`.
    fn heal_sync_v2_misdecoded_rows(conn: &Connection) -> Result<()> {
        let mut updates: Vec<(String, String, String, String)> = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT msg_id, text, msg_type, is_outgoing, raw_json
                 FROM messages
                 WHERE raw_json LIKE '%sendBubbleMessage%'
                    OR (text = '[Tin nhắn thoại]' AND raw_json LIKE '%link_url%')
                    OR (TRIM(text) = '' AND raw_json LIKE '%link_url%')
                    OR (msg_type = 'chat.undo' AND text LIKE '[Đã thu hồi] %' AND raw_json LIKE '%link_title%')",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let msg_id: String = row.get(0)?;
                let text: String = row.get::<_, String>(1).unwrap_or_default();
                let msg_type: String = row.get::<_, String>(2).unwrap_or_default();
                let is_out: i64 = row.get::<_, i64>(3).unwrap_or(0);
                let raw_json: String = row.get::<_, String>(4).unwrap_or_default();
                let is_outgoing = is_out != 0;

                let Ok(serde_json::Value::Object(mut map)) =
                    serde_json::from_str::<serde_json::Value>(&raw_json)
                else {
                    continue;
                };

                let link_title = map
                    .get("link_title")
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                let link_desc = map
                    .get("link_desc")
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                let link_url = map
                    .get("link_url")
                    .and_then(|v| v.as_str())
                    .map(str::to_string);

                if link_title.as_deref() == Some("sendBubbleMessage") {
                    let (call_txt, is_video, dur_opt) =
                        crate::history_sync::format_sync_v2_call_text(
                            &text,
                            None,
                            None,
                            link_desc.as_deref(),
                            is_outgoing,
                        );
                    map.remove("link_title");
                    map.remove("link_desc");
                    map.insert("call_bubble".into(), serde_json::json!(true));
                    map.insert("is_video".into(), serde_json::json!(is_video));
                    if let Some(dur) = dur_opt {
                        map.insert("duration".into(), serde_json::json!(dur));
                    }
                    updates.push((
                        msg_id,
                        call_txt,
                        "chat.ecall".to_string(),
                        serde_json::Value::Object(map).to_string(),
                    ));
                    continue;
                }

                if let Some(url) = link_url.as_deref().filter(|u| !u.is_empty()) {
                    let lower_u = url.to_ascii_lowercase();
                    let is_photo_url = crate::chat::is_zalo_photo_cdn_url(url)
                        || ((lower_u.contains("photo-stal")
                            || lower_u.contains("photo-zmp")
                            || lower_u.contains("zpc.zdn.vn"))
                            && (lower_u.ends_with(".jpg")
                                || lower_u.ends_with(".jpeg")
                                || lower_u.ends_with(".png")
                                || lower_u.ends_with(".webp")
                                || lower_u.ends_with(".gif")));
                    if text == "[Tin nhắn thoại]" && is_photo_url {
                        map.insert("link_src".into(), serde_json::json!("Hình ảnh Zalo"));
                        updates.push((
                            msg_id,
                            "[Hình ảnh]".to_string(),
                            "chat.photo".to_string(),
                            serde_json::Value::Object(map).to_string(),
                        ));
                        continue;
                    }
                    if text.trim().is_empty() {
                        if is_photo_url {
                            map.insert("link_src".into(), serde_json::json!("Hình ảnh Zalo"));
                            updates.push((
                                msg_id,
                                "[Hình ảnh]".to_string(),
                                "chat.photo".to_string(),
                                serde_json::Value::Object(map).to_string(),
                            ));
                        } else if lower_u.starts_with("http://") || lower_u.starts_with("https://")
                        {
                            updates.push((
                                msg_id,
                                url.to_string(),
                                "chat.recommended".to_string(),
                                serde_json::Value::Object(map).to_string(),
                            ));
                        }
                        continue;
                    }
                }

                if msg_type == "chat.undo" {
                    if let (Some(stripped), Some(lt)) =
                        (text.strip_prefix("[Đã thu hồi] "), link_title.as_deref())
                    {
                        if stripped.trim() == lt.trim()
                            && (lt.contains("đã ghim tin nhắn")
                                || lt.contains("đã bỏ ghim")
                                || lt.contains("đã tham gia nhóm")
                                || lt.contains("đã thêm ")
                                || lt.contains("đã đổi tên nhóm"))
                        {
                            map.remove("link_title");
                            let new_raw = if map.is_empty() {
                                String::new()
                            } else {
                                serde_json::Value::Object(map).to_string()
                            };
                            updates.push((
                                msg_id,
                                lt.trim().to_string(),
                                "chat.system".to_string(),
                                new_raw,
                            ));
                        }
                    }
                }
            }
        }

        if !updates.is_empty() {
            let tx = conn.unchecked_transaction()?;
            {
                let mut upd_stmt = tx.prepare(
                    "UPDATE messages SET text = ?2, msg_type = ?3, raw_json = ?4 WHERE msg_id = ?1",
                )?;
                for (mid, new_text, new_type, new_raw) in updates {
                    let _ = upd_stmt.execute(params![mid, new_text, new_type, new_raw]);
                }
            }
            tx.commit()?;
        }
        Ok(())
    }

    /// One-time migration (`user_version = 3`): upgrades `[Photo]`/`[Hình ảnh]` and
    /// `[File]`/`[Tập tin]` rows saved as `chat.text`/`webchat` to `chat.photo`/`share.file`
    /// with `link_src` metadata.
    fn heal_english_tag_media_rows(conn: &Connection) -> Result<()> {
        let mut updates: Vec<(String, String, String)> = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT msg_id, text, raw_json
                 FROM messages
                 WHERE msg_type IN ('', 'chat.text', 'webchat', 'text')
                   AND (text LIKE '%[Photo]%' OR text LIKE '%[Hình ảnh]%' OR text LIKE '%[File]%' OR text LIKE '%[Tập tin]%')",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let msg_id: String = row.get(0)?;
                let text: String = row.get::<_, String>(1).unwrap_or_default();
                let raw_json: String = row.get::<_, String>(2).unwrap_or_default();
                let mut map = serde_json::from_str::<serde_json::Value>(&raw_json)
                    .ok()
                    .and_then(|v| match v {
                        serde_json::Value::Object(m) => Some(m),
                        _ => None,
                    })
                    .unwrap_or_default();
                if map.get("vanished").and_then(|v| v.as_bool()) == Some(true)
                    || text.trim() == "[Tin nhắn đã thu hồi]"
                    || text.trim() == crate::chat::VANISH_EXPIRED_TEXT
                {
                    continue;
                }
                if crate::chat::is_photo_prefix_text(&text)
                    && !crate::chat::is_file_prefix_text(&text)
                {
                    map.entry("link_src")
                        .or_insert_with(|| serde_json::json!("Hình ảnh Zalo"));
                    if !map.contains_key("link_url") {
                        if let Some(th) = map.get("link_thumb").cloned() {
                            map.insert("link_url".into(), th);
                        }
                    }
                    if !map.contains_key("link_thumb") {
                        if let Some(u) = map.get("link_url").cloned() {
                            map.insert("link_thumb".into(), u);
                        }
                    }
                    updates.push((
                        msg_id,
                        "chat.photo".to_string(),
                        serde_json::Value::Object(map).to_string(),
                    ));
                } else if crate::chat::is_file_prefix_text(&text) {
                    map.entry("link_src")
                        .or_insert_with(|| serde_json::json!("Tập tin Zalo"));
                    updates.push((
                        msg_id,
                        "share.file".to_string(),
                        serde_json::Value::Object(map).to_string(),
                    ));
                }
            }
        }
        if !updates.is_empty() {
            let tx = conn.unchecked_transaction()?;
            {
                let mut upd_stmt =
                    tx.prepare("UPDATE messages SET msg_type = ?2, raw_json = ?3 WHERE msg_id = ?1")?;
                for (mid, new_type, new_raw) in updates {
                    let _ = upd_stmt.execute(params![mid, new_type, new_raw]);
                }
            }
            tx.commit()?;
        }
        Ok(())
    }

    /// One-time migration (`user_version = 4`): clears phone-local `content://` / `file://` URIs
    /// from `link_url`/`link_thumb`/`photo_original_url` and converts raw `content://.../images/...`
    /// text rows to `chat.photo` (`[Hình ảnh]`) so cached/imported media heals cleanly.
    fn heal_device_uri_media_rows(conn: &Connection) -> Result<()> {
        let mut updates: Vec<(String, String, String, String)> = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT msg_id, text, msg_type, raw_json
                 FROM messages
                 WHERE text LIKE 'content://%'
                    OR text LIKE 'file://%'
                    OR text LIKE '/storage/emulated/%'
                    OR text LIKE 'ph://%'
                    OR raw_json LIKE '%content://%'
                    OR raw_json LIKE '%file://%'
                    OR raw_json LIKE '%/storage/emulated/%'",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let msg_id: String = row.get(0)?;
                let text: String = row.get::<_, String>(1).unwrap_or_default();
                let msg_type: String = row.get::<_, String>(2).unwrap_or_default();
                let raw_json: String = row.get::<_, String>(3).unwrap_or_default();
                let mut map = serde_json::from_str::<serde_json::Value>(&raw_json)
                    .ok()
                    .and_then(|v| match v {
                        serde_json::Value::Object(m) => Some(m),
                        _ => None,
                    })
                    .unwrap_or_default();
                if map.get("vanished").and_then(|v| v.as_bool()) == Some(true)
                    || text.trim() == "[Tin nhắn đã thu hồi]"
                    || text.trim() == crate::chat::VANISH_EXPIRED_TEXT
                {
                    continue;
                }
                let uri_keys = ["link_url", "link_thumb", "photo_original_url"];
                let has_device_img_in_meta = uri_keys.iter().any(|k| {
                    map.get(*k)
                        .and_then(|v| v.as_str())
                        .is_some_and(crate::chat::is_device_local_image_uri)
                });
                let mut meta_changed = false;
                for k in uri_keys {
                    if map
                        .get(k)
                        .and_then(|v| v.as_str())
                        .is_some_and(crate::chat::is_device_local_media_uri)
                    {
                        map.remove(k);
                        meta_changed = true;
                    }
                }
                let is_recalled = text.trim_start().starts_with("[Đã thu hồi]");
                let text_is_device_uri = crate::chat::is_device_local_media_uri(&text);
                let is_img = has_device_img_in_meta
                    || crate::chat::is_device_local_image_uri(&text)
                    || msg_type == "chat.photo";
                let mut new_text = text.clone();
                let mut new_type = msg_type.clone();
                if is_img {
                    if msg_type != "chat.undo" {
                        new_type = "chat.photo".to_string();
                    }
                    if !map.contains_key("link_src") {
                        map.insert("link_src".into(), serde_json::json!("Hình ảnh Zalo"));
                        meta_changed = true;
                    }
                    if text_is_device_uri {
                        new_text = if is_recalled {
                            "[Đã thu hồi] [Hình ảnh]".to_string()
                        } else {
                            "[Hình ảnh]".to_string()
                        };
                    }
                } else if text_is_device_uri {
                    if matches!(msg_type.as_str(), "" | "webchat" | "chat.text" | "text") {
                        new_type = "share.file".to_string();
                    }
                    new_text = if is_recalled {
                        "[Đã thu hồi] [Tập tin]".to_string()
                    } else {
                        "[Tập tin]".to_string()
                    };
                }
                if meta_changed || new_text != text || new_type != msg_type {
                    let new_raw = if map.is_empty() {
                        String::new()
                    } else {
                        serde_json::Value::Object(map).to_string()
                    };
                    updates.push((msg_id, new_text, new_type, new_raw));
                }
            }
        }
        if !updates.is_empty() {
            let tx = conn.unchecked_transaction()?;
            {
                let mut upd_stmt = tx.prepare(
                    "UPDATE messages SET text = ?2, msg_type = ?3, raw_json = ?4 WHERE msg_id = ?1",
                )?;
                for (mid, new_text, new_type, new_raw) in updates {
                    let _ = upd_stmt.execute(params![mid, new_text, new_type, new_raw]);
                }
            }
            tx.commit()?;
        }
        Ok(())
    }

    /// Thêm cột vanish / bảng `thread_vanish` cho DB cũ (pre-vanish slice).
    /// Chạy an toàn nhiều lần: dò `PRAGMA table_info` rồi mới `ALTER TABLE`.
    fn ensure_vanish_schema(conn: &Connection) -> Result<()> {
    let mut cols: Vec<String> = Vec::new();
    if let Ok(mut stmt) = conn.prepare("PRAGMA table_info(threads)") {
        if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(1)) {
            for c in rows.flatten() {
                cols.push(c);
            }
        }
    }
    if !cols.iter().any(|c| c == "vanish_duration_sec") {
        let _ = conn.execute(
            "ALTER TABLE threads ADD COLUMN vanish_duration_sec INTEGER NOT NULL DEFAULT 0",
            [],
        );
    }
    if !cols.iter().any(|c| c == "vanish_started_at_sec") {
        let _ = conn.execute(
            "ALTER TABLE threads ADD COLUMN vanish_started_at_sec INTEGER NOT NULL DEFAULT 0",
            [],
        );
    }
    if !cols.iter().any(|c| c == "last_read_msg_id") {
        let _ = conn.execute(
            "ALTER TABLE threads ADD COLUMN last_read_msg_id TEXT NOT NULL DEFAULT ''",
            [],
        );
    }
    if !cols.iter().any(|c| c == "contact_name") {
        let _ = conn.execute(
            "ALTER TABLE threads ADD COLUMN contact_name INTEGER NOT NULL DEFAULT 0",
            [],
        );
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS thread_vanish (
            thread_id TEXT PRIMARY KEY,
            duration_sec INTEGER NOT NULL,
            started_at_sec INTEGER NOT NULL
        );",
    )?;
    Ok(())
}

    /// Tạo bảng workspace nhóm nếu DB cũ chưa có (group notes + keyword watch).
    /// Chạy an toàn nhiều lần: chỉ `CREATE TABLE IF NOT EXISTS`.
    fn ensure_group_workspace_schema(conn: &Connection) -> Result<()> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS group_notes (
                thread_id TEXT PRIMARY KEY,
                note TEXT NOT NULL DEFAULT '',
                updated_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS group_watch (
                thread_id TEXT NOT NULL,
                keyword TEXT NOT NULL,
                PRIMARY KEY (thread_id, keyword)
            );
            CREATE INDEX IF NOT EXISTS idx_group_watch_thread ON group_watch(thread_id);",
        )?;
        Ok(())
    }

    /// Tạo bảng tin đã lưu toàn cục (#saved). `msg_id` PK; `due_at` epoch giây, 0 = không hẹn.
    /// Chạy an toàn nhiều lần. Bảng `saved_items` sở hữu bởi WaveA2.
    fn ensure_saved_schema(conn: &Connection) -> Result<()> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS saved_items (
                msg_id TEXT PRIMARY KEY,
                thread_id TEXT NOT NULL DEFAULT '',
                note TEXT NOT NULL DEFAULT '',
                due_at INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_saved_thread ON saved_items(thread_id);
            CREATE INDEX IF NOT EXISTS idx_saved_due ON saved_items(due_at);",
         )?;
         Ok(())
     }
    /// Tạo bảng nháp + nhắc tin (WaveA1). `drafts`: 1 row/thread; `message_reminders`:
    /// 1 row/lần nhắc, `due_at` epoch giây. Chạy an toàn nhiều lần.
    fn ensure_draft_reminder_schema(conn: &Connection) -> Result<()> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS drafts (
                thread_id TEXT PRIMARY KEY,
                text TEXT NOT NULL DEFAULT '',
                reply_ref TEXT NOT NULL DEFAULT '',
                updated_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS message_reminders (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                thread_id TEXT NOT NULL DEFAULT '',
                msg_id TEXT NOT NULL DEFAULT '',
                due_at INTEGER NOT NULL DEFAULT 0,
                text_preview TEXT NOT NULL DEFAULT '',
                created_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_reminders_due ON message_reminders(due_at);",
        )?;
        Ok(())
    }


    /// Tạo bảng lịch sử bản cũ của tin đã sửa (WaveA3). Mỗi lần sửa append 1 row
    /// `(msg_id, thread_id, old_text, edited_at)`. Chạy an toàn nhiều lần.
    fn ensure_edit_history_schema(conn: &Connection) -> Result<()> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS message_edits (
                msg_id TEXT NOT NULL,
                thread_id TEXT NOT NULL DEFAULT '',
                old_text TEXT NOT NULL DEFAULT '',
                edited_at INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (msg_id, edited_at)
            );
            CREATE INDEX IF NOT EXISTS idx_message_edits_msg ON message_edits(msg_id);",
        )?;
        Ok(())
    }
    /// Tạo bảng script per-thread + KV riêng + log chạy. Chạy an toàn nhiều lần.
    fn ensure_script_schema(conn: &Connection) -> Result<()> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS thread_scripts (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                thread_id TEXT NOT NULL DEFAULT '',
                name TEXT NOT NULL DEFAULT '',
                code TEXT NOT NULL DEFAULT '',
                trigger TEXT NOT NULL DEFAULT 'manual',
                trigger_arg TEXT NOT NULL DEFAULT '',
                enabled INTEGER NOT NULL DEFAULT 1,
                created_at INTEGER NOT NULL DEFAULT 0,
                updated_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_thread_scripts_thread ON thread_scripts(thread_id);
            CREATE TABLE IF NOT EXISTS thread_data (
                thread_id TEXT NOT NULL DEFAULT '',
                key TEXT NOT NULL DEFAULT '',
                value_json TEXT NOT NULL DEFAULT '',
                updated_at INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (thread_id, key)
            );
            CREATE INDEX IF NOT EXISTS idx_thread_data_thread ON thread_data(thread_id);
            CREATE TABLE IF NOT EXISTS thread_script_logs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                thread_id TEXT NOT NULL DEFAULT '',
                name TEXT NOT NULL DEFAULT '',
                level TEXT NOT NULL DEFAULT 'info',
                msg TEXT NOT NULL DEFAULT '',
                ts INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS bridge_files (
                msg_id TEXT PRIMARY KEY,
                thread_id TEXT NOT NULL DEFAULT '',
                path TEXT NOT NULL DEFAULT '',
                tg_file_id TEXT NOT NULL DEFAULT '',
                zalo_url TEXT NOT NULL DEFAULT '',
                bytes INTEGER NOT NULL DEFAULT 0,
                offset INTEGER NOT NULL DEFAULT 0,
                done INTEGER NOT NULL DEFAULT 0,
                last_access INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_bridge_files_thread ON bridge_files(thread_id);
            CREATE TABLE IF NOT EXISTS bridge_sent (
                tg_key TEXT PRIMARY KEY,
                zalo_msg_id TEXT NOT NULL DEFAULT '',
                ts INTEGER NOT NULL DEFAULT 0
            );",
        )?;
        Ok(())
    }


    /// Lưu 1 bản cũ trước khi thay text mới. `edited_at`: epoch ms.
    pub fn save_message_edit(
        &mut self,
        msg_id: &str,
        thread_id: &str,
        old_text: &str,
        edited_at: i64,
    ) -> Result<()> {
        if msg_id.is_empty() {
            return Ok(());
        }
        let _ = Self::ensure_edit_history_schema(&self.conn);
        self.conn.execute(
            "INSERT OR IGNORE INTO message_edits (msg_id, thread_id, old_text, edited_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![msg_id, thread_id, old_text, edited_at],
        )?;
        Ok(())
    }

    /// Liệt kê các bản cũ của 1 tin, cũ → mới. DB thiếu bảng → vec rỗng.
    pub fn list_message_edits(&self, msg_id: &str) -> Vec<MessageEditRecord> {
        if msg_id.is_empty() {
            return Vec::new();
        }
        let mut stmt = match self.conn.prepare(
            "SELECT msg_id, thread_id, old_text, edited_at FROM message_edits
             WHERE msg_id = ?1 ORDER BY edited_at ASC",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        stmt.query_map(params![msg_id], |r| {
            Ok(MessageEditRecord {
                msg_id: r.get(0).unwrap_or_default(),
                thread_id: r.get(1).unwrap_or_default(),
                old_text: r.get(2).unwrap_or_default(),
                edited_at: r.get(3).unwrap_or(0),
            })
        })
        .ok()
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
    }
    /// Lưu 1 script per-thread. `trigger`: manual|on_message|on_interval_N|on_keyword:kw.
    /// Trả id row mới.
    pub fn save_thread_script(
        &mut self,
        thread_id: &str,
        name: &str,
        code: &str,
        trigger: &str,
        trigger_arg: &str,
        enabled: bool,
    ) -> Result<i64> {
        if thread_id.is_empty() || name.trim().is_empty() { return Ok(0); }
        let _ = Self::ensure_script_schema(&self.conn);
        let now = crate::login::unix_now();
        self.conn.execute(
            "INSERT INTO thread_scripts (thread_id, name, code, trigger, trigger_arg, enabled, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
            params![thread_id, name.trim(), code, trigger, trigger_arg, i64::from(enabled), now],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Cập nhật 1 script đã có (thuộc đúng thread). Không match → Ok(false).
    pub fn update_thread_script(
        &mut self,
        id: i64,
        thread_id: &str,
        name: &str,
        code: &str,
        trigger: &str,
        trigger_arg: &str,
        enabled: bool,
    ) -> Result<bool> {
        let _ = Self::ensure_script_schema(&self.conn);
        let now = crate::login::unix_now();
        let rows = self.conn.execute(
            "UPDATE thread_scripts SET name = ?2, code = ?3, trigger = ?4, trigger_arg = ?5,
                enabled = ?6, updated_at = ?7 WHERE id = ?1 AND thread_id = ?8",
            params![id, name.trim(), code, trigger, trigger_arg, i64::from(enabled), now, thread_id],
        )?;
        Ok(rows > 0)
    }

    /// Bật/tắt 1 script.
    pub fn set_thread_script_enabled(&mut self, id: i64, enabled: bool) -> Result<()> {
        let _ = Self::ensure_script_schema(&self.conn);
        let now = crate::login::unix_now();
        self.conn.execute(
            "UPDATE thread_scripts SET enabled = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, i64::from(enabled), now],
        )?;
        Ok(())
    }

    /// Xoá 1 script (đúng thread).
    pub fn delete_thread_script(&mut self, id: i64, thread_id: &str) -> Result<()> {
        let _ = Self::ensure_script_schema(&self.conn);
        self.conn.execute(
            "DELETE FROM thread_scripts WHERE id = ?1 AND thread_id = ?2",
            params![id, thread_id],
        )?;
        Ok(())
    }

    /// Liệt kê script của 1 thread (mới → cũ theo id DESC).
    pub fn list_thread_scripts(&self, thread_id: &str) -> Vec<crate::thread_script::ThreadScript> {
        if thread_id.is_empty() { return Vec::new(); }
        let mut stmt = match self.conn.prepare(
            "SELECT id, thread_id, name, code, trigger, trigger_arg, enabled, created_at, updated_at
             FROM thread_scripts WHERE thread_id = ?1 ORDER BY id DESC",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        stmt.query_map(params![thread_id], |r| {
            let enabled: i64 = r.get(6).unwrap_or(1);
            Ok(crate::thread_script::ThreadScript {
                id: r.get(0).unwrap_or(0),
                thread_id: r.get(1).unwrap_or_default(),
                name: r.get(2).unwrap_or_default(),
                code: r.get(3).unwrap_or_default(),
                trigger: r.get(4).unwrap_or_default(),
                trigger_arg: r.get(5).unwrap_or_default(),
                enabled: enabled != 0,
                created_at: r.get(7).unwrap_or(0),
                updated_at: r.get(8).unwrap_or(0),
            })
        })
        .ok()
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
    }

    /// Liệt kê mọi script đang bật trong DB (worker tick interval: DB per-acc nên không lẫn acc).
    pub fn all_enabled_scripts(&self) -> Vec<crate::thread_script::ThreadScript> {
        let mut stmt = match self.conn.prepare(
            "SELECT id, thread_id, name, code, trigger, trigger_arg, enabled, created_at, updated_at
             FROM thread_scripts WHERE enabled != 0 ORDER BY thread_id ASC, id ASC",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        stmt.query_map([], |r| {
            let enabled: i64 = r.get(6).unwrap_or(1);
            Ok(crate::thread_script::ThreadScript {
                id: r.get(0).unwrap_or(0),
                thread_id: r.get(1).unwrap_or_default(),
                name: r.get(2).unwrap_or_default(),
                code: r.get(3).unwrap_or_default(),
                trigger: r.get(4).unwrap_or_default(),
                trigger_arg: r.get(5).unwrap_or_default(),
                enabled: enabled != 0,
                created_at: r.get(7).unwrap_or(0),
                updated_at: r.get(8).unwrap_or(0),
            })
        })
        .ok()
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
    }

    /// Thread có script enabled nào khớp event tin nhắn không (gate rẻ cho on_message).
    pub fn thread_has_message_scripts(&self, thread_id: &str) -> bool {
        if thread_id.is_empty() { return false; }
        let mut stmt = match self.conn.prepare(
            "SELECT trigger, trigger_arg FROM thread_scripts
             WHERE thread_id = ?1 AND enabled != 0",
        ) {
            Ok(s) => s,
            Err(_) => return false,
        };
        let rows: Vec<(String, String)> = stmt
            .query_map(params![thread_id], |r| {
                Ok((r.get(0).unwrap_or_default(), r.get(1).unwrap_or_default()))
            })
            .ok()
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default();
        rows.iter().any(|(t, a)| {
            matches!(
                crate::thread_script::parse_trigger(t, a),
                crate::thread_script::TriggerKind::OnMessage
                    | crate::thread_script::TriggerKind::OnKeyword(_)
            )
        })
    }


    /// Đọc 1 KV riêng của thread. Chưa có → `None`.
    pub fn thread_kv_get(&self, thread_id: &str, key: &str) -> Option<String> {
        if thread_id.is_empty() || key.is_empty() { return None; }
        self.conn
            .query_row(
                "SELECT value_json FROM thread_data WHERE thread_id = ?1 AND key = ?2",
                params![thread_id, key],
                |r| r.get::<_, String>(0),
            )
            .ok()
    }

    /// Ghi 1 KV riêng của thread (upsert).
    pub fn thread_kv_set(&mut self, thread_id: &str, key: &str, value_json: &str) -> Result<()> {
        if thread_id.is_empty() || key.is_empty() { return Ok(()); }
        let _ = Self::ensure_script_schema(&self.conn);
        let now = crate::login::unix_now();
        self.conn.execute(
            "INSERT INTO thread_data (thread_id, key, value_json, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(thread_id, key) DO UPDATE SET value_json = excluded.value_json,
                 updated_at = excluded.updated_at",
            params![thread_id, key, value_json, now],
        )?;
        Ok(())
    }

    /// Liệt kê key KV của 1 thread (A–Z).
    /// Bridge file mapping upsert.
    pub fn bridge_file_put(&mut self, f: &crate::tg_bridge::BridgeFile) -> Result<()> {
        let _ = Self::ensure_script_schema(&self.conn);
        self.conn.execute(
            "INSERT INTO bridge_files (msg_id, thread_id, path, tg_file_id, zalo_url, bytes, offset, done, last_access)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(msg_id) DO UPDATE SET path = excluded.path, tg_file_id = excluded.tg_file_id,
                 zalo_url = excluded.zalo_url, bytes = excluded.bytes, offset = excluded.offset,
                 done = excluded.done, last_access = excluded.last_access",
            rusqlite::params![f.msg_id, f.thread_id, f.path, f.tg_file_id, f.zalo_url, f.bytes as i64, f.offset as i64, if f.done {1} else {0}, f.last_access],
        )?;
        Ok(())
    }

    /// All bridge files (for quota LRU).
    pub fn bridge_files_all(&self) -> Result<Vec<crate::tg_bridge::BridgeFile>> {
        let _ = Self::ensure_script_schema(&self.conn);
        let mut stmt = self.conn.prepare(
            "SELECT msg_id, thread_id, path, tg_file_id, zalo_url, bytes, offset, done, last_access FROM bridge_files",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(crate::tg_bridge::BridgeFile {
                msg_id: row.get(0)?,
                thread_id: row.get(1)?,
                path: row.get(2)?,
                tg_file_id: row.get(3)?,
                zalo_url: row.get(4)?,
                bytes: row.get::<_, i64>(5).unwrap_or(0) as u64,
                offset: row.get::<_, i64>(6).unwrap_or(0) as u64,
                done: row.get::<_, i64>(7).unwrap_or(0) != 0,
                last_access: row.get(8)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(anyhow::Error::from)
    }

    /// Mark a TG message as bridge-originated (echo-guard).
    pub fn bridge_sent_put(&mut self, tg_key: &str, zalo_msg_id: &str) -> Result<()> {
        let _ = Self::ensure_script_schema(&self.conn);
        self.conn.execute(
            "INSERT OR REPLACE INTO bridge_sent (tg_key, zalo_msg_id, ts) VALUES (?1, ?2, ?3)",
            rusqlite::params![tg_key, zalo_msg_id, crate::login::unix_now()],
        )?;
        Ok(())
    }

    /// Delete one bridge mapping (file itself removed by caller).
    pub fn bridge_file_delete(&mut self, msg_id: &str) -> Result<()> {
        let _ = Self::ensure_script_schema(&self.conn);
        self.conn.execute("DELETE FROM bridge_files WHERE msg_id = ?1", rusqlite::params![msg_id])?;
        Ok(())
    }

    pub fn thread_kv_list(&self, thread_id: &str) -> Vec<String> {
        if thread_id.is_empty() { return Vec::new(); }
        let mut stmt = match self.conn.prepare(
            "SELECT key FROM thread_data WHERE thread_id = ?1 ORDER BY key ASC",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        stmt.query_map(params![thread_id], |r| r.get::<_, String>(0))
            .ok()
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    /// Ghi 1 dòng log chạy script; giữ tối đa 200 dòng/thread (xoá cũ nhất).
    pub fn push_script_log(&mut self, thread_id: &str, name: &str, level: &str, msg: &str) -> Result<()> {
        if thread_id.is_empty() { return Ok(()); }
        let _ = Self::ensure_script_schema(&self.conn);
        let now = crate::login::unix_now();
        let short: String = msg.chars().take(2000).collect();
        self.conn.execute(
            "INSERT INTO thread_script_logs (thread_id, name, level, msg, ts)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![thread_id, name, level, short, now],
        )?;
        self.conn.execute(
            "DELETE FROM thread_script_logs WHERE id NOT IN (
                 SELECT id FROM thread_script_logs WHERE thread_id = ?1 ORDER BY id DESC LIMIT 200
             ) AND thread_id = ?1",
            params![thread_id],
        )?;
        Ok(())
    }

    /// Đọc log chạy script của 1 thread (mới nhất trước, tối đa `limit`).
    pub fn list_script_logs(&self, thread_id: &str, limit: usize) -> Vec<crate::thread_script::ScriptLog> {
        if thread_id.is_empty() { return Vec::new(); }
        let lim = limit.clamp(1, 200) as i64;
        let mut stmt = match self.conn.prepare(
            "SELECT thread_id, name, level, msg, ts FROM thread_script_logs
             WHERE thread_id = ?1 ORDER BY id DESC LIMIT ?2",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        stmt.query_map(params![thread_id, lim], |r| {
            Ok(crate::thread_script::ScriptLog {
                thread_id: r.get(0).unwrap_or_default(),
                name: r.get(1).unwrap_or_default(),
                level: r.get(2).unwrap_or_default(),
                msg: r.get(3).unwrap_or_default(),
                ts: r.get(4).unwrap_or(0),
            })
        })
        .ok()
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
    }

    /// Xoá log của 1 thread (nút Xoá trong UI).
    pub fn clear_script_logs(&mut self, thread_id: &str) -> Result<()> {
        if thread_id.is_empty() { return Ok(()); }
        let _ = Self::ensure_script_schema(&self.conn);
        self.conn.execute(
            "DELETE FROM thread_script_logs WHERE thread_id = ?1",
            params![thread_id],
        )?;
        Ok(())
    }

    /// Đọc ghi chú của 1 nhóm. Chưa có → `""`.
    pub fn get_group_note(&self, thread_id: &str) -> String {
        if thread_id.is_empty() {
            return String::new();
        }
        self.conn
            .query_row(
                "SELECT note FROM group_notes WHERE thread_id = ?1",
                params![thread_id],
                |r| r.get::<_, String>(0),
            )
            .unwrap_or_default()
    }

    /// Lưu ghi chú của 1 nhóm (upsert, kèm mốc cập nhật giây).
    pub fn set_group_note(&mut self, thread_id: &str, note: &str, updated_at: i64) -> Result<()> {
        if thread_id.is_empty() {
            return Ok(());
        }
        self.conn.execute(
            "INSERT INTO group_notes (thread_id, note, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(thread_id) DO UPDATE SET note = excluded.note,
                 updated_at = excluded.updated_at",
            params![thread_id, note, updated_at],
        )?;
        Ok(())
    }

    // ── Saved items toàn cục (WaveA2) ─────────────────────────────
    /// Lưu tin (star = saved, không note). Trả `true` nếu thêm mới.
    pub fn save_message_item(&mut self, msg_id: &str, thread_id: &str, created_at: i64) -> Result<bool> {
        if msg_id.is_empty() { return Ok(false); }
        let rows = self.conn.execute(
            "INSERT OR IGNORE INTO saved_items (msg_id, thread_id, note, due_at, created_at)
             VALUES (?1, ?2, '', 0, ?3)",
            params![msg_id, thread_id, created_at],
        )?;
        Ok(rows > 0)
    }

    /// Bỏ lưu tin. Trả `true` nếu đã xoá.
    pub fn unsave_message_item(&mut self, msg_id: &str) -> Result<bool> {
        if msg_id.is_empty() { return Ok(false); }
        let rows = self.conn.execute("DELETE FROM saved_items WHERE msg_id = ?1", params![msg_id])?;
        Ok(rows > 0)
    }

    /// Ghi chú / hạn cho tin đã lưu. Tin chưa lưu → upsert luôn.
    pub fn set_saved_note_due(&mut self, msg_id: &str, thread_id: &str, note: &str, due_at: i64) -> Result<()> {
        if msg_id.is_empty() { return Ok(()); }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        self.conn.execute(
            "INSERT INTO saved_items (msg_id, thread_id, note, due_at, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(msg_id) DO UPDATE SET note = excluded.note, due_at = excluded.due_at,
                 thread_id = CASE WHEN excluded.thread_id != '' THEN excluded.thread_id ELSE saved_items.thread_id END",
            params![msg_id, thread_id, note, due_at, now],
        )?;
        Ok(())
    }

    /// Liệt kê tin đã lưu (mới lưu trước), kèm text/tên thread qua JOIN messages/threads.
    pub fn list_saved_items(&self) -> Vec<SavedItem> {
        let mut stmt = match self.conn.prepare(
            "SELECT s.msg_id, s.thread_id, s.note, s.due_at, s.created_at,
                    COALESCE(m.text, ''), COALESCE(m.sender_name, ''), COALESCE(m.ts, 0),
                    COALESCE(t.name, ''), COALESCE(t.is_group, 0)
             FROM saved_items s
             LEFT JOIN messages m ON m.msg_id = s.msg_id
             LEFT JOIN threads t ON t.thread_id = s.thread_id
             ORDER BY s.created_at DESC, s.msg_id DESC",
        ) { Ok(s) => s, Err(_) => return Vec::new() };
        stmt.query_map([], |r| {
            let is_group: i64 = r.get(9).unwrap_or(0);
            Ok(SavedItem {
                msg_id: r.get(0)?, thread_id: r.get(1)?, note: r.get(2)?,
                due_at: r.get(3)?, created_at: r.get(4)?,
                text: r.get(5)?, sender_name: r.get(6)?, ts: r.get(7)?,
                thread_name: r.get(8)?, is_group: is_group != 0,
            })
        }).ok().map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    /// Tin đã lưu tới hạn (`due_at > 0 && due_at <= now`).
    pub fn due_saved_items(&self, now_sec: i64) -> Vec<SavedItem> {
        self.list_saved_items().into_iter().filter(|s| s.due_at > 0 && s.due_at <= now_sec).collect()
    }

    /// Claim and clear due timestamps for past-due saved items (`due_at > 0 && due_at <= now_sec`)
    /// so each due reminder toasts at most once.
    pub fn claim_due_saved_items(&mut self, now_sec: i64) -> Vec<SavedItem> {
        let due = self.due_saved_items(now_sec);
        if !due.is_empty() {
            let _ = self.conn.execute(
                "UPDATE saved_items SET due_at = 0 WHERE due_at > 0 AND due_at <= ?1",
                params![now_sec],
            );
        }
        due
    }
    // ── Drafts + message reminders (WaveA1) ─────────────────────────
    /// Lấy nháp composer của 1 thread. DB thiếu bảng → `None` (không crash tick nền).
    pub fn get_draft(&self, thread_id: &str) -> Option<DraftEntry> {
        if thread_id.is_empty() {
            return None;
        }
        let mut stmt = self
            .conn
            .prepare("SELECT thread_id, text, reply_ref, updated_at FROM drafts WHERE thread_id = ?1")
            .ok()?;
        stmt.query_row(params![thread_id], |r| {
            Ok(DraftEntry {
                thread_id: r.get(0).unwrap_or_default(),
                text: r.get(1).unwrap_or_default(),
                reply_ref: r.get(2).unwrap_or_default(),
                updated_at: r.get(3).unwrap_or(0),
            })
        })
        .ok()
    }

    /// Lưu/đè nháp composer của 1 thread (text rỗng + không reply → xoá row).
    pub fn set_draft(&mut self, thread_id: &str, text: &str, reply_ref: &str, updated_at: i64) -> Result<()> {
        if thread_id.is_empty() {
            return Ok(());
        }
        let _ = Self::ensure_draft_reminder_schema(&self.conn);
        if text.trim().is_empty() && reply_ref.trim().is_empty() {
            let _ = self
                .conn
                .execute("DELETE FROM drafts WHERE thread_id = ?1", params![thread_id]);
            return Ok(());
        }
        self.conn.execute(
            "INSERT INTO drafts (thread_id, text, reply_ref, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(thread_id) DO UPDATE SET text = excluded.text,
                 reply_ref = excluded.reply_ref, updated_at = excluded.updated_at",
            params![thread_id, text, reply_ref, updated_at],
        )?;
        Ok(())
    }

    /// Xoá nháp của 1 thread (gửi xong).
    pub fn delete_draft(&mut self, thread_id: &str) -> Result<()> {
        if thread_id.is_empty() {
            return Ok(());
        }
        let _ = Self::ensure_draft_reminder_schema(&self.conn);
        let _ = self
            .conn
            .execute("DELETE FROM drafts WHERE thread_id = ?1", params![thread_id]);
        Ok(())
    }

    /// Liệt kê mọi thread đang có nháp (để vẽ badge "nháp" ở sidebar).
    pub fn list_draft_threads(&self) -> Vec<String> {
        let mut stmt = match self.conn.prepare(
            "SELECT thread_id FROM drafts WHERE TRIM(text) != '' OR TRIM(reply_ref) != ''",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        stmt.query_map([], |r| r.get::<_, String>(0))
            .ok()
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    /// Tạo 1 lần nhắc về tin nhắn. `due_at` phải > `now_sec`.
    pub fn add_reminder(
        &mut self,
        thread_id: &str,
        msg_id: &str,
        due_at: i64,
        text_preview: &str,
        now_sec: i64,
    ) -> Result<ReminderItem> {
        if thread_id.is_empty() || msg_id.is_empty() {
            anyhow::bail!("Thiếu thread_id/msg_id");
        }
        if due_at <= now_sec {
            anyhow::bail!("Thời điểm nhắc phải nằm trong tương lai");
        }
        let _ = Self::ensure_draft_reminder_schema(&self.conn);
        let preview: String = text_preview.chars().take(140).collect();
        self.conn.execute(
            "INSERT INTO message_reminders (thread_id, msg_id, due_at, text_preview, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![thread_id, msg_id, due_at, preview, now_sec],
        )?;
        Ok(ReminderItem {
            id: self.conn.last_insert_rowid(),
            thread_id: thread_id.to_string(),
            msg_id: msg_id.to_string(),
            due_at,
            text_preview: preview,
            created_at: now_sec,
        })
    }

    /// Liệt kê mọi reminder, tới hạn trước (QL list).
    pub fn list_reminders(&self) -> Vec<ReminderItem> {
        let mut stmt = match self.conn.prepare(
            "SELECT id, thread_id, msg_id, due_at, text_preview, created_at
             FROM message_reminders ORDER BY due_at ASC",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        stmt.query_map([], |r| {
            Ok(ReminderItem {
                id: r.get(0).unwrap_or(0),
                thread_id: r.get(1).unwrap_or_default(),
                msg_id: r.get(2).unwrap_or_default(),
                due_at: r.get(3).unwrap_or(0),
                text_preview: r.get(4).unwrap_or_default(),
                created_at: r.get(5).unwrap_or(0),
            })
        })
        .ok()
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
    }

    /// Claim + xoá atomically các reminder tới hạn (`due_at <= now`) để worker bắn toast đúng 1 lần.
    pub fn claim_due_reminders(&mut self, now_sec: i64) -> Vec<ReminderItem> {
        let mut stmt = match self.conn.prepare(
            "SELECT id, thread_id, msg_id, due_at, text_preview, created_at
             FROM message_reminders WHERE due_at > 0 AND due_at <= ?1 ORDER BY due_at ASC",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let due: Vec<ReminderItem> = stmt
            .query_map(params![now_sec], |r| {
                Ok(ReminderItem {
                    id: r.get(0).unwrap_or(0),
                    thread_id: r.get(1).unwrap_or_default(),
                    msg_id: r.get(2).unwrap_or_default(),
                    due_at: r.get(3).unwrap_or(0),
                    text_preview: r.get(4).unwrap_or_default(),
                    created_at: r.get(5).unwrap_or(0),
                })
            })
            .ok()
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default();
        if due.is_empty() {
            return due;
        }
        let ids: Vec<i64> = due.iter().map(|r| r.id).collect();
        let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let sql = format!("DELETE FROM message_reminders WHERE id IN ({placeholders})");
        let _ = self.conn.execute(
            &sql,
            rusqlite::params_from_iter(ids.iter()),
        );
        due
    }

    /// Xoá 1 reminder theo id. Trả `true` nếu có row bị xoá.
    pub fn delete_reminder(&mut self, id: i64) -> Result<bool> {
        let _ = Self::ensure_draft_reminder_schema(&self.conn);
        let rows = self
            .conn
            .execute("DELETE FROM message_reminders WHERE id = ?1", params![id])?;
        Ok(rows > 0)
    }

    // ── Search operators (WaveA2) ─────────────────────────────────
    /// Escape SQL `LIKE` metacharacters (`\` first, then `%` and `_`) for `ESCAPE '\'`.
    fn escape_sql_like(s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        for ch in s.chars() {
            match ch {
                '\\' => out.push_str("\\\\"),
                '%' => out.push_str("\\%"),
                '_' => out.push_str("\\_"),
                _ => out.push(ch),
            }
        }
        out
    }

    fn row_to_stored_message(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredMessage> {
        let is_outgoing_num: i64 = row.get(7)?;
        Ok(StoredMessage {
            msg_id: row.get(0)?,
            thread_id: row.get(1)?,
            sender_id: row.get(2).unwrap_or_default(),
            sender_name: row.get(3).unwrap_or_default(),
            text: row.get(4).unwrap_or_default(),
            msg_type: row.get(5).unwrap_or_default(),
            ts: row.get(6)?,
            is_outgoing: is_outgoing_num != 0,
            raw_json: row.get(8).unwrap_or_default(),
        })
    }

    fn row_str_col<'r>(row: &'r rusqlite::Row<'_>, idx: usize) -> &'r str {
        match row.get_ref(idx) {
            Ok(rusqlite::types::ValueRef::Text(bytes)) => std::str::from_utf8(bytes).unwrap_or(""),
            _ => "",
        }
    }

    /// Query SQLite messages với operators: from:, in:, has:link|file|image|voice,
    /// before:/after: (YYYY-MM-DD), is:starred|pinned, "cụm chính xác", #hashtag.
    pub fn search_messages_advanced(&self, query: &crate::store::SearchQuery, limit: usize) -> Result<Vec<StoredMessage>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let mut sql = String::from(
            "SELECT msg_id, thread_id, sender_id, sender_name, text, msg_type, ts, is_outgoing, raw_json FROM messages WHERE 1 = 1",
        );
        enum P { S(String), I(i64) }
        let mut args: Vec<P> = Vec::new();
        let like = |s: &str| format!("%{}%", Self::escape_sql_like(s));
        let mut rust_from: Option<String> = None;
        let mut rust_text_needles: Vec<String> = Vec::new();
        if let Some(f) = &query.from {
            if f.is_ascii() {
                sql.push_str(" AND (LOWER(sender_name) LIKE LOWER(?) ESCAPE '\\')");
                args.push(P::S(like(f)));
            } else {
                rust_from = Some(f.to_lowercase());
            }
        }
        if let Some(t) = &query.in_thread {
            sql.push_str(" AND thread_id = ?");
            args.push(P::S(t.clone()));
        }
        for h in &query.has {
            match h {
                crate::store::SearchHas::Link => sql.push_str(" AND (LOWER(text) LIKE 'http://%' ESCAPE '\\' OR LOWER(text) LIKE 'https://%' ESCAPE '\\' OR INSTR(LOWER(COALESCE(raw_json,'')), 'link_url') > 0)"),
                crate::store::SearchHas::File => sql.push_str(" AND (LOWER(text) LIKE '[tập tin%' ESCAPE '\\' OR LOWER(text) LIKE '[tep tin%' ESCAPE '\\' OR LOWER(COALESCE(msg_type,'')) LIKE '%file%')"),
                crate::store::SearchHas::Image => sql.push_str(" AND (LOWER(text) LIKE '[hình ảnh%' ESCAPE '\\' OR LOWER(text) LIKE '[hinh anh%' ESCAPE '\\' OR LOWER(COALESCE(msg_type,'')) LIKE '%photo%')"),
                crate::store::SearchHas::Voice => sql.push_str(" AND (LOWER(text) LIKE '[tin nhắn thoại%' ESCAPE '\\' OR LOWER(text) LIKE '%thoai%' ESCAPE '\\' OR LOWER(COALESCE(msg_type,'')) LIKE '%voice%')"),
            }
        }
        if let Some(b) = query.before_ms {
            sql.push_str(" AND ts < ?");
            args.push(P::I(b));
        }
        if let Some(a) = query.after_ms {
            sql.push_str(" AND ts > ?");
            args.push(P::I(a));
        }
        if query.is_starred {
            sql.push_str(" AND INSTR(COALESCE(raw_json,''), '\"is_starred\"') > 0");
        }
        if query.is_pinned {
            sql.push_str(" AND INSTR(COALESCE(raw_json,''), '\"is_pinned\"') > 0");
        }
        for ph in &query.phrases {
            if ph.is_ascii() {
                sql.push_str(" AND LOWER(text) LIKE LOWER(?) ESCAPE '\\'");
                args.push(P::S(like(ph)));
            } else {
                rust_text_needles.push(ph.to_lowercase());
            }
        }
        for tag in &query.hashtags {
            let needle = format!("#{tag}");
            if needle.is_ascii() {
                sql.push_str(" AND LOWER(text) LIKE LOWER(?) ESCAPE '\\'");
                args.push(P::S(like(&needle)));
            } else {
                rust_text_needles.push(needle.to_lowercase());
            }
        }
        for w in &query.words {
            if w.is_ascii() {
                sql.push_str(" AND LOWER(text) LIKE LOWER(?) ESCAPE '\\'");
                args.push(P::S(like(w)));
            } else {
                rust_text_needles.push(w.to_lowercase());
            }
        }
        let needs_unicode_filter = rust_from.is_some() || !rust_text_needles.is_empty();
        if needs_unicode_filter {
            sql.push_str(" ORDER BY ts DESC");
        } else {
            sql.push_str(" ORDER BY ts DESC LIMIT ?");
            args.push(P::I(limit.min(i64::MAX as usize) as i64));
        }
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(args.iter().map(|a| match a {
            P::S(s) => s as &dyn rusqlite::ToSql,
            P::I(i) => i as &dyn rusqlite::ToSql,
        })))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            if needs_unicode_filter {
                if let Some(ref f_lower) = rust_from {
                    let sender = Self::row_str_col(row, 3);
                    if !sender.to_lowercase().contains(f_lower.as_str()) {
                        continue;
                    }
                }
                if !rust_text_needles.is_empty() {
                    let text_lower = Self::row_str_col(row, 4).to_lowercase();
                    if !rust_text_needles.iter().all(|n| text_lower.contains(n.as_str())) {
                        continue;
                    }
                }
            }
            out.push(Self::row_to_stored_message(row)?);
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }

    /// Thêm từ khóa theo dõi cho 1 nhóm (chuẩn hoá trim + lowercase, bỏ trống).
    pub fn add_group_watch(&mut self, thread_id: &str, keyword: &str) -> Result<bool> {
        let kw = keyword.trim().to_lowercase();
        if thread_id.is_empty() || kw.is_empty() {
            return Ok(false);
        }
        let rows = self.conn.execute(
            "INSERT OR IGNORE INTO group_watch (thread_id, keyword) VALUES (?1, ?2)",
            params![thread_id, kw],
        )?;
        Ok(rows > 0)
    }

    /// Xoá 1 từ khóa theo dõi của nhóm (chuẩn hoá trim/lowercase như lúc thêm).
    pub fn remove_group_watch(&mut self, thread_id: &str, keyword: &str) -> Result<()> {
        if thread_id.is_empty() {
            return Ok(());
        }
        let kw = keyword.trim();
        if kw.is_empty() {
            return Ok(());
        }
        let norm = kw.to_lowercase();
        // Xoá khớp chính xác trước; sau đó xoá nốt biến thể chỉ khác chữ hoa/thường
        // hoặc khoảng trắng (DB cũ lưu trước khi chuẩn hoá).
        let _ = self.conn.execute(
            "DELETE FROM group_watch WHERE thread_id = ?1 AND (keyword = ?2 OR LOWER(TRIM(keyword)) = ?3)",
            params![thread_id, kw, norm],
        )?;
        Ok(())
    }

    /// Liệt kê từ khóa theo dõi của 1 nhóm (sắp xếp A–Z).
    pub fn list_group_watch(&self, thread_id: &str) -> Vec<String> {
        if thread_id.is_empty() {
            return Vec::new();
        }
        let mut stmt = match self
            .conn
            .prepare("SELECT keyword FROM group_watch WHERE thread_id = ?1 ORDER BY keyword ASC")
        {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        stmt.query_map(params![thread_id], |r| r.get::<_, String>(0))
            .ok()
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    /// Insert a message. Returns `true` if a new row was inserted, `false` if already existed.
    /// Expiry tombstones (`[Tin nhắn đã biến mất]`, empty raw_json) MUST overwrite the
    /// original row — otherwise the sweep re-persists expiry every 2s tick and a
    /// restart restores the original content from the stale row (gui.rs:1908).
    pub fn upsert_message(&mut self, msg: &StoredMessage) -> Result<bool> {
        let trimmed = msg.text.trim();
        let is_tombstone =
            msg.raw_json.is_empty() && trimmed == crate::chat::VANISH_EXPIRED_TEXT;
        let insert_raw_json = if is_tombstone {
            VANISH_TOMBSTONE_JSON
        } else {
            msg.raw_json.as_str()
        };
        let rows = self.conn.execute(
            "INSERT OR IGNORE INTO messages (msg_id, thread_id, sender_id, sender_name, text, msg_type, ts, is_outgoing, raw_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                msg.msg_id,
                msg.thread_id,
                msg.sender_id,
                msg.sender_name,
                msg.text,
                msg.msg_type,
                msg.ts,
                if msg.is_outgoing { 1 } else { 0 },
                insert_raw_json,
            ],
        )?;
        let is_incoming_undo = !is_tombstone
            && (trimmed == "[Tin nhắn đã thu hồi]"
                || msg.msg_type == "chat.undo"
                || msg.msg_type == "undo");
        if rows == 0 {
            if is_tombstone {
                let _ = self.conn.execute(
                    "UPDATE messages SET raw_json = ?1, msg_type = ?2, text = ?4 WHERE msg_id = ?3",
                    params![
                        VANISH_TOMBSTONE_JSON,
                        msg.msg_type,
                        msg.msg_id,
                        msg.text
                    ],
                );
            } else if is_incoming_undo {
                let _ = self.conn.execute(
                    "UPDATE messages
                     SET text = '[Tin nhắn đã thu hồi]', msg_type = 'chat.undo', raw_json = '{}'
                     WHERE msg_id = ?1
                       AND is_outgoing = 1
                       AND raw_json NOT LIKE '%\"vanished\":true%'",
                    params![msg.msg_id],
                );
                // Anti-recall: never overwrite saved original text, raw_json, or msg_type
                // with a `[Tin nhắn đã thu hồi]` / `chat.undo` payload; mark existing content.
                let _ = self.conn.execute(
                    "UPDATE messages
                     SET text = '[Đã thu hồi] ' || text
                     WHERE msg_id = ?1
                       AND is_outgoing = 0
                       AND TRIM(text) != ''
                       AND TRIM(text) != '[Tin nhắn đã thu hồi]'
                       AND TRIM(text) NOT LIKE '[Đã thu hồi]%'
                       AND raw_json NOT LIKE '%\"vanished\":true%'",
                    params![msg.msg_id],
                );
            } else if !msg.raw_json.is_empty() {
                let existing_raw = self
                    .conn
                    .query_row(
                        "SELECT raw_json FROM messages WHERE msg_id = ?1",
                        params![msg.msg_id],
                        |r| r.get::<_, String>(0),
                    )
                    .ok();
                let merged_raw = existing_raw
                    .as_deref()
                    .map(|ex| merge_stored_raw_json(ex, &msg.raw_json))
                    .unwrap_or_else(|| msg.raw_json.clone());
                let _ = self.conn.execute(
                    "UPDATE messages
                     SET raw_json = ?1,
                         msg_type = ?2,
                         text = CASE
                             WHEN TRIM(?4) LIKE '[Đã thu hồi]%' THEN
                                 CASE
                                     WHEN LENGTH(TRIM(?4)) > 14 THEN ?4
                                     WHEN TRIM(text) != '' AND TRIM(text) != '[Tin nhắn đã thu hồi]' AND TRIM(text) NOT LIKE '[Đã thu hồi]%'
                                         THEN '[Đã thu hồi] ' || text
                                     ELSE text
                                 END
                             WHEN TRIM(text) = '[Tin nhắn đã thu hồi]' AND TRIM(?4) != ''
                                 THEN '[Đã thu hồi] ' || ?4
                             WHEN TRIM(text) LIKE '[Đã thu hồi]%' AND LENGTH(TRIM(text)) > 14
                                 THEN text
                             WHEN TRIM(text) LIKE '[Đã thu hồi]%' AND TRIM(?4) != ''
                                 THEN '[Đã thu hồi] ' || ?4
                             WHEN TRIM(?4) != '' THEN ?4
                             ELSE text
                         END
                     WHERE msg_id = ?3
                       AND raw_json NOT LIKE '%\"vanished\":true%'",
                    params![merged_raw, msg.msg_type, msg.msg_id, msg.text],
                );
            } else if trimmed.starts_with("[Đã thu hồi]") {
                let _ = self.conn.execute(
                    "UPDATE messages
                     SET text = CASE
                         WHEN LENGTH(TRIM(?2)) > 14 THEN ?2
                         WHEN TRIM(text) != '' AND TRIM(text) != '[Tin nhắn đã thu hồi]' AND TRIM(text) NOT LIKE '[Đã thu hồi]%'
                             THEN '[Đã thu hồi] ' || text
                         ELSE text
                     END
                     WHERE msg_id = ?1
                       AND raw_json NOT LIKE '%\"vanished\":true%'",
                    params![msg.msg_id, msg.text],
                );
            }
        }
        Ok(rows > 0)
    }

    /// Delete a message from local SQLite store when user selects "Xóa chỉ ở phía tôi".
    pub fn delete_message(&mut self, thread_id: &str, msg_id: &str, ts: i64) -> Result<()> {
        if !msg_id.is_empty() {
            let _ = self
                .conn
                .execute("DELETE FROM messages WHERE msg_id = ?1", params![msg_id]);
        }
        if ts > 0 && !thread_id.is_empty() {
            let _ = self.conn.execute(
                "DELETE FROM messages WHERE thread_id = ?1 AND ts = ?2",
                params![thread_id, ts],
            );
        }
        Ok(())
    }

    pub fn mark_outgoing_recalled(&mut self, thread_id: &str, msg_id: &str, ts: i64) -> Result<()> {
        if !msg_id.is_empty() {
            let _ = self.conn.execute(
                "UPDATE messages SET text = '[Tin nhắn đã thu hồi]', msg_type = 'chat.undo', raw_json = '{}' WHERE msg_id = ?1",
                params![msg_id],
            );
        } else if ts > 0 && !thread_id.is_empty() {
            let _ = self.conn.execute(
                "UPDATE messages SET text = '[Tin nhắn đã thu hồi]', msg_type = 'chat.undo', raw_json = '{}' WHERE thread_id = ?1 AND ts = ?2",
                params![thread_id, ts],
            );
        }
        Ok(())
    }

    /// Delete an entire conversation and all its messages from local SQLite store (#24).
    pub fn delete_thread(&mut self, thread_id: &str) -> Result<()> {
        if thread_id.is_empty() {
            return Ok(());
        }
        self.conn.execute(
            "DELETE FROM messages WHERE thread_id = ?1",
            params![thread_id],
        )?;
        self.conn.execute(
            "DELETE FROM threads WHERE thread_id = ?1",
            params![thread_id],
        )?;
        // Group Workspace: thread mất thì ghi chú + từ khóa theo dõi cũng mất.
        let _ = self.conn.execute(
            "DELETE FROM group_notes WHERE thread_id = ?1",
            params![thread_id],
        );
        let _ = self.conn.execute(
            "DELETE FROM group_watch WHERE thread_id = ?1",
            params![thread_id],
        );
        Ok(())
    }

    /// Search messages across all threads by keyword (case-insensitive substring match) (#35).
    pub fn search_messages(&self, query: &str, limit: usize) -> Result<Vec<StoredMessage>> {
        let q = query.trim();
        if q.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        if q.is_ascii() {
            let pattern = format!("%{}%", Self::escape_sql_like(q));
            let mut stmt = self.conn.prepare(
                "SELECT msg_id, thread_id, sender_id, sender_name, text, msg_type, ts, is_outgoing, raw_json
                 FROM messages
                 WHERE LOWER(text) LIKE LOWER(?1) ESCAPE '\\'
                    OR LOWER(sender_name) LIKE LOWER(?1) ESCAPE '\\'
                 ORDER BY ts DESC
                 LIMIT ?2",
            )?;
            let rows = stmt.query_map(
                params![pattern, limit.min(i64::MAX as usize) as i64],
                Self::row_to_stored_message,
            )?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            return Ok(out);
        }
        let needle = q.to_lowercase();
        let mut stmt = self.conn.prepare(
            "SELECT msg_id, thread_id, sender_id, sender_name, text, msg_type, ts, is_outgoing, raw_json
             FROM messages
             ORDER BY ts DESC",
        )?;
        let mut rows = stmt.query([])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let matches_text = Self::row_str_col(row, 4).to_lowercase().contains(&needle);
            let matches_sender =
                !matches_text && Self::row_str_col(row, 3).to_lowercase().contains(&needle);
            if matches_text || matches_sender {
                out.push(Self::row_to_stored_message(row)?);
                if out.len() >= limit {
                    break;
                }
            }
        }
        Ok(out)
    }

    /// Search messages inside a single thread by case-insensitive keyword substring, newest-first.
    pub fn search_messages_in_thread(
        &self,
        thread_id: &str,
        keyword: &str,
        limit: usize,
    ) -> Result<Vec<StoredMessage>> {
        let q = keyword.trim();
        if thread_id.is_empty() || q.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        if q.is_ascii() {
            let pattern = format!("%{}%", Self::escape_sql_like(q));
            let mut stmt = self.conn.prepare(
                "SELECT msg_id, thread_id, sender_id, sender_name, text, msg_type, ts, is_outgoing, raw_json
                 FROM messages
                 WHERE thread_id = ?1
                   AND LOWER(text) LIKE LOWER(?2) ESCAPE '\\'
                 ORDER BY ts DESC
                 LIMIT ?3",
            )?;
            let rows = stmt.query_map(
                params![thread_id, pattern, limit.min(i64::MAX as usize) as i64],
                Self::row_to_stored_message,
            )?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            return Ok(out);
        }
        let needle = q.to_lowercase();
        let mut stmt = self.conn.prepare(
            "SELECT msg_id, thread_id, sender_id, sender_name, text, msg_type, ts, is_outgoing, raw_json
             FROM messages
             WHERE thread_id = ?1
             ORDER BY ts DESC",
        )?;
        let mut rows = stmt.query(params![thread_id])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            if Self::row_str_col(row, 4).to_lowercase().contains(&needle) {
                out.push(Self::row_to_stored_message(row)?);
                if out.len() >= limit {
                    break;
                }
            }
        }
        Ok(out)
    }

    /// Insert or update thread metadata. History-sync pages carry no vanish
    /// setting (`0/0`, like the existing read-point CASE below): preserve the
    /// stored vanish instead of clearing it, so the sweep keeps expiring
    /// messages. An explicit disable still clears via `upsert_thread_vanish`
    /// when the thread carries vanish columns from a user action (#376).
    /// Callers that only carry messages (history_sync, import) MUST pass
    /// `vanish_duration_sec = 0` + `vanish_from_user = false`.
    pub fn upsert_thread(&mut self, t: &StoredThread) -> Result<()> {
        self.upsert_thread_inner(t, false, false)
    }

    /// `upsert_thread` with an explicit-disable flag. Pass `true` only when
    /// the caller knows the user's vanish intent (RAM `Thread.vanish` snapshot
    /// from `persist_threads`, or the SetThreadVanish worker lane).
    pub fn upsert_thread_with_vanish_intent(
        &mut self,
        t: &StoredThread,
        vanish_from_user: bool,
    ) -> Result<()> {
        self.upsert_thread_inner(t, vanish_from_user, false)
    }

    fn upsert_thread_inner(
        &mut self,
        t: &StoredThread,
        vanish_from_user: bool,
        contact_name: bool,
    ) -> Result<()> {
        // History-only upsert: keep stored vanish columns (CASE mirrors the
        // read-point CASE). User-intent upsert: overwrite (incl. explicit 0/0 disable).
        let (vanish_dur, vanish_start) = if vanish_from_user {
            (t.vanish_duration_sec, t.vanish_started_at_sec)
        } else {
            // Sentinel: negative keeps the CASE on the stored value.
            (-1, -1)
        };
        self.conn.execute(
            "INSERT INTO threads (thread_id, name, is_group, last_ts, vanish_duration_sec, vanish_started_at_sec, last_read_msg_id, contact_name)
             VALUES (?1, ?2, ?3, ?4, CASE WHEN ?5 < 0 THEN 0 ELSE ?5 END, CASE WHEN ?6 < 0 THEN 0 ELSE ?6 END, ?7, ?8)
             ON CONFLICT(thread_id) DO UPDATE SET
                 name = CASE
                     WHEN excluded.contact_name != 0
                          AND excluded.name IS NOT NULL AND TRIM(excluded.name) != ''
                     THEN excluded.name
                     WHEN threads.contact_name != 0
                          AND threads.name IS NOT NULL AND TRIM(threads.name) != ''
                     THEN threads.name
                     WHEN excluded.name IS NOT NULL AND TRIM(excluded.name) != ''
                          AND TRIM(excluded.name) != excluded.thread_id
                          AND TRIM(excluded.name) != ('Người dùng ' || excluded.thread_id)
                          AND TRIM(excluded.name) != ('Nhóm ' || excluded.thread_id)
                          AND TRIM(excluded.name) != ('Nhóm ' || LTRIM(excluded.thread_id, 'gG_'))
                          AND NOT (excluded.name LIKE 'Người dùng %' AND TRIM(SUBSTR(excluded.name, length('Người dùng ') + 1)) GLOB '[0-9]*')
                          AND NOT (excluded.name LIKE 'Nhóm %' AND TRIM(SUBSTR(excluded.name, length('Nhóm ') + 1)) GLOB '[0-9]*')
                          AND NOT (excluded.name LIKE 'Hội thoại %' AND TRIM(SUBSTR(excluded.name, length('Hội thoại ') + 1)) GLOB '[0-9]*')
                          AND (
                              threads.name IS NULL OR TRIM(threads.name) = ''
                              OR TRIM(threads.name) = threads.thread_id
                              OR TRIM(threads.name) = ('Người dùng ' || threads.thread_id)
                              OR TRIM(threads.name) = ('Nhóm ' || threads.thread_id)
                              OR TRIM(threads.name) = ('Nhóm ' || LTRIM(threads.thread_id, 'gG_'))
                              OR (threads.name LIKE 'Người dùng %' AND TRIM(SUBSTR(threads.name, length('Người dùng ') + 1)) GLOB '[0-9]*')
                              OR (threads.name LIKE 'Nhóm %' AND TRIM(SUBSTR(threads.name, length('Nhóm ') + 1)) GLOB '[0-9]*')
                              OR (threads.name LIKE 'Hội thoại %' AND TRIM(SUBSTR(threads.name, length('Hội thoại ') + 1)) GLOB '[0-9]*')
                          )
                     THEN excluded.name
                     ELSE COALESCE(NULLIF(threads.name, ''), excluded.name)
                 END,
                 contact_name = CASE
                     WHEN excluded.contact_name != 0
                          AND excluded.name IS NOT NULL AND TRIM(excluded.name) != ''
                     THEN 1
                     ELSE threads.contact_name
                 END,
                 is_group = excluded.is_group,
                 last_ts = MAX(COALESCE(last_ts, 0), excluded.last_ts),
                 vanish_duration_sec = CASE
                     WHEN ?5 < 0 THEN threads.vanish_duration_sec
                     ELSE excluded.vanish_duration_sec
                 END,
                 vanish_started_at_sec = CASE
                     WHEN ?6 < 0 THEN threads.vanish_started_at_sec
                     ELSE excluded.vanish_started_at_sec
                 END,
                 last_read_msg_id = CASE
                     WHEN excluded.last_read_msg_id IS NOT NULL AND excluded.last_read_msg_id != ''
                     THEN excluded.last_read_msg_id
                     ELSE threads.last_read_msg_id
                 END",
            params![
                t.thread_id,
                t.name,
                if t.is_group { 1 } else { 0 },
                t.last_ts,
                vanish_dur,
                vanish_start,
                t.last_read_msg_id,
                if contact_name { 1i64 } else { 0i64 },
            ],
        )?;
        if vanish_from_user {
            self.upsert_thread_vanish(&t.thread_id, t.vanish_duration_sec, t.vanish_started_at_sec)?;
        }
        Ok(())
    }

    /// Lưu read-point (id tin cuối đã đọc) của 1 thread (#119). Upsert an toàn
    /// kể cả khi thread chưa có row.
    pub fn set_thread_read(&mut self, thread_id: &str, last_msg_id: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO threads (thread_id, last_read_msg_id)
             VALUES (?1, ?2)
             ON CONFLICT(thread_id) DO UPDATE SET last_read_msg_id = excluded.last_read_msg_id",
            params![thread_id, last_msg_id],
        )?;
        Ok(())
    }

    /// Lưu cấu hình vanish 1 thread vào bảng phụ `thread_vanish` (persist + load restart).
    pub fn upsert_thread_vanish(
        &mut self,
        thread_id: &str,
        duration_sec: i64,
        started_at_sec: i64,
    ) -> Result<()> {
        if thread_id.is_empty() {
            return Ok(());
        }
        if duration_sec > 0 {
            self.conn.execute(
                "INSERT INTO thread_vanish (thread_id, duration_sec, started_at_sec)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(thread_id) DO UPDATE SET duration_sec = excluded.duration_sec,
                     started_at_sec = excluded.started_at_sec",
                params![thread_id, duration_sec, started_at_sec],
            )?;
        } else {
            let _ = self.conn.execute(
                "DELETE FROM thread_vanish WHERE thread_id = ?1",
                params![thread_id],
            );
        }
        Ok(())
    }

    /// Đọc cấu hình vanish 1 thread. `None` = tắt.
    pub fn load_thread_vanish(&self, thread_id: &str) -> Option<(i64, i64)> {
        self.conn
            .query_row(
                "SELECT duration_sec, started_at_sec FROM thread_vanish WHERE thread_id = ?1",
                params![thread_id],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )
            .ok()
            .filter(|(d, _)| *d > 0)
    }
    /// Id of the oldest stored server message in a thread, where a history sync resumes from.
    /// Local ids (`out_*`, `{thread}_{ts}`) and `"0"` are skipped: the server rejects them as cursors.
    pub fn oldest_msg_id(&self, thread_id: &str) -> Option<String> {
        self.conn
            .query_row(
                "SELECT msg_id FROM messages
                 WHERE thread_id = ?1 AND msg_id <> '' AND msg_id <> '0' AND msg_id NOT GLOB '*[^0-9]*'
                 ORDER BY ts ASC LIMIT 1",
                params![thread_id],
                |row| row.get::<_, String>(0),
            )
            .ok()
            .filter(|id| crate::history_sync::is_server_msg_id(id))
    }

    /// Retrieve the newest `limit` messages for a thread, ordered by timestamp ascending.
    pub fn messages_for(&self, thread_id: &str, limit: usize) -> Result<Vec<StoredMessage>> {
        let mut stmt = self.conn.prepare(
            // Newest `limit` rows, returned oldest-first. `ORDER BY ts ASC LIMIT` handed back the
            // *oldest* rows, so a thread longer than the limit reopened on stale messages.
            "SELECT msg_id, thread_id, sender_id, sender_name, text, msg_type, ts, is_outgoing, raw_json
             FROM (
                 SELECT msg_id, thread_id, sender_id, sender_name, text, msg_type, ts, is_outgoing, raw_json
                 FROM messages
                 WHERE thread_id = ?1
                 ORDER BY ts DESC
                 LIMIT ?2
             ) ORDER BY ts ASC",
        )?;

        let rows = stmt.query_map(params![thread_id, limit as i64], |row| {
            let is_outgoing_num: i64 = row.get(7)?;
            Ok(StoredMessage {
                msg_id: row.get(0)?,
                thread_id: row.get(1)?,
                sender_id: row.get(2).unwrap_or_default(),
                sender_name: row.get(3).unwrap_or_default(),
                text: row.get(4).unwrap_or_default(),
                msg_type: row.get(5).unwrap_or_default(),
                ts: row.get(6)?,
                is_outgoing: is_outgoing_num != 0,
                raw_json: row.get(8).unwrap_or_default(),
            })
        })?;

        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        Ok(list)
    }

    /// Retrieve the newest `limit` messages for `thread_id` in ascending `ts` order.
    pub fn recent_messages_for(&self, thread_id: &str, limit: usize) -> Result<Vec<StoredMessage>> {
        if thread_id.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare(
            "SELECT msg_id, thread_id, sender_id, sender_name, text, msg_type, ts, is_outgoing, raw_json
             FROM messages
             WHERE thread_id = ?1
             ORDER BY ts DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(
            params![thread_id, limit.min(i64::MAX as usize) as i64],
            Self::row_to_stored_message,
        )?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        out.reverse();
        Ok(out)
    }

    /// Đếm toàn bộ tin đã lưu của 1 thread (không cap) — dùng cho thống kê nhóm.
    /// Bảng `messages` thiếu (DB cũ) → `Ok(0)` thay vì lỗi.
    pub fn count_messages(&self, thread_id: &str) -> Result<usize> {
        if thread_id.is_empty() {
            return Ok(0);
        }
        let n: i64 = match self.conn.query_row(
            "SELECT COUNT(*) FROM messages WHERE thread_id = ?1",
            params![thread_id],
            |r| r.get(0),
        ) {
            Ok(n) => n,
            Err(_) => return Ok(0),
        };
        Ok(n.max(0) as usize)
    }

    /// Đọc toàn bộ lịch sử đã lưu của 1 thread (cũ → mới, không cap).
    /// Thread rất dài có thể nặng RAM — caller (stats) chỉ gọi khi cần số toàn DB.
    pub fn messages_for_all(&self, thread_id: &str) -> Result<Vec<StoredMessage>> {
        if thread_id.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = match self.conn.prepare(
            "SELECT msg_id, thread_id, sender_id, sender_name, text, msg_type, ts, is_outgoing, raw_json
             FROM messages
             WHERE thread_id = ?1
             ORDER BY ts ASC",
        ) {
            Ok(s) => s,
            Err(_) => return Ok(Vec::new()),
        };
        let rows = stmt.query_map(params![thread_id], |row| {
            let is_outgoing_num: i64 = row.get(7)?;
            Ok(StoredMessage {
                msg_id: row.get(0)?,
                thread_id: row.get(1)?,
                sender_id: row.get(2).unwrap_or_default(),
                sender_name: row.get(3).unwrap_or_default(),
                text: row.get(4).unwrap_or_default(),
                msg_type: row.get(5).unwrap_or_default(),
                ts: row.get(6)?,
                is_outgoing: is_outgoing_num != 0,
                raw_json: row.get(8).unwrap_or_default(),
            })
        })?;
        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        Ok(list)
    }

    /// Retrieve all persisted thread metadata ordered by `last_ts` descending.
    pub fn all_threads(&self) -> Result<Vec<StoredThread>> {
        Ok(self
            .all_threads_with_contact_flag()?
            .into_iter()
            .map(|(st, _)| st)
            .collect())
    }

    fn thread_select_columns(&self) -> (&'static str, &'static str, &'static str) {
        // Vanish, read-point, and contact-name columns were added in later migrations;
        // check `PRAGMA table_info(threads)` so pre-migration DBs remain readable.
        let cols: Vec<String> = self
            .conn
            .prepare("PRAGMA table_info(threads)")
            .ok()
            .and_then(|mut s| {
                s.query_map([], |r| r.get::<_, String>(1))
                    .ok()
                    .map(|rows| rows.flatten().collect::<Vec<_>>())
            })
            .unwrap_or_default();
        let has_vcols = cols.iter().any(|c| c == "vanish_duration_sec")
            && cols.iter().any(|c| c == "vanish_started_at_sec");
        let has_read_col = cols.iter().any(|c| c == "last_read_msg_id");
        let has_contact_col = cols.iter().any(|c| c == "contact_name");
        let v_select = if has_vcols {
            "vanish_duration_sec, vanish_started_at_sec"
        } else {
            "0, 0"
        };
        let r_select = if has_read_col {
            "last_read_msg_id"
        } else {
            "''"
        };
        let c_select = if has_contact_col { "contact_name" } else { "0" };
        (v_select, r_select, c_select)
    }

    fn row_to_stored_thread(row: &rusqlite::Row<'_>) -> rusqlite::Result<(StoredThread, bool)> {
        let is_group_num: i64 = row.get(2).unwrap_or(0);
        let contact_num: i64 = row.get(7).unwrap_or(0);
        Ok((
            StoredThread {
                thread_id: row.get(0)?,
                name: row.get(1).unwrap_or_default(),
                is_group: is_group_num != 0,
                last_ts: row.get(3).unwrap_or(0),
                vanish_duration_sec: row.get(4).unwrap_or(0),
                vanish_started_at_sec: row.get(5).unwrap_or(0),
                last_read_msg_id: row.get(6).unwrap_or_default(),
            },
            contact_num != 0,
        ))
    }

    fn all_threads_with_contact_flag(&self) -> Result<Vec<(StoredThread, bool)>> {
        let (v_select, r_select, c_select) = self.thread_select_columns();
        let sql = format!(
            "SELECT thread_id, name, is_group, last_ts, {v_select}, {r_select}, {c_select}
             FROM threads
             ORDER BY last_ts DESC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], Self::row_to_stored_thread)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    fn thread_with_contact_flag(&self, thread_id: &str) -> Result<Option<(StoredThread, bool)>> {
        if thread_id.is_empty() || thread_id == "0" {
            return Ok(None);
        }
        let (v_select, r_select, c_select) = self.thread_select_columns();
        let sql = format!(
            "SELECT thread_id, name, is_group, last_ts, {v_select}, {r_select}, {c_select}
             FROM threads
             WHERE thread_id = ?1
             LIMIT 1"
        );
        match self
            .conn
            .query_row(&sql, params![thread_id], Self::row_to_stored_thread)
        {
            Ok(row) => Ok(Some(row)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Hydrate `threads` with persisted threads and message history from SQLite.
    /// Returns the total number of messages loaded into `threads`.
    pub fn hydrate_threads(
        &self,
        threads: &mut Vec<Thread>,
        limit_per_thread: usize,
    ) -> Result<usize> {
        crate::chat::deduplicate_threads(threads, None);

        let stored_threads = self.all_threads_with_contact_flag().unwrap_or_default();
        for (st, st_contact_name) in stored_threads {
            if st.thread_id.is_empty() || st.thread_id == "0" {
                continue;
            }
            if let Some(existing) = threads.iter_mut().find(|t| t.id == st.thread_id) {
                if !st.name.trim().is_empty() {
                    if st_contact_name {
                        crate::chat::adopt_thread_name(existing, st.name.clone(), true);
                    } else if !existing.presentation.contact_name
                        && !crate::chat::is_placeholder_thread_name(&st.name, &st.thread_id)
                        && (existing.name.trim().is_empty()
                            || crate::chat::is_placeholder_thread_name(&existing.name, &existing.id)
                            || crate::chat::is_generic_thread_name(&existing.name))
                    {
                        existing.name = st.name.clone();
                    }
                }
                existing.is_group = existing.is_group || st.is_group;
                apply_stored_vanish(existing, &st, self);
                // Khôi phục read-point đã lưu (#119, #565): chỉ tiến, không lùi.
                // SQLite có thể giữ 100 trong khi RAM đã 200 (đọc tiếp sau hydrate):
                // gán thẳng sẽ đếm lại tin 150 thành unread.
                merge_stored_read_point(&mut existing.unread, &st.last_read_msg_id);
            } else if !st.is_group
                && (st.thread_id.starts_with("send2me_") || st.name == "Cloud của tôi (Lưu trữ)")
                && threads
                    .iter()
                    .any(|t| crate::chat::is_cloud_thread(t, ""))
            {
                if let Some(live_id) = threads
                    .iter()
                    .find(|t| crate::chat::is_cloud_thread(t, ""))
                    .map(|t| t.id.clone())
                {
                    let _ = self.conn.execute(
                        "UPDATE messages SET thread_id = ?1 WHERE thread_id = ?2",
                        params![live_id, st.thread_id],
                    );
                    let _ = self.conn.execute(
                        "DELETE FROM threads WHERE thread_id = ?1",
                        params![st.thread_id],
                    );
                }
            } else {
                let mut unread = crate::unread::UnreadState::default();
                if !st.last_read_msg_id.is_empty() {
                    unread.last_seen_id = Some(st.last_read_msg_id.clone());
                }
                let is_placeholder =
                    crate::chat::is_placeholder_thread_name(&st.name, &st.thread_id);
                threads.push(Thread {
                    presentation: crate::chat::SidebarPresentation {
                        contact_name: st_contact_name,
                        is_cloud: st.thread_id.starts_with("send2me_"),
                        ..Default::default()
                    },
                    unread,
                    id: st.thread_id.clone(),
                    name: if st.name.trim().is_empty() || (!st_contact_name && is_placeholder) {
                        if st.is_group {
                            format!("Nhóm {}", st.thread_id)
                        } else {
                            format!("Người dùng {}", st.thread_id)
                        }
                    } else {
                        st.name.clone()
                    },
                    preview: String::new(),
                    time: String::new(),
                    avatar: None,
                    is_group: st.is_group,
                    messages: Vec::new(),
                    vanish: vanish_from_stored(&st, self),
                });
            }
        }

        // Primary-key lookups for the messages actually in memory. This used to load every
        // (msg_id, thread_id) row in the database into a HashMap on each call. One transaction
        // around them: in autocommit every SELECT takes and drops the file lock, ~50 µs on
        // Windows, which made 62k lookups cost 3 s.
        let tx = self.conn.unchecked_transaction()?;
        let mut owner_of = self
            .conn
            .prepare("SELECT thread_id FROM messages WHERE msg_id = ?1")?;

        let mut loaded_count = 0;
        for t in threads.iter_mut() {
            let (_, added) = self.hydrate_thread_messages(t, limit_per_thread, &mut owner_of)?;
            loaded_count += added;
        }
        drop(owner_of);
        tx.commit()?;
        crate::chat::deduplicate_threads(threads, None);
        Ok(loaded_count)
    }

    /// Hydrate a single thread from SQLite without scanning other threads in the database.
    ///
    /// Restores persisted thread metadata (name, group flag, vanish timer, read-point) and loads
    /// up to `limit` newest messages into `thread`. Returns the raw number of SQLite message rows
    /// returned by the query before in-memory deduplication, so callers can detect local exhaustion
    /// via `raw_rows < limit` even when RAM dedup merges near-duplicate entries.
    ///
    /// # Errors
    /// Returns an error if SQLite queries or the read transaction fail.
    pub fn hydrate_single_thread(&self, thread: &mut Thread, limit: usize) -> Result<usize> {
        if let Some((st, st_contact_name)) = self.thread_with_contact_flag(&thread.id)? {
            if !st.name.trim().is_empty() {
                if st_contact_name {
                    crate::chat::adopt_thread_name(thread, st.name.clone(), true);
                } else if !thread.presentation.contact_name
                    && !crate::chat::is_placeholder_thread_name(&st.name, &st.thread_id)
                    && (thread.name.trim().is_empty()
                        || crate::chat::is_placeholder_thread_name(&thread.name, &thread.id)
                        || crate::chat::is_generic_thread_name(&thread.name))
                {
                    thread.name = st.name.clone();
                }
            }
            thread.is_group = thread.is_group || st.is_group;
            apply_stored_vanish(thread, &st, self);
            merge_stored_read_point(&mut thread.unread, &st.last_read_msg_id);
        }

        let tx = self.conn.unchecked_transaction()?;
        let mut owner_of = self
            .conn
            .prepare("SELECT thread_id FROM messages WHERE msg_id = ?1")?;
        let (raw_rows, _) = self.hydrate_thread_messages(thread, limit, &mut owner_of)?;
        drop(owner_of);
        tx.commit()?;
        Ok(raw_rows)
    }

    fn hydrate_thread_messages(
        &self,
        t: &mut Thread,
        limit_per_thread: usize,
        owner_of: &mut rusqlite::Statement<'_>,
    ) -> Result<(usize, usize)> {
        let mut loaded_count = 0;
        let before = t.messages.len();
        let tid = t.id.clone();
        t.messages.retain(|m| {
            owner_of
                .query_row(params![m.id], |r| r.get::<_, String>(0))
                .map_or(true, |owner| owner == tid)
        });
        if t.messages.len() != before && t.messages.is_empty() {
            t.preview.clear();
            t.time.clear();
            let _ = self.conn.execute(
                "UPDATE threads SET last_ts = 0 WHERE thread_id = ?1",
                params![t.id],
            );
        }
        let saved_msgs = self.messages_for(&t.id, limit_per_thread)?;
        let raw_rows = saved_msgs.len();
        for sm in saved_msgs {
                let time = if sm.ts > 0 {
                    crate::clock::message_time(sm.ts)
                } else {
                    crate::ui::clock()
                };
                let mut sticker_id = None;
                let mut sticker_cate_id = None;
                let mut sticker_type = None;
                let mut reply_to_id = None;
                let mut reply_to_sender = None;
                let mut reply_to_text = None;
                let mut reply_to_thumb = None;
                let mut reactions = Vec::new();
                let mut reaction_summaries = Vec::new();
                let mut is_pinned = false;
                let mut is_starred = false;
                let mut is_edited = false;
                let mut raw_had_device_img = false;
                let mut link_url = None;
                let mut link_title = None;
                let mut link_desc = None;
                let mut link_thumb = None;
                let mut photo_original_url = None;
                let mut link_src = None;
                let mut oa_card: Option<crate::chat::OaRichCard> = None;
                let mut media_group: Option<crate::chat::MediaGroupLayout> = None;
                let mut media_size: Option<[u32; 2]> = None;
                let mut file_size: Option<u64> = None;
                let mut local_path: Option<String> = None;
                let mut mentions_val: Option<serde_json::Value> = None;
                let mut resolved_mention_uids: std::collections::BTreeMap<String, String> =
                    std::collections::BTreeMap::new();
                if !sm.raw_json.is_empty() {
                    // Expiry tombstone (`{"vanished":true}`): authoritative —
                    // keep the tombstone text, restore NO metadata, and never
                    // let stored links resurrect expired content (#1908).
                    let is_tombstone = sm.raw_json.trim() == VANISH_TOMBSTONE_JSON
                        || serde_json::from_str::<serde_json::Value>(&sm.raw_json)
                            .ok()
                            .and_then(|v| v.get("vanished").and_then(|b| b.as_bool()))
                            .unwrap_or(false);
                    if is_tombstone {
                        let cm = ChatMessage {
                            id: sm.msg_id,
                            sender: if !sm.sender_name.is_empty() {
                                sm.sender_name
                            } else {
                                sm.sender_id
                            },
                            text: sm.text,
                            time: if sm.ts > 0 {
                                crate::clock::message_time(sm.ts)
                            } else {
                                crate::ui::clock()
                            },
                            is_outgoing: sm.is_outgoing,
                            ts: sm.ts,
                            ..Default::default()
                        };
                        if let Some(existing) = t.messages.iter_mut().find(|existing| {
                            (!existing.id.is_empty() && existing.id == cm.id)
                                || (existing.text == cm.text
                                    && existing.is_outgoing == cm.is_outgoing
                                    && (existing.ts == cm.ts
                                        || (existing.ts != 0
                                            && cm.ts != 0
                                            && (existing.ts - cm.ts).abs() < 5000)))
                        }) {
                            existing.text = cm.text.clone();
                            existing.translation = None;
                            existing.link_url = None;
                            existing.link_title = None;
                            existing.link_desc = None;
                            existing.link_thumb = None;
                            existing.photo_original_url = None;
                            existing.link_src = None;
                            existing.oa_card = None;
                            existing.media_group = None;
                            existing.media_size = None;
                            existing.file_size = None;
                            existing.local_path = None;
                            existing.sticker_id = None;
                            existing.sticker_cate_id = None;
                            existing.sticker_type = None;
                        } else {
                            t.messages.push(cm);
                            loaded_count += 1;
                        }
                        continue;
                    }
                    if let Ok(val) = serde_json::from_str::<serde_json::Value>(&sm.raw_json) {
                        sticker_id = val
                            .get("stickerId")
                            .or_else(|| val.get("id"))
                            .and_then(|v| v.as_u64());
                        sticker_cate_id = val
                            .get("cateId")
                            .or_else(|| val.get("catId"))
                            .and_then(|v| v.as_u64());
                        sticker_type = val.get("type").and_then(|v| v.as_u64()).map(|n| n as u32);
                        reply_to_id = val
                            .get("reply_to_id")
                            .and_then(|v| v.as_str())
                            .map(str::to_string);
                        reply_to_sender = val
                            .get("reply_to_sender")
                            .and_then(|v| v.as_str())
                            .map(str::to_string);
                        reply_to_text = val
                            .get("reply_to_text")
                            .and_then(|v| v.as_str())
                            .map(str::to_string);
                        reply_to_thumb = val
                            .get("reply_to_thumb")
                            .and_then(|v| v.as_str())
                            .map(str::to_string);
                        if let Some(arr) = val.get("reactions").and_then(|v| v.as_array()) {
                            reactions = arr
                                .iter()
                                .filter_map(|v| v.as_str().map(str::to_string))
                                .collect();
                        }
                        if let Some(sums) = val.get("reaction_summaries") {
                            if let Ok(parsed_sums) = serde_json::from_value::<
                                Vec<crate::reactions::ReactionSummary>,
                            >(sums.clone())
                            {
                                reaction_summaries = parsed_sums;
                            }
                        }
                        if reaction_summaries.is_empty() && !reactions.is_empty() {
                            reaction_summaries = reactions
                                .iter()
                                .map(|e| crate::reactions::ReactionSummary {
                                    emoji: e.clone(),
                                    count: 1,
                                    ..Default::default()
                                })
                                .collect();
                        }
                        is_pinned = val
                            .get("is_pinned")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        is_starred = val
                            .get("is_starred")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        is_edited = val
                            .get("is_edited")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        raw_had_device_img = val
                            .get("link_url")
                            .and_then(|v| v.as_str())
                            .is_some_and(crate::chat::is_device_local_image_uri)
                            || val
                                .get("link_thumb")
                                .and_then(|v| v.as_str())
                                .is_some_and(crate::chat::is_device_local_image_uri);
                        link_url = val
                            .get("link_url")
                            .and_then(|v| v.as_str())
                            .filter(|s| !crate::chat::is_device_local_media_uri(s))
                            .map(str::to_string);
                        link_title = val
                            .get("link_title")
                            .and_then(|v| v.as_str())
                            .map(str::to_string);
                        link_desc = val
                            .get("link_desc")
                            .and_then(|v| v.as_str())
                            .map(str::to_string);
                        link_thumb = val
                            .get("link_thumb")
                            .and_then(|v| v.as_str())
                            .filter(|s| !crate::chat::is_device_local_media_uri(s))
                            .map(str::to_string);
                        photo_original_url = val
                            .get("photo_original_url")
                            .and_then(|v| v.as_str())
                            .filter(|s| !crate::chat::is_device_local_media_uri(s))
                            .map(str::to_string);
                        link_src = val
                            .get("link_src")
                            .and_then(|v| v.as_str())
                            .map(str::to_string);
                        oa_card = val
                            .get("oa_card")
                            .and_then(|v| serde_json::from_value(v.clone()).ok());
                        media_group = val
                            .get("media_group")
                            .and_then(|v| serde_json::from_value(v.clone()).ok());
                        media_size = val
                            .get("media_size")
                            .and_then(|v| serde_json::from_value(v.clone()).ok());
                        file_size = val.get("file_size").and_then(|v| {
                            v.as_u64()
                                .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
                        });
                        local_path = val
                            .get("local_path")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.trim().is_empty())
                            .map(str::to_string);
                        mentions_val = val
                            .get("mentions")
                            .or_else(|| val.pointer("/meta/mentionsList"))
                            .cloned();
                        if let Some(rmap) = val.get("resolved_mention_uids") {
                            if let Ok(parsed) = serde_json::from_value::<
                                std::collections::BTreeMap<String, String>,
                            >(rmap.clone())
                            {
                                resolved_mention_uids = parsed;
                            }
                        }
                    }
                }
                let is_video_url = link_url.as_deref().is_some_and(|u| {
                    let l = u.to_ascii_lowercase();
                    l.contains("video-")
                        || l.contains(".dlmd.me")
                        || l.contains("/video/")
                        || l.ends_with(".mp4")
                });
                let mut final_text = sm.text;
                let parsed_kind = crate::message_model::MessageKind::from_wire_name(&sm.msg_type);
                let mut final_kind = if parsed_kind == crate::message_model::MessageKind::Unknown {
                    crate::message_model::MessageKind::Text
                } else {
                    parsed_kind
                };
                if raw_had_device_img || crate::chat::is_device_local_image_uri(&final_text) {
                    final_kind = crate::message_model::MessageKind::Photo;
                    if link_src.is_none() {
                        link_src = Some("Hình ảnh Zalo".to_string());
                    }
                    if crate::chat::is_device_local_media_uri(&final_text) {
                        final_text = if final_text.trim_start().starts_with("[Đã thu hồi]") {
                            "[Đã thu hồi] [Hình ảnh]".to_string()
                        } else {
                            "[Hình ảnh]".to_string()
                        };
                    }
                }
                if sm.msg_type == "chat.ecall"
                    || link_title.as_deref() == Some("sendBubbleMessage")
                {
                    if !final_text.trim_start().starts_with("📞")
                        && !final_text.trim_start().starts_with("📹")
                        && !final_text.trim_start().starts_with("Cuộc gọi")
                    {
                        let (call_txt, _, _) = crate::history_sync::format_sync_v2_call_text(
                            &final_text,
                            None,
                            None,
                            link_desc.as_deref(),
                            sm.is_outgoing,
                        );
                        final_text = call_txt;
                    }
                    if link_title.as_deref() == Some("sendBubbleMessage") {
                        link_title = None;
                        link_desc = None;
                    }
                } else if is_video_url || link_src.as_deref() == Some("Video Zalo") {
                    link_src = Some("Video Zalo".to_string());
                    link_title = Some("Video".to_string());
                    final_kind = crate::message_model::MessageKind::Video;
                    if final_text.starts_with("[Tập tin]")
                        || (final_text.len() > 20 && !final_text.contains(' '))
                    {
                        final_text = "[Video]".to_string();
                    }
                } else if oa_card.is_none()
                    && (final_kind == crate::message_model::MessageKind::File
                        || link_src.as_deref() == Some("Tập tin Zalo")
                        || (final_kind == crate::message_model::MessageKind::Text
                            && crate::chat::is_file_prefix_text(&final_text)))
                {
                    final_kind = crate::message_model::MessageKind::File;
                    if link_src.is_none() {
                        link_src = Some("Tập tin Zalo".to_string());
                    }
                    if link_title.is_none()
                        || link_title
                            .as_deref()
                            .is_some_and(crate::chat::is_file_prefix_text)
                    {
                        let resolved = crate::chat::resolve_attachment_file_name(
                            link_title.as_deref(),
                            &final_text,
                            link_url.as_deref().unwrap_or_default(),
                        );
                        if resolved != "tap_tin_zalo" {
                            link_title = Some(resolved);
                        }
                    }
                } else if oa_card.is_none()
                    && (final_kind == crate::message_model::MessageKind::Photo
                        || link_src.as_deref() == Some("Hình ảnh Zalo")
                        || (final_kind == crate::message_model::MessageKind::Text
                            && crate::chat::is_photo_prefix_text(&final_text)
                            && !crate::chat::is_file_prefix_text(&final_text)))
                {
                    final_kind = crate::message_model::MessageKind::Photo;
                    if link_src.is_none() {
                        link_src = Some("Hình ảnh Zalo".to_string());
                    }
                    if link_url.is_none() && link_thumb.is_some() {
                        link_url = link_thumb.clone();
                    }
                    if link_thumb.is_none() && link_url.is_some() {
                        link_thumb = link_url.clone();
                    }
                }
                let mut wire_ref = crate::message_model::WireMessageRef::default();
                if let Some(mv) = mentions_val {
                    wire_ref.fields.insert("mentions".into(), mv);
                }
                let cm = ChatMessage {
                    id: sm.msg_id,
                    wire_ref,
                    sender: if !sm.sender_name.is_empty() {
                        sm.sender_name
                    } else {
                        sm.sender_id
                    },
                    text: final_text,
                    time,
                    is_outgoing: sm.is_outgoing,
                    ts: sm.ts,
                    delivery: if sm.is_outgoing {
                        crate::message_model::DeliveryState::ServerAccepted
                    } else {
                        crate::message_model::DeliveryState::Unknown
                    },
                    kind: final_kind,
                    sticker_id,
                    sticker_cate_id,
                    sticker_type,
                    reply_to_id,
                    reply_to_sender,
                    reply_to_text,
                    reply_to_thumb,
                    reactions,
                    reaction_summaries,
                    is_pinned,
                    is_starred,
                    edited: is_edited,
                    link_url,
                    link_title,
                    link_desc,
                    link_thumb,
                    photo_original_url,
                    link_src,
                    oa_card,
                    media_group,
                    media_size,
                    file_size,
                    local_path,
                    resolved_mention_uids,

                    ..Default::default()
                };
                if let Some(existing) = t.messages.iter_mut().find(|existing| {
                    (!existing.id.is_empty() && existing.id == cm.id)
                        || (existing.text == cm.text
                            && existing.is_outgoing == cm.is_outgoing
                            && (existing.ts == cm.ts
                                || (existing.ts != 0
                                    && cm.ts != 0
                                    && (existing.ts - cm.ts).abs() < 5000)))
                }) {
                    if existing.link_title.as_deref() == Some("sendBubbleMessage") {
                        existing.link_title = None;
                        existing.link_desc = None;
                    }
                    if existing
                        .link_url
                        .as_deref()
                        .is_some_and(crate::chat::is_device_local_media_uri)
                    {
                        existing.link_url = None;
                    }
                    if existing
                        .link_thumb
                        .as_deref()
                        .is_some_and(crate::chat::is_device_local_media_uri)
                    {
                        existing.link_thumb = None;
                    }
                    if existing
                        .photo_original_url
                        .as_deref()
                        .is_some_and(crate::chat::is_device_local_media_uri)
                    {
                        existing.photo_original_url = None;
                    }
                    let stale_sync_v2_cache = !cm.text.is_empty()
                        && (existing.text.trim().is_empty()
                            || crate::chat::is_device_local_media_uri(&existing.text)
                            || (crate::history_sync::is_raw_call_duration_text(&existing.text)
                                && (cm.text.starts_with("📞") || cm.text.starts_with("📹")))
                            || (existing.text == "[Tin nhắn thoại]" && cm.text == "[Hình ảnh]")
                            || (existing.text.starts_with("[Đã thu hồi] ")
                                && cm.kind == crate::message_model::MessageKind::System));
                    if stale_sync_v2_cache {
                        existing.text = cm.text.clone();
                        existing.kind = cm.kind;
                        existing.link_src = cm.link_src.clone();
                        existing.link_title = cm.link_title.clone();
                        existing.link_desc = cm.link_desc.clone();
                    } else {
                        crate::chat::apply_recall_merge(existing, &cm.text);
                    }
                    if existing.kind == crate::message_model::MessageKind::Text
                        && cm.kind != crate::message_model::MessageKind::Text
                        && cm.kind != crate::message_model::MessageKind::Recall
                    {
                        existing.kind = cm.kind;
                    }
                    if existing.sticker_id.is_none() && cm.sticker_id.is_some() {
                        existing.sticker_id = cm.sticker_id;
                        existing.sticker_cate_id = cm.sticker_cate_id;
                        existing.sticker_type = cm.sticker_type;
                    }
                    if existing.reply_to_thumb.is_none() && cm.reply_to_thumb.is_some() {
                        existing.reply_to_thumb = cm.reply_to_thumb.clone();
                    }
                    if existing.reply_to_text.is_none() && cm.reply_to_text.is_some() {
                        existing.reply_to_id = cm.reply_to_id;
                        existing.reply_to_sender = cm.reply_to_sender;
                        existing.reply_to_text = cm.reply_to_text;
                    }
                    if existing.link_title.is_none() && cm.link_title.is_some() {
                        existing.link_title = cm.link_title.clone();
                    }
                    if existing.link_src.is_none() && cm.link_src.is_some() {
                        existing.link_src = cm.link_src.clone();
                    }
                    if existing.link_url.is_none() && cm.link_url.is_some() {
                        existing.link_url = cm.link_url;
                        existing.link_title = cm.link_title;
                        existing.link_desc = cm.link_desc;
                        existing.link_thumb = cm.link_thumb;
                        existing.link_src = cm.link_src;
                        if !cm.text.is_empty()
                            && !existing.text.starts_with("[Đã thu hồi]")
                            && existing.text.trim() != "[Tin nhắn đã thu hồi]"
                        {
                            existing.text = cm.text;
                        }
                    } else if existing.link_thumb.is_none() && cm.link_thumb.is_some() {
                        existing.link_thumb = cm.link_thumb;
                        if existing.link_title.is_none() {
                            existing.link_title = cm.link_title;
                        }
                        if existing.link_desc.is_none() {
                            existing.link_desc = cm.link_desc;
                        }
                    }
                    if existing.id == cm.id && cm.photo_original_url.is_some() {
                        existing.photo_original_url = cm.photo_original_url;
                    }
                    let cur_oa_richness = existing
                        .oa_card
                        .as_ref()
                        .map_or(0, crate::chat::OaRichCard::richness);
                    if cm
                        .oa_card
                        .as_ref()
                        .is_some_and(|c| c.richness() > cur_oa_richness)
                    {
                        existing.oa_card = cm.oa_card;
                    }
                    if existing.reactions.is_empty() && !cm.reactions.is_empty() {
                        existing.reactions = cm.reactions;
                    }
                    if existing.reaction_summaries.is_empty() && !cm.reaction_summaries.is_empty() {
                        crate::reactions::trace_count_change(
                            "store:load_from_db",
                            &existing.id,
                            0,
                            crate::reactions::total_count(&cm.reaction_summaries),
                        );
                        existing.reaction_summaries = cm.reaction_summaries;
                    }
                    existing.is_pinned = existing.is_pinned || cm.is_pinned;
                    existing.is_starred = existing.is_starred || cm.is_starred;
                    existing.edited = existing.edited || cm.edited;
                    if existing.media_size.is_none() {
                        existing.media_size = cm.media_size;
                    }
                    if existing.file_size.is_none() {
                        existing.file_size = cm.file_size;
                    }
                    if existing.local_path.is_none() {
                        existing.local_path = cm.local_path;
                    }
                    existing
                        .resolved_mention_uids
                        .extend(cm.resolved_mention_uids);
                    if !existing.wire_ref.fields.contains_key("mentions") {
                        if let Some(mv) = cm.wire_ref.fields.get("mentions").cloned() {
                            existing.wire_ref.fields.insert("mentions".into(), mv);
                        }
                    }
                } else {
                    t.messages.push(cm);
                    loaded_count += 1;
                }
            }
        if !t.messages.is_empty() {
            t.messages.sort_by_key(|m| m.ts);
            if let Some(newest) = t.messages.last() {
                if !newest.text.is_empty() {
                    t.preview = newest.text.replace('\n', " ");
                    t.time = newest.time.clone();
                }
            }
        }
        Ok((raw_rows, loaded_count))
    }
}

impl From<&ChatMessage> for StoredMessage {
    fn from(m: &ChatMessage) -> Self {
        let mut meta = serde_json::Map::new();
        let vanished = crate::chat::is_vanished_message(m);
        let msg_type = if vanished {
            "chat.text".to_string()
        } else if let Some(sid) = m.sticker_id {
            let cid = m.sticker_cate_id.unwrap_or(0);
            let st = m.sticker_type.unwrap_or(7);
            meta.insert("stickerId".into(), serde_json::json!(sid));
            meta.insert("cateId".into(), serde_json::json!(cid));
            meta.insert("type".into(), serde_json::json!(st));
            "chat.sticker".to_string()
        } else {
            match m.kind {
                crate::message_model::MessageKind::File => "share.file".to_string(),
                crate::message_model::MessageKind::Photo => "chat.photo".to_string(),
                crate::message_model::MessageKind::Video => "chat.video.msg".to_string(),
                crate::message_model::MessageKind::Voice => "chat.voice".to_string(),
                crate::message_model::MessageKind::Sticker => "chat.sticker".to_string(),
                crate::message_model::MessageKind::Link => "chat.recommended".to_string(),
                crate::message_model::MessageKind::Location => "chat.location.new".to_string(),
                crate::message_model::MessageKind::Contact => "chat.contact".to_string(),
                crate::message_model::MessageKind::Gif => "chat.gif".to_string(),
                crate::message_model::MessageKind::Recall => "chat.undo".to_string(),
                crate::message_model::MessageKind::System => "chat.system".to_string(),
                crate::message_model::MessageKind::Action => "chat.list.action".to_string(),
                crate::message_model::MessageKind::WebContent => "chat.webcontent".to_string(),
                crate::message_model::MessageKind::Delete => "chat.delete".to_string(),
                crate::message_model::MessageKind::Text
                | crate::message_model::MessageKind::Unknown => "chat.text".to_string(),
            }
        };
        if let Some(ref rid) = m.reply_to_id {
            meta.insert("reply_to_id".into(), serde_json::json!(rid));
        }
        if let Some(ref rsender) = m.reply_to_sender {
            meta.insert("reply_to_sender".into(), serde_json::json!(rsender));
        }
        if let Some(ref rtext) = m.reply_to_text {
            meta.insert("reply_to_text".into(), serde_json::json!(rtext));
        }
        if let Some(ref rthumb) = m.reply_to_thumb {
            meta.insert("reply_to_thumb".into(), serde_json::json!(rthumb));
        }
        if !m.reactions.is_empty() {
            meta.insert("reactions".into(), serde_json::json!(m.reactions));
        }
        if !m.reaction_summaries.is_empty() {
            meta.insert(
                "reaction_summaries".into(),
                serde_json::json!(m.reaction_summaries),
            );
        }
        if m.is_pinned {
            meta.insert("is_pinned".into(), serde_json::json!(true));
        }
        if m.is_starred {
            meta.insert("is_starred".into(), serde_json::json!(true));
        }
        if m.edited {
            meta.insert("is_edited".into(), serde_json::json!(true));
        }
        if let Some(lurl) = &m.link_url {
            meta.insert("link_url".into(), serde_json::json!(lurl));
        }
        if let Some(ltitle) = &m.link_title {
            meta.insert("link_title".into(), serde_json::json!(ltitle));
        }
        if let Some(ldesc) = &m.link_desc {
            meta.insert("link_desc".into(), serde_json::json!(ldesc));
        }
        if let Some(lthumb) = &m.link_thumb {
            meta.insert("link_thumb".into(), serde_json::json!(lthumb));
        }
        if let Some(url) = &m.photo_original_url {
            meta.insert("photo_original_url".into(), serde_json::json!(url));
        }
        if let Some(lsrc) = &m.link_src {
            meta.insert("link_src".into(), serde_json::json!(lsrc));
        }
        if let Some(card) = &m.oa_card {
            meta.insert("oa_card".into(), serde_json::json!(card));
        }
        if let Some(group) = &m.media_group {
            meta.insert("media_group".into(), serde_json::json!(group));
        }
        if let Some(size) = &m.media_size {
            meta.insert("media_size".into(), serde_json::json!(size));
        }
        if let Some(fsize) = m.file_size {
            meta.insert("file_size".into(), serde_json::json!(fsize));
        }
        if let Some(lpath) = &m.local_path {
            meta.insert("local_path".into(), serde_json::json!(lpath));
        }
        if let Some(mentions_val) = m.wire_ref.fields.get("mentions").or_else(|| {
            m.history_source
                .as_ref()
                .and_then(|s| s.pointer("/meta/mentionsList"))
        }) {
            meta.insert("mentions".into(), mentions_val.clone());
        }
        if !m.resolved_mention_uids.is_empty() {
            meta.insert(
                "resolved_mention_uids".into(),
                serde_json::json!(m.resolved_mention_uids),
            );
        }
        let raw_json = if meta.is_empty() || vanished {
            String::new()
        } else {
            serde_json::Value::Object(meta).to_string()
        };
        Self {
            msg_id: if !m.id.is_empty() {
                m.id.clone()
            } else {
                format!("msg_{}", m.ts)
            },
            thread_id: String::new(),
            sender_id: if m.is_outgoing {
                "0".into()
            } else {
                m.sender.clone()
            },
            sender_name: m.sender.clone(),
            text: m.text.clone(),
            msg_type,
            ts: m.ts,
            is_outgoing: m.is_outgoing,
            raw_json,
        }
    }
}


/// Dựng `VanishSetting` từ hàng `threads` (ưu tiên), fallback bảng phụ `thread_vanish`.
/// `None` = tắt.
fn vanish_from_stored(st: &StoredThread, store: &MessageStore) -> Option<crate::chat::VanishSetting> {
    if st.vanish_duration_sec > 0 {
        return Some(crate::chat::VanishSetting {
            duration_sec: st.vanish_duration_sec,
            started_at_sec: st.vanish_started_at_sec,
        });
    }
    store
        .load_thread_vanish(&st.thread_id)
        .map(|(duration_sec, started_at_sec)| crate::chat::VanishSetting {
            duration_sec,
            started_at_sec,
        })
}

/// Áp cấu hình vanish đã lưu vào thread có sẵn (không đè vanish đang bật trong RAM).
fn apply_stored_vanish(thread: &mut Thread, st: &StoredThread, store: &MessageStore) {
    if thread.vanish.as_ref().is_some_and(|v| v.enabled()) {
        return;
    }
    thread.vanish = vanish_from_stored(st, store);
}

/// Merge a stored read-point into RAM without moving the cursor backward
/// (#565): keep the max of stored vs existing, comparing numerically; either
/// side absent or non-comparable leaves the other side intact.
pub fn merge_stored_read_point(unread: &mut crate::unread::UnreadState, stored: &str) {
    if stored.is_empty() {
        return;
    }
    match unread.last_seen_id.clone() {
        None => {
            unread.last_seen_id = Some(stored.to_string());
        }
        Some(cur) if cur == stored => {}
        Some(cur) => {
            match crate::unread::compare_ids(stored, &cur) {
                Some(std::cmp::Ordering::Greater) => {
                    unread.last_seen_id = Some(stored.to_string());
                }
                None => {
                    // Không so được (non-numeric): giữ read-point đã có trong RAM,
                    // vốn mới hơn vì được advance sau hydrate.
                }
                _ => {}
            }
        }
    }
}

/// Persist threads and their messages to SQLite store, returning the count of newly inserted messages.
pub fn persist_threads(store: &mut MessageStore, threads: &[Thread]) -> Result<usize> {
    persist_threads_in_transaction(store, threads, true)
}

/// Persist received messages without touching per-thread user state.
///
/// Used by listeners of inactive accounts, whose thread list is a stale snapshot: the
/// stored vanish settings and read-point are kept, only names, `last_ts` and messages
/// are merged. Returns the count of newly inserted messages.
///
/// # Errors
/// Returns an error when the transaction or any row write fails.
pub fn persist_received_messages(store: &mut MessageStore, threads: &[Thread]) -> Result<usize> {
    persist_threads_in_transaction(store, threads, false)
}

fn persist_threads_in_transaction(
    store: &mut MessageStore,
    threads: &[Thread],
    with_user_state: bool,
) -> Result<usize> {
    // One transaction for the whole snapshot: in autocommit every row was its own fsync.
    store.conn.execute_batch("BEGIN")?;
    let res = persist_threads_inner(store, threads, with_user_state);
    store
        .conn
        .execute_batch(if res.is_ok() { "COMMIT" } else { "ROLLBACK" })?;
    res
}
fn persist_threads_inner(
    store: &mut MessageStore,
    threads: &[Thread],
    with_user_state: bool,
) -> Result<usize> {
    let mut new_count = 0;
    for t in threads {
        let last_ts = t.messages.iter().map(|m| m.ts).max().unwrap_or(0);
        let st = StoredThread {
            thread_id: t.id.clone(),
            name: t.name.clone(),
            is_group: t.is_group,
            last_ts,
            vanish_duration_sec: t.vanish.as_ref().map(|v| v.duration_sec).unwrap_or(0),
            vanish_started_at_sec: t.vanish.as_ref().map(|v| v.started_at_sec).unwrap_or(0),
            // An empty read-point keeps the stored one (see the upsert's CASE).
            last_read_msg_id: if with_user_state {
                t.unread.last_seen_id.clone().unwrap_or_default()
            } else {
                String::new()
            },
        };
        // RAM snapshot carries the user's vanish intent (incl. explicit disable),
        // unlike history-sync pages which must preserve stored vanish (#376).
        store.upsert_thread_inner(&st, with_user_state, t.presentation.contact_name)?;
        for m in t.messages.iter().filter(|m| m.text != "sendBubbleMessage") {
            let mut sm = StoredMessage::from(m);
            sm.thread_id = t.id.clone();
            if sm.msg_id.is_empty() {
                sm.msg_id = format!("{}_{}", t.id, sm.ts);
            }
            if store.upsert_message(&sm)? {
                new_count += 1;
            }
        }
    }
    Ok(new_count)
}

/// Convenience helper: open `zalo_history.db` (or `path`) and hydrate `threads` with saved history.
pub fn load_history_into_threads(path: &str, threads: &mut Vec<Thread>, limit_per_thread: usize) {
    if let Ok(store) = MessageStore::open(path) {
        let _ = store.hydrate_threads(threads, limit_per_thread);
    }
}

/// Summary returned after migrating/importing history from an external file or directory (#9).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportReport {
    pub threads_imported: usize,
    pub messages_imported: usize,
    pub sources_read: Vec<String>,
    #[serde(default)]
    pub encrypted_dbs_skipped: usize,
    #[serde(default)]
    pub other_account_uins_found: Vec<String>,
}

/// Discovery snapshot of an official Zalo PC installation and local data folders.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZaloPcDetection {
    pub data_dir: Option<std::path::PathBuf>,
    pub account_uins: Vec<String>,
    pub active_uin_present: bool,
    pub message_db_count: usize,
    pub received_files_dir: Option<std::path::PathBuf>,
    pub received_files_count: usize,
    pub app_installed: bool,
    pub wasm_cached: bool,
}

/// Summary returned after migrating chat history, media files, and WASM runtime from Zalo PC.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZaloPcMigrationReport {
    pub import: ImportReport,
    pub data_dir: Option<std::path::PathBuf>,
    pub wasm_cached_path: Option<std::path::PathBuf>,
    pub media_files_copied: usize,
    pub media_files_skipped: usize,
    #[serde(default)]
    pub history_error: Option<String>,
}

static TEMP_IMPORT_COUNTER: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(1);

struct TempFileGuard {
    path: std::path::PathBuf,
}

impl TempFileGuard {
    fn write_private(prefix: &str, bytes: &[u8]) -> Result<Self> {
        let seq = TEMP_IMPORT_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let safe_prefix: String = prefix
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
            .take(24)
            .collect();
        let p = std::env::temp_dir().join(format!(
            "ctdozlite_{safe_prefix}_{}_{}.db",
            std::process::id(),
            seq
        ));
        crate::data_dir::write_private_atomic(&p, bytes)?;
        Ok(Self { path: p })
    }

    fn path(&self) -> &std::path::Path {
        &self.path
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn open_sqlite_readonly(path: &std::path::Path) -> rusqlite::Result<Connection> {
    Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
}

fn read_file_prefix(path: &std::path::Path, limit: usize) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut buf = vec![0u8; limit];
    let n = f.read(&mut buf)?;
    buf.truncate(n);
    Ok(buf)
}

fn import_ctdozlite_sqlite_conn(
    src_conn: &Connection,
    dst: &mut MessageStore,
    file_path: &std::path::Path,
    report: &mut ImportReport,
) -> Result<()> {
    let has_threads: bool = src_conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='threads' LIMIT 1",
            [],
            |_| Ok(true),
        )
        .unwrap_or(false);
    let mut src_threads = Vec::new();
    if has_threads {
        if let Ok(mut stmt) = src_conn.prepare(
            "SELECT thread_id, name, is_group, last_ts,
                    COALESCE(vanish_duration_sec, 0),
                    COALESCE(vanish_started_at_sec, 0),
                    COALESCE(last_read_msg_id, '')
             FROM threads ORDER BY last_ts DESC",
        ) {
            if let Ok(rows) = stmt.query_map([], |row| {
                Ok(StoredThread {
                    thread_id: row.get(0)?,
                    name: row.get(1).unwrap_or_default(),
                    is_group: row.get::<_, i64>(2).unwrap_or(0) != 0,
                    last_ts: row.get(3).unwrap_or(0),
                    vanish_duration_sec: row.get(4).unwrap_or(0),
                    vanish_started_at_sec: row.get(5).unwrap_or(0),
                    last_read_msg_id: row.get(6).unwrap_or_default(),
                })
            }) {
                for r in rows.flatten() {
                    src_threads.push(r);
                }
            }
        }
    }

    dst.conn.execute_batch("BEGIN")?;
    let step = (|| -> Result<(usize, usize)> {
        let mut t_cnt = 0;
        let mut m_cnt = 0;
        for st in &src_threads {
            dst.upsert_thread(st)?;
            t_cnt += 1;
        }
        let mut stmt = src_conn.prepare(
            "SELECT msg_id, thread_id, sender_id, sender_name, text, msg_type, ts, is_outgoing, raw_json
             FROM messages ORDER BY ts ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let is_out: i64 = row.get(7).unwrap_or(0);
            Ok(StoredMessage {
                msg_id: row.get(0)?,
                thread_id: row.get(1)?,
                sender_id: row.get(2).unwrap_or_default(),
                sender_name: row.get(3).unwrap_or_default(),
                text: row.get(4).unwrap_or_default(),
                msg_type: row.get(5).unwrap_or_default(),
                ts: row.get(6).unwrap_or(0),
                is_outgoing: is_out != 0,
                raw_json: row.get(8).unwrap_or_default(),
            })
        })?;
        for r in rows {
            let sm = r?;
            if dst.upsert_message(&sm)? {
                m_cnt += 1;
            }
        }
        Ok((t_cnt, m_cnt))
    })();
    match step {
        Ok((tc, mc)) => {
            dst.conn.execute_batch("COMMIT")?;
            report.threads_imported += tc;
            report.messages_imported += mc;
            report.sources_read.push(
                file_path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into(),
            );
            Ok(())
        }
        Err(e) => {
            let _ = dst.conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

/// Import / migrate message history into `dst_db_path`, isolating multi-account Zalo PC UIN
/// subfolders to `target_uin` when non-empty.
pub fn import_history_from_path_for_account(
    src: &std::path::Path,
    dst_db_path: &str,
    target_uin: &str,
) -> Result<ImportReport> {
    import_history_from_path_for_account_with_keys(src, dst_db_path, target_uin, &[])
}

/// Like [`import_history_from_path_for_account`], additionally prioritizing caller-supplied
/// account decryption keys (such as `dkey` from `getLoginInfo`) for Zalo PC SQLCipher DBs.
pub fn import_history_from_path_for_account_with_keys(
    src: &std::path::Path,
    dst_db_path: &str,
    target_uin: &str,
    extra_keys: &[String],
) -> Result<ImportReport> {
    if !src.exists() {
        anyhow::bail!("Đường dẫn nguồn không tồn tại: {}", src.display());
    }
    let mut dst = MessageStore::open(dst_db_path)?;
    let mut report = ImportReport::default();

    let mut files_to_import = Vec::new();
    if src.is_dir() {
        for candidate in [
            "zalo_history.db",
            "ctdozlite_history.db",
            "threads_cache.json",
            "export.json",
        ] {
            let p = src.join(candidate);
            if p.is_file() {
                files_to_import.push(p);
            }
        }
        if let Ok(entries) = std::fs::read_dir(src) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file() && !files_to_import.contains(&p) {
                    if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
                        if matches!(
                            ext.to_ascii_lowercase().as_str(),
                            "db" | "sqlite" | "sqlite3" | "json"
                        ) {
                            files_to_import.push(p);
                        }
                    }
                }
            }
        }
    } else {
        files_to_import.push(src.to_path_buf());
    }

    let found_loose_files = !files_to_import.is_empty();
    let mut seen_canon_dst = std::fs::canonicalize(dst_db_path).ok();

    for file_path in files_to_import {
        if let Ok(canon_src) = std::fs::canonicalize(&file_path) {
            if let Some(ref canon_dst) = seen_canon_dst {
                if canon_src == *canon_dst {
                    continue;
                }
            }
            if seen_canon_dst.is_none() {
                seen_canon_dst = std::fs::canonicalize(dst_db_path).ok();
            }
        }
        let header = match read_file_prefix(&file_path, 16) {
            Ok(h) => h,
            Err(_) => continue,
        };
        let ext = file_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();

        if header.starts_with(b"SQLite format 3\0") {
            if let Ok(src_conn) = open_sqlite_readonly(&file_path) {
                let has_messages: bool = src_conn
                    .query_row(
                        "SELECT 1 FROM sqlite_master WHERE type='table' AND name='messages' LIMIT 1",
                        [],
                        |_| Ok(true),
                    )
                    .unwrap_or(false);
                if has_messages {
                    import_ctdozlite_sqlite_conn(&src_conn, &mut dst, &file_path, &mut report)?;
                } else {
                    let has_official_msg: bool = src_conn
                        .query_row(
                            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='message' LIMIT 1",
                            [],
                            |_| Ok(true),
                        )
                        .unwrap_or(false);
                    if has_official_msg {
                        let _ = import_official_zalo_pc_db(
                            &src_conn,
                            &mut dst,
                            &file_path,
                            &mut report,
                        );
                    }
                }
            }
        } else if ext == "json" {
            let file_len = std::fs::metadata(&file_path).map(|m| m.len()).unwrap_or(0);
            if file_len > 256 * 1024 * 1024 {
                continue;
            }
            let Ok(bytes) = std::fs::read(&file_path) else {
                continue;
            };
            if let Ok(text) = std::str::from_utf8(&bytes) {
                if let Ok(threads) = serde_json::from_str::<Vec<Thread>>(text) {
                    let added = persist_threads(&mut dst, &threads)?;
                    report.threads_imported += threads.len();
                    report.messages_imported += added;
                    report.sources_read.push(
                        file_path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into(),
                    );
                } else if let Ok(val) = serde_json::from_str::<serde_json::Value>(text) {
                    if let Some(arr) = val.get("threads").and_then(|v| v.as_array()) {
                        let threads: Vec<Thread> = arr
                            .iter()
                            .filter_map(|item| serde_json::from_value(item.clone()).ok())
                            .collect();
                        if !threads.is_empty() {
                            let added = persist_threads(&mut dst, &threads)?;
                            report.threads_imported += threads.len();
                            report.messages_imported += added;
                            report.sources_read.push(
                                file_path
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .into(),
                            );
                        }
                    }
                }
            }
        } else if matches!(ext.as_str(), "db" | "sqlite" | "sqlite3") {
            let file_len = std::fs::metadata(&file_path).map(|m| m.len()).unwrap_or(0);
            if !(4096..=512 * 1024 * 1024).contains(&file_len) {
                continue;
            }
            let Ok(bytes) = std::fs::read(&file_path) else {
                continue;
            };
            let decrypted = extra_keys
                .iter()
                .filter(|k| !k.trim().is_empty())
                .find_map(|k| decrypt_sqlcipher_bytes(&bytes, k.trim().as_bytes()))
                .or_else(|| try_decrypt_zalo_pc_database(&bytes));
            if let Some(decrypted_bytes) = decrypted {
                if let Ok(guard) = TempFileGuard::write_private("import", &decrypted_bytes) {
                    if let Ok(src_conn) = open_sqlite_readonly(guard.path()) {
                        let _ = import_official_zalo_pc_db(
                            &src_conn,
                            &mut dst,
                            &file_path,
                            &mut report,
                        );
                    }
                }
            } else {
                report.encrypted_dbs_skipped += 1;
            }
        }
    }

    let found_zalo_structure = if src.is_dir() {
        scan_and_import_zalo_data_dir_for_account(
            src,
            &mut dst,
            &mut report,
            target_uin,
            extra_keys,
        )?
    } else {
        false
    };

    if !found_loose_files && !found_zalo_structure {
        anyhow::bail!(
            "Không tìm thấy tệp dữ liệu lịch sử (.db, .sqlite, .json) trong {}",
            src.display()
        );
    }

    Ok(report)
}

fn is_valid_uin_folder_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name.chars().all(|c| c.is_ascii_digit())
}

fn is_zalo_thread_db_stem(stem: &str) -> bool {
    if let Some(rest) = stem.strip_prefix('g') {
        !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())
    } else {
        !stem.is_empty() && stem.chars().all(|c| c.is_ascii_digit())
    }
}

struct ZaloAccountDbLayout {
    uin: Option<String>,
    message_dir: Option<std::path::PathBuf>,
    index_db: Option<std::path::PathBuf>,
}

fn push_uin_core_target(
    uin: Option<String>,
    core_dir: &std::path::Path,
    out: &mut Vec<ZaloAccountDbLayout>,
) {
    let msg_dir = core_dir.join("Message");
    let idx_file = core_dir.join("Index.db");
    if msg_dir.is_dir() || idx_file.is_file() {
        out.push(ZaloAccountDbLayout {
            uin,
            message_dir: msg_dir.is_dir().then_some(msg_dir),
            index_db: idx_file.is_file().then_some(idx_file),
        });
    }
}

fn collect_zalo_account_layouts(root: &std::path::Path) -> Vec<ZaloAccountDbLayout> {
    let mut out = Vec::new();
    for prod in [
        root.join("Database").join("_production"),
        root.join("_production"),
    ] {
        if let Ok(entries) = std::fs::read_dir(&prod) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    let uin = p
                        .file_name()
                        .and_then(|s| s.to_str())
                        .filter(|s| is_valid_uin_folder_name(s))
                        .map(str::to_string);
                    if uin.is_some() {
                        push_uin_core_target(uin, &p.join("Core"), &mut out);
                    }
                }
            }
        }
    }
    if !out.is_empty() {
        return out;
    }

    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                let uin = p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .filter(|s| is_valid_uin_folder_name(s))
                    .map(str::to_string);
                if uin.is_some() && p.join("Core").is_dir() {
                    push_uin_core_target(uin, &p.join("Core"), &mut out);
                }
            }
        }
    }
    if !out.is_empty() {
        return out;
    }

    if root.join("Core").is_dir() {
        let inferred_uin = root
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| is_valid_uin_folder_name(s))
            .map(str::to_string);
        push_uin_core_target(inferred_uin, &root.join("Core"), &mut out);
        if !out.is_empty() {
            return out;
        }
    }

    if root.join("Message").is_dir() || root.join("Index.db").is_file() {
        let inferred_uin = root
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .filter(|s| is_valid_uin_folder_name(s))
            .map(str::to_string);
        push_uin_core_target(inferred_uin, root, &mut out);
        if !out.is_empty() {
            return out;
        }
    }

    if let Ok(entries) = std::fs::read_dir(root) {
        let has_thread_db = entries.flatten().any(|e| {
            let p = e.path();
            p.extension().and_then(|s| s.to_str()).is_some_and(|s| s.eq_ignore_ascii_case("db"))
                && p.file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(is_zalo_thread_db_stem)
        });
        if has_thread_db {
            out.push(ZaloAccountDbLayout {
                uin: None,
                message_dir: Some(root.to_path_buf()),
                index_db: None,
            });
        }
    }

    out
}

fn find_localstorage_search_root(root: &std::path::Path) -> std::path::PathBuf {
    let mut cur = Some(root);
    for _ in 0..5 {
        let Some(dir) = cur else {
            break;
        };
        if dir
            .join("Partitions")
            .join("zalo")
            .join("Local Storage")
            .join("leveldb")
            .is_dir()
            || dir.join("Local Storage").join("leveldb").is_dir()
        {
            return dir.to_path_buf();
        }
        cur = dir.parent();
    }
    root.to_path_buf()
}

/// Scan a directory for Zalo PC's `Core/Message` database folder and `Index.db`, decrypting and importing them.
fn scan_and_import_zalo_data_dir_for_account(
    root: &std::path::Path,
    dst: &mut MessageStore,
    report: &mut ImportReport,
    target_uin: &str,
    extra_keys: &[String],
) -> Result<bool> {
    let layouts = collect_zalo_account_layouts(root);
    if layouts.is_empty() {
        return Ok(false);
    }

    let ls_root = find_localstorage_search_root(root);
    let mut key_candidates: Vec<String> = Vec::new();
    for k in extra_keys {
        let trimmed = k.trim();
        if !trimmed.is_empty() && !key_candidates.iter().any(|existing| existing == trimmed) {
            key_candidates.push(trimmed.to_string());
        }
    }
    for k in recover_zalo_localstorage_key_candidates(&ls_root) {
        if !key_candidates.iter().any(|existing| existing == &k) {
            key_candidates.push(k);
        }
    }
    let fallback_key = "de039414865b856ea650d3305b1f387f".to_string();
    if !key_candidates.iter().any(|k| k == &fallback_key) {
        key_candidates.push(fallback_key.clone());
    }

    let trimmed_target = target_uin.trim();
    let mut selected_layouts = Vec::new();
    for layout in layouts {
        if !trimmed_target.is_empty() {
            if let Some(ref found_uin) = layout.uin {
                if found_uin != trimmed_target {
                    if !report.other_account_uins_found.iter().any(|u| u == found_uin) {
                        report.other_account_uins_found.push(found_uin.clone());
                    }
                    continue;
                }
            }
        }
        selected_layouts.push(layout);
    }

    let mut id_to_name: std::collections::HashMap<String, (String, bool)> =
        std::collections::HashMap::new();
    for layout in &selected_layouts {
        let Some(ref idx_path) = layout.index_db else {
            continue;
        };
        let Ok(header) = read_file_prefix(idx_path, 16) else {
            continue;
        };
        if header.starts_with(b"SQLite format 3\0") {
            if let Ok(conn) = open_sqlite_readonly(idx_path) {
                let _ = query_names_from_index_db(&conn, &mut id_to_name);
            }
            continue;
        }
        let idx_len = std::fs::metadata(idx_path).map(|m| m.len()).unwrap_or(0);
        if !(4096..=512 * 1024 * 1024).contains(&idx_len) {
            continue;
        }
        let Ok(bytes) = std::fs::read(idx_path) else {
            continue;
        };
        let mut matched_idx = None;
        for (idx, cand) in key_candidates.iter().enumerate() {
            if let Some(dec) = decrypt_sqlcipher_bytes(&bytes, cand.as_bytes()) {
                if let Ok(guard) = TempFileGuard::write_private("idx", &dec) {
                    if let Ok(conn) = open_sqlite_readonly(guard.path()) {
                        let _ = query_names_from_index_db(&conn, &mut id_to_name);
                        matched_idx = Some(idx);
                        break;
                    }
                }
            }
        }
        if let Some(idx) = matched_idx {
            if idx > 0 {
                let working = key_candidates.remove(idx);
                key_candidates.insert(0, working);
            }
        }
    }

    for layout in &selected_layouts {
        let Some(ref msg_dir) = layout.message_dir else {
            continue;
        };
        let Ok(entries) = std::fs::read_dir(msg_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) != Some("db") {
                continue;
            }
            let stem = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_string();
            if stem.is_empty() || stem.eq_ignore_ascii_case("Index") {
                continue;
            }
            let Ok(header) = read_file_prefix(&p, 16) else {
                continue;
            };
            let thread_id = stem;
            let (t_name, is_group) = id_to_name.get(&thread_id).cloned().unwrap_or_else(|| {
                (
                    format!("Người dùng {thread_id}"),
                    thread_id.starts_with('g'),
                )
            });

            if header.starts_with(b"SQLite format 3\0") {
                if let Ok(conn) = open_sqlite_readonly(&p) {
                    let xor_key = key_candidates.first().map(String::as_str).unwrap_or(&fallback_key);
                    let _ = import_message_table(
                        &conn,
                        dst,
                        &thread_id,
                        &t_name,
                        is_group,
                        xor_key,
                        report,
                    );
                }
                continue;
            }

            let db_len = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            if !(4096..=512 * 1024 * 1024).contains(&db_len) {
                continue;
            }
            let Ok(bytes) = std::fs::read(&p) else {
                continue;
            };
            let mut matched_idx = None;
            for (idx, cand) in key_candidates.iter().enumerate() {
                let Some(dec) = decrypt_sqlcipher_bytes(&bytes, cand.as_bytes()) else {
                    continue;
                };
                if let Ok(guard) = TempFileGuard::write_private("msg", &dec) {
                    if let Ok(conn) = open_sqlite_readonly(guard.path()) {
                        let _ = import_message_table(
                            &conn,
                            dst,
                            &thread_id,
                            &t_name,
                            is_group,
                            cand,
                            report,
                        );
                        matched_idx = Some(idx);
                        break;
                    }
                }
            }
            if let Some(idx) = matched_idx {
                if idx > 0 {
                    let working = key_candidates.remove(idx);
                    key_candidates.insert(0, working);
                }
            } else {
                report.encrypted_dbs_skipped += 1;
            }
        }
    }

    Ok(true)
}

/// Attempt to query contact & group display names from a decrypted `Index.db`.
fn query_names_from_index_db(
    conn: &Connection,
    out: &mut std::collections::HashMap<String, (String, bool)>,
) -> Result<()> {
    if let Ok(mut stmt) = conn.prepare("SELECT userId, displayName, zaloName FROM friends_info") {
        let rows = stmt.query_map([], |r| {
            let uid: String = r.get(0)?;
            let dname: String = r.get(1).unwrap_or_default();
            let zname: String = r.get(2).unwrap_or_default();
            let name = if !dname.trim().is_empty() {
                dname
            } else {
                zname
            };
            Ok((uid, name))
        })?;
        for r in rows.flatten() {
            if !r.0.is_empty() && !r.1.is_empty() {
                out.insert(r.0, (r.1, false));
            }
        }
    }
    if let Ok(mut stmt) = conn.prepare("SELECT userId, displayName, zaloName FROM friend") {
        let rows = stmt.query_map([], |r| {
            let uid: String = r.get(0)?;
            let dname: String = r.get(1).unwrap_or_default();
            let zname: String = r.get(2).unwrap_or_default();
            let name = if !dname.trim().is_empty() {
                dname
            } else {
                zname
            };
            Ok((uid, name))
        })?;
        for r in rows.flatten() {
            if !r.0.is_empty() && !r.1.is_empty() {
                out.insert(r.0, (r.1, false));
            }
        }
    }
    if let Ok(mut stmt) = conn.prepare("SELECT userId, displayName FROM [group]") {
        let rows = stmt.query_map([], |r| {
            let uid: String = r.get(0)?;
            let dname: String = r.get(1).unwrap_or_default();
            Ok((uid, dname))
        })?;
        for r in rows.flatten() {
            if !r.0.is_empty() && !r.1.is_empty() {
                let mut gid = r.0.clone();
                out.insert(gid.clone(), (r.1.clone(), true));
                if !gid.starts_with('g') {
                    gid.insert(0, 'g');
                    out.insert(gid, (r.1, true));
                }
            }
        }
    }
    Ok(())
}

/// Import a decrypted official Zalo PC `message` table into `dst`.
fn import_message_table(
    src_conn: &Connection,
    dst: &mut MessageStore,
    thread_id: &str,
    thread_name: &str,
    is_group: bool,
    cipher_key: &str,
    report: &mut ImportReport,
) -> Result<()> {
    let mut stmt = match src_conn.prepare(
        "SELECT msgId, cliMsgId, fromUid, toUid, dName, msgType, sendDttm, message, quote
         FROM message ORDER BY CAST(sendDttm AS INTEGER) ASC",
    ) {
        Ok(s) => s,
        Err(_) => return Ok(()),
    };

    let mut msgs = Vec::new();
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0).unwrap_or_default(),
            row.get::<_, String>(1).unwrap_or_default(),
            row.get::<_, String>(2).unwrap_or_default(),
            row.get::<_, String>(3).unwrap_or_default(),
            row.get::<_, String>(4).unwrap_or_default(),
            row.get::<_, i64>(5).unwrap_or(1),
            row.get::<_, String>(6).unwrap_or_default(),
            row.get::<_, String>(7).unwrap_or_default(),
            row.get::<_, Option<String>>(8).unwrap_or_default(),
        ))
    })?;

    for r in rows.flatten() {
        let (msg_id, cli_msg_id, from_uid, _to_uid, dname, mtype, send_dttm, raw_msg, quote_str) =
            r;
        let ts: i64 = send_dttm.parse().unwrap_or(0);
        let is_outgoing = from_uid == "0" || from_uid.is_empty();
        let (text, mut meta) = decode_zalo_cipher_payload_with_meta(&raw_msg, cipher_key, mtype);
        if let Some(q) = quote_str {
            if !q.is_empty() {
                meta.insert("quote".into(), serde_json::Value::String(q));
            }
        }
        let msg_type_str = match mtype {
            1 => "chat.text",
            2 => "chat.photo",
            4 => "chat.sticker",
            6 => "chat.link",
            18 => "chat.video",
            19 => "chat.file",
            _ => "chat.text",
        };
        msgs.push(StoredMessage {
            msg_id: if !msg_id.is_empty() {
                msg_id
            } else {
                cli_msg_id
            },
            thread_id: thread_id.to_string(),
            sender_id: from_uid,
            sender_name: if !dname.is_empty() {
                dname
            } else {
                if is_outgoing {
                    "Tôi".into()
                } else {
                    thread_name.into()
                }
            },
            text,
            msg_type: msg_type_str.to_string(),
            ts,
            is_outgoing,
            raw_json: if meta.is_empty() {
                String::new()
            } else {
                serde_json::Value::Object(meta).to_string()
            },
        });
    }

    if msgs.is_empty() {
        return Ok(());
    }

    let last_ts = msgs.iter().map(|m| m.ts).max().unwrap_or(0);
    dst.upsert_thread(&StoredThread {
        thread_id: thread_id.to_string(),
        name: thread_name.to_string(),
        is_group,
        last_ts,
        vanish_duration_sec: 0,
        vanish_started_at_sec: 0,
        last_read_msg_id: String::new(),
    })?;

    dst.conn.execute_batch("BEGIN")?;
    let mut added = 0;
    for m in &msgs {
        if dst.upsert_message(m)? {
            added += 1;
        }
    }
    dst.conn.execute_batch("COMMIT")?;

    report.threads_imported += 1;
    report.messages_imported += added;
    report
        .sources_read
        .push(format!("ZaloPC: {thread_name} ({thread_id})"));
    Ok(())
}

struct PartialKeyObs {
    slots: [Option<char>; 32],
    version_raw: Vec<(usize, u32)>,
}

fn try_extract_zalo_key_from_chars(chars: &[u32]) -> Option<PartialKeyObs> {
    if chars.len() < 28 {
        return None;
    }
    let prefix = b"{\"version\":";
    let mut base = [None; 32];
    for (i, &pb) in prefix.iter().enumerate() {
        let kch = (chars[i] ^ (pb as u32)) as u8 as char;
        if !kch.is_ascii_hexdigit() {
            return None;
        }
        base[i] = Some(kch.to_ascii_lowercase());
    }

    for suffix in [b",\"list_recent\":[{" as &[u8], b",\"list_recent\":[]}"] {
        for vlen in 1usize..=6 {
            let suffix_start = prefix.len() + vlen;
            if chars.len() < suffix_start + suffix.len() {
                continue;
            }
            let mut obs = base;
            let mut ok = true;
            for (j, &sb) in suffix.iter().enumerate() {
                let ch = (chars[suffix_start + j] ^ (sb as u32)) as u8 as char;
                if !ch.is_ascii_hexdigit() {
                    ok = false;
                    break;
                }
                let ch_low = ch.to_ascii_lowercase();
                let key_idx = (suffix_start + j) % 32;
                if let Some(prev) = obs[key_idx] {
                    if prev != ch_low {
                        ok = false;
                        break;
                    }
                }
                obs[key_idx] = Some(ch_low);
            }
            if ok {
                let mut version_raw = Vec::with_capacity(vlen);
                for (idx, &ch) in chars
                    .iter()
                    .enumerate()
                    .take(suffix_start)
                    .skip(prefix.len())
                {
                    version_raw.push((idx % 32, ch));
                }
                return Some(PartialKeyObs {
                    slots: obs,
                    version_raw,
                });
            }
        }
    }
    None
}

fn find_first_encrypted_zalo_db(base_dir: &std::path::Path) -> Option<Vec<u8>> {
    for layout in collect_zalo_account_layouts(base_dir) {
        if let Some(ref idx) = layout.index_db {
            if let Ok(bytes) = std::fs::read(idx) {
                if bytes.len() >= 4096 && !bytes.starts_with(b"SQLite format 3\0") {
                    return Some(bytes);
                }
            }
        }
        if let Some(ref msg_dir) = layout.message_dir {
            if let Ok(entries) = std::fs::read_dir(msg_dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.extension().and_then(|e| e.to_str()) == Some("db") {
                        if let Ok(bytes) = std::fs::read(&p) {
                            if bytes.len() >= 4096 && !bytes.starts_with(b"SQLite format 3\0") {
                                return Some(bytes);
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

fn recover_zalo_localstorage_key_candidates(base_dir: &std::path::Path) -> Vec<String> {
    let mut cand_dirs = vec![
        base_dir
            .join("Partitions")
            .join("zalo")
            .join("Local Storage")
            .join("leveldb"),
        base_dir.join("Local Storage").join("leveldb"),
    ];
    if base_dir
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("leveldb"))
    {
        cand_dirs.push(base_dir.to_path_buf());
    }

    let u_pat = "z_ecrp_"
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect::<Vec<u8>>();

    let mut observations: Vec<PartialKeyObs> = Vec::new();
    for ldb_dir in cand_dirs {
        let Ok(entries) = std::fs::read_dir(ldb_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or_default();
            if ext != "ldb" && ext != "log" {
                continue;
            }
            let Ok(b) = std::fs::read(&p) else {
                continue;
            };
            let mut pos = 0;
            while let Some(rel) = b[pos..]
                .windows(u_pat.len())
                .position(|w| w == u_pat.as_slice())
            {
                let idx = pos + rel + u_pat.len();
                pos = idx;
                let mut chars = Vec::new();
                for i in (0..192).step_by(2) {
                    if idx + i + 1 < b.len() {
                        chars.push((b[idx + i] as u16 | ((b[idx + i + 1] as u16) << 8)) as u32);
                    }
                }
                if let Some(obs) = try_extract_zalo_key_from_chars(&chars) {
                    observations.push(obs);
                }
            }
        }
    }

    let mut merged: [Option<char>; 32] = [None; 32];
    for obs in &observations {
        let compatible = merged
            .iter()
            .zip(obs.slots.iter())
            .all(|(m, o)| match (m, o) {
                (Some(a), Some(b)) => a == b,
                _ => true,
            });
        if compatible {
            for (i, o) in obs.slots.iter().enumerate() {
                if merged[i].is_none() {
                    merged[i] = *o;
                }
            }
        }
    }

    let mut candidates = Vec::new();
    let complete_str: Option<String> = merged.iter().copied().collect();
    if let Some(full) = complete_str {
        candidates.push(full);
    } else {
        let merged_missing: Vec<usize> = merged
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.is_none().then_some(i))
            .collect();
        if merged_missing.len() == 1 {
            let miss_idx = merged_missing[0];
            if let Some((_, raw_cipher)) = observations
                .iter()
                .find_map(|obs| obs.version_raw.iter().find(|(i, _)| *i == miss_idx))
            {
                for digit in *b"1203456789" {
                    let ch = (raw_cipher ^ (digit as u32)) as u8 as char;
                    if !ch.is_ascii_hexdigit() {
                        continue;
                    }
                    let mut filled = merged;
                    filled[miss_idx] = Some(ch.to_ascii_lowercase());
                    if let Some(full) = filled.iter().copied().collect::<Option<String>>() {
                        if !candidates.contains(&full) {
                            candidates.push(full);
                        }
                    }
                }
            }
        }
    }

    for obs in &observations {
        if let Some(full) = obs.slots.iter().copied().collect::<Option<String>>() {
            if !candidates.contains(&full) {
                candidates.push(full);
            }
            continue;
        }
        let missing_indices: Vec<usize> = obs
            .slots
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.is_none().then_some(i))
            .collect();
        if missing_indices.len() == 1 {
            let miss_idx = missing_indices[0];
            if let Some((_, raw_cipher)) = obs.version_raw.iter().find(|(i, _)| *i == miss_idx) {
                for digit in *b"1203456789" {
                    let ch = (raw_cipher ^ (digit as u32)) as u8 as char;
                    if !ch.is_ascii_hexdigit() {
                        continue;
                    }
                    let mut filled = obs.slots;
                    filled[miss_idx] = Some(ch.to_ascii_lowercase());
                    if let Some(full) = filled.iter().copied().collect::<Option<String>>() {
                        if !candidates.contains(&full) {
                            candidates.push(full);
                        }
                    }
                }
            }
        }
    }

    if candidates.len() > 1 {
        if let Some(sample_db) = find_first_encrypted_zalo_db(base_dir) {
            if let Some(pos) = candidates
                .iter()
                .position(|k| decrypt_sqlcipher_bytes(&sample_db, k.as_bytes()).is_some())
            {
                let verified = candidates.remove(pos);
                candidates.insert(0, verified);
            }
        }
    }

    candidates
}

/// Recover the 32-character XOR key from LevelDB in `Partitions/zalo/Local Storage/leveldb`.
pub fn recover_zalo_localstorage_key(base_dir: &std::path::Path) -> String {
    let mut candidates = recover_zalo_localstorage_key_candidates(base_dir);
    if let Some(first) = candidates.drain(..).next() {
        return first;
    }
    "de039414865b856ea650d3305b1f387f".to_string()
}

fn default_zalo_pc_data_dir() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        for var in ["APPDATA", "LOCALAPPDATA"] {
            if let Ok(base) = std::env::var(var) {
                let dir = std::path::PathBuf::from(base).join("ZaloData");
                if dir.is_dir() {
                    return Some(dir);
                }
            }
        }
    }
    None
}

fn read_configured_zrf_path(data_dir: &std::path::Path) -> Option<std::path::PathBuf> {
    let cfg_path = data_dir.join("config.json");
    let raw = std::fs::read_to_string(cfg_path).ok()?;
    let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let zrf = val.get("new_zrf_path")?.as_str()?.trim();
    if zrf.is_empty() {
        return None;
    }
    let dir = std::path::PathBuf::from(zrf);
    dir.is_dir().then_some(dir)
}

fn default_zalo_received_files_dir(data_dir: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Some(d) = data_dir {
        if let Some(cfg) = read_configured_zrf_path(d) {
            candidates.push(cfg);
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(profile) = std::env::var("USERPROFILE") {
            let base = std::path::PathBuf::from(profile);
            for rel in [
                std::path::PathBuf::from("Documents").join("Zalo Received Files"),
                std::path::PathBuf::from("Downloads").join("Zalo Received Files"),
                std::path::PathBuf::from("OneDrive")
                    .join("Documents")
                    .join("Zalo Received Files"),
                std::path::PathBuf::from("OneDrive")
                    .join("Downloads")
                    .join("Zalo Received Files"),
            ] {
                let candidate = base.join(rel);
                if candidate.is_dir() && !candidates.contains(&candidate) {
                    candidates.push(candidate);
                }
            }
        }
    }
    for dir in &candidates {
        let mut probe = Vec::new();
        collect_regular_files_bounded(dir, 0, 1, &mut probe);
        if !probe.is_empty() {
            return Some(dir.clone());
        }
    }
    candidates.into_iter().next()
}

fn is_symlink_entry(path: &std::path::Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

fn collect_regular_files_bounded(
    dir: &std::path::Path,
    depth: usize,
    max_files: usize,
    out: &mut Vec<std::path::PathBuf>,
) {
    if depth > 5 || out.len() >= max_files || is_symlink_entry(dir) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= max_files {
            break;
        }
        let p = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        let ft = meta.file_type();
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            collect_regular_files_bounded(&p, depth + 1, max_files, out);
        } else if ft.is_file() {
            out.push(p);
        }
    }
}

fn count_message_dbs_in_layout(layout: &ZaloAccountDbLayout) -> usize {
    let Some(ref msg_dir) = layout.message_dir else {
        return 0;
    };
    let Ok(entries) = std::fs::read_dir(msg_dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|e| {
            let p = e.path();
            p.extension().and_then(|s| s.to_str()) == Some("db")
                && p.file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| !s.eq_ignore_ascii_case("Index"))
        })
        .count()
}

fn detect_zalo_pc_in(
    data_dir: Option<&std::path::Path>,
    received_files_dir: Option<&std::path::Path>,
    active_uin: &str,
    app_installed: bool,
    wasm_cached: bool,
) -> ZaloPcDetection {
    let mut detection = ZaloPcDetection {
        data_dir: data_dir.map(std::path::Path::to_path_buf),
        received_files_dir: received_files_dir.map(std::path::Path::to_path_buf),
        app_installed,
        wasm_cached,
        ..Default::default()
    };

    let trimmed_uin = active_uin.trim();
    if let Some(d_dir) = data_dir {
        let layouts = collect_zalo_account_layouts(d_dir);
        for layout in layouts {
            let db_cnt = count_message_dbs_in_layout(&layout);
            if let Some(uin) = layout.uin {
                if !detection.account_uins.contains(&uin) {
                    detection.account_uins.push(uin.clone());
                }
                if trimmed_uin.is_empty() || uin == trimmed_uin {
                    if !trimmed_uin.is_empty() && uin == trimmed_uin {
                        detection.active_uin_present = true;
                    }
                    detection.message_db_count += db_cnt;
                }
            } else {
                detection.message_db_count += db_cnt;
            }
        }
        detection.account_uins.sort();
    }

    if let Some(zrf_dir) = received_files_dir {
        let mut files = Vec::new();
        collect_regular_files_bounded(zrf_dir, 0, 1000, &mut files);
        detection.received_files_count = files.len();
    }

    detection
}

/// Detect local official Zalo PC installation, saved data accounts, and received files folder.
pub fn detect_zalo_pc_installation(active_uin: &str) -> ZaloPcDetection {
    let data_dir = default_zalo_pc_data_dir();
    let zrf_dir = default_zalo_received_files_dir(data_dir.as_deref());
    let app_installed = crate::zproto_host::has_installed_zalo_pc_app();
    let wasm_cached = std::fs::read_dir(crate::zproto_host::WASM_DATA_SUBDIR)
        .ok()
        .is_some_and(|it| {
            it.flatten().any(|e| {
                e.path()
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("wasm"))
            })
        });
    detect_zalo_pc_in(
        data_dir.as_deref(),
        zrf_dir.as_deref(),
        active_uin,
        app_installed,
        wasm_cached,
    )
}

fn sanitize_migrated_file_name(raw: &std::ffi::OsStr) -> String {
    let raw_str = raw.to_string_lossy();
    let clean: String = raw_str
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
        .collect();
    let trimmed = clean.trim().trim_matches('.');
    if trimmed.is_empty() {
        "zalo_migrated_file".to_string()
    } else {
        crate::storage_manager::sanitize_windows_reserved_name(trimmed)
    }
}

fn paths_overlap_or_equal(a: &std::path::Path, b: &std::path::Path) -> bool {
    let ca = std::fs::canonicalize(a).unwrap_or_else(|_| a.to_path_buf());
    let cb = std::fs::canonicalize(b).unwrap_or_else(|_| b.to_path_buf());
    ca == cb || ca.starts_with(&cb) || cb.starts_with(&ca)
}

fn migrate_received_files_into_dir(
    received_dir: &std::path::Path,
    active_uin: &str,
    explicit_media_account_dir: Option<&std::path::Path>,
) -> Result<(usize, usize)> {
    let dest_account_root = explicit_media_account_dir
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(|| crate::storage_manager::media_account_dir(active_uin));
    if !received_dir.is_dir() || paths_overlap_or_equal(received_dir, &dest_account_root) {
        return Ok((0, 0));
    }

    let mut files = Vec::new();
    collect_regular_files_bounded(received_dir, 0, 50_000, &mut files);

    let mut copied = 0usize;
    let mut skipped = 0usize;
    for src_path in files {
        let Ok(src_meta) = std::fs::symlink_metadata(&src_path) else {
            continue;
        };
        if !src_meta.file_type().is_file() {
            continue;
        }
        let Some(raw_name) = src_path.file_name() else {
            continue;
        };
        let clean_name = sanitize_migrated_file_name(raw_name);
        let category = crate::storage_manager::MediaCategory::from_filename(&clean_name);
        let target_dir = if explicit_media_account_dir.is_some() {
            let d = dest_account_root.join(category.folder_name());
            let _ = std::fs::create_dir_all(&d);
            d
        } else {
            crate::storage_manager::ensure_media_category_dir(active_uin, category)
        };
        let existing_candidate = target_dir.join(&clean_name);
        if let Ok(dst_meta) = std::fs::symlink_metadata(&existing_candidate) {
            if dst_meta.is_file() && dst_meta.len() == src_meta.len() {
                skipped += 1;
                continue;
            }
        }
        let Ok((mut dst_file, _final_name, dest_path)) =
            crate::storage_manager::create_unique_file_atomic(&target_dir, &clean_name)
        else {
            skipped += 1;
            continue;
        };
        match std::fs::File::open(&src_path)
            .and_then(|mut src_file| std::io::copy(&mut src_file, &mut dst_file))
        {
            Ok(_) => copied += 1,
            Err(_) => {
                drop(dst_file);
                let _ = std::fs::remove_file(&dest_path);
                skipped += 1;
            }
        }
    }

    Ok((copied, skipped))
}

#[allow(clippy::too_many_arguments)]
fn migrate_from_zalo_pc_with_dirs(
    active_uin: &str,
    dst_db_path: &str,
    copy_received_files: bool,
    data_dir: Option<&std::path::Path>,
    received_files_dir: Option<&std::path::Path>,
    cache_wasm: bool,
    explicit_media_account_dir: Option<&std::path::Path>,
    extra_keys: &[String],
) -> Result<ZaloPcMigrationReport> {
    let mut report = ZaloPcMigrationReport {
        data_dir: data_dir.map(std::path::Path::to_path_buf),
        ..Default::default()
    };

    if cache_wasm {
        if let Ok(Some(wasm_path)) = crate::zproto_host::cache_wasm_from_installed_zalo_pc() {
            report.wasm_cached_path = Some(wasm_path);
        }
    }

    let mut pending_history_err: Option<anyhow::Error> = None;
    if let Some(d_dir) = data_dir {
        match import_history_from_path_for_account_with_keys(
            d_dir,
            dst_db_path,
            active_uin,
            extra_keys,
        ) {
            Ok(imp) => report.import = imp,
            Err(e) => pending_history_err = Some(e),
        }
    }

    if copy_received_files {
        if let Some(zrf_dir) = received_files_dir {
            let (copied, skipped) =
                migrate_received_files_into_dir(zrf_dir, active_uin, explicit_media_account_dir)?;
            report.media_files_copied = copied;
            report.media_files_skipped = skipped;
        }
    }

    if let Some(e) = pending_history_err {
        if report.wasm_cached_path.is_some()
            || report.media_files_copied > 0
            || report.media_files_skipped > 0
        {
            report.history_error = Some(format!("{e:#}"));
        } else {
            return Err(e);
        }
    }

    Ok(report)
}

/// Migrate history, WASM sync engine, and optional received media files from official Zalo PC.
pub fn migrate_from_zalo_pc(
    active_uin: &str,
    dst_db_path: &str,
    copy_received_files: bool,
) -> Result<ZaloPcMigrationReport> {
    migrate_from_zalo_pc_with_keys(active_uin, dst_db_path, copy_received_files, &[])
}

/// Like [`migrate_from_zalo_pc`], additionally prioritizing caller-supplied decryption keys
/// (such as `dkey` from Zalo's `getLoginInfo`) for Zalo PC's SQLCipher databases.
pub fn migrate_from_zalo_pc_with_keys(
    active_uin: &str,
    dst_db_path: &str,
    copy_received_files: bool,
    extra_keys: &[String],
) -> Result<ZaloPcMigrationReport> {
    let data_dir = default_zalo_pc_data_dir();
    let zrf_dir = default_zalo_received_files_dir(data_dir.as_deref());
    if data_dir.is_none()
        && zrf_dir.is_none()
        && !crate::zproto_host::has_installed_zalo_pc_app()
    {
        anyhow::bail!("Không tìm thấy dữ liệu hoặc ứng dụng Zalo PC trên máy này.");
    }
    migrate_from_zalo_pc_with_dirs(
        active_uin,
        dst_db_path,
        copy_received_files,
        data_dir.as_deref(),
        zrf_dir.as_deref(),
        true,
        None,
        extra_keys,
    )
}

/// Decrypt single official Zalo PC database bytes using PBKDF2-HMAC-SHA512 + AES-256-CBC (SQLCipher v4 profile).
pub fn try_decrypt_zalo_pc_database(bytes: &[u8]) -> Option<Vec<u8>> {
    let key = "de039414865b856ea650d3305b1f387f";
    decrypt_sqlcipher_bytes(bytes, key.as_bytes())
}

/// Decrypt SQLCipher v4 database pages with 80-byte reserve, 4096 page size, SHA-512 256k iterations.
pub fn decrypt_sqlcipher_bytes(bytes: &[u8], passphrase: &[u8]) -> Option<Vec<u8>> {
    use aes::cipher::{block_padding::NoPadding, BlockDecryptMut, KeyIvInit};

    type Aes256CbcDec = cbc::Decryptor<aes::Aes256>;

    if bytes.len() < 4096 {
        return None;
    }
    if bytes.starts_with(b"SQLite format 3\x00") {
        return Some(bytes.to_vec());
    }

    let salt = &bytes[0..16];
    // PBKDF2-HMAC-SHA512 256000 iterations -> 32-byte key
    let mut derived_key = [0u8; 32];
    pbkdf2_hmac_sha512(passphrase, salt, 256000, &mut derived_key);

    let page_size = 4096;
    let reserve = 80;
    let num_pages = bytes.len() / page_size;
    if num_pages == 0 {
        return None;
    }

    let mut out = Vec::with_capacity(bytes.len());
    for p in 0..num_pages {
        let page = &bytes[p * page_size..(p + 1) * page_size];
        let iv = &page[page_size - reserve..page_size - reserve + 16];
        let mut dec_buf;
        if p == 0 {
            dec_buf = page[16..page_size - reserve].to_vec();
            let decryptor = Aes256CbcDec::new((&derived_key).into(), iv.into());
            if decryptor
                .decrypt_padded_mut::<NoPadding>(&mut dec_buf)
                .is_err()
            {
                return None;
            }
            if dec_buf.len() < 16
                || dec_buf[0] != 0x10
                || dec_buf[1] != 0x00
                || !(1..=2).contains(&dec_buf[2])
                || !(1..=2).contains(&dec_buf[3])
            {
                return None;
            }
            if dec_buf[2] == 2 {
                dec_buf[2] = 1;
            }
            if dec_buf[3] == 2 {
                dec_buf[3] = 1;
            }
            out.extend_from_slice(b"SQLite format 3\x00");
            out.extend_from_slice(&dec_buf);
            out.extend(std::iter::repeat(0u8).take(reserve));
        } else {
            dec_buf = page[0..page_size - reserve].to_vec();
            let decryptor = Aes256CbcDec::new((&derived_key).into(), iv.into());
            if decryptor
                .decrypt_padded_mut::<NoPadding>(&mut dec_buf)
                .is_err()
            {
                return None;
            }
            out.extend_from_slice(&dec_buf);
            out.extend(std::iter::repeat(0u8).take(reserve));
        }
    }
    Some(out)
}

fn pbkdf2_hmac_sha512(password: &[u8], salt: &[u8], iterations: u32, output: &mut [u8]) {
    use sha2::{Digest, Sha512};
    let mut k = [0u8; 128];
    if password.len() > 128 {
        let h = Sha512::digest(password);
        k[..64].copy_from_slice(&h);
    } else {
        k[..password.len()].copy_from_slice(password);
    }
    let mut i_pad = [0x36u8; 128];
    let mut o_pad = [0x5cu8; 128];
    for i in 0..128 {
        i_pad[i] ^= k[i];
        o_pad[i] ^= k[i];
    }
    let mut base_inner = Sha512::new();
    base_inner.update(&i_pad);
    let mut base_outer = Sha512::new();
    base_outer.update(&o_pad);

    let hmac = |data: &[u8]| -> [u8; 64] {
        let mut inner = base_inner.clone();
        inner.update(data);
        let inner_hash = inner.finalize();

        let mut outer = base_outer.clone();
        outer.update(&inner_hash);
        let mut res = [0u8; 64];
        res.copy_from_slice(&outer.finalize());
        res
    };

    let mut salt_and_i = Vec::with_capacity(salt.len() + 4);
    salt_and_i.extend_from_slice(salt);
    salt_and_i.extend_from_slice(&1u32.to_be_bytes());

    let mut u = hmac(&salt_and_i);
    let mut t = u;

    for _ in 1..iterations {
        u = hmac(&u);
        for j in 0..64 {
            t[j] ^= u[j];
        }
    }
    let len = output.len().min(64);
    output[..len].copy_from_slice(&t[..len]);
}

fn decode_zalo_cipher_payload_with_meta(
    raw: &str,
    key: &str,
    mtype: i64,
) -> (String, serde_json::Map<String, serde_json::Value>) {
    if raw.is_empty() || key.is_empty() {
        return (raw.to_string(), serde_json::Map::new());
    }
    let s = if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) {
        if let Some(st) = val.as_str() {
            st.to_string()
        } else {
            raw.to_string()
        }
    } else {
        raw.to_string()
    };
    let key_chars: Vec<char> = key.chars().collect();
    let k_len = key_chars.len();
    let xored: String = s
        .chars()
        .enumerate()
        .map(|(i, c)| {
            let k = key_chars[i % k_len] as u32;
            let code = c as u32 ^ k;
            char::from_u32(code).unwrap_or(c)
        })
        .collect();
    if serde_json::from_str::<serde_json::Value>(&xored).is_ok() {
        return extract_zalo_message_text_and_meta(&xored, mtype);
    }
    if let Ok(plain_val) = serde_json::from_str::<serde_json::Value>(raw) {
        if plain_val.is_object() || plain_val.is_array() {
            return extract_zalo_message_text_and_meta(raw, mtype);
        }
    }
    extract_zalo_message_text_and_meta(&xored, mtype)
}

/// Convert Zalo `.jxl` URLs (`/jxl/` ... `.jxl?jxlstatus=1`) to standard JPEG URLs (`/jpg/` ... `.jpg`)
/// matching `QWlH.toJPGUrl` in `compact-app-pc.js:8396800`.
pub fn jxl_to_jpg_url(url: &str) -> String {
    if !url.contains("/jxl/") || !url.contains(".jxl") {
        return url.to_string();
    }
    let without_flag = url
        .replace("?jxlstatus=1&", "?")
        .replace("&jxlstatus=1", "")
        .replace("?jxlstatus=1", "");
    if without_flag.contains("e2esession=") {
        return without_flag;
    }
    without_flag
        .replace("/jxl/", "/jpg/")
        .replace(".jxl", ".jpg")
}

fn extract_zalo_message_text_and_meta(
    xored: &str,
    mtype: i64,
) -> (String, serde_json::Map<String, serde_json::Value>) {
    let mut meta = serde_json::Map::new();
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(xored) {
        if let Some(inner) = val.as_str() {
            return (inner.to_string(), meta);
        }
        if let Some(arr) = val.as_array() {
            for item in arr {
                let title = item
                    .get("title")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_default();
                let desc = item
                    .get("description")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_default();
                let href = item
                    .get("href")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_default();
                let thumb = item
                    .get("thumb")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_default();
                if !title.is_empty() || !desc.is_empty() {
                    if !href.is_empty() {
                        meta.insert("link_url".into(), serde_json::json!(href));
                    }
                    if !title.is_empty() {
                        meta.insert("link_title".into(), serde_json::json!(title));
                    }
                    if !desc.is_empty() {
                        meta.insert("link_desc".into(), serde_json::json!(desc));
                    }
                    if !thumb.is_empty() {
                        meta.insert("link_thumb".into(), serde_json::json!(thumb));
                    }
                    let txt = if !title.is_empty() { title } else { desc };
                    return (txt.to_string(), meta);
                }
            }
        }
        if mtype == 4 || val.get("catId").is_some() {
            if let Some(sid) = val
                .get("id")
                .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok()))
            {
                let cid = val
                    .get("catId")
                    .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok()))
                    .unwrap_or(0);
                let st = val
                    .get("type")
                    .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok()))
                    .unwrap_or(7);
                meta.insert("stickerId".into(), serde_json::json!(sid));
                meta.insert("cateId".into(), serde_json::json!(cid));
                meta.insert("type".into(), serde_json::json!(st));
                return ("[Nhãn dán]".to_string(), meta);
            }
        }
        // Photo (msgType == 2)
        if mtype == 2 || val.get("oriUrl").is_some() || val.get("thumbUrl").is_some() {
            let ori = jxl_to_jpg_url(
                val.get("oriUrl")
                    .or_else(|| val.get("normalUrl"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default(),
            );
            let thumb = jxl_to_jpg_url(
                val.get("thumbUrl")
                    .or_else(|| val.get("oriUrl"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default(),
            );
            let title = val
                .get("title")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("[Hình ảnh]");
            if !ori.is_empty() {
                meta.insert("link_url".into(), serde_json::json!(ori));
            }
            if !thumb.is_empty() {
                meta.insert("link_thumb".into(), serde_json::json!(thumb));
            }
            meta.insert("link_title".into(), serde_json::json!(title));
            meta.insert("link_src".into(), serde_json::json!("Hình ảnh Zalo"));
            return (title.to_string(), meta);
        }
        // Call bubble or link/file (msgType == 6, 18, 19)
        if let Some(action) = val.get("action").and_then(|v| v.as_str()) {
            if action == "recommened.calltime" {
                return ("📞 Cuộc gọi thoại/video".to_string(), meta);
            } else if action == "recommened.misscall" {
                return ("📞 Cuộc gọi nhỡ".to_string(), meta);
            }
        }
        let href = val.get("href").and_then(|v| v.as_str()).unwrap_or_default();
        let title = val
            .get("title")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty() && *s != "sendBubbleMessage")
            .unwrap_or_default();
        let desc = val
            .get("description")
            .or_else(|| val.get("desc"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty() && *s != "Cuộc gọi")
            .unwrap_or_default();
        let thumb = val
            .get("thumb")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if !href.is_empty() {
            meta.insert("link_url".into(), serde_json::json!(href));
        }
        if !title.is_empty() {
            meta.insert("link_title".into(), serde_json::json!(title));
        }
        if !desc.is_empty() {
            meta.insert("link_desc".into(), serde_json::json!(desc));
        }
        if !thumb.is_empty() {
            meta.insert("link_thumb".into(), serde_json::json!(thumb));
        }
        if !title.is_empty() {
            return (title.to_string(), meta);
        }
        if !desc.is_empty() {
            return (desc.to_string(), meta);
        }
        if !href.is_empty() {
            return (href.to_string(), meta);
        }
        if val.get("params").is_some() && val.get("childnumber").is_some() {
            return ("📢 Thông báo hệ thống Zalo".to_string(), meta);
        }
    }
    (xored.to_string(), meta)
}

fn import_official_zalo_pc_db(
    src_conn: &Connection,
    dst: &mut MessageStore,
    file_path: &std::path::Path,
    report: &mut ImportReport,
) -> Result<()> {
    let stem = file_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("import_pc");
    let cipher_key = "de039414865b856ea650d3305b1f387f";
    import_message_table(
        src_conn,
        dst,
        stem,
        stem,
        stem.starts_with('g'),
        cipher_key,
        report,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_msg(msg_id: &str, thread_id: &str, sender_name: &str, text: &str, ts: i64) -> StoredMessage {
        StoredMessage {
            msg_id: msg_id.to_string(),
            thread_id: thread_id.to_string(),
            sender_id: format!("uid-{msg_id}"),
            sender_name: sender_name.to_string(),
            text: text.to_string(),
            msg_type: "chat.text".to_string(),
            ts,
            is_outgoing: false,
            raw_json: "{}".to_string(),
        }
    }

    #[test]
    fn search_messages_escapes_trailing_backslashes_literally() {
        let mut store = MessageStore::open(":memory:").expect("open in-memory store");
        store
            .upsert_message(&sample_msg("m1", "t1", "Alice", r"C:\Users\alice\doc.pdf", 100))
            .unwrap();
        store
            .upsert_message(&sample_msg("m2", "t1", "Alice", r"C:\Users%foo", 200))
            .unwrap();

        let hits = store.search_messages(r"C:\Users\", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].msg_id, "m1");

        let adv_hits = store
            .search_messages_advanced(&parse_search_query(r"C:\Users\"), 10)
            .unwrap();
        assert_eq!(adv_hits.len(), 1);
        assert_eq!(adv_hits[0].msg_id, "m1");
    }

    #[test]
    fn search_messages_matches_vietnamese_unicode_case_insensitively() {
        let mut store = MessageStore::open(":memory:").expect("open in-memory store");
        store
            .upsert_message(&sample_msg(
                "m-vn",
                "t1",
                "Nguyễn Đức Anh",
                "Trao đổi cùng Đức Anh về kế hoạch",
                100,
            ))
            .unwrap();
        store
            .upsert_message(&sample_msg("m-other", "t1", "Trần Bình", "Tin nhắn khác", 200))
            .unwrap();

        let hits_text = store.search_messages("đức", 10).unwrap();
        assert_eq!(hits_text.len(), 1);
        assert_eq!(hits_text[0].msg_id, "m-vn");

        let hits_sender = store.search_messages("nguyễn", 10).unwrap();
        assert_eq!(hits_sender.len(), 1);
        assert_eq!(hits_sender[0].msg_id, "m-vn");

        let adv_hits = store
            .search_messages_advanced(&parse_search_query("from:nguyễn đức"), 10)
            .unwrap();
        assert_eq!(adv_hits.len(), 1);
        assert_eq!(adv_hits[0].msg_id, "m-vn");
    }

    #[test]
    fn recent_messages_for_returns_last_n_in_ascending_ts_order() {
        let mut store = MessageStore::open(":memory:").expect("open in-memory store");
        for i in 1..=5_i64 {
            store
                .upsert_message(&sample_msg(
                    &format!("m{i}"),
                    "t1",
                    "Alice",
                    &format!("msg {i}"),
                    i * 100,
                ))
                .unwrap();
        }
        store
            .upsert_message(&sample_msg("other", "t2", "Bob", "other thread", 999))
            .unwrap();

        assert!(store.recent_messages_for("", 5).unwrap().is_empty());
        assert!(store.recent_messages_for("t1", 0).unwrap().is_empty());

        let recent = store.recent_messages_for("t1", 2).unwrap();
        let ids: Vec<&str> = recent.iter().map(|m| m.msg_id.as_str()).collect();
        let timestamps: Vec<i64> = recent.iter().map(|m| m.ts).collect();
        assert_eq!(ids, vec!["m4", "m5"]);
        assert_eq!(timestamps, vec![400, 500]);
    }

    #[test]
    fn search_messages_in_thread_filters_escapes_and_orders_newest_first() {
        let mut store = MessageStore::open(":memory:").expect("open in-memory store");
        store
            .upsert_message(&sample_msg("m1", "t1", "Alice", "Deploy 100% done", 100))
            .unwrap();
        store
            .upsert_message(&sample_msg("m2", "t1", "Alice", "Deploy 1000 done", 200))
            .unwrap();
        store
            .upsert_message(&sample_msg("m3", "t1", "Bob", "DEPLOY 100% v2", 300))
            .unwrap();
        store
            .upsert_message(&sample_msg("m4", "t2", "Bob", "Deploy 100% other", 400))
            .unwrap();
        store
            .upsert_message(&sample_msg("m5", "t1", "Alice", r"path\to_file", 500))
            .unwrap();
        store
            .upsert_message(&sample_msg("m6", "t1", "Alice", "pathXtoYfile", 600))
            .unwrap();
        store
            .upsert_message(&sample_msg("m7", "t1", "Alice", "Kế hoạch của Đức", 700))
            .unwrap();
        store
            .upsert_message(&sample_msg("m8", "t2", "Alice", "Đức ở nhóm khác", 800))
            .unwrap();

        assert!(store.search_messages_in_thread("", "deploy", 10).unwrap().is_empty());
        assert!(store.search_messages_in_thread("t1", "   ", 10).unwrap().is_empty());
        assert!(store.search_messages_in_thread("t1", "deploy", 0).unwrap().is_empty());

        let pct_hits = store.search_messages_in_thread("t1", "100%", 10).unwrap();
        let pct_ids: Vec<&str> = pct_hits.iter().map(|m| m.msg_id.as_str()).collect();
        assert_eq!(pct_ids, vec!["m3", "m1"]);

        let limited = store.search_messages_in_thread("t1", "100%", 1).unwrap();
        assert_eq!(limited.len(), 1);
        assert_eq!(limited[0].msg_id, "m3");

        let esc_hits = store.search_messages_in_thread("t1", r"\to_", 10).unwrap();
        assert_eq!(esc_hits.len(), 1);
        assert_eq!(esc_hits[0].msg_id, "m5");

        let vn_hits = store.search_messages_in_thread("t1", "đức", 10).unwrap();
        assert_eq!(vn_hits.len(), 1);
        assert_eq!(vn_hits[0].msg_id, "m7");
    }

    #[test]
    fn sanitize_migrated_file_name_prefixes_windows_reserved_names() {
        use std::ffi::OsStr;
        assert_eq!(sanitize_migrated_file_name(OsStr::new("CON")), "_CON");
        assert_eq!(sanitize_migrated_file_name(OsStr::new("CON.pdf")), "_CON.pdf");
        assert_eq!(sanitize_migrated_file_name(OsStr::new("nul.txt")), "_nul.txt");
        assert_eq!(sanitize_migrated_file_name(OsStr::new("com1")), "_com1");
        assert_eq!(sanitize_migrated_file_name(OsStr::new("LPT9.log")), "_LPT9.log");
        assert_eq!(sanitize_migrated_file_name(OsStr::new("report.pdf")), "report.pdf");
        assert_eq!(sanitize_migrated_file_name(OsStr::new("...")), "zalo_migrated_file");
    }

    #[test]
    fn claim_due_saved_items_returns_due_once_then_empty() {
        let mut store = MessageStore::open(":memory:").expect("open in-memory store");
        store
            .upsert_message(&sample_msg("m1", "t1", "Alice", "due soon", 100))
            .unwrap();
        store
            .upsert_message(&sample_msg("m2", "t1", "Alice", "due later", 200))
            .unwrap();
        store
            .upsert_message(&sample_msg("m3", "t1", "Alice", "no deadline", 300))
            .unwrap();

        store.set_saved_note_due("m1", "t1", "note1", 1_000).unwrap();
        store.set_saved_note_due("m2", "t1", "note2", 2_000).unwrap();
        store.set_saved_note_due("m3", "t1", "note3", 0).unwrap();

        let first = store.claim_due_saved_items(1_500);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].msg_id, "m1");

        let repeat = store.claim_due_saved_items(1_500);
        assert!(repeat.is_empty());

        let second = store.claim_due_saved_items(2_000);
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].msg_id, "m2");

        assert!(store.claim_due_saved_items(2_500).is_empty());
        assert_eq!(store.list_saved_items().len(), 3);
    }

    #[test]
    fn v4_migration_heals_device_content_uri_rows_and_hydrate_updates_cached_thread() {
        let dir = std::env::temp_dir().join(format!(
            "ctdozlite_v4_heal_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("history.db");
        let db_str = db_path.to_string_lossy().into_owned();

        {
            let store = MessageStore::open(&db_str).unwrap();
            let v: i64 = store
                .conn
                .query_row("PRAGMA user_version", [], |r| r.get(0))
                .unwrap();
            assert_eq!(v, 4);
        }

        {
            let conn = Connection::open(&db_str).unwrap();
            conn.execute(
                "INSERT INTO messages (msg_id, thread_id, sender_id, sender_name, text, msg_type, ts, is_outgoing, raw_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    "m-uri-1",
                    "t-uri",
                    "100",
                    "Tôi",
                    "content://media/external/images/media/1000004975",
                    "webchat",
                    1_700_000_000_000i64,
                    1i64,
                    r#"{"link_url":"content://media/external/images/media/1000004975","link_thumb":"content://media/external/images/media/1000004975"}"#,
                ],
            )
            .unwrap();
            conn.execute_batch("PRAGMA user_version = 3;").unwrap();
        }

        let store = MessageStore::open(&db_str).unwrap();
        let mut cached = crate::chat::Thread {
            id: "t-uri".to_string(),
            name: "Test".to_string(),
            messages: vec![crate::chat::ChatMessage {
                id: "m-uri-1".to_string(),
                text: "content://media/external/images/media/1000004975".to_string(),
                link_url: Some("content://media/external/images/media/1000004975".to_string()),
                is_outgoing: true,
                ts: 1_700_000_000_000,
                ..Default::default()
            }],
            ..Default::default()
        };
        store.hydrate_single_thread(&mut cached, 50).unwrap();
        assert_eq!(cached.messages.len(), 1);
        let msg = &cached.messages[0];
        assert_eq!(msg.kind, crate::message_model::MessageKind::Photo);
        assert_eq!(msg.text, "[Hình ảnh]");
        assert_eq!(msg.link_src.as_deref(), Some("Hình ảnh Zalo"));
        assert_eq!(msg.link_url, None);
        assert_eq!(msg.link_thumb, None);

        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn xor_encode_payload(plain: &str, key: &str) -> String {
        let kc: Vec<char> = key.chars().collect();
        plain
            .chars()
            .enumerate()
            .map(|(i, c)| char::from_u32((c as u32) ^ (kc[i % kc.len()] as u32)).unwrap())
            .collect()
    }

    fn create_official_zalo_pc_sqlite(path: &std::path::Path, msg_id: &str, text: &str, xor_key: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE message (
                msgId TEXT,
                cliMsgId TEXT,
                fromUid TEXT,
                toUid TEXT,
                dName TEXT,
                msgType INTEGER,
                sendDttm TEXT,
                message TEXT,
                quote TEXT
            );",
        )
        .unwrap();
        let xored = xor_encode_payload(text, xor_key);
        conn.execute(
            "INSERT INTO message (msgId, cliMsgId, fromUid, toUid, dName, msgType, sendDttm, message, quote)
             VALUES (?1, ?2, '999', '111', 'Alice', 1, '1700000000', ?3, NULL)",
            params![msg_id, msg_id, xored],
        )
        .unwrap();
    }

    #[test]
    fn import_history_isolates_zalo_pc_account_uins_and_keeps_aux_dbs_readonly() {
        let root = std::env::temp_dir().join(format!(
            "ctdozlite_uin_isolation_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        let aux_db = root.join("Storage.db");
        let aux_conn = Connection::open(&aux_db).unwrap();
        aux_conn
            .execute_batch("CREATE TABLE kv (k TEXT PRIMARY KEY, v TEXT);")
            .unwrap();
        drop(aux_conn);

        let fallback_key = "de039414865b856ea650d3305b1f387f";
        create_official_zalo_pc_sqlite(
            &root
                .join("Database")
                .join("_production")
                .join("111111")
                .join("Core")
                .join("Message")
                .join("555.db"),
            "msg-111",
            "\"Tin nhắn acc 111\"",
            fallback_key,
        );
        create_official_zalo_pc_sqlite(
            &root
                .join("Database")
                .join("_production")
                .join("222222")
                .join("Core")
                .join("Message")
                .join("666.db"),
            "msg-222",
            "\"Tin nhắn acc 222\"",
            fallback_key,
        );

        let dst_db = root.join("dst_111.db");
        let report = import_history_from_path_for_account(
            &root,
            dst_db.to_string_lossy().as_ref(),
            "111111",
        )
        .unwrap();
        assert_eq!(report.messages_imported, 1);
        assert_eq!(report.other_account_uins_found, vec!["222222".to_string()]);

        let store = MessageStore::open(dst_db.to_string_lossy().as_ref()).unwrap();
        assert_eq!(store.recent_messages_for("555", 10).unwrap().len(), 1);
        assert!(store.recent_messages_for("666", 10).unwrap().is_empty());

        let aux_check = open_sqlite_readonly(&aux_db).unwrap();
        let has_messages: bool = aux_check
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type='table' AND name='messages'",
                [],
                |_| Ok(true),
            )
            .unwrap_or(false);
        assert!(!has_messages, "auxiliary SQLite DB must not be modified");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn recover_zalo_localstorage_key_handles_arbitrary_version_digits_across_entries() {
        let root = std::env::temp_dir().join(format!(
            "ctdozlite_key_recovery_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let ldb_dir = root
            .join("Partitions")
            .join("zalo")
            .join("Local Storage")
            .join("leveldb");
        std::fs::create_dir_all(&ldb_dir).unwrap();

        let key = "0123456789abcdef0123456789abcdef";
        let plain1 = "{\"version\":1,\"list_recent\":[{\"id\":\"thread_alpha\"}]}";
        let plain2 = "{\"version\":2345,\"list_recent\":[{\"id\":\"thread_beta\"}]}";
        let enc1 = xor_encode_payload(plain1, key);
        let enc2 = xor_encode_payload(plain2, key);

        let mut blob: Vec<u8> = Vec::new();
        for enc in [enc1, enc2] {
            for u in "z_ecrp_".encode_utf16() {
                blob.extend_from_slice(&u.to_le_bytes());
            }
            for u in enc.encode_utf16() {
                blob.extend_from_slice(&u.to_le_bytes());
            }
        }
        std::fs::write(ldb_dir.join("000003.log"), &blob).unwrap();

        let cands = recover_zalo_localstorage_key_candidates(&root);
        assert!(
            cands.contains(&key.to_string()),
            "expected recovered key {key} in candidates {cands:?}"
        );
        assert_eq!(recover_zalo_localstorage_key(&root), key);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn detect_and_migrate_zalo_pc_copies_media_and_skips_duplicates() {
        let _serial = crate::storage_manager::lock_storage_test_serial();
        let root = std::env::temp_dir().join(format!(
            "ctdozlite_zalo_pc_migrate_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let data_dir = root.join("ZaloData");
        let zrf_dir = root.join("ZaloReceivedFiles");
        let dest_media = root.join("ctdozlite_media_111111");
        let dst_db = root.join("history_111111.db");

        create_official_zalo_pc_sqlite(
            &data_dir
                .join("Database")
                .join("_production")
                .join("111111")
                .join("Core")
                .join("Message")
                .join("777.db"),
            "msg-777",
            "\"Chào mừng chuyển dữ liệu\"",
            "de039414865b856ea650d3305b1f387f",
        );
        std::fs::create_dir_all(zrf_dir.join("sub")).unwrap();
        std::fs::write(zrf_dir.join("photo.jpg"), b"fake-jpeg-bytes").unwrap();
        std::fs::write(zrf_dir.join("sub").join("report.pdf"), b"fake-pdf-bytes").unwrap();

        let det = detect_zalo_pc_in(
            Some(&data_dir),
            Some(&zrf_dir),
            "111111",
            true,
            false,
        );
        assert!(det.active_uin_present);
        assert_eq!(det.account_uins, vec!["111111".to_string()]);
        assert_eq!(det.message_db_count, 1);
        assert_eq!(det.received_files_count, 2);

        let first = migrate_from_zalo_pc_with_dirs(
            "111111",
            dst_db.to_string_lossy().as_ref(),
            true,
            Some(&data_dir),
            Some(&zrf_dir),
            false,
            Some(&dest_media),
            &[],
        )
        .unwrap();
        assert_eq!(first.import.messages_imported, 1);
        assert_eq!(first.media_files_copied, 2);
        assert_eq!(first.media_files_skipped, 0);
        assert!(first.history_error.is_none());
        assert!(dest_media.join("Photos").join("photo.jpg").is_file());
        assert!(dest_media.join("Files").join("report.pdf").is_file());

        let second = migrate_from_zalo_pc_with_dirs(
            "111111",
            dst_db.to_string_lossy().as_ref(),
            true,
            Some(&data_dir),
            Some(&zrf_dir),
            false,
            Some(&dest_media),
            &[],
        )
        .unwrap();
        assert_eq!(second.media_files_copied, 0);
        assert_eq!(second.media_files_skipped, 2);
        assert!(second.history_error.is_none());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn migrate_zalo_pc_surfaces_history_error_on_partial_media_success() {
        let _serial = crate::storage_manager::lock_storage_test_serial();
        let root = std::env::temp_dir().join(format!(
            "ctdozlite_zalo_pc_partial_err_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let corrupt_data_dir = root.join("CorruptZaloData");
        let zrf_dir = root.join("ZaloReceivedFiles");
        let dest_media = root.join("ctdozlite_media_222222");
        let corrupt_dst_db = root.join("unreadable_dst.db");

        std::fs::create_dir_all(&corrupt_data_dir).unwrap();
        std::fs::write(corrupt_data_dir.join("broken.db"), b"not-a-valid-sqlite-db").unwrap();
        std::fs::create_dir_all(&zrf_dir).unwrap();
        std::fs::write(zrf_dir.join("doc.pdf"), b"valid-received-file").unwrap();
        std::fs::create_dir_all(&corrupt_dst_db).unwrap();

        let partial = migrate_from_zalo_pc_with_dirs(
            "222222",
            corrupt_dst_db.to_string_lossy().as_ref(),
            true,
            Some(&corrupt_data_dir),
            Some(&zrf_dir),
            false,
            Some(&dest_media),
            &[],
        )
        .expect("partial migration with copied media must succeed while recording history_error");
        assert_eq!(partial.media_files_copied, 1);
        assert!(
            partial.history_error.is_some(),
            "history DB failure must be surfaced in report.history_error"
        );

        let empty_zrf = root.join("EmptyReceivedFiles");
        std::fs::create_dir_all(&empty_zrf).unwrap();
        let full_fail = migrate_from_zalo_pc_with_dirs(
            "222222",
            corrupt_dst_db.to_string_lossy().as_ref(),
            true,
            Some(&corrupt_data_dir),
            Some(&empty_zrf),
            false,
            Some(&dest_media),
            &[],
        );
        assert!(
            full_fail.is_err(),
            "migration must still return Err when neither WASM nor files succeeded"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sqlcipher_v4_wal_db_decrypts_with_account_dkey_and_imports_messages() {
        use aes::cipher::{block_padding::NoPadding, BlockEncryptMut, KeyIvInit};
        type Aes256CbcEnc = cbc::Encryptor<aes::Aes256>;

        let _serial = crate::storage_manager::lock_storage_test_serial();
        let root = std::env::temp_dir().join(format!(
            "ctdozlite_sqlcipher_dkey_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let dkey = "a1b2c3d4e5f60718293a4b5c6d7e8f90";
        let plain_db = root.join("plain_777.db");
        std::fs::create_dir_all(&root).unwrap();
        {
            let conn = Connection::open(&plain_db).unwrap();
            conn.execute_batch("PRAGMA page_size = 4096; PRAGMA user_version = 1;")
                .unwrap();
        }
        let mut init_raw = std::fs::read(&plain_db).unwrap();
        assert_eq!(init_raw.len(), 4096);
        init_raw[20] = 80;
        let usable = (4096u16 - 80).to_be_bytes();
        init_raw[105] = usable[0];
        init_raw[106] = usable[1];
        std::fs::write(&plain_db, &init_raw).unwrap();
        create_official_zalo_pc_sqlite(&plain_db, "msg-dkey-1", "\"Xin chào qua dkey\"", dkey);
        let mut raw = std::fs::read(&plain_db).unwrap();
        let page_size = 4096usize;
        let reserve = 80usize;
        assert!(raw.len() >= page_size && raw.len() % page_size == 0);
        assert_eq!(raw[20], 80);
        raw[18] = 2;
        raw[19] = 2;

        let salt = [0x42u8; 16];
        let mut derived_key = [0u8; 32];
        pbkdf2_hmac_sha512(dkey.as_bytes(), &salt, 256000, &mut derived_key);
        let iv = [0x11u8; 16];
        let mut enc_bytes = Vec::with_capacity(raw.len());
        for (p_idx, chunk) in raw.chunks(page_size).enumerate() {
            let mut page_out = vec![0u8; page_size];
            if p_idx == 0 {
                page_out[0..16].copy_from_slice(&salt);
                let mut body = chunk[16..page_size - reserve].to_vec();
                let body_len = body.len();
                let enc = Aes256CbcEnc::new((&derived_key).into(), (&iv).into());
                enc.encrypt_padded_mut::<NoPadding>(&mut body, body_len)
                    .unwrap();
                page_out[16..page_size - reserve].copy_from_slice(&body);
            } else {
                let mut body = chunk[0..page_size - reserve].to_vec();
                let body_len = body.len();
                let enc = Aes256CbcEnc::new((&derived_key).into(), (&iv).into());
                enc.encrypt_padded_mut::<NoPadding>(&mut body, body_len)
                    .unwrap();
                page_out[0..page_size - reserve].copy_from_slice(&body);
            }
            page_out[page_size - reserve..page_size - reserve + 16].copy_from_slice(&iv);
            enc_bytes.extend_from_slice(&page_out);
        }

        let decrypted = decrypt_sqlcipher_bytes(&enc_bytes, dkey.as_bytes())
            .expect("dkey must decrypt SQLCipher v4 WAL-mode DB");
        assert!(decrypted.starts_with(b"SQLite format 3\x00"));
        assert_eq!(decrypted[18], 1, "WAL write version normalized to 1");
        assert_eq!(decrypted[19], 1, "WAL read version normalized to 1");
        assert!(decrypt_sqlcipher_bytes(&enc_bytes, b"wrong_key_0000000000000000000000").is_none());

        let data_dir = root.join("ZaloData");
        let enc_db_path = data_dir
            .join("Database")
            .join("_production")
            .join("333333")
            .join("Core")
            .join("Message")
            .join("888.db");
        std::fs::create_dir_all(enc_db_path.parent().unwrap()).unwrap();
        std::fs::write(&enc_db_path, &enc_bytes).unwrap();
        let dst_db = root.join("history_333333.db");

        let report = migrate_from_zalo_pc_with_dirs(
            "333333",
            dst_db.to_string_lossy().as_ref(),
            false,
            Some(&data_dir),
            None,
            false,
            None,
            &[dkey.to_string()],
        )
        .unwrap();
        assert_eq!(report.import.encrypted_dbs_skipped, 0);
        assert_eq!(report.import.messages_imported, 1);

        let store = MessageStore::open(dst_db.to_string_lossy().as_ref()).unwrap();
        let msgs = store.recent_messages_for("888", 10).unwrap();
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].text, "Xin chào qua dkey");

        let _ = std::fs::remove_dir_all(&root);
    }
}

//! Telegram ↔ Zalo bridge (`--tg-bridge`).
//!
//! Chat with Zalo counterparts entirely from Telegram; Telegram keeps files
//! forever, local disk is only a transfer buffer with a fixed quota.
//!
//! - Zalo → Telegram: hook into the agent poll loop; new messages (+attachments)
//!   download to `data_dir/bridge/<tid>/` then forward via Bot API.
//! - Telegram → Zalo: long-poll updates, filter echo (`via_bridge`), send via
//!   existing Zalo APIs (chunked upload with resume offsets).
//! - `bridge_files` SQLite table maps msg ↔ path ↔ tg_file_id ↔ zalo_url.
//!   Quota LRU evicts files (keeps rows); a lone file bigger than free space
//!   is refused up front.
//!
//! Auth: `TELEGRAM_BOT_TOKEN` env (or `zlite --auth` Keychain in later step);
//! only `TELEGRAM_OWNER_ID` may control the bridge.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// `"<tg_chat_id>:<zalo_thread_id>,..."` (tg side may be `chat_id/topic_id`).
pub type TopicMap = HashMap<String, String>;

pub fn parse_topic_map(s: &str) -> TopicMap {
    let mut m = TopicMap::new();
    for pair in s.split(',') {
        if let Some((a, b)) = pair.split_once(':') {
            let (a, b) = (a.trim().to_string(), b.trim().to_string());
            if !a.is_empty() && !b.is_empty() {
                m.insert(a, b);
            }
        }
    }
    m
}

/// Sanitize an untrusted bridge attachment filename against path traversal and control bytes.
pub fn sanitize_bridge_filename(raw: &str) -> String {
    let normalized = raw.replace('\\', "/");
    let segment = normalized.rsplit('/').next().unwrap_or("");
    if matches!(segment.trim(), "" | "." | "..") {
        return "file.bin".to_string();
    }
    let mut s: String = segment
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control()
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    while s.contains("..") {
        s = s.replace("..", "_");
    }
    let trimmed = s.trim_matches(|c: char| c.is_whitespace() || c == '.');
    let truncated: String = trimmed.chars().take(120).collect();
    let final_name = truncated.trim_matches(|c: char| c.is_whitespace() || c == '.');
    if final_name.is_empty() {
        "file.bin".to_string()
    } else {
        final_name.to_string()
    }
}

fn resolve_effective_owner(owner_id: i64, env_val: Option<&str>) -> i64 {
    if owner_id > 0 {
        owner_id
    } else {
        env_val
            .and_then(|v| v.trim().parse::<i64>().ok())
            .filter(|&id| id > 0)
            .unwrap_or(0)
    }
}

pub fn bridge_dir(data_dir: &std::path::Path, thread_id: &str) -> PathBuf {
    // Sanitize thread id for a directory name.
    let safe: String = thread_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    data_dir.join("bridge").join(safe)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BridgeFile {
    pub msg_id: String,
    pub thread_id: String,
    pub path: String,
    pub tg_file_id: String,
    pub zalo_url: String,
    pub bytes: u64,
    pub offset: u64,
    pub done: bool,
    pub last_access: i64,
}

/// Ensure `bytes_needed` fit in quota: LRU-evict finished files (oldest
/// `last_access` first) until usage drops to 70%, skipping in-progress ones.
/// Returns Err when even empty quota cannot fit (single file too big).
pub fn ensure_quota(
    store: &mut crate::store::MessageStore,
    quota_bytes: u64,
    bytes_needed: u64,
) -> Result<()> {
    if bytes_needed > quota_bytes {
        anyhow::bail!("file quá lớn cho quota ({bytes_needed} > {quota_bytes} byte)");
    }
    let mut files = store.bridge_files_all()?;
    let mut used: u64 = files.iter().map(|f| f.bytes).sum();
    if used + bytes_needed <= quota_bytes {
        return Ok(());
    }
    files.sort_by_key(|f| f.last_access);
    let target = quota_bytes * 70 / 100;
    for f in files {
        if used + bytes_needed <= target {
            break;
        }
        if !f.done {
            continue; // never evict an in-progress upload
        }
        let _ = std::fs::remove_file(&f.path);
        store.bridge_file_delete(&f.msg_id)?;
        used = used.saturating_sub(f.bytes);
    }
    if used + bytes_needed > quota_bytes {
        anyhow::bail!("quota đầy ngay cả sau khi xả LRU");
    }
    Ok(())
}

/// Maximum size in bytes for a single Telegram Bot API JSON response (8 MiB).
const MAX_TG_API_JSON_BYTES: usize = 8 * 1024 * 1024;

static TG_HTTP_CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
static BRIDGE_MEDIA_CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();

fn get_or_init_no_redirect_client(
    slot: &'static std::sync::OnceLock<reqwest::Client>,
    timeout_secs: u64,
) -> Result<&'static reqwest::Client> {
    if let Some(client) = slot.get() {
        return Ok(client);
    }
    let built = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .build()?;
    Ok(slot.get_or_init(|| built))
}

fn bridge_media_http_client() -> Result<&'static reqwest::Client> {
    if let Some(client) = BRIDGE_MEDIA_CLIENT.get() {
        return Ok(client);
    }
    let built = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(120))
        .dns_resolver(std::sync::Arc::new(crate::session::PublicDnsResolver))
        .build()?;
    Ok(BRIDGE_MEDIA_CLIENT.get_or_init(|| built))
}

fn redact_tg_token(text: &str, token: &str) -> String {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return text.to_string();
    }
    let mut out = text
        .replace(&format!("bot{trimmed}"), "bot<REDACTED>")
        .replace(trimmed, "<REDACTED>");
    if trimmed.contains(':') {
        let enc_upper = trimmed.replace(':', "%3A");
        let enc_lower = trimmed.replace(':', "%3a");
        out = out
            .replace(&format!("bot{enc_upper}"), "bot<REDACTED>")
            .replace(&enc_upper, "<REDACTED>")
            .replace(&format!("bot{enc_lower}"), "bot<REDACTED>")
            .replace(&enc_lower, "<REDACTED>");
    }
    out
}

fn is_safe_tg_file_path(fp: &str) -> bool {
    !fp.is_empty()
        && !fp.starts_with('/')
        && !fp.contains("..")
        && !fp.contains('\\')
        && !fp.contains(['?', '#'])
        && !fp.chars().any(|c| c.is_control() || c.is_whitespace())
}

async fn read_response_bytes_bounded(
    mut resp: reqwest::Response,
    max_bytes: usize,
    label: &str,
) -> Result<Vec<u8>> {
    if resp.content_length().is_some_and(|len| len > max_bytes as u64) {
        anyhow::bail!("{label} exceeds {max_bytes} bytes");
    }
    let cap = resp
        .content_length()
        .and_then(|len| usize::try_from(len).ok())
        .map(|len| len.min(max_bytes).min(64 * 1024))
        .unwrap_or(0);
    let mut buf = Vec::with_capacity(cap);
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| anyhow::anyhow!("{}", e.without_url()))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            anyhow::bail!("{label} exceeds {max_bytes} bytes");
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

async fn read_json_bounded(
    resp: reqwest::Response,
    max_bytes: usize,
    token: &str,
) -> Result<serde_json::Value> {
    let bytes = read_response_bytes_bounded(resp, max_bytes, "telegram API response")
        .await
        .map_err(|e| anyhow::anyhow!("{}", redact_tg_token(&e.to_string(), token)))?;
    serde_json::from_slice(&bytes)
        .map_err(|e| anyhow::anyhow!("{}", redact_tg_token(&e.to_string(), token)))
}

/// Minimal Telegram Bot API client (long-poll + send). No extra deps.
#[derive(Debug, Clone)]
pub struct TgClient {
    pub base: String,
    pub token: String,
    client: reqwest::Client,
}

impl TgClient {
    pub fn new(token: &str) -> Result<Self> {
        if token.trim().is_empty() {
            anyhow::bail!("thiếu TELEGRAM_BOT_TOKEN");
        }
        let client = get_or_init_no_redirect_client(&TG_HTTP_CLIENT, 60)?.clone();
        Ok(Self {
            base: "https://api.telegram.org".into(),
            token: token.trim().to_string(),
            client,
        })
    }

    fn url(&self, method: &str) -> String {
        format!("{}/bot{}/{method}", self.base, self.token)
    }

    fn sanitize_req_err(&self, err: reqwest::Error) -> anyhow::Error {
        let msg = err.without_url().to_string();
        anyhow::anyhow!("{}", redact_tg_token(&msg, &self.token))
    }

    pub async fn get_updates(&self, offset: i64, timeout_secs: u64) -> Result<Vec<TgUpdate>> {
        let resp = self
            .client
            .get(self.url("getUpdates"))
            .query(&[("offset", offset.to_string()), ("timeout", timeout_secs.to_string())])
            .send()
            .await
            .map_err(|e| self.sanitize_req_err(e))?;
        if !resp.status().is_success() {
            anyhow::bail!("telegram getUpdates HTTP {}", resp.status());
        }
        let v = read_json_bounded(resp, MAX_TG_API_JSON_BYTES, &self.token).await?;
        if v.get("ok").and_then(|o| o.as_bool()) != Some(true) {
            anyhow::bail!("telegram getUpdates ok=false");
        }
        let out = v
            .get("result")
            .and_then(|r| r.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|u| serde_json::from_value::<TgUpdate>(u.clone()).ok())
                    .collect()
            })
            .unwrap_or_default();
        Ok(out)
    }

    /// Create a forum topic, returns topic id. Requires supergroup with forum enabled.
    pub async fn create_topic(&self, chat: &str, name: &str) -> Result<i64> {
        let resp = self
            .client
            .post(self.url("createForumTopic"))
            .json(&serde_json::json!({"chat_id": chat, "name": name}))
            .send()
            .await
            .map_err(|e| self.sanitize_req_err(e))?;
        let v = read_json_bounded(resp, MAX_TG_API_JSON_BYTES, &self.token).await?;
        v.pointer("/result/message_thread_id")
            .and_then(|m| m.as_i64())
            .ok_or_else(|| {
                let snippet: String = v.to_string().chars().take(200).collect();
                anyhow::anyhow!(
                    "createForumTopic failed: {}",
                    redact_tg_token(&snippet, &self.token)
                )
            })
    }

}


/// Outbound Telegram job — queued to preserve order + survive rate-limits.
/// Album grouping (PR2) batches adjacent photo jobs before flushing.
#[derive(Debug, Clone)]
pub enum TgJob {
    Text {
        chat: String,
        thread: Option<i64>,
        text: String,
        reply_to: Option<i64>,
    },
    File {
        chat: String,
        thread: Option<i64>,
        path: String,
        caption: String,
        is_photo: bool,
    },
}

impl TgJob {
    fn key(&self) -> String {
        match self {
            TgJob::Text { chat, thread, .. } => format!("{chat}:{}", thread.unwrap_or(0)),
            TgJob::File { chat, thread, .. } => format!("{chat}:{}", thread.unwrap_or(0)),
        }
    }
}

/// Serial sender: 1 worker, FIFO per chat+thread, retry with backoff on 429/5xx.
/// Returned TG msg ids in order (0 = failed after retries, logged not lost silently).
pub async fn flush_queue(tg: &TgClient, jobs: Vec<TgJob>, dry_run: bool) -> Vec<i64> {
    use std::collections::HashMap;
    // Group preserving first-seen order.
    let mut order: Vec<String> = Vec::new();
    let mut by_key: HashMap<String, Vec<TgJob>> = HashMap::new();
    for j in jobs {
        let k = j.key();
        if !by_key.contains_key(&k) {
            order.push(k.clone());
        }
        by_key.entry(k).or_default().push(j);
    }
    let mut out = Vec::new();
    for k in order {
        let list = by_key.remove(&k).unwrap_or_default();
        for job in list {
            let r = send_job_with_retry(tg, &job, dry_run).await;
            match r {
                Ok(mid) => out.push(mid),
                Err(e) => {
                    eprintln!("[bridge] tg send FAIL {k}: {}", redact_tg_token(&e.to_string(), &tg.token));
                    out.push(0);
                }
            }
        }
    }
    out
}

async fn send_job_with_retry(tg: &TgClient, job: &TgJob, dry_run: bool) -> Result<i64> {
    if dry_run {
        match job {
            TgJob::Text { chat, thread, text, .. } => {
                println!("[bridge dry] TG.send chat={chat} topic={thread:?} :: {}", text.chars().take(80).collect::<String>());
            }
            TgJob::File { chat, thread, path, caption, .. } => {
                println!("[bridge dry] TG.sendFile chat={chat} topic={thread:?} {path} :: {caption}");
            }
        }
        return Ok(-1);
    }
    let mut wait_ms = 1000u64;
    for attempt in 0..5 {
        let r = match job {
            TgJob::Text { chat, thread, text, reply_to } => {
                tg.send_text(chat, *thread, text, *reply_to).await
            }
            TgJob::File { chat, thread, path, caption, is_photo } => {
                tg.send_file(chat, *thread, std::path::Path::new(path), caption, *is_photo)
                    .await
                    .map(|(mid, _)| mid)
            }
        };
        match r {
            Ok(mid) => return Ok(mid),
            Err(e) => {
                let s = e.to_string();
                let retryable = s.contains("429") || s.contains("500") || s.contains("502") || s.contains("503") || s.contains("timeout");
                if !retryable || attempt == 4 {
                    return Err(e);
                }
                tokio::time::sleep(std::time::Duration::from_millis(wait_ms)).await;
                wait_ms = (wait_ms * 2).min(16_000);
            }
        }
    }
    unreachable!()
}

impl TgClient {
    /// True if chat is a forum supergroup (topics available).
    pub async fn is_forum(&self, chat: &str) -> bool {
        let resp = match self.client.get(self.url("getChat")).query(&[("chat_id", chat)]).send().await {
            Ok(r) => r,
            Err(_) => return false,
        };
        let v = read_json_bounded(resp, MAX_TG_API_JSON_BYTES, &self.token)
            .await
            .unwrap_or(serde_json::Value::Null);
        v.pointer("/result/is_forum").and_then(|b| b.as_bool()).unwrap_or(false)
    }

    pub async fn send_text(&self, chat: &str, thread: Option<i64>, text: &str, reply_to: Option<i64>) -> Result<i64> {
        let mut body = serde_json::json!({"chat_id": chat, "text": text});
        if let Some(t) = thread {
            body["message_thread_id"] = t.into();
        }
        if let Some(r) = reply_to {
            body["reply_parameters"] = serde_json::json!({"message_id": r});
        }
        let resp = self
            .client
            .post(self.url("sendMessage"))
            .json(&body)
            .send()
            .await
            .map_err(|e| self.sanitize_req_err(e))?;
        let v = read_json_bounded(resp, MAX_TG_API_JSON_BYTES, &self.token).await?;
        Self::msg_id(&v).map_err(|e| anyhow::anyhow!("{}", redact_tg_token(&e.to_string(), &self.token)))
    }

    /// Guess MIME from extension (offline-safe, no extra deps).
    pub fn guess_mime(path: &std::path::Path) -> String {
        match path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            "mp4" => "video/mp4",
            "pdf" => "application/pdf",
            "zip" => "application/zip",
            _ => "application/octet-stream",
        }
        .to_string()
    }

    /// Hand-built multipart/form-data (avoids reqwest `multipart` feature).
    fn multipart_body(
        boundary: &str,
        fields: &[(&str, &str)],
        file_field: &str,
        fname: &str,
        mime: &str,
        bytes: &[u8],
    ) -> Vec<u8> {
        let mut b = Vec::with_capacity(bytes.len() + 512);
        let safe_file_field: String = file_field
            .chars()
            .filter(|&c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
            .collect();
        let safe_fname = sanitize_bridge_filename(fname);
        for (k, v) in fields {
            let safe_k: String = k
                .chars()
                .filter(|&c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
                .collect();
            b.extend_from_slice(
                format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{safe_k}\"\r\n\r\n{v}\r\n")
                    .as_bytes(),
            );
        }
        b.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{safe_file_field}\"; filename=\"{safe_fname}\"\r\nContent-Type: {mime}\r\n\r\n").as_bytes(),
        );
        b.extend_from_slice(bytes);
        b.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        b
    }

    pub async fn send_file(
        &self,
        chat: &str,
        thread: Option<i64>,
        path: &std::path::Path,
        caption: &str,
        is_photo: bool,
    ) -> Result<(i64, String)> {
        let bytes = std::fs::read(path)
            .with_context(|| format!("đọc file bridge {}", path.display()))?;
        let fname = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file.bin")
            .to_string();
        let mime = Self::guess_mime(path);
        let boundary = format!("zlite{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        let mut fields = vec![("chat_id", chat), ("caption", caption)];
        let thread_s;
        if let Some(t) = thread {
            thread_s = t.to_string();
            fields.push(("message_thread_id", &thread_s));
        }
        let body = Self::multipart_body(
            &boundary,
            &fields,
            if is_photo { "photo" } else { "document" },
            &fname,
            &mime,
            &bytes,
        );
        let method = if is_photo { "sendPhoto" } else { "sendDocument" };
        let resp = self
            .client
            .post(self.url(method))
            .header("Content-Type", format!("multipart/form-data; boundary={boundary}"))
            .body(body)
            .send()
            .await
            .map_err(|e| self.sanitize_req_err(e))?;
        let v = read_json_bounded(resp, MAX_TG_API_JSON_BYTES, &self.token).await?;
        let mid = Self::msg_id(&v)
            .map_err(|e| anyhow::anyhow!("{}", redact_tg_token(&e.to_string(), &self.token)))?;
        let fid = v
            .pointer("/result/photo/2/file_id")
            .or_else(|| v.pointer("/result/photo/0/file_id"))
            .or_else(|| v.pointer("/result/document/file_id"))
            .and_then(|f| f.as_str())
            .unwrap_or("")
            .to_string();
        Ok((mid, fid))
    }

    fn msg_id(v: &serde_json::Value) -> Result<i64> {
        v.get("ok")
            .and_then(|o| o.as_bool())
            .filter(|&o| o)
            .ok_or_else(|| anyhow::anyhow!("telegram ok=false: {}", v.to_string().chars().take(200).collect::<String>()))?;
        v.get("result")
            .and_then(|r| r.get("message_id"))
            .and_then(|m| m.as_i64())
            .ok_or_else(|| anyhow::anyhow!("telegram: missing message_id"))
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TgUpdate {
    #[serde(default)]
    pub update_id: i64,
    pub message: Option<TgMessage>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TgReplyTo {
    #[serde(default)]
    pub message_id: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TgMessage {
    #[serde(default)]
    pub message_id: i64,
    #[serde(default)]
    pub reply_to_message: Option<TgReplyTo>,
    #[serde(default)]
    pub chat: TgChat,
    #[serde(default)]
    pub from: Option<TgUser>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub caption: String,
    pub photo: Option<Vec<TgPhoto>>,
    pub document: Option<TgDoc>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TgChat {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub message_thread_id: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TgUser {
    #[serde(default)]
    pub id: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TgPhoto {
    #[serde(default)]
    pub file_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TgDoc {
    #[serde(default)]
    pub file_id: String,
    #[serde(default)]
    pub file_name: String,
}

/// Split `"<chat>[/<topic>]..."` key into chat id + optional topic.
pub fn split_tg_target(key: &str) -> (String, Option<i64>) {
    if let Some((c, t)) = key.split_once('/') {
        (c.to_string(), t.parse::<i64>().ok())
    } else {
        (key.to_string(), None)
    }
}

/// Bridge runtime: poll Zalo (reuse agent primitives) + Telegram long-poll.
/// Runs until Ctrl-C. `--dry-run` logs without sending either way.
pub async fn run_bridge_loop(
    session: crate::session::Session,
    db_path: String,
    data_dir: PathBuf,
    quota_bytes: u64,
    topic_map: TopicMap,
    owner_id: i64,
    dry_run: bool,
) -> Result<()> {
    run_bridge_loop_inner(session, db_path, data_dir, quota_bytes, topic_map, owner_id, dry_run, false).await
}

/// Full loop with explicit media switch (PR1: text-only default).
#[allow(clippy::too_many_arguments)]
pub async fn run_bridge_loop_full(
    session: crate::session::Session,
    db_path: String,
    data_dir: PathBuf,
    quota_bytes: u64,
    topic_map: TopicMap,
    owner_id: i64,
    dry_run: bool,
    media: bool,
) -> Result<()> {
    run_bridge_loop_inner(session, db_path, data_dir, quota_bytes, topic_map, owner_id, dry_run, media).await
}

#[allow(clippy::too_many_arguments)]
async fn run_bridge_loop_inner(
    session: crate::session::Session,
    db_path: String,
    data_dir: PathBuf,
    quota_bytes: u64,
    topic_map: TopicMap,
    owner_id: i64,
    dry_run: bool,
    media: bool,
) -> Result<()> {
    let token = std::env::var("TELEGRAM_BOT_TOKEN")
        .unwrap_or_default();
    if token.trim().is_empty() && !dry_run {
        anyhow::bail!("thiếu TELEGRAM_BOT_TOKEN (hoặc chạy --dry-run để test không gửi)");
    }
    let env_owner = std::env::var("TELEGRAM_OWNER_ID").ok();
    let effective_owner = resolve_effective_owner(owner_id, env_owner.as_deref());
    if effective_owner <= 0 && !dry_run {
        anyhow::bail!(
            "thiếu --tg-owner <ID> hoặc TELEGRAM_OWNER_ID (bắt buộc để khóa quyền điều khiển cầu nối)"
        );
    }
    // Reverse map: zalo tid -> tg target.
    let mut rev: HashMap<String, String> = HashMap::new();
    for (tg, zt) in &topic_map {
        rev.insert(zt.clone(), tg.clone());
    }
    let tg = TgClient {
        base: "https://api.telegram.org".into(),
        token: token.trim().to_string(),
        client: get_or_init_no_redirect_client(&TG_HTTP_CLIENT, 60)?.clone(),
    };
    let uin = session
        .login
        .as_ref()
        .map(|l| l.uin.as_str())
        .unwrap_or_default()
        .to_string();
    let mut threads = crate::chat::load_threads_cache_for(&uin);
    crate::store::load_history_into_threads(&db_path, &mut threads, 50);
    let mut state = crate::chat::PollState::default();
    let mut tg_offset: i64 = 0;
    // Persist offset in thread KV ("__bridge" pseudo-thread).
    if let Ok(st) = crate::store::MessageStore::open(&db_path) {
        if let Some(v) = st.thread_kv_get("__bridge", "tg_offset") {
            tg_offset = v.parse::<i64>().unwrap_or(0);
        }
    }
    println!("[bridge] start: {} pairs, quota {}MB{}",
        topic_map.len(), quota_bytes / 1024 / 1024, if dry_run { " [dry-run]" } else { "" });
    let mut topic_map = topic_map;
    {
        let guesses: Vec<(String, String)> = topic_map
            .iter()
            .filter(|(k, _)| !k.contains('/'))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (chat, ztid) in guesses {
            let tname = threads.iter().find(|t| t.id == ztid).map(|t| t.name.clone()).unwrap_or_else(|| ztid.clone());
            if dry_run {
                println!("[bridge dry] would ensure topic in {chat} for '{tname}'");
                continue;
            }
            if !tg.is_forum(&chat).await {
                eprintln!("[bridge] chat {chat} is not a forum supergroup — tạo topic thất bại; hãy bật Topics trong group settings hoặc map tới topic có sẵn chat/topic");
                continue;
            }
            let short: String = tname.chars().take(100).collect();
            match tg.create_topic(&chat, &short).await {
                Ok(tid) => {
                    println!("[bridge] created topic {tid} in {chat} for '{tname}'");
                    topic_map.remove(&chat);
                    topic_map.insert(format!("{chat}/{tid}"), ztid);
                }
                Err(e) => eprintln!(
                    "[bridge] create topic FAIL {chat}: {}",
                    redact_tg_token(&e.to_string(), &tg.token)
                ),
            }
        }
    }
    loop {
        let mut st = state.clone();
        let mut th = threads.clone();
        if crate::chat::poll_new_messages(&session, &mut st, &mut th).await.is_ok() {
            state = st;
            let before: HashSet<String> = threads
                .iter()
                .flat_map(|t| t.messages.iter().map(|m| m.id.clone()))
                .collect();
            threads = th;
            // Collect one batch, then flush once to preserve order (tgQueue).
            let mut batch: Vec<(String, String, Vec<TgJob>)> = Vec::new();
            for t in threads.clone() {
                let Some(target) = rev.get(&t.id) else { continue };
                for m in t.messages.iter().filter(|m| {
                    !before.contains(&m.id) && !m.id.starts_with("local_") && !m.id.starts_with("tgzalo-")
                }) {
                    if dry_run {
                        println!("[bridge dry] Z->TG {} :: {}: {}", t.name, m.sender, m.text.chars().take(60).collect::<String>());
                        continue;
                    }
                    if let Ok(mut store) = crate::store::MessageStore::open(&db_path) {
                        match forward_zalo_to_tg_with_client(
                            &session.http,
                            &mut store,
                            &data_dir,
                            quota_bytes,
                            target,
                            &t,
                            m,
                            media,
                        )
                        .await
                        {
                            Ok(jobs) => {
                                if !jobs.is_empty() {
                                    batch.push((t.id.clone(), m.id.clone(), jobs));
                                }
                            }
                            Err(e) => eprintln!(
                                "[bridge] Z->TG build {} FAIL: {}",
                                m.id,
                                redact_tg_token(&e.to_string(), &tg.token)
                            ),
                        }
                    }
                }
            }
            if !batch.is_empty() {
                let all: Vec<TgJob> = batch.iter().flat_map(|(_, _, js)| js.clone()).collect();
                if dry_run {
                    println!("[bridge dry] flush {} jobs (skipped)", all.len());
                } else {
                    let mids = flush_queue(&tg, all, false).await;
                    // Record echo-guard mappings in send order.
                    if let Ok(mut store) = crate::store::MessageStore::open(&db_path) {
                        let mut k = 0usize;
                        for (tid, mid0, jobs) in &batch {
                            let (chat, _topic) = split_tg_target(rev.get(tid).map(String::as_str).unwrap_or(""));
                            for _ in jobs {
                                if k < mids.len() && mids[k] > 0 {
                                    let _ = store.bridge_sent_put(&format!("{chat}:{}", mids[k]), mid0);
                                    println!("[bridge] Z->TG {mid0} mid={}", mids[k]);
                                }
                                k += 1;
                            }
                        }
                    }
                }
            }
            crate::chat::save_threads_cache_for(&uin, &threads);
        }
        match tg.get_updates(tg_offset, 25).await {
            Ok(updates) => {
                for u in updates {
                    tg_offset = tg_offset.max(u.update_id + 1);
                    let Some(msg) = u.message else { continue };
                    if effective_owner > 0
                        && msg.from.as_ref().map(|f| f.id) != Some(effective_owner)
                    {
                        continue;
                    }
                    // echo guard: our own forwarded messages start with sender line? We tag via caption; skip text starting with our marker is fragile — instead track sent ids in KV.
                    let key = format!("{}:{}", msg.chat.id, msg.message_id);
                    let already = crate::store::MessageStore::open(&db_path)
                        .ok()
                        .and_then(|st| st.thread_kv_get("__bridge", &format!("tgseen-{key}")))
                        .is_some();
                    if already {
                        continue;
                    }
                    // find paired zalo thread: match by chat[/topic] key then fallback chat-only
                    let full = match msg.chat.message_thread_id {
                        Some(tp) => format!("{}/{}", msg.chat.id, tp),
                        None => msg.chat.id.to_string(),
                    };
                    let ztid = topic_map.get(&full).or_else(|| topic_map.get(&msg.chat.id.to_string()));
                    let Some(ztid) = ztid else { continue };
                    let body = if !msg.text.trim().is_empty() { msg.text.clone() } else if !msg.caption.trim().is_empty() { msg.caption.clone() } else { String::new() };
                    // attachments: download tg file → buffer → Zalo send_attachment
                    let mut sent_ok = false;
                    if media && (msg.photo.is_some() || msg.document.is_some()) && !dry_run {
                        // need file_path: getFile
                        let fid = msg.photo.as_ref().and_then(|p| p.last()).map(|p| p.file_id.clone())
                            .or_else(|| msg.document.as_ref().map(|d| d.file_id.clone()))
                            .unwrap_or_default();
                        let raw_fname = msg
                            .document
                            .as_ref()
                            .map(|d| {
                                if d.file_name.is_empty() {
                                    "file.bin".to_string()
                                } else {
                                    d.file_name.clone()
                                }
                            })
                            .unwrap_or_else(|| "photo.jpg".to_string());
                        let fname = sanitize_bridge_filename(&raw_fname);
                        if !fid.is_empty() {
                            if let Ok(resp) = tg.client.get(tg.url("getFile")).query(&[("file_id", fid.as_str())]).send().await {
                                if let Ok(v) = read_json_bounded(resp, MAX_TG_API_JSON_BYTES, &tg.token).await {
                                    if let Some(fp) = v.pointer("/result/file_path").and_then(|p| p.as_str()).filter(|p| is_safe_tg_file_path(p)) {
                                        let durl = format!("{}/file/bot{}/{}", tg.base, tg.token, fp);
                                        match download_bounded_bytes(&tg.client, &durl, MAX_BRIDGE_MEDIA_BYTES).await {
                                            Ok(bytes) => {
                                                if let Ok(mut store) = crate::store::MessageStore::open(&db_path) {
                                                    let dir = bridge_dir(&data_dir, ztid);
                                                    let _ = std::fs::create_dir_all(&dir);
                                                    let dest = dir.join(format!("tg_{}_{fname}", msg.message_id));
                                                    if dest.parent() != Some(dir.as_path()) {
                                                        eprintln!(
                                                            "[bridge] TG->Z unsafe dest path refused: {}",
                                                            dest.display()
                                                        );
                                                    } else {
                                                        match ensure_quota(&mut store, quota_bytes, bytes.len() as u64) {
                                                            Ok(()) => {
                                                                match write_file_via_part(&dest, &bytes) {
                                                                    Ok(()) => {
                                                                        let th = threads.iter().find(|t| &t.id == ztid);
                                                                        let is_group = th.map(|t| t.is_group).unwrap_or(false);
                                                                        let cap = body.clone();
                                                                        match crate::chat::send_attachment(&session, ztid, is_group, &dest, &cap).await {
                                                                            Ok(_) => {
                                                                                println!("[bridge] TG->Z file {} ok", msg.message_id);
                                                                                sent_ok = true;
                                                                            }
                                                                            Err(e) => eprintln!(
                                                                                "[bridge] TG->Z file FAIL: {}",
                                                                                redact_tg_token(&e.to_string(), &tg.token)
                                                                            ),
                                                                        }
                                                                    }
                                                                    Err(e) => eprintln!(
                                                                        "[bridge] TG->Z write FAIL: {}",
                                                                        redact_tg_token(&e.to_string(), &tg.token)
                                                                    ),
                                                                }
                                                            }
                                                            Err(e) => eprintln!(
                                                                "[bridge] quota refuse: {}",
                                                                redact_tg_token(&e.to_string(), &tg.token)
                                                            ),
                                                        }
                                                    }
                                                }
                                            }
                                            Err(e) => eprintln!(
                                                "[bridge] TG->Z download FAIL: {}",
                                                redact_tg_token(&e.to_string(), &tg.token)
                                            ),
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if !sent_ok && !body.trim().is_empty() && !dry_run {
                        let th = threads.iter().find(|t| &t.id == ztid);
                        let is_group = th.map(|t| t.is_group).unwrap_or(false);
                        let res = if is_group {
                            crate::chat::send_group_message(&session, ztid, &body).await
                        } else {
                            crate::chat::send_message(&session, ztid, &body).await
                        };
                        match res {
                            Ok(_) => println!("[bridge] TG->Z text {} ok", msg.message_id),
                            Err(e) => eprintln!(
                                "[bridge] TG->Z text FAIL: {}",
                                redact_tg_token(&e.to_string(), &tg.token)
                            ),
                        }
                    }
                    if dry_run {
                        println!("[bridge dry] TG->Z chat={} topic={:?} :: {}", msg.chat.id, msg.chat.message_thread_id, body.chars().take(80).collect::<String>());
                    }
                    if let Ok(mut store) = crate::store::MessageStore::open(&db_path) {
                        let _ = store.thread_kv_set("__bridge", &format!("tgseen-{key}"), "1");
                        let _ = store.thread_kv_set("__bridge", "tg_offset", &tg_offset.to_string());
                    }
                }
            }
            Err(e) => eprintln!(
                "[bridge] tg poll: {}",
                redact_tg_token(&e.to_string(), &tg.token)
            ),
        }
        if dry_run {
            eprintln!("[bridge dry] tick ok (tg poll attempted, no sends)");
        }
    }
}

/// Maximum size in bytes for a single Telegram/Zalo bridge media download (50 MiB).
const MAX_BRIDGE_MEDIA_BYTES: usize = 50 * 1024 * 1024;

/// Stream HTTP response bytes up to `max_bytes`, failing early on non-2xx or oversize payloads.
async fn download_bounded_bytes(
    client: &reqwest::Client,
    url: &str,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("{}", e.without_url()))?;
    if !resp.status().is_success() {
        anyhow::bail!("HTTP {} while downloading bridge media", resp.status());
    }
    read_response_bytes_bounded(resp, max_bytes, "bridge media").await
}

/// Write `bytes` to a sibling `.part` file and rename atomically to `dest`, cleaning up `.part` on error.
fn write_file_via_part(dest: &std::path::Path, bytes: &[u8]) -> Result<()> {
    let mut part_os = dest.as_os_str().to_os_string();
    part_os.push(".part");
    let part = PathBuf::from(part_os);
    if let Err(err) = std::fs::write(&part, bytes) {
        let _ = std::fs::remove_file(&part);
        return Err(err.into());
    }
    if let Err(err) = std::fs::rename(&part, dest) {
        let _ = std::fs::remove_file(&part);
        return Err(err.into());
    }
    Ok(())
}

/// Resolve and validate the sanitized local buffer path `(dir, dest, safe_fname)` for a Zalo bridge attachment.
fn bridge_media_destination(
    data_dir: &std::path::Path,
    thread_id: &str,
    msg_id: &str,
    url: &str,
) -> Result<(PathBuf, PathBuf, String)> {
    let dir = bridge_dir(data_dir, thread_id);
    std::fs::create_dir_all(&dir)?;
    let fname = url
        .split(['?', '#'])
        .next()
        .unwrap_or("file.bin")
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("file.bin")
        .to_string();
    let safe_id = sanitize_bridge_filename(msg_id);
    let safe_fname = sanitize_bridge_filename(&fname);
    let dest = dir.join(format!("{safe_id}_{safe_fname}"));
    if dest.parent() != Some(dir.as_path()) {
        anyhow::bail!("unsafe bridge destination path refused");
    }
    Ok((dir, dest, safe_fname))
}

/// Forward one Zalo message to Telegram using `http_client` for any media download.
///
/// Build outbound job(s) for one Zalo message (no Telegram send here —
/// caller batches jobs and flushes once to preserve order + survive 429).
#[allow(clippy::too_many_arguments)]
pub async fn forward_zalo_to_tg_with_client(
    http_client: &reqwest::Client,
    store: &mut crate::store::MessageStore,
    data_dir: &std::path::Path,
    quota_bytes: u64,
    tg_target: &str,
    thread: &crate::chat::Thread,
    msg: &crate::chat::ChatMessage,
    media: bool,
) -> Result<Vec<TgJob>> {
    let (chat, topic) = split_tg_target(tg_target);
    let caption = format!("{} · {}", msg.sender, msg.time);
    let url = msg.link_url.clone().filter(|u| !u.is_empty());
    let has_url = url.is_some();
    let is_media_kind = matches!(
        msg.kind,
        crate::message_model::MessageKind::Photo
            | crate::message_model::MessageKind::File
            | crate::message_model::MessageKind::Voice
    );
    let Some(url) = url.filter(|_| media && is_media_kind) else {
        let mut text = if msg.text.trim().is_empty() {
            "(tin nhắn rỗng)".to_string()
        } else {
            msg.text.clone()
        };
        if has_url && !media && is_media_kind {
            text.push_str("\n[đính kèm: xem trên Zalo — media ở PR2]");
        }
        return Ok(vec![TgJob::Text {
            chat,
            thread: topic,
            text: format!("{caption}\n{text}"),
            reply_to: None,
        }]);
    };
    if !crate::chat::is_safe_external_url(&url) {
        anyhow::bail!("unsafe external URL refused for bridge media: {url}");
    }
    let (_dir, dest, safe_fname) =
        bridge_media_destination(data_dir, &thread.id, &msg.id, &url)?;
    let bytes = download_bounded_bytes(http_client, &url, MAX_BRIDGE_MEDIA_BYTES).await?;
    ensure_quota(store, quota_bytes, bytes.len() as u64)?;
    write_file_via_part(&dest, &bytes)?;
    let is_photo = matches!(
        msg.kind,
        crate::message_model::MessageKind::Photo
    ) || dest
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp"))
        .unwrap_or(false);
    let label: String = if msg.text.trim().is_empty() {
        safe_fname
    } else {
        msg.text.chars().take(120).collect()
    };
    let caption2 = format!("{caption}\n{label}");
    store.bridge_file_put(&BridgeFile {
        msg_id: format!("tgzalo-{}", msg.id),
        thread_id: thread.id.clone(),
        path: dest.to_string_lossy().to_string(),
        tg_file_id: String::new(),
        zalo_url: url,
        bytes: bytes.len() as u64,
        offset: bytes.len() as u64,
        done: true,
        last_access: crate::login::unix_now(),
    })?;
    Ok(vec![TgJob::File {
        chat,
        thread: topic,
        path: dest.to_string_lossy().to_string(),
        caption: caption2,
        is_photo,
    }])
}

/// Forward one Zalo message to Telegram. Downloads attachments into the
/// buffer dir (quota-checked), builds outbound job(s), and records mapping.
#[allow(clippy::too_many_arguments)]
pub async fn forward_zalo_to_tg(
    store: &mut crate::store::MessageStore,
    data_dir: &std::path::Path,
    quota_bytes: u64,
    tg_target: &str,
    thread: &crate::chat::Thread,
    msg: &crate::chat::ChatMessage,
    media: bool,
) -> Result<Vec<TgJob>> {
    let client = bridge_media_http_client()?;
    forward_zalo_to_tg_with_client(
        client,
        store,
        data_dir,
        quota_bytes,
        tg_target,
        thread,
        msg,
        media,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_bridge_filename_blocks_traversal_and_special_chars() {
        assert_eq!(sanitize_bridge_filename("../../etc/passwd"), "passwd");
        assert_eq!(
            sanitize_bridge_filename("..\\..\\Windows\\evil.exe"),
            "evil.exe"
        );
        assert_eq!(
            sanitize_bridge_filename("a:b*c?d\"e<f>g|h\x00i\nj.txt"),
            "a_b_c_d_e_f_g_h_i_j.txt"
        );
        assert_eq!(sanitize_bridge_filename("a....b..c.txt"), "a__b_c.txt");
        assert_eq!(sanitize_bridge_filename(""), "file.bin");
        assert_eq!(sanitize_bridge_filename("."), "file.bin");
        assert_eq!(sanitize_bridge_filename("  .  "), "file.bin");
        assert_eq!(sanitize_bridge_filename("dir/"), "file.bin");
        assert_eq!(sanitize_bridge_filename(".."), "file.bin");
        assert_eq!(sanitize_bridge_filename("../../../.."), "file.bin");
        assert_eq!(sanitize_bridge_filename(" .hidden.txt. "), "hidden.txt");
        assert_eq!(sanitize_bridge_filename(&"a".repeat(150)).len(), 120);
        assert_eq!(
            sanitize_bridge_filename(&"ế".repeat(150)).chars().count(),
            120
        );
    }

    #[test]
    fn resolve_effective_owner_uses_cli_or_positive_env_fallback() {
        assert_eq!(resolve_effective_owner(42, Some("99")), 42);
        assert_eq!(resolve_effective_owner(0, Some(" 12345 ")), 12345);
        assert_eq!(resolve_effective_owner(-5, Some("12345")), 12345);
        assert_eq!(resolve_effective_owner(0, Some("-1")), 0);
        assert_eq!(resolve_effective_owner(0, Some("abc")), 0);
        assert_eq!(resolve_effective_owner(0, None), 0);
    }

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(tag: &str) -> Self {
            static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let dir = std::env::temp_dir().join(format!(
                "ctdo-tg-bridge-{tag}-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn forward_zalo_to_tg_refuses_loopback_file_url() {
        let dir = TempDirGuard::new("ssrf-file");
        let mut store = crate::store::MessageStore::open(":memory:").unwrap();
        let thread = crate::chat::Thread {
            id: "thread-1".into(),
            name: "Test".into(),
            ..Default::default()
        };
        let msg = crate::chat::ChatMessage {
            id: "msg-1".into(),
            sender: "Alice".into(),
            text: "secret.pdf".into(),
            time: "12:00".into(),
            kind: crate::message_model::MessageKind::File,
            link_url: Some("http://127.0.0.1:8080/secret".into()),
            ..Default::default()
        };
        let err = forward_zalo_to_tg(
            &mut store,
            dir.path(),
            1024 * 1024,
            "-100123",
            &thread,
            &msg,
            true,
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("unsafe external URL"), "{err}");
    }

    #[tokio::test]
    async fn forward_zalo_to_tg_keeps_text_with_link_url_as_text_when_media_enabled() {
        let dir = TempDirGuard::new("text-link");
        let mut store = crate::store::MessageStore::open(":memory:").unwrap();
        let thread = crate::chat::Thread {
            id: "thread-1".into(),
            name: "Test".into(),
            ..Default::default()
        };
        let msg = crate::chat::ChatMessage {
            id: "msg-2".into(),
            sender: "Bob".into(),
            text: "Open http://127.0.0.1:8080/internal".into(),
            time: "12:01".into(),
            kind: crate::message_model::MessageKind::Text,
            link_url: Some("http://127.0.0.1:8080/internal".into()),
            ..Default::default()
        };
        let jobs = forward_zalo_to_tg(
            &mut store,
            dir.path(),
            1024 * 1024,
            "-100123/45",
            &thread,
            &msg,
            true,
        )
        .await
        .unwrap();
        assert_eq!(jobs.len(), 1);
        match &jobs[0] {
            TgJob::Text {
                chat, thread, text, ..
            } => {
                assert_eq!(chat, "-100123");
                assert_eq!(*thread, Some(45));
                assert!(text.contains("Open http://127.0.0.1:8080/internal"));
            }
            TgJob::File { .. } => panic!("expected TgJob::Text, got TgJob::File"),
        }
    }

    #[test]
    fn bridge_media_destination_sanitizes_backslash_traversal_in_id_and_url() {
        let dir = TempDirGuard::new("backslash-trav");
        let expected_dir = bridge_dir(dir.path(), "thread-1");

        let (resolved_dir, dest, safe_fname) = bridge_media_destination(
            dir.path(),
            "thread-1",
            r"..\..\evil_id",
            r"https://cdn.example.com/files/..\..\Windows\System32\payload.exe?dl=1#frag",
        )
        .unwrap();
        assert_eq!(resolved_dir, expected_dir);
        assert_eq!(dest.parent(), Some(expected_dir.as_path()));
        assert_eq!(safe_fname, "payload.exe");
        assert_eq!(
            dest.file_name().and_then(|n| n.to_str()),
            Some("evil_id_payload.exe")
        );

        let (resolved_dir2, dest2, safe_fname2) = bridge_media_destination(
            dir.path(),
            "thread-1",
            r"a\..\b",
            r"https://cdn.example.com/..\..\evil.txt",
        )
        .unwrap();
        assert_eq!(resolved_dir2, expected_dir);
        assert_eq!(dest2.parent(), Some(expected_dir.as_path()));
        assert_eq!(safe_fname2, "evil.txt");
        assert_eq!(
            dest2.file_name().and_then(|n| n.to_str()),
            Some("b_evil.txt")
        );
    }

    #[tokio::test]
    async fn download_bounded_bytes_enforces_byte_limit_and_status() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        async fn serve_once(listener: &tokio::net::TcpListener, response: &'static [u8]) {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut req_buf = [0u8; 1024];
            let _ = sock.read(&mut req_buf).await;
            let _ = sock.write_all(response).await;
            let _ = sock.shutdown().await;
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let srv = tokio::spawn(async move {
            serve_once(
                &listener,
                b"HTTP/1.1 200 OK\r\nContent-Length: 16\r\nConnection: close\r\n\r\n0123456789abcdef",
            )
            .await;
            serve_once(
                &listener,
                b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n0123456789abcdef",
            )
            .await;
            serve_once(
                &listener,
                b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello",
            )
            .await;
            serve_once(
                &listener,
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .await;
        });

        let client = reqwest::Client::new();
        let url = format!("http://{addr}/blob");
        let err1 = download_bounded_bytes(&client, &url, 8).await.unwrap_err();
        assert!(err1.to_string().contains("exceeds 8 bytes"), "{err1}");

        let err2 = download_bounded_bytes(&client, &url, 8).await.unwrap_err();
        assert!(err2.to_string().contains("exceeds 8 bytes"), "{err2}");

        let ok = download_bounded_bytes(&client, &url, 8).await.unwrap();
        assert_eq!(ok, b"hello");

        let err4 = download_bounded_bytes(&client, &url, 8).await.unwrap_err();
        assert!(err4.to_string().contains("404"), "{err4}");
        srv.await.unwrap();
    }

    #[test]
    fn multipart_body_sanitizes_crlf_and_quote_injection_in_filename() {
        let malicious_fname =
            "evil\"\r\nContent-Disposition: form-data; name=\"chat_id\"\r\n\r\n999\r\n--.txt";
        let malicious_key = "caption\"\r\nX-Inj: 1";
        let body = TgClient::multipart_body(
            "bnd123",
            &[("chat_id", "100"), (malicious_key, "hello")],
            "document\"\r\nX-File-Inj: 1",
            malicious_fname,
            "text/plain",
            b"abc",
        );
        let text = String::from_utf8_lossy(&body);
        assert!(!text.contains("\r\nX-Inj"), "field header injection leaked: {text}");
        assert!(
            !text.contains("\r\nX-File-Inj"),
            "file_field header injection leaked: {text}"
        );
        assert!(
            !text.contains("name=\"chat_id\"\r\n\r\n999"),
            "filename header injection leaked: {text}"
        );
        assert!(
            text.contains(
                "filename=\"evil___Content-Disposition_ form-data; name=_chat_id_____999__--.txt\""
            ),
            "expected sanitized filename: {text}"
        );
        assert!(text.contains("name=\"captionX-Inj1\""), "expected sanitized key: {text}");
    }

    #[test]
    fn redact_tg_token_masks_raw_prefixed_and_encoded_tokens() {
        let tok = "123456:AAH-SecretToken_99";
        let raw_err = format!("error sending request for url (https://api.telegram.org/bot{tok}/getUpdates)");
        let redacted = redact_tg_token(&raw_err, tok);
        assert!(!redacted.contains(tok), "{redacted}");
        assert!(redacted.contains("bot<REDACTED>/getUpdates"), "{redacted}");

        let encoded = "https://api.telegram.org/file/bot123456%3AAAH-SecretToken_99/photos/a.jpg";
        let red_enc = redact_tg_token(encoded, tok);
        assert!(!red_enc.contains("AAH-SecretToken_99"), "{red_enc}");
        assert!(red_enc.contains("bot<REDACTED>/photos/a.jpg"), "{red_enc}");

        let lower_enc = "bot123456%3aAAH-SecretToken_99";
        assert_eq!(redact_tg_token(lower_enc, tok), "bot<REDACTED>");
        assert_eq!(redact_tg_token("plain error", ""), "plain error");
    }

    #[test]
    fn is_safe_tg_file_path_rejects_traversal_and_query() {
        assert!(is_safe_tg_file_path("photos/file_0.jpg"));
        assert!(is_safe_tg_file_path("documents/report-2026.pdf"));
        assert!(!is_safe_tg_file_path(""));
        assert!(!is_safe_tg_file_path("/etc/passwd"));
        assert!(!is_safe_tg_file_path("../secret.bin"));
        assert!(!is_safe_tg_file_path("photos\\evil.jpg"));
        assert!(!is_safe_tg_file_path("photos/a.jpg?foo=1"));
        assert!(!is_safe_tg_file_path("photos/a.jpg#frag"));
        assert!(!is_safe_tg_file_path("photos/a b.jpg"));
    }

    #[tokio::test]
    async fn tg_client_redacts_token_on_error_and_blocks_redirects() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let (mut s1, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 512];
            let _ = s1.read(&mut buf).await;
            let _ = s1
                .write_all(b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/evil\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await;
            let _ = s1.shutdown().await;

            let (s2, _) = listener.accept().await.unwrap();
            drop(s2);

            let (mut s3, _) = listener.accept().await.unwrap();
            let _ = s3.read(&mut buf).await;
            let _ = s3
                .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{\"ok\":true,\"result\":[]}")
                .await;
            let _ = s3.shutdown().await;

            let (mut s4, _) = listener.accept().await.unwrap();
            let _ = s4.read(&mut buf).await;
            let _ = s4
                .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{\"ok\":true,\"pad\":\"0123456789abcdef0123456789\"}")
                .await;
            let _ = s4.shutdown().await;
        });

        let secret = "987654:SECRET_BOT_TOKEN_XYZ";
        let mut tg = TgClient::new(secret).unwrap();
        tg.base = format!("http://{addr}");

        let err_redir = tg.get_updates(0, 1).await.unwrap_err().to_string();
        assert!(err_redir.contains("302"), "{err_redir}");
        assert!(!err_redir.contains(secret), "token leaked: {err_redir}");

        let err_eof = tg.get_updates(0, 1).await.unwrap_err().to_string();
        assert!(!err_eof.contains(secret), "token leaked: {err_eof}");

        let ok_resp = tg.client.get(format!("http://{addr}/ok")).send().await.unwrap();
        let ok_json = read_json_bounded(ok_resp, 64, secret).await.unwrap();
        assert_eq!(ok_json["ok"], true);

        let big_resp = tg.client.get(format!("http://{addr}/big")).send().await.unwrap();
        let big_err = read_json_bounded(big_resp, 16, secret)
            .await
            .unwrap_err()
            .to_string();
        assert!(big_err.contains("exceeds 16 bytes"), "{big_err}");

        srv.await.unwrap();
    }

    #[tokio::test]
    async fn bridge_media_http_client_blocks_localhost_resolution() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let hit = Arc::new(AtomicBool::new(false));
        let hit_srv = Arc::clone(&hit);

        let srv = tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                hit_srv.store(true, Ordering::SeqCst);
                let mut buf = [0u8; 256];
                let _ = sock.read(&mut buf).await;
                let _ = sock
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                    .await;
            }
        });

        let client = bridge_media_http_client().unwrap();
        let url = format!("http://localhost:{port}/secret");
        let err = client
            .get(&url)
            .send()
            .await
            .expect_err("bridge_media_http_client must block localhost");
        srv.abort();
        assert!(
            !hit.load(Ordering::SeqCst),
            "localhost server must never be contacted"
        );
        assert!(err.is_connect(), "expected connect/DNS error, got: {err}");
    }
}

//! Control websocket (`zpw_ws`) — the real-time transport.
//!
//! [O] Decoded from Zalo PC 26.10.11 (`pc-dist_compact-app-pc.*.js`):
//!
//! * URL — `Q[i] + "?" + commonParams`, then the client appends `&t=<ms>`
//!   (`getSocketUrl`, `_connectSocket`). `Q` is the login-config `zpw_ws` list.
//! * Frame — 4-byte header + UTF-8 JSON: `u8 version`, `u16 LE cmd`, `u8 subCmd`
//!   (`_send`, `_getHeader`, `_processEventBlob`).
//! * The server speaks first: `cmd 1` (`AUTHEN`) with `{key, encrypt, data}`.
//!   `key` is base64 and becomes the AES-GCM key (`_cipherKey`).
//! * `encrypt`: 0 plain, 1 base64+zlib, 2 AES-GCM+zlib, 3 AES-GCM
//!   (`_decrypt`, `_decompress`). AES-GCM blob = `iv(16) | aad(16) | ciphertext||tag`.
//! * After auth the payload lists the queues to pull (`data.ctrl_qCmds`); each is pulled with
//!   `{cmd, subCmd, data:{first, reqId:"req_N", lastId, preIds}}` (`doGetOffline`).
//! * Ping — `{version:1, cmd:2, subCmd:1, data:{eventId}}`; `_onPong` matches `eventId`.
//!
//! HTTP long-polling only ever carries durable actions; live VoIP invites are socket-only,
//! which is why a polling-only callee sees `act:"answer" status:5` and never `act:"request"`.

use aes::{Aes128, Aes256};
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::AesGcm;
use anyhow::{anyhow, bail, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use futures_util::{SinkExt, StreamExt};
use aes::cipher::generic_array::typenum::U16;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_tungstenite::connect_async_with_config;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::header::{COOKIE, ORIGIN, USER_AGENT};
use tokio_tungstenite::tungstenite::http::{HeaderMap, HeaderValue};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message;

use crate::session::Session;

// -- command codes (`A={AUTHEN:1,PING:2,...,CTRL_*}` in the bundle) -------------

pub const CMD_AUTHEN: u16 = 1;
pub const CMD_PING: u16 = 2;
pub const SUB_KEEP_CONNECTION: u8 = 1;

pub const CMD_CTRL_PULL_CTRL: u16 = 603;
pub const CMD_CTRL_PULL_VOIP: u16 = 604;

pub const CMD_PUSH_MSG_1_1: u16 = 501;
pub const CMD_PUSH_MSG_GROUP: u16 = 521;
pub const CMD_PULL_MSG_1_1: u16 = 510;
pub const CMD_PULL_MSG_GROUP: u16 = 511;
pub const CMD_PULL_MSG_513: u16 = 513;
pub const CMD_PULL_MSG_514: u16 = 514;
pub const CMD_PULL_MSG_515: u16 = 515;
pub const CMD_PULL_MSG_517: u16 = 517;
pub const CMD_PULL_MSG_518: u16 = 518;
pub const CMD_HAS_MSG: u16 = 533;
pub const CMD_PUSH_MISS_MSG: u16 = 534;
pub const CMD_GET_MSG: u16 = 570;
pub const CMD_SYNC_REQUEST: u16 = 590;
pub const CMD_SYNC_ACK_DELETE: u16 = 591;
pub const CMD_SYNC_MOBILE_WAKE_UP: u16 = 592;

static WS_OUTBOUND_TX: std::sync::Mutex<Option<mpsc::UnboundedSender<Vec<u8>>>> =
    std::sync::Mutex::new(None);
static WS_ACTIVE_AUTHED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static WS_ACTIVE_CONN_ID: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
static WS_REQ_SEQ: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(1000);
static WS_SYNC_REQ_ACK_GEN: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
static WS_SYNC_REQ_LAST_ERR: std::sync::atomic::AtomicI64 =
    std::sync::atomic::AtomicI64::new(0);
static WS_SYNC_REQ_LAST_MSG: std::sync::Mutex<String> =
    std::sync::Mutex::new(String::new());

/// True while the active account's `zpw_ws` WebSocket is connected and authenticated.
pub fn is_connected() -> bool {
    WS_ACTIVE_AUTHED.load(std::sync::atomic::Ordering::Acquire)
}

/// Wait up to `timeout` for the active `zpw_ws` WebSocket to become authenticated.
pub async fn wait_until_connected(timeout: Duration) -> bool {
    if is_connected() {
        return true;
    }
    let deadline = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if is_connected() {
            return true;
        }
    }
    is_connected()
}

/// Generation counter incremented whenever the server replies to `CMD_SYNC_REQUEST` (`cmd 590`).
pub fn sync_request_ack_gen() -> u64 {
    WS_SYNC_REQ_ACK_GEN.load(std::sync::atomic::Ordering::Acquire)
}

/// Returns the server's `(error_code, error_message)` for a `CMD_SYNC_REQUEST` (`cmd 590`) reply received after `since_gen`.
pub fn sync_request_ack_detail_since(since_gen: u64) -> Option<(i64, String)> {
    let cur = WS_SYNC_REQ_ACK_GEN.load(std::sync::atomic::Ordering::Acquire);
    if cur > since_gen {
        let code = WS_SYNC_REQ_LAST_ERR.load(std::sync::atomic::Ordering::Acquire);
        let msg = WS_SYNC_REQ_LAST_MSG
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        Some((code, msg))
    } else {
        None
    }
}

/// Returns the server's `error_code` for a `CMD_SYNC_REQUEST` (`cmd 590`) reply received after `since_gen`.
pub fn sync_request_ack_since(since_gen: u64) -> Option<i64> {
    sync_request_ack_detail_since(since_gen).map(|(code, _)| code)
}

struct ActiveConnGuard {
    conn_id: Option<u64>,
}

impl ActiveConnGuard {
    fn activate(role: SocketRole, out_tx: mpsc::UnboundedSender<Vec<u8>>) -> (Self, Option<mpsc::UnboundedSender<Vec<u8>>>) {
        match role {
            SocketRole::Active => {
                let id = WS_ACTIVE_CONN_ID
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                    + 1;
                WS_ACTIVE_AUTHED.store(false, std::sync::atomic::Ordering::Release);
                if let Ok(mut g) = WS_OUTBOUND_TX.lock() {
                    *g = Some(out_tx);
                }
                (Self { conn_id: Some(id) }, None)
            }
            SocketRole::Passive => (Self { conn_id: None }, Some(out_tx)),
        }
    }

    fn mark_authed(&self) {
        if let Some(id) = self.conn_id {
            if WS_ACTIVE_CONN_ID.load(std::sync::atomic::Ordering::SeqCst) == id {
                WS_ACTIVE_AUTHED.store(true, std::sync::atomic::Ordering::Release);
            }
        }
    }
}

impl Drop for ActiveConnGuard {
    fn drop(&mut self) {
        if let Some(id) = self.conn_id {
            if WS_ACTIVE_CONN_ID.load(std::sync::atomic::Ordering::SeqCst) == id {
                WS_ACTIVE_AUTHED.store(false, std::sync::atomic::Ordering::Release);
                if let Ok(mut g) = WS_OUTBOUND_TX.lock() {
                    *g = None;
                }
            }
        }
    }
}

fn next_ws_req_id() -> String {
    let seq = WS_REQ_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("req_{seq}")
}

/// Send a raw encoded frame over the active `zpw_ws` WebSocket if connected.
pub fn send_ws_frame(cmd: u16, sub_cmd: u8, version: u8, data: Option<&Value>) -> bool {
    let frame = encode_frame(cmd, sub_cmd, version, data);
    if let Ok(guard) = WS_OUTBOUND_TX.lock() {
        if let Some(ref tx) = *guard {
            return tx.send(frame).is_ok();
        }
    }
    false
}

/// Emit `SYNC_MESSAGE.REQUEST_MOBILE_WAKE_UP` (`cmd 592`, `subCmd 0`) over the live WebSocket
/// to wake up the user's phone Zalo client for cross-device message sync.
pub fn send_mobile_wakeup(sync_id: &str) -> bool {
    if !is_connected() {
        return false;
    }
    let req_id = next_ws_req_id();
    let body = json!({
        "reqId": req_id,
        "syncId": sync_id,
        "toDevice": 0
    });
    send_ws_frame(CMD_SYNC_MOBILE_WAKE_UP, 0, 1, Some(&body))
}

/// Emit `SYNC_MESSAGE.REQUEST` (`cmd 590`, `subCmd 0`) over the live authenticated WebSocket.
/// Returns `false` when the socket is not yet authenticated so callers can wait or fall back.
pub fn send_sync_message_ws_request(payload: &Value) -> bool {
    if !is_connected() {
        return false;
    }
    let req_id = next_ws_req_id();
    let body = json!({
        "reqId": req_id,
        "data": payload
    });
    send_ws_frame(CMD_SYNC_REQUEST, 0, 1, Some(&body))
}

/// Mã lý do giải phóng phiên Sync V2 (`cmd 591`, `app.asar` `DisposeReason` enum).
pub const SYNC_DISPOSE_USER_CANCEL: u8 = 0;
pub const SYNC_DISPOSE_SUCCESS: u8 = 1;
pub const SYNC_DISPOSE_ERROR: u8 = 2;
pub const SYNC_DISPOSE_OUTDATED: u8 = 3;

/// Emit `SYNC_MESSAGE.ACK_DELETE_SYNC_SESSION` (`cmd 591`, `subCmd 0`).
/// Zalo PC gửi khi release session (xong/huỷ/lỗi) — server/phone dọn session.
/// Lưu ý: `reason` trên wire BẮT BUỘC là số nguyên `0..=3` (`UserCancel=0`, `SyncSuccess=1`,
/// `Error=2`, `OutDated=3`), gửi chuỗi sẽ bị server từ chối khiến Zalo Mobile treo "Đang đồng bộ tin nhắn...".
pub fn send_sync_ack_delete(sync_id: &str, reason: u8) -> bool {
    if !is_connected() {
        return false;
    }
    let req_id = next_ws_req_id();
    let body = json!({
        "reqId": req_id,
        "data": {
            "syncId": sync_id,
            "toDevice": 0,
            "reason": reason,
        }
    });
    let ok = send_ws_frame(CMD_SYNC_ACK_DELETE, 0, 1, Some(&body));
    crate::logger::log_sync(&format!(
        "591 gửi: sync={} reason={} ws_591={ok}",
        sync_id, reason
    ));
    ok
}
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
                  (KHTML, like Gecko) ZaloPC/26.10.11 Chrome/122.0.0.0 Electron/29.0.0 Safari/537.36";

const PING_SECS: u64 = 15;

// -- wire level ----------------------------------------------------------------

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn trace_on() -> bool {
    std::env::var("ZCALL_WS_TRACE").ok().as_deref() == Some("1")
}

fn trace(msg: impl std::fmt::Display) {
    if trace_on() {
        eprintln!("[ws] {msg}");
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max).collect();
        out.push('…');
        out
    }
}

/// Encode one frame: `u8 version | u16 LE cmd | u8 subCmd | JSON body`.
pub fn encode_frame(cmd: u16, sub_cmd: u8, version: u8, data: Option<&Value>) -> Vec<u8> {
    let body = data.map(|d| d.to_string()).unwrap_or_default();
    let mut out = Vec::with_capacity(4 + body.len());
    out.push(version);
    out.extend_from_slice(&cmd.to_le_bytes());
    out.push(sub_cmd);
    out.extend_from_slice(body.as_bytes());
    out
}

/// Decode one frame into `(version, cmd, subCmd, JSON)`.
pub fn decode_frame(buf: &[u8]) -> Option<(u8, u16, u8, Value)> {
    if buf.len() < 4 {
        return None;
    }
    let version = buf[0];
    let cmd = u16::from_le_bytes([buf[1], buf[2]]);
    let sub_cmd = buf[3];
    let body = &buf[4..];
    if body.is_empty() {
        return Some((version, cmd, sub_cmd, Value::Null));
    }
    let value = serde_json::from_slice(body).ok()?;
    Some((version, cmd, sub_cmd, value))
}

/// `decodeURIComponent` for the AES branch, tolerating raw `+`/`/`/`=` base64.
fn percent_decode(s: &str) -> String {
    crate::crypto::percent_decode(s, false)
}

/// Hard ceiling (16 MiB) on decompressed WebSocket payloads to block zip bombs.
const MAX_WS_INFLATE_BYTES: usize = 16 * 1024 * 1024;

/// Build a `WebSocketConfig` capping incoming frames and assembled messages at `MAX_WS_INFLATE_BYTES`.
#[allow(clippy::field_reassign_with_default)]
fn bounded_ws_config() -> WebSocketConfig {
    let mut cfg = WebSocketConfig::default();
    cfg.max_message_size = Some(MAX_WS_INFLATE_BYTES);
    cfg.max_frame_size = Some(MAX_WS_INFLATE_BYTES);
    cfg
}

/// Inflate a decrypted payload.
///
/// [O] The server sends **gzip** (`1f 8b 08 …`) for `encrypt` 2/3; the JS side calls a generic
/// `inflate` helper that sniffs the container. Older captures decoded zlib, so try gzip first
/// (by magic), then zlib, then raw deflate.
fn inflate(buf: &[u8]) -> Result<Vec<u8>> {
    use std::io::Read;
    if trace_on() {
        let head: String = buf.iter().take(12).map(|b| format!("{b:02x}")).collect();
        trace(format!("inflate input {} bytes head={head}", buf.len()));
    }
    let attempts: [(&str, fn(&[u8]) -> Box<dyn Read + '_>); 2] = [
        ("gzip", |b| {
            Box::new(flate2::read::GzDecoder::new(b).take((MAX_WS_INFLATE_BYTES + 1) as u64))
        }),
        ("zlib", |b| {
            Box::new(flate2::read::ZlibDecoder::new(b).take((MAX_WS_INFLATE_BYTES + 1) as u64))
        }),
    ];
    let order: [usize; 2] = if buf.starts_with(&[0x1f, 0x8b]) {
        [0, 1]
    } else {
        [1, 0]
    };
    let mut last_err: Option<anyhow::Error> = None;
    for idx in order {
        let (name, make) = attempts[idx];
        let mut out = Vec::new();
        let read_res = make(buf).read_to_end(&mut out);
        if out.len() > MAX_WS_INFLATE_BYTES {
            bail!("websocket payload exceeds {MAX_WS_INFLATE_BYTES} bytes after decompression");
        }
        match read_res {
            Ok(_) if !out.is_empty() => {
                trace(format!("inflate ok via {name}: {} -> {} bytes", buf.len(), out.len()));
                return Ok(out);
            }
            Ok(_) => last_err = Some(anyhow!("{name}: empty output")),
            Err(e) => last_err = Some(anyhow!("{name}: {e}")),
        }
    }
    let mut out = Vec::new();
    let read_res = flate2::read::DeflateDecoder::new(buf)
        .take((MAX_WS_INFLATE_BYTES + 1) as u64)
        .read_to_end(&mut out);
    if out.len() > MAX_WS_INFLATE_BYTES {
        bail!("websocket payload exceeds {MAX_WS_INFLATE_BYTES} bytes after decompression");
    }
    read_res?;
    if out.is_empty() {
        return Err(last_err.unwrap_or_else(|| anyhow!("empty inflate output")));
    }
    Ok(out)
}

/// AES-GCM with a 16-byte nonce: `iv(16) | aad(16) | ciphertext||tag(16)`.
fn gcm_decrypt(key: &[u8], blob: &[u8]) -> Result<Vec<u8>> {
    if blob.len() < 48 {
        bail!("aes-gcm blob too short ({})", blob.len());
    }
    let nonce = aes_gcm::Nonce::<U16>::from_slice(&blob[..16]);
    let payload = Payload {
        msg: &blob[32..],
        aad: &blob[16..32],
    };
    let plain = match key.len() {
        32 => AesGcm::<Aes256, U16>::new_from_slice(key)
            .map_err(|e| anyhow!("aes key: {e}"))?
            .decrypt(nonce, payload)
            .map_err(|e| anyhow!("aes-gcm: {e}"))?,
        16 => AesGcm::<Aes128, U16>::new_from_slice(key)
            .map_err(|e| anyhow!("aes key: {e}"))?
            .decrypt(nonce, payload)
            .map_err(|e| anyhow!("aes-gcm: {e}"))?,
        n => bail!("unsupported AES key length {n}"),
    };
    Ok(plain)
}

/// Apply the envelope's `encrypt` scheme to its `data` field.
pub fn decrypt_payload(cipher_key: Option<&[u8]>, encrypt: u8, data: &str) -> Result<Vec<u8>> {
    match encrypt {
        0 => Ok(data.as_bytes().to_vec()),
        1 => inflate(&B64.decode(data)?),
        2 => {
            let key = cipher_key.ok_or_else(|| anyhow!("no cipher key"))?;
            let raw = B64.decode(percent_decode(data))?;
            inflate(&gcm_decrypt(key, &raw)?)
        }
        3 => {
            let key = cipher_key.ok_or_else(|| anyhow!("no cipher key"))?;
            let raw = B64.decode(percent_decode(data))?;
            gcm_decrypt(key, &raw)
        }
        other => bail!("unsupported encrypt type {other}"),
    }
}

// -- client --------------------------------------------------------------------

/// One decrypted socket event.
#[derive(Debug, Clone)]
pub struct WsEvent {
    pub cmd: u16,
    pub sub_cmd: u8,
    pub version: u8,
    /// Decrypted body when possible, otherwise the raw envelope.
    pub payload: Value,
}

impl WsEvent {
    /// `true` for real-time or offline chat message frames (`501`, `521`, `510`, `511`, `515`, `570`, …).
    pub fn is_chat_ish(&self) -> bool {
        matches!(
            self.cmd,
            CMD_PUSH_MSG_1_1
                | CMD_PUSH_MSG_GROUP
                | CMD_PULL_MSG_1_1
                | CMD_PULL_MSG_GROUP
                | CMD_PULL_MSG_513
                | CMD_PULL_MSG_514
                | CMD_PULL_MSG_515
                | CMD_PULL_MSG_517
                | CMD_PULL_MSG_518
                | CMD_PUSH_MISS_MSG
                | CMD_GET_MSG
        )
    }
}

fn build_url(sess: &Session, endpoint_idx: usize) -> String {
    let trusted_endpoints: Vec<&String> = sess
        .domains
        .ws
        .iter()
        .filter(|u| crate::session::is_trusted_zalo_wss_url(u))
        .collect();
    let base = std::env::var("ZCALL_WS")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            if trusted_endpoints.is_empty() {
                None
            } else {
                Some(trusted_endpoints[endpoint_idx % trusted_endpoints.len()].clone())
            }
        })
        .unwrap_or_else(|| "wss://ws1-msg.chat.zalo.me".to_string());
    // The server's `zlpws` front end answers `501 Not Implemented` to a request line with an
    // empty path (`GET ?zpw_ver=...`), so always send an explicit `/`.
    let (host, query) = match base.split_once('?') {
        Some((h, q)) => (h, Some(q)),
        None => (base.as_str(), None),
    };
    // Authority-only URLs (`wss://host`) need an explicit `/` before the query string.
    let after_scheme = host.split_once("://").map(|(_, rest)| rest).unwrap_or(host);
    let has_path = after_scheme.contains('/');
    let mut url = format!("{host}{}", if has_path { "" } else { "/" });
    let extra = format!("{}&t={}", sess.common_params(), now_ms());
    url.push('?');
    if let Some(q) = query {
        url.push_str(q);
        url.push('&');
    }
    url.push_str(&extra);
    url
}

/// Queues the server told us to pull.
///
/// The auth payload lists the exact shard-local queue names (`603_1`, `610_1`, …); pulling a
/// queue the worker does not own (e.g. `604_0`) closes the socket with `3002 NOT_FOUND_WORKER`,
/// so only server-listed queues are used unless `ZCALL_WS_FORCE_VOIP=1` asks for `604_0`.
fn queues_from_auth(auth: &Value) -> Vec<(u16, u8)> {
    let mut out: Vec<(u16, u8)> = Vec::new();
    for key in ["ctrl_qCmds", "qCmds"] {
        if let Some(arr) = auth.pointer(&format!("/data/{key}")).and_then(|v| v.as_array()) {
            for q in arr {
                let cmd = q.get("cmd").and_then(|v| v.as_u64());
                let sub = q.get("subCmd").and_then(|v| v.as_u64()).unwrap_or(0);
                if let Some(cmd) = cmd {
                    let pair = (cmd as u16, sub as u8);
                    if !out.contains(&pair) {
                        out.push(pair);
                    }
                }
            }
        }
    }
    if std::env::var("ZCALL_WS_FORCE_VOIP").ok().as_deref() == Some("1")
        && !out.iter().any(|(c, _)| *c == CMD_CTRL_PULL_VOIP)
    {
        out.push((CMD_CTRL_PULL_VOIP, 0));
    }
    out
}

/// Persisted cursor state for one WebSocket offline queue (e.g. `510_0`, `511_0`, `603_1`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WsQueueCursor {
    pub last_id: String,
    #[serde(default)]
    pub pre_ids: Vec<String>,
}

fn valid_action_id_str(v: &Value) -> Option<String> {
    let text = match v {
        Value::Number(n) => {
            let u = n.as_u64()?;
            if u <= 1 {
                return None;
            }
            u.to_string()
        }
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() || trimmed == "0" || trimmed == "1" {
                return None;
            }
            if !trimmed.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            trimmed.to_string()
        }
        _ => return None,
    };
    Some(text)
}

fn parse_queue_key(qkey: &str) -> Option<(u16, u8)> {
    let (cmd_str, sub_str) = qkey.split_once('_')?;
    Some((cmd_str.parse::<u16>().ok()?, sub_str.parse::<u8>().ok()?))
}

fn canonical_pull_queue(cmd: u16, sub_cmd: u8) -> (u16, u8) {
    match cmd {
        CMD_PUSH_MSG_1_1 => (CMD_PULL_MSG_1_1, 0),
        CMD_PUSH_MSG_GROUP => (CMD_PULL_MSG_GROUP, 0),
        602 => (CMD_CTRL_PULL_CTRL, 1),
        _ => (cmd, sub_cmd),
    }
}

fn is_newer_action_id(candidate: &str, current: &str) -> bool {
    match (candidate.parse::<u128>(), current.parse::<u128>()) {
        (Ok(a), Ok(b)) => a > b,
        (Ok(a), Err(_)) => a > 1,
        _ => false,
    }
}

fn merge_pre_ids(existing: &mut Vec<String>, incoming: &[Value], last_id: &str) -> bool {
    let max_lid = last_id.parse::<u128>().unwrap_or(u128::MAX);
    let mut nums: Vec<(u128, String)> = existing
        .iter()
        .filter_map(|s| s.parse::<u128>().ok().map(|n| (n, s.clone())))
        .filter(|(n, _)| *n > 1 && *n <= max_lid)
        .collect();
    for val in incoming {
        if let Some(s) = valid_action_id_str(val) {
            if let Ok(n) = s.parse::<u128>() {
                if n <= max_lid {
                    nums.push((n, s));
                }
            }
        }
    }
    nums.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
    nums.dedup_by_key(|(n, _)| *n);
    nums.truncate(10);
    nums.reverse();
    let merged: Vec<String> = nums.into_iter().map(|(_, s)| s).collect();
    if *existing != merged {
        *existing = merged;
        true
    } else {
        false
    }
}

/// Load persisted WebSocket queue cursors from a specific JSON path.
pub fn load_ws_cursors_from_path(
    path: &std::path::Path,
) -> std::collections::HashMap<(u16, u8), WsQueueCursor> {
    let mut out = std::collections::HashMap::new();
    let Ok(text) = std::fs::read_to_string(path) else {
        return out;
    };
    let Ok(map) = serde_json::from_str::<std::collections::BTreeMap<String, WsQueueCursor>>(&text)
    else {
        return out;
    };
    for (k, mut cur) in map {
        let Some(pair) = parse_queue_key(&k) else {
            continue;
        };
        if cur.last_id.parse::<u128>().unwrap_or(0) <= 1 {
            continue;
        }
        cur.pre_ids
            .retain(|s| s.parse::<u128>().is_ok_and(|n| n > 1));
        cur.pre_ids.truncate(10);
        out.insert(pair, cur);
    }
    out
}

/// Persist WebSocket queue cursors atomically to a specific JSON path.
pub fn save_ws_cursors_to_path(
    path: &std::path::Path,
    cursors: &std::collections::HashMap<(u16, u8), WsQueueCursor>,
) -> Result<()> {
    let mut map = std::collections::BTreeMap::new();
    for ((cmd, sub), cur) in cursors {
        if cur.last_id.parse::<u128>().unwrap_or(0) > 1 {
            map.insert(format!("{cmd}_{sub}"), cur.clone());
        }
    }
    let text = serde_json::to_string(&map)?;
    crate::data_dir::write_private_atomic(path, text.as_bytes())
}

/// Load persisted WebSocket queue cursors for `uin` (`accounts/<uin>/ws_cursors.json`).
pub fn load_ws_cursors_for(uin: &str) -> std::collections::HashMap<(u16, u8), WsQueueCursor> {
    if !crate::account_manager::is_safe_uin(uin) {
        return std::collections::HashMap::new();
    }
    load_ws_cursors_from_path(&crate::account_manager::ws_cursors_path_for(uin))
}

/// Save persisted WebSocket queue cursors for `uin` (`accounts/<uin>/ws_cursors.json`).
pub fn save_ws_cursors_for(
    uin: &str,
    cursors: &std::collections::HashMap<(u16, u8), WsQueueCursor>,
) {
    if !crate::account_manager::is_safe_uin(uin) || cursors.is_empty() {
        return;
    }
    let path = crate::account_manager::ws_cursors_path_for(uin);
    let _ = save_ws_cursors_to_path(&path, cursors);
}

/// Return any queue keys in `payload.data.queueStatus` whose `evict` flag equals `1`.
pub fn extract_overflow_queues(payload: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let Some(qs) = payload.pointer("/data/queueStatus").and_then(Value::as_object) else {
        return out;
    };
    for (qkey, qval) in qs {
        let evicted = qval
            .get("evict")
            .and_then(|v| {
                v.as_i64()
                    .or_else(|| v.as_str()?.parse::<i64>().ok())
                    .or_else(|| v.as_bool().map(i64::from))
            })
            .unwrap_or(0)
            == 1;
        if evicted {
            out.push(qkey.clone());
        }
    }
    out
}

/// Update `cursors` from a decrypted WebSocket pull/push payload and return `(changed, overflow_queues)`.
pub fn update_cursors_from_payload(
    cmd: u16,
    sub_cmd: u8,
    payload: &Value,
    cursors: &mut std::collections::HashMap<(u16, u8), WsQueueCursor>,
) -> (bool, Vec<String>) {
    let mut changed = false;
    let overflow_queues = extract_overflow_queues(payload);
    let target = canonical_pull_queue(cmd, sub_cmd);

    if let Some(reset_id) = payload
        .pointer("/data/resetLastActionId")
        .and_then(valid_action_id_str)
    {
        let next = WsQueueCursor {
            last_id: reset_id,
            pre_ids: Vec::new(),
        };
        if cursors.get(&target) != Some(&next) {
            cursors.insert(target, next);
            changed = true;
        }
        return (changed, overflow_queues);
    }

    let mut updated_from_status = false;
    if let Some(qs) = payload.pointer("/data/queueStatus").and_then(Value::as_object) {
        for (qkey, qval) in qs {
            let Some(pair) = parse_queue_key(qkey) else {
                continue;
            };
            if let Some(lid) = qval.get("lastId").and_then(valid_action_id_str) {
                updated_from_status = true;
                let entry = match cursors.entry(pair) {
                    std::collections::hash_map::Entry::Vacant(v) => {
                        changed = true;
                        v.insert(WsQueueCursor {
                            last_id: lid,
                            pre_ids: Vec::new(),
                        })
                    }
                    std::collections::hash_map::Entry::Occupied(o) => {
                        let e = o.into_mut();
                        if is_newer_action_id(&lid, &e.last_id) {
                            e.last_id = lid;
                            changed = true;
                        }
                        e
                    }
                };
                if let Some(ids) = qval.get("ids").and_then(Value::as_array) {
                    let lid_copy = entry.last_id.clone();
                    if merge_pre_ids(&mut entry.pre_ids, ids, &lid_copy) {
                        changed = true;
                    }
                }
            }
        }
    }

    if !updated_from_status {
        if let Some(cursor_val) = extract_queue_cursor(cmd, sub_cmd, payload) {
            if let Some(lid) = valid_action_id_str(&cursor_val) {
                match cursors.get_mut(&target) {
                    Some(entry) => {
                        if is_newer_action_id(&lid, &entry.last_id) {
                            entry.last_id = lid;
                            changed = true;
                        }
                    }
                    None => {
                        cursors.insert(
                            target,
                            WsQueueCursor {
                                last_id: lid,
                                pre_ids: Vec::new(),
                            },
                        );
                        changed = true;
                    }
                }
            }
        }
    }

    (changed, overflow_queues)
}

/// Extract the latest queue cursor (`lastActionId`, `queueStatus.<q>.lastId`, or max item `actionId`)
/// from a decrypted WebSocket pull/push payload so reconnects do not replay old events from `lastId: 1`.
pub fn extract_queue_cursor(cmd: u16, sub_cmd: u8, payload: &Value) -> Option<Value> {
    let qkey = format!("{cmd}_{sub_cmd}");
    let (pull_cmd, pull_sub) = canonical_pull_queue(cmd, sub_cmd);
    let pull_qkey = format!("{pull_cmd}_{pull_sub}");
    if let Some(v) = payload
        .pointer("/data/lastActionId")
        .or_else(|| payload.pointer(&format!("/data/queueStatus/{qkey}/lastId")))
        .or_else(|| payload.pointer(&format!("/data/queueStatus/{pull_qkey}/lastId")))
    {
        if valid_action_id_str(v).is_some() {
            return Some(v.clone());
        }
    }
    let mut best: Option<(u128, String)> = None;
    for ptr in ["/data/controls", "/data/msgs", "/data/groupMsgs"] {
        let Some(items) = payload.pointer(ptr).and_then(Value::as_array) else {
            continue;
        };
        for item in items {
            let Some(raw) = item.get("actionId") else {
                continue;
            };
            let Some(text) = valid_action_id_str(raw) else {
                continue;
            };
            let Ok(num) = text.parse::<u128>() else {
                continue;
            };
            if best.as_ref().is_none_or(|(b, _)| num > *b) {
                best = Some((num, text));
            }
        }
    }
    best.map(|(_, s)| Value::String(s))
}

/// Build an initial or resumed WebSocket queue pull frame with optional persisted `preIds`.
pub fn pull_frame_with_entry(
    cmd: u16,
    sub_cmd: u8,
    req_id: &str,
    entry: Option<&WsQueueCursor>,
) -> Vec<u8> {
    let data = match entry.filter(|c| c.last_id.parse::<u128>().unwrap_or(0) > 1) {
        Some(cur) => json!({
            "first": false,
            "reqId": req_id,
            "lastId": cur.last_id,
            "preIds": cur.pre_ids,
        }),
        None => json!({
            "first": true,
            "reqId": req_id,
            "lastId": 1,
            "preIds": [],
        }),
    };
    encode_frame(cmd, sub_cmd, 1, Some(&data))
}

/// Build an initial or resumed WebSocket queue pull frame.
///
/// Uses `first: true, lastId: 1` when no cursor has been observed yet, and resumes from
/// `cursor` (`first: false`) on subsequent reconnects so stale control events are not replayed.
pub fn pull_frame_with_cursor(
    cmd: u16,
    sub_cmd: u8,
    req_id: &str,
    cursor: Option<&Value>,
) -> Vec<u8> {
    let data = match cursor {
        Some(last_id) => json!({
            "first": false,
            "reqId": req_id,
            "lastId": last_id,
            "preIds": [],
        }),
        None => json!({
            "first": true,
            "reqId": req_id,
            "lastId": 1,
            "preIds": [],
        }),
    };
    encode_frame(cmd, sub_cmd, 1, Some(&data))
}

fn pull_next_frame(
    cmd: u16,
    sub_cmd: u8,
    req_id: &str,
    last_id: Value,
    pre_ids: Value,
) -> Vec<u8> {
    let data = json!({
        "first": false,
        "reqId": req_id,
        "lastId": last_id,
        "preIds": pre_ids,
    });
    encode_frame(cmd, sub_cmd, 1, Some(&data))
}

/// Connect, authenticate, pull the control/voip queues, then stream events.
///
/// Reconnects forever with capped backoff. Dropping the returned receiver stops the task.
pub fn spawn(sess: Session) -> mpsc::UnboundedReceiver<WsEvent> {
    spawn_with_role(sess, SocketRole::Active)
}

/// Like [`spawn`], for an account that is signed in but not shown in the UI.
///
/// The socket only receives: it never becomes the target of [`send_ws_frame`], so
/// outbound frames of the active account cannot leak onto another account's connection.
pub fn spawn_passive(sess: Session) -> mpsc::UnboundedReceiver<WsEvent> {
    spawn_with_role(sess, SocketRole::Passive)
}

/// Whether a socket carries the UI's outbound frames or only listens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SocketRole {
    Active,
    Passive,
}

fn spawn_with_role(sess: Session, role: SocketRole) -> mpsc::UnboundedReceiver<WsEvent> {
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let mut backoff = 2u64;
        let mut endpoint_idx = 0usize;
        let uin = sess
            .login
            .as_ref()
            .map(|l| l.uin.clone())
            .unwrap_or_default();
        let mut queue_cursors = if uin.is_empty() {
            std::collections::HashMap::new()
        } else {
            let u = uin.clone();
            tokio::task::spawn_blocking(move || load_ws_cursors_for(&u))
                .await
                .unwrap_or_default()
        };
        loop {
            match run_once(&sess, &uin, &tx, endpoint_idx, role, &mut queue_cursors).await {
                Ok(reason) => trace(format!("closed: {reason}")),
                Err(e) => trace(format!("error: {e:#}")),
            }
            if !uin.is_empty() && !queue_cursors.is_empty() {
                let u = uin.clone();
                let snap = queue_cursors.clone();
                let _ = tokio::task::spawn_blocking(move || save_ws_cursors_for(&u, &snap)).await;
            }
            if tx.is_closed() {
                break;
            }
            endpoint_idx = endpoint_idx.wrapping_add(1);
            tokio::select! {
                _ = tx.closed() => break,
                _ = tokio::time::sleep(Duration::from_secs(backoff)) => {}
            }
            backoff = (backoff * 2).min(30);
        }
    });
    rx
}

/// Attach session credentials only when `url` is a trusted `wss://` Zalo endpoint.
fn attach_ws_handshake_headers(
    headers: &mut HeaderMap,
    url: &str,
    zpw_sek: Option<&str>,
) -> Result<()> {
    if crate::session::is_trusted_zalo_wss_url(url) {
        if let Some(sek) = zpw_sek.filter(|s| !s.is_empty()) {
            headers.insert(
                COOKIE,
                HeaderValue::from_str(&format!("zpw_sek={sek}; _zlang=vi"))?,
            );
            headers.insert("zpw_sek", HeaderValue::from_str(sek)?);
        }
    }
    headers.insert(ORIGIN, HeaderValue::from_static("https://chat.zalo.me"));
    headers.insert(USER_AGENT, HeaderValue::from_static(UA));
    Ok(())
}

async fn run_once(
    sess: &Session,
    uin: &str,
    tx: &mpsc::UnboundedSender<WsEvent>,
    endpoint_idx: usize,
    role: SocketRole,
    queue_cursors: &mut std::collections::HashMap<(u16, u8), WsQueueCursor>,
) -> Result<String> {
    let url = build_url(sess, endpoint_idx);
    trace(format!("connect {url}"));

    let mut req = url.clone().into_client_request()?;
    let effective_sek = sess.effective_zpw_sek();
    attach_ws_handshake_headers(req.headers_mut(), &url, effective_sek.as_deref())?;

    let (mut ws, resp) =
        match connect_async_with_config(req, Some(bounded_ws_config()), false).await {
        Ok(pair) => pair,
        Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => {
            let mut detail = format!("handshake status {}", resp.status());
            for (k, v) in resp.headers() {
                detail.push_str(&format!("\n  {k}: {}", v.to_str().unwrap_or("<bin>")));
            }
            bail!("{detail}");
        }
        Err(e) => return Err(e.into()),
    };
    trace(format!("handshake {}", resp.status()));

    const MAX_PENDING_OUTBOUND: usize = 32;
    let mut cipher_key: Option<Vec<u8>> = None;
    let mut authed = false;
    let mut pending_outbound: Vec<Vec<u8>> = Vec::new();
    let mut req_id = 0u64;
    let mut cursors_dirty = false;
    let mut last_cursor_save = std::time::Instant::now();
    let mut ping = tokio::time::interval(Duration::from_secs(PING_SECS));
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ping.tick().await; // consume the immediate first tick

    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Vec<u8>>();
    let (conn_guard, _out_tx) = ActiveConnGuard::activate(role, out_tx);
    loop {
        tokio::select! {
            // The owner dropped the receiver (account switched or removed): close the
            // connection instead of keeping a second session alive for that account.
            _ = tx.closed() => {
                return Ok("receiver dropped".into());
            }
            _ = ping.tick() => {
                if authed {
                    let body = json!({ "eventId": now_ms() });
                    let f = encode_frame(CMD_PING, SUB_KEEP_CONNECTION, 1, Some(&body));
                    ws.send(Message::Binary(f.into())).await?;
                    trace("-> ping");
                }
            }
            Some(frame) = out_rx.recv() => {
                if authed {
                    ws.send(Message::Binary(frame.into())).await?;
                    trace("-> outbound ws frame");
                } else if pending_outbound.len() < MAX_PENDING_OUTBOUND {
                    pending_outbound.push(frame);
                    trace("queued outbound ws frame until auth");
                } else {
                    trace("dropped outbound ws frame (pre-auth queue full)");
                }
            }
            incoming = ws.next() => {
                let Some(incoming) = incoming else {
                    return Ok("eof".into());
                };
                let incoming = incoming?;
                let buf = match incoming {
                    Message::Binary(b) => b,
                    Message::Text(t) => {
                        trace(format!("<- text {}", truncate(t.as_str(), 200)));
                        continue;
                    }
                    Message::Ping(p) => {
                        ws.send(Message::Pong(p)).await?;
                        continue;
                    }
                    Message::Close(c) => return Ok(format!("close {c:?}")),
                    _ => continue,
                };

                let Some((version, cmd, sub_cmd, envelope)) = decode_frame(&buf) else {
                    trace(format!("<- undecodable {} bytes", buf.len()));
                    continue;
                };

                let encrypt = envelope.get("encrypt").and_then(|v| v.as_u64()).unwrap_or(0) as u8;
                let err = envelope.get("error_code").and_then(|v| v.as_i64());
                trace(format!(
                    "<- v{version} cmd={cmd} sub={sub_cmd} enc={encrypt} err={err:?} {}",
                    truncate(&envelope.to_string(), 300)
                ));

                if cmd == CMD_AUTHEN {
                    if let Some(key) = envelope.get("key").and_then(|v| v.as_str()) {
                        if !key.is_empty() {
                            cipher_key = Some(B64.decode(key)?);
                            trace(format!(
                                "cipher key {} bytes",
                                cipher_key.as_ref().map(|k| k.len()).unwrap_or(0)
                            ));
                        }
                    }
                    let raw = envelope.get("data").and_then(|v| v.as_str()).unwrap_or_default();
                    let plain = decrypt_payload(cipher_key.as_deref(), encrypt, raw)?;
                    let text = String::from_utf8_lossy(&plain).into_owned();
                    trace(format!("auth body {}", truncate(&text, 1200)));
                    let auth: Value = serde_json::from_str(&text)?;
                    if auth.get("error_code").and_then(|v| v.as_i64()) != Some(0) {
                        return Err(anyhow!("auth rejected: {text}"));
                    }
                    authed = true;
                    conn_guard.mark_authed();
                    let _ = tx.send(WsEvent { cmd, sub_cmd, version, payload: auth.clone() });

                    for (qcmd, qsub) in queues_from_auth(&auth) {
                        let id = format!("req_{req_id}");
                        req_id += 1;
                        let cursor = queue_cursors.get(&(qcmd, qsub));
                        ws.send(Message::Binary(
                            pull_frame_with_entry(qcmd, qsub, &id, cursor),
                        ))
                        .await?;
                        trace(format!("-> pull {qcmd}_{qsub} {id}"));
                    }
                    for queued in pending_outbound.drain(..) {
                        ws.send(Message::Binary(queued.into())).await?;
                        trace("-> flushed queued outbound ws frame");
                    }
                    continue;
                }

                let payload = if encrypt == 0 {
                    envelope.clone()
                } else {
                    match envelope.get("data").and_then(|v| v.as_str()) {
                        Some(d) => decrypt_payload(cipher_key.as_deref(), encrypt, d)
                            .ok()
                            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                            .unwrap_or_else(|| envelope.clone()),
                        None => envelope.clone(),
                    }
                };
                let (cursor_changed, overflow_queues) =
                    update_cursors_from_payload(cmd, sub_cmd, &payload, queue_cursors);
                if !overflow_queues.is_empty() {
                    trace(format!("<- queue overflow: {}", overflow_queues.join(",")));
                }
                if cursor_changed {
                    cursors_dirty = true;
                }
                let is_pull_end = matches!(
                    cmd,
                    CMD_PULL_MSG_1_1
                        | CMD_PULL_MSG_GROUP
                        | CMD_PULL_MSG_513
                        | CMD_PULL_MSG_514
                        | CMD_PULL_MSG_515
                        | CMD_PULL_MSG_517
                        | CMD_PULL_MSG_518
                        | CMD_CTRL_PULL_CTRL
                        | CMD_CTRL_PULL_VOIP
                ) && payload.pointer("/data/more").and_then(|v| v.as_i64()).unwrap_or(0) == 0;
                if cursors_dirty
                    && !uin.is_empty()
                    && (is_pull_end || last_cursor_save.elapsed() >= Duration::from_secs(2))
                {
                    cursors_dirty = false;
                    last_cursor_save = std::time::Instant::now();
                    let u = uin.to_string();
                    let snap = queue_cursors.clone();
                    tokio::task::spawn_blocking(move || save_ws_cursors_for(&u, &snap));
                }
                if cmd == CMD_HAS_MSG {
                    if let (Some(qid), Some(ids)) = (
                        payload.pointer("/data/queueId").cloned(),
                        payload.pointer("/data/ids").cloned(),
                    ) {
                        let id = format!("req_{req_id}");
                        req_id += 1;
                        let get_req = json!({
                            "queueId": qid,
                            "ids": ids,
                            "lastId": "1",
                            "reqId": id,
                        });
                        let _ = ws
                            .send(Message::Binary(
                                encode_frame(CMD_GET_MSG, 0, 1, Some(&get_req)).into(),
                            ))
                            .await;
                        trace(format!("-> get_msg 570_0 {id}"));
                    }
                }
                if payload.pointer("/data/more").and_then(|v| v.as_i64()) == Some(1) {
                    let qkey = format!("{cmd}_{sub_cmd}");
                    let last_id = payload
                        .pointer("/data/lastActionId")
                        .or_else(|| payload.pointer(&format!("/data/queueStatus/{qkey}/lastId")))
                        .cloned()
                        .unwrap_or(json!(1));
                    let pre_ids = payload
                        .pointer(&format!("/data/queueStatus/{qkey}/ids"))
                        .cloned()
                        .unwrap_or_else(|| json!([]));
                    let id = format!("req_{req_id}");
                    req_id += 1;
                    let _ = ws
                        .send(Message::Binary(
                            pull_next_frame(cmd, sub_cmd, &id, last_id, pre_ids).into(),
                        ))
                        .await;
                    trace(format!("-> pull next {qkey} {id}"));
                }
                if cmd == CMD_SYNC_REQUEST
                    || cmd == CMD_SYNC_ACK_DELETE
                    || cmd == CMD_SYNC_MOBILE_WAKE_UP
                {
                    let err_code = payload
                        .get("error_code")
                        .or_else(|| payload.pointer("/data/error_code"))
                        .and_then(|v| v.as_i64())
                        .unwrap_or(0);
                    let err_msg = payload
                        .get("error_message")
                        .or_else(|| payload.pointer("/data/error_message"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    if cmd == CMD_SYNC_REQUEST {
                        if let Ok(mut g) = WS_SYNC_REQ_LAST_MSG.lock() {
                            *g = err_msg.clone();
                        }
                        WS_SYNC_REQ_LAST_ERR.store(err_code, std::sync::atomic::Ordering::Release);
                        WS_SYNC_REQ_ACK_GEN.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                    }
                    crate::logger::log_sync(&format!(
                        "WS về cmd={cmd} error_code={err_code} msg={err_msg}"
                    ));
                }
                if tx.send(WsEvent { cmd, sub_cmd, version, payload }).is_err() {
                    return Ok("receiver dropped".into());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::{DeflateEncoder, GzEncoder, ZlibEncoder};
    use flate2::Compression;
    use std::io::Write;

    #[test]
    fn inflate_roundtrips_gzip_zlib_and_raw_deflate() {
        let raw = b"hello ctdozlite websocket payload ".repeat(64);

        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(&raw).unwrap();
        let gz_bytes = gz.finish().unwrap();
        assert_eq!(inflate(&gz_bytes).unwrap(), raw);

        let mut zl = ZlibEncoder::new(Vec::new(), Compression::default());
        zl.write_all(&raw).unwrap();
        let zl_bytes = zl.finish().unwrap();
        assert_eq!(inflate(&zl_bytes).unwrap(), raw);

        let mut df = DeflateEncoder::new(Vec::new(), Compression::default());
        df.write_all(&raw).unwrap();
        let df_bytes = df.finish().unwrap();
        assert_eq!(inflate(&df_bytes).unwrap(), raw);
    }

    #[test]
    fn inflate_rejects_gzip_bomb_over_limit() {
        let raw = vec![0u8; MAX_WS_INFLATE_BYTES + 1024];
        let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
        gz.write_all(&raw).unwrap();
        let gz_bomb = gz.finish().unwrap();

        let err = inflate(&gz_bomb).unwrap_err();
        assert!(
            err.to_string()
                .contains("websocket payload exceeds 16777216 bytes after decompression"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn ws_handshake_headers_attach_zpw_sek_only_for_trusted_wss_zalo_hosts() {
        let mut trusted = HeaderMap::new();
        attach_ws_handshake_headers(
            &mut trusted,
            "wss://ws1-msg.chat.zalo.me/?zpw_ver=697",
            Some("tok_secret"),
        )
        .unwrap();
        assert_eq!(
            trusted.get(COOKIE).and_then(|v| v.to_str().ok()),
            Some("zpw_sek=tok_secret; _zlang=vi")
        );
        assert_eq!(
            trusted.get("zpw_sek").and_then(|v| v.to_str().ok()),
            Some("tok_secret")
        );

        for untrusted in [
            "ws://ws1-msg.chat.zalo.me/?zpw_ver=697",
            "wss://evil.example/?zpw_ver=697",
            "wss://evilzalo.me/?zpw_ver=697",
            "wss://user:pass@ws1-msg.chat.zalo.me/",
            "ws://127.0.0.1:9000/",
        ] {
            let mut h = HeaderMap::new();
            attach_ws_handshake_headers(&mut h, untrusted, Some("tok_secret")).unwrap();
            assert!(h.get(COOKIE).is_none(), "cookie leaked to {untrusted}");
            assert!(h.get("zpw_sek").is_none(), "zpw_sek leaked to {untrusted}");
        }
    }

    #[test]
    fn build_url_skips_plaintext_and_untrusted_session_ws_endpoints() {
        if std::env::var_os("ZCALL_WS").is_some() {
            return;
        }
        let mut sess = Session::new(false, false, false).unwrap();
        sess.domains.ws = vec![
            "ws://ws1-msg.chat.zalo.me".into(),
            "wss://evil.example".into(),
            "wss://ws3-msg.chat.zalo.me".into(),
        ];
        assert!(build_url(&sess, 0).starts_with("wss://ws3-msg.chat.zalo.me/?"));

        sess.domains.ws = vec!["ws://ws1-msg.chat.zalo.me".into(), "wss://evil.example".into()];
        assert!(build_url(&sess, 0).starts_with("wss://ws1-msg.chat.zalo.me/?"));
    }

    #[test]
    fn bounded_ws_config_caps_frame_and_message_at_16_mib() {
        let cfg = bounded_ws_config();
        assert_eq!(cfg.max_message_size, Some(MAX_WS_INFLATE_BYTES));
        assert_eq!(cfg.max_frame_size, Some(MAX_WS_INFLATE_BYTES));
        assert_eq!(MAX_WS_INFLATE_BYTES, 16 * 1024 * 1024);
    }

    #[test]
    fn stale_active_conn_guard_drop_does_not_clobber_newer_connection() {
        let (tx1, _rx1) = mpsc::unbounded_channel();
        let (guard1, _) = ActiveConnGuard::activate(SocketRole::Active, tx1);
        guard1.mark_authed();
        assert!(is_connected());

        let (tx2, mut rx2) = mpsc::unbounded_channel();
        let (guard2, _) = ActiveConnGuard::activate(SocketRole::Active, tx2);
        guard2.mark_authed();
        assert!(is_connected());

        drop(guard1);
        assert!(
            is_connected(),
            "dropping older socket guard must not clear newer active socket state"
        );
        assert!(send_sync_message_ws_request(&json!({"syncId": "s1"})));
        let frame = rx2.try_recv().expect("frame should route to newer active socket");
        let (_, cmd, sub, body) = decode_frame(&frame).expect("valid ws frame");
        assert_eq!(cmd, CMD_SYNC_REQUEST);
        assert_eq!(sub, 0);
        assert!(body["reqId"].as_str().unwrap_or("").starts_with("req_"));
        assert_eq!(body["data"]["syncId"], "s1");

        drop(guard2);
        assert!(!is_connected());
    }
}

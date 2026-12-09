//! Local HTTP REST API, Model Context Protocol (MCP) JSON-RPC 2.0 server, and Auto-Reply rules (#35).
//!
//! Enables third-party tools, automation scripts, and AI agents (Claude Desktop, Cursor, MCP clients)
//! to query threads/messages, search local history, send or schedule messages, configure auto-reply
//! rules, and export/sync conversation data over `127.0.0.1` or `stdio`.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Mutex;

use crate::chat;
use crate::scheduler;
use crate::session::Session;
use crate::store::{self, MessageStore};

pub const AUTOREPLY_FILE: &str = "autoreply_rules.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AutoReplyRule {
    pub id: String,
    pub keyword: String,
    /// `"contains"` (default), `"exact"`, or `"prefix"`.
    #[serde(default = "default_match_mode")]
    pub match_mode: String,
    pub reply_text: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Optional filter: `"all"`, `"direct"`, or `"group"`.
    #[serde(default = "default_scope")]
    pub scope: String,
}

fn default_match_mode() -> String {
    "contains".into()
}

fn default_true() -> bool {
    true
}

fn default_scope() -> String {
    "all".into()
}

pub fn load_autoreply_rules() -> Vec<AutoReplyRule> {
    std::fs::read_to_string(AUTOREPLY_FILE)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<AutoReplyRule>>(&s).ok())
        .unwrap_or_default()
}

pub fn save_autoreply_rules(rules: &[AutoReplyRule]) -> Result<()> {
    let text = serde_json::to_string_pretty(rules)?;
    crate::data_dir::write_private_atomic(std::path::Path::new(AUTOREPLY_FILE), text.as_bytes())?;
    Ok(())
}

fn parse_autoreply_rules(
    arr: &[Value],
) -> std::result::Result<Vec<AutoReplyRule>, (usize, serde_json::Error)> {
    arr.iter()
        .enumerate()
        .map(|(idx, v)| serde_json::from_value(v.clone()).map_err(|e| (idx, e)))
        .collect()
}

/// Match an incoming message against active auto-reply rules.
pub fn match_autoreply_rule(
    rules: &[AutoReplyRule],
    incoming_text: &str,
    is_group: bool,
) -> Option<AutoReplyRule> {
    let msg_lower = incoming_text.trim().to_lowercase();
    if msg_lower.is_empty() {
        return None;
    }
    for rule in rules {
        if !rule.enabled {
            continue;
        }
        let kw = rule.keyword.trim().to_lowercase();
        if kw.is_empty() || rule.reply_text.trim().is_empty() {
            continue;
        }
        match rule.scope.as_str() {
            "direct" if is_group => continue,
            "group" if !is_group => continue,
            _ => {}
        }
        let matched = match rule.match_mode.as_str() {
            "exact" => msg_lower == kw,
            "prefix" => msg_lower.starts_with(&kw),
            _ => msg_lower.contains(&kw),
        };
        if matched {
            return Some(rule.clone());
        }
    }
    None
}

fn resolve_db_for_uin(uin: &str, configured_db: &str) -> Option<String> {
    if !configured_db.is_empty() {
        Some(configured_db.to_string())
    } else {
        (!uin.is_empty()).then(|| store::db_path_for_account(uin))
    }
}

async fn resolve_session_context(
    session: &Arc<Mutex<Session>>,
    configured_db: &str,
) -> (String, Option<String>) {
    let uin = {
        let s = session.lock().await;
        s.login.as_ref().map(|l| l.uin.clone()).unwrap_or_default()
    };
    let db = resolve_db_for_uin(&uin, configured_db);
    (uin, db)
}

fn load_account_threads(uin: &str, db_path: &str, max_msgs: usize) -> Vec<chat::Thread> {
    let mut threads = if !uin.is_empty() {
        chat::load_threads_cache_for(uin)
    } else {
        chat::load_threads_cache()
    };
    store::load_history_into_threads(db_path, &mut threads, max_msgs);
    threads
}

/// Handle a single MCP JSON-RPC 2.0 request object and return the JSON-RPC response (`None` for notifications).
pub async fn handle_mcp_request(
    session: &Arc<Mutex<Session>>,
    req: &Value,
    db_path: &str,
) -> Option<Value> {
    handle_mcp_request_bound(session, req, db_path, &None).await
}

/// Bound variant: `bound = Some(thread_id)` locks thread-scoped tools to one thread.
pub async fn handle_mcp_request_bound(
    session: &Arc<Mutex<Session>>,
    req: &Value,
    db_path: &str,
    bound: &BoundThread,
) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    // JSON-RPC notifications have no `id`
    if id.is_none() || method.starts_with("notifications/") {
        return None;
    }
    let req_id = id.unwrap_or(Value::Null);

    match method {
        "initialize" => Some(json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "protocolVersion": "2024-11-05",
                "serverInfo": {
                    "name": "ctdozlite-mcp",
                    "version": env!("CARGO_PKG_VERSION")
                },
                "capabilities": {
                    "tools": { "listChanged": false },
                    "resources": { "listChanged": false }
                }
            }
        })),
        "ping" => Some(json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {}
        })),
        "resources/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "resources": [
                    {
                        "uri": "zalo://threads",
                        "name": "Danh sách hội thoại Zalo",
                        "mimeType": "application/json",
                        "description": "Danh sách tất cả cuộc trò chuyện cá nhân, nhóm và Cloud của tôi"
                    },
                    {
                        "uri": "zalo://scheduled",
                        "name": "Danh sách tin nhắn hẹn giờ",
                        "mimeType": "application/json",
                        "description": "Các tin nhắn đang chờ phát theo lịch hẹn"
                    },
                    {
                        "uri": "zalo://autoreply",
                        "name": "Quy tắc trả lời tự động",
                        "mimeType": "application/json",
                        "description": "Cấu hình từ khóa tự động trả lời tin nhắn"
                    }
                ]
            }
        })),
        "resources/read" => {
            let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
            let content = match uri {
                "zalo://threads" => {
                    let (uin, effective_db) = resolve_session_context(session, db_path).await;
                    match effective_db {
                        Some(ref db) => {
                            let mut threads = load_account_threads(&uin, db, 20);
                            if let Some(tid) = bound {
                                threads.retain(|t| t.id == *tid);
                            }
                            serde_json::to_string_pretty(&threads).unwrap_or_else(|_| "[]".into())
                        }
                        None => "[]".into(),
                    }
                }
                "zalo://scheduled" => {
                    let (_, effective_db) = resolve_session_context(session, db_path).await;
                    match effective_db {
                        Some(ref db) => {
                            let list = scheduler::list_pending_scheduled(db, bound.as_deref())
                                .unwrap_or_default();
                            serde_json::to_string_pretty(&list).unwrap_or_else(|_| "[]".into())
                        }
                        None => "[]".into(),
                    }
                }
                "zalo://autoreply" => {
                    if bound.is_some() {
                        json!({ "error": "wrong_thread: autoreply is global-only (run unbound --mcp)" })
                            .to_string()
                    } else {
                        let rules = load_autoreply_rules();
                        serde_json::to_string_pretty(&rules).unwrap_or_else(|_| "[]".into())
                    }
                }
                _ => json!({ "error": format!("Unknown resource URI: {uri}") }).to_string(),
            };
            Some(json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "contents": [{
                        "uri": uri,
                        "mimeType": "application/json",
                        "text": content
                    }]
                }
            }))
        }
        "tools/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "tools": [
                    {
                        "name": "zalo_status",
                        "description": "Kiểm tra trạng thái phiên đăng nhập ctdozlite và thống kê dữ liệu cục bộ",
                        "inputSchema": {
                            "type": "object",
                            "properties": {}
                        }
                    },
                    {
                        "name": "zalo_list_threads",
                        "description": "Liệt kê danh sách hội thoại (cá nhân, nhóm, Cloud của tôi)",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "limit": { "type": "integer", "description": "Số hội thoại tối đa (mặc định 50)" }
                            }
                        }
                    },
                    {
                        "name": "zalo_get_messages",
                        "description": "Đọc lịch sử tin nhắn của một hội thoại từ cơ sở dữ liệu cục bộ",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "thread_id": { "type": "string", "description": "ID hội thoại hoặc nhóm" },
                                "limit": { "type": "integer", "description": "Số tin nhắn gần nhất (mặc định 50)" }
                            },
                            "required": ["thread_id"]
                        }
                    },
                    {
                        "name": "zalo_search_messages",
                        "description": "Tìm kiếm tin nhắn theo từ khóa trên toàn bộ lịch sử lưu trữ",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "query": { "type": "string", "description": "Từ khóa cần tìm" },
                                "limit": { "type": "integer", "description": "Số kết quả tối đa (mặc định 50)" }
                            },
                            "required": ["query"]
                        }
                    },
                    {
                        "name": "zalo_send_message",
                        "description": "Gửi tin nhắn văn bản tới người dùng hoặc nhóm Zalo",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "to_id": { "type": "string", "description": "ID người nhận hoặc nhóm" },
                                "text": { "type": "string", "description": "Nội dung tin nhắn" },
                                "is_group": { "type": "boolean", "description": "true nếu gửi vào nhóm" }
                            },
                            "required": ["to_id", "text"]
                        }
                    },
                    {
                        "name": "zalo_schedule_message",
                        "description": "Hẹn giờ gửi tin nhắn vào một thời điểm trong tương lai",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "to_id": { "type": "string", "description": "ID người nhận hoặc nhóm" },
                                "thread_name": { "type": "string", "description": "Tên hiển thị của hội thoại" },
                                "text": { "type": "string", "description": "Nội dung tin nhắn" },
                                "when": { "type": "string", "description": "Thời점 phát tin: +15m, +2h, HH:MM, hoặc YYYY-MM-DD HH:MM" },
                                "is_group": { "type": "boolean", "description": "true nếu gửi vào nhóm" }
                            },
                            "required": ["to_id", "text", "when"]
                        }
                    },
                    {
                        "name": "zalo_privacy",
                        "description": "Xem hoặc bật/tắt quyền LLM đọc ảnh/file của 1 thread (mặc định TẮT)",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "action": { "type": "string", "description": "'status', 'on', hoặc 'off'" },
                                "thread_id": { "type": "string", "description": "ID hội thoại" }
                            },
                            "required": ["action", "thread_id"]
                        }
                    },
                    {
                        "name": "zalo_configure_autoreply",
                        "description": "Xem hoặc thêm quy tắc tự động trả lời tin nhắn theo từ khóa",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "action": { "type": "string", "description": "'list', 'add', hoặc 'clear'" },
                                "keyword": { "type": "string", "description": "Từ khóa kích hoạt (khi action='add')" },
                                "reply_text": { "type": "string", "description": "Nội dung tự động trả lời (khi action='add')" },
                                "match_mode": { "type": "string", "description": "'contains', 'exact', hoặc 'prefix'" }
                            },
                            "required": ["action"]
                        }
                    }
                ]
            }
        })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let (is_err, payload) = execute_tool_call(session, name, &args, db_path, bound).await;
            Some(json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "isError": is_err,
                    "content": [{
                        "type": "text",
                        "text": serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string())
                    }]
                }
            }))
        }
        _ => Some(json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "error": {
                "code": -32601,
                "message": format!("Method not found: {method}")
            }
        })),
    }
}

/// Bound thread scope for a per-thread agent session (`--mcp --thread <id>`).
/// `None` = global mode (legacy behaviour, all threads allowed).
pub type BoundThread = Option<String>;

/// Reject a tool call that targets a thread outside the bound scope.
fn check_thread_bound(bound: &BoundThread, tool: &str, got: Option<&str>) -> Option<(bool, Value)> {
    match (bound, got) {
        (Some(want), Some(got)) if got != want => Some((
            true,
            json!({ "error": format!("wrong_thread: tool '{tool}' locked to thread '{want}'") }),
        )),
        (Some(want), None) => Some((
            true,
            json!({ "error": format!("wrong_thread: tool '{tool}' requires thread '{want}'") }),
        )),
        _ => None,
    }
}

async fn execute_tool_call(
    session: &Arc<Mutex<Session>>,
    name: &str,
    args: &Value,
    db_path: &str,
    bound: &BoundThread,
) -> (bool, Value) {
    match name {
        "zalo_status" => {
            let (logged_in, uin, display_name) = {
                let s = session.lock().await;
                let logged_in = s.login.is_some() && s.zpw_sek.is_some();
                let uin = s.login.as_ref().map(|l| l.uin.clone()).unwrap_or_default();
                let display_name = s
                    .login
                    .as_ref()
                    .map(|l| l.display_name.clone())
                    .unwrap_or_default();
                (logged_in, uin, display_name)
            };
            let effective_db = resolve_db_for_uin(&uin, db_path);
            let (thread_count, scheduled_count) = match effective_db.as_deref() {
                Some(db) => {
                    let tc = MessageStore::open(db)
                        .and_then(|st| st.all_threads())
                        .map(|v| v.len())
                        .unwrap_or(0);
                    let sc = scheduler::list_pending_scheduled(db, None)
                        .map(|v| v.len())
                        .unwrap_or(0);
                    (tc, sc)
                }
                None => (0, 0),
            };
            (
                false,
                json!({
                    "ok": true,
                    "app": "ctdozlite",
                    "version": env!("CARGO_PKG_VERSION"),
                    "logged_in": logged_in,
                    "uin": uin,
                    "display_name": display_name,
                    "threads_in_db": thread_count,
                    "pending_scheduled": scheduled_count,
                }),
            )
        }
        "zalo_list_threads" => {
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(50)
                .min(500) as usize;
            let (uin, effective_db) = resolve_session_context(session, db_path).await;
            let Some(effective_db) = effective_db else {
                return (false, json!({ "threads": [] }));
            };
            let mut threads = load_account_threads(&uin, &effective_db, 5);
            if let Some(tid) = bound {
                threads.retain(|t| t.id == *tid);
            }
            let items: Vec<Value> = threads
                .into_iter()
                .take(limit)
                .map(|t| {
                    json!({
                        "id": t.id,
                        "name": t.name,
                        "is_group": t.is_group,
                        "preview": t.preview,
                        "time": t.time,
                        "message_count": t.messages.len(),
                    })
                })
                .collect();
            (false, json!({ "threads": items }))
        }
        "zalo_get_messages" => {
            if let Some(reject) = check_thread_bound(bound, "zalo_get_messages", args.get("thread_id").and_then(Value::as_str)) {
                return reject;
            }
            let Some(tid) = args.get("thread_id").and_then(Value::as_str) else {
                return (true, json!({ "error": "Missing required argument: thread_id" }));
            };
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(50)
                .min(500) as usize;
            let (_, effective_db) = resolve_session_context(session, db_path).await;
            let Some(effective_db) = effective_db else {
                return (false, json!({ "thread_id": tid, "messages": [] }));
            };
            match MessageStore::open(&effective_db).and_then(|st| st.messages_for(tid, limit)) {
                Ok(msgs) => (false, json!({ "thread_id": tid, "messages": msgs })),
                Err(e) => (true, json!({ "error": e.to_string() })),
            }
        }
        "zalo_search_messages" => {
            if bound.is_some() {
                return (
                    true,
                    json!({ "error": "wrong_thread: global search disabled in bound mode (run unbound --mcp)" }),
                );
            }
            let Some(q) = args.get("query").and_then(Value::as_str) else {
                return (true, json!({ "error": "Missing required argument: query" }));
            };
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(50)
                .min(200) as usize;
            let (_, effective_db) = resolve_session_context(session, db_path).await;
            let Some(effective_db) = effective_db else {
                return (false, json!({ "query": q, "results": [] }));
            };
            match MessageStore::open(&effective_db).and_then(|st| st.search_messages(q, limit)) {
                Ok(hits) => (false, json!({ "query": q, "results": hits })),
                Err(e) => (true, json!({ "error": e.to_string() })),
            }
        }
        "zalo_send_message" => {
            if let Some(reject) = check_thread_bound(bound, "zalo_send_message", args.get("to_id").and_then(Value::as_str)) {
                return reject;
            }
            let Some(to_id) = args.get("to_id").and_then(Value::as_str) else {
                return (true, json!({ "error": "Missing required argument: to_id" }));
            };
            let Some(text) = args.get("text").and_then(Value::as_str) else {
                return (true, json!({ "error": "Missing required argument: text" }));
            };
            let is_group = args.get("is_group").and_then(Value::as_bool).unwrap_or(false);
            let s = session.lock().await.clone();
            let res = if is_group {
                chat::send_group_message(&s, to_id, text).await
            } else {
                chat::send_message(&s, to_id, text).await
            };
            match res {
                Ok(resp) => (false, json!({ "ok": true, "to_id": to_id, "response": resp })),
                Err(e) => (true, json!({ "error": e.to_string() })),
            }
        }
        "zalo_schedule_message" => {
            if let Some(reject) = check_thread_bound(bound, "zalo_schedule_message", args.get("to_id").and_then(Value::as_str)) {
                return reject;
            }
            let Some(to_id) = args.get("to_id").and_then(Value::as_str) else {
                return (true, json!({ "error": "Missing required argument: to_id" }));
            };
            let Some(text) = args.get("text").and_then(Value::as_str) else {
                return (true, json!({ "error": "Missing required argument: text" }));
            };
            let Some(when) = args.get("when").and_then(Value::as_str) else {
                return (true, json!({ "error": "Missing required argument: when" }));
            };
            let thread_name = args
                .get("thread_name")
                .and_then(Value::as_str)
                .unwrap_or(to_id);
            let is_group = args.get("is_group").and_then(Value::as_bool).unwrap_or(false);
            let now_ts = crate::login::unix_now();
            let deliver_at = match when.parse::<i64>() {
                Ok(ts) if ts > now_ts => ts,
                _ => match scheduler::parse_custom_schedule_input(when, now_ts) {
                    Ok(ts) => ts,
                    Err(e) => return (true, json!({ "error": e })),
                },
            };
            let (_, effective_db) = resolve_session_context(session, db_path).await;
            let Some(effective_db) = effective_db else {
                return (true, json!({ "error": "Chưa đăng nhập phiên Zalo" }));
            };
            match scheduler::schedule_message(
                &effective_db,
                to_id,
                thread_name,
                is_group,
                text,
                deliver_at,
                now_ts,
            ) {
                Ok(item) => (false, json!({ "ok": true, "scheduled": item })),
                Err(e) => (true, json!({ "error": e.to_string() })),
            }
        }
        "zalo_privacy" => {
            let Some(tid) = args.get("thread_id").and_then(Value::as_str) else {
                return (true, json!({ "error": "Missing required argument: thread_id" }));
            };
            if let Some(reject) = check_thread_bound(bound, "zalo_privacy", Some(tid)) {
                return reject;
            }
            let action = args.get("action").and_then(Value::as_str).unwrap_or("status");
            let (_, effective_db) = resolve_session_context(session, db_path).await;
            let Some(effective_db) = effective_db else {
                return (true, json!({ "error": "Chưa đăng nhập phiên Zalo" }));
            };
            match crate::store::MessageStore::open(&effective_db) {
                Ok(mut st) => match action {
                    "on" | "off" => {
                        let val = if action == "on" { "true" } else { "false" };
                        match st.thread_kv_set(tid, crate::thread_script::PRIVACY_KEY, val) {
                            Ok(()) => {
                                let _ = st.push_script_log(tid, "privacy", "info", &format!("MCP set llm_read_attachments={val}"));
                                (false, json!({ "thread_id": tid, "llm_read_attachments": action == "on" }))
                            }
                            Err(e) => (true, json!({ "error": e.to_string() })),
                        }
                    }
                    _ => {
                        let on = crate::thread_script::privacy_allowed(&st, tid);
                        (false, json!({ "thread_id": tid, "llm_read_attachments": on }))
                    }
                },
                Err(e) => (true, json!({ "error": e.to_string() })),
            }
        }
        "zalo_configure_autoreply" => {
            // Bound sessions must not see or touch global autoreply rules:
            // rules match across ALL threads by keyword, so even `list`
            // leaks another thread's automation surface.
            if bound.is_some() {
                return (
                    true,
                    json!({ "error": "wrong_thread: autoreply is global-only (run unbound --mcp)" }),
                );
            }
            let action = args
                .get("action")
                .and_then(Value::as_str)
                .unwrap_or("list");
            let mut rules = load_autoreply_rules();
            match action {
                "list" => (false, json!({ "rules": rules })),
                "clear" => {
                    rules.clear();
                    let _ = save_autoreply_rules(&rules);
                    (false, json!({ "ok": true, "rules": rules }))
                }
                "add" => {
                    let kw = args
                        .get("keyword")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim();
                    let reply = args
                        .get("reply_text")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim();
                    if kw.is_empty() || reply.is_empty() {
                        return (
                            true,
                            json!({ "error": "Cần cung cấp cả keyword và reply_text" }),
                        );
                    }
                    let mode = args
                        .get("match_mode")
                        .and_then(Value::as_str)
                        .unwrap_or("contains")
                        .to_string();
                    let rule = AutoReplyRule {
                        id: format!("rule_{}", rules.len() + 1),
                        keyword: kw.to_string(),
                        match_mode: mode,
                        reply_text: reply.to_string(),
                        enabled: true,
                        scope: "all".into(),
                    };
                    rules.push(rule);
                    if let Err(e) = save_autoreply_rules(&rules) {
                        return (true, json!({ "error": e.to_string() }));
                    }
                    (false, json!({ "ok": true, "rules": rules }))
                }
                _ => (true, json!({ "error": format!("Unsupported action: {action}") })),
            }
        }
        _ => (true, json!({ "error": format!("Unknown tool: {name}") })),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum BoundedLine {
    Eof,
    Line(String),
    TooLong,
}

/// Read one newline-delimited UTF-8 line capped at `max_bytes` (excluding line terminator).
/// When a line exceeds `max_bytes`, buffered bytes are dropped and remaining bytes up to `\n`
/// (or EOF) are drained without further allocation so subsequent lines remain framed.
fn read_bounded_line<R: std::io::BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> std::io::Result<BoundedLine> {
    let mut buf = Vec::new();
    let mut exceeded = false;
    let soft_limit = max_bytes.saturating_add(1);
    loop {
        let available = match reader.fill_buf() {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if available.is_empty() {
            if exceeded || buf.len() > max_bytes {
                return Ok(BoundedLine::TooLong);
            }
            if buf.is_empty() {
                return Ok(BoundedLine::Eof);
            }
            return Ok(BoundedLine::Line(
                String::from_utf8(buf)
                    .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
            ));
        }
        if let Some(nl_pos) = available.iter().position(|&b| b == b'\n') {
            let chunk = &available[..nl_pos];
            if !exceeded {
                let effective = if chunk.is_empty() {
                    if buf.ends_with(b"\r") {
                        buf.pop();
                    }
                    chunk
                } else {
                    chunk.strip_suffix(b"\r").unwrap_or(chunk)
                };
                if buf.len().saturating_add(effective.len()) > max_bytes {
                    exceeded = true;
                    buf = Vec::new();
                } else {
                    buf.extend_from_slice(effective);
                }
            }
            reader.consume(nl_pos + 1);
            if exceeded {
                return Ok(BoundedLine::TooLong);
            }
            return Ok(BoundedLine::Line(
                String::from_utf8(buf)
                    .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
            ));
        }
        let len = available.len();
        if !exceeded {
            if buf.len().saturating_add(len) > soft_limit {
                exceeded = true;
                buf = Vec::new();
            } else {
                buf.extend_from_slice(available);
            }
        }
        reader.consume(len);
    }
}

/// Bound variant: `--mcp --thread <id>` locks thread-scoped tools to one thread.
pub async fn run_mcp_stdio_server_bound(
    session: Arc<Mutex<Session>>,
    db_path: &str,
    bound: BoundThread,
) -> Result<()> {
    if let Some(ref tid) = bound {
        eprintln!("🔒 MCP bound to thread: {tid}");
    }
    let (tx, mut rx) = tokio::sync::mpsc::channel::<std::io::Result<BoundedLine>>(4);
    std::thread::Builder::new()
        .name("mcp-stdio-stdin".into())
        .spawn(move || {
            let stdin = std::io::stdin();
            let mut reader = std::io::BufReader::new(stdin.lock());
            loop {
                match read_bounded_line(&mut reader, MAX_REQ_BYTES) {
                    Ok(BoundedLine::Eof) => break,
                    Ok(item) => {
                        if tx.blocking_send(Ok(item)).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = tx.blocking_send(Err(e));
                        break;
                    }
                }
            }
        })?;

    while let Some(item_res) = rx.recv().await {
        let resp = match item_res? {
            BoundedLine::Eof => break,
            BoundedLine::TooLong => Some(json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": {
                    "code": -32600,
                    "message": format!("Invalid Request: request line exceeds {MAX_REQ_BYTES} bytes")
                }
            })),
            BoundedLine::Line(line) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                match serde_json::from_str::<Value>(trimmed) {
                    Ok(req) => handle_mcp_request_bound(&session, &req, db_path, &bound).await,
                    Err(e) => Some(json!({
                        "jsonrpc": "2.0",
                        "id": null,
                        "error": {
                            "code": -32700,
                            "message": format!("Parse error: {e}")
                        }
                    })),
                }
            }
        };
        if let Some(r) = resp {
            let mut out = serde_json::to_string(&r)?;
            out.push('\n');
            tokio::task::spawn_blocking(move || -> std::io::Result<()> {
                use std::io::Write;
                let mut stdout = std::io::stdout().lock();
                stdout.write_all(out.as_bytes())?;
                stdout.flush()
            })
            .await??;
        }
    }
    Ok(())
}

/// Handle a REST API request and return `(status_code, json_body)`.
pub async fn handle_rest_request(
    session: &Arc<Mutex<Session>>,
    method: &str,
    path_and_query: &str,
    body: &str,
    db_path: &str,
) -> (u16, Value) {
    let (path, query_str) = path_and_query
        .split_once('?')
        .unwrap_or((path_and_query, ""));
    let query_params: HashMap<String, String> = query_str
        .split('&')
        .filter(|s| !s.is_empty())
        .filter_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            Some((url_decode(k), url_decode(v)))
        })
        .collect();

    match (method, path) {
        ("GET", "/api/v1/status") | ("GET", "/health") => {
            let (_, val) = execute_tool_call(session, "zalo_status", &json!({}), db_path, &None).await;
            (200, val)
        }
        ("GET", "/api/v1/threads") => {
            let limit = query_params
                .get("limit")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(100);
            let (_, val) = execute_tool_call(
                session,
                "zalo_list_threads",
                &json!({ "limit": limit }),
                db_path,
                &None,
            )
            .await;
            (200, val)
        }
        ("GET", p) if p.starts_with("/api/v1/threads/") && p.ends_with("/messages") => {
            let tid = p
                .trim_start_matches("/api/v1/threads/")
                .trim_end_matches("/messages")
                .trim_matches('/');
            let limit = query_params
                .get("limit")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(100);
            let (err, val) = execute_tool_call(
                session,
                "zalo_get_messages",
                &json!({ "thread_id": tid, "limit": limit }),
                db_path,
                &None,
            )
            .await;
            (if err { 400 } else { 200 }, val)
        }
        ("GET", "/api/v1/search") => {
            let q = query_params.get("q").cloned().unwrap_or_default();
            let limit = query_params
                .get("limit")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(50);
            let (err, val) = execute_tool_call(
                session,
                "zalo_search_messages",
                &json!({ "query": q, "limit": limit }),
                db_path,
                &None,
            )
            .await;
            (if err { 400 } else { 200 }, val)
        }
        ("POST", "/api/v1/messages/send") => {
            let payload: Value = serde_json::from_str(body).unwrap_or_else(|_| json!({}));
            let (err, val) =
                execute_tool_call(session, "zalo_send_message", &payload, db_path, &None).await;
            (if err { 400 } else { 200 }, val)
        }
        ("POST", "/api/v1/messages/schedule") => {
            let payload: Value = serde_json::from_str(body).unwrap_or_else(|_| json!({}));
            let mut normalized = payload.clone();
            if normalized.get("when").is_none() {
                if let Some(ts) = normalized.get("deliver_at") {
                    normalized["when"] = json!(ts.to_string());
                }
            }
            let (err, val) =
                execute_tool_call(session, "zalo_schedule_message", &normalized, db_path, &None).await;
            (if err { 400 } else { 200 }, val)
        }
        ("GET", "/api/v1/scheduled") => {
            let tid = query_params.get("thread_id").map(String::as_str);
            let (_, effective_db) = resolve_session_context(session, db_path).await;
            let Some(effective_db) = effective_db else {
                return (200, json!({ "ok": true, "scheduled": [] }));
            };
            match scheduler::list_pending_scheduled(&effective_db, tid) {
                Ok(list) => (200, json!({ "ok": true, "scheduled": list })),
                Err(e) => (500, json!({ "ok": false, "error": e.to_string() })),
            }
        }
        ("DELETE", p) if p.starts_with("/api/v1/scheduled/") => {
            let id_str = p.trim_start_matches("/api/v1/scheduled/").trim();
            let Ok(id) = id_str.parse::<i64>() else {
                return (400, json!({ "ok": false, "error": "Invalid scheduled id" }));
            };
            let (_, effective_db) = resolve_session_context(session, db_path).await;
            let Some(effective_db) = effective_db else {
                return (400, json!({ "ok": false, "error": "Chưa đăng nhập phiên Zalo" }));
            };
            match scheduler::cancel_scheduled_message(&effective_db, id) {
                Ok(cancelled) => (200, json!({ "ok": true, "cancelled": cancelled })),
                Err(e) => (500, json!({ "ok": false, "error": e.to_string() })),
            }
        }
        ("GET", "/api/v1/autoreply") => (200, json!({ "ok": true, "rules": load_autoreply_rules() })),
        ("POST", "/api/v1/autoreply") => {
            let payload: Value = match serde_json::from_str(body) {
                Ok(v) => v,
                Err(e) => {
                    return (
                        400,
                        json!({ "ok": false, "error": format!("Invalid JSON: {e}") }),
                    );
                }
            };
            if let Some(rules_val) = payload.get("rules") {
                let Some(arr) = rules_val.as_array() else {
                    return (
                        400,
                        json!({ "ok": false, "error": "Invalid 'rules': expected a JSON array" }),
                    );
                };
                let rules = match parse_autoreply_rules(arr) {
                    Ok(rules) => rules,
                    Err((idx, e)) => {
                        return (
                            400,
                            json!({
                                "ok": false,
                                "error": format!("Invalid autoreply rule at index {idx}: {e}")
                            }),
                        );
                    }
                };
                match save_autoreply_rules(&rules) {
                    Ok(()) => (200, json!({ "ok": true, "rules": rules })),
                    Err(e) => (500, json!({ "ok": false, "error": e.to_string() })),
                }
            } else {
                let (err, val) =
                    execute_tool_call(session, "zalo_configure_autoreply", &payload, db_path, &None).await;
                (if err { 400 } else { 200 }, val)
            }
        }
        ("GET", "/api/v1/export") => {
            let (uin, effective_db) = resolve_session_context(session, db_path).await;
            let (threads, scheduled) = match effective_db {
                Some(ref db) => (
                    load_account_threads(&uin, db, 1000),
                    scheduler::list_pending_scheduled(db, None).unwrap_or_default(),
                ),
                None => (Vec::new(), Vec::new()),
            };
            let autoreply = load_autoreply_rules();
            (
                200,
                json!({
                    "ok": true,
                    "exported_at": crate::login::unix_now(),
                    "version": env!("CARGO_PKG_VERSION"),
                    "threads": threads,
                    "scheduled_messages": scheduled,
                    "autoreply_rules": autoreply,
                }),
            )
        }
        ("POST", "/api/v1/mcp") => match serde_json::from_str::<Value>(body) {
            Ok(req) => match handle_mcp_request(session, &req, db_path).await {
                Some(resp) => (200, resp),
                None => (202, json!({ "ok": true })),
            },
            Err(e) => (
                400,
                json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32700, "message": format!("Invalid JSON: {e}") }
                }),
            ),
        },
        _ => (
            404,
            json!({
                "ok": false,
                "error": format!("Endpoint not found: {method} {path}"),
                "available_endpoints": [
                    "GET /api/v1/status",
                    "GET /api/v1/threads",
                    "GET /api/v1/threads/{id}/messages",
                    "GET /api/v1/search?q=<keyword>",
                    "POST /api/v1/messages/send",
                    "POST /api/v1/messages/schedule",
                    "GET /api/v1/scheduled",
                    "DELETE /api/v1/scheduled/{id}",
                    "GET /api/v1/autoreply",
                    "POST /api/v1/autoreply",
                    "GET /api/v1/export",
                    "POST /api/v1/mcp"
                ]
            }),
        ),
    }
}

const MAX_REQ_BYTES: usize = 262_144;

enum HttpReadError {
    EmptyEof,
    Io,
    BadRequest(&'static str),
    PayloadTooLarge,
}

pub use crate::app_lock::constant_time_eq;

/// Check whether an HTTP `Host` header refers only to loopback (`127.0.0.1`,
/// `localhost`, or `[::1]`) with an optional valid `u16` port.
pub fn is_allowed_loopback_host(host_header: &str) -> bool {
    let trimmed = host_header.trim();
    if let Some(rest) = trimmed.strip_prefix('[') {
        if rest == "::1]" {
            return true;
        }
        return rest.strip_prefix("::1]:").is_some_and(|port| {
            !port.is_empty()
                && port.bytes().all(|b| b.is_ascii_digit())
                && port.parse::<u16>().is_ok()
        });
    }
    let (host, port_opt) = match trimmed.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (trimmed, None),
    };
    let host_ok =
        host.eq_ignore_ascii_case("127.0.0.1") || host.eq_ignore_ascii_case("localhost");
    let port_ok = match port_opt {
        Some(port) => {
            !port.is_empty()
                && port.bytes().all(|b| b.is_ascii_digit())
                && port.parse::<u16>().is_ok()
        }
        None => true,
    };
    host_ok && port_ok
}

async fn write_http_json_response(
    stream: &mut tokio::net::TcpStream,
    status_line: &str,
    json_val: &Value,
) {
    let body_str = serde_json::to_string(json_val).unwrap_or_else(|_| "{}".into());
    let resp = format!(
        "HTTP/1.1 {status_line}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body_str.len(),
        body_str
    );
    let _ = stream.write_all(resp.as_bytes()).await;
}

fn parse_content_length(head: &str) -> std::result::Result<usize, &'static str> {
    let mut found: Option<usize> = None;
    for line in head.lines().skip(1) {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let header_name = name.trim();
        if header_name.eq_ignore_ascii_case("transfer-encoding") {
            return Err("Transfer-Encoding is not supported");
        }
        if !header_name.eq_ignore_ascii_case("content-length") {
            continue;
        }
        let raw_val = value.trim();
        if raw_val.is_empty() || !raw_val.bytes().all(|b| b.is_ascii_digit()) {
            return Err("Invalid Content-Length header");
        }
        let parsed = raw_val
            .parse::<usize>()
            .map_err(|_| "Invalid Content-Length header")?;
        if let Some(prev) = found {
            if prev != parsed {
                return Err("Conflicting Content-Length headers");
            }
        } else {
            found = Some(parsed);
        }
    }
    Ok(found.unwrap_or(0))
}

fn is_bearer_authorized(head: &str, expected_token: &str) -> bool {
    let mut auth_val: Option<&str> = None;
    for line in head.lines().skip(1) {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if !name.trim().eq_ignore_ascii_case("authorization") {
            continue;
        }
        if auth_val.is_some() {
            return false;
        }
        auth_val = Some(value.trim());
    }
    let Some(val) = auth_val else {
        return false;
    };
    let Some(prefix) = val.get(..7) else {
        return false;
    };
    if !prefix.eq_ignore_ascii_case("bearer ") {
        return false;
    }
    let provided = val[7..].trim();
    !provided.is_empty() && constant_time_eq(provided.as_bytes(), expected_token.as_bytes())
}

async fn read_http_request(
    stream: &mut tokio::net::TcpStream,
) -> std::result::Result<(String, String), HttpReadError> {
    let mut raw_buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 8192];
    let header_end = loop {
        if let Some(pos) = raw_buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        if raw_buf.len() >= MAX_REQ_BYTES {
            return Err(HttpReadError::PayloadTooLarge);
        }
        let max_read = (MAX_REQ_BYTES - raw_buf.len()).min(chunk.len());
        let n = stream
            .read(&mut chunk[..max_read])
            .await
            .map_err(|_| HttpReadError::Io)?;
        if n == 0 {
            if raw_buf.is_empty() {
                return Err(HttpReadError::EmptyEof);
            }
            return Err(HttpReadError::BadRequest("Malformed HTTP request"));
        }
        raw_buf.extend_from_slice(&chunk[..n]);
    };

    let head = String::from_utf8_lossy(&raw_buf[..header_end]).into_owned();
    let content_len = parse_content_length(&head).map_err(HttpReadError::BadRequest)?;
    let body_start = header_end + 4;
    let total_needed = body_start
        .checked_add(content_len)
        .filter(|&total| total <= MAX_REQ_BYTES)
        .ok_or(HttpReadError::PayloadTooLarge)?;

    while raw_buf.len() < total_needed {
        let remaining = total_needed - raw_buf.len();
        let to_read = remaining.min(chunk.len());
        let n = stream
            .read(&mut chunk[..to_read])
            .await
            .map_err(|_| HttpReadError::Io)?;
        if n == 0 {
            return Err(HttpReadError::BadRequest("Incomplete HTTP request body"));
        }
        raw_buf.extend_from_slice(&chunk[..n]);
    }

    let body_end = raw_buf.len().min(total_needed);
    let body = String::from_utf8_lossy(&raw_buf[body_start..body_end]).into_owned();
    Ok((head, body))
}

async fn handle_http_connection(
    mut stream: tokio::net::TcpStream,
    sess: Arc<Mutex<Session>>,
    db: String,
    tok: String,
) {
    let read_res = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        read_http_request(&mut stream),
    )
    .await;
    let (head, body_part) = match read_res {
        Ok(Ok(req)) => req,
        Ok(Err(HttpReadError::EmptyEof | HttpReadError::Io)) => return,
        Ok(Err(HttpReadError::BadRequest(msg))) => {
            write_http_json_response(
                &mut stream,
                "400 Bad Request",
                &json!({ "ok": false, "error": msg }),
            )
            .await;
            return;
        }
        Ok(Err(HttpReadError::PayloadTooLarge)) => {
            write_http_json_response(
                &mut stream,
                "413 Payload Too Large",
                &json!({ "ok": false, "error": "Payload exceeds maximum request size" }),
            )
            .await;
            return;
        }
        Err(_) => {
            write_http_json_response(
                &mut stream,
                "408 Request Timeout",
                &json!({ "ok": false, "error": "Request timeout" }),
            )
            .await;
            return;
        }
    };

    let mut lines = head.lines();
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let path = parts.next().unwrap_or("/");

    let mut has_host = false;
    let mut forbidden_host = false;
    for line in head.lines().skip(1) {
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("host") {
                has_host = true;
                if !is_allowed_loopback_host(value) {
                    forbidden_host = true;
                }
            }
        }
    }
    if !has_host || forbidden_host {
        write_http_json_response(
            &mut stream,
            "403 Forbidden",
            &json!({ "ok": false, "error": "Forbidden Host header" }),
        )
        .await;
        return;
    }

    let authorized = is_bearer_authorized(&head, &tok);
    if !authorized {
        write_http_json_response(
            &mut stream,
            "401 Unauthorized",
            &json!({ "ok": false, "error": "Unauthorized: invalid or missing Bearer token" }),
        )
        .await;
        return;
    }

    let (status, json_val) = handle_rest_request(&sess, method, path, &body_part, &db).await;
    let status_text = match status {
        200 => "200 OK",
        202 => "202 Accepted",
        400 => "400 Bad Request",
        404 => "404 Not Found",
        _ => "500 Internal Server Error",
    };
    write_http_json_response(&mut stream, status_text, &json_val).await;
}

/// Spawn the local HTTP REST & MCP server on `127.0.0.1:<port>`.
pub async fn run_local_http_server(
    session: Arc<Mutex<Session>>,
    port: u16,
    db_path: String,
) -> Result<()> {
    let expected_token = std::env::var("CTDOZLITE_API_TOKEN")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| anyhow::anyhow!("Cần đặt CTDOZLITE_API_TOKEN để bật REST/MCP HTTP"))?;
    let bind_addr = format!("127.0.0.1:{port}");
    let listener = TcpListener::bind(&bind_addr).await?;
    let sem = Arc::new(tokio::sync::Semaphore::new(32));

    loop {
        let Ok(permit) = sem.clone().acquire_owned().await else {
            break;
        };
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(err) => {
                crate::logger::log_error("api_mcp::accept", &err.to_string());
                drop(permit);
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                continue;
            }
        };
        let sess = session.clone();
        let db = db_path.clone();
        let tok = expected_token.clone();
        tokio::spawn(async move {
            let _permit = permit;
            handle_http_connection(stream, sess, db, tok).await;
        });
    }
    Ok(())
}

fn url_decode(s: &str) -> String {
    crate::crypto::percent_decode(s, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpStream;

    #[test]
    fn constant_time_eq_compares_bytes_accurately() {
        assert!(constant_time_eq(b"secret", b"secret"));
        assert!(constant_time_eq(b"", b""));
        assert!(!constant_time_eq(b"secret", b"secreT"));
        assert!(!constant_time_eq(b"secret", b"secret1"));
    }

    #[test]
    fn is_allowed_loopback_host_validates_host_and_port() {
        assert!(is_allowed_loopback_host("127.0.0.1"));
        assert!(is_allowed_loopback_host("127.0.0.1:17890"));
        assert!(is_allowed_loopback_host("localhost"));
        assert!(is_allowed_loopback_host("LOCALHOST:8080"));
        assert!(is_allowed_loopback_host(" [::1] "));
        assert!(is_allowed_loopback_host("[::1]:17890"));

        assert!(!is_allowed_loopback_host(""));
        assert!(!is_allowed_loopback_host("evil.com"));
        assert!(!is_allowed_loopback_host("localhost.evil.com"));
        assert!(!is_allowed_loopback_host("0.0.0.0:17890"));
        assert!(!is_allowed_loopback_host("127.0.0.1:"));
        assert!(!is_allowed_loopback_host("127.0.0.1:+80"));
        assert!(!is_allowed_loopback_host("127.0.0.1:70000"));
        assert!(!is_allowed_loopback_host("[::1]:"));
        assert!(!is_allowed_loopback_host("[::1]:abc"));
        assert!(!is_allowed_loopback_host("[::1]:+80"));
        assert!(!is_allowed_loopback_host("[::ffff:127.0.0.1]"));
    }

    async fn roundtrip_raw_http(chunks: &[&[u8]]) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let session = Arc::new(Mutex::new(Session::new(false, false, false).unwrap()));

        let srv = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            handle_http_connection(stream, session, String::new(), "test-tok".into()).await;
        });

        let mut client = TcpStream::connect(addr).await.unwrap();
        for c in chunks {
            client.write_all(c).await.unwrap();
            client.flush().await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let mut resp = Vec::new();
        client.read_to_end(&mut resp).await.unwrap();
        srv.await.unwrap();
        String::from_utf8_lossy(&resp).into_owned()
    }

    #[tokio::test]
    async fn local_http_handles_chunked_post_host_check_and_auth() {
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
        let head = format!(
            "POST /api/v1/mcp HTTP/1.1\r\nHost: localhost:17890\r\nAuthorization: Bearer test-tok\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        let split_head = head.len() / 2;
        let split_body = body.len() / 2;
        let ok_resp = roundtrip_raw_http(&[
            &head.as_bytes()[..split_head],
            &head.as_bytes()[split_head..],
            &body.as_bytes()[..split_body],
            &body.as_bytes()[split_body..],
        ])
        .await;
        assert!(ok_resp.starts_with("HTTP/1.1 200 OK\r\n"), "{ok_resp}");
        assert!(ok_resp.contains("\"tools\""), "{ok_resp}");

        let bad_host = roundtrip_raw_http(&[
            b"GET /api/v1/status HTTP/1.1\r\nHost: 127.0.0.1\r\nHost: evil.com\r\nAuthorization: Bearer test-tok\r\n\r\n",
        ])
        .await;
        assert!(
            bad_host.starts_with("HTTP/1.1 403 Forbidden\r\n"),
            "{bad_host}"
        );
        assert!(bad_host.contains("Forbidden Host header"), "{bad_host}");

        let bad_auth = roundtrip_raw_http(&[
            b"GET /api/v1/status HTTP/1.1\r\nHost: [::1]:17890\r\nAuthorization: Bearer wrong\r\n\r\n",
        ])
        .await;
        assert!(
            bad_auth.starts_with("HTTP/1.1 401 Unauthorized\r\n"),
            "{bad_auth}"
        );

        let bad_cl = roundtrip_raw_http(&[
            b"POST /api/v1/mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer test-tok\r\nContent-Length: nope\r\n\r\n",
        ])
        .await;
        assert!(bad_cl.starts_with("HTTP/1.1 400 Bad Request\r\n"), "{bad_cl}");

        let too_big = roundtrip_raw_http(&[
            b"POST /api/v1/mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer test-tok\r\nContent-Length: 300000\r\n\r\n",
        ])
        .await;
        assert!(
            too_big.starts_with("HTTP/1.1 413 Payload Too Large\r\n"),
            "{too_big}"
        );

        let missing_host = roundtrip_raw_http(&[
            b"GET /api/v1/status HTTP/1.1\r\nAuthorization: Bearer test-tok\r\n\r\n",
        ])
        .await;
        assert!(
            missing_host.starts_with("HTTP/1.1 403 Forbidden\r\n"),
            "{missing_host}"
        );
        assert!(
            missing_host.contains("Forbidden Host header"),
            "{missing_host}"
        );

        let mut client = {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let session = Arc::new(Mutex::new(Session::new(false, false, false).unwrap()));
            let srv = tokio::spawn(async move {
                let (stream, _) = listener.accept().await.unwrap();
                handle_http_connection(stream, session, String::new(), "test-tok".into()).await;
            });
            let mut stream = TcpStream::connect(addr).await.unwrap();
            stream
                .write_all(b"POST /api/v1/mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer test-tok\r\nContent-Length: 50\r\n\r\n{\"id\":1")
                .await
                .unwrap();
            stream.shutdown().await.unwrap();
            let mut resp = Vec::new();
            stream.read_to_end(&mut resp).await.unwrap();
            srv.await.unwrap();
            String::from_utf8_lossy(&resp).into_owned()
        };
        client.make_ascii_lowercase();
        assert!(client.starts_with("http/1.1 400 bad request\r\n"), "{client}");
        assert!(client.contains("incomplete http request body"), "{client}");

        let te_chunked = roundtrip_raw_http(&[
            b"POST /api/v1/mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer test-tok\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
        ])
        .await;
        assert!(
            te_chunked.starts_with("HTTP/1.1 400 Bad Request\r\n"),
            "{te_chunked}"
        );

        let multi_auth = roundtrip_raw_http(&[
            b"GET /api/v1/status HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer wrong\r\nAuthorization: Bearer test-tok\r\n\r\n",
        ])
        .await;
        assert!(
            multi_auth.starts_with("HTTP/1.1 401 Unauthorized\r\n"),
            "{multi_auth}"
        );

        let lower_bearer = roundtrip_raw_http(&[
            b"GET /api/v1/status HTTP/1.1\r\nHost: 127.0.0.1\r\nauthorization: bearer test-tok\r\n\r\n",
        ])
        .await;
        assert!(
            lower_bearer.starts_with("HTTP/1.1 200 OK\r\n"),
            "{lower_bearer}"
        );
    }

    struct TempDbGuard(std::path::PathBuf);

    impl TempDbGuard {
        fn new(tag: &str) -> Self {
            static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "ctdo-api-mcp-{tag}-{}-{}.db",
                std::process::id(),
                SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            Self(path)
        }

        fn as_str(&self) -> String {
            self.0.to_string_lossy().into_owned()
        }
    }

    impl Drop for TempDbGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
            let mut wal = self.0.as_os_str().to_os_string();
            wal.push("-wal");
            let _ = std::fs::remove_file(wal);
            let mut shm = self.0.as_os_str().to_os_string();
            shm.push("-shm");
            let _ = std::fs::remove_file(shm);
        }
    }

    #[tokio::test]
    async fn bound_zalo_list_threads_hides_other_threads() {
        let db = TempDbGuard::new("bound-list");
        let db_str = db.as_str();
        let make_thread = |id: &str, name: &str, text: &str, ts: i64| chat::Thread {
            id: id.into(),
            name: name.into(),
            preview: text.into(),
            time: "12:00".into(),
            messages: vec![chat::ChatMessage {
                id: format!("m-{id}"),
                sender: name.into(),
                text: text.into(),
                time: "12:00".into(),
                ts,
                ..Default::default()
            }],
            ..Default::default()
        };
        {
            let mut st = MessageStore::open(&db_str).unwrap();
            store::persist_threads(
                &mut st,
                &[
                    make_thread("t-alpha", "Alpha", "secret alpha", 300),
                    make_thread("t-beta", "Beta", "allowed beta", 200),
                    make_thread("t-gamma", "Gamma", "secret gamma", 100),
                ],
            )
            .unwrap();
        }
        let mut raw_sess = Session::new(false, false, false).unwrap();
        raw_sess.login = Some(crate::session::LoginInfo {
            uin: "test-bound-uin-0001".into(),
            ..Default::default()
        });
        let session = Arc::new(Mutex::new(raw_sess));

        let req = json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "zalo_list_threads",
                "arguments": { "limit": 1 }
            }
        });
        let resp = handle_mcp_request_bound(&session, &req, &db_str, &Some("t-beta".into()))
            .await
            .unwrap();
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        let body: Value = serde_json::from_str(text).unwrap();
        let threads = body["threads"].as_array().unwrap();
        assert_eq!(threads.len(), 1, "unexpected threads: {body}");
        assert_eq!(threads[0]["id"], "t-beta");
        assert!(!text.contains("t-alpha") && !text.contains("secret alpha"), "{text}");
        assert!(!text.contains("t-gamma") && !text.contains("secret gamma"), "{text}");

        let missing = handle_mcp_request_bound(&session, &req, &db_str, &Some("t-missing".into()))
            .await
            .unwrap();
        let missing_body: Value =
            serde_json::from_str(missing["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(missing_body["threads"].as_array().unwrap().len(), 0);

        let all_req = json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": {
                "name": "zalo_list_threads",
                "arguments": { "limit": 10 }
            }
        });
        let unbound = handle_mcp_request_bound(&session, &all_req, &db_str, &None)
            .await
            .unwrap();
        let unbound_body: Value =
            serde_json::from_str(unbound["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(unbound_body["threads"].as_array().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn post_autoreply_rejects_invalid_rules_without_overwriting() {
        let before = std::fs::read(AUTOREPLY_FILE).ok();
        let session = Arc::new(Mutex::new(Session::new(false, false, false).unwrap()));

        let partial_invalid = json!({
            "rules": [
                { "id": "r1", "keyword": "hi", "reply_text": "hello" },
                { "id": "r2", "keyword": "missing-reply" }
            ]
        })
        .to_string();
        let (status, val) =
            handle_rest_request(&session, "POST", "/api/v1/autoreply", &partial_invalid, "").await;
        assert_eq!(status, 400, "{val}");
        assert_eq!(val["ok"], false);
        assert!(
            val["error"].as_str().unwrap_or("").contains("index 1"),
            "{val}"
        );

        let (status2, val2) = handle_rest_request(
            &session,
            "POST",
            "/api/v1/autoreply",
            r#"{"rules":"not-an-array"}"#,
            "",
        )
        .await;
        assert_eq!(status2, 400, "{val2}");
        assert_eq!(val2["ok"], false);

        let (status3, val3) =
            handle_rest_request(&session, "POST", "/api/v1/autoreply", "{bad-json", "").await;
        assert_eq!(status3, 400, "{val3}");
        assert_eq!(val3["ok"], false);

        assert_eq!(std::fs::read(AUTOREPLY_FILE).ok(), before);

        let parsed = parse_autoreply_rules(&[json!({
            "id": "r1",
            "keyword": "hi",
            "reply_text": "hello"
        })])
        .unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].match_mode, "contains");
        assert!(parsed[0].enabled);
        assert_eq!(parsed[0].scope, "all");
    }

    #[tokio::test]
    async fn bound_resources_read_enforces_thread_isolation() {
        let db = TempDbGuard::new("bound-res");
        let db_str = db.as_str();
        let make_thread = |id: &str, name: &str, text: &str, ts: i64| chat::Thread {
            id: id.into(),
            name: name.into(),
            preview: text.into(),
            time: "12:00".into(),
            messages: vec![chat::ChatMessage {
                id: format!("m-{id}"),
                sender: name.into(),
                text: text.into(),
                time: "12:00".into(),
                ts,
                ..Default::default()
            }],
            ..Default::default()
        };
        {
            let mut st = MessageStore::open(&db_str).unwrap();
            store::persist_threads(
                &mut st,
                &[
                    make_thread("t-alpha", "Alpha", "secret alpha", 300),
                    make_thread("t-beta", "Beta", "allowed beta", 200),
                ],
            )
            .unwrap();
        }
        let now = crate::login::unix_now();
        scheduler::schedule_message(&db_str, "t-alpha", "Alpha", false, "sched alpha", now + 600, now)
            .unwrap();
        scheduler::schedule_message(&db_str, "t-beta", "Beta", false, "sched beta", now + 600, now)
            .unwrap();

        let mut raw_sess = Session::new(false, false, false).unwrap();
        raw_sess.login = Some(crate::session::LoginInfo {
            uin: "test-bound-res-uin-0001".into(),
            ..Default::default()
        });
        let session = Arc::new(Mutex::new(raw_sess));
        let bound = Some("t-beta".to_string());

        let threads_req = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "resources/read",
            "params": { "uri": "zalo://threads" }
        });
        let threads_resp = handle_mcp_request_bound(&session, &threads_req, &db_str, &bound)
            .await
            .unwrap();
        let threads_txt = threads_resp["result"]["contents"][0]["text"].as_str().unwrap();
        let threads_arr: Vec<Value> = serde_json::from_str(threads_txt).unwrap();
        assert_eq!(threads_arr.len(), 1, "{threads_txt}");
        assert_eq!(threads_arr[0]["id"], "t-beta");
        assert!(!threads_txt.contains("t-alpha") && !threads_txt.contains("secret alpha"));

        let sched_req = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "resources/read",
            "params": { "uri": "zalo://scheduled" }
        });
        let sched_resp = handle_mcp_request_bound(&session, &sched_req, &db_str, &bound)
            .await
            .unwrap();
        let sched_txt = sched_resp["result"]["contents"][0]["text"].as_str().unwrap();
        let sched_arr: Vec<Value> = serde_json::from_str(sched_txt).unwrap();
        assert_eq!(sched_arr.len(), 1, "{sched_txt}");
        assert_eq!(sched_arr[0]["thread_id"], "t-beta");
        assert!(!sched_txt.contains("sched alpha"));

        let sched_unbound = handle_mcp_request_bound(&session, &sched_req, &db_str, &None)
            .await
            .unwrap();
        let sched_unbound_arr: Vec<Value> =
            serde_json::from_str(sched_unbound["result"]["contents"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(sched_unbound_arr.len(), 2);

        let ar_req = json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "resources/read",
            "params": { "uri": "zalo://autoreply" }
        });
        let ar_resp = handle_mcp_request_bound(&session, &ar_req, &db_str, &bound)
            .await
            .unwrap();
        let ar_val: Value =
            serde_json::from_str(ar_resp["result"]["contents"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(
            ar_val["error"],
            "wrong_thread: autoreply is global-only (run unbound --mcp)"
        );
    }

    #[test]
    fn read_bounded_line_caps_size_and_drains_to_next_newline() {
        let input = b"hello\nhello\r\nthis-line-is-way-too-long\nok\n\ntail!!";
        let mut reader = std::io::BufReader::with_capacity(4, std::io::Cursor::new(&input[..]));

        assert_eq!(read_bounded_line(&mut reader, 5).unwrap(), BoundedLine::Line("hello".into()));
        assert_eq!(read_bounded_line(&mut reader, 5).unwrap(), BoundedLine::Line("hello".into()));
        assert_eq!(read_bounded_line(&mut reader, 5).unwrap(), BoundedLine::TooLong);
        assert_eq!(read_bounded_line(&mut reader, 5).unwrap(), BoundedLine::Line("ok".into()));
        assert_eq!(read_bounded_line(&mut reader, 5).unwrap(), BoundedLine::Line(String::new()));
        assert_eq!(read_bounded_line(&mut reader, 5).unwrap(), BoundedLine::TooLong);
        assert_eq!(read_bounded_line(&mut reader, 5).unwrap(), BoundedLine::Eof);

        let split_crlf = b"12345\r\nabc";
        let mut split_reader =
            std::io::BufReader::with_capacity(6, std::io::Cursor::new(&split_crlf[..]));
        assert_eq!(
            read_bounded_line(&mut split_reader, 5).unwrap(),
            BoundedLine::Line("12345".into())
        );
        assert_eq!(
            read_bounded_line(&mut split_reader, 5).unwrap(),
            BoundedLine::Line("abc".into())
        );
        assert_eq!(read_bounded_line(&mut split_reader, 5).unwrap(), BoundedLine::Eof);
    }
}

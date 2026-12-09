//! Nền LLM cho Group Workspace: gom ngữ cảnh 1 nhóm cho [`crate::llm::UnifiedProvider`].
//!
//! Không gọi mạng ở đây; mọi provider thực tế chỉ cần impl [`LlmProvider`].

use std::collections::HashMap;

use crate::chat::{ChatMessage, Thread};
use crate::store::{MessageStore, StoredMessage};

const MAX_RECENT_MESSAGES: usize = 30;
const MAX_HITS_PER_KEYWORD: usize = 10;
const MAX_TOTAL_TRACKED_HITS: usize = 30;

type MsgEntry = (i64, String, String, String, String);

fn sender_or_anon(sender: &str) -> String {
    if sender.is_empty() {
        "Ẩn danh".to_string()
    } else {
        sender.to_string()
    }
}

fn format_ram_message_text(m: &ChatMessage, privacy_on: bool) -> String {
    let mut txt = m.text.clone();
    if privacy_on {
        if let Some(u) = m.link_url.as_deref().filter(|u| !u.is_empty()) {
            let title = m.link_title.as_deref().unwrap_or("tệp");
            let kind = match m.kind {
                crate::message_model::MessageKind::Photo => "ảnh",
                crate::message_model::MessageKind::Video => "video",
                crate::message_model::MessageKind::File => "file",
                crate::message_model::MessageKind::Link => "link",
                _ => "đính kèm",
            };
            txt.push_str(&format!("\n[{kind}: {title} {u}]"));
        }
    }
    txt
}

fn insert_stored_row(
    pool: &mut Vec<MsgEntry>,
    by_id: &mut HashMap<String, usize>,
    r: StoredMessage,
) {
    let ts = crate::clock::normalize_ts_ms(r.ts);
    let time = crate::clock::message_time(ts);
    if !r.msg_id.is_empty() {
        if let Some(&idx) = by_id.get(&r.msg_id) {
            pool[idx] = (ts, r.msg_id, r.sender_name, r.text, time);
            return;
        }
        by_id.insert(r.msg_id.clone(), pool.len());
    }
    pool.push((ts, r.msg_id, r.sender_name, r.text, time));
}

/// 1 tin nhắn gọn trong ngữ cảnh LLM.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GroupRecentMessage {
    pub sender: String,
    pub text: String,
    pub time: String,
}

/// 1 tin khớp từ khóa theo dõi.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrackedHit {
    pub keyword: String,
    pub sender: String,
    pub text: String,
    pub time: String,
}

/// Ngữ cảnh đầy đủ của 1 nhóm cho LLM.
#[derive(Debug, Clone, Default)]
pub struct GroupContext {
    pub thread_id: String,
    pub thread_name: String,
    pub note: String,
    pub stats_summary: String,
    pub recent_messages: Vec<GroupRecentMessage>,
    pub tracked_hits: Vec<TrackedHit>,
}

/// Provider LLM trừu tượng. Sau này gắn API thật chỉ cần impl trait này.
pub trait LlmProvider {
    fn summarize(&self, ctx: &GroupContext) -> anyhow::Result<String>;
    fn ask(&self, ctx: &GroupContext, question: &str) -> anyhow::Result<String>;
}

/// Dựng `GroupContext` từ DB mẫu + RAM: tên nhóm, ghi chú, tóm tắt thống kê,
/// 30 tin mới nhất, và tin khớp từ khóa (tối đa 10 tin/keyword, gộp lại ≤ 30).
pub fn build_group_context(
    store: &MessageStore,
    threads: &[Thread],
    thread_id: &str,
) -> GroupContext {
    if thread_id.is_empty() {
        return GroupContext::default();
    }
    let thread = threads.iter().find(|t| t.id == thread_id);
    let thread_name = thread.map(|t| t.name.clone()).unwrap_or_default();
    let note = store.get_group_note(thread_id);
    let keywords = store.list_group_watch(thread_id);

    // M1 gate: attachment descriptors enter context only with per-thread consent.
    // Audit happens at decision points (agent run_cycle, TUI /sum) where the
    // store handle is &mut — this builder stays read-only by design.
    let privacy_on = crate::thread_script::privacy_allowed(store, thread_id);

    let mut recent_pool: Vec<MsgEntry> = Vec::new();
    let mut recent_by_id: HashMap<String, usize> = HashMap::new();
    if let Ok(rows) = store.recent_messages_for(thread_id, MAX_RECENT_MESSAGES) {
        for r in rows {
            insert_stored_row(&mut recent_pool, &mut recent_by_id, r);
        }
    }
    if let Some(t) = thread {
        for m in &t.messages {
            let ts = crate::clock::normalize_ts_ms(m.ts);
            let txt = format_ram_message_text(m, privacy_on);
            if !m.id.is_empty() {
                if let Some(&idx) = recent_by_id.get(&m.id) {
                    recent_pool[idx].0 = ts;
                    recent_pool[idx].2 = m.sender.clone();
                    recent_pool[idx].3 = txt;
                    recent_pool[idx].4 = m.time.clone();
                    continue;
                }
                recent_by_id.insert(m.id.clone(), recent_pool.len());
            }
            recent_pool.push((ts, m.id.clone(), m.sender.clone(), txt, m.time.clone()));
        }
    }
    recent_pool.sort_by_key(|(ts, _, _, _, _)| *ts);
    let start = recent_pool.len().saturating_sub(MAX_RECENT_MESSAGES);
    let recent: Vec<GroupRecentMessage> = recent_pool[start..]
        .iter()
        .map(|(_, _, sender, text, time)| GroupRecentMessage {
            sender: sender_or_anon(sender),
            text: text.clone(),
            time: time.clone(),
        })
        .collect();

    let mut tracked: Vec<TrackedHit> = Vec::new();
    let needles: Vec<(&String, String)> = keywords
        .iter()
        .map(|kw| (kw, kw.trim().to_lowercase()))
        .filter(|(_, low)| !low.is_empty())
        .collect();
    if !needles.is_empty() {
        let mut kw_pool: Vec<MsgEntry> = Vec::new();
        let mut kw_by_id: HashMap<String, usize> = HashMap::new();
        for (kw, _) in &needles {
            if let Ok(rows) =
                store.search_messages_in_thread(thread_id, kw, MAX_HITS_PER_KEYWORD)
            {
                for r in rows {
                    insert_stored_row(&mut kw_pool, &mut kw_by_id, r);
                }
            }
        }
        if let Some(t) = thread {
            for m in &t.messages {
                let ts = crate::clock::normalize_ts_ms(m.ts);
                let txt = format_ram_message_text(m, privacy_on);
                if !m.id.is_empty() {
                    if let Some(&idx) = kw_by_id.get(&m.id) {
                        kw_pool[idx].0 = ts;
                        kw_pool[idx].2 = m.sender.clone();
                        kw_pool[idx].3 = txt;
                        kw_pool[idx].4 = m.time.clone();
                        continue;
                    }
                }
                let hay = txt.to_lowercase();
                if needles.iter().any(|(_, low)| hay.contains(low.as_str())) {
                    if !m.id.is_empty() {
                        kw_by_id.insert(m.id.clone(), kw_pool.len());
                    }
                    kw_pool.push((ts, m.id.clone(), m.sender.clone(), txt, m.time.clone()));
                }
            }
        }
        kw_pool.sort_by_key(|(ts, _, _, _, _)| *ts);

        let mut per_kw: HashMap<&str, usize> = HashMap::new();
        for (_, _, sender, text, time) in kw_pool.iter().rev() {
            if tracked.len() >= MAX_TOTAL_TRACKED_HITS {
                break;
            }
            let hay = text.to_lowercase();
            for (kw, low) in &needles {
                if tracked.len() >= MAX_TOTAL_TRACKED_HITS {
                    break;
                }
                if !hay.contains(low.as_str()) {
                    continue;
                }
                let used = per_kw.get(kw.as_str()).copied().unwrap_or(0);
                if used >= MAX_HITS_PER_KEYWORD {
                    continue;
                }
                per_kw.insert(kw.as_str(), used + 1);
                tracked.push(TrackedHit {
                    keyword: (*kw).clone(),
                    sender: sender_or_anon(sender),
                    text: text.clone(),
                    time: time.clone(),
                });
            }
        }
        tracked.reverse();
    }

    let stats_summary = crate::group_stats::summarize_thread(thread, store);
    GroupContext {
        thread_id: thread_id.to_string(),
        thread_name,
        note,
        stats_summary,
        recent_messages: recent,
        tracked_hits: tracked,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored_msg(thread_id: &str, id: &str, sender: &str, text: &str, ts: i64) -> StoredMessage {
        StoredMessage {
            msg_id: id.into(),
            thread_id: thread_id.into(),
            sender_id: "u1".into(),
            sender_name: sender.into(),
            text: text.into(),
            msg_type: "webchat".into(),
            ts,
            is_outgoing: false,
            raw_json: String::new(),
        }
    }

    #[test]
    fn build_group_context_bounds_recent_and_queries_older_keyword_hits() {
        let mut store = MessageStore::open(":memory:").unwrap();
        store.add_group_watch("g1", "deadline").unwrap();
        store.add_group_watch("g1", "báo giá").unwrap();

        for i in 1..=50i64 {
            let text = if i <= 12 {
                format!("old deadline item {i}")
            } else if i == 15 {
                "Gửi Báo Giá quý 4".to_string()
            } else {
                format!("regular msg {i}")
            };
            store
                .upsert_message(&stored_msg("g1", &format!("m{i}"), "Alice", &text, i * 1_000))
                .unwrap();
        }
        store
            .upsert_message(&stored_msg("other", "mo1", "Eve", "deadline leak", 999_000))
            .unwrap();

        let threads = vec![Thread {
            id: "g1".into(),
            name: "Nhóm dự án".into(),
            is_group: true,
            messages: vec![
                ChatMessage {
                    id: "m50".into(),
                    sender: "Alice".into(),
                    text: "regular msg 50 updated".into(),
                    time: "10:00".into(),
                    ts: 50_000,
                    ..Default::default()
                },
                ChatMessage {
                    id: "m51".into(),
                    sender: String::new(),
                    text: "ram message 51".into(),
                    time: "10:01".into(),
                    ts: 51_000,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }];

        let ctx = build_group_context(&store, &threads, "g1");
        assert_eq!(ctx.recent_messages.len(), 30);
        assert_eq!(ctx.recent_messages.first().unwrap().text, "regular msg 22");
        assert_eq!(ctx.recent_messages[28].text, "regular msg 50 updated");
        assert_eq!(ctx.recent_messages[29].sender, "Ẩn danh");
        assert_eq!(ctx.recent_messages[29].text, "ram message 51");

        let deadline_hits: Vec<&TrackedHit> = ctx
            .tracked_hits
            .iter()
            .filter(|h| h.keyword == "deadline")
            .collect();
        assert_eq!(deadline_hits.len(), 10);
        assert_eq!(deadline_hits.first().unwrap().text, "old deadline item 3");
        assert_eq!(deadline_hits.last().unwrap().text, "old deadline item 12");
        assert!(ctx.tracked_hits.iter().any(|h| h.text.contains("Báo Giá")));
        assert!(ctx.tracked_hits.iter().all(|h| !h.text.contains("leak")));

        assert!(build_group_context(&store, &threads, "").thread_id.is_empty());
    }
}

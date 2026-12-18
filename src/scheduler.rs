//! Scheduled message delivery (`Hẹn giờ gửi tin nhắn` & `Nhắc hẹn`, #38, #24).
//!
//! Persists scheduled messages in SQLite (`zalo_history.db`, table `scheduled_messages`)
//! so pending deliveries survive application restarts. The background worker polls
//! [`claim_due_scheduled_messages`] and dispatches due items through `chat::send_message`.

use anyhow::Result;
use chrono::{Datelike, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Timelike};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

pub const MAX_SCHEDULE_HORIZON_SECS: i64 = 366 * 86_400;

pub fn validate_deliver_at(deliver_at: i64, now_ts: i64) -> Result<()> {
    if deliver_at <= now_ts {
        anyhow::bail!("Thời điểm phát tin phải lớn hơn thời gian hiện tại");
    }
    if deliver_at > now_ts.saturating_add(MAX_SCHEDULE_HORIZON_SECS) {
        anyhow::bail!("Thời gian hẹn giờ không được vượt quá 366 ngày");
    }
    Ok(())
}

/// Compute `now_ts + amount * unit_secs` with overflow checks and a 366-day ceiling.
fn checked_future_offset(
    now_ts: i64,
    amount: i64,
    unit_secs: i64,
) -> std::result::Result<i64, String> {
    if amount <= 0 {
        return Err("Thời gian hẹn giờ phải lớn hơn thời điểm hiện tại".into());
    }
    let delta = amount
        .checked_mul(unit_secs)
        .ok_or_else(|| "Thời gian hẹn giờ không được vượt quá 366 ngày".to_string())?;
    if delta > MAX_SCHEDULE_HORIZON_SECS {
        return Err("Thời gian hẹn giờ không được vượt quá 366 ngày".into());
    }
    now_ts
        .checked_add(delta)
        .ok_or_else(|| "Thời gian hẹn giờ không được vượt quá 366 ngày".to_string())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSchedulePreset {
    pub preset: SchedulePreset,
    pub deliver_at: i64,
    pub label_vi: &'static str,
    pub label_en: &'static str,
}

impl ResolvedSchedulePreset {
    pub fn label(&self, en: bool) -> &'static str {
        if en {
            self.label_en
        } else {
            self.label_vi
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchedulePreset {
    In15Minutes,
    In1Hour,
    Today18h,
    Tomorrow08h,
}

impl SchedulePreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::In15Minutes => "Sau 15 phút",
            Self::In1Hour => "Sau 1 giờ",
            Self::Today18h => "Chiều tối nay (18:00)",
            Self::Tomorrow08h => "Sáng mai (08:00)",
        }
    }

    pub fn resolve_unix_ts(self, now_ts: i64) -> i64 {
        resolve_schedule_preset(now_ts, self).deliver_at
    }
}

/// Resolve a quick preset into both its exact target unix timestamp and honest localized labels.
pub fn resolve_schedule_preset_in_tz<Tz: TimeZone>(
    now_ts: i64,
    preset: SchedulePreset,
    tz: &Tz,
) -> ResolvedSchedulePreset {
    match preset {
        SchedulePreset::In15Minutes => ResolvedSchedulePreset {
            preset,
            deliver_at: now_ts + 15 * 60,
            label_vi: "Sau 15 phút",
            label_en: "In 15 min",
        },
        SchedulePreset::In1Hour => ResolvedSchedulePreset {
            preset,
            deliver_at: now_ts + 3600,
            label_vi: "Sau 1 giờ",
            label_en: "In 1 hour",
        },
        SchedulePreset::Today18h => {
            if let Some(dt) = tz.timestamp_opt(now_ts, 0).single() {
                let date = dt.date_naive();
                if let Some(t18) = date.and_hms_opt(18, 0, 0) {
                    if let Some(dt18) = tz.from_local_datetime(&t18).single() {
                        if dt18.timestamp() > now_ts + 60 {
                            return ResolvedSchedulePreset {
                                preset,
                                deliver_at: dt18.timestamp(),
                                label_vi: "Chiều tối nay (18:00)",
                                label_en: "Today (18:00)",
                            };
                        }
                    }
                }
                if dt.hour() < 21 {
                    if let Some(t21) = date.and_hms_opt(21, 0, 0) {
                        if let Some(dt21) = tz.from_local_datetime(&t21).single() {
                            if dt21.timestamp() > now_ts + 60 {
                                return ResolvedSchedulePreset {
                                    preset,
                                    deliver_at: dt21.timestamp(),
                                    label_vi: "Tối nay (21:00)",
                                    label_en: "Tonight (21:00)",
                                };
                            }
                        }
                    }
                }
                if let Some(next_day) = date.succ_opt() {
                    if let Some(t18) = next_day.and_hms_opt(18, 0, 0) {
                        if let Some(dt18) = tz.from_local_datetime(&t18).single() {
                            return ResolvedSchedulePreset {
                                preset,
                                deliver_at: dt18.timestamp(),
                                label_vi: "Ngày mai (18:00)",
                                label_en: "Tomorrow (18:00)",
                            };
                        }
                    }
                }
            }
            ResolvedSchedulePreset {
                preset,
                deliver_at: now_ts + 3 * 3600,
                label_vi: "Sau 3 giờ",
                label_en: "In 3 hours",
            }
        }
        SchedulePreset::Tomorrow08h => {
            if let Some(dt) = tz.timestamp_opt(now_ts, 0).single() {
                let date = dt.date_naive();
                if let Some(next_day) = date.succ_opt() {
                    if let Some(t08) = next_day.and_hms_opt(8, 0, 0) {
                        if let Some(dt08) = tz.from_local_datetime(&t08).single() {
                            return ResolvedSchedulePreset {
                                preset,
                                deliver_at: dt08.timestamp(),
                                label_vi: "Sáng mai (08:00)",
                                label_en: "Tomorrow (08:00)",
                            };
                        }
                    }
                }
            }
            ResolvedSchedulePreset {
                preset,
                deliver_at: now_ts + 12 * 3600,
                label_vi: "Sau 12 giờ",
                label_en: "In 12 hours",
            }
        }
    }
}

/// Resolve a quick preset in the local timezone.
pub fn resolve_schedule_preset(now_ts: i64, preset: SchedulePreset) -> ResolvedSchedulePreset {
    resolve_schedule_preset_in_tz(now_ts, preset, &Local)
}

/// Localized label for a persisted scheduled message status.
pub fn schedule_status_label(status: &str, en: bool) -> &'static str {
    match status {
        "pending" => {
            if en {
                "Pending"
            } else {
                "Chờ gửi"
            }
        }
        "sending" => {
            if en {
                "Sending"
            } else {
                "Đang gửi"
            }
        }
        "failed" => {
            if en {
                "Failed"
            } else {
                "Lỗi"
            }
        }
        "sent" => {
            if en {
                "Sent"
            } else {
                "Đã gửi"
            }
        }
        _ => {
            if en {
                "Pending"
            } else {
                "Chờ gửi"
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScheduledMessage {
    pub id: i64,
    pub thread_id: String,
    pub thread_name: String,
    pub is_group: bool,
    pub text: String,
    /// Target delivery time in Unix epoch seconds.
    pub deliver_at: i64,
    /// Creation time in Unix epoch seconds.
    pub created_at: i64,
    /// `'pending'`, `'sending'`, `'sent'`, `'cancelled'`, `'failed'`.
    pub status: String,
    pub error_msg: String,
}

fn open_scheduler_db(db_path: &str) -> Result<Connection> {
    let conn = if db_path == ":memory:" {
        Connection::open_in_memory()?
    } else {
        let c = Connection::open(db_path)?;
        c.busy_timeout(std::time::Duration::from_millis(5000))?;
        c.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;
        c
    };
    init_scheduler_schema(&conn)?;
    Ok(conn)
}

pub fn init_scheduler_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS scheduled_messages (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            thread_id TEXT NOT NULL,
            thread_name TEXT NOT NULL DEFAULT '',
            is_group INTEGER NOT NULL DEFAULT 0,
            text TEXT NOT NULL,
            deliver_at INTEGER NOT NULL,
            created_at INTEGER NOT NULL,
            status TEXT NOT NULL DEFAULT 'pending',
            error_msg TEXT NOT NULL DEFAULT ''
        );
        CREATE INDEX IF NOT EXISTS idx_sched_status_deliver
            ON scheduled_messages(status, deliver_at);",
    )?;
    Ok(())
}

/// Compute a target Unix timestamp (seconds) from a quick preset relative to `now_ts`.
pub fn compute_preset_timestamp(now_ts: i64, preset: SchedulePreset) -> i64 {
    match preset {
        SchedulePreset::In15Minutes => now_ts + 15 * 60,
        SchedulePreset::In1Hour => now_ts + 60 * 60,
        SchedulePreset::Today18h => {
            if let Some(dt) = Local.timestamp_opt(now_ts, 0).single() {
                let date = dt.date_naive();
                if let Some(target_naive) = date.and_hms_opt(18, 0, 0) {
                    if let Some(target_dt) = Local.from_local_datetime(&target_naive).single() {
                        let ts = target_dt.timestamp();
                        if ts > now_ts + 60 {
                            return ts;
                        }
                    }
                }
                // If past 18:00 today, schedule for 21:00 today or 18:00 tomorrow
                if dt.hour() < 21 {
                    if let Some(t21) = date.and_hms_opt(21, 0, 0) {
                        if let Some(dt21) = Local.from_local_datetime(&t21).single() {
                            if dt21.timestamp() > now_ts + 60 {
                                return dt21.timestamp();
                            }
                        }
                    }
                }
                if let Some(next_day) = date.succ_opt() {
                    if let Some(t18) = next_day.and_hms_opt(18, 0, 0) {
                        if let Some(dt18) = Local.from_local_datetime(&t18).single() {
                            return dt18.timestamp();
                        }
                    }
                }
            }
            now_ts + 3 * 3600
        }
        SchedulePreset::Tomorrow08h => {
            if let Some(dt) = Local.timestamp_opt(now_ts, 0).single() {
                let date = dt.date_naive();
                if let Some(next_day) = date.succ_opt() {
                    if let Some(t08) = next_day.and_hms_opt(8, 0, 0) {
                        if let Some(dt08) = Local.from_local_datetime(&t08).single() {
                            return dt08.timestamp();
                        }
                    }
                }
            }
            now_ts + 12 * 3600
        }
    }
}

/// Parse user-entered schedule time (`+15m`, `+2h`, `HH:MM`, `DD/MM/YYYY HH:MM`, `YYYY-MM-DD HH:MM`).
pub fn parse_custom_schedule_input(input: &str, now_ts: i64) -> Result<i64, String> {
    let s = input.trim();
    if s.is_empty() {
        return Err(
            "Vui lòng nhập thời gian hẹn giờ (ví dụ: 08:00, +30m, 2026-12-31 09:30)".into(),
        );
    }
    let has_plus = s.starts_with('+');
    let rel_cand = s.strip_prefix('+').unwrap_or(s).trim();
    if let Some(secs) = rel_cand.strip_suffix('s') {
        if let Ok(n) = secs.trim().parse::<i64>() {
            return checked_future_offset(now_ts, n, 1);
        } else if has_plus {
            return Err("Số giây không hợp lệ (ví dụ: +30s)".into());
        }
    }
    if let Some(mins) = rel_cand
        .strip_suffix("ph")
        .or_else(|| rel_cand.strip_suffix('p'))
        .or_else(|| rel_cand.strip_suffix('m'))
    {
        if let Ok(n) = mins.trim().parse::<i64>() {
            return checked_future_offset(now_ts, n, 60);
        } else if has_plus {
            return Err("Số phút không hợp lệ (ví dụ: +15m)".into());
        }
    }
    if let Some(hours) = rel_cand
        .strip_suffix('h')
        .or_else(|| rel_cand.strip_suffix('g'))
    {
        if let Ok(n) = hours.trim().parse::<i64>() {
            return checked_future_offset(now_ts, n, 3600);
        } else if has_plus {
            return Err("Số giờ không hợp lệ (ví dụ: +2h)".into());
        }
    }

    let now_local = Local
        .timestamp_opt(now_ts, 0)
        .single()
        .ok_or_else(|| "Không xác định được múi giờ hệ thống".to_string())?;
    for fmt in [
        "%Y-%m-%d %H:%M",
        "%Y-%m-%d %H:%M:%S",
        "%d/%m/%Y %H:%M",
        "%d/%m/%Y %H:%M:%S",
        "%d-%m-%Y %H:%M",
        "%H:%M · %d/%m/%Y",
        "%H:%M %d/%m/%Y",
    ] {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(s, fmt) {
            if let Some(ldt) = Local.from_local_datetime(&ndt).single() {
                let ts = ldt.timestamp();
                if ts <= now_ts {
                    return Err("Thời điểm hẹn giờ phải nằm trong tương lai".into());
                }
                if ts - now_ts > MAX_SCHEDULE_HORIZON_SECS {
                    return Err("Thời gian hẹn giờ không được vượt quá 366 ngày".into());
                }
                return Ok(ts);
            }
        }
    }

    // Try `DD/MM HH:MM` (current year)
    if let Some((dpart, tpart)) = s.split_once(' ') {
        if let Some((dd, mm)) = dpart.split_once('/') {
            if dd.split('/').count() == 1 && mm.split('/').count() == 1 {
                if let (Ok(d), Ok(m)) = (dd.trim().parse::<u32>(), mm.trim().parse::<u32>()) {
                    if let Ok(nt) = NaiveTime::parse_from_str(tpart.trim(), "%H:%M") {
                        if let Some(nd) = NaiveDate::from_ymd_opt(now_local.year(), m, d) {
                            let ndt = nd.and_time(nt);
                            if let Some(ldt) = Local.from_local_datetime(&ndt).single() {
                                let ts = ldt.timestamp();
                                if ts > now_ts {
                                    if ts - now_ts > MAX_SCHEDULE_HORIZON_SECS {
                                        return Err("Thời gian hẹn giờ không được vượt quá 366 ngày".into());
                                    }
                                    return Ok(ts);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // Try `HH:MM` (today if in future, else tomorrow)
    for tfmt in ["%H:%M", "%H:%M:%S"] {
        if let Ok(nt) = NaiveTime::parse_from_str(s, tfmt) {
            let today = now_local.date_naive();
            let ndt = today.and_time(nt);
            if let Some(ldt) = Local.from_local_datetime(&ndt).single() {
                if ldt.timestamp() > now_ts {
                    return Ok(ldt.timestamp());
                }
            }
            if let Some(tomorrow) = today.succ_opt() {
                let ndt_tom = tomorrow.and_time(nt);
                if let Some(ldt_tom) = Local.from_local_datetime(&ndt_tom).single() {
                    return Ok(ldt_tom.timestamp());
                }
            }
        }
    }

    Err("Định dạng thời gian không hợp lệ. Hỗ trợ: HH:MM (vd 08:00), DD/MM/YYYY HH:MM, YYYY-MM-DD HH:MM, hoặc +30m / +2h".into())
}

/// Format a scheduled delivery timestamp in local civil time (`HH:MM · DD/MM/YYYY`).
pub fn format_schedule_time(deliver_at: i64) -> String {
    if let Some(dt) = Local.timestamp_opt(deliver_at, 0).single() {
        dt.format("%H:%M · %d/%m/%Y").to_string()
    } else {
        format!("{deliver_at}")
    }
}
/// Nhãn mốc nhắc tương đối ("15 phút nữa · HH:MM · DD/MM/YYYY") cho modal nhắc tin (WaveA1).
/// Quá khứ → "tới hạn". Không dep mới, chỉ dùng `chrono::Local`.
pub fn format_reminder_time(due_at: i64, now_ts: i64) -> String {
    let when = format_schedule_time(due_at);
    let delta = due_at.saturating_sub(now_ts);
    if delta <= 0 {
        return format!("tới hạn · {when}");
    }
    let rel = if delta < 3600 {
        format!("{} phút nữa", (delta + 59) / 60)
    } else if delta < 86_400 {
        let h = delta / 3600;
        let m = (delta % 3600) / 60;
        if m == 0 {
            format!("{h} giờ nữa")
        } else {
            format!("{h} giờ {m} phút nữa")
        }
    } else {
        format!("{} ngày nữa", delta / 86_400)
    };
    format!("{rel} · {when}")
}

/// Insert a new scheduled message into SQLite.
pub fn schedule_message(
    db_path: &str,
    thread_id: &str,
    thread_name: &str,
    is_group: bool,
    text: &str,
    deliver_at: i64,
    now_ts: i64,
) -> Result<ScheduledMessage> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        anyhow::bail!("Nội dung tin nhắn hẹn giờ không được để trống");
    }
    if thread_id.trim().is_empty() {
        anyhow::bail!("Thiếu định danh hội thoại (thread_id)");
    }
    validate_deliver_at(deliver_at, now_ts)?;
    let conn = open_scheduler_db(db_path)?;
    conn.execute(
        "INSERT INTO scheduled_messages (thread_id, thread_name, is_group, text, deliver_at, created_at, status, error_msg)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending', '')",
        params![
            thread_id,
            thread_name,
            if is_group { 1 } else { 0 },
            trimmed,
            deliver_at,
            now_ts,
        ],
    )?;
    let id = conn.last_insert_rowid();
    Ok(ScheduledMessage {
        id,
        thread_id: thread_id.to_string(),
        thread_name: thread_name.to_string(),
        is_group,
        text: trimmed.to_string(),
        deliver_at,
        created_at: now_ts,
        status: "pending".into(),
        error_msg: String::new(),
    })
}

/// List all pending (or failed) scheduled messages, optionally filtered by `thread_id`.
pub fn list_pending_scheduled(
    db_path: &str,
    thread_id: Option<&str>,
) -> Result<Vec<ScheduledMessage>> {
    let conn = open_scheduler_db(db_path)?;
    let mut out = Vec::new();
    if let Some(tid) = thread_id {
        let mut stmt = conn.prepare(
            "SELECT id, thread_id, thread_name, is_group, text, deliver_at, created_at, status, error_msg
             FROM scheduled_messages
             WHERE thread_id = ?1 AND status IN ('pending', 'sending', 'failed')
             ORDER BY deliver_at ASC, id ASC",
        )?;
        let rows = stmt.query_map(params![tid], map_scheduled_row)?;
        for r in rows {
            out.push(r?);
        }
    } else {
        let mut stmt = conn.prepare(
            "SELECT id, thread_id, thread_name, is_group, text, deliver_at, created_at, status, error_msg
             FROM scheduled_messages
             WHERE status IN ('pending', 'sending', 'failed')
             ORDER BY deliver_at ASC, id ASC",
        )?;
        let rows = stmt.query_map([], map_scheduled_row)?;
        for r in rows {
            out.push(r?);
        }
    }
    Ok(out)
}

fn map_scheduled_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ScheduledMessage> {
    let is_group_i: i64 = row.get(3).unwrap_or(0);
    Ok(ScheduledMessage {
        id: row.get(0)?,
        thread_id: row.get(1)?,
        thread_name: row.get(2).unwrap_or_default(),
        is_group: is_group_i != 0,
        text: row.get(4)?,
        deliver_at: row.get(5)?,
        created_at: row.get(6).unwrap_or(0),
        status: row.get(7).unwrap_or_else(|_| "pending".into()),
        error_msg: row.get(8).unwrap_or_default(),
    })
}

/// Update text and/or delivery timestamp of a pending scheduled message with an explicit reference timestamp.
pub fn update_scheduled_message_at(
    db_path: &str,
    id: i64,
    new_text: &str,
    new_deliver_at: i64,
    now_ts: i64,
) -> Result<bool> {
    let trimmed = new_text.trim();
    if trimmed.is_empty() {
        anyhow::bail!("Nội dung tin nhắn hẹn giờ không được để trống");
    }
    validate_deliver_at(new_deliver_at, now_ts)?;
    let conn = open_scheduler_db(db_path)?;
    let updated = conn.execute(
        "UPDATE scheduled_messages
         SET text = ?1, deliver_at = ?2, status = 'pending', error_msg = ''
         WHERE id = ?3 AND status IN ('pending', 'failed')",
        params![trimmed, new_deliver_at, id],
    )?;
    Ok(updated > 0)
}

/// Update text and/or delivery timestamp of a pending scheduled message (#38).
pub fn update_scheduled_message(
    db_path: &str,
    id: i64,
    new_text: &str,
    new_deliver_at: i64,
) -> Result<bool> {
    update_scheduled_message_at(
        db_path,
        id,
        new_text,
        new_deliver_at,
        Local::now().timestamp(),
    )
}

/// Cancel and remove a scheduled message before it is sent (#38).
pub fn cancel_scheduled_message(db_path: &str, id: i64) -> Result<bool> {
    let conn = open_scheduler_db(db_path)?;
    let changed = conn.execute(
        "DELETE FROM scheduled_messages WHERE id = ?1 AND status != 'sent'",
        params![id],
    )?;
    Ok(changed > 0)
}

/// Atomically claim all scheduled messages whose `deliver_at <= now_ts` and `status = 'pending'`.
pub fn claim_due_scheduled_messages(db_path: &str, now_ts: i64) -> Result<Vec<ScheduledMessage>> {
    let conn = open_scheduler_db(db_path)?;
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let res = (|| -> Result<Vec<ScheduledMessage>> {
        let mut stmt = conn.prepare(
            "SELECT id, thread_id, thread_name, is_group, text, deliver_at, created_at, status, error_msg
             FROM scheduled_messages
             WHERE status = 'pending' AND deliver_at <= ?1
             ORDER BY deliver_at ASC, id ASC",
        )?;
        let rows = stmt.query_map(params![now_ts], map_scheduled_row)?;
        let mut due = Vec::new();
        for r in rows {
            due.push(r?);
        }
        for item in &due {
            conn.execute(
                "UPDATE scheduled_messages SET status = 'sending' WHERE id = ?1",
                params![item.id],
            )?;
        }
        Ok(due)
    })();
    match res {
        Ok(due) => {
            conn.execute_batch("COMMIT")?;
            Ok(due)
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

/// Mark a claimed scheduled message as sent (removes it from active queue).
pub fn mark_scheduled_sent(db_path: &str, id: i64) -> Result<()> {
    let conn = open_scheduler_db(db_path)?;
    conn.execute("DELETE FROM scheduled_messages WHERE id = ?1", params![id])?;
    Ok(())
}

/// Record failure on a scheduled message so the user can see the error and retry or edit.
pub fn mark_scheduled_failed(db_path: &str, id: i64, err: &str) -> Result<()> {
    let conn = open_scheduler_db(db_path)?;
    conn.execute(
        "UPDATE scheduled_messages SET status = 'failed', error_msg = ?1 WHERE id = ?2",
        params![err, id],
    )?;
    Ok(())
}

/// Transition any stale `'sending'` rows left behind by an abrupt process exit to `'failed'`
/// so they become visible and editable/retryable instead of being silently re-sent.
pub fn recover_stale_sending_messages(db_path: &str) -> Result<usize> {
    let conn = open_scheduler_db(db_path)?;
    let updated = conn.execute(
        "UPDATE scheduled_messages SET status = 'failed', error_msg = ?1 WHERE status = 'sending'",
        params!["Ứng dụng đã đóng đột ngột khi đang gửi — vui lòng kiểm tra và thử lại"],
    )?;
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_custom_schedule_input_checks_overflow_and_max_horizon() {
        let now = 1_750_000_000;
        assert_eq!(parse_custom_schedule_input("+15m", now), Ok(now + 15 * 60));
        assert_eq!(parse_custom_schedule_input("+2h", now), Ok(now + 2 * 3600));
        assert!(parse_custom_schedule_input("+3000000000000000h", now).is_err());
        assert!(parse_custom_schedule_input("+999999999999999999m", now).is_err());
        assert!(parse_custom_schedule_input("999999999999999999s", now).is_err());
        assert!(parse_custom_schedule_input("+9000h", now).is_err());
        assert!(parse_custom_schedule_input("+abcm", now).is_err());
        assert!(parse_custom_schedule_input("2099-01-01 09:00", now).is_err());
    }

    #[test]
    fn schedule_and_update_reject_past_and_over_horizon_timestamps() {
        let dir = std::env::temp_dir().join(format!(
            "ctdozlite_sched_bounds_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let db_path = dir.join("sched.db");
        let db = db_path.to_str().unwrap();
        let now = 1_750_000_000;

        assert!(schedule_message(db, "t1", "Alice", false, "hi", now, now).is_err());
        assert!(schedule_message(db, "t1", "Alice", false, "hi", now - 60, now).is_err());
        assert!(schedule_message(
            db,
            "t1",
            "Alice",
            false,
            "hi",
            now + MAX_SCHEDULE_HORIZON_SECS + 1,
            now
        )
        .is_err());

        let msg = schedule_message(db, "t1", "Alice", false, "hi", now + 300, now).unwrap();
        assert!(update_scheduled_message_at(db, msg.id, "upd", now, now).is_err());
        assert!(update_scheduled_message_at(db, msg.id, "upd", now - 10, now).is_err());
        assert!(update_scheduled_message_at(
            db,
            msg.id,
            "upd",
            now + MAX_SCHEDULE_HORIZON_SECS + 1,
            now
        )
        .is_err());
        assert_eq!(
            update_scheduled_message_at(
                db,
                msg.id,
                "upd",
                now + MAX_SCHEDULE_HORIZON_SECS,
                now
            )
            .unwrap(),
            true
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}

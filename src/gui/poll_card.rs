//! Group poll card: question, options with counts and voters, and voting.
//!
//! The card is drawn under the newest message of a poll in the conversation, as Zalo Web
//! does (`re-notes/44_group_poll.md`). Network calls go through `WorkerCmd::FetchPoll` and
//! `WorkerCmd::VotePoll`.

use super::*;
use crate::poll::{PollDetail, VoteBlock};

/// Per-poll UI state, keyed by poll id in `ZaloGuiApp::polls`.
#[derive(Debug, Default)]
pub(crate) struct PollCardState {
    pub(crate) detail: Option<PollDetail>,
    pub(crate) loading: bool,
    pub(crate) error: Option<String>,
    /// Selection being edited; `None` shows the user's current votes.
    pub(crate) draft: Option<Vec<i64>>,
    pub(crate) voting: bool,
    /// Newest poll event timestamp the loaded detail reflects. A newer vote or create event
    /// in the conversation triggers a refetch, which keeps counts live.
    pub(crate) seen_event_ts: i64,
}

impl PollCardState {
    /// The selection the card shows: the draft, else the user's votes.
    pub(crate) fn shown_selection(&self, my_uid: &str) -> Vec<i64> {
        match (&self.draft, &self.detail) {
            (Some(d), _) => d.clone(),
            (None, Some(detail)) => detail.my_choices(my_uid),
            (None, None) => Vec::new(),
        }
    }

    /// Whether the card needs a (re)fetch for a conversation whose newest event of this
    /// poll is at `latest_event_ts`.
    pub(crate) fn needs_fetch(&self, latest_event_ts: i64) -> bool {
        if self.loading || self.voting {
            return false;
        }
        if self.detail.is_none() && self.error.is_none() {
            return true;
        }
        // After an error, only a newer poll event retries on its own; the card offers a
        // manual retry otherwise.
        latest_event_ts > self.seen_event_ts
    }
}

/// What the user did on a card this frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PollCardAction {
    Fetch,
    Toggle(i64),
    Submit(Vec<i64>),
    CancelDraft,
}

impl ZaloGuiApp {
    /// Apply one frame's poll card fetches and clicks: update state, then send the worker
    /// commands. `fetches` carries the newest event timestamp each fetch will reflect.
    pub(super) fn apply_poll_ui(
        &mut self,
        fetches: Vec<(String, i64)>,
        actions: Vec<(String, PollCardAction)>,
    ) {
        let send = |cmd: WorkerCmd| {
            if let Some(tx) = WORKER_TX.get() {
                let _ = tx.send(cmd);
            }
        };
        for (poll_id, ts) in fetches {
            let st = self.polls.entry(poll_id.clone()).or_default();
            st.loading = true;
            st.seen_event_ts = st.seen_event_ts.max(ts);
            send(WorkerCmd::FetchPoll { poll_id });
        }
        for (poll_id, action) in actions {
            let st = self.polls.entry(poll_id.clone()).or_default();
            match action {
                PollCardAction::Fetch => {
                    st.loading = true;
                    st.error = None;
                    send(WorkerCmd::FetchPoll { poll_id });
                }
                PollCardAction::Toggle(id) => {
                    let Some(detail) = st.detail.as_ref() else {
                        continue;
                    };
                    let multi = detail.allow_multi_choices;
                    let current = detail.my_choices(&self.user_uin);
                    let draft = st.draft.get_or_insert(current);
                    crate::poll::toggle_choice(draft, id, multi);
                }
                PollCardAction::Submit(option_ids) => {
                    st.voting = true;
                    send(WorkerCmd::VotePoll {
                        poll_id,
                        option_ids,
                    });
                }
                PollCardAction::CancelDraft => st.draft = None,
            }
        }
    }
}

const CARD_MAX_W: f32 = 400.0;
const ROW_H: f32 = 34.0;
const VOTER_PREVIEW: usize = 3;

fn voter_line(uids: &[String], names: &HashMap<String, String>, my_uid: &str, en: bool) -> String {
    let label = |uid: &String| -> String {
        if !my_uid.is_empty() && uid == my_uid {
            crate::gui::theme::tr(en, "Bạn", "You").to_string()
        } else {
            names
                .get(uid)
                .cloned()
                .unwrap_or_else(|| crate::gui::theme::tr(en, "Thành viên", "Member").into())
        }
    };
    let shown: Vec<String> = uids.iter().take(VOTER_PREVIEW).map(label).collect();
    let rest = uids.len().saturating_sub(VOTER_PREVIEW);
    if rest > 0 {
        if en {
            let noun = if rest == 1 { "other" } else { "others" };
            format!("{} and {rest} {noun}", shown.join(", "))
        } else {
            format!("{} và {rest} người khác", shown.join(", "))
        }
    } else {
        shown.join(", ")
    }
}

fn vote_block_label(block: VoteBlock, en: bool) -> &'static str {
    if !en {
        return block.label();
    }
    match block {
        VoteBlock::Closed => "Poll closed",
        VoteBlock::Expired => "Poll expired",
        VoteBlock::Final => "Vote cannot be changed",
    }
}

fn format_deadline(ms: i64) -> String {
    crate::clock::local_datetime(ms)
        .map(|t| t.format("%H:%M %d/%m/%Y").to_string())
        .unwrap_or_default()
}

/// Draw one poll card. `question_hint` comes from the event and is shown until the detail
/// arrives.
#[allow(clippy::too_many_arguments)]
pub(super) fn render_poll_card(
    ui: &mut egui::Ui,
    question_hint: &str,
    state: Option<&PollCardState>,
    my_uid: &str,
    names: &HashMap<String, String>,
    pal: &ThemePalette,
    now_ms: i64,
    en: bool,
) -> Option<PollCardAction> {
    let mut action = None;
    let avail_w = ui.available_width();
    let card_w = (avail_w - 24.0).clamp(160.0, CARD_MAX_W.max(160.0));
    ui.horizontal(|ui| {
        ui.add_space(((avail_w - card_w) * 0.5).max(0.0));
        egui::Frame::none()
            .fill(pal.bg_elevated)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .rounding(Rounding::same(12.0))
            .inner_margin(Margin::same(12.0))
            .show(ui, |ui| {
                let inner_w = card_w - 24.0;
                ui.set_width(inner_w);
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(crate::gui::theme::tr(en, "BÌNH CHỌN", "POLL"))
                            .size(10.5)
                            .strong()
                            .color(pal.text_muted),
                    );
                    let detail = state.and_then(|s| s.detail.as_ref());
                    let question = detail
                        .map(|d| d.question.as_str())
                        .filter(|q| !q.trim().is_empty())
                        .unwrap_or(question_hint);
                    ui.add(
                        egui::Label::new(
                            RichText::new(question.trim())
                                .size(14.5)
                                .strong()
                                .color(pal.text_primary),
                        )
                        .wrap(),
                    );
                    match (state, detail) {
                        (Some(st), Some(d)) => {
                            if let Some(a) =
                                render_poll_body(ui, d, st, my_uid, names, pal, now_ms, inner_w, en)
                            {
                                action = Some(a);
                            }
                        }
                        (Some(st), None) if st.loading => {
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(
                                    RichText::new(crate::gui::theme::tr(
                                        en,
                                        "Đang tải bình chọn…",
                                        "Loading poll…",
                                    ))
                                        .size(12.5)
                                        .color(pal.text_secondary),
                                );
                            });
                        }
                        (Some(st), None) if st.error.is_some() => {
                            ui.add_space(6.0);
                            let err_text = st.error.as_deref().unwrap_or_default();
                            ui.add(
                                egui::Label::new(
                                    RichText::new(if en {
                                        format!("Failed to load poll details ({err_text})")
                                    } else {
                                        format!("Có lỗi xảy ra khi lấy thông tin bình chọn ({err_text})")
                                    })
                                    .size(12.5)
                                    .color(pal.danger_text),
                                )
                                .wrap(),
                            );
                            if ui
                                .button(crate::gui::theme::tr(en, "Thử lại", "Retry"))
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                action = Some(PollCardAction::Fetch);
                            }
                        }
                        _ => {
                            ui.add_space(6.0);
                            ui.spinner();
                        }
                    }
                });
            });
    });
    action
}

#[allow(clippy::too_many_arguments)]
fn render_poll_body(
    ui: &mut egui::Ui,
    d: &PollDetail,
    st: &PollCardState,
    my_uid: &str,
    names: &HashMap<String, String>,
    pal: &ThemePalette,
    now_ms: i64,
    inner_w: f32,
    en: bool,
) -> Option<PollCardAction> {
    let mut action = None;
    let mut flags: Vec<String> = Vec::new();
    if d.allow_multi_choices {
        flags.push(crate::gui::theme::tr(en, "Chọn nhiều phương án", "Multiple choices").into());
    }
    if d.is_anonymous {
        flags.push(crate::gui::theme::tr(en, "Bình chọn ẩn danh", "Anonymous poll").into());
    }
    if d.expired_time > 0 {
        let dl = format_deadline(d.expired_time);
        flags.push(if en {
            format!("Ends at {dl}")
        } else {
            format!("Kết thúc lúc {dl}")
        });
    }
    if !flags.is_empty() {
        ui.label(
            RichText::new(flags.join(" · "))
                .size(11.5)
                .color(pal.text_muted),
        );
    }
    ui.add_space(8.0);

    let block = d.vote_block(my_uid, now_ms);
    let hidden = d.results_hidden(my_uid);
    let selection = st.shown_selection(my_uid);
    let max_votes = d.options.iter().map(|o| o.votes).max().unwrap_or(0).max(1);
    let can_click = block.is_none() && !st.voting;

    for opt in &d.options {
        let selected = selection.contains(&opt.id);
        let (rect, resp) = ui.allocate_exact_size(
            Vec2::new(inner_w, ROW_H),
            if can_click {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        let painter = ui.painter_at(rect);
        let rounding = Rounding::same(8.0);
        painter.rect_filled(rect, rounding, pal.bg_input_track);
        if !hidden && opt.votes > 0 {
            let frac = opt.votes as f32 / max_votes as f32;
            let mut fill = rect;
            fill.set_width((rect.width() * frac).max(8.0));
            painter.rect_filled(fill, rounding, pal.primary.gamma_multiply(0.22));
        }
        if selected || (resp.hovered() && can_click) {
            painter.rect_stroke(rect, rounding, Stroke::new(1.0_f32, pal.primary));
        }
        // Selector: a circle for single choice, a rounded square for multi choice.
        let mark_c = Pos2::new(rect.left() + 16.0, rect.center().y);
        let mark_r = 7.0;
        let mark_rect = Rect::from_center_size(mark_c, Vec2::splat(mark_r * 2.0));
        let mark_round = if d.allow_multi_choices {
            Rounding::same(3.0)
        } else {
            Rounding::same(mark_r)
        };
        if selected {
            painter.rect_filled(mark_rect, mark_round, pal.primary);
            draw_lucide_icon(&painter, mark_c, lucide::CHECK, 10.0, pal.primary_fg);
        } else {
            painter.rect_stroke(mark_rect, mark_round, Stroke::new(1.4_f32, pal.text_muted));
        }
        let count_text = if hidden {
            String::new()
        } else {
            opt.votes.to_string()
        };
        let count_w = if count_text.is_empty() { 0.0 } else { 34.0 };
        let text_left = rect.left() + 32.0;
        let text_w = (rect.right() - 10.0 - count_w - text_left).max(20.0);
        let galley = ui.fonts(|f| {
            f.layout(
                opt.content.clone(),
                FontId::proportional(13.0),
                pal.text_primary,
                text_w,
            )
        });
        let text_pos = Pos2::new(
            text_left,
            rect.center().y - galley.size().y.min(ROW_H) * 0.5,
        );
        painter.galley(text_pos, galley, pal.text_primary);
        if !count_text.is_empty() {
            painter.text(
                Pos2::new(rect.right() - 10.0, rect.center().y),
                egui::Align2::RIGHT_CENTER,
                count_text,
                FontId::proportional(12.5),
                pal.text_secondary,
            );
        }
        let resp = if can_click {
            let lbl = if hidden {
                opt.content.clone()
            } else {
                format!("{} ({})", opt.content, opt.votes)
            };
            let (r, act) = crate::gui::theme::a11y_toggle(
                ui,
                resp.on_hover_cursor(CursorIcon::PointingHand),
                &lbl,
                selected,
                true,
                pal,
                rounding,
                false,
            );
            if act {
                action = Some(PollCardAction::Toggle(opt.id));
            }
            r
        } else {
            let lbl = if hidden {
                opt.content.clone()
            } else {
                format!("{} ({})", opt.content, opt.votes)
            };
            crate::gui::theme::a11y_toggle(ui, resp, &lbl, selected, false, pal, rounding, false).0
        };
        let _ = resp;
        if !hidden && !d.is_anonymous && !opt.voters.is_empty() {
            ui.add(
                egui::Label::new(
                    RichText::new(voter_line(&opt.voters, names, my_uid, en))
                        .size(11.0)
                        .color(pal.text_muted),
                )
                .wrap(),
            );
        }
        ui.add_space(5.0);
    }

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let voters = d.voter_count();
        let summary = if hidden {
            crate::gui::theme::tr(en, "Bình chọn để xem kết quả", "Vote to view results")
                .to_string()
        } else if voters == 0 {
            crate::gui::theme::tr(en, "Chưa có ai bình chọn", "No votes yet").to_string()
        } else {
            let total = d.vote_total();
            if d.allow_multi_choices && total != voters {
                if en {
                    let vn = if voters == 1 { "voter" } else { "voters" };
                    let tn = if total == 1 { "vote" } else { "votes" };
                    format!("{voters} {vn}, {total} {tn}")
                } else {
                    format!("{voters} người bình chọn, {total} lượt bình chọn")
                }
            } else if en {
                let vn = if voters == 1 { "voter" } else { "voters" };
                format!("{voters} {vn}")
            } else {
                format!("{voters} người bình chọn")
            }
        };
        ui.label(RichText::new(summary).size(11.5).color(pal.text_secondary));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if st.voting {
                ui.spinner();
                return;
            }
            if let Some(b) = block {
                let icon = if b == VoteBlock::Closed {
                    lucide::LOCK
                } else {
                    lucide::CLOCK
                };
                ui.label(
                    RichText::new(format!("{icon} {}", vote_block_label(b, en)))
                        .size(11.5)
                        .color(pal.text_muted),
                );
                return;
            }
            let current = d.my_choices(my_uid);
            let changed = crate::poll::selection_changed(&selection, &current);
            let label = if current.is_empty() {
                crate::gui::theme::tr(en, "Bình chọn", "Vote")
            } else {
                crate::gui::theme::tr(en, "Đổi lựa chọn", "Change vote")
            };
            let btn =
                egui::Button::new(RichText::new(label).size(12.5).strong().color(if changed {
                    pal.primary_fg
                } else {
                    pal.text_muted
                }))
                .fill(if changed {
                    pal.primary
                } else {
                    pal.bg_input_track
                })
                .rounding(Rounding::same(8.0));
            if ui
                .add_enabled(changed, btn)
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                action = Some(PollCardAction::Submit(selection.clone()));
            }
            if st.draft.is_some() && changed {
                let c_lbl = crate::gui::theme::tr(en, "Hủy", "Cancel");
                if crate::gui::theme::a11y_compact_button(
                    ui,
                    c_lbl,
                    c_lbl,
                    crate::gui::theme::MIN_ACTION_HIT_WIDTH,
                )
                .clicked()
                {
                    action = Some(PollCardAction::CancelDraft);
                }
            }
        });
    });
    if d.is_hide_vote_preview && block.is_none() {
        ui.label(
            RichText::new(crate::gui::theme::tr(
                en,
                "Bạn không thể thay đổi lựa chọn sau khi bình chọn",
                "You cannot change your choice after voting",
            ))
                .size(11.0)
                .color(pal.text_muted),
        );
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voter_line_translates_self_member_and_remainder() {
        let mut names = HashMap::new();
        names.insert("u2".to_string(), "An".to_string());
        let uids: Vec<String> = vec!["me", "u2", "u3", "u4"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(voter_line(&uids, &names, "me", false), "Bạn, An, Thành viên và 1 người khác");
        assert_eq!(voter_line(&uids, &names, "me", true), "You, An, Member and 1 other");
        assert_eq!(vote_block_label(VoteBlock::Expired, true), "Poll expired");
        assert_eq!(vote_block_label(VoteBlock::Closed, false), "Bình chọn đã đóng");
    }
}

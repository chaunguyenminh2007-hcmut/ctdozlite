//! Recipient-bound composer, attachment preparation, voice ownership, and failed-send recovery.
//!
//! Every draft, reply target, edit session, pending attachment queue, voice recording, and
//! failed-send retry payload is keyed by `(account_uin, thread_id)` so asynchronous completions
//! or switching conversations/accounts can never retarget the wrong recipient or clobber a
//! newer draft.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use eframe::egui;

pub use super::attachments::{PendingAttachment, PreparedAttachment};
pub use super::EditingMessage;
use super::attachments;
use crate::chat::{ChatMessage, MediaGroupLayout};
use crate::store::DraftEntry;

/// Stable key isolating composer and retry state to one account and conversation.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ComposeKey {
    pub account_uin: String,
    pub thread_id: String,
}

impl ComposeKey {
    /// Construct a recipient key from account UIN and conversation thread ID.
    pub fn new(account_uin: impl Into<String>, thread_id: impl Into<String>) -> Self {
        Self {
            account_uin: account_uin.into(),
            thread_id: thread_id.into(),
        }
    }
}

/// Decision produced when submitting an active inline message edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditSubmitDecision {
    /// Text changed meaningfully and should recall+resend `new_text`.
    Commit { new_text: String },
    /// Text matches the original message; cancel edit mode cleanly without sending or recalling.
    NoopIdentical,
    /// Composer text is blank; do not send or recall.
    Empty,
}

/// Evaluate whether an inline message edit should commit, no-op cancel, or treat as empty.
pub fn evaluate_edit_submit(old_text: &str, draft_text: &str) -> EditSubmitDecision {
    let trimmed = draft_text.trim();
    if trimmed.is_empty() {
        return EditSubmitDecision::Empty;
    }
    if trimmed == old_text.trim() {
        return EditSubmitDecision::NoopIdentical;
    }
    EditSubmitDecision::Commit {
        new_text: trimmed.to_string(),
    }
}

/// Decision for clearing persisted/in-memory draft when an outbound send acknowledgment arrives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftAckOutcome {
    /// Acknowledgment matches the exact submitted draft revision -> safe to clear.
    ClearDraft,
    /// A newer draft or non-composer send is present -> preserve current draft and quote target.
    PreserveDraft,
}

/// Payload retained with a failed outbound item so **Retry** or **Edit** operates strictly on
/// its originating conversation without reusing another thread's composer or duplicating siblings.
#[derive(Debug, Clone)]
pub enum FailedRetryPayload {
    Text {
        text: String,
        mentions: Vec<crate::chat::MentionTarget>,
    },
    Quote {
        text: String,
        quoted: ChatMessage,
        mentions: Vec<crate::chat::MentionTarget>,
    },
    Attachment {
        path: PathBuf,
        caption: String,
        hd: bool,
        album_layout: Option<MediaGroupLayout>,
        mentions: Vec<crate::chat::MentionTarget>,
    },
    VoiceFile {
        voice_path: PathBuf,
        voice_dir: Option<PathBuf>,
        mime: String,
        duration_secs: u64,
    },
    VoicePcm {
        samples: Vec<f32>,
        duration_secs: u64,
    },
    EditCommit {
        old_msg: ChatMessage,
        new_text: String,
    },
}

impl FailedRetryPayload {
    /// Text that can be loaded back into the originating thread's composer when clicking **Edit**.
    pub fn editable_text(&self) -> Option<String> {
        match self {
            Self::Text { text, .. } | Self::Quote { text, .. } => Some(text.clone()),
            Self::Attachment { caption, .. } => (!caption.is_empty()).then(|| caption.clone()),
            Self::EditCommit { new_text, .. } => Some(new_text.clone()),
            Self::VoiceFile { .. } | Self::VoicePcm { .. } => None,
        }
    }

    /// Clean up any temporary recorded voice files owned by this failed item.
    pub fn cleanup_temp_files(&self) {
        if let Self::VoiceFile {
            voice_path,
            voice_dir,
            ..
        } = self
        {
            let _ = std::fs::remove_file(voice_path);
            if let Some(dir) = voice_dir.as_ref() {
                let _ = std::fs::remove_dir(dir);
            }
        }
    }
}

/// Complete record of a failed send attached to an originating thread's message row.
#[derive(Debug, Clone)]
pub struct FailedComposeItem {
    pub key: ComposeKey,
    pub is_group: bool,
    pub client_message_id: String,
    pub payload: FailedRetryPayload,
    pub error: String,
}

/// Active microphone recording destination captured when recording starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordingDestination {
    pub account_uin: String,
    pub thread_id: String,
    pub thread_name: String,
    pub is_group: bool,
}

/// Options governing unified conversation opening across sidebar, Contacts, lookup, search, and jumps.
#[derive(Debug, Clone, Default)]
pub struct OpenConversationOpts {
    pub dismiss_overlays: bool,
    pub reset_filter_to_all: bool,
    pub open_search_query: Option<String>,
    pub jump_to_msg_id: Option<String>,
    pub open_schedule: bool,
    pub bypass_hidden_pin_if_matched: bool,
    pub clear_pinned_search_filter: bool,
    pub open_single_pane_chat: bool,
}

/// Pure, testable coordinator for recipient-bound drafts, preparation ops, per-thread attachments,
/// per-thread edits, and retryable failures.
#[derive(Default)]
pub struct ComposeCoordinator {
    next_op_id: u64,
    draft_texts: HashMap<ComposeKey, String>,
    draft_mentions: HashMap<ComposeKey, Vec<crate::chat::MentionTarget>>,
    draft_reply_ids: HashMap<ComposeKey, String>,
    draft_replies: HashMap<ComposeKey, ChatMessage>,
    draft_revisions: HashMap<ComposeKey, u64>,
    edits: HashMap<ComposeKey, EditingMessage>,
    edit_inputs: HashMap<ComposeKey, String>,
    pending_attachments: HashMap<ComposeKey, Vec<PendingAttachment>>,
    prep_targets: HashMap<u64, ComposeKey>,
    failed_items: HashMap<String, FailedComposeItem>,
}

impl ComposeCoordinator {
    /// Allocate a monotonically increasing operation identifier.
    pub fn alloc_op_id(&mut self) -> u64 {
        self.next_op_id = self.next_op_id.wrapping_add(1).max(1);
        self.next_op_id
    }

    /// Register an asynchronous attachment/screenshot preparation operation for `(account_uin, thread_id)`.
    pub fn begin_prep_op(&mut self, account_uin: &str, thread_id: &str) -> u64 {
        let op_id = self.alloc_op_id();
        self.prep_targets.insert(
            op_id,
            ComposeKey::new(account_uin.to_string(), thread_id.to_string()),
        );
        op_id
    }

    /// Current revision counter for `key` (`0` if untouched).
    pub fn revision(&self, key: &ComposeKey) -> u64 {
        self.draft_revisions.get(key).copied().unwrap_or(0)
    }

    /// Increment and return the draft revision for `key` whenever text, reply, or draft state changes.
    pub fn bump_revision(&mut self, key: &ComposeKey) -> u64 {
        let next = self.revision(key).wrapping_add(1).max(1);
        self.draft_revisions.insert(key.clone(), next);
        next
    }

    /// Resolve whether an outbound acknowledgment carrying `sent_revision` may clear the draft.
    pub fn evaluate_draft_ack(&self, key: &ComposeKey, sent_revision: Option<u64>) -> DraftAckOutcome {
        let Some(sent_rev) = sent_revision else {
            return DraftAckOutcome::PreserveDraft;
        };
        if self.revision(key) == sent_rev {
            DraftAckOutcome::ClearDraft
        } else {
            DraftAckOutcome::PreserveDraft
        }
    }

    /// Store draft text and optional quoted message/id for `(account_uin, thread_id)`.
    /// Bumps revision only when the persisted draft content actually differs from the cached value.
    pub fn set_draft(
        &mut self,
        key: &ComposeKey,
        text: String,
        reply: Option<ChatMessage>,
        reply_id: String,
    ) -> u64 {
        let trimmed_text_empty = text.trim().is_empty();
        let trimmed_reply_empty = reply.is_none() && reply_id.trim().is_empty();
        let prev_text = self.draft_texts.get(key).map(String::as_str).unwrap_or("");
        let prev_rid = self
            .draft_reply_ids
            .get(key)
            .map(String::as_str)
            .unwrap_or("");
        let changed = prev_text != text || prev_rid != reply_id;

        if trimmed_text_empty && trimmed_reply_empty {
            self.draft_texts.remove(key);
            self.draft_reply_ids.remove(key);
            self.draft_replies.remove(key);
        } else {
            if trimmed_text_empty {
                self.draft_texts.remove(key);
            } else {
                self.draft_texts.insert(key.clone(), text);
            }
            if trimmed_reply_empty {
                self.draft_reply_ids.remove(key);
                self.draft_replies.remove(key);
            } else {
                if !reply_id.is_empty() {
                    self.draft_reply_ids.insert(key.clone(), reply_id);
                } else {
                    self.draft_reply_ids.remove(key);
                }
                if let Some(m) = reply {
                    self.draft_replies.insert(key.clone(), m);
                } else {
                    self.draft_replies.remove(key);
                }
            }
        }
        if changed || self.revision(key) == 0 {
            self.bump_revision(key)
        } else {
            self.revision(key)
        }
    }

    /// Seed persisted SQLite drafts for `account_uin` cleanly without dropping replies whose message
    /// IDs haven't been hydrated yet.
    pub fn hydrate_persisted_drafts(&mut self, account_uin: &str, entries: Vec<DraftEntry>) {
        let mut keys_to_remove: Vec<ComposeKey> = self
            .draft_texts
            .keys()
            .chain(self.draft_reply_ids.keys())
            .filter(|k| k.account_uin == account_uin)
            .cloned()
            .collect();
        keys_to_remove.sort_by(|a, b| a.thread_id.cmp(&b.thread_id));
        keys_to_remove.dedup();
        for entry in entries {
            let key = ComposeKey::new(account_uin.to_string(), entry.thread_id.clone());
            keys_to_remove.retain(|k| k != &key);
            if !entry.text.trim().is_empty() {
                self.draft_texts.insert(key.clone(), entry.text);
            } else {
                self.draft_texts.remove(&key);
            }
            if !entry.reply_ref.trim().is_empty() {
                self.draft_reply_ids.insert(key.clone(), entry.reply_ref);
            } else {
                self.draft_reply_ids.remove(&key);
                self.draft_replies.remove(&key);
            }
            if self.revision(&key) == 0 {
                self.draft_revisions.insert(key, 1);
            }
        }
        for k in keys_to_remove {
            if self.revision(&k) == 0 {
                self.draft_texts.remove(&k);
                self.draft_reply_ids.remove(&k);
                self.draft_replies.remove(&k);
            }
        }
    }

    /// Clear a thread's stored draft only when the ack revision matches the current revision.
    /// Returns `Some(current_revision)` if cleared so the worker can perform matching SQLite cleanup.
    pub fn clear_draft_if_matching(
        &mut self,
        key: &ComposeKey,
        sent_revision: Option<u64>,
    ) -> Option<u64> {
        if self.evaluate_draft_ack(key, sent_revision) != DraftAckOutcome::ClearDraft {
            return None;
        }
        self.draft_texts.remove(key);
        self.draft_mentions.remove(key);
        self.draft_reply_ids.remove(key);
        self.draft_replies.remove(key);
        let new_rev = self.bump_revision(key);
        Some(new_rev)
    }

    /// Persist composer mention targets alongside a thread's draft.
    pub fn set_draft_mentions(
        &mut self,
        key: &ComposeKey,
        mentions: Vec<crate::chat::MentionTarget>,
    ) {
        let cleaned: Vec<_> = mentions
            .into_iter()
            .filter(|t| !t.uid.trim().is_empty() && !t.name.trim().is_empty())
            .collect();
        if cleaned.is_empty() {
            self.draft_mentions.remove(key);
        } else {
            self.draft_mentions.insert(key.clone(), cleaned);
        }
    }

    /// Read stored mention targets for `key`'s draft.
    pub fn draft_mentions(&self, key: &ComposeKey) -> Vec<crate::chat::MentionTarget> {
        self.draft_mentions.get(key).cloned().unwrap_or_default()
    }

    /// Read draft text for `key`.
    pub fn draft_text(&self, key: &ComposeKey) -> Option<&str> {
        self.draft_texts.get(key).map(String::as_str)
    }

    /// Read draft reply target ID for `key`.
    pub fn draft_reply_id(&self, key: &ComposeKey) -> Option<&str> {
        self.draft_reply_ids.get(key).map(String::as_str)
    }

    /// Read resolved draft reply `ChatMessage` for `key`.
    pub fn draft_reply(&self, key: &ComposeKey) -> Option<&ChatMessage> {
        self.draft_replies.get(key)
    }

    /// Set of thread IDs with any draft text or reply under `account_uin`.
    pub fn draft_thread_ids(&self, account_uin: &str) -> HashSet<String> {
        self.draft_texts
            .keys()
            .chain(self.draft_reply_ids.keys())
            .filter(|k| k.account_uin == account_uin)
            .map(|k| k.thread_id.clone())
            .collect()
    }

    /// Per-thread pending attachment slice.
    pub fn attachments_for(&self, key: &ComposeKey) -> &[PendingAttachment] {
        self.pending_attachments
            .get(key)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Mutable per-thread pending attachment vector.
    pub fn attachments_for_mut(&mut self, key: &ComposeKey) -> &mut Vec<PendingAttachment> {
        self.pending_attachments.entry(key.clone()).or_default()
    }

    /// Take all pending attachments for `key` (leaving none queued on that thread).
    pub fn take_attachments_for(&mut self, key: &ComposeKey) -> Vec<PendingAttachment> {
        self.pending_attachments.remove(key).unwrap_or_default()
    }

    /// Store or remove an active edit state bound to `key`.
    pub fn set_edit(&mut self, key: &ComposeKey, edit: Option<EditingMessage>) {
        match edit {
            Some(em) => {
                self.edits.insert(key.clone(), em);
            }
            None => {
                self.edits.remove(key);
            }
        }
    }

    /// Active edit state bound to `key`.
    pub fn edit_for(&self, key: &ComposeKey) -> Option<&EditingMessage> {
        self.edits.get(key)
    }

    /// Take active edit state bound to `key`.
    pub fn take_edit_for(&mut self, key: &ComposeKey) -> Option<EditingMessage> {
        self.edits.remove(key)
    }

    /// Complete an asynchronous preparation operation into its originating `(account_uin, thread_id)`
    /// queue without needing a live `egui::Context` (pure path + optional dims).
    pub fn complete_prep_without_textures(
        &mut self,
        op_id: u64,
        active_account_uin: &str,
        items: Vec<PreparedAttachment>,
        truncated: usize,
    ) -> Option<(ComposeKey, usize, usize)> {
        let target = self.prep_targets.remove(&op_id)?;
        if target.account_uin != active_account_uin {
            return None;
        }
        let queue = self.pending_attachments.entry(target.clone()).or_default();
        let mut queued_paths: Vec<PathBuf> = queue.iter().map(|a| a.path.clone()).collect();
        let mut rejected = truncated;
        let mut added = 0usize;
        for item in items {
            let (n_added, n_rejected) = attachments::merge_into_queue(
                &mut queued_paths,
                vec![item.path.clone()],
                attachments::MAX_PENDING_ATTACHMENTS,
            );
            rejected += n_rejected;
            if n_added == 0 {
                continue;
            }
            added += 1;
            queue.push(PendingAttachment {
                path: item.path,
                dims: item.preview.map(|(w, h, _)| (w, h)),
                thumb: None,
            });
        }
        Some((target, added, rejected))
    }

    /// Complete an asynchronous preparation operation with `egui` thumbnail textures.
    pub fn complete_prep_with_ctx(
        &mut self,
        ctx: &egui::Context,
        op_id: u64,
        active_account_uin: &str,
        items: Vec<PreparedAttachment>,
        truncated: usize,
    ) -> Option<(ComposeKey, usize, usize)> {
        let target = self.prep_targets.remove(&op_id)?;
        if target.account_uin != active_account_uin {
            return None;
        }
        let queue = self.pending_attachments.entry(target.clone()).or_default();
        let mut queued_paths: Vec<PathBuf> = queue.iter().map(|a| a.path.clone()).collect();
        let mut rejected = truncated;
        let mut added = 0usize;
        for item in items {
            let (n_added, n_rejected) = attachments::merge_into_queue(
                &mut queued_paths,
                vec![item.path.clone()],
                attachments::MAX_PENDING_ATTACHMENTS,
            );
            rejected += n_rejected;
            if n_added == 0 {
                continue;
            }
            added += 1;
            let (dims, thumb) = match item.preview {
                Some((w, h, col)) => {
                    let tex = ctx.load_texture(
                        format!(
                            "attach_preview_{}_{}_{}",
                            target.account_uin,
                            target.thread_id,
                            item.path.display()
                        ),
                        col,
                        egui::TextureOptions::LINEAR,
                    );
                    (Some((w, h)), Some(tex))
                }
                None => (None, None),
            };
            queue.push(PendingAttachment {
                path: item.path,
                dims,
                thumb,
            });
        }
        Some((target, added, rejected))
    }

    /// Insert a decoded image (such as a screenshot) strictly into `(op_id)`'s originating queue.
    #[allow(clippy::too_many_arguments)]
    pub fn complete_decoded_image_with_ctx(
        &mut self,
        ctx: &egui::Context,
        op_id: u64,
        active_account_uin: &str,
        path: PathBuf,
        w: u32,
        h: u32,
        image: egui::ColorImage,
    ) -> Option<(ComposeKey, bool)> {
        let target = self.prep_targets.remove(&op_id)?;
        if target.account_uin != active_account_uin {
            return None;
        }
        let queue = self.pending_attachments.entry(target.clone()).or_default();
        if queue.len() >= attachments::MAX_PENDING_ATTACHMENTS
            || queue.iter().any(|a| a.path == path)
        {
            return Some((target, false));
        }
        let tex = ctx.load_texture(
            format!(
                "attach_shot_{}_{}_{}",
                target.account_uin,
                target.thread_id,
                path.display()
            ),
            image,
            egui::TextureOptions::LINEAR,
        );
        queue.push(PendingAttachment {
            path,
            dims: Some((w, h)),
            thumb: Some(tex),
        });
        Some((target, true))
    }

    /// Record a failed outbound send bound strictly to its originating `(account_uin, thread_id)`.
    pub fn record_failed(&mut self, item: FailedComposeItem) {
        if !item.client_message_id.is_empty() {
            if let Some(prev) = self
                .failed_items
                .insert(item.client_message_id.clone(), item)
            {
                prev.payload.cleanup_temp_files();
            }
        }
    }

    /// Inspect a stored failed item by `client_message_id`.
    pub fn failed_item(&self, client_message_id: &str) -> Option<&FailedComposeItem> {
        self.failed_items.get(client_message_id)
    }

    /// Remove and return a stored failed item for retry without cleaning temp files yet.
    pub fn take_failed(&mut self, client_message_id: &str) -> Option<FailedComposeItem> {
        self.failed_items.remove(client_message_id)
    }

    /// Discard a failed item and delete any owned temp files (voice recordings).
    pub fn discard_failed(&mut self, client_message_id: &str) -> Option<FailedComposeItem> {
        let removed = self.failed_items.remove(client_message_id)?;
        removed.payload.cleanup_temp_files();
        Some(removed)
    }

    /// Store or clear an active edit session along with the live edit box text.
    pub fn set_edit_session(
        &mut self,
        key: &ComposeKey,
        edit: Option<(EditingMessage, String)>,
    ) {
        match edit {
            Some((em, text)) => {
                self.edits.insert(key.clone(), em);
                self.edit_inputs.insert(key.clone(), text);
            }
            None => {
                self.edits.remove(key);
                self.edit_inputs.remove(key);
            }
        }
    }

    /// Take active edit session and live edit box text for `key`.
    pub fn take_edit_session(&mut self, key: &ComposeKey) -> Option<(EditingMessage, String)> {
        let em = self.edits.remove(key)?;
        let text = self.edit_inputs.remove(key).unwrap_or_else(|| em.old_text.clone());
        Some((em, text))
    }

    /// Clear transient account-scoped queues/prep/edits/failed items when signing out or wiping data.
    pub fn clear_account(&mut self, account_uin: &str) {
        self.prep_targets
            .retain(|_, k| k.account_uin != account_uin);
        self.pending_attachments
            .retain(|k, _| k.account_uin != account_uin);
        self.edits.retain(|k, _| k.account_uin != account_uin);
        self.edit_inputs.retain(|k, _| k.account_uin != account_uin);
        self.draft_texts.retain(|k, _| k.account_uin != account_uin);
        self.draft_reply_ids
            .retain(|k, _| k.account_uin != account_uin);
        self.draft_replies
            .retain(|k, _| k.account_uin != account_uin);
        self.draft_revisions
            .retain(|k, _| k.account_uin != account_uin);
        let to_drop: Vec<String> = self
            .failed_items
            .iter()
            .filter(|(_, v)| v.key.account_uin == account_uin)
            .map(|(cid, _)| cid.clone())
            .collect();
        for cid in to_drop {
            let _ = self.discard_failed(&cid);
        }
    }

    /// Clear transient in-flight prep ops and pending queues across ALL accounts (e.g. full logout).
    pub fn clear_all(&mut self) {
        self.prep_targets.clear();
        self.pending_attachments.clear();
        self.edits.clear();
        self.edit_inputs.clear();
        self.draft_texts.clear();
        self.draft_reply_ids.clear();
        self.draft_replies.clear();
        self.draft_revisions.clear();
        let all_cids: Vec<String> = self.failed_items.keys().cloned().collect();
        for cid in all_cids {
            let _ = self.discard_failed(&cid);
        }
    }
}

impl Drop for ComposeCoordinator {
    fn drop(&mut self) {
        for item in self.failed_items.values() {
            item.payload.cleanup_temp_files();
        }
    }
}

/// Shared state for destructive confirmation of local saved-account removal.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeleteAccountConfirmState {
    pub open: bool,
    pub uin: String,
    pub display_name: String,
    pub subtitle: String,
    pub focus_cancel_pending: bool,
    pub deleting: bool,
    pub error: Option<String>,
}

impl DeleteAccountConfirmState {
    /// Open the confirmation modal naming `display_name` with initial focus placed on Cancel.
    pub fn request_open(
        &mut self,
        uin: impl Into<String>,
        display_name: impl Into<String>,
        subtitle: impl Into<String>,
    ) {
        if self.deleting {
            return;
        }
        self.open = true;
        self.uin = uin.into();
        self.display_name = display_name.into();
        self.subtitle = subtitle.into();
        self.focus_cancel_pending = true;
        self.error = None;
    }

    /// Close the modal without deleting when no worker deletion is in flight.
    pub fn cancel(&mut self) {
        if self.deleting {
            return;
        }
        *self = Self::default();
    }

    /// Guard against double-submission and return the target UIN to delete via worker.
    pub fn begin_submit(&mut self) -> Option<String> {
        if !self.open || self.deleting || self.uin.is_empty() {
            return None;
        }
        self.deleting = true;
        self.error = None;
        Some(self.uin.clone())
    }

    /// Apply the worker's deletion outcome, closing on success or keeping the error visible on failure.
    pub fn finish_result(&mut self, uin: &str, err: Option<String>) {
        if self.uin != uin {
            return;
        }
        match err {
            None => *self = Self::default(),
            Some(msg) => {
                self.deleting = false;
                self.error = Some(msg);
            }
        }
    }
}

/// Isolated editor state for the scheduled-message modal, completely decoupled from chat composer drafts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScheduleEditorState {
    pub open: bool,
    pub target_thread_id: String,
    pub target_thread_name: String,
    pub target_is_group: bool,
    pub draft_text: String,
    pub time_input: String,
    pub pending_deliver_at: Option<i64>,
    pub editing_id: Option<i64>,
    pub submit_in_flight: bool,
    pub inline_error: Option<String>,
}

impl ScheduleEditorState {
    /// Open or switch the modal for a target conversation without reading or clearing chat `input_message`.
    pub fn open_for_thread(
        &mut self,
        thread_id: &str,
        thread_name: &str,
        is_group: bool,
        seed_text: Option<&str>,
    ) {
        self.open = true;
        self.submit_in_flight = false;
        self.inline_error = None;
        if let Some(seed) = seed_text {
            self.target_thread_id = thread_id.to_string();
            self.target_thread_name = thread_name.to_string();
            self.target_is_group = is_group;
            self.draft_text = seed.to_string();
            self.editing_id = None;
            self.pending_deliver_at = None;
            self.time_input.clear();
            return;
        }
        if self.target_thread_id != thread_id {
            self.target_thread_id = thread_id.to_string();
            self.target_thread_name = thread_name.to_string();
            self.target_is_group = is_group;
            self.draft_text.clear();
            self.editing_id = None;
            self.pending_deliver_at = None;
            self.time_input.clear();
        } else {
            self.target_thread_name = thread_name.to_string();
            self.target_is_group = is_group;
        }
    }

    /// Preview a resolved preset into the editor's editable time field without submitting immediately.
    pub fn apply_resolved_preset(&mut self, resolved: &crate::scheduler::ResolvedSchedulePreset) {
        self.pending_deliver_at = Some(resolved.deliver_at);
        self.time_input = crate::scheduler::format_schedule_time(resolved.deliver_at);
        self.inline_error = None;
    }

    /// Clear any cached preset timestamp whenever the user manually edits the time text field.
    pub fn on_time_input_changed(&mut self) {
        self.pending_deliver_at = None;
        self.inline_error = None;
    }

    /// Populate the modal editor with an existing scheduled row without touching the chat composer.
    pub fn begin_edit_item(&mut self, item: &crate::scheduler::ScheduledMessage) {
        self.open = true;
        self.target_thread_id = item.thread_id.clone();
        self.target_thread_name = item.thread_name.clone();
        self.target_is_group = item.is_group;
        self.draft_text = item.text.clone();
        self.time_input = crate::scheduler::format_schedule_time(item.deliver_at);
        self.pending_deliver_at = Some(item.deliver_at);
        self.editing_id = Some(item.id);
        self.submit_in_flight = false;
        self.inline_error = None;
    }

    /// Resolve the effective Unix timestamp to schedule/update from either a selected preset or custom text.
    pub fn resolve_submit_timestamp(&self, now_ts: i64) -> Result<i64, String> {
        if let Some(ts) = self.pending_deliver_at {
            crate::scheduler::validate_deliver_at(ts, now_ts).map_err(|e| e.to_string())?;
            return Ok(ts);
        }
        crate::scheduler::parse_custom_schedule_input(&self.time_input, now_ts)
    }

    /// Apply worker sync outcome: reset editor only on success; preserve edits and ID on failure.
    pub fn on_sync_outcome(
        &mut self,
        mutation_succeeded: bool,
        clear_editor: bool,
        error: Option<&str>,
    ) {
        self.submit_in_flight = false;
        if mutation_succeeded && clear_editor {
            self.draft_text.clear();
            self.time_input.clear();
            self.pending_deliver_at = None;
            self.editing_id = None;
            self.inline_error = None;
        } else if !mutation_succeeded {
            if let Some(msg) = error {
                self.inline_error = Some(msg.to_string());
            }
        }
    }

    /// Close the modal dialog while clearing editing selection and preserving chat composer state.
    pub fn close(&mut self) {
        self.open = false;
        self.editing_id = None;
        self.submit_in_flight = false;
        self.inline_error = None;
    }
}

/// Monotonic generation gate ensuring stale or cancelled async completions are ignored.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct AsyncRequestGate {
    next_id: u64,
    pub active_id: u64,
}

impl AsyncRequestGate {
    /// Allocate and activate a new request generation identifier.
    pub fn begin(&mut self) -> u64 {
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.active_id = self.next_id;
        self.active_id
    }

    /// Return `true` when `request_id` matches the currently active non-cancelled request.
    pub fn matches(&self, request_id: u64) -> bool {
        self.active_id != 0 && self.active_id == request_id
    }

    /// Consume the active request if `request_id` still matches; returns `false` if stale or cancelled.
    pub fn accept(&mut self, request_id: u64) -> bool {
        if self.matches(request_id) {
            self.active_id = 0;
            true
        } else {
            false
        }
    }

    /// Invalidate any in-flight request so late arrivals never update closed or superseded UI state.
    pub fn cancel(&mut self) {
        self.active_id = 0;
    }
}

/// Return banner snapshot allowing one-click return after jumping from search to full conversation context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchReturnState {
    pub thread_id: String,
    pub query: String,
    pub starred_only: bool,
    pub hit_pos: usize,
}

/// Distinct empty-state categories for filtered/searched message streams.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilteredEmptyKind {
    None,
    NoStarredInLoaded,
    NoStarredExhausted,
    NoSearchHitsInLoaded,
    NoSearchHitsExhausted,
}

/// Shared single-predicate message matcher for both in-chat search counts and visible message lists.
pub fn message_matches_filters(
    msg: &ChatMessage,
    starred_only: bool,
    query_lower: &str,
    query_folded: &str,
) -> bool {
    (!starred_only || msg.is_starred)
        && (query_lower.is_empty()
            || crate::gui::theme::matches_vn_query(&msg.text, query_lower, query_folded)
            || crate::gui::theme::matches_vn_query(&msg.sender, query_lower, query_folded))
}

/// Collect indices of all messages matching `starred_only` and `query`.
pub fn collect_matching_message_indices(
    messages: &[ChatMessage],
    starred_only: bool,
    query: &str,
) -> Vec<usize> {
    let q_low = query.trim().to_lowercase();
    let q_folded = crate::gui::theme::fold_vn_search(&q_low);
    messages
        .iter()
        .enumerate()
        .filter(|(_, m)| message_matches_filters(m, starred_only, &q_low, &q_folded))
        .map(|(i, _)| i)
        .collect()
}

/// Distinguish whether an empty filtered result reflects no starred messages vs no search hits vs exhausted history.
pub fn classify_filtered_empty_state(
    visible_len: usize,
    has_query: bool,
    starred_only: bool,
    reached_start: bool,
) -> FilteredEmptyKind {
    if visible_len > 0 || (!has_query && !starred_only) {
        return FilteredEmptyKind::None;
    }
    if has_query {
        if reached_start {
            FilteredEmptyKind::NoSearchHitsExhausted
        } else {
            FilteredEmptyKind::NoSearchHitsInLoaded
        }
    } else if reached_start {
        FilteredEmptyKind::NoStarredExhausted
    } else {
        FilteredEmptyKind::NoStarredInLoaded
    }
}

/// Pick the best wire/local reference string for jumping to `msg`.
pub fn message_jump_reference(msg: &ChatMessage) -> String {
    if !msg.id.trim().is_empty() && !msg.id.bytes().all(|b| b == b'0') {
        msg.id.clone()
    } else if !msg.client_message_id.trim().is_empty()
        && !msg.client_message_id.bytes().all(|b| b == b'0')
    {
        msg.client_message_id.clone()
    } else {
        String::new()
    }
}

/// Sort order options for Contacts Friends & Groups lists.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ContactsSortOrder {
    #[default]
    NameAsc,
    NameDesc,
    RecentActivity,
}

impl ContactsSortOrder {
    pub fn cycle(self) -> Self {
        match self {
            Self::NameAsc => Self::NameDesc,
            Self::NameDesc => Self::RecentActivity,
            Self::RecentActivity => Self::NameAsc,
        }
    }
}

/// Filter pill options for Contacts lists.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ContactsPresenceFilter {
    #[default]
    All,
    OnlineOnly,
    UnreadOnly,
}

impl ContactsPresenceFilter {
    pub fn cycle(self) -> Self {
        match self {
            Self::All => Self::OnlineOnly,
            Self::OnlineOnly => Self::UnreadOnly,
            Self::UnreadOnly => Self::All,
        }
    }
}

/// Returns `true` strictly for confirmed 1-1 friends (excluding strangers, pending requests, OA,
/// My Cloud, groups, and self-thread) using `friend_ids` and explicit `FriendshipStatus::Friend`.
pub fn is_confirmed_friend_thread(
    thread: &crate::chat::Thread,
    friend_ids: &HashSet<String>,
    my_uin: &str,
    status_map: &HashMap<String, crate::chat::FriendshipStatus>,
    self_send2me_id: &str,
) -> bool {
    if thread.is_group
        || crate::chat::is_cloud_thread(thread, self_send2me_id)
        || crate::chat::is_oa_thread(thread)
    {
        return false;
    }
    let tid = thread.id.trim();
    if tid.is_empty() || tid == "0" || (!my_uin.trim().is_empty() && tid == my_uin.trim()) {
        return false;
    }
    match status_map.get(tid).copied() {
        Some(crate::chat::FriendshipStatus::Friend) => true,
        Some(
            crate::chat::FriendshipStatus::Stranger
            | crate::chat::FriendshipStatus::OutgoingPending
            | crate::chat::FriendshipStatus::IncomingPending,
        ) => false,
        Some(crate::chat::FriendshipStatus::Unknown) | None => friend_ids.contains(tid),
    }
}

/// Projected row item for Contacts Friends & Groups lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactThreadRow {
    pub id: String,
    pub name: String,
    pub avatar: Option<String>,
    pub is_group: bool,
    pub last_message_ts: i64,
}

/// Filter and sort Contacts Friends or Groups rows consistently from the canonical contact state.
#[allow(clippy::too_many_arguments)]
pub fn filter_and_sort_contact_threads(
    threads: &[crate::chat::Thread],
    want_group: bool,
    friend_ids: &HashSet<String>,
    my_uin: &str,
    status_map: &HashMap<String, crate::chat::FriendshipStatus>,
    self_send2me_id: &str,
    user_online_map: &HashMap<String, (bool, String)>,
    unread_counts: &HashMap<String, usize>,
    query: &str,
    sort_order: ContactsSortOrder,
    presence_filter: ContactsPresenceFilter,
) -> Vec<ContactThreadRow> {
    let q_low = query.trim().to_lowercase();
    let q_fold = crate::gui::theme::fold_vn_search(&q_low);
    let mut rows: Vec<ContactThreadRow> = threads
        .iter()
        .filter(|t| {
            let role_ok = if want_group {
                t.is_group
            } else {
                is_confirmed_friend_thread(t, friend_ids, my_uin, status_map, self_send2me_id)
            };
            if !role_ok || !crate::gui::theme::matches_vn_query(&t.name, &q_low, &q_fold) {
                return false;
            }
            match presence_filter {
                ContactsPresenceFilter::All => true,
                ContactsPresenceFilter::OnlineOnly => user_online_map
                    .get(&t.id)
                    .is_some_and(|(onl, _)| *onl),
                ContactsPresenceFilter::UnreadOnly => {
                    unread_counts.get(&t.id).copied().unwrap_or(0) > 0
                }
            }
        })
        .map(|t| ContactThreadRow {
            id: t.id.clone(),
            name: t.name.clone(),
            avatar: t.avatar.clone(),
            is_group: t.is_group,
            last_message_ts: crate::clock::normalize_ts_ms(t.presentation.last_message_ts),
        })
        .collect();

    match sort_order {
        ContactsSortOrder::NameAsc => rows.sort_by(|a, b| {
            crate::gui::theme::fold_vn_search(&a.name)
                .cmp(&crate::gui::theme::fold_vn_search(&b.name))
        }),
        ContactsSortOrder::NameDesc => rows.sort_by(|a, b| {
            crate::gui::theme::fold_vn_search(&b.name)
                .cmp(&crate::gui::theme::fold_vn_search(&a.name))
        }),
        ContactsSortOrder::RecentActivity => rows.sort_by(|a, b| {
            b.last_message_ts.cmp(&a.last_message_ts).then_with(|| {
                crate::gui::theme::fold_vn_search(&a.name)
                    .cmp(&crate::gui::theme::fold_vn_search(&b.name))
            })
        }),
    }
    rows
}

/// Distinct state for Friend Requests / Group Invites tabs (never conflates missing sync with empty inbox).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvitesPanelState {
    UnsupportedByClient,
    LoadedEmpty,
    Failed,
}

/// Classify invitation view state from client API support, error, and loaded item count.
pub fn classify_invites_panel_state(
    supported: bool,
    error: Option<&str>,
    loaded_count: usize,
) -> Option<InvitesPanelState> {
    if error.is_some_and(|e| !e.trim().is_empty()) {
        Some(InvitesPanelState::Failed)
    } else if !supported {
        Some(InvitesPanelState::UnsupportedByClient)
    } else if loaded_count == 0 {
        Some(InvitesPanelState::LoadedEmpty)
    } else {
        None
    }
}

/// Explicit state machine for QR sign-in so stale QR images are never shown on error/refresh/expiry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QrUiState {
    Loading,
    Ready,
    Scanned { name: String },
    Expired { reason: String },
    Error { message: String },
}

impl QrUiState {
    pub fn should_show_qr_image(&self) -> bool {
        matches!(self, Self::Ready | Self::Scanned { .. })
    }
}

/// Password login status distinguishing neutral in-flight connecting vs error feedback.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum PasswordLoginStatus {
    #[default]
    Idle,
    Connecting(String),
    Error(String),
}

/// Validate phone & password before dispatching a sign-in request.
pub fn validate_password_login_inputs(phone: &str, pass: &str, en: bool) -> Result<(), String> {
    let trimmed_phone = phone.trim();
    if trimmed_phone.is_empty() {
        return Err(if en {
            "Please enter your phone number."
        } else {
            "Vui lòng nhập số điện thoại."
        }
        .to_string());
    }
    let digit_cnt = trimmed_phone.chars().filter(|c| c.is_ascii_digit()).count();
    if digit_cnt < 8 {
        return Err(if en {
            "Phone number looks too short (at least 8 digits)."
        } else {
            "Số điện thoại chưa hợp lệ (ít nhất 8 chữ số)."
        }
        .to_string());
    }
    if pass.is_empty() {
        return Err(if en {
            "Please enter your password."
        } else {
            "Vui lòng nhập mật khẩu."
        }
        .to_string());
    }
    Ok(())
}

/// Guard Enter submission in password fields so active IME preedit/commit never submits prematurely.
pub fn should_submit_password_on_enter(
    field_focused: bool,
    enter_pressed: bool,
    ime_composing: bool,
    login_in_progress: bool,
) -> bool {
    field_focused && enter_pressed && !ime_composing && !login_in_progress
}

/// Authoritative UID-keyed participant entry for the call overlay (no name-splitting or fake fillers).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedCallParticipant {
    pub uid: String,
    pub name: String,
    pub avatar: Option<String>,
    pub is_self: bool,
    pub is_pending: bool,
}

/// Build the group call roster strictly from confirmed active & pending UIDs without splitting
/// `partner_name` or inventing synthetic `"Member N"` placeholders.
#[allow(clippy::too_many_arguments)]
pub fn resolve_group_call_participants(
    is_group: bool,
    has_remote_video_tex: bool,
    self_uid: &str,
    self_name: &str,
    self_avatar: Option<&str>,
    me_fallback: &str,
    you_tag: &str,
    ringing_tag: &str,
    active_uids: &[u32],
    pending_uids: &[u32],
    group_members: &[crate::chat::SidebarMember],
    threads: &[crate::chat::Thread],
) -> Vec<ResolvedCallParticipant> {
    if !is_group && !has_remote_video_tex {
        return Vec::new();
    }
    let self_disp = if self_name.trim().is_empty() {
        me_fallback.to_string()
    } else {
        self_name.trim().to_string()
    };
    let my_uid_clean = self_uid.trim();
    let mut out = vec![ResolvedCallParticipant {
        uid: my_uid_clean.to_string(),
        name: format!("{self_disp} ({you_tag})"),
        avatar: self_avatar.map(str::to_string),
        is_self: true,
        is_pending: false,
    }];

    let lookup_member = |uid_u32: u32| -> (String, Option<String>) {
        let uid_str = uid_u32.to_string();
        if let Some(m) = group_members.iter().find(|m| m.id.trim() == uid_str) {
            let name = if m.name.trim().is_empty() {
                format!("UID {uid_str}")
            } else {
                m.name.clone()
            };
            return (name, m.avatar.clone());
        }
        if let Some(t) = threads
            .iter()
            .find(|t| !t.is_group && t.id.trim() == uid_str)
        {
            let name = if t.name.trim().is_empty() {
                format!("UID {uid_str}")
            } else {
                t.name.clone()
            };
            return (name, t.avatar.clone());
        }
        (format!("UID {uid_str}"), None)
    };

    let mut seen_uids: HashSet<u32> = HashSet::new();
    if let Ok(my_u32) = my_uid_clean.parse::<u32>() {
        if my_u32 != 0 {
            seen_uids.insert(my_u32);
        }
    }
    for &uid in active_uids {
        if uid == 0 || !seen_uids.insert(uid) {
            continue;
        }
        let (name, avatar) = lookup_member(uid);
        out.push(ResolvedCallParticipant {
            uid: uid.to_string(),
            name,
            avatar,
            is_self: false,
            is_pending: false,
        });
    }
    for &uid in pending_uids {
        if uid == 0 || !seen_uids.insert(uid) {
            continue;
        }
        let (name, avatar) = lookup_member(uid);
        out.push(ResolvedCallParticipant {
            uid: uid.to_string(),
            name: format!("{name} ({ringing_tag})"),
            avatar,
            is_self: false,
            is_pending: true,
        });
    }
    out
}

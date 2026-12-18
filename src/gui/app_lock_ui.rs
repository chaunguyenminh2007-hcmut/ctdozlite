use std::time::Duration;

use eframe::egui::{
    self, Align, Align2, Color32, CursorIcon, FontId, Id, Key, Layout, Margin, Pos2, Rect,
    RichText, Rounding, Sense, Stroke, Vec2,
};

use super::theme::{
    draw_lucide_icon, font_family_semibold, lucide, render_toggle_switch, styled_input_frame, tr,
    ThemePalette,
};
use super::worker::{set_idle_lock_timeout_secs, WorkerCmd, WORKER_TX};
use super::{AppLockSettingsAction, ZaloGuiApp};
use crate::app_lock::{
    validate_passcode, AppLockConfig, ChangePasscodeOutcome, PasscodeMode, VerifyOutcome,
    IDLE_PRESETS_SECS,
};

const APP_LOCK_SETUP_STATE_KEY: &str = "app_lock_setup_modal_state";
const APP_LOCK_SETTINGS_UI_KEY: &str = "app_lock_settings_form_ui";
const APP_LOCK_UNLOCK_SHOW_KEY: &str = "app_lock_unlock_show_passcode";
const APP_LOCK_UNLOCK_PIN4_ID: &str = "app_lock_unlock_pin4";
const APP_LOCK_UNLOCK_CUSTOM_ID: &str = "app_lock_unlock_custom";
const APP_LOCK_SETUP_NEW_ID: &str = "app_lock_setup_new";
const APP_LOCK_SETUP_CONFIRM_ID: &str = "app_lock_setup_confirm";
const APP_LOCK_ENABLE_NEW_ID: &str = "app_lock_enable_new";
const APP_LOCK_ENABLE_CONFIRM_ID: &str = "app_lock_enable_confirm";
const APP_LOCK_CHANGE_CURRENT_ID: &str = "app_lock_change_current";
const APP_LOCK_CHANGE_NEW_ID: &str = "app_lock_change_new";
const APP_LOCK_CHANGE_CONFIRM_ID: &str = "app_lock_change_confirm";
const APP_LOCK_DISABLE_CURRENT_ID: &str = "app_lock_disable_current";

/// Visual tone for live field validation pills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ValidationTone {
    Muted,
    Pending,
    Ok,
    Warn,
}

/// Live validation indicator rendered beside a persistent field label.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FieldStatus {
    text: String,
    tone: ValidationTone,
}

/// Result returned by rendering a single passcode or PIN input row.
#[derive(Debug, Clone, Copy, Default)]
struct FieldOutput {
    changed: bool,
    enter_pressed: bool,
    has_focus: bool,
    toggle_clicked: bool,
}

/// Transient state for the dedicated quick-setup modal stored in `egui::Context` temp data.
#[derive(Debug, Clone)]
struct AppLockSetupModalState {
    open: bool,
    mode: PasscodeMode,
    new_passcode: String,
    confirm_passcode: String,
    show_passcode: bool,
    lock_on_sleep: bool,
    idle_timeout_secs: u64,
    hide_notifications_when_locked: bool,
    auto_options_expanded: bool,
    error: Option<String>,
    focus_step: Option<u8>,
    last_focused_step: Option<u8>,
}

impl Default for AppLockSetupModalState {
    fn default() -> Self {
        Self {
            open: false,
            mode: PasscodeMode::Pin4,
            new_passcode: String::new(),
            confirm_passcode: String::new(),
            show_passcode: false,
            lock_on_sleep: true,
            idle_timeout_secs: 0,
            hide_notifications_when_locked: true,
            auto_options_expanded: false,
            error: None,
            focus_step: None,
            last_focused_step: None,
        }
    }
}

/// Transient UI toggles and keyboard focus targets for Settings Privacy App Lock forms.
#[derive(Debug, Clone, Copy, Default)]
struct AppLockSettingsFormUi {
    last_action: AppLockSettingsAction,
    show_passcode: bool,
    focus_step: Option<u8>,
    last_focused_step: Option<u8>,
}

/// Human-readable Vietnamese label for an idle auto-lock timeout preset in seconds.
pub(super) fn idle_timeout_label(secs: u64) -> &'static str {
    match secs {
        0 => "Tắt",
        300 => "5 phút",
        900 => "15 phút",
        1800 => "30 phút",
        _ => "Tuỳ chỉnh",
    }
}

/// Localized label for an idle auto-lock timeout preset in seconds.
pub(super) fn idle_timeout_label_i18n(secs: u64, en: bool) -> &'static str {
    if !en {
        return idle_timeout_label(secs);
    }
    match secs {
        0 => "Off",
        300 => "5 min",
        900 => "15 min",
        1800 => "30 min",
        _ => "Custom",
    }
}

/// Filter a 4-digit PIN input string to ASCII digits only, capped at 4 digits.
pub(super) fn sanitize_pin4_input(raw: &str) -> String {
    raw.chars().filter(char::is_ascii_digit).take(4).collect()
}

/// Sanitize a passcode draft according to [`PasscodeMode`].
fn sanitize_passcode_draft(mode: PasscodeMode, raw: &str) -> String {
    match mode {
        PasscodeMode::Pin4 => sanitize_pin4_input(raw),
        PasscodeMode::Custom => raw.chars().take(32).collect(),
    }
}

/// Submission decision for a 4-digit PIN entry frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pin4SubmitAction {
    None,
    Incomplete,
    Submit,
}

/// Classify a `PasscodeMode::Pin4` unlock field frame without calling `verify_attempt` on short input.
fn classify_pin4_submit(input: &str, enter_pressed: bool) -> Pin4SubmitAction {
    if input.len() == 4 {
        Pin4SubmitAction::Submit
    } else if enter_pressed && !input.is_empty() {
        Pin4SubmitAction::Incomplete
    } else {
        Pin4SubmitAction::None
    }
}

/// Return which of the 4 PIN boxes is the active next digit slot while focused (`0..=3`).
fn active_pin4_box_index(entered_len: usize, has_focus: bool) -> Option<usize> {
    if has_focus && entered_len < 4 {
        Some(entered_len)
    } else {
        None
    }
}

/// Return `true` only when a `Pin4` draft just reached 4 digits on this edit frame.
fn should_auto_advance_pin4(mode: PasscodeMode, prev_chars: usize, current_val: &str) -> bool {
    mode == PasscodeMode::Pin4 && prev_chars < 4 && current_val.chars().count() == 4
}

/// Localize a static validation error returned by `crate::app_lock::validate_passcode`.
fn localize_passcode_validation_msg(
    mode: PasscodeMode,
    msg: &'static str,
    en: bool,
) -> &'static str {
    if !en {
        return msg;
    }
    match msg {
        "Mã PIN phải gồm đúng 4 chữ số (0-9)" => "PIN must be exactly 4 digits (0-9)",
        "Mật khẩu phải có từ 4 đến 32 ký tự" => "Passcode must be 4 to 32 characters",
        _ => match mode {
            PasscodeMode::Pin4 => "PIN must be exactly 4 digits (0-9)",
            PasscodeMode::Custom => "Passcode must be 4 to 32 characters",
        },
    }
}

/// Compute live validation pill text and tone for an existing-passcode input field.
fn evaluate_current_field_status(mode: PasscodeMode, current: &str, en: bool) -> FieldStatus {
    let len = current.chars().count();
    match mode {
        PasscodeMode::Pin4 => {
            if len == 0 {
                FieldStatus {
                    text: tr(en, "0/4 chữ số", "0/4 digits").to_string(),
                    tone: ValidationTone::Muted,
                }
            } else if len < 4 {
                FieldStatus {
                    text: if en {
                        format!("{len}/4 digits")
                    } else {
                        format!("{len}/4 chữ số")
                    },
                    tone: ValidationTone::Pending,
                }
            } else {
                FieldStatus {
                    text: format!("{} {}", lucide::CHECK, tr(en, "Đủ 4 số", "4 digits ready")),
                    tone: ValidationTone::Ok,
                }
            }
        }
        PasscodeMode::Custom => {
            if len == 0 {
                FieldStatus {
                    text: tr(en, "Bắt buộc", "Required").to_string(),
                    tone: ValidationTone::Muted,
                }
            } else if len < 4 {
                FieldStatus {
                    text: if en {
                        format!("{len}/4+ chars")
                    } else {
                        format!("{len}/4+ ký tự")
                    },
                    tone: ValidationTone::Pending,
                }
            } else {
                FieldStatus {
                    text: format!("{} {}", lucide::CHECK, tr(en, "Đủ độ dài", "Valid length")),
                    tone: ValidationTone::Ok,
                }
            }
        }
    }
}

/// Compute live validation pill text and tone for a new-passcode input field.
fn evaluate_new_field_status(mode: PasscodeMode, new_val: &str, en: bool) -> FieldStatus {
    let len = new_val.chars().count();
    match mode {
        PasscodeMode::Pin4 => {
            if len == 0 {
                FieldStatus {
                    text: tr(en, "0/4 chữ số", "0/4 digits").to_string(),
                    tone: ValidationTone::Muted,
                }
            } else if len < 4 {
                FieldStatus {
                    text: if en {
                        format!("{len}/4 digits")
                    } else {
                        format!("{len}/4 chữ số")
                    },
                    tone: ValidationTone::Pending,
                }
            } else {
                FieldStatus {
                    text: format!("{} {}", lucide::CHECK, tr(en, "Đủ 4 số", "4 digits ready")),
                    tone: ValidationTone::Ok,
                }
            }
        }
        PasscodeMode::Custom => {
            if len == 0 {
                FieldStatus {
                    text: tr(en, "4–32 ký tự", "4–32 chars").to_string(),
                    tone: ValidationTone::Muted,
                }
            } else if len < 4 {
                FieldStatus {
                    text: if en {
                        format!("{len}/4+ chars")
                    } else {
                        format!("{len}/4+ ký tự")
                    },
                    tone: ValidationTone::Pending,
                }
            } else {
                FieldStatus {
                    text: if en {
                        format!("{} Valid ({len}/32)", lucide::CHECK)
                    } else {
                        format!("{} Hợp lệ ({len}/32)", lucide::CHECK)
                    },
                    tone: ValidationTone::Ok,
                }
            }
        }
    }
}

/// Compute live confirmation status comparing `confirm_val` against `new_val`.
fn evaluate_confirm_field_status(
    mode: PasscodeMode,
    new_val: &str,
    confirm_val: &str,
    en: bool,
) -> FieldStatus {
    let new_ok = validate_passcode(mode, new_val).is_ok();
    if confirm_val.is_empty() {
        return FieldStatus {
            text: if new_ok {
                tr(en, "Đang chờ xác nhận…", "Waiting for confirmation…").to_string()
            } else {
                tr(en, "Nhập mã mới trước", "Enter new passcode first").to_string()
            },
            tone: ValidationTone::Muted,
        };
    }
    if new_val.is_empty() {
        return FieldStatus {
            text: tr(en, "Nhập mã mới trước", "Enter new passcode first").to_string(),
            tone: ValidationTone::Warn,
        };
    }
    let confirm_len = confirm_val.chars().count();
    if mode == PasscodeMode::Pin4 && confirm_len < 4 {
        if new_val.starts_with(confirm_val) {
            FieldStatus {
                text: if en {
                    format!("{confirm_len}/4 digits")
                } else {
                    format!("{confirm_len}/4 chữ số")
                },
                tone: ValidationTone::Pending,
            }
        } else {
            FieldStatus {
                text: tr(en, "Chưa khớp mã PIN", "PIN does not match").to_string(),
                tone: ValidationTone::Warn,
            }
        }
    } else if new_ok && new_val == confirm_val {
        FieldStatus {
            text: format!("{} {}", lucide::CHECK, tr(en, "Khớp mã khoá", "Passcode matches")),
            tone: ValidationTone::Ok,
        }
    } else if new_val == confirm_val {
        FieldStatus {
            text: tr(en, "Mã mới chưa đủ hợp lệ", "New passcode not valid yet").to_string(),
            tone: ValidationTone::Pending,
        }
    } else {
        FieldStatus {
            text: tr(en, "Chưa khớp mã khoá", "Passcode does not match").to_string(),
            tone: ValidationTone::Warn,
        }
    }
}

/// Localized prompt when the new passcode field is submitted empty.
fn empty_new_passcode_msg(mode: PasscodeMode, en: bool) -> &'static str {
    match mode {
        PasscodeMode::Pin4 => tr(
            en,
            "Vui lòng nhập mã PIN mới (4 chữ số)",
            "Please enter a new PIN (4 digits)",
        ),
        PasscodeMode::Custom => tr(
            en,
            "Vui lòng nhập mật khẩu mới (4-32 ký tự)",
            "Please enter a new passcode (4–32 characters)",
        ),
    }
}

/// Validate Setup form inputs in field order, returning `(failing_step_index, message)`.
fn validate_setup_submit(
    mode: PasscodeMode,
    new_val: &str,
    confirm_val: &str,
    en: bool,
) -> Result<(), (u8, &'static str)> {
    if new_val.is_empty() {
        return Err((0, empty_new_passcode_msg(mode, en)));
    }
    if let Err(msg) = validate_passcode(mode, new_val) {
        return Err((0, localize_passcode_validation_msg(mode, msg, en)));
    }
    if confirm_val.is_empty() {
        return Err((
            1,
            tr(
                en,
                "Vui lòng nhập lại mã khoá để xác nhận",
                "Please re-enter the passcode to confirm",
            ),
        ));
    }
    if new_val != confirm_val {
        return Err((
            1,
            tr(en, "Mã xác nhận không khớp", "Confirmation passcode does not match"),
        ));
    }
    Ok(())
}

/// Validate Change form inputs in field order, returning `(failing_step_index, message)`.
fn validate_change_submit(
    current_mode: PasscodeMode,
    current_val: &str,
    new_mode: PasscodeMode,
    new_val: &str,
    confirm_val: &str,
    en: bool,
) -> Result<(), (u8, &'static str)> {
    if current_val.is_empty() {
        return Err((
            0,
            tr(
                en,
                "Vui lòng nhập mã khoá hiện tại",
                "Please enter your current passcode",
            ),
        ));
    }
    if validate_passcode(current_mode, current_val).is_err() {
        return Err((
            0,
            match current_mode {
                PasscodeMode::Pin4 => tr(
                    en,
                    "Mã PIN hiện tại phải gồm đúng 4 chữ số",
                    "Current PIN must be exactly 4 digits",
                ),
                PasscodeMode::Custom => tr(
                    en,
                    "Mật khẩu hiện tại phải có từ 4 đến 32 ký tự",
                    "Current passcode must be 4 to 32 characters",
                ),
            },
        ));
    }
    if new_val.is_empty() {
        return Err((1, empty_new_passcode_msg(new_mode, en)));
    }
    if let Err(msg) = validate_passcode(new_mode, new_val) {
        return Err((1, localize_passcode_validation_msg(new_mode, msg, en)));
    }
    if confirm_val.is_empty() {
        return Err((
            2,
            tr(
                en,
                "Vui lòng nhập lại mã khoá mới để xác nhận",
                "Please re-enter the new passcode to confirm",
            ),
        ));
    }
    if new_val != confirm_val {
        return Err((
            2,
            tr(en, "Mã xác nhận không khớp", "Confirmation passcode does not match"),
        ));
    }
    Ok(())
}

/// Validate Disable form current-passcode input before verifying against stored hash.
fn validate_disable_submit(
    current_mode: PasscodeMode,
    current_val: &str,
    en: bool,
) -> Result<(), &'static str> {
    if current_val.is_empty() {
        return Err(tr(
            en,
            "Vui lòng nhập mã khoá hiện tại",
            "Please enter your current passcode",
        ));
    }
    if validate_passcode(current_mode, current_val).is_err() {
        return Err(match current_mode {
            PasscodeMode::Pin4 => tr(
                en,
                "Mã PIN hiện tại phải gồm đúng 4 chữ số",
                "Current PIN must be exactly 4 digits",
            ),
            PasscodeMode::Custom => tr(
                en,
                "Mật khẩu hiện tại phải có từ 4 đến 32 ký tự",
                "Current passcode must be 4 to 32 characters",
            ),
        });
    }
    Ok(())
}

/// Return `None` when Setup submit is ready, or a concise localized tooltip hint when incomplete.
fn setup_readiness_hint(
    mode: PasscodeMode,
    new_val: &str,
    confirm_val: &str,
    en: bool,
) -> Option<&'static str> {
    validate_setup_submit(mode, new_val, confirm_val, en)
        .err()
        .map(|(_, msg)| msg)
}

/// Return `None` when Change submit is ready, or a concise localized tooltip hint when incomplete.
fn change_readiness_hint(
    current_mode: PasscodeMode,
    current_val: &str,
    new_mode: PasscodeMode,
    new_val: &str,
    confirm_val: &str,
    en: bool,
) -> Option<&'static str> {
    validate_change_submit(current_mode, current_val, new_mode, new_val, confirm_val, en)
        .err()
        .map(|(_, msg)| msg)
}

/// Return `None` when Disable submit is ready, or a concise localized tooltip hint when incomplete.
fn disable_readiness_hint(
    current_mode: PasscodeMode,
    current_val: &str,
    en: bool,
) -> Option<&'static str> {
    validate_disable_submit(current_mode, current_val, en).err()
}

/// Summarize quick auto-lock preferences for the collapsible setup modal defaults bar.
fn quick_defaults_summary(
    lock_on_sleep: bool,
    idle_timeout_secs: u64,
    hide_notifications: bool,
    en: bool,
) -> String {
    if en {
        format!(
            "Sleep: {} · Idle: {} · Notifications: {}",
            if lock_on_sleep { "On" } else { "Off" },
            idle_timeout_label_i18n(idle_timeout_secs, true),
            if hide_notifications { "Hidden" } else { "Shown" },
        )
    } else {
        format!(
            "Ngủ: {} · Chờ: {} · Thông báo: {}",
            if lock_on_sleep { "Bật" } else { "Tắt" },
            idle_timeout_label_i18n(idle_timeout_secs, false),
            if hide_notifications { "Ẩn" } else { "Hiện" },
        )
    }
}

/// Persist `app_lock.json` atomically and log any storage failure without panicking.
fn persist_app_lock_config(cfg: &AppLockConfig) -> Result<(), String> {
    cfg.save_default().map_err(|err| {
        let msg = err.to_string();
        crate::logger::log_error("app_lock", &msg);
        msg
    })
}

/// Format a user-facing verification failure message for both lock screen and Settings prompts.
fn format_verify_error(outcome: VerifyOutcome, en: bool) -> String {
    match outcome {
        VerifyOutcome::Unlocked => String::new(),
        VerifyOutcome::Wrong { remaining_attempts } => {
            if en {
                let unit = if remaining_attempts == 1 {
                    "attempt"
                } else {
                    "attempts"
                };
                format!("Incorrect passcode ({remaining_attempts} {unit} left)")
            } else {
                format!("Mã khoá không đúng (còn {remaining_attempts} lần thử)")
            }
        }
        VerifyOutcome::LockedOut { remaining_secs } => {
            if en {
                format!("Too many incorrect attempts — try again in {remaining_secs}s")
            } else {
                format!("Quá nhiều lần nhập sai — thử lại sau {remaining_secs} giây")
            }
        }
    }
}

/// Clamp stored `lockout_until_unix` on backward clock jumps, persisting `app_lock.json` only
/// when the deadline shrinks, and return remaining lockout seconds.
fn clamp_and_persist_lockout(cfg: &mut AppLockConfig, now_unix: i64) -> i64 {
    let prev = cfg.lockout_until_unix;
    let rem = cfg.clamp_lockout_until(now_unix);
    if cfg.lockout_until_unix != prev {
        let _ = persist_app_lock_config(cfg);
    }
    rem
}

/// Resolve inline Settings error text while clamping lockout on backward clock jumps, keeping
/// lockout countdowns live, and clearing stale lockout notices once the cooldown expires.
fn resolve_settings_error_text(
    cfg: &mut AppLockConfig,
    settings_error: &mut Option<String>,
    now_unix: i64,
    en: bool,
) -> Option<(String, bool)> {
    let lockout_rem = cfg.clamp_lockout_until(now_unix);
    if lockout_rem > 0 {
        let msg = format_verify_error(
            VerifyOutcome::LockedOut {
                remaining_secs: lockout_rem,
            },
            en,
        );
        *settings_error = Some(msg.clone());
        Some((msg, true))
    } else {
        if settings_error.as_deref().is_some_and(|s| {
            s.starts_with("Quá nhiều lần nhập sai") || s.starts_with("Too many incorrect attempts")
        }) {
            *settings_error = None;
        }
        settings_error.clone().map(|msg| (msg, false))
    }
}

/// Load a typed temporary UI state from `egui::Context` data store without holding nested locks.
fn load_ctx_temp<T: Clone + Default + Send + Sync + 'static>(
    ctx: &egui::Context,
    key: &str,
) -> T {
    ctx.data(|d| d.get_temp::<T>(Id::new(key)).unwrap_or_default())
}

/// Store a typed temporary UI state in `egui::Context` data store.
fn save_ctx_temp<T: Clone + Send + Sync + 'static>(
    ctx: &egui::Context,
    key: &str,
    val: T,
) {
    ctx.data_mut(|d| d.insert_temp(Id::new(key), val));
}

/// Scrub all transient app-lock UI state (`setup_modal`, `settings_form_ui`, `unlock_show`) on lock.
fn scrub_transient_ctx_state(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        d.remove_temp::<AppLockSetupModalState>(Id::new(APP_LOCK_SETUP_STATE_KEY));
        d.remove_temp::<AppLockSettingsFormUi>(Id::new(APP_LOCK_SETTINGS_UI_KEY));
        d.remove_temp::<bool>(Id::new(APP_LOCK_UNLOCK_SHOW_KEY));
    });
}

/// Render inline verification or lockout errors for Settings `Changing` / `Disabling` panels.
fn render_settings_panel_error(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    pal: &ThemePalette,
    cfg: &mut AppLockConfig,
    settings_error: &mut Option<String>,
    en: bool,
) {
    let now_unix = crate::login::unix_now();
    let prev_until = cfg.lockout_until_unix;
    let resolved = resolve_settings_error_text(cfg, settings_error, now_unix, en);
    if cfg.lockout_until_unix != prev_until {
        let _ = persist_app_lock_config(cfg);
    }
    if let Some((err, active_lockout)) = resolved {
        if active_lockout {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        ui.add_space(6.0);
        crate::gui::theme::a11y_live_region(
            ui,
            Id::new("app_lock_settings_error_live"),
            &err,
            true,
        );
        ui.label(RichText::new(err).color(pal.danger_text).size(12.2));
    }
}

/// Render a localized subtle show/hide passcode visibility toggle button.
fn render_show_toggle_button(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    show_passcode: &mut bool,
    en: bool,
) -> bool {
    let label = if *show_passcode {
        tr(en, "Ẩn", "Hide")
    } else {
        tr(en, "Hiện", "Show")
    };
    let active_fg = if pal.is_dark {
        pal.primary_hover
    } else {
        pal.primary
    };
    let btn = egui::Button::new(
        RichText::new(label)
            .size(11.4)
            .color(if *show_passcode {
                active_fg
            } else {
                pal.text_secondary
            })
            .strong(),
    )
    .fill(if *show_passcode {
        pal.primary.linear_multiply(0.14)
    } else {
        pal.bg_hover.linear_multiply(0.8)
    })
    .stroke(Stroke::new(1.0_f32, pal.border.linear_multiply(0.75)))
    .rounding(Rounding::same(6.0))
    .min_size(Vec2::new(42.0, 22.0));
    let resp = ui
        .add(btn)
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(if *show_passcode {
            tr(en, "Ẩn mã khoá", "Hide passcode")
        } else {
            tr(en, "Hiện mã khoá để kiểm tra", "Show passcode to verify")
        });
    if resp.clicked() {
        *show_passcode = !*show_passcode;
        ui.ctx().request_repaint();
        true
    } else {
        false
    }
}

/// Render a persistent field label and optional right-aligned live validation pill.
fn render_field_header(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    label: &str,
    status: Option<&FieldStatus>,
) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(label)
                .font(FontId::new(12.2, font_family_semibold()))
                .color(pal.text_primary),
        );
        if let Some(st) = status {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (fg, bg) = match st.tone {
                    ValidationTone::Ok => (
                        pal.accent_online,
                        pal.accent_online.linear_multiply(0.14),
                    ),
                    ValidationTone::Pending => (
                        if pal.is_dark {
                            pal.primary_hover
                        } else {
                            pal.primary
                        },
                        pal.primary.linear_multiply(0.12),
                    ),
                    ValidationTone::Warn => (pal.danger_text, pal.danger.linear_multiply(0.14)),
                    ValidationTone::Muted => (pal.text_muted, Color32::TRANSPARENT),
                };
                if bg == Color32::TRANSPARENT {
                    ui.label(RichText::new(&st.text).color(fg).size(11.3));
                } else {
                    egui::Frame::none()
                        .fill(bg)
                        .rounding(Rounding::same(6.0))
                        .inner_margin(Margin::symmetric(7.0, 2.0))
                        .show(ui, |ui| {
                            ui.label(RichText::new(&st.text).color(fg).size(11.3).strong());
                        });
                }
            });
        }
    });
    ui.add_space(4.0);
}

/// Render a segmented pill selector for switching between 4-digit PIN and custom passcode.
fn render_segmented_mode_selector(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    label: &str,
    mode: &mut PasscodeMode,
    en: bool,
) -> bool {
    let prev = *mode;
    ui.label(
        RichText::new(label)
            .font(FontId::new(12.2, font_family_semibold()))
            .color(pal.text_primary),
    );
    ui.add_space(4.0);
    egui::Frame::none()
        .fill(pal.bg_input)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::same(3.0))
        .show(ui, |ui| {
            let gap = 4.0_f32;
            let seg_w = ((ui.available_width() - gap) * 0.5).max(88.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (candidate, title) in [
                    (PasscodeMode::Pin4, tr(en, "PIN 4 số", "4-digit PIN")),
                    (
                        PasscodeMode::Custom,
                        tr(en, "Mật khẩu tuỳ chỉnh", "Custom passcode"),
                    ),
                ] {
                    let active = *mode == candidate;
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(seg_w, 30.0), Sense::click());
                    let bg = if active {
                        pal.primary
                    } else if resp.hovered() {
                        pal.bg_hover
                    } else {
                        Color32::TRANSPARENT
                    };
                    if bg != Color32::TRANSPARENT {
                        ui.painter().rect_filled(rect, Rounding::same(7.0), bg);
                    }
                    let fg = if active {
                        pal.primary_fg
                    } else if resp.hovered() {
                        pal.text_primary
                    } else {
                        pal.text_secondary
                    };
                    let font = if active {
                        FontId::new(12.4, font_family_semibold())
                    } else {
                        FontId::proportional(12.4)
                    };
                    ui.painter()
                        .text(rect.center(), Align2::CENTER_CENTER, title, font, fg);
                    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
                        && *mode != candidate
                    {
                        *mode = candidate;
                    }
                }
            });
        });
    *mode != prev
}

/// Render a single-line passcode field with integrated show/hide button inside a themed frame.
#[allow(clippy::too_many_arguments)]
fn render_passcode_field(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    id_salt: &str,
    buf: &mut String,
    mode: PasscodeMode,
    hint: &str,
    show_passcode: &mut bool,
    request_focus: bool,
    en: bool,
) -> FieldOutput {
    let field_id = Id::new(id_salt);
    let had_focus = ui.memory(|m| m.has_focus(field_id));
    let enter_in_frame = ui.input(|i| i.key_pressed(Key::Enter));
    let mut out = FieldOutput::default();
    let frame_border_focus = had_focus || request_focus;

    styled_input_frame(pal, frame_border_focus).show(ui, |ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let toggle_clicked = render_show_toggle_button(ui, pal, show_passcode, en);
            let input_w = ui.available_width().max(64.0);
            let r = ui.add(
                egui::TextEdit::singleline(buf)
                    .id(field_id)
                    .frame(false)
                    .password(!*show_passcode)
                    .hint_text(hint)
                    .desired_width(input_w),
            );
            if request_focus {
                r.request_focus();
            }
            if r.changed() {
                let cleaned = sanitize_passcode_draft(mode, buf);
                if cleaned != *buf {
                    *buf = cleaned;
                }
                out.changed = true;
            }
            if r.lost_focus() && enter_in_frame {
                out.enter_pressed = true;
            }
            out.toggle_clicked = toggle_clicked;
            out.has_focus = r.has_focus() || request_focus;
        });
    });

    out
}

/// Sync the backing `TextEdit` cursor to the end of `buf` so clicking a PIN box appends cleanly.
fn sync_pin4_cursor_to_end(ctx: &egui::Context, field_id: Id, buf: &str) {
    if let Some(mut st) = egui::TextEdit::load_state(ctx, field_id) {
        let cc = egui::text::CCursor::new(buf.chars().count());
        st.cursor
            .set_char_range(Some(egui::text::CCursorRange::one(cc)));
        st.store(ctx, field_id);
    }
}

/// Paint 4 disabled PIN boxes when brute-force lockout cooldown is active on the lock screen.
fn render_pin4_lockout_boxes(ui: &mut egui::Ui, pal: &ThemePalette) {
    ui.horizontal(|ui| {
        let box_w = 44.0_f32;
        let box_h = 48.0_f32;
        let gap = 10.0_f32;
        let total_w = 4.0 * box_w + 3.0 * gap;
        let lead = ((ui.available_width() - total_w) * 0.5).max(0.0);
        ui.add_space(lead);
        ui.spacing_mut().item_spacing.x = gap;
        for _ in 0..4 {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(box_w, box_h), Sense::hover());
            ui.painter()
                .rect_filled(rect, Rounding::same(9.0), pal.bg_input.linear_multiply(0.75));
            ui.painter().rect_stroke(
                rect,
                Rounding::same(9.0),
                Stroke::new(1.0_f32, pal.border.linear_multiply(0.7)),
            );
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                "○",
                FontId::proportional(16.0),
                pal.text_muted.linear_multiply(0.5),
            );
        }
    });
}

/// Render unified clickable 4-box PIN input surface backed by an invisible `TextEdit` for keyboard/IME.
#[allow(clippy::too_many_arguments)]
fn render_pin4_entry(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    id_salt: &str,
    buf: &mut String,
    show_pin: &mut bool,
    request_focus: bool,
    centered_lock_layout: bool,
    en: bool,
) -> FieldOutput {
    let field_id = Id::new(id_salt);
    let had_focus = ui.memory(|m| m.has_focus(field_id));
    let enter_in_frame = ui.input(|i| i.key_pressed(Key::Enter));
    let mut any_box_clicked = false;
    let mut toggle_clicked = false;
    let entered_chars: Vec<char> = buf.chars().take(4).collect();
    let entered_len = entered_chars.len();
    let visual_focus = had_focus || request_focus;
    let active_idx = active_pin4_box_index(entered_len, visual_focus);

    let (box_w, box_h, gap) = if centered_lock_layout {
        (44.0_f32, 48.0_f32, 10.0_f32)
    } else {
        (40.0_f32, 42.0_f32, 8.0_f32)
    };
    let mut first_box_rect: Option<Rect> = None;

    ui.horizontal(|ui| {
        if centered_lock_layout {
            let total_w = 4.0 * box_w + 3.0 * gap;
            let lead = ((ui.available_width() - total_w) * 0.5).max(0.0);
            ui.add_space(lead);
        }
        ui.spacing_mut().item_spacing.x = gap;
        for idx in 0..4 {
            let (rect, raw_resp) =
                ui.allocate_exact_size(Vec2::new(box_w, box_h), Sense::click());
            if first_box_rect.is_none() {
                first_box_rect = Some(rect);
            }
            let resp = raw_resp
                .on_hover_cursor(CursorIcon::Text)
                .on_hover_text(tr(
                    en,
                    "Nhấn để nhập 4 chữ số PIN",
                    "Click to enter 4-digit PIN",
                ));
            if resp.clicked() || resp.is_pointer_button_down_on() {
                any_box_clicked = true;
            }
            let is_active = active_idx == Some(idx);
            let digit = entered_chars.get(idx).copied();

            ui.painter()
                .rect_filled(rect, Rounding::same(9.0), pal.bg_input);
            if is_active {
                ui.painter().rect_filled(
                    rect,
                    Rounding::same(9.0),
                    pal.primary.linear_multiply(if pal.is_dark { 0.14 } else { 0.08 }),
                );
            }

            let stroke = if is_active {
                Stroke::new(1.6_f32, pal.primary)
            } else if digit.is_some() {
                Stroke::new(
                    1.3_f32,
                    if visual_focus {
                        pal.primary.linear_multiply(0.75)
                    } else {
                        pal.border
                    },
                )
            } else if resp.hovered() {
                Stroke::new(1.2_f32, pal.primary_hover)
            } else {
                Stroke::new(1.0_f32, pal.border)
            };
            ui.painter().rect_stroke(rect, Rounding::same(9.0), stroke);

            if let Some(ch) = digit {
                if *show_pin {
                    ui.painter().text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        ch.to_string(),
                        FontId::new(18.0, font_family_semibold()),
                        pal.text_primary,
                    );
                } else {
                    ui.painter().text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        "●",
                        FontId::proportional(17.0),
                        pal.primary,
                    );
                }
            } else if is_active {
                let c = rect.center();
                ui.painter().line_segment(
                    [
                        Pos2::new(c.x, c.y - 8.0),
                        Pos2::new(c.x, c.y + 8.0),
                    ],
                    Stroke::new(1.8_f32, pal.primary),
                );
            } else {
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    "○",
                    FontId::proportional(16.0),
                    pal.text_muted.linear_multiply(0.55),
                );
            }
        }

        if !centered_lock_layout {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                toggle_clicked = render_show_toggle_button(ui, pal, show_pin, en);
            });
        }
    });

    if centered_lock_layout {
        ui.add_space(7.0);
        let helper_txt = if visual_focus {
            tr(en, "Gõ trực tiếp 4 chữ số PIN", "Type your 4-digit PIN")
        } else {
            tr(en, "Nhấn vào ô PIN để nhập", "Click a PIN box to enter")
        };
        let helper_galley = ui.painter().layout_no_wrap(
            helper_txt.to_string(),
            FontId::proportional(11.8),
            pal.text_muted,
        );
        let strip_w = helper_galley.size().x + 8.0 + if en { 48.0 } else { 42.0 };
        ui.horizontal(|ui| {
            let lead = ((ui.available_width() - strip_w) * 0.5).max(0.0);
            ui.add_space(lead);
            ui.spacing_mut().item_spacing.x = 8.0;
            let helper_resp = ui
                .add(
                    egui::Label::new(
                        RichText::new(helper_txt)
                            .color(pal.text_muted)
                            .size(11.8),
                    )
                    .sense(Sense::click()),
                )
                .on_hover_cursor(CursorIcon::PointingHand);
            if helper_resp.clicked() {
                any_box_clicked = true;
            }
            toggle_clicked = render_show_toggle_button(ui, pal, show_pin, en);
        });
    }

    let anchor_pos = first_box_rect.map_or_else(|| ui.cursor().min, |r| r.left_top());
    let backing_rect = Rect::from_min_size(anchor_pos, Vec2::splat(2.0));
    let mut out = FieldOutput {
        toggle_clicked,
        ..Default::default()
    };

    let mut backing_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(backing_rect)
            .id_salt((id_salt, "pin4_backing")),
    );
    backing_ui.visuals_mut().text_cursor.stroke = Stroke::NONE;
    backing_ui.visuals_mut().selection = egui::style::Selection::default();
    if any_box_clicked {
        sync_pin4_cursor_to_end(backing_ui.ctx(), field_id, buf);
    }
    let r = backing_ui.add(
        egui::TextEdit::singleline(buf)
            .id(field_id)
            .frame(false)
            .password(!*show_pin)
            .text_color(Color32::TRANSPARENT)
            .desired_width(2.0),
    );
    if request_focus || any_box_clicked {
        r.request_focus();
        sync_pin4_cursor_to_end(backing_ui.ctx(), field_id, buf);
        backing_ui.ctx().request_repaint();
    }
    if r.changed() {
        let cleaned = sanitize_pin4_input(buf);
        if cleaned != *buf {
            *buf = cleaned;
        }
        out.changed = true;
    }
    if r.lost_focus() && enter_in_frame {
        out.enter_pressed = true;
    }
    out.has_focus = r.has_focus() || request_focus || any_box_clicked;

    out
}

/// Render either the unified clickable 4-box PIN surface or standard custom passcode input with label & live status.
#[allow(clippy::too_many_arguments)]
fn render_labeled_passcode_input(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    id_salt: &str,
    label: &str,
    status: Option<&FieldStatus>,
    buf: &mut String,
    mode: PasscodeMode,
    hint: &str,
    show_passcode: &mut bool,
    request_focus: bool,
    en: bool,
) -> FieldOutput {
    render_field_header(ui, pal, label, status);
    match mode {
        PasscodeMode::Pin4 => {
            render_pin4_entry(ui, pal, id_salt, buf, show_passcode, request_focus, false, en)
        }
        PasscodeMode::Custom => render_passcode_field(
            ui,
            pal,
            id_salt,
            buf,
            mode,
            hint,
            show_passcode,
            request_focus,
            en,
        ),
    }
}

/// Build a primary or danger submit button styled subtly muted until `ready_hint` is `None`.
fn render_submit_button(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    label: &str,
    danger: bool,
    readiness_hint: Option<&str>,
) -> bool {
    let ready = readiness_hint.is_none();
    let (fill, text_col, stroke) = if ready {
        (
            if danger { pal.danger } else { pal.primary },
            pal.primary_fg,
            Stroke::NONE,
        )
    } else {
        (
            if danger {
                pal.danger.linear_multiply(0.24)
            } else {
                pal.bg_hover
            },
            pal.text_secondary,
            Stroke::new(1.0_f32, pal.border),
        )
    };
    let btn = egui::Button::new(
        RichText::new(label)
            .color(text_col)
            .size(12.8)
            .strong(),
    )
    .fill(fill)
    .stroke(stroke)
    .rounding(Rounding::same(6.0));
    let mut resp = ui.add(btn).on_hover_cursor(CursorIcon::PointingHand);
    if let Some(reason) = readiness_hint {
        resp = resp.on_hover_text(reason);
    }
    resp.clicked()
}

/// Apply focus update and track which field was focused across `"Hiện"` / `"Ẩn"` clicks.
fn track_and_advance_focus(
    step_idx: u8,
    out: FieldOutput,
    focus_step: &mut Option<u8>,
    last_focused_step: &mut Option<u8>,
    next_step_on_enter: Option<u8>,
    auto_advance_to: Option<u8>,
) {
    if out.has_focus {
        *last_focused_step = Some(step_idx);
    }
    if out.toggle_clicked && focus_step.is_none() {
        *focus_step = Some(last_focused_step.unwrap_or(step_idx));
    }
    if let Some(next) = auto_advance_to {
        *focus_step = Some(next);
    } else if out.enter_pressed {
        if let Some(next) = next_step_on_enter {
            *focus_step = Some(next);
        }
    }
}

/// Persistent localized field labels and hint strings for Setup and Change flows.
fn passcode_field_copy(
    mode: PasscodeMode,
    en: bool,
) -> (&'static str, &'static str, &'static str, &'static str) {
    match mode {
        PasscodeMode::Pin4 => (
            tr(en, "Mã PIN mới", "New PIN"),
            tr(en, "Nhập 4 chữ số (0-9)", "Enter 4 digits (0-9)"),
            tr(en, "Xác nhận mã PIN", "Confirm PIN"),
            tr(en, "Nhập lại 4 chữ số PIN", "Re-enter 4-digit PIN"),
        ),
        PasscodeMode::Custom => (
            tr(en, "Mật khẩu mới", "New passcode"),
            tr(en, "Nhập 4–32 ký tự", "Enter 4–32 characters"),
            tr(en, "Xác nhận mật khẩu", "Confirm passcode"),
            tr(en, "Nhập lại mật khẩu mới", "Re-enter new passcode"),
        ),
    }
}

/// Render the paired New + Confirm passcode inputs with live status pills, Enter navigation, and Pin4 auto-advance.
#[allow(clippy::too_many_arguments)]
fn render_new_and_confirm_fields(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    new_id: &str,
    confirm_id: &str,
    mode: PasscodeMode,
    new_buf: &mut String,
    confirm_buf: &mut String,
    show_passcode: &mut bool,
    focus_step: &mut Option<u8>,
    last_focused_step: &mut Option<u8>,
    new_step_idx: u8,
    confirm_step_idx: u8,
    en: bool,
) -> (bool, bool) {
    let prev_new_chars = new_buf.chars().count();
    let new_status = evaluate_new_field_status(mode, new_buf, en);
    let (new_label, new_hint, confirm_label, confirm_hint) = passcode_field_copy(mode, en);
    let req_new = focus_step.take_if(|s| *s == new_step_idx).is_some();
    let new_out = render_labeled_passcode_input(
        ui,
        pal,
        new_id,
        new_label,
        Some(&new_status),
        new_buf,
        mode,
        new_hint,
        show_passcode,
        req_new,
        en,
    );
    let auto_advance = if should_auto_advance_pin4(mode, prev_new_chars, new_buf) {
        Some(confirm_step_idx)
    } else {
        None
    };
    track_and_advance_focus(
        new_step_idx,
        new_out,
        focus_step,
        last_focused_step,
        Some(confirm_step_idx),
        auto_advance,
    );

    ui.add_space(9.0);
    let confirm_status = evaluate_confirm_field_status(mode, new_buf, confirm_buf, en);
    let req_confirm = focus_step.take_if(|s| *s == confirm_step_idx).is_some();
    let confirm_out = render_labeled_passcode_input(
        ui,
        pal,
        confirm_id,
        confirm_label,
        Some(&confirm_status),
        confirm_buf,
        mode,
        confirm_hint,
        show_passcode,
        req_confirm,
        en,
    );
    track_and_advance_focus(
        confirm_step_idx,
        confirm_out,
        focus_step,
        last_focused_step,
        None,
        None,
    );

    (new_out.changed || confirm_out.changed, confirm_out.enter_pressed)
}

/// Render collapsible quick auto-lock defaults inside the Quick-Setup Modal.
fn render_setup_quick_defaults(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    state: &mut AppLockSetupModalState,
    en: bool,
) {
    let summary = quick_defaults_summary(
        state.lock_on_sleep,
        state.idle_timeout_secs,
        state.hide_notifications_when_locked,
        en,
    );
    egui::Frame::none()
        .fill(pal.bg_chat_canvas)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::symmetric(10.0, 8.0))
        .show(ui, |ui| {
            let hdr_h = 22.0_f32;
            let (hdr_rect, hdr_resp) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), hdr_h), Sense::click());
            if hdr_resp.hovered() {
                ui.painter().rect_filled(
                    hdr_rect.expand2(Vec2::new(4.0, 2.0)),
                    Rounding::same(6.0),
                    pal.bg_hover.linear_multiply(0.55),
                );
            }
            ui.painter().text(
                Pos2::new(hdr_rect.left() + 2.0, hdr_rect.center().y),
                Align2::LEFT_CENTER,
                tr(en, "Tuỳ chọn tự khoá nhanh", "Quick auto-lock options"),
                FontId::new(12.0, font_family_semibold()),
                pal.text_primary,
            );
            let chev = if state.auto_options_expanded {
                lucide::CHEVRON_DOWN
            } else {
                lucide::CHEVRON_RIGHT
            };
            draw_lucide_icon(
                ui.painter(),
                Pos2::new(hdr_rect.right() - 8.0, hdr_rect.center().y),
                chev,
                13.0,
                pal.text_secondary,
            );
            if hdr_resp
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                state.auto_options_expanded = !state.auto_options_expanded;
            }

            if !state.auto_options_expanded {
                ui.add_space(2.0);
                ui.label(RichText::new(summary).color(pal.text_muted).size(11.3));
            } else {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(tr(en, "Tự khoá khi máy ngủ", "Auto-lock on sleep"))
                            .color(pal.text_primary)
                            .size(12.4),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        render_toggle_switch(ui, &mut state.lock_on_sleep, pal);
                    });
                });
                ui.add_space(8.0);
                ui.label(
                    RichText::new(tr(
                        en,
                        "Tự khoá khi không thao tác",
                        "Auto-lock when idle",
                    ))
                    .color(pal.text_primary)
                    .size(12.4),
                );
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                    for &preset in &IDLE_PRESETS_SECS {
                        let active = state.idle_timeout_secs == preset;
                        let btn = egui::Button::new(
                            RichText::new(idle_timeout_label_i18n(preset, en))
                                .size(11.6)
                                .color(if active {
                                    pal.primary_fg
                                } else {
                                    pal.text_secondary
                                })
                                .strong(),
                        )
                        .fill(if active { pal.primary } else { pal.bg_input })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if active { pal.primary } else { pal.border },
                        ))
                        .rounding(Rounding::same(6.0));
                        if ui
                            .add(btn)
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            state.idle_timeout_secs = preset;
                        }
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(tr(
                            en,
                            "Ẩn nội dung thông báo khi khoá",
                            "Hide notification content when locked",
                        ))
                        .color(pal.text_primary)
                        .size(12.4),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        render_toggle_switch(ui, &mut state.hide_notifications_when_locked, pal);
                    });
                });
            }
        });
}

impl ZaloGuiApp {
    /// Open the dedicated centered quick-setup modal for enabling App Lock.
    pub(super) fn open_app_lock_setup_modal(&mut self, ctx: &egui::Context) {
        self.app_lock_ui.reset_settings_drafts();
        if self.app_lock_config.enabled || self.app_locked {
            return;
        }
        let next = AppLockSetupModalState {
            open: true,
            mode: PasscodeMode::Pin4,
            new_passcode: String::new(),
            confirm_passcode: String::new(),
            show_passcode: false,
            lock_on_sleep: self.app_lock_config.lock_on_sleep,
            idle_timeout_secs: self.app_lock_config.idle_timeout_secs,
            hide_notifications_when_locked: self.app_lock_config.hide_notifications_when_locked,
            auto_options_expanded: false,
            error: None,
            focus_step: Some(0),
            last_focused_step: Some(0),
        };
        save_ctx_temp(ctx, APP_LOCK_SETUP_STATE_KEY, next);
        ctx.request_repaint();
    }

    /// Render the dedicated frosted-backdrop Quick-Setup Modal when open.
    pub(super) fn render_app_lock_setup_modal(
        &mut self,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        let mut state: AppLockSetupModalState = load_ctx_temp(ctx, APP_LOCK_SETUP_STATE_KEY);
        if !state.open {
            return;
        }
        if self.app_locked || self.app_lock_config.enabled {
            scrub_transient_ctx_state(ctx);
            return;
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            ctx.data_mut(|d| {
                d.remove_temp::<AppLockSetupModalState>(Id::new(APP_LOCK_SETUP_STATE_KEY));
            });
            return;
        }

        let en = self.is_en();
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 32.0).max(260.0);
        let card_w = max_w.min(392.0);
        let max_h = (screen.height() - 48.0).max(240.0);
        let mut close_modal = false;
        let mut enable_succeeded = false;

        egui::Area::new(Id::new("app_lock_setup_backdrop"))
            .order(egui::Order::Tooltip)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (bg_rect, bg_resp) =
                    ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
                ui.painter().rect_filled(
                    bg_rect,
                    Rounding::ZERO,
                    if pal.is_dark {
                        Color32::from_rgba_unmultiplied(6, 9, 16, 178)
                    } else {
                        Color32::from_rgba_unmultiplied(15, 23, 42, 132)
                    },
                );
                if bg_resp.clicked() {
                    close_modal = true;
                }
            });

        let card_resp = egui::Area::new(Id::new("app_lock_setup_card"))
            .order(egui::Order::Tooltip)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(pal.bg_elevated)
                    .stroke(Stroke::new(1.2_f32, pal.border))
                    .rounding(Rounding::same(14.0))
                    .shadow(egui::epaint::Shadow {
                        offset: Vec2::new(0.0, 12.0),
                        blur: 32.0,
                        spread: 0.0,
                        color: Color32::from_black_alpha(if pal.is_dark { 150 } else { 70 }),
                    })
                    .inner_margin(Margin::symmetric(20.0, 18.0))
                    .show(ui, |ui| {
                        let inner_w = (card_w - 40.0).max(220.0);
                        ui.set_width(inner_w);
                        egui::ScrollArea::vertical()
                            .max_height(max_h)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let (badge_rect, _) =
                                        ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
                                    ui.painter().circle_filled(
                                        badge_rect.center(),
                                        15.0,
                                        pal.primary.linear_multiply(0.14),
                                    );
                                    draw_lucide_icon(
                                        ui.painter(),
                                        badge_rect.center(),
                                        lucide::SHIELD_CHECK,
                                        15.5,
                                        pal.primary,
                                    );
                                    ui.add_space(4.0);
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(tr(
                                                en,
                                                "Thiết lập khoá bảo mật",
                                                "Set up App Lock",
                                            ))
                                            .font(FontId::new(15.5, font_family_semibold()))
                                            .color(pal.text_primary),
                                        );
                                        ui.label(
                                            RichText::new(tr(
                                                en,
                                                "Bảo vệ ứng dụng bằng PIN 4 số hoặc mật khẩu riêng.",
                                                "Protect the app with a 4-digit PIN or custom passcode.",
                                            ))
                                            .color(pal.text_secondary)
                                            .size(11.8),
                                        );
                                    });
                                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                        let (x_r, x_resp) = ui.allocate_exact_size(
                                            Vec2::splat(28.0),
                                            Sense::click(),
                                        );
                                        if x_resp.hovered() {
                                            ui.painter().rect_filled(
                                                x_r,
                                                Rounding::same(6.0),
                                                pal.bg_hover,
                                            );
                                        }
                                        draw_lucide_icon(
                                            ui.painter(),
                                            x_r.center(),
                                            lucide::X,
                                            14.0,
                                            if x_resp.hovered() {
                                                pal.text_primary
                                            } else {
                                                pal.text_secondary
                                            },
                                        );
                                        let close_tip = tr(en, "Đóng (Esc)", "Close (Esc)");
                                        let x_resp = x_resp
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .on_hover_text(close_tip);
                                        let (_, x_act) = crate::gui::theme::a11y_button(
                                            ui,
                                            x_resp,
                                            close_tip,
                                            true,
                                            pal,
                                            Rounding::same(6.0),
                                            false,
                                        );
                                        if x_act {
                                            close_modal = true;
                                        }
                                    });
                                });

                                ui.add_space(12.0);
                                if render_segmented_mode_selector(
                                    ui,
                                    pal,
                                    tr(en, "Loại mã khoá", "Passcode type"),
                                    &mut state.mode,
                                    en,
                                ) {
                                    state.new_passcode.clear();
                                    state.confirm_passcode.clear();
                                    state.error = None;
                                    state.focus_step = Some(0);
                                    state.last_focused_step = Some(0);
                                }

                                ui.add_space(12.0);
                                let (fields_changed, confirm_enter) = render_new_and_confirm_fields(
                                    ui,
                                    pal,
                                    APP_LOCK_SETUP_NEW_ID,
                                    APP_LOCK_SETUP_CONFIRM_ID,
                                    state.mode,
                                    &mut state.new_passcode,
                                    &mut state.confirm_passcode,
                                    &mut state.show_passcode,
                                    &mut state.focus_step,
                                    &mut state.last_focused_step,
                                    0,
                                    1,
                                    en,
                                );
                                if fields_changed {
                                    state.error = None;
                                }

                                ui.add_space(12.0);
                                render_setup_quick_defaults(ui, pal, &mut state, en);

                                if let Some(ref err) = state.error {
                                    ui.add_space(8.0);
                                    ui.label(
                                        RichText::new(err)
                                            .color(pal.danger_text)
                                            .size(12.2),
                                    );
                                }

                                ui.add_space(14.0);
                                let readiness = setup_readiness_hint(
                                    state.mode,
                                    &state.new_passcode,
                                    &state.confirm_passcode,
                                    en,
                                );
                                let mut submit_clicked = false;
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    submit_clicked = render_submit_button(
                                        ui,
                                        pal,
                                        tr(en, "Lưu & Bật", "Save & Enable"),
                                        false,
                                        readiness,
                                    );
                                    if ui
                                        .button(tr(en, "Huỷ", "Cancel"))
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        close_modal = true;
                                    }
                                });

                                if submit_clicked || confirm_enter {
                                    match validate_setup_submit(
                                        state.mode,
                                        &state.new_passcode,
                                        &state.confirm_passcode,
                                        en,
                                    ) {
                                        Err((bad_step, msg)) => {
                                            state.error = Some(msg.to_string());
                                            state.focus_step = Some(bad_step);
                                        }
                                        Ok(()) => {
                                            match AppLockConfig::create_enabled(
                                                state.mode,
                                                &state.new_passcode,
                                            ) {
                                                Ok(mut cfg) => {
                                                    cfg.lock_on_sleep = state.lock_on_sleep;
                                                    cfg.idle_timeout_secs = state.idle_timeout_secs;
                                                    cfg.hide_notifications_when_locked =
                                                        state.hide_notifications_when_locked;
                                                    if let Err(err) = persist_app_lock_config(&cfg)
                                                    {
                                                        state.error = Some(if en {
                                                            format!(
                                                                "Failed to save app_lock.json: {err}"
                                                            )
                                                        } else {
                                                            format!(
                                                                "Không thể lưu app_lock.json: {err}"
                                                            )
                                                        });
                                                    } else {
                                                        self.app_lock_config = cfg;
                                                        set_idle_lock_timeout_secs(
                                                            self.app_lock_config.idle_timeout_secs,
                                                        );
                                                        self.app_lock_ui.corrupted_config = false;
                                                        self.app_lock_ui.reset_settings_drafts();
                                                        self.show_toast(tr(
                                                            en,
                                                            "Đã bật khoá bảo mật ứng dụng",
                                                            "App Lock enabled",
                                                        ));
                                                        enable_succeeded = true;
                                                    }
                                                }
                                                Err(err) => {
                                                    state.error = Some(if en {
                                                        format!("Failed to create passcode: {err}")
                                                    } else {
                                                        format!("Không thể tạo mã khoá: {err}")
                                                    });
                                                }
                                            }
                                        }
                                    }
                                }
                            });
                    });
            });

        ctx.move_to_top(card_resp.response.layer_id);

        if close_modal || enable_succeeded {
            ctx.data_mut(|d| {
                d.remove_temp::<AppLockSetupModalState>(Id::new(APP_LOCK_SETUP_STATE_KEY));
            });
            ctx.request_repaint();
        } else {
            if state.focus_step.is_some() {
                ctx.request_repaint();
            }
            save_ctx_temp(ctx, APP_LOCK_SETUP_STATE_KEY, state);
        }
    }

    /// Render the full-screen passcode lock gate blocking workspace and login panels.
    pub(super) fn render_lock_screen(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        let en = self.is_en();
        scrub_transient_ctx_state_except_unlock(ctx);
        let cmd_label = if cfg!(target_os = "macos") {
            "Cmd+L"
        } else {
            "Ctrl+L"
        };
        let now = crate::login::unix_now();
        let lockout_rem = clamp_and_persist_lockout(&mut self.app_lock_config, now);
        let mut submit_candidate: Option<String> = None;
        let mut show_unlock_passcode: bool = load_ctx_temp(ctx, APP_LOCK_UNLOCK_SHOW_KEY);

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(pal.bg_chat_canvas))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let avail = ui.available_size();
                        let card_w = (avail.x - 32.0).max(240.0).clamp(240.0, 380.0);
                        ui.vertical_centered(|ui| {
                            ui.add_space(((avail.y - 360.0) * 0.42).max(24.0));

                            egui::Frame::none()
                                .fill(pal.bg_elevated)
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .rounding(Rounding::same(14.0))
                                .inner_margin(Margin::symmetric(26.0, 24.0))
                                .show(ui, |ui| {
                                    ui.set_width(card_w);
                                    ui.vertical_centered(|ui| {
                                        let (badge_rect, _) = ui.allocate_exact_size(
                                            Vec2::splat(48.0),
                                            Sense::hover(),
                                        );
                                        ui.painter().circle_filled(
                                            badge_rect.center(),
                                            24.0,
                                            pal.primary.linear_multiply(0.14),
                                        );
                                        draw_lucide_icon(
                                            ui.painter(),
                                            badge_rect.center(),
                                            lucide::LOCK,
                                            22.0,
                                            pal.primary,
                                        );
                                        ui.add_space(10.0);

                                        ui.label(
                                            RichText::new(tr(
                                                en,
                                                "Ứng dụng đang khoá",
                                                "App is locked",
                                            ))
                                            .font(FontId::new(18.0, font_family_semibold()))
                                            .color(pal.text_primary),
                                        );
                                        ui.add_space(4.0);
                                        ui.label(
                                            RichText::new(if en {
                                                format!(
                                                    "Enter your passcode to continue ({cmd_label} to lock quickly)"
                                                )
                                            } else {
                                                format!(
                                                    "Nhập mã khoá để tiếp tục ({cmd_label} để khoá nhanh)"
                                                )
                                            })
                                            .color(pal.text_secondary)
                                            .size(12.3),
                                        );
                                        ui.add_space(16.0);

                                        if self.app_lock_ui.corrupted_config {
                                            egui::Frame::none()
                                                .fill(pal.danger.linear_multiply(0.10))
                                                .stroke(Stroke::new(1.0_f32, pal.danger_text))
                                                .rounding(Rounding::same(8.0))
                                                .inner_margin(Margin::symmetric(12.0, 10.0))
                                                .show(ui, |ui| {
                                                    ui.label(
                                                        RichText::new(tr(
                                                            en,
                                                            "Tệp cấu hình app_lock.json không đọc được hoặc đã bị hỏng. Vui lòng chọn \"Quên mã khoá? Đăng xuất\" bên dưới để đặt lại phiên đăng nhập.",
                                                            "Configuration file app_lock.json is unreadable or corrupted. Please choose \"Forgot passcode? Log out\" below to reset your session.",
                                                        ))
                                                        .color(pal.danger_text)
                                                        .size(12.2),
                                                    );
                                                });
                                            ui.add_space(12.0);
                                        } else if lockout_rem > 0 {
                                            ctx.request_repaint_after(Duration::from_millis(500));
                                            egui::Frame::none()
                                                .fill(pal.danger.linear_multiply(0.10))
                                                .stroke(Stroke::new(1.0_f32, pal.danger_text))
                                                .rounding(Rounding::same(8.0))
                                                .inner_margin(Margin::symmetric(12.0, 10.0))
                                                .show(ui, |ui| {
                                                    ui.label(
                                                        RichText::new(format_verify_error(
                                                            VerifyOutcome::LockedOut {
                                                                remaining_secs: lockout_rem,
                                                            },
                                                            en,
                                                        ))
                                                        .color(pal.danger_text)
                                                        .size(12.8)
                                                        .strong(),
                                                    );
                                                });
                                            ui.add_space(12.0);
                                            if self.app_lock_config.mode == PasscodeMode::Pin4 {
                                                render_pin4_lockout_boxes(ui, pal);
                                            } else {
                                                ui.add_enabled_ui(false, |ui| {
                                                    let mut disabled_buf = String::new();
                                                    let mut disabled_show = false;
                                                    let _ = render_passcode_field(
                                                        ui,
                                                        pal,
                                                        "app_lock_unlock_disabled",
                                                        &mut disabled_buf,
                                                        self.app_lock_config.mode,
                                                        tr(
                                                            en,
                                                            "Đang tạm khoá…",
                                                            "Temporarily locked…",
                                                        ),
                                                        &mut disabled_show,
                                                        false,
                                                        en,
                                                    );
                                                });
                                            }
                                            ui.add_space(12.0);
                                        } else {
                                            let req_focus = self.app_lock_ui.focus_requested;
                                            self.app_lock_ui.focus_requested = false;
                                            match self.app_lock_config.mode {
                                                PasscodeMode::Pin4 => {
                                                    let out = render_pin4_entry(
                                                        ui,
                                                        pal,
                                                        APP_LOCK_UNLOCK_PIN4_ID,
                                                        &mut self.app_lock_ui.unlock_input,
                                                        &mut show_unlock_passcode,
                                                        req_focus,
                                                        true,
                                                        en,
                                                    );
                                                    if out.toggle_clicked {
                                                        self.app_lock_ui.focus_requested = true;
                                                    }
                                                    if out.changed {
                                                        self.app_lock_ui.unlock_error = None;
                                                    }
                                                    match classify_pin4_submit(
                                                        &self.app_lock_ui.unlock_input,
                                                        out.enter_pressed,
                                                    ) {
                                                        Pin4SubmitAction::Submit => {
                                                            submit_candidate = Some(
                                                                self.app_lock_ui
                                                                    .unlock_input
                                                                    .clone(),
                                                            );
                                                        }
                                                        Pin4SubmitAction::Incomplete => {
                                                            self.app_lock_ui.unlock_error = Some(
                                                                tr(
                                                                    en,
                                                                    "Vui lòng nhập đủ 4 chữ số PIN",
                                                                    "Please enter all 4 PIN digits",
                                                                )
                                                                .to_string(),
                                                            );
                                                            self.app_lock_ui.focus_requested = true;
                                                            ctx.request_repaint();
                                                        }
                                                        Pin4SubmitAction::None => {
                                                            if out.enter_pressed {
                                                                self.app_lock_ui.focus_requested =
                                                                    true;
                                                            }
                                                        }
                                                    }
                                                }
                                                PasscodeMode::Custom => {
                                                    ui.with_layout(
                                                        Layout::top_down(Align::Min),
                                                        |ui| {
                                                            let out = render_labeled_passcode_input(
                                                                ui,
                                                                pal,
                                                                APP_LOCK_UNLOCK_CUSTOM_ID,
                                                                tr(
                                                                    en,
                                                                    "Mật khẩu mở khoá",
                                                                    "Unlock passcode",
                                                                ),
                                                                None,
                                                                &mut self.app_lock_ui.unlock_input,
                                                                PasscodeMode::Custom,
                                                                tr(
                                                                    en,
                                                                    "Nhập mật khẩu mở khoá",
                                                                    "Enter unlock passcode",
                                                                ),
                                                                &mut show_unlock_passcode,
                                                                req_focus,
                                                                en,
                                                            );
                                                            if out.toggle_clicked {
                                                                self.app_lock_ui.focus_requested =
                                                                    true;
                                                            }
                                                            if out.changed {
                                                                self.app_lock_ui.unlock_error = None;
                                                            }
                                                            ui.add_space(10.0);
                                                            let ready = !self
                                                                .app_lock_ui
                                                                .unlock_input
                                                                .is_empty();
                                                            let unlock_btn = egui::Button::new(
                                                                RichText::new(tr(
                                                                    en, "Mở khoá", "Unlock",
                                                                ))
                                                                .color(if ready {
                                                                    pal.primary_fg
                                                                } else {
                                                                    pal.text_secondary
                                                                })
                                                                .size(13.5)
                                                                .strong(),
                                                            )
                                                            .fill(if ready {
                                                                pal.primary
                                                            } else {
                                                                pal.bg_hover
                                                            })
                                                            .stroke(if ready {
                                                                Stroke::NONE
                                                            } else {
                                                                Stroke::new(1.0_f32, pal.border)
                                                            })
                                                            .rounding(Rounding::same(8.0))
                                                            .min_size(Vec2::new(
                                                                ui.available_width(),
                                                                36.0,
                                                            ));
                                                            let mut resp = ui
                                                                .add(unlock_btn)
                                                                .on_hover_cursor(
                                                                    CursorIcon::PointingHand,
                                                                );
                                                            if !ready {
                                                                resp = resp.on_hover_text(tr(
                                                                    en,
                                                                    "Nhập mật khẩu để mở khoá",
                                                                    "Enter passcode to unlock",
                                                                ));
                                                            }
                                                            let btn_clicked = resp.clicked();
                                                            if (out.enter_pressed || btn_clicked)
                                                                && ready
                                                            {
                                                                submit_candidate = Some(
                                                                    self.app_lock_ui
                                                                        .unlock_input
                                                                        .clone(),
                                                                );
                                                            } else if out.enter_pressed
                                                                || btn_clicked
                                                            {
                                                                if btn_clicked {
                                                                    self.app_lock_ui.unlock_error =
                                                                        Some(
                                                                            tr(
                                                                                en,
                                                                                "Vui lòng nhập mật khẩu",
                                                                                "Please enter your passcode",
                                                                            )
                                                                            .to_string(),
                                                                        );
                                                                }
                                                                self.app_lock_ui.focus_requested =
                                                                    true;
                                                            }
                                                        },
                                                    );
                                                }
                                            }
                                            if let Some(ref err) = self.app_lock_ui.unlock_error {
                                                ui.add_space(8.0);
                                                ui.label(
                                                    RichText::new(err)
                                                        .color(pal.danger_text)
                                                        .size(12.2),
                                                );
                                            }
                                            ui.add_space(12.0);
                                        }

                                        if let Some(is_ringing) = self
                                            .active_call
                                            .as_ref()
                                            .map(|c| c.is_incoming_ringing)
                                        {
                                            let (strip_txt, action_txt) = if is_ringing {
                                                (
                                                    tr(
                                                        en,
                                                        "📲 Cuộc gọi đến — mở khoá để xem & trả lời",
                                                        "📲 Incoming call — unlock to view & answer",
                                                    ),
                                                    tr(en, "Từ chối", "Decline"),
                                                )
                                            } else {
                                                (
                                                    tr(
                                                        en,
                                                        "📞 Cuộc gọi đang diễn ra",
                                                        "📞 Call in progress",
                                                    ),
                                                    tr(en, "Kết thúc", "End"),
                                                )
                                            };
                                            egui::Frame::none()
                                                .fill(pal.bg_chat_canvas)
                                                .stroke(Stroke::new(1.0_f32, pal.border))
                                                .rounding(Rounding::same(8.0))
                                                .inner_margin(Margin::symmetric(12.0, 9.0))
                                                .show(ui, |ui| {
                                                    ui.set_min_width(ui.available_width());
                                                    let mut call_action_clicked = false;
                                                    let make_call_btn = || {
                                                        egui::Button::new(
                                                            RichText::new(action_txt)
                                                                .color(pal.primary_fg)
                                                                .size(12.0)
                                                                .strong(),
                                                        )
                                                        .fill(pal.danger)
                                                        .rounding(Rounding::same(6.0))
                                                    };
                                                    if ui.available_width() < 320.0 {
                                                        ui.vertical(|ui| {
                                                            ui.add(
                                                                egui::Label::new(
                                                                    RichText::new(strip_txt)
                                                                        .color(pal.text_primary)
                                                                        .size(12.2),
                                                                )
                                                                .wrap(),
                                                            );
                                                            ui.add_space(6.0);
                                                            if ui
                                                                .add(make_call_btn())
                                                                .on_hover_cursor(
                                                                    CursorIcon::PointingHand,
                                                                )
                                                                .clicked()
                                                            {
                                                                call_action_clicked = true;
                                                            }
                                                        });
                                                    } else {
                                                        ui.with_layout(
                                                            Layout::right_to_left(Align::Center),
                                                            |ui| {
                                                                if ui
                                                                    .add(make_call_btn())
                                                                    .on_hover_cursor(
                                                                        CursorIcon::PointingHand,
                                                                    )
                                                                    .clicked()
                                                                {
                                                                    call_action_clicked = true;
                                                                }
                                                                ui.with_layout(
                                                                    Layout::left_to_right(
                                                                        Align::Center,
                                                                    ),
                                                                    |ui| {
                                                                        ui.add(
                                                                            egui::Label::new(
                                                                                RichText::new(
                                                                                    strip_txt,
                                                                                )
                                                                                .color(
                                                                                    pal.text_primary,
                                                                                )
                                                                                .size(12.2),
                                                                            )
                                                                            .wrap(),
                                                                        );
                                                                    },
                                                                );
                                                            },
                                                        );
                                                    }
                                                    if call_action_clicked {
                                                        if let Some(tx) = WORKER_TX.get() {
                                                            let cmd = if is_ringing {
                                                                WorkerCmd::AnswerCall {
                                                                    accept: false,
                                                                    cam_start_off: false,
                                                                }
                                                            } else {
                                                                WorkerCmd::EndCall
                                                            };
                                                            let _ = tx.send(cmd);
                                                        }
                                                        self.active_call = None;
                                                    }
                                                });
                                            ui.add_space(10.0);
                                        }

                                        let forgot_resp = ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(tr(
                                                        en,
                                                        "Quên mã khoá? Đăng xuất",
                                                        "Forgot passcode? Log out",
                                                    ))
                                                    .color(pal.link_text)
                                                    .size(12.2),
                                                )
                                                .frame(false),
                                            )
                                            .on_hover_cursor(CursorIcon::PointingHand);
                                        if forgot_resp.clicked() {
                                            self.app_lock_ui.confirm_forgot_open =
                                                !self.app_lock_ui.confirm_forgot_open;
                                        }

                                        if self.app_lock_ui.confirm_forgot_open {
                                            ui.add_space(8.0);
                                            egui::Frame::none()
                                                .fill(pal.bg_chat_canvas)
                                                .stroke(Stroke::new(1.0_f32, pal.border))
                                                .rounding(Rounding::same(8.0))
                                                .inner_margin(Margin::symmetric(12.0, 10.0))
                                                .show(ui, |ui| {
                                                    ui.label(
                                                        RichText::new(tr(
                                                            en,
                                                            "Thao tác này sẽ đăng xuất toàn bộ tài khoản đang lưu trên thiết bị để gỡ khoá. Lịch sử tin nhắn SQLite (accounts/*_history.db) vẫn được giữ nguyên.",
                                                            "This will log out all saved accounts on this device to remove App Lock. Local SQLite message history (accounts/*_history.db) will be preserved.",
                                                        ))
                                                        .color(pal.text_secondary)
                                                        .size(11.8),
                                                    );
                                                    ui.add_space(8.0);
                                                    ui.horizontal(|ui| {
                                                        let confirm_btn = egui::Button::new(
                                                            RichText::new(tr(
                                                                en,
                                                                "Xác nhận đăng xuất",
                                                                "Confirm log out",
                                                            ))
                                                            .color(pal.primary_fg)
                                                            .size(12.2)
                                                            .strong(),
                                                        )
                                                        .fill(pal.danger)
                                                        .rounding(Rounding::same(6.0));
                                                        if ui
                                                            .add(confirm_btn)
                                                            .on_hover_cursor(
                                                                CursorIcon::PointingHand,
                                                            )
                                                            .clicked()
                                                        {
                                                            if let Some(tx) = WORKER_TX.get() {
                                                                let _ = tx.send(
                                                                    WorkerCmd::ForgetLockAndSignOutAll,
                                                                );
                                                            }
                                                            self.app_lock_ui.confirm_forgot_open =
                                                                false;
                                                            self.status_msg = tr(
                                                                en,
                                                                "Đang đăng xuất toàn bộ tài khoản…",
                                                                "Logging out all accounts…",
                                                            )
                                                            .into();
                                                        }
                                                        if ui
                                                            .button(
                                                                RichText::new(tr(
                                                                    en, "Huỷ", "Cancel",
                                                                ))
                                                                .color(pal.text_primary)
                                                                .size(12.2),
                                                            )
                                                            .on_hover_cursor(
                                                                CursorIcon::PointingHand,
                                                            )
                                                            .clicked()
                                                        {
                                                            self.app_lock_ui.confirm_forgot_open =
                                                                false;
                                                        }
                                                    });
                                                });
                                        }
                                    });
                                });
                            ui.add_space(24.0);
                        });
                    });
            });

        if let Some(candidate) = submit_candidate {
            let outcome = self.app_lock_config.verify_attempt(&candidate, now);
            let _ = persist_app_lock_config(&self.app_lock_config);
            self.app_lock_ui.unlock_input.clear();
            match outcome {
                VerifyOutcome::Unlocked => {
                    self.app_locked = false;
                    self.app_lock_ui.unlock_error = None;
                    self.app_lock_ui.corrupted_config = false;
                    self.app_lock_ui.confirm_forgot_open = false;
                    self.app_lock_ui.focus_requested = false;
                    self.app_lock_ui.last_activity_ui_time = ctx.input(|i| i.time);
                    show_unlock_passcode = false;
                    ctx.request_repaint();
                }
                VerifyOutcome::Wrong { .. } | VerifyOutcome::LockedOut { .. } => {
                    self.app_lock_ui.unlock_error = Some(format_verify_error(outcome, en));
                    self.app_lock_ui.focus_requested = true;
                    ctx.request_repaint();
                }
            }
        }

        save_ctx_temp(ctx, APP_LOCK_UNLOCK_SHOW_KEY, show_unlock_passcode);
    }

    /// Render the Settings -> Privacy `Khoá bảo mật (App Lock)` card; returns `true` when `Khoá ngay` is clicked.
    pub(super) fn render_privacy_app_lock_section(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) -> bool {
        let en = self.is_en();
        let mut lock_now_requested = false;
        let quick_lock_shortcut = if cfg!(target_os = "macos") {
            "Cmd+L"
        } else {
            "Ctrl+L"
        };

        let mut form_ui: AppLockSettingsFormUi = load_ctx_temp(ctx, APP_LOCK_SETTINGS_UI_KEY);
        if self.app_lock_ui.settings_action != form_ui.last_action {
            form_ui = AppLockSettingsFormUi {
                last_action: self.app_lock_ui.settings_action,
                show_passcode: false,
                focus_step: if self.app_lock_ui.settings_action != AppLockSettingsAction::Idle {
                    Some(0)
                } else {
                    None
                },
                last_focused_step: if self.app_lock_ui.settings_action != AppLockSettingsAction::Idle
                {
                    Some(0)
                } else {
                    None
                },
            };
        }

        ui.add_space(4.0);
        ui.label(
            RichText::new(tr(en, "Khoá bảo mật (App Lock)", "App Lock"))
                .color(pal.text_primary)
                .size(13.5)
                .strong(),
        );
        ui.add_space(6.0);

        let secondary_fill = if pal.is_dark {
            pal.bg_hover
        } else {
            Color32::from_rgb(241, 245, 249)
        };

        egui::Frame::none()
            .fill(pal.bg_elevated)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .rounding(Rounding::same(10.0))
            .inner_margin(Margin::symmetric(14.0, 12.0))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());

                if !self.app_lock_config.enabled {
                    if self.app_lock_ui.settings_action != AppLockSettingsAction::Enabling {
                        ui.label(
                            RichText::new(tr(
                                en,
                                "Bảo vệ ứng dụng bằng mã PIN 4 số hoặc mật khẩu khi khởi động, máy ngủ, hoặc không thao tác.",
                                "Protect the app with a 4-digit PIN or passcode on startup, sleep, or when idle.",
                            ))
                            .color(pal.text_secondary)
                            .size(12.2),
                        );
                        ui.add_space(10.0);
                        let enable_btn = egui::Button::new(
                            RichText::new(tr(en, "Bật khoá bảo mật", "Enable App Lock"))
                                .color(pal.primary_fg)
                                .size(12.5)
                                .strong(),
                        )
                        .fill(pal.primary)
                        .stroke(Stroke::NONE)
                        .rounding(Rounding::same(7.0))
                        .min_size(Vec2::new(0.0, 30.0));
                        if ui
                            .add(enable_btn)
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.open_app_lock_setup_modal(ctx);
                        }
                    } else {
                        if render_segmented_mode_selector(
                            ui,
                            pal,
                            tr(en, "Loại mã khoá", "Passcode type"),
                            &mut self.app_lock_ui.draft_mode,
                            en,
                        ) {
                            self.app_lock_ui.draft_new.clear();
                            self.app_lock_ui.draft_confirm.clear();
                            self.app_lock_ui.settings_error = None;
                            form_ui.focus_step = Some(0);
                            form_ui.last_focused_step = Some(0);
                        }
                        ui.add_space(10.0);
                        let (fields_changed, confirm_enter) = render_new_and_confirm_fields(
                            ui,
                            pal,
                            APP_LOCK_ENABLE_NEW_ID,
                            APP_LOCK_ENABLE_CONFIRM_ID,
                            self.app_lock_ui.draft_mode,
                            &mut self.app_lock_ui.draft_new,
                            &mut self.app_lock_ui.draft_confirm,
                            &mut form_ui.show_passcode,
                            &mut form_ui.focus_step,
                            &mut form_ui.last_focused_step,
                            0,
                            1,
                            en,
                        );
                        if fields_changed {
                            self.app_lock_ui.settings_error = None;
                        }

                        render_settings_panel_error(
                            ui,
                            ctx,
                            pal,
                            &mut self.app_lock_config,
                            &mut self.app_lock_ui.settings_error,
                            en,
                        );
                        ui.add_space(10.0);
                        let readiness = setup_readiness_hint(
                            self.app_lock_ui.draft_mode,
                            &self.app_lock_ui.draft_new,
                            &self.app_lock_ui.draft_confirm,
                            en,
                        );
                        ui.horizontal(|ui| {
                            let clicked = render_submit_button(
                                ui,
                                pal,
                                tr(en, "Lưu & Bật", "Save & Enable"),
                                false,
                                readiness,
                            );
                            if clicked || confirm_enter {
                                match validate_setup_submit(
                                    self.app_lock_ui.draft_mode,
                                    &self.app_lock_ui.draft_new,
                                    &self.app_lock_ui.draft_confirm,
                                    en,
                                ) {
                                    Err((bad_step, msg)) => {
                                        self.app_lock_ui.settings_error = Some(msg.to_string());
                                        form_ui.focus_step = Some(bad_step);
                                    }
                                    Ok(()) => match AppLockConfig::create_enabled(
                                        self.app_lock_ui.draft_mode,
                                        &self.app_lock_ui.draft_new,
                                    ) {
                                        Ok(cfg) => {
                                            if let Err(err) = persist_app_lock_config(&cfg) {
                                                self.app_lock_ui.settings_error = Some(if en {
                                                    format!("Failed to save app_lock.json: {err}")
                                                } else {
                                                    format!("Không thể lưu app_lock.json: {err}")
                                                });
                                            } else {
                                                self.app_lock_config = cfg;
                                                set_idle_lock_timeout_secs(
                                                    self.app_lock_config.idle_timeout_secs,
                                                );
                                                self.app_lock_ui.corrupted_config = false;
                                                self.app_lock_ui.reset_settings_drafts();
                                                form_ui = AppLockSettingsFormUi::default();
                                                self.show_toast(tr(
                                                    en,
                                                    "Đã bật khoá bảo mật ứng dụng",
                                                    "App Lock enabled",
                                                ));
                                            }
                                        }
                                        Err(err) => {
                                            self.app_lock_ui.settings_error = Some(if en {
                                                format!("Failed to create passcode: {err}")
                                            } else {
                                                format!("Không thể tạo mã khoá: {err}")
                                            });
                                        }
                                    },
                                }
                            }
                            let cancel_btn = egui::Button::new(
                                RichText::new(tr(en, "Huỷ", "Cancel"))
                                    .size(12.5)
                                    .color(pal.text_primary),
                            )
                            .fill(secondary_fill)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .rounding(Rounding::same(7.0))
                            .min_size(Vec2::new(0.0, 30.0));
                            if ui
                                .add(cancel_btn)
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.app_lock_ui.reset_settings_drafts();
                                form_ui = AppLockSettingsFormUi::default();
                            }
                        });
                    }
                } else {
                    let mode_label = match self.app_lock_config.mode {
                        PasscodeMode::Pin4 => {
                            tr(en, "Đang bật · PIN 4 số", "Enabled · 4-digit PIN")
                        }
                        PasscodeMode::Custom => tr(
                            en,
                            "Đang bật · Mật khẩu tuỳ chỉnh",
                            "Enabled · Custom passcode",
                        ),
                    };
                    ui.horizontal_wrapped(|ui| {
                        let (dot_r, _) =
                            ui.allocate_exact_size(Vec2::new(16.0, 16.0), Sense::hover());
                        draw_lucide_icon(
                            ui.painter(),
                            dot_r.center(),
                            lucide::SHIELD_CHECK,
                            14.0,
                            pal.accent_online,
                        );
                        ui.label(
                            RichText::new(mode_label)
                                .color(pal.accent_online)
                                .size(12.8)
                                .strong(),
                        );
                    });
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        let lock_btn = egui::Button::new(
                            RichText::new(if en {
                                format!("Lock now ({quick_lock_shortcut})")
                            } else {
                                format!("Khoá ngay ({quick_lock_shortcut})")
                            })
                            .color(pal.primary_fg)
                            .size(12.5)
                            .strong(),
                        )
                        .fill(pal.primary)
                        .stroke(Stroke::NONE)
                        .rounding(Rounding::same(7.0))
                        .min_size(Vec2::new(0.0, 30.0));
                        if ui
                            .add(lock_btn)
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            lock_now_requested = true;
                        }

                        let changing_active =
                            self.app_lock_ui.settings_action == AppLockSettingsAction::Changing;
                        let change_btn = egui::Button::new(
                            RichText::new(tr(en, "Đổi mã khoá", "Change passcode"))
                                .size(12.5)
                                .color(if changing_active {
                                    pal.primary_hover
                                } else {
                                    pal.text_primary
                                }),
                        )
                        .fill(if changing_active {
                            pal.bg_selected
                        } else {
                            secondary_fill
                        })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if changing_active { pal.primary } else { pal.border },
                        ))
                        .rounding(Rounding::same(7.0))
                        .min_size(Vec2::new(0.0, 30.0));
                        if ui
                            .add(change_btn)
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.app_lock_ui.reset_settings_drafts();
                            self.app_lock_ui.draft_mode = self.app_lock_config.mode;
                            self.app_lock_ui.settings_action = AppLockSettingsAction::Changing;
                            form_ui = AppLockSettingsFormUi {
                                last_action: AppLockSettingsAction::Changing,
                                show_passcode: false,
                                focus_step: Some(0),
                                last_focused_step: Some(0),
                            };
                        }

                        let disabling_active =
                            self.app_lock_ui.settings_action == AppLockSettingsAction::Disabling;
                        let disable_btn = egui::Button::new(
                            RichText::new(tr(en, "Tắt khoá bảo mật", "Disable App Lock"))
                                .size(12.5)
                                .color(if disabling_active {
                                    pal.danger_text
                                } else {
                                    pal.text_primary
                                }),
                        )
                        .fill(if disabling_active {
                            pal.soft_tint(pal.danger)
                        } else {
                            secondary_fill
                        })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if disabling_active {
                                pal.soft_stroke(pal.danger)
                            } else {
                                pal.border
                            },
                        ))
                        .rounding(Rounding::same(7.0))
                        .min_size(Vec2::new(0.0, 30.0));
                        if ui
                            .add(disable_btn)
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.app_lock_ui.reset_settings_drafts();
                            self.app_lock_ui.settings_action = AppLockSettingsAction::Disabling;
                            form_ui = AppLockSettingsFormUi {
                                last_action: AppLockSettingsAction::Disabling,
                                show_passcode: false,
                                focus_step: Some(0),
                                last_focused_step: Some(0),
                            };
                        }
                    });

                    if self.app_lock_ui.settings_action == AppLockSettingsAction::Changing {
                        ui.add_space(10.0);
                        ui.separator();
                        ui.add_space(10.0);

                        let cur_status = evaluate_current_field_status(
                            self.app_lock_config.mode,
                            &self.app_lock_ui.draft_current,
                            en,
                        );
                        let req_cur = form_ui.focus_step.take_if(|s| *s == 0).is_some();
                        let cur_hint = match self.app_lock_config.mode {
                            PasscodeMode::Pin4 => {
                                tr(en, "Nhập 4 chữ số PIN hiện tại", "Enter current 4-digit PIN")
                            }
                            PasscodeMode::Custom => {
                                tr(en, "Nhập mật khẩu hiện tại", "Enter current passcode")
                            }
                        };
                        let cur_out = render_labeled_passcode_input(
                            ui,
                            pal,
                            APP_LOCK_CHANGE_CURRENT_ID,
                            tr(en, "Mã khoá hiện tại", "Current passcode"),
                            Some(&cur_status),
                            &mut self.app_lock_ui.draft_current,
                            self.app_lock_config.mode,
                            cur_hint,
                            &mut form_ui.show_passcode,
                            req_cur,
                            en,
                        );
                        track_and_advance_focus(
                            0,
                            cur_out,
                            &mut form_ui.focus_step,
                            &mut form_ui.last_focused_step,
                            Some(1),
                            None,
                        );
                        if cur_out.changed {
                            self.app_lock_ui.settings_error = None;
                        }

                        ui.add_space(10.0);
                        if render_segmented_mode_selector(
                            ui,
                            pal,
                            tr(en, "Loại mã khoá mới", "New passcode type"),
                            &mut self.app_lock_ui.draft_mode,
                            en,
                        ) {
                            self.app_lock_ui.draft_new.clear();
                            self.app_lock_ui.draft_confirm.clear();
                            self.app_lock_ui.settings_error = None;
                            form_ui.focus_step = Some(1);
                            form_ui.last_focused_step = Some(1);
                        }

                        ui.add_space(10.0);
                        let (fields_changed, confirm_enter) = render_new_and_confirm_fields(
                            ui,
                            pal,
                            APP_LOCK_CHANGE_NEW_ID,
                            APP_LOCK_CHANGE_CONFIRM_ID,
                            self.app_lock_ui.draft_mode,
                            &mut self.app_lock_ui.draft_new,
                            &mut self.app_lock_ui.draft_confirm,
                            &mut form_ui.show_passcode,
                            &mut form_ui.focus_step,
                            &mut form_ui.last_focused_step,
                            1,
                            2,
                            en,
                        );
                        if fields_changed {
                            self.app_lock_ui.settings_error = None;
                        }

                        render_settings_panel_error(
                            ui,
                            ctx,
                            pal,
                            &mut self.app_lock_config,
                            &mut self.app_lock_ui.settings_error,
                            en,
                        );
                        ui.add_space(10.0);
                        let readiness = change_readiness_hint(
                            self.app_lock_config.mode,
                            &self.app_lock_ui.draft_current,
                            self.app_lock_ui.draft_mode,
                            &self.app_lock_ui.draft_new,
                            &self.app_lock_ui.draft_confirm,
                            en,
                        );
                        ui.horizontal(|ui| {
                            let clicked = render_submit_button(
                                ui,
                                pal,
                                tr(en, "Xác nhận đổi mã", "Confirm change"),
                                false,
                                readiness,
                            );
                            if clicked || confirm_enter {
                                match validate_change_submit(
                                    self.app_lock_config.mode,
                                    &self.app_lock_ui.draft_current,
                                    self.app_lock_ui.draft_mode,
                                    &self.app_lock_ui.draft_new,
                                    &self.app_lock_ui.draft_confirm,
                                    en,
                                ) {
                                    Err((bad_step, msg)) => {
                                        self.app_lock_ui.settings_error = Some(msg.to_string());
                                        form_ui.focus_step = Some(bad_step);
                                    }
                                    Ok(()) => {
                                        let now = crate::login::unix_now();
                                        let mut next_cfg = self.app_lock_config.clone();
                                        let res = next_cfg.change_passcode(
                                            &self.app_lock_ui.draft_current,
                                            self.app_lock_ui.draft_mode,
                                            &self.app_lock_ui.draft_new,
                                            now,
                                        );
                                        match res {
                                            Ok(ChangePasscodeOutcome::Changed) => {
                                                if let Err(err) = persist_app_lock_config(&next_cfg)
                                                {
                                                    self.app_lock_ui.settings_error =
                                                        Some(if en {
                                                            format!(
                                                                "Failed to save app_lock.json: {err}"
                                                            )
                                                        } else {
                                                            format!(
                                                                "Không thể lưu app_lock.json: {err}"
                                                            )
                                                        });
                                                } else {
                                                    self.app_lock_config = next_cfg;
                                                    self.app_lock_ui.reset_settings_drafts();
                                                    form_ui = AppLockSettingsFormUi::default();
                                                    self.show_toast(tr(
                                                        en,
                                                        "Đã đổi mã khoá ứng dụng",
                                                        "App Lock passcode updated",
                                                    ));
                                                }
                                            }
                                            Ok(ChangePasscodeOutcome::InvalidNew(msg)) => {
                                                self.app_lock_ui.settings_error = Some(
                                                    localize_passcode_validation_msg(
                                                        self.app_lock_ui.draft_mode,
                                                        msg,
                                                        en,
                                                    )
                                                    .to_string(),
                                                );
                                                form_ui.focus_step = Some(1);
                                            }
                                            Ok(ChangePasscodeOutcome::VerifyFailed(outcome)) => {
                                                self.app_lock_config = next_cfg;
                                                let _ =
                                                    persist_app_lock_config(&self.app_lock_config);
                                                self.app_lock_ui.draft_current.clear();
                                                self.app_lock_ui.settings_error =
                                                    Some(format_verify_error(outcome, en));
                                                form_ui.focus_step = Some(0);
                                                if clamp_and_persist_lockout(
                                                    &mut self.app_lock_config,
                                                    now,
                                                ) > 0
                                                {
                                                    ctx.request_repaint_after(
                                                        Duration::from_millis(500),
                                                    );
                                                }
                                                ctx.request_repaint();
                                            }
                                            Err(err) => {
                                                self.app_lock_ui.settings_error = Some(if en {
                                                    format!("Failed to change passcode: {err}")
                                                } else {
                                                    format!("Không thể đổi mã khoá: {err}")
                                                });
                                            }
                                        }
                                    }
                                }
                            }
                            if ui
                                .button(tr(en, "Huỷ", "Cancel"))
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.app_lock_ui.reset_settings_drafts();
                                form_ui = AppLockSettingsFormUi::default();
                            }
                        });
                    } else if self.app_lock_ui.settings_action == AppLockSettingsAction::Disabling
                    {
                        ui.add_space(10.0);
                        ui.separator();
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new(tr(
                                en,
                                "Nhập mã khoá hiện tại để tắt Khoá bảo mật.",
                                "Enter your current passcode to disable App Lock.",
                            ))
                            .color(pal.text_secondary)
                            .size(12.2),
                        );
                        ui.add_space(8.0);
                        let cur_status = evaluate_current_field_status(
                            self.app_lock_config.mode,
                            &self.app_lock_ui.draft_current,
                            en,
                        );
                        let req_cur = form_ui.focus_step.take_if(|s| *s == 0).is_some();
                        let cur_hint = match self.app_lock_config.mode {
                            PasscodeMode::Pin4 => {
                                tr(en, "Nhập 4 chữ số PIN hiện tại", "Enter current 4-digit PIN")
                            }
                            PasscodeMode::Custom => {
                                tr(en, "Nhập mật khẩu hiện tại", "Enter current passcode")
                            }
                        };
                        let cur_out = render_labeled_passcode_input(
                            ui,
                            pal,
                            APP_LOCK_DISABLE_CURRENT_ID,
                            tr(en, "Mã khoá hiện tại", "Current passcode"),
                            Some(&cur_status),
                            &mut self.app_lock_ui.draft_current,
                            self.app_lock_config.mode,
                            cur_hint,
                            &mut form_ui.show_passcode,
                            req_cur,
                            en,
                        );
                        track_and_advance_focus(
                            0,
                            cur_out,
                            &mut form_ui.focus_step,
                            &mut form_ui.last_focused_step,
                            None,
                            None,
                        );
                        if cur_out.changed {
                            self.app_lock_ui.settings_error = None;
                        }

                        render_settings_panel_error(
                            ui,
                            ctx,
                            pal,
                            &mut self.app_lock_config,
                            &mut self.app_lock_ui.settings_error,
                            en,
                        );
                        ui.add_space(10.0);
                        let readiness = disable_readiness_hint(
                            self.app_lock_config.mode,
                            &self.app_lock_ui.draft_current,
                            en,
                        );
                        ui.horizontal(|ui| {
                            let clicked = render_submit_button(
                                ui,
                                pal,
                                tr(en, "Xác nhận tắt", "Confirm disable"),
                                true,
                                readiness,
                            );
                            if clicked || cur_out.enter_pressed {
                                if let Err(msg) = validate_disable_submit(
                                    self.app_lock_config.mode,
                                    &self.app_lock_ui.draft_current,
                                    en,
                                ) {
                                    self.app_lock_ui.settings_error = Some(msg.to_string());
                                    form_ui.focus_step = Some(0);
                                } else {
                                    let now = crate::login::unix_now();
                                    let mut next_cfg = self.app_lock_config.clone();
                                    let outcome = next_cfg
                                        .verify_attempt(&self.app_lock_ui.draft_current, now);
                                    self.app_lock_ui.draft_current.clear();
                                    match outcome {
                                        VerifyOutcome::Unlocked => {
                                            if let Err(err) = AppLockConfig::remove_default() {
                                                crate::logger::log_error(
                                                    "app_lock",
                                                    &err.to_string(),
                                                );
                                                self.app_lock_ui.settings_error = Some(if en {
                                                    format!(
                                                        "Failed to remove app_lock.json: {err}"
                                                    )
                                                } else {
                                                    format!("Không thể xoá app_lock.json: {err}")
                                                });
                                            } else {
                                                self.app_lock_config = AppLockConfig::default();
                                                set_idle_lock_timeout_secs(0);
                                                self.app_lock_ui.corrupted_config = false;
                                                self.app_lock_ui.reset_settings_drafts();
                                                form_ui = AppLockSettingsFormUi::default();
                                                self.show_toast(tr(
                                                    en,
                                                    "Đã tắt khoá bảo mật",
                                                    "App Lock disabled",
                                                ));
                                            }
                                        }
                                        VerifyOutcome::Wrong { .. }
                                        | VerifyOutcome::LockedOut { .. } => {
                                            self.app_lock_config = next_cfg;
                                            let _ = persist_app_lock_config(&self.app_lock_config);
                                            self.app_lock_ui.settings_error =
                                                Some(format_verify_error(outcome, en));
                                            form_ui.focus_step = Some(0);
                                            if clamp_and_persist_lockout(
                                                &mut self.app_lock_config,
                                                now,
                                            ) > 0
                                            {
                                                ctx.request_repaint_after(Duration::from_millis(
                                                    500,
                                                ));
                                            }
                                            ctx.request_repaint();
                                        }
                                    }
                                }
                            }
                            if ui
                                .button(tr(en, "Huỷ", "Cancel"))
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.app_lock_ui.reset_settings_drafts();
                                form_ui = AppLockSettingsFormUi::default();
                            }
                        });
                    }

                    if self.app_lock_config.enabled {
                        ui.add_space(10.0);
                        ui.separator();
                        ui.add_space(8.0);
                        let mut prefs_changed = false;

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(tr(
                                    en,
                                    "Tự khoá khi máy ngủ (sleep)",
                                    "Auto-lock when computer sleeps",
                                ))
                                .color(pal.text_primary)
                                .size(13.0),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if render_toggle_switch(
                                    ui,
                                    &mut self.app_lock_config.lock_on_sleep,
                                    pal,
                                )
                                .changed()
                                {
                                    prefs_changed = true;
                                }
                            });
                        });
                        ui.add_space(8.0);

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(tr(
                                    en,
                                    "Tự khoá khi không thao tác",
                                    "Auto-lock when idle",
                                ))
                                .color(pal.text_primary)
                                .size(13.0),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let prev_idle = self.app_lock_config.idle_timeout_secs;
                                egui::ComboBox::from_id_salt("app_lock_idle_timeout_combo")
                                    .selected_text(idle_timeout_label_i18n(prev_idle, en))
                                    .width(130.0)
                                    .show_ui(ui, |ui| {
                                        for &preset in &IDLE_PRESETS_SECS {
                                            ui.selectable_value(
                                                &mut self.app_lock_config.idle_timeout_secs,
                                                preset,
                                                idle_timeout_label_i18n(preset, en),
                                            );
                                        }
                                    });
                                if self.app_lock_config.idle_timeout_secs != prev_idle {
                                    prefs_changed = true;
                                }
                            });
                        });
                        ui.add_space(8.0);

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(tr(
                                    en,
                                    "Ẩn nội dung thông báo khi đang khoá",
                                    "Hide notification content while locked",
                                ))
                                .color(pal.text_primary)
                                .size(13.0),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if render_toggle_switch(
                                    ui,
                                    &mut self.app_lock_config.hide_notifications_when_locked,
                                    pal,
                                )
                                .changed()
                                {
                                    prefs_changed = true;
                                }
                            });
                        });

                        if prefs_changed {
                            let _ = persist_app_lock_config(&self.app_lock_config);
                            set_idle_lock_timeout_secs(self.app_lock_config.idle_timeout_secs);
                        }
                    }
                }
            });

        if self.app_lock_ui.settings_action == AppLockSettingsAction::Idle {
            ctx.data_mut(|d| {
                d.remove_temp::<AppLockSettingsFormUi>(Id::new(APP_LOCK_SETTINGS_UI_KEY));
            });
        } else {
            if form_ui.focus_step.is_some() {
                ctx.request_repaint();
            }
            save_ctx_temp(ctx, APP_LOCK_SETTINGS_UI_KEY, form_ui);
        }

        ui.add_space(14.0);
        lock_now_requested
    }
}

/// Scrub quick-setup and settings drafts when the lock screen renders without disturbing unlock reveal toggle.
fn scrub_transient_ctx_state_except_unlock(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        d.remove_temp::<AppLockSetupModalState>(Id::new(APP_LOCK_SETUP_STATE_KEY));
        d.remove_temp::<AppLockSettingsFormUi>(Id::new(APP_LOCK_SETTINGS_UI_KEY));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_lock::LOCKOUT_SECS;

    #[test]
    fn resolve_settings_error_text_clamps_backward_clock_jump_and_clears_after_cooldown() {
        let initial_now = 1_700_000_000_i64;
        let mut cfg = AppLockConfig {
            lockout_until_unix: initial_now + LOCKOUT_SECS,
            ..Default::default()
        };
        let mut settings_error = None;

        let jumped_now = initial_now - 3_600;
        let (msg, active) =
            resolve_settings_error_text(&mut cfg, &mut settings_error, jumped_now, false).unwrap();
        assert!(active);
        assert_eq!(cfg.lockout_until_unix, jumped_now + LOCKOUT_SECS);
        assert!(msg.contains(&LOCKOUT_SECS.to_string()));

        let (_, still_active) = resolve_settings_error_text(
            &mut cfg,
            &mut settings_error,
            jumped_now + LOCKOUT_SECS - 1,
            false,
        )
        .unwrap();
        assert!(still_active);

        let expired = resolve_settings_error_text(
            &mut cfg,
            &mut settings_error,
            jumped_now + LOCKOUT_SECS,
            false,
        );
        assert!(expired.is_none());
        assert!(settings_error.is_none());
    }

    #[test]
    fn app_lock_i18n_helpers_preserve_vi_default_and_translate_english() {
        assert_eq!(idle_timeout_label(0), "Tắt");
        assert_eq!(idle_timeout_label(300), "5 phút");
        assert_eq!(idle_timeout_label_i18n(0, false), "Tắt");
        assert_eq!(idle_timeout_label_i18n(0, true), "Off");
        assert_eq!(idle_timeout_label_i18n(300, true), "5 min");
        assert_eq!(idle_timeout_label_i18n(900, true), "15 min");
        assert_eq!(idle_timeout_label_i18n(1800, true), "30 min");
        assert_eq!(idle_timeout_label_i18n(42, true), "Custom");

        assert_eq!(
            evaluate_new_field_status(PasscodeMode::Pin4, "", false).text,
            "0/4 chữ số"
        );
        assert_eq!(
            evaluate_new_field_status(PasscodeMode::Pin4, "", true).text,
            "0/4 digits"
        );
        assert!(evaluate_new_field_status(PasscodeMode::Pin4, "1234", true)
            .text
            .contains("4 digits ready"));
        assert_eq!(
            format_verify_error(VerifyOutcome::Wrong { remaining_attempts: 1 }, true),
            "Incorrect passcode (1 attempt left)"
        );
        assert_eq!(
            format_verify_error(VerifyOutcome::Wrong { remaining_attempts: 3 }, true),
            "Incorrect passcode (3 attempts left)"
        );
        assert_eq!(
            quick_defaults_summary(true, 300, false, true),
            "Sleep: On · Idle: 5 min · Notifications: Shown"
        );

        let now = 1_700_000_000_i64;
        let mut cfg = AppLockConfig {
            lockout_until_unix: now + LOCKOUT_SECS,
            ..Default::default()
        };
        let mut err = None;
        let (msg, active) = resolve_settings_error_text(&mut cfg, &mut err, now, true).unwrap();
        assert!(active);
        assert!(msg.starts_with("Too many incorrect attempts"));
        assert!(resolve_settings_error_text(&mut cfg, &mut err, now + LOCKOUT_SECS, false).is_none());
        assert!(err.is_none());
    }
}

use eframe::egui::Vec2;
use std::collections::{HashMap, HashSet};
use zalo_rust::chat::{FriendshipStatus, SidebarMember, SidebarPresentation, Thread};
use zalo_rust::gui::compose_state::{
    classify_invites_panel_state, filter_and_sort_contact_threads, is_confirmed_friend_thread,
    resolve_group_call_participants, should_submit_password_on_enter,
    validate_password_login_inputs, ContactsPresenceFilter, ContactsSortOrder, InvitesPanelState,
    PasswordLoginStatus, QrUiState,
};
use zalo_rust::gui::layout::{compute_settings_modal_metrics, compute_social_rail_width};

fn make_thread(id: &str, name: &str, is_group: bool, ts: i64) -> Thread {
    Thread {
        id: id.to_string(),
        name: name.to_string(),
        is_group,
        presentation: SidebarPresentation {
            last_message_ts: ts,
            ..Default::default()
        },
        ..Default::default()
    }
}

#[test]
fn contacts_friends_filter_excludes_strangers_and_sorts_accurately() {
    let friend1 = make_thread("101", "Ánh Nguyễn", false, 1_700_000_010);
    let friend2 = make_thread("102", "Bình Trần", false, 1_700_000_050);
    let stranger = make_thread("201", "Người lạ", false, 1_700_000_090);
    let pending = make_thread("202", "Đang chờ kết bạn", false, 1_700_000_095);
    let mut oa = make_thread("301", "Zalo OA", false, 1_700_000_100);
    oa.presentation.is_oa = Some(true);
    let mut cloud = make_thread("cloud1", "Cloud của tôi", false, 1_700_000_110);
    cloud.presentation.is_cloud = true;
    let self_t = make_thread("999", "Me", false, 1_700_000_120);
    let group1 = make_thread("g1", "Nhóm Dev, QA", true, 1_700_000_030);

    let threads = vec![
        friend1.clone(),
        friend2.clone(),
        stranger.clone(),
        pending.clone(),
        oa.clone(),
        cloud.clone(),
        self_t.clone(),
        group1.clone(),
    ];

    let mut friend_ids = HashSet::new();
    friend_ids.insert("101".to_string());
    let mut status_map = HashMap::new();
    status_map.insert("102".to_string(), FriendshipStatus::Friend);
    status_map.insert("201".to_string(), FriendshipStatus::Stranger);
    status_map.insert("202".to_string(), FriendshipStatus::OutgoingPending);

    assert!(is_confirmed_friend_thread(
        &friend1,
        &friend_ids,
        "999",
        &status_map,
        "cloud1"
    ));
    assert!(is_confirmed_friend_thread(
        &friend2,
        &friend_ids,
        "999",
        &status_map,
        "cloud1"
    ));
    assert!(!is_confirmed_friend_thread(
        &stranger,
        &friend_ids,
        "999",
        &status_map,
        "cloud1"
    ));
    assert!(!is_confirmed_friend_thread(
        &pending,
        &friend_ids,
        "999",
        &status_map,
        "cloud1"
    ));
    assert!(!is_confirmed_friend_thread(
        &oa,
        &friend_ids,
        "999",
        &status_map,
        "cloud1"
    ));
    assert!(!is_confirmed_friend_thread(
        &cloud,
        &friend_ids,
        "999",
        &status_map,
        "cloud1"
    ));
    assert!(!is_confirmed_friend_thread(
        &self_t,
        &friend_ids,
        "999",
        &status_map,
        "cloud1"
    ));

    let mut online_map = HashMap::new();
    online_map.insert("101".to_string(), (true, "Online".to_string()));
    let mut unread_map = HashMap::new();
    unread_map.insert("102".to_string(), 3usize);

    let asc = filter_and_sort_contact_threads(
        &threads,
        false,
        &friend_ids,
        "999",
        &status_map,
        "cloud1",
        &online_map,
        &unread_map,
        "",
        ContactsSortOrder::NameAsc,
        ContactsPresenceFilter::All,
    );
    let asc_ids: Vec<&str> = asc.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(asc_ids, vec!["101", "102"]);

    let desc = filter_and_sort_contact_threads(
        &threads,
        false,
        &friend_ids,
        "999",
        &status_map,
        "cloud1",
        &online_map,
        &unread_map,
        "",
        ContactsSortOrder::NameDesc,
        ContactsPresenceFilter::All,
    );
    assert_eq!(
        desc.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        vec!["102", "101"]
    );

    let recent = filter_and_sort_contact_threads(
        &threads,
        false,
        &friend_ids,
        "999",
        &status_map,
        "cloud1",
        &online_map,
        &unread_map,
        "",
        ContactsSortOrder::RecentActivity,
        ContactsPresenceFilter::All,
    );
    assert_eq!(
        recent.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        vec!["102", "101"]
    );

    let online_only = filter_and_sort_contact_threads(
        &threads,
        false,
        &friend_ids,
        "999",
        &status_map,
        "cloud1",
        &online_map,
        &unread_map,
        "",
        ContactsSortOrder::NameAsc,
        ContactsPresenceFilter::OnlineOnly,
    );
    assert_eq!(
        online_only.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        vec!["101"]
    );

    let unread_only = filter_and_sort_contact_threads(
        &threads,
        false,
        &friend_ids,
        "999",
        &status_map,
        "cloud1",
        &online_map,
        &unread_map,
        "",
        ContactsSortOrder::NameAsc,
        ContactsPresenceFilter::UnreadOnly,
    );
    assert_eq!(
        unread_only.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        vec!["102"]
    );
}

#[test]
fn invites_panel_distinguishes_unsupported_vs_empty_vs_failed() {
    assert_eq!(
        classify_invites_panel_state(false, None, 0),
        Some(InvitesPanelState::UnsupportedByClient)
    );
    assert_eq!(
        classify_invites_panel_state(true, None, 0),
        Some(InvitesPanelState::LoadedEmpty)
    );
    assert_eq!(
        classify_invites_panel_state(true, Some("network timeout"), 0),
        Some(InvitesPanelState::Failed)
    );
    assert_eq!(classify_invites_panel_state(true, None, 2), None);
}

#[test]
fn responsive_rails_and_settings_narrow_stacking() {
    assert_eq!(compute_social_rail_width(1200.0), Some(290.0));
    assert!(compute_social_rail_width(720.0).is_some_and(|w| (210.0..=290.0).contains(&w)));
    assert_eq!(compute_social_rail_width(600.0), None);
    assert_eq!(compute_social_rail_width(480.0), None);

    let desktop = compute_settings_modal_metrics(Vec2::new(1020.0, 700.0));
    assert!(desktop.sidebar_w.is_some());
    assert!(desktop.content_w >= 300.0);

    let mid_narrow = compute_settings_modal_metrics(Vec2::new(500.0, 620.0));
    assert_eq!(mid_narrow.sidebar_w, None);
    assert!(mid_narrow.card_w <= mid_narrow.win_w);

    let ultra_narrow = compute_settings_modal_metrics(Vec2::new(360.0, 540.0));
    assert_eq!(ultra_narrow.sidebar_w, None);
    assert!(ultra_narrow.win_w <= 348.0);
    assert!(ultra_narrow.card_w <= ultra_narrow.content_w);
}

#[test]
fn signin_qr_state_and_password_validation_ime_guard() {
    assert!(!QrUiState::Loading.should_show_qr_image());
    assert!(QrUiState::Ready.should_show_qr_image());
    assert!(QrUiState::Scanned {
        name: "An".into()
    }
    .should_show_qr_image());
    assert!(!QrUiState::Expired {
        reason: "expired".into()
    }
    .should_show_qr_image());
    assert!(!QrUiState::Error {
        message: "network error".into()
    }
    .should_show_qr_image());

    assert!(validate_password_login_inputs("", "secret", true).is_err());
    assert!(validate_password_login_inputs("1234", "secret", true).is_err());
    assert!(validate_password_login_inputs("0912345678", "", true).is_err());
    assert!(validate_password_login_inputs("0912345678", "secret", false).is_ok());

    assert!(!should_submit_password_on_enter(true, true, true, false));
    assert!(!should_submit_password_on_enter(false, true, false, false));
    assert!(!should_submit_password_on_enter(true, true, false, true));
    assert!(should_submit_password_on_enter(true, true, false, false));

    let connecting = PasswordLoginStatus::Connecting("Connecting…".into());
    let err = PasswordLoginStatus::Error("Bad password".into());
    assert_ne!(connecting, err);
}

#[test]
fn call_overlay_uses_confirmed_uids_without_partner_name_splitting_or_fake_members() {
    // Group display name intentionally contains commas (`partner_name` must never be split!).
    let group_members = vec![
        SidebarMember {
            id: "99".to_string(),
            name: "My Name".to_string(),
            avatar: None,
            ..Default::default()
        },
        SidebarMember {
            id: "101".to_string(),
            name: "Alice Nguyen".to_string(),
            avatar: Some("https://example.test/a.jpg".to_string()),
            ..Default::default()
        },
        SidebarMember {
            id: "102".to_string(),
            name: "Bob Le".to_string(),
            avatar: None,
            ..Default::default()
        },
    ];

    // No confirmed active/pending UIDs yet: strictly self tile only (never fake "Member 1").
    let initial = resolve_group_call_participants(
        true,
        false,
        "99",
        "My Name",
        None,
        "Me",
        "You",
        "Ringing",
        &[],
        &[],
        &group_members,
        &[],
    );
    assert_eq!(initial.len(), 1);
    assert!(initial[0].is_self);

    // Self UID (`99`) in active_uids is filtered strictly by UID; active (`101`) & pending (`102`) resolve by UID.
    let roster = resolve_group_call_participants(
        true,
        false,
        "99",
        "My Name",
        None,
        "Me",
        "You",
        "Ringing",
        &[99, 101],
        &[102],
        &group_members,
        &[],
    );
    assert_eq!(roster.len(), 3);
    assert_eq!(roster[0].uid, "99");
    assert_eq!(roster[1].uid, "101");
    assert_eq!(roster[1].name, "Alice Nguyen");
    assert!(!roster[1].is_pending);
    assert_eq!(roster[2].uid, "102");
    assert_eq!(roster[2].name, "Bob Le (Ringing)");
    assert!(roster[2].is_pending);
}

use serde_json::json;
use std::collections::{HashMap, HashSet};
use zalo_rust::chat::{
    is_oa_thread, is_stranger_thread, merge_previews, FriendshipStatus, SidebarPresentation,
    Thread,
};

fn thread(id: &str, name: &str, is_group: bool) -> Thread {
    Thread {
        id: id.into(),
        name: name.into(),
        is_group,
        ..Default::default()
    }
}

#[test]
fn matching_display_name_alone_never_hijacks_cloud_or_hides_oa_stranger() {
    let mut friend_ids = HashSet::new();
    friend_ids.insert("friend_1".into());
    let status_map: HashMap<String, FriendshipStatus> = HashMap::new();

    let mut fake_stranger = thread("stranger_named_cloud", "Cloud của tôi", false);
    fake_stranger.presentation = SidebarPresentation::default();
    assert!(
        is_stranger_thread(&fake_stranger, &friend_ids, true, "my_uin", &status_map),
        "ordinary non-friend named 'Cloud của tôi' must still classify as stranger"
    );

    let mut fake_oa = thread("oa_named_cloud", "My Cloud (Official)", false);
    fake_oa.presentation.is_oa = Some(true);
    assert!(
        is_oa_thread(&fake_oa),
        "OA whose name starts with 'My Cloud (' must still classify as OA"
    );
}

#[test]
fn renamed_cloud_with_fake_ahead_still_receives_self_cloud_frames_and_excludes_stranger() {
    let impostor_chat = thread("peer_impostor", "Cloud của tôi", false);
    let impostor_group = thread("g_impostor", "Cloud của tôi (Nhóm)", true);
    let mut real_cloud = thread("send2me_real_1", "Ghi chú riêng tư", false);
    real_cloud.presentation.is_cloud = true;
    real_cloud.presentation.last_message_ts = 10;

    let mut threads = vec![impostor_chat, impostor_group, real_cloud];
    let frame = json!({
        "error_code": 0,
        "data": {
            "msgs": [
                {
                    "msgId": "cloud_msg_1",
                    "cliMsgId": "1790000001000",
                    "uidFrom": "0",
                    "idTo": "0",
                    "ts": 1790000001000_i64,
                    "content": "Personal note"
                }
            ]
        }
    });
    merge_previews(&mut threads, &frame);

    assert!(
        threads[0].messages.is_empty(),
        "ordinary chat named 'Cloud của tôi' sorted first must never receive self-cloud frame"
    );
    assert!(
        threads[1].messages.is_empty(),
        "group named 'Cloud của tôi' must never receive self-cloud frame"
    );
    assert_eq!(
        threads[2].messages.len(),
        1,
        "renamed Cloud (without literal 'Cloud của tôi' text) must still receive self-cloud frame when identified by presentation/send2me_id"
    );
}

#[test]
fn resolve_cloud_destination_requires_explicit_send2me_or_is_cloud_metadata() {
    use zalo_rust::chat::{
        is_cloud_thread, migrate_legacy_cloud_thread, resolve_cloud_destination, CloudDestination,
    };

    let impostor = thread("stranger_999", "Cloud của tôi", false);
    assert_eq!(
        resolve_cloud_destination(&[impostor.clone()], ""),
        CloudDestination::Unavailable,
        "empty send2me_id with only display-name impostor must report Unavailable"
    );
    assert_eq!(
        resolve_cloud_destination(&[impostor.clone()], "s2m_active"),
        CloudDestination::ThreadId("s2m_active".into())
    );
    assert!(!is_cloud_thread(&impostor, "s2m_active"));

    let mut legacy = vec![impostor, thread("send2me_old", "Cloud của tôi (Lưu trữ)", false)];
    assert!(migrate_legacy_cloud_thread(&mut legacy, "s2m_active"));
    assert!(!is_cloud_thread(&legacy[0], "s2m_active"));
    assert!(is_cloud_thread(&legacy[1], "s2m_active"));
    assert_eq!(legacy[1].id, "s2m_active");
}

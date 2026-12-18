use zalo_rust::audio::encode_pcm_to_voice_record;
use zalo_rust::chat::{canonical_vn_sticker_queries, ChatMessage};
use zalo_rust::gui::compose_state::{
    classify_filtered_empty_state, collect_matching_message_indices, message_jump_reference,
    message_matches_filters, AsyncRequestGate, FilteredEmptyKind, SearchReturnState,
};
use zalo_rust::gui::theme::fold_vn_search;

fn sample_msg(id: &str, sender: &str, text: &str, is_starred: bool) -> ChatMessage {
    ChatMessage {
        id: id.to_string(),
        client_message_id: format!("cli_{id}"),
        sender: sender.to_string(),
        text: text.to_string(),
        is_starred,
        ts: 1_700_000_000,
        ..Default::default()
    }
}

#[test]
fn in_chat_search_predicate_parity_and_empty_states() {
    let messages = vec![
        sample_msg("1", "Nguyễn An", "Họp nhóm lúc 9 giờ", true),
        sample_msg("2", "Minh Trần", "Báo cáo tiến độ quý 4", false),
        sample_msg("3", "Nguyễn An", "Đã gửi hợp đồng rồi nhé", true),
        sample_msg("", "Lan", "Tin nhắn nội bộ chưa đồng bộ ID", false),
    ];

    // Non-accented query matches accented Vietnamese across text & sender, matching both bar count and stream.
    let q = "  hop  ";
    let q_low = q.trim().to_lowercase();
    let q_fold = fold_vn_search(&q_low);
    let collected = collect_matching_message_indices(&messages, false, q);
    let manual: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter(|(_, m)| message_matches_filters(m, false, &q_low, &q_fold))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(collected, manual);
    assert_eq!(collected, vec![0, 2]);

    // When combined with `starred_only`, both count and stream stay aligned.
    let starred_collected = collect_matching_message_indices(&messages, true, "nguyễn");
    assert_eq!(starred_collected, vec![0, 2]);
    assert_eq!(
        collect_matching_message_indices(&messages, true, "Minh").len(),
        0
    );

    // Local fallback message without wire ID cleanly falls back to client_message_id for jumps.
    assert_eq!(message_jump_reference(&messages[0]), "1");
    assert_eq!(message_jump_reference(&messages[3]), "cli_");

    // Distinct empty-state categories distinguish 0 starred vs 0 search hits vs exhausted history.
    assert_eq!(
        classify_filtered_empty_state(0, false, true, true),
        FilteredEmptyKind::NoStarredExhausted
    );
    assert_eq!(
        classify_filtered_empty_state(0, false, true, false),
        FilteredEmptyKind::NoStarredInLoaded
    );
    assert_eq!(
        classify_filtered_empty_state(0, true, false, true),
        FilteredEmptyKind::NoSearchHitsExhausted
    );
    assert_eq!(
        classify_filtered_empty_state(0, true, false, false),
        FilteredEmptyKind::NoSearchHitsInLoaded
    );
    assert_eq!(
        classify_filtered_empty_state(1, true, true, true),
        FilteredEmptyKind::None
    );

    let ret = SearchReturnState {
        thread_id: "t1".into(),
        query: "hop".into(),
        starred_only: false,
        hit_pos: 1,
    };
    assert_eq!(ret.hit_pos, 1);
}

#[test]
fn async_request_gate_rejects_stale_and_dismissed_generations() {
    let mut gate = AsyncRequestGate::default();
    let r1 = gate.begin();
    let r2 = gate.begin();

    // Newer generation supersedes older request without discarding active one.
    assert!(!gate.matches(r1));
    assert!(gate.matches(r2));
    assert!(!gate.accept(r1));
    assert!(gate.matches(r2));

    // Dismissing the modal cancels in-flight requests so late completions never apply or reopen.
    gate.cancel();
    assert!(!gate.accept(r2));

    // Accepting a valid generation clears it so duplicates cannot replay.
    let r3 = gate.begin();
    assert!(gate.accept(r3));
    assert!(!gate.accept(r3));
}

#[test]
fn english_sticker_preset_chips_map_to_canonical_queries() {
    let expected_mappings = [
        ("hello", "xin chào"),
        ("thanks", "cảm ơn"),
        ("love", "yêu"),
        ("sad", "buồn"),
        ("cry", "khóc"),
        ("miss you", "nhớ"),
        ("cheer up", "cố lên"),
        ("tired", "mệt"),
        ("good night", "ngủ"),
        ("congrats", "chúc mừng"),
    ];
    for (en_label, canonical_vn) in expected_mappings {
        let variants = canonical_vn_sticker_queries(en_label);
        assert!(
            variants.iter().any(|v| v == canonical_vn),
            "EN preset '{en_label}' did not include canonical VN query '{canonical_vn}': {variants:?}"
        );
    }
    for plain in ["haha", "ok"] {
        let variants = canonical_vn_sticker_queries(plain);
        assert!(variants.iter().any(|v| v == plain));
    }
}

#[test]
fn worker_voice_pcm_encoding_succeeds_off_ui_thread() {
    assert!(encode_pcm_to_voice_record(&[], 1).is_err());

    let mut samples = Vec::with_capacity(16_000);
    for i in 0..16_000 {
        let t = (i as f32) / 16_000.0;
        samples.push((t * 440.0 * std::f32::consts::TAU).sin() * 0.25);
    }
    let handle = std::thread::spawn(move || encode_pcm_to_voice_record(&samples, 1));
    let rec = handle
        .join()
        .expect("worker voice encoding thread should not panic")
        .expect("1s PCM encoding should produce AAC or MP3 fallback");
    assert!(rec.path.exists());
    assert!(rec.mime == "audio/aac" || rec.mime == "audio/mpeg");
    assert_eq!(rec.duration_secs, 1);
    let path_copy = rec.path.clone();
    rec.cleanup();
    assert!(!path_copy.exists());
}

use zalo_rust::gui::theme::{
    a11y_button, a11y_compact_button, a11y_context_menu_shortcut, a11y_list_option,
    a11y_live_region, a11y_tab, a11y_toggle, contrast_ratio, focus_ring_color,
    ThemePalette, MIN_ACTION_HIT_WIDTH, MIN_HIT_TARGET,
};
use eframe::egui::{self, Color32, Id, Key, Modifiers, Rounding, Sense, Vec2};

#[test]
fn wcag_aa_contrast_dark_and_light_tokens() {
    for pal in [ThemePalette::dark(), ThemePalette::light()] {
        let mode = if pal.is_dark { "dark" } else { "light" };
        let surfaces = [
            ("bg_app", pal.bg_app),
            ("bg_sidebar", pal.bg_sidebar),
            ("bg_elevated", pal.bg_elevated),
            ("bg_chat_canvas", pal.bg_chat_canvas),
            ("bg_selected", pal.bg_selected),
        ];

        for (sname, bg) in surfaces {
            assert!(
                contrast_ratio(pal.text_primary, bg) >= 4.5,
                "{mode} text_primary contrast too low on {sname}: {}",
                contrast_ratio(pal.text_primary, bg)
            );
            assert!(
                contrast_ratio(pal.text_secondary, bg) >= 4.5,
                "{mode} text_secondary contrast too low on {sname}: {}",
                contrast_ratio(pal.text_secondary, bg)
            );
            assert!(
                contrast_ratio(pal.danger_text, bg) >= 4.5,
                "{mode} danger_text contrast too low on {sname}: {}",
                contrast_ratio(pal.danger_text, bg)
            );
            assert!(
                contrast_ratio(pal.link_text, bg) >= 4.5,
                "{mode} link_text contrast too low on {sname}: {}",
                contrast_ratio(pal.link_text, bg)
            );
            assert!(
                contrast_ratio(pal.primary_hover, bg) >= 4.5,
                "{mode} primary_hover contrast too low on {sname}: {}",
                contrast_ratio(pal.primary_hover, bg)
            );
            let ring = focus_ring_color(&pal, false);
            assert!(
                contrast_ratio(ring, bg) >= 3.0,
                "{mode} default focus ring contrast < 3.0 on {sname}: {}",
                contrast_ratio(ring, bg)
            );
        }

        for (sname, bg) in [
            ("bg_app", pal.bg_app),
            ("bg_elevated", pal.bg_elevated),
            ("bg_chat_canvas", pal.bg_chat_canvas),
        ] {
            assert!(
                contrast_ratio(pal.text_muted, bg) >= 4.5,
                "{mode} text_muted contrast too low on {sname}: {}",
                contrast_ratio(pal.text_muted, bg)
            );
        }

        // Regression guard for Light Contacts selected row (#E5F1FF vs white text was ~1.15:1).
        assert!(contrast_ratio(Color32::WHITE, ThemePalette::light().bg_selected) < 2.0);
        assert!(
            contrast_ratio(pal.primary_fg, pal.primary) >= 4.5,
            "{mode} primary_fg on primary too low: {}",
            contrast_ratio(pal.primary_fg, pal.primary)
        );
        assert!(
            contrast_ratio(pal.primary_fg, pal.danger) >= 4.5,
            "{mode} primary_fg on danger too low: {}",
            contrast_ratio(pal.primary_fg, pal.danger)
        );
        assert!(
            contrast_ratio(focus_ring_color(&pal, true), pal.primary) >= 3.0,
            "{mode} focus ring on primary < 3.0: {}",
            contrast_ratio(focus_ring_color(&pal, true), pal.primary)
        );
        assert!(
            contrast_ratio(pal.bubble_out_text, pal.bubble_out_bg) >= 4.5,
            "{mode} bubble_out_text contrast too low"
        );
        assert!(
            contrast_ratio(pal.bubble_out_meta, pal.bubble_out_bg) >= 4.5,
            "{mode} bubble_out_meta contrast too low"
        );
        assert!(
            contrast_ratio(pal.bubble_in_text, pal.bubble_in_bg) >= 4.5,
            "{mode} bubble_in_text contrast too low"
        );
        assert!(
            contrast_ratio(pal.bubble_in_meta, pal.bubble_in_bg) >= 4.5,
            "{mode} bubble_in_meta contrast too low"
        );
    }
}

#[test]
fn accesskit_semantics_live_regions_hit_targets_and_keyboard_activation() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let pal = ThemePalette::dark();

    let btn_id = Id::new("test_a11y_btn");
    let ctx_target_id = Id::new("test_ctx_target");

    let mut compact_rect = egui::Rect::NOTHING;
    let mut action_rect = egui::Rect::NOTHING;

    let out1 = ctx.run(egui::RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            let (_, r_btn) = ui.allocate_exact_size(Vec2::new(40.0, 40.0), Sense::click());
            let _ = a11y_button(
                ui,
                r_btn,
                "Open drawer",
                true,
                &pal,
                Rounding::same(8.0),
                false,
            );

            let (_, r_dis) = ui.allocate_exact_size(Vec2::new(40.0, 40.0), Sense::click());
            let _ = a11y_button(
                ui,
                r_dis,
                "Disabled action",
                false,
                &pal,
                Rounding::same(8.0),
                false,
            );

            let (_, r_tog) = ui.allocate_exact_size(Vec2::new(40.0, 40.0), Sense::click());
            let _ = a11y_toggle(
                ui,
                r_tog,
                "Disappearing messages",
                true,
                true,
                &pal,
                Rounding::same(8.0),
                false,
            );

            let (_, r_tab) = ui.allocate_exact_size(Vec2::new(60.0, 32.0), Sense::click());
            let _ = a11y_tab(
                ui,
                r_tab,
                "Messages",
                true,
                true,
                &pal,
                Rounding::same(8.0),
            );

            let (_, r_row) = ui.allocate_exact_size(Vec2::new(160.0, 36.0), Sense::click());
            let _ = a11y_list_option(
                ui,
                r_row,
                "My Cloud",
                false,
                &pal,
                Rounding::same(8.0),
            );

            compact_rect = a11y_compact_button(ui, "✕", "Close dialog", MIN_HIT_TARGET).rect;
            action_rect =
                a11y_compact_button(ui, "Edit", "Edit message", MIN_ACTION_HIT_WIDTH).rect;

            a11y_live_region(ui, Id::new("live_polite"), "Sync complete", false);
            a11y_live_region(ui, Id::new("live_assertive"), "Invalid password", true);

            // Seed focus targets for keyboard tests below.
            let focus_btn = ui.interact(
                egui::Rect::from_min_size(egui::pos2(10.0, 300.0), Vec2::new(80.0, 32.0)),
                btn_id,
                Sense::click(),
            );
            ui.memory_mut(|m| m.request_focus(focus_btn.id));
        });
    });

    assert!(
        compact_rect.width() >= MIN_HIT_TARGET && compact_rect.height() >= MIN_HIT_TARGET,
        "compact icon button too small: {compact_rect:?}"
    );
    assert!(
        action_rect.width() >= MIN_ACTION_HIT_WIDTH && action_rect.height() >= MIN_HIT_TARGET,
        "text action button too small: {action_rect:?}"
    );

    let update = out1
        .platform_output
        .accesskit_update
        .expect("accesskit update should be emitted when enabled");

    let has_node = |pred: &dyn Fn(&egui::accesskit::Node) -> bool| {
        update.nodes.iter().any(|(_, node)| pred(node))
    };

    assert!(has_node(&|n| {
        n.role() == egui::accesskit::Role::Button && n.name() == Some("Open drawer") && !n.is_disabled()
    }));
    assert!(has_node(&|n| {
        n.role() == egui::accesskit::Role::Button
            && n.name() == Some("Disabled action")
            && n.is_disabled()
    }));
    assert!(has_node(&|n| {
        n.role() == egui::accesskit::Role::Button
            && n.name() == Some("Disappearing messages")
            && n.toggled() == Some(egui::accesskit::Toggled::True)
    }));
    assert!(has_node(&|n| {
        n.role() == egui::accesskit::Role::Tab
            && n.name() == Some("Messages")
            && n.is_selected() == Some(true)
    }));
    assert!(has_node(&|n| {
        n.role() == egui::accesskit::Role::ListBoxOption
            && n.name() == Some("My Cloud")
            && n.is_selected() == Some(false)
    }));
    assert!(has_node(&|n| {
        n.role() == egui::accesskit::Role::Status
            && n.name() == Some("Sync complete")
            && n.live() == Some(egui::accesskit::Live::Polite)
    }));
    assert!(has_node(&|n| {
        n.role() == egui::accesskit::Role::Status
            && n.name() == Some("Invalid password")
            && n.live() == Some(egui::accesskit::Live::Assertive)
    }));

    // Frame 2: verify Enter activates focused `a11y_button` and moves focus to Shift+F10 target.
    let mut enter_activated = false;
    let enter_input = egui::RawInput {
        events: vec![egui::Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
        ..Default::default()
    };
    let _ = ctx.run(enter_input, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            let focus_btn = ui.interact(
                egui::Rect::from_min_size(egui::pos2(10.0, 300.0), Vec2::new(80.0, 32.0)),
                btn_id,
                Sense::click(),
            );
            let (_, act) = a11y_button(
                ui,
                focus_btn,
                "Keyboard button",
                true,
                &pal,
                Rounding::same(6.0),
                false,
            );
            enter_activated = act;

            let target = ui.interact(
                egui::Rect::from_min_size(egui::pos2(10.0, 350.0), Vec2::new(120.0, 36.0)),
                ctx_target_id,
                Sense::focusable_noninteractive(),
            );
            ui.memory_mut(|m| m.request_focus(target.id));
        });
    });
    assert!(enter_activated, "Enter must activate focused a11y_button");

    // Frame 3: verify Shift+F10 triggers context-menu shortcut on focused widget.
    let mut ctx_menu_triggered = false;
    let ctx_input = egui::RawInput {
        modifiers: Modifiers::SHIFT,
        events: vec![egui::Event::Key {
            key: Key::F10,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::SHIFT,
        }],
        ..Default::default()
    };
    let _ = ctx.run(ctx_input, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            let target = ui.interact(
                egui::Rect::from_min_size(egui::pos2(10.0, 350.0), Vec2::new(120.0, 36.0)),
                ctx_target_id,
                Sense::focusable_noninteractive(),
            );
            ctx_menu_triggered = a11y_context_menu_shortcut(ui, &target);
        });
    });
    assert!(
        ctx_menu_triggered,
        "Shift+F10 must trigger a11y_context_menu_shortcut on focused element"
    );
}

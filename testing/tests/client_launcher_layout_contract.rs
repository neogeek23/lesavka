//! Contract tests for the launcher layout proportions.
//!
//! Scope: statically guard the GTK layout constants and sizing glue used by
//! the launcher shell.
//! Targets: split `client/src/launcher/ui_components/*` layout modules.
//! Why: the launcher is an operational control surface; accidental spacing
//! regressions can hide diagnostics or make eye/device previews unusable.

const UI_LAYOUT_SRC: &str = concat!(
    include_str!("../../client/src/launcher/ui_components/types.rs"),
    include_str!("../../client/src/launcher/ui_components/build_shell.rs"),
    include_str!("../../client/src/launcher/ui_components/display_pane.rs"),
    include_str!("../../client/src/launcher/ui_components/build_device_controls.rs"),
    include_str!("../../client/src/launcher/ui_components/build_operations_rail.rs"),
);

fn const_i32(name: &str) -> i32 {
    let needle = format!("const {name}: i32 = ");
    let line = UI_LAYOUT_SRC
        .lines()
        .find(|line| line.trim_start().starts_with(&needle))
        .unwrap_or_else(|| panic!("missing {name} constant"));
    line.trim_start()
        .trim_start_matches(&needle)
        .trim_end_matches(';')
        .parse()
        .unwrap_or_else(|err| panic!("invalid {name} constant: {err}"))
}

fn source_index(needle: &str) -> usize {
    UI_LAYOUT_SRC
        .find(needle)
        .unwrap_or_else(|| panic!("missing source marker: {needle}"))
}

#[test]
fn launcher_default_size_stays_inside_1080p() {
    assert_eq!(const_i32("LAUNCHER_DEFAULT_WIDTH"), 1360);
    assert_eq!(const_i32("LAUNCHER_DEFAULT_HEIGHT"), 940);
    assert!(const_i32("LAUNCHER_DEFAULT_WIDTH") <= 1920);
    assert!(const_i32("LAUNCHER_DEFAULT_HEIGHT") <= 1080);
}

#[test]
fn eye_panes_keep_the_locked_larger_preview_footprint() {
    assert_eq!(const_i32("EYE_PREVIEW_MIN_WIDTH"), 568);
    assert_eq!(const_i32("EYE_PREVIEW_MIN_HEIGHT"), 320);
    assert!(
        UI_LAYOUT_SRC.contains("caption_label.set_halign(gtk::Align::End)")
            || UI_LAYOUT_SRC.contains("capture_label.set_halign(gtk::Align::End)")
    );
    assert!(UI_LAYOUT_SRC.contains("capture_label.set_ellipsize(pango::EllipsizeMode::Start);"));
    assert!(!UI_LAYOUT_SRC.contains("root.append(&stream_status);"));
    assert!(UI_LAYOUT_SRC.contains("stream_status.add_css_class(\"eye-inline-status\");"));
    assert!(
        source_index("controls_grid.attach(&breakout_row, 0, 1, 1, 1);")
            < source_index("controls_grid.attach(&stream_status, 1, 1, 1, 1);")
    );
    assert!(
        source_index("controls_grid.attach(&stream_status, 1, 1, 1, 1);")
            < source_index("controls_grid.attach(&action_button, 2, 1, 1, 1);")
    );
}

#[test]
fn device_staging_and_testing_bottoms_stay_locked_together() {
    assert!(UI_LAYOUT_SRC.contains("staging_row.set_homogeneous(true);"));
    assert!(UI_LAYOUT_SRC.contains("staging_row.set_vexpand(false);"));
    assert!(UI_LAYOUT_SRC.contains("devices_panel.set_valign(gtk::Align::Fill);"));
    assert!(UI_LAYOUT_SRC.contains("preview_panel.set_valign(gtk::Align::Fill);"));
    assert!(UI_LAYOUT_SRC.contains(
        "let device_body_height_group = gtk::SizeGroup::new(gtk::SizeGroupMode::Vertical);"
    ));
    assert!(UI_LAYOUT_SRC.contains("device_body_height_group.add_widget(&devices_body);"));
    assert!(UI_LAYOUT_SRC.contains("device_body_height_group.add_widget(&testing_row);"));
}

#[test]
fn device_testing_keeps_webcam_and_mic_playback_as_equal_bottom_columns() {
    assert_eq!(const_i32("CAMERA_PREVIEW_VIEWPORT_WIDTH"), 280);
    assert_eq!(const_i32("CAMERA_PREVIEW_VIEWPORT_HEIGHT"), 158);
    assert!(UI_LAYOUT_SRC.contains("webcam_group.set_valign(gtk::Align::Fill);"));
    assert!(UI_LAYOUT_SRC.contains("playback_group.set_valign(gtk::Align::Fill);"));
    assert!(UI_LAYOUT_SRC.contains("preview_body.set_vexpand(false);"));
    assert!(UI_LAYOUT_SRC.contains("playback_body.set_valign(gtk::Align::Fill);"));
    assert!(UI_LAYOUT_SRC.contains("audio_check_meter.set_vexpand(true);"));
    assert!(UI_LAYOUT_SRC.contains("playback_body.append(&audio_check_meter);"));
    assert!(UI_LAYOUT_SRC.contains("playback_body.append(&microphone_replay_button);"));
}

#[test]
fn operations_column_fills_height_and_splits_extra_space_between_logs() {
    assert_eq!(const_i32("SIDE_LOG_MIN_HEIGHT"), 124);
    assert!(UI_LAYOUT_SRC.contains("operations.set_vexpand(true);"));
    assert!(UI_LAYOUT_SRC.contains("operations.set_valign(gtk::Align::Fill);"));
    assert!(UI_LAYOUT_SRC.contains("diagnostics_panel.set_vexpand(true);"));
    assert!(UI_LAYOUT_SRC.contains("console_panel.set_vexpand(true);"));
    assert_eq!(
        UI_LAYOUT_SRC
            .matches(".min_content_height(SIDE_LOG_MIN_HEIGHT)")
            .count(),
        2
    );
    assert_eq!(
        UI_LAYOUT_SRC
            .matches(".max_content_height(SIDE_LOG")
            .count(),
        0,
        "the docked logs must be allowed to split extra right-rail height"
    );
}

#[test]
fn session_console_buttons_share_the_remaining_toolbar_width() {
    assert!(
        UI_LAYOUT_SRC
            .contains("let console_buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);")
    );
    assert!(UI_LAYOUT_SRC.contains("console_buttons.set_hexpand(true);"));
    assert!(UI_LAYOUT_SRC.contains("console_buttons.set_homogeneous(true);"));
    assert!(UI_LAYOUT_SRC.contains("console_copy_button.set_hexpand(true);"));
    assert!(UI_LAYOUT_SRC.contains("console_popout_button.set_hexpand(true);"));
    assert!(
        source_index("console_toolbar.append(&console_level_combo);")
            < source_index("console_toolbar.append(&console_buttons);")
    );
}

#[test]
fn relay_controls_keep_connect_inline_with_server_entry() {
    assert!(UI_LAYOUT_SRC.contains("build_panel(\"Relay Controls\")"));
    assert!(
        UI_LAYOUT_SRC.contains("let relay_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);")
    );
    assert!(UI_LAYOUT_SRC.contains("relay_row.append(&server_entry);"));
    assert!(UI_LAYOUT_SRC.contains("let start_button = gtk::Button::with_label(\"Connect\");"));
    assert!(UI_LAYOUT_SRC.contains("stabilize_button(&start_button, 108);"));
    assert!(UI_LAYOUT_SRC.contains("relay_row.append(&start_button);"));
    assert!(
        source_index("relay_row.append(&server_entry);")
            < source_index("relay_row.append(&start_button);")
    );
}

#[test]
fn media_controls_own_stream_toggles_and_inline_gain_controls() {
    assert!(!UI_LAYOUT_SRC.contains("Remote Audio"));
    assert!(
        UI_LAYOUT_SRC.contains("let power_shell = gtk::Box::new(gtk::Orientation::Vertical, 6);")
    );
    assert!(!UI_LAYOUT_SRC.contains("let channel_heading = gtk::Label::new(Some(\"Streams\"));"));
    assert!(UI_LAYOUT_SRC.contains("gtk::CheckButton::with_label(\"Camera\")"));
    assert!(UI_LAYOUT_SRC.contains("gtk::CheckButton::with_label(\"Mic\")"));
    assert!(UI_LAYOUT_SRC.contains("gtk::CheckButton::with_label(\"Speaker\")"));
    assert!(UI_LAYOUT_SRC.contains("let camera_quality_combo = gtk::ComboBoxText::new();"));
    assert!(UI_LAYOUT_SRC.contains("sync_camera_quality_combo("));
    assert!(UI_LAYOUT_SRC.contains("camera_quality_combo.set_size_request(88, -1);"));
    assert!(
        UI_LAYOUT_SRC
            .contains("let camera_selectors = gtk::Box::new(gtk::Orientation::Horizontal, 6);")
    );
    assert!(UI_LAYOUT_SRC.contains("camera_selectors.append(&camera_combo);"));
    assert!(UI_LAYOUT_SRC.contains("camera_selectors.append(&camera_quality_combo);"));
    assert!(
        source_index("camera_selectors.append(&camera_combo);")
            < source_index("camera_selectors.append(&camera_quality_combo);")
    );
    assert!(
        UI_LAYOUT_SRC
            .contains("let speaker_selectors = gtk::Box::new(gtk::Orientation::Horizontal, 6);")
    );
    assert!(UI_LAYOUT_SRC.contains("speaker_selectors.append(&speaker_combo);"));
    assert!(UI_LAYOUT_SRC.contains("speaker_selectors.append(&audio_gain_scale);"));
    assert!(
        UI_LAYOUT_SRC
            .contains("let microphone_selectors = gtk::Box::new(gtk::Orientation::Horizontal, 6);")
    );
    assert!(UI_LAYOUT_SRC.contains("microphone_selectors.append(&microphone_combo);"));
    assert!(UI_LAYOUT_SRC.contains("microphone_selectors.append(&mic_gain_scale);"));
    assert_eq!(
        UI_LAYOUT_SRC
            .matches("attach_device_control_row(\n        &media_grid")
            .count(),
        3
    );
    assert!(!UI_LAYOUT_SRC.contains("camera_combo.append(Some(\"auto\")"));
    assert!(!UI_LAYOUT_SRC.contains("speaker_combo.append(Some(\"auto\")"));
    assert!(!UI_LAYOUT_SRC.contains("microphone_combo.append(Some(\"auto\")"));
    assert!(UI_LAYOUT_SRC.contains("let power_heading = gtk::Label::new(Some(\"GPIO Power\"));"));
    assert!(UI_LAYOUT_SRC.contains("power_row.append(&power_heading);"));
    assert!(UI_LAYOUT_SRC.contains("power_buttons.set_homogeneous(true);"));
    assert!(UI_LAYOUT_SRC.contains("let audio_gain_scale ="));
    assert!(UI_LAYOUT_SRC.contains("audio_gain_scale.set_draw_value(false);"));
    assert!(UI_LAYOUT_SRC.contains("audio_gain_scale.set_size_request(96, -1);"));
    assert!(UI_LAYOUT_SRC.contains("let mic_gain_scale ="));
    assert!(UI_LAYOUT_SRC.contains("mic_gain_scale.set_draw_value(false);"));
    assert!(UI_LAYOUT_SRC.contains("mic_gain_scale.set_size_request(96, -1);"));
    assert!(!UI_LAYOUT_SRC.contains("audio_gain_row.set_size_request(220, -1);"));
    assert!(!UI_LAYOUT_SRC.contains("mic_gain_row.set_size_request(220, -1);"));
    assert!(!UI_LAYOUT_SRC.contains("power_shell.append(&audio_gain_row);"));
    assert!(!UI_LAYOUT_SRC.contains("power_shell.append(&mic_gain_row);"));
    assert_eq!(
        UI_LAYOUT_SRC
            .matches("connection_body.append(&gtk::Separator::new(gtk::Orientation::Horizontal));")
            .count(),
        2,
        "the operations rail should not gain extra vertical sections that stretch the lower layout"
    );
    assert!(
        source_index("let power_heading = gtk::Label::new(Some(\"GPIO Power\"));")
            < source_index("let routing_heading = gtk::Label::new(Some(\"Inputs\"));")
    );
    assert!(
        source_index("power_shell.append(&power_row);")
            < source_index("let routing_heading = gtk::Label::new(Some(\"Inputs\"));")
    );
    assert!(UI_LAYOUT_SRC.contains("routing_buttons.set_homogeneous(true);"));
}

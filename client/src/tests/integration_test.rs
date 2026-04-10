// client/tests/integration.rs

mod tests {
    use crate::input::keymap::{char_to_usage, is_modifier, keycode_to_usage};
    use evdev::KeyCode;

    #[test]
    fn keymap_smoke_test_hits_letter_number_modifier_and_char_paths() {
        assert_eq!(keycode_to_usage(KeyCode::KEY_A), Some(0x04));
        assert_eq!(keycode_to_usage(KeyCode::KEY_Z), Some(0x1D));
        assert_eq!(keycode_to_usage(KeyCode::KEY_F1), Some(0x3A));
        assert_eq!(keycode_to_usage(KeyCode::KEY_KPENTER), Some(0x58));
        assert_eq!(keycode_to_usage(KeyCode::KEY_LEFTCTRL), None);
        assert!(is_modifier(KeyCode::KEY_LEFTCTRL).is_some());
        assert!(is_modifier(KeyCode::KEY_RIGHTMETA).is_some());
        assert_eq!(char_to_usage('!'), Some((0x1E, 0x02)));
        assert_eq!(char_to_usage(' '), Some((0x2C, 0x00)));
    }
}

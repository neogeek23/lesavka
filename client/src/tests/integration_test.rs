// client/tests/integration.rs

#[cfg(test)]
mod tests {
    use crate::input::keymap::{keycode_to_usage, is_modifier};
    use evdev::Key;

    #[test]
    fn test_keycode_mapping() {
        assert_eq!(keycode_to_usage(Key::KEY_A), Some(0x04));
        assert_eq!(keycode_to_usage(Key::KEY_Z), Some(0x1D));
        assert_eq!(keycode_to_usage(Key::KEY_LEFTCTRL), Some(0)); // this is "handled" by is_modifier
        assert!(is_modifier(Key::KEY_LEFTCTRL).is_some());
    }
}
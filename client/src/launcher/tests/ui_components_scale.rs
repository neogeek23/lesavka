use super::should_reset_scale_on_double_click;

#[test]
fn scale_reset_helper_requires_a_true_double_click_and_a_real_change() {
    assert!(!should_reset_scale_on_double_click(1, 350.0, 200.0));
    assert!(!should_reset_scale_on_double_click(2, 200.0, 200.0));
    assert!(should_reset_scale_on_double_click(2, 350.0, 200.0));
    assert!(should_reset_scale_on_double_click(2, 75.0, 100.0));
}

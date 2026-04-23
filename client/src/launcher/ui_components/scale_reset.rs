/// Resets one slider to its default value on double-click.
fn attach_scale_reset_gesture(scale: &gtk::Scale, default_value: f64) {
    let gesture = gtk::GestureClick::new();
    gesture.set_button(1);
    gesture.set_propagation_phase(gtk::PropagationPhase::Capture);
    let scale_for_click = scale.clone();
    gesture.connect_pressed(move |_, n_press, _, _| {
        if should_reset_scale_on_double_click(n_press, scale_for_click.value(), default_value) {
            scale_for_click.set_value(default_value);
        }
    });
    scale.add_controller(gesture);
}

fn should_reset_scale_on_double_click(
    n_press: i32,
    current_value: f64,
    default_value: f64,
) -> bool {
    n_press == 2 && (current_value - default_value).abs() > f64::EPSILON
}

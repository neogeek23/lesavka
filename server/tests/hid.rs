use lesavka_server::runtime_support::{next_stream_id, should_recover_hid_error};

#[test]
fn hid_runtime_helpers_compile_and_behave() {
    assert!(should_recover_hid_error(Some(libc::ENOTCONN)));
    assert!(should_recover_hid_error(Some(libc::ESHUTDOWN)));
    assert!(should_recover_hid_error(Some(libc::EPIPE)));
    assert!(!should_recover_hid_error(Some(libc::EAGAIN)));
    assert!(!should_recover_hid_error(None));

    let first = next_stream_id();
    let second = next_stream_id();
    assert!(second > first);
}

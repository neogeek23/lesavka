// Module-path coverage for client-side H.264 decoder selection.
//
// Scope: include the client decoder selection helper directly.
// Targets: `client/src/video_support.rs`.
// Why: operator decoder overrides should fall back cleanly on machines with
// different GStreamer plugin sets.

#[path = "../../../../client/src/video_support.rs"]
mod video_support;

use serial_test::serial;
use temp_env::with_var;

#[test]
#[serial]
fn decoder_override_accepts_decodebin_without_factory_lookup() {
    with_var("LESAVKA_H264_DECODER", Some("decodebin"), || {
        assert_eq!(video_support::pick_h264_decoder(), "decodebin");
    });
}

#[test]
#[serial]
fn decoder_override_accepts_buildable_element() {
    with_var("LESAVKA_H264_DECODER", Some("fakesink"), || {
        assert_eq!(video_support::pick_h264_decoder(), "fakesink");
    });
}

#[test]
#[serial]
fn decoder_override_ignores_blank_or_unknown_values() {
    with_var("LESAVKA_H264_DECODER", Some("   "), || {
        assert!(!video_support::pick_h264_decoder().trim().is_empty());
    });
    with_var("LESAVKA_H264_DECODER", Some("not-a-real-decoder"), || {
        assert!(!video_support::pick_h264_decoder().trim().is_empty());
    });
}

#[test]
#[serial]
fn decoder_auto_order_supports_proprietary_and_open_source_routes() {
    with_var("LESAVKA_H264_DECODER_PREFERENCE", None::<&str>, || {
        let order = video_support::h264_decoder_preference_order();
        assert_eq!(order.first(), Some(&"nvh264dec"));
        assert!(order.contains(&"nvh264sldec"));
        assert!(order.contains(&"vulkanh264dec"));
        assert!(order.contains(&"vah264dec"));
        assert!(order.contains(&"vaapih264dec"));
        assert!(order.contains(&"v4l2h264dec"));
        assert!(order.contains(&"v4l2slh264dec"));
        assert!(
            order
                .iter()
                .position(|name| *name == "v4l2h264dec")
                .unwrap()
                < order.iter().position(|name| *name == "avdec_h264").unwrap(),
            "hardware routes should be attempted before CPU fallback by default"
        );
    });
}

#[test]
fn vulkan_decoder_fragment_downloads_gpu_memory_before_cpu_sinks() {
    let fragment = video_support::h264_decoder_launch_fragment("vulkanh264dec");
    assert!(fragment.contains("vulkanh264dec name=decoder"));
    assert!(fragment.contains("discard-corrupted-frames=true"));
    assert!(fragment.contains("automatic-request-sync-points=true"));
    assert!(fragment.contains("vulkandownload"));

    let named = video_support::h264_decoder_launch_fragment_named("vulkanh264dec", "decoder1");
    assert!(named.contains("vulkanh264dec name=decoder1"));
    assert!(named.contains("vulkandownload"));
}

#[test]
#[serial]
fn decoder_auto_order_can_prefer_software_for_driver_comparisons() {
    with_var("LESAVKA_H264_DECODER_PREFERENCE", Some("software"), || {
        let order = video_support::h264_decoder_preference_order();
        assert_eq!(order.first(), Some(&"avdec_h264"));
        assert!(
            order
                .iter()
                .position(|name| *name == "openh264dec")
                .unwrap()
                < order.iter().position(|name| *name == "nvh264dec").unwrap(),
            "software preference should keep CPU decoders before GPU routes"
        );
    });
}

#[test]
#[serial]
#[cfg(coverage)]
fn decoder_selection_falls_back_when_no_factory_can_build() {
    with_var("TEST_DISABLE_H264_DECODER_FACTORY", Some("1"), || {
        with_var("LESAVKA_H264_DECODER", Some("fakesink"), || {
            assert_eq!(video_support::pick_h264_decoder(), "decodebin");
        });
    });
    with_var("TEST_FAIL_GST_INIT", Some("1"), || {
        with_var("LESAVKA_H264_DECODER", None::<&str>, || {
            assert_eq!(video_support::pick_h264_decoder(), "decodebin");
        });
    });
}

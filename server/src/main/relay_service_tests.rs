#[cfg(all(test, not(coverage)))]
#[allow(clippy::items_after_test_module)]
mod tests {
    use super::{UpstreamStreamCleanup, retain_freshest_audio_packet, retain_freshest_video_packet};
    use lesavka_common::lesavka::{AudioPacket, VideoPacket};
    use lesavka_server::upstream_media_runtime::UpstreamMediaRuntime;
    use std::sync::Arc;

    #[test]
    fn retain_freshest_video_packet_keeps_only_the_latest_frame() {
        let mut pending = std::collections::VecDeque::from(vec![
            VideoPacket {
                pts: 100,
                ..Default::default()
            },
            VideoPacket {
                pts: 200,
                ..Default::default()
            },
            VideoPacket {
                pts: 300,
                ..Default::default()
            },
        ]);

        let dropped = retain_freshest_video_packet(&mut pending);

        assert_eq!(dropped, 2);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending.front().map(|pkt| pkt.pts), Some(300));
    }

    #[test]
    fn retain_freshest_audio_packet_keeps_only_the_latest_chunk() {
        let mut pending = std::collections::VecDeque::from(vec![
            AudioPacket {
                pts: 100,
                ..Default::default()
            },
            AudioPacket {
                pts: 200,
                ..Default::default()
            },
            AudioPacket {
                pts: 300,
                ..Default::default()
            },
        ]);

        let dropped = retain_freshest_audio_packet(&mut pending);

        assert_eq!(dropped, 2);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending.front().map(|pkt| pkt.pts), Some(300));
    }

    #[test]
    fn upstream_cleanup_guard_closes_its_microphone_generation() {
        let runtime = Arc::new(UpstreamMediaRuntime::new());
        let lease = runtime.activate_microphone();

        {
            let _guard =
                UpstreamStreamCleanup::microphone(runtime.clone(), lease.generation, 1, lease.session_id);
        }

        assert!(!runtime.is_microphone_active(lease.generation));
    }

    #[test]
    fn upstream_cleanup_guard_cannot_close_a_newer_camera_generation() {
        let runtime = Arc::new(UpstreamMediaRuntime::new());
        let first = runtime.activate_camera();
        let second = runtime.activate_camera();

        {
            let _guard =
                UpstreamStreamCleanup::camera(runtime.clone(), first.generation, 2, first.session_id, 7);
        }

        assert!(!runtime.is_camera_active(first.generation));
        assert!(runtime.is_camera_active(second.generation));
    }
}

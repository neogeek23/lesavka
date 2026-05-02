#[cfg(all(test, not(coverage)))]
#[allow(clippy::items_after_test_module)]
mod tests {
    use super::{UpstreamStreamCleanup, retain_freshest_audio_packet, retain_freshest_video_packet};
    use lesavka_common::lesavka::{AudioPacket, VideoPacket};
    use lesavka_server::upstream_media_runtime::{
        UpstreamMediaKind, UpstreamMediaRuntime, UpstreamClientTiming,
    };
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
    fn retain_freshest_audio_packet_keeps_a_short_live_window() {
        let mut pending = (0..10)
            .map(|idx| AudioPacket {
                pts: idx * 100,
                ..Default::default()
            })
            .collect::<std::collections::VecDeque<_>>();

        let dropped = retain_freshest_audio_packet(&mut pending);

        assert_eq!(dropped, 2);
        assert_eq!(pending.len(), 8);
        assert_eq!(pending.front().map(|pkt| pkt.pts), Some(200));
        assert_eq!(pending.back().map(|pkt| pkt.pts), Some(900));
    }

    #[test]
    fn enqueue_pending_upstream_video_packet_records_timing_before_scheduler_waits() {
        let runtime = UpstreamMediaRuntime::new();
        let mut pending = std::collections::VecDeque::from(vec![VideoPacket {
            pts: 10,
            client_capture_pts_us: 10,
            client_send_pts_us: 10,
            ..Default::default()
        }]);

        runtime.record_client_timing(
            UpstreamMediaKind::Microphone,
            UpstreamClientTiming {
                capture_pts_us: 20,
                send_pts_us: 20,
                queue_depth: 0,
                queue_age_ms: 0,
            },
        );

        super::enqueue_pending_upstream_video_packet(
            &runtime,
            &mut pending,
            VideoPacket {
                pts: 20,
                client_capture_pts_us: 20,
                client_send_pts_us: 20,
                ..Default::default()
            },
            1,
            2,
            3,
            "test",
        );

        assert_eq!(pending.len(), 1);
        assert_eq!(pending.front().map(|pkt| pkt.pts), Some(20));
        let snapshot = runtime.snapshot();
        assert_eq!(snapshot.client_timing_window_samples, 1);
        assert!(
            snapshot.server_receive_abs_skew_p95_ms.unwrap_or(f64::INFINITY) < 50.0,
            "video timing should be recorded as the packet is enqueued, not after playout waits"
        );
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

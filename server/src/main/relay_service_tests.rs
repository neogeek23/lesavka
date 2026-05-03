#[cfg(all(test, not(coverage)))]
#[allow(clippy::items_after_test_module)]
mod tests {
    use super::{
        BundledUpstreamEvent, UpstreamStreamCleanup, bundled_events_are_mixed,
        retain_freshest_audio_packet, retain_freshest_video_packet, retain_startup_video_only,
        summarize_bundled_timing,
    };
    use lesavka_common::lesavka::{AudioPacket, UpstreamMediaBundle, VideoPacket};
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
    fn bundled_event_timing_uses_client_capture_sidecar_not_packet_pts() {
        let video = BundledUpstreamEvent::Video(VideoPacket {
            pts: 9_999_000,
            client_capture_pts_us: 1_000_000,
            client_send_pts_us: 1_001_000,
            ..Default::default()
        });
        let audio = BundledUpstreamEvent::Audio(AudioPacket {
            pts: 8_888_000,
            client_capture_pts_us: 1_020_000,
            client_send_pts_us: 1_021_000,
            ..Default::default()
        });

        assert_eq!(video.remote_pts_us(), 1_000_000);
        assert_eq!(audio.remote_pts_us(), 1_020_000);
    }

    #[test]
    fn bundled_timing_summary_flags_bad_bounds_and_wide_mixed_span() {
        let events = vec![
            BundledUpstreamEvent::Video(VideoPacket {
                client_capture_pts_us: 1_000_000,
                ..Default::default()
            }),
            BundledUpstreamEvent::Audio(AudioPacket {
                client_capture_pts_us: 1_400_000,
                ..Default::default()
            }),
        ];
        let bundle = UpstreamMediaBundle {
            capture_start_us: 100,
            capture_end_us: 200,
            ..Default::default()
        };

        let summary = summarize_bundled_timing(&bundle, &events).expect("timing summary");

        assert!(bundled_events_are_mixed(&events));
        assert_eq!(summary.capture_span_us, 400_000);
        assert!(!summary.capture_bounds_match);
        assert!(summary.mixed_span_too_wide);
    }

    #[test]
    fn startup_video_retention_drops_audio_from_bad_mixed_bundle() {
        let mut events = vec![
            BundledUpstreamEvent::Audio(AudioPacket {
                client_capture_pts_us: 1_000_000,
                ..Default::default()
            }),
            BundledUpstreamEvent::Video(VideoPacket {
                client_capture_pts_us: 1_500_000,
                ..Default::default()
            }),
        ];

        assert!(bundled_events_are_mixed(&events));
        assert!(retain_startup_video_only(&mut events));

        assert!(!bundled_events_are_mixed(&events));
        assert_eq!(events.len(), 1);
        assert!(matches!(events[0], BundledUpstreamEvent::Video(_)));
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

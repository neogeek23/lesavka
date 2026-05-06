use super::*;

    #[test]
    /// Keeps `audio_timing_metadata_is_stamped_before_async_queue_pop` explicit because it sits on the live uplink path, where stale media must be dropped instead of queued into latency.
    /// Inputs are the typed parameters; output is the return value or side effect.
    fn audio_timing_metadata_is_stamped_before_async_queue_pop() {
        std::thread::sleep(Duration::from_millis(5));
        let packet_pts_us = crate::live_capture_clock::capture_pts_us().saturating_sub(2_000);
        let mut packet = AudioPacket {
            pts: packet_pts_us,
            ..AudioPacket::default()
        };

        let enqueue_age = stamp_audio_timing_metadata_at_enqueue(&mut packet);
        let capture_pts_us = packet.client_capture_pts_us;
        let send_pts_us = packet.client_send_pts_us;
        std::thread::sleep(Duration::from_millis(5));
        attach_audio_queue_metadata(
            &mut packet,
            3,
            enqueue_age.saturating_add(Duration::from_millis(5)),
        );

        assert!(packet.seq > 0);
        assert_eq!(packet.client_queue_depth, 3);
        assert!(packet.client_queue_age_ms >= 5);
        assert_eq!(packet.client_capture_pts_us, capture_pts_us);
        assert_eq!(packet.client_send_pts_us, send_pts_us);
        assert!(
            packet.client_send_pts_us >= packet.client_capture_pts_us,
            "enqueue/send stamp must be on or after the shared-clock capture estimate"
        );
        let capture_to_enqueue = Duration::from_micros(
            packet
                .client_send_pts_us
                .saturating_sub(packet.client_capture_pts_us),
        );
        assert_eq!(
            capture_to_enqueue, enqueue_age,
            "enqueue timing metadata should stay anchored to the pre-pop stamp"
        );
        assert!(
            packet.client_queue_age_ms >= duration_ms_u32(enqueue_age).saturating_add(4),
            "queue age should include the simulated async pop delay without mutating send timing"
        );
    }

    #[test]
    /// Keeps `video_timing_metadata_is_stamped_before_async_queue_pop` explicit because it sits on the live uplink path, where stale media must be dropped instead of queued into latency.
    /// Inputs are the typed parameters; output is the return value or side effect.
    fn video_timing_metadata_is_stamped_before_async_queue_pop() {
        std::thread::sleep(Duration::from_millis(5));
        let packet_pts_us = crate::live_capture_clock::capture_pts_us().saturating_sub(3_000);
        let mut packet = VideoPacket {
            pts: packet_pts_us,
            ..VideoPacket::default()
        };

        let enqueue_age = stamp_video_timing_metadata_at_enqueue(&mut packet);
        let capture_pts_us = packet.client_capture_pts_us;
        let send_pts_us = packet.client_send_pts_us;
        std::thread::sleep(Duration::from_millis(5));
        attach_video_queue_metadata(
            &mut packet,
            4,
            enqueue_age.saturating_add(Duration::from_millis(5)),
        );

        assert!(packet.seq > 0);
        assert_eq!(packet.client_queue_depth, 4);
        assert!(packet.client_queue_age_ms >= 5);
        assert_eq!(packet.client_capture_pts_us, capture_pts_us);
        assert_eq!(packet.client_send_pts_us, send_pts_us);
        assert!(
            packet.client_send_pts_us >= packet.client_capture_pts_us,
            "enqueue/send stamp must be on or after the shared-clock capture estimate"
        );
        let capture_to_enqueue = Duration::from_micros(
            packet
                .client_send_pts_us
                .saturating_sub(packet.client_capture_pts_us),
        );
        assert_eq!(
            capture_to_enqueue, enqueue_age,
            "enqueue timing metadata should stay anchored to the pre-pop stamp"
        );
        assert!(
            packet.client_queue_age_ms >= duration_ms_u32(enqueue_age).saturating_add(4),
            "queue age should include the simulated async pop delay without mutating send timing"
        );
    }

    #[test]
    /// Keeps `stale_source_timestamps_are_clamped_before_bundling` explicit because it sits on the live uplink path, where stale media must be dropped instead of queued into latency.
    /// Inputs are the typed parameters; output is the return value or side effect.
    fn stale_source_timestamps_are_clamped_before_bundling() {
        let enqueue_pts_us = crate::live_capture_clock::capture_pts_us();
        let stale_pts_us = enqueue_pts_us.saturating_sub(30_000_000);
        let mut audio = AudioPacket {
            pts: stale_pts_us,
            ..AudioPacket::default()
        };
        let mut video = VideoPacket {
            pts: stale_pts_us,
            ..VideoPacket::default()
        };

        let audio_age = stamp_audio_timing_metadata_at_enqueue(&mut audio);
        let video_age = stamp_video_timing_metadata_at_enqueue(&mut video);

        assert_eq!(audio.pts, audio.client_capture_pts_us);
        assert_eq!(video.pts, video.client_capture_pts_us);
        assert!(
            audio_age <= crate::live_capture_clock::upstream_source_lag_cap(),
            "audio capture timestamp should not resurrect stale source timing"
        );
        assert!(
            video_age <= crate::live_capture_clock::upstream_source_lag_cap(),
            "video capture timestamp should not resurrect stale source timing"
        );
    }

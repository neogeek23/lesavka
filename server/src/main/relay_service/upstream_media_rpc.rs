impl Handler {
    /// Accept client-bundled webcam and microphone packets on the v2 upstream path.
    async fn stream_webcam_media_rpc(
        &self,
        req: Request<tonic::Streaming<UpstreamMediaBundle>>,
    ) -> Result<Response<ReceiverStream<Result<Empty, Status>>>, Status> {
        let rpc_id = runtime_support::next_stream_id();
        let camera_cfg = camera::current_camera_config();
        let microphone_lease = self.upstream_media_rt.activate_microphone();
        let camera_lease = self.upstream_media_rt.activate_camera();
        info!(
            rpc_id,
            session_id = camera_lease.session_id,
            camera_generation = camera_lease.generation,
            microphone_generation = microphone_lease.generation,
            output = camera_cfg.output.as_str(),
            codec = camera_cfg.codec.as_str(),
            width = camera_cfg.width,
            height = camera_cfg.height,
            fps = camera_cfg.fps,
            "📦 stream_webcam_media v2 opened"
        );
        let (camera_session_id, relay, _relay_reused) =
            match self.camera_rt.activate(&camera_cfg).await {
                Ok(active) => active,
                Err(err) => {
                    self.upstream_media_rt.close_camera(camera_lease.generation);
                    self.upstream_media_rt.close_microphone(microphone_lease.generation);
                    return Err(err);
                }
            };
        let Some(microphone_sink_permit) = self
            .upstream_media_rt
            .reserve_microphone_sink(microphone_lease.generation)
            .await
        else {
            self.upstream_media_rt.close_camera(camera_lease.generation);
            self.upstream_media_rt.close_microphone(microphone_lease.generation);
            return Err(Status::aborted(
                "v2 bundled media stream superseded before microphone sink became available",
            ));
        };
        let uac_dev = std::env::var("LESAVKA_UAC_DEV").unwrap_or_else(|_| "hw:UAC2Gadget,0".into());
        let mut sink = runtime_support::open_voice_with_retry(&uac_dev)
            .await
            .map_err(|e| {
                self.upstream_media_rt.close_camera(camera_lease.generation);
                self.upstream_media_rt.close_microphone(microphone_lease.generation);
                Status::internal(format!("{e:#}"))
            })?;
        let camera_rt = self.camera_rt.clone();
        let upstream_media_rt = self.upstream_media_rt.clone();
        let (tx, rx) = tokio::sync::mpsc::channel(1);

        tokio::spawn(async move {
            let _microphone_sink_permit = microphone_sink_permit;
            let mut inbound = req.into_inner();
            let mut clock = MediaV2Clock::default();
            let mut last_bundle_session_id = None;
            let mut last_bundle_seq = None;
            let mut video_presented_once = false;
            let mut outcome = "aborted";

            while let Some(bundle_result) = inbound.next().await {
                let mut bundle = match bundle_result {
                    Ok(bundle) => bundle,
                    Err(err) => {
                        warn!(
                            rpc_id,
                            session_id = camera_lease.session_id,
                            "📦 stream_webcam_media v2 inbound error before clean EOF: {err}"
                        );
                        break;
                    }
                };
                if !camera_rt.is_active(camera_session_id)
                    || !upstream_media_rt.is_camera_active(camera_lease.generation)
                    || !upstream_media_rt.is_microphone_active(microphone_lease.generation)
                {
                    outcome = "superseded";
                    break;
                }
                if last_bundle_session_id.is_some_and(|session_id| session_id != bundle.session_id) {
                    warn!(
                        rpc_id,
                        previous_session_id = last_bundle_session_id.unwrap_or_default(),
                        next_session_id = bundle.session_id,
                        "📦 v2 bundled client session changed; resetting local media clock"
                    );
                    clock = MediaV2Clock::default();
                    last_bundle_seq = None;
                }
                last_bundle_session_id = Some(bundle.session_id);
                if last_bundle_seq.is_some_and(|seq| bundle.seq <= seq) {
                    warn!(
                        rpc_id,
                        session_id = camera_lease.session_id,
                        client_bundle_session_id = bundle.session_id,
                        bundle_seq = bundle.seq,
                        previous_bundle_seq = last_bundle_seq.unwrap_or_default(),
                        "📦 v2 dropping duplicate/stale bundled packet"
                    );
                    continue;
                }
                last_bundle_seq = Some(bundle.seq);

                let Some(facts) = summarize_media_v2_bundle(&bundle) else {
                    continue;
                };
                if facts.has_audio && facts.has_video && facts.capture_span_us > MEDIA_V2_MAX_MIXED_CAPTURE_SPAN_US {
                    warn!(
                        rpc_id,
                        session_id = camera_lease.session_id,
                        client_bundle_session_id = bundle.session_id,
                        bundle_seq = bundle.seq,
                        span_ms = facts.capture_span_us / 1000,
                        "📦 v2 dropping mixed bundle with impossible A/V capture span"
                    );
                    continue;
                }
                for audio in &bundle.audio {
                    upstream_media_rt.record_client_timing(
                        UpstreamMediaKind::Microphone,
                        audio_client_timing(audio),
                    );
                }
                if let Some(video) = bundle.video.as_ref() {
                    upstream_media_rt.record_client_timing(
                        UpstreamMediaKind::Camera,
                        video_client_timing(video),
                    );
                }
                let (video_offset_us, audio_offset_us) = upstream_media_rt.playout_offsets();
                let Some(schedule) = media_v2_handoff_schedule(facts, audio_offset_us, video_offset_us) else {
                    if facts.has_video {
                        upstream_media_rt.record_video_freeze(
                            "v2 dropped stale bundled A/V before UVC/UAC handoff",
                        );
                    }
                    warn!(
                        rpc_id,
                        session_id = camera_lease.session_id,
                        client_bundle_session_id = bundle.session_id,
                        bundle_seq = bundle.seq,
                        max_queue_age_ms = facts.max_queue_age_ms,
                        "📦 v2 dropping whole bundle because it is already outside the freshness budget"
                    );
                    continue;
                };
                debug!(
                    rpc_id,
                    session_id = camera_lease.session_id,
                    client_bundle_session_id = bundle.session_id,
                    bundle_seq = bundle.seq,
                    max_queue_age_ms = facts.max_queue_age_ms,
                    common_delay_ms = schedule.common_delay.as_millis(),
                    relative_audio_delay_ms = schedule.relative_audio_delay.as_millis(),
                    relative_video_delay_ms = schedule.relative_video_delay.as_millis(),
                    audio_offset_us,
                    video_offset_us,
                    "📦 v2 scheduled bundled UAC/UVC handoff from one capture clock"
                );

                match (schedule.audio_due_at, schedule.video_due_at) {
                    (Some(audio_due_at), Some(video_due_at)) if audio_due_at <= video_due_at => {
                        push_media_v2_audio(
                            &mut bundle.audio,
                            &mut clock,
                            &mut sink,
                            &upstream_media_rt,
                            audio_due_at,
                        )
                        .await;
                        feed_media_v2_video(
                            bundle.video.take(),
                            &mut clock,
                            &relay,
                            &upstream_media_rt,
                            video_due_at,
                            &mut video_presented_once,
                            rpc_id,
                            camera_lease.session_id,
                            camera_session_id,
                        )
                        .await;
                    }
                    (Some(audio_due_at), Some(video_due_at)) => {
                        feed_media_v2_video(
                            bundle.video.take(),
                            &mut clock,
                            &relay,
                            &upstream_media_rt,
                            video_due_at,
                            &mut video_presented_once,
                            rpc_id,
                            camera_lease.session_id,
                            camera_session_id,
                        )
                        .await;
                        push_media_v2_audio(
                            &mut bundle.audio,
                            &mut clock,
                            &mut sink,
                            &upstream_media_rt,
                            audio_due_at,
                        )
                        .await;
                    }
                    (Some(audio_due_at), None) => {
                        push_media_v2_audio(
                            &mut bundle.audio,
                            &mut clock,
                            &mut sink,
                            &upstream_media_rt,
                            audio_due_at,
                        )
                        .await;
                    }
                    (None, Some(video_due_at)) => {
                        feed_media_v2_video(
                            bundle.video.take(),
                            &mut clock,
                            &relay,
                            &upstream_media_rt,
                            video_due_at,
                            &mut video_presented_once,
                            rpc_id,
                            camera_lease.session_id,
                            camera_session_id,
                        )
                        .await;
                    }
                    (None, None) => {}
                }
            }

            outcome = if outcome == "aborted" { "closed" } else { outcome };
            sink.finish();
            upstream_media_rt.close_camera(camera_lease.generation);
            upstream_media_rt.close_microphone(microphone_lease.generation);
            info!(
                rpc_id,
                session_id = camera_lease.session_id,
                camera_session_id,
                outcome,
                "📦 stream_webcam_media v2 lifecycle ended"
            );
            tx.send(Ok(Empty {})).await.ok();
            Ok::<(), Status>(())
        });

        Ok(Response::new(ReceiverStream::new(rx)))
    }
}

{
    fn spawn_raw_video_encoder(
        width: i32,
        height: i32,
        output_path: &Path,
        encode_fps: u32,
        encode_bitrate_kbit: u32,
    ) -> Result<std::process::Child, String> {
        let bitrate_arg = format!("{}k", encode_bitrate_kbit.max(800));
        let fps_arg = encode_fps.max(1).to_string();
        let video_size = format!("{}x{}", width.max(1), height.max(1));
        let output_arg = output_path.to_string_lossy().into_owned();
        Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgba",
                "-video_size",
                &video_size,
                "-framerate",
                &fps_arg,
                "-i",
                "-",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-r",
                &fps_arg,
                "-b:v",
                &bitrate_arg,
            ])
            .arg(&output_arg)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|err| format!("ffmpeg video encoder is unavailable: {err}"))
    }

    fn normalize_recording_frame(frame: PreviewFrameSnapshot) -> Result<(i32, i32, Vec<u8>), String> {
        let width = frame.width.max(0) as usize;
        let height = frame.height.max(0) as usize;
        if width == 0 || height == 0 {
            return Err("decoded preview frame had zero size".to_string());
        }
        let row_bytes = width.saturating_mul(4);
        let needed = row_bytes.saturating_mul(height);
        if frame.rgba.len() < needed && frame.stride == row_bytes {
            return Err("decoded preview frame was shorter than its declared size".to_string());
        }
        if frame.stride == row_bytes && frame.rgba.len() >= needed {
            return Ok((frame.width, frame.height, frame.rgba[..needed].to_vec()));
        }
        if frame.stride < row_bytes || frame.rgba.len() < frame.stride.saturating_mul(height) {
            return Err("decoded preview frame stride was inconsistent".to_string());
        }
        let mut rgba = Vec::with_capacity(needed);
        for row in 0..height {
            let start = row.saturating_mul(frame.stride);
            rgba.extend_from_slice(&frame.rgba[start..start + row_bytes]);
        }
        Ok((frame.width, frame.height, rgba))
    }

    fn finish_raw_video_encoder(
        child: &mut std::process::Child,
        frame_dir: &Path,
        output_path: &Path,
    ) -> Result<(), String> {
        let _ = child.stdin.take();
        let status = child
            .wait()
            .map_err(|err| format!("ffmpeg video encoder wait failed: {err}"))?;
        if !status.success() {
            return Err(format!(
                "ffmpeg failed while encoding {}; temporary data is still in {}",
                output_path.display(),
                frame_dir.display()
            ));
        }
        Ok(())
    }

    fn mux_recording_audio(
        video_path: &Path,
        output_path: &Path,
        audio_mode: EyeRecordAudioMode,
        audio_paths: &[PathBuf],
    ) -> Result<(), String> {
        let usable_audio_paths = validated_audio_paths(audio_mode, audio_paths)?;
        if usable_audio_paths.is_empty() {
            return Ok(());
        }
        let video_arg = video_path.to_string_lossy().into_owned();
        let output_arg = output_path.to_string_lossy().into_owned();
        let mut command = Command::new("ffmpeg");
        command.args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-i",
            &video_arg,
        ]);
        for audio_path in &usable_audio_paths {
            command.arg("-i").arg(audio_path);
        }
        if usable_audio_paths.len() > 1 {
            command.args([
                "-filter_complex",
                "[1:a][2:a]amix=inputs=2:duration=shortest:normalize=0[a]",
                "-map",
                "0:v:0",
                "-map",
                "[a]",
            ]);
        } else {
            command.args(["-map", "0:v:0", "-map", "1:a:0"]);
        }
        command.args(["-c:v", "copy", "-c:a", "aac", "-b:a", "160k", "-shortest"]);
        let mux = command
            .arg(&output_arg)
            .status()
            .map_err(|err| format!("ffmpeg is unavailable: {err}"))?;
        if !mux.success() {
            return Err(format!(
                "ffmpeg failed while adding audio to {}",
                output_path.display()
            ));
        }
        Ok(())
    }

    fn run_recording_worker(
        frame_tap: PreviewRecordingTap,
        control_rx: std::sync::mpsc::Receiver<RecordFrameTask>,
        frame_dir: PathBuf,
        output_path: PathBuf,
        encode_fps: u32,
        encode_bitrate_kbit: u32,
        audio_mode: EyeRecordAudioMode,
        audio_paths: Vec<PathBuf>,
    ) -> Result<PathBuf, String> {
        let needs_audio_mux = audio_mode != EyeRecordAudioMode::NoAudio;
        let video_output_path = if needs_audio_mux {
            frame_dir.join("recording-video.mp4")
        } else {
            output_path.clone()
        };
        let mut encoder: Option<std::process::Child> = None;
        let mut frame_size: Option<(i32, i32)> = None;
        let mut captured_frames = 0_u32;

        loop {
            match control_rx.try_recv() {
                Ok(RecordFrameTask::Finish) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    break;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }

            match frame_tap.recv_timeout(Duration::from_millis(50)) {
                Ok(frame) => {
                    let (width, height, rgba) = normalize_recording_frame(frame)?;
                    if let Some((expected_width, expected_height)) = frame_size {
                        if width != expected_width || height != expected_height {
                            continue;
                        }
                    } else {
                        frame_size = Some((width, height));
                        encoder = Some(spawn_raw_video_encoder(
                            width,
                            height,
                            &video_output_path,
                            encode_fps,
                            encode_bitrate_kbit,
                        )?);
                    }
                    let encoder = encoder
                        .as_mut()
                        .ok_or_else(|| "recording encoder did not start".to_string())?;
                    let stdin = encoder
                        .stdin
                        .as_mut()
                        .ok_or_else(|| "recording encoder stdin is closed".to_string())?;
                    std::io::Write::write_all(stdin, &rgba)
                        .map_err(|err| format!("recording encoder write failed: {err}"))?;
                    captured_frames = captured_frames.saturating_add(1);
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }

        if captured_frames < 2 {
            if let Some(mut child) = encoder {
                let _ = child.kill();
                let _ = child.wait();
            }
            let _ = std::fs::remove_dir_all(&frame_dir);
            return Err("need at least two captured frames to build a recording".to_string());
        }

        if let Some(mut child) = encoder {
            finish_raw_video_encoder(&mut child, &frame_dir, &video_output_path)?;
        }
        mux_recording_audio(
            &video_output_path,
            &output_path,
            audio_mode,
            &audio_paths,
        )?;
        if needs_audio_mux {
            let _ = std::fs::remove_file(&video_output_path);
        }
        let _ = std::fs::remove_dir_all(&frame_dir);
        Ok(output_path)
    }

    for monitor_id in 0..2 {
        let pane = widgets.display_panes[monitor_id].clone();
        let widgets_for_ui = widgets.clone();
        let save_state = Rc::new(RefCell::new(EyeRecordState::default()));
        sync_record_audio_button(&pane.record_audio_button, EyeRecordAudioMode::NoAudio, false);

        {
            let pane = pane.clone();
            let widgets = widgets_for_ui.clone();
            let save_state = Rc::clone(&save_state);
            let window_for_save = window.clone();
            pane.save_button.connect_clicked(move |_| {
                let chooser = gtk::FileChooserNative::new(
                    Some("Choose Eye Capture Folder"),
                    Some(&window_for_save),
                    gtk::FileChooserAction::SelectFolder,
                    Some("Select"),
                    Some("Cancel"),
                );
                chooser.set_modal(true);
                let save_state = Rc::clone(&save_state);
                let widgets = widgets.clone();
                let eye_name = pane.title.clone();
                chooser.connect_response(move |dialog, response| {
                    if response == gtk::ResponseType::Accept {
                        if let Some(folder) = dialog.file().and_then(|file| file.path()) {
                            save_state.borrow_mut().save_dir_override = Some(folder.clone());
                            widgets.status_label.set_text(&format!(
                                "{} saves now go to {}.",
                                eye_name,
                                folder.display()
                            ));
                        } else {
                            widgets.status_label.set_text(
                                "Capture folder selection did not return a filesystem path.",
                            );
                        }
                    }
                    dialog.destroy();
                });
                chooser.show();
            });
        }

        {
            let pane = pane.clone();
            let widgets = widgets_for_ui.clone();
            let save_state = Rc::clone(&save_state);
            pane.clip_button.connect_clicked(move |_| {
                let root = {
                    let borrowed = save_state.borrow();
                    match ensure_eye_capture_dir(borrowed.save_dir_override.as_deref(), "clips") {
                        Ok(path) => path,
                        Err(err) => {
                            widgets
                                .status_label
                                .set_text(&format!("Could not prepare capture folder: {err}"));
                            return;
                        }
                    }
                };

                let stem = format!("{}-clip-{}", eye_slug(&pane.title), timestamp_slug());
                let clip_path = unique_capture_path(&root, &stem, "png");
                match current_eye_texture(&pane.picture)
                    .and_then(|texture| save_texture_png(&texture, &clip_path))
                {
                    Ok(()) => {
                        widgets.status_label.set_text(&format!(
                            "{} clip saved to {}.",
                            pane.title,
                            clip_path.display()
                        ));
                    }
                    Err(err) => {
                        widgets
                            .status_label
                            .set_text(&format!("{} clip failed: {err}", pane.title));
                    }
                }
            });
        }

        {
            let pane = pane.clone();
            let widgets = widgets_for_ui.clone();
            let save_state = Rc::clone(&save_state);
            pane.record_audio_button.connect_clicked(move |button| {
                let mut state = save_state.borrow_mut();
                if state.recording_active {
                    sync_record_audio_button(button, state.audio_mode, true);
                    widgets.status_label.set_text(&format!(
                        "{} recording audio is locked at {} until recording stops.",
                        pane.title,
                        state.audio_mode.status_label()
                    ));
                    return;
                }
                state.audio_mode = state.audio_mode.next();
                sync_record_audio_button(button, state.audio_mode, false);
                widgets.status_label.set_text(&format!(
                    "{} next recording will include {}.",
                    pane.title,
                    state.audio_mode.status_label()
                ));
            });
        }

        {
            let pane = pane.clone();
            let widgets = widgets_for_ui.clone();
            let save_state = Rc::clone(&save_state);
            let state = Rc::clone(&state);
            let preview = preview.clone();
            let record_button = pane.record_button.clone();
            let record_audio_button = pane.record_audio_button.clone();
            record_button.connect_clicked(move |button| {
                if save_state.borrow().recording_active {
                    button.remove_css_class("recording-active");
                    let (finalize_rx, audio_mode) = {
                        let mut state = save_state.borrow_mut();
                        stop_audio_recording(&mut state.audio_recording);
                        if let Some(control_tx) = state.recording_control_tx.take() {
                            let _ = control_tx.send(RecordFrameTask::Finish);
                        }
                        state.recording_active = false;
                        state.frame_dir = None;
                        (state.finalize_rx.take(), state.audio_mode)
                    };
                    let Some(finalize_rx) = finalize_rx else {
                        button.set_label("⏺");
                        sync_record_audio_button(&record_audio_button, audio_mode, false);
                        widgets.status_label.set_text(&format!(
                            "{} recording stop failed: recording worker state was missing.",
                            pane.title
                        ));
                        return;
                    };

                    button.set_sensitive(false);
                    button.set_label("▰▰");
                    sync_record_audio_button(&record_audio_button, audio_mode, true);
                    let button = button.clone();
                    let record_audio_button = record_audio_button.clone();
                    let widgets = widgets.clone();
                    let pane_title = pane.title.clone();
                    glib::timeout_add_local(Duration::from_millis(100), move || {
                        match finalize_rx.try_recv() {
                            Ok(Ok(output)) => {
                                button.set_sensitive(true);
                                button.remove_css_class("recording-active");
                                button.set_label("⏺");
                                sync_record_audio_button(&record_audio_button, audio_mode, false);
                                widgets.status_label.set_text(&format!(
                                    "{} recording saved to {}.",
                                    pane_title,
                                    output.display()
                                ));
                                glib::ControlFlow::Break
                            }
                            Ok(Err(err)) => {
                                button.set_sensitive(true);
                                button.remove_css_class("recording-active");
                                button.set_label("⏺");
                                sync_record_audio_button(&record_audio_button, audio_mode, false);
                                widgets.status_label.set_text(&format!(
                                    "{} recording stop failed: {err}",
                                    pane_title,
                                ));
                                glib::ControlFlow::Break
                            }
                            Err(std::sync::mpsc::TryRecvError::Empty) => {
                                glib::ControlFlow::Continue
                            }
                            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                button.set_sensitive(true);
                                button.remove_css_class("recording-active");
                                button.set_label("⏺");
                                sync_record_audio_button(&record_audio_button, audio_mode, false);
                                widgets.status_label.set_text(&format!(
                                    "{} recording stop failed: recording worker disconnected.",
                                    pane_title
                                ));
                                glib::ControlFlow::Break
                            }
                        }
                    });
                    return;
                }

                let (record_fps, record_bitrate_kbit) = {
                    let state = state.borrow();
                    best_effort_recording_profile(&state, preview.as_deref(), monitor_id)
                };
                let recording_surface = match state.borrow().display_surface(monitor_id) {
                    DisplaySurface::Preview => PreviewSurface::Inline,
                    DisplaySurface::Window => PreviewSurface::Window,
                };
                let Some(frame_tap) = preview.as_ref().and_then(|preview| {
                    preview.start_recording_tap(monitor_id, recording_surface)
                }) else {
                    widgets.status_label.set_text(&format!(
                        "{} recording needs a live preview stream first.",
                        pane.title
                    ));
                    return;
                };
                let root = {
                    let borrowed = save_state.borrow();
                    match ensure_eye_capture_dir(borrowed.save_dir_override.as_deref(), "recordings") {
                        Ok(path) => path,
                        Err(err) => {
                            widgets
                                .status_label
                                .set_text(&format!("Could not prepare capture folder: {err}"));
                            return;
                        }
                    }
                };

                let recording_stem = format!("{}-record-{}", eye_slug(&pane.title), timestamp_slug());
                let output_path = unique_capture_path(&root, &recording_stem, "mp4");
                let frame_dir = root.join(format!("{}.frames", recording_stem));
                if let Err(err) = std::fs::create_dir_all(&frame_dir) {
                    widgets.status_label.set_text(&format!(
                        "{} record failed creating frame cache {}: {err}",
                        pane.title,
                        frame_dir.display()
                    ));
                    return;
                }
                let audio_mode = save_state.borrow().audio_mode;
                let audio_recording =
                    match start_eye_audio_recording(audio_mode, &frame_dir, &recording_stem) {
                        Ok(recording) => recording,
                        Err(err) => {
                            let _ = std::fs::remove_dir_all(&frame_dir);
                            widgets.status_label.set_text(&format!(
                                "{} record failed starting audio capture: {err}",
                                pane.title
                            ));
                            return;
                        }
                    };
                let audio_paths = audio_recording
                    .as_ref()
                    .map(EyeAudioRecording::audio_paths)
                    .unwrap_or_default();

                let (control_tx, control_rx) = std::sync::mpsc::channel::<RecordFrameTask>();
                let (result_tx, result_rx) = std::sync::mpsc::channel::<Result<PathBuf, String>>();
                let frame_dir_worker = frame_dir.clone();
                let output_path_worker = output_path.clone();
                std::thread::spawn(move || {
                        let result = run_recording_worker(
                        frame_tap,
                        control_rx,
                        frame_dir_worker,
                        output_path_worker,
                        record_fps,
                        record_bitrate_kbit,
                        audio_mode,
                        audio_paths,
                    );
                    let _ = result_tx.send(result);
                });

                {
                    let mut state = save_state.borrow_mut();
                    state.frame_dir = Some(frame_dir);
                    state.recording_control_tx = Some(control_tx);
                    state.finalize_rx = Some(result_rx);
                    state.audio_recording = audio_recording;
                    state.recording_active = true;
                }

                button.set_sensitive(true);
                button.add_css_class("recording-active");
                button.set_label("⏺");
                sync_record_audio_button(&record_audio_button, audio_mode, true);
                widgets.status_label.set_text(&format!(
                    "Recording {} at {} fps (~{} kbit, {})... press the record button again to finish.",
                    pane.title,
                    record_fps,
                    record_bitrate_kbit,
                    audio_mode.status_label()
                ));
            });
        }
    }
}

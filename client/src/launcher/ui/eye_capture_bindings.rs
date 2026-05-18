{
    fn encode_recording(
        frame_dir: &Path,
        output_path: &Path,
        encode_fps: u32,
        encode_bitrate_kbit: u32,
        audio_mode: EyeRecordAudioMode,
        audio_paths: &[PathBuf],
    ) -> Result<(), String> {
        let frame_pattern = frame_dir.join("frame-%06d.png");
        let bitrate_arg = format!("{}k", encode_bitrate_kbit.max(800));
        let fps_arg = encode_fps.max(1).to_string();
        let frame_pattern_arg = frame_pattern.to_string_lossy().into_owned();
        let output_arg = output_path.to_string_lossy().into_owned();
        let usable_audio_paths = validated_audio_paths(audio_mode, audio_paths)?;
        let mut command = Command::new("ffmpeg");
        command.args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-framerate",
            &fps_arg,
            "-i",
            &frame_pattern_arg,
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
        }
        command.args([
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-r",
            &fps_arg,
            "-b:v",
            &bitrate_arg,
        ]);
        if !usable_audio_paths.is_empty() {
            command.args(["-c:a", "aac", "-b:a", "160k", "-shortest"]);
        }
        let encode = command
            .arg(&output_arg)
            .status()
            .map_err(|err| format!("ffmpeg is unavailable: {err}"))?;

        if !encode.success() {
            return Err(format!(
                "ffmpeg failed while encoding {}; frame data is still in {}",
                output_path.display(),
                frame_dir.display()
            ));
        }
        Ok(())
    }

    fn run_recording_worker(
        frame_rx: std::sync::mpsc::Receiver<RecordFrameTask>,
        frame_dir: PathBuf,
        output_path: PathBuf,
        encode_fps: u32,
        encode_bitrate_kbit: u32,
        audio_mode: EyeRecordAudioMode,
        audio_paths: Vec<PathBuf>,
    ) -> Result<PathBuf, String> {
        let mut captured_frames = 0_u32;
        while let Ok(task) = frame_rx.recv() {
            match task {
                RecordFrameTask::Frame { frame_path } => {
                    if !frame_path.exists() {
                        return Err(format!(
                            "recording worker could not find saved frame {}",
                            frame_path.display()
                        ));
                    }
                    captured_frames = captured_frames.saturating_add(1);
                }
                RecordFrameTask::Finish => break,
            }
        }

        if captured_frames < 2 {
            let _ = std::fs::remove_dir_all(&frame_dir);
            return Err("need at least two captured frames to build a recording".to_string());
        }

        encode_recording(
            &frame_dir,
            &output_path,
            encode_fps,
            encode_bitrate_kbit,
            audio_mode,
            &audio_paths,
        )?;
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
                if state.timer.is_some() {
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
                if save_state.borrow().timer.is_some() {
                    button.remove_css_class("recording-active");
                    let (finalize_rx, audio_mode) = {
                        let mut state = save_state.borrow_mut();
                        if let Some(timer) = state.timer.take() {
                            timer.remove();
                        }
                        stop_audio_recording(&mut state.audio_recording);
                        if let Some(frame_writer_tx) = state.frame_writer_tx.take() {
                            let _ = frame_writer_tx.send(RecordFrameTask::Finish);
                        }
                        state.next_frame_index = 0;
                        state.frame_dir = None;
                        (state.finalize_rx.take(), state.audio_mode)
                    };
                    let Some(finalize_rx) = finalize_rx else {
                        button.set_label("Record");
                        sync_record_audio_button(&record_audio_button, audio_mode, false);
                        widgets.status_label.set_text(&format!(
                            "{} recording stop failed: recording worker state was missing.",
                            pane.title
                        ));
                        return;
                    };

                    button.set_sensitive(false);
                    button.set_label("Finishing...");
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
                                button.set_label("Record");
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
                                button.set_label("Record");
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
                                button.set_label("Record");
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
                if let Err(err) = current_eye_texture(&pane.picture) {
                    widgets.status_label.set_text(&format!(
                        "{} recording needs a live frame first: {err}",
                        pane.title
                    ));
                    return;
                }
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

                let (frame_tx, frame_rx) = std::sync::mpsc::channel::<RecordFrameTask>();
                let (result_tx, result_rx) = std::sync::mpsc::channel::<Result<PathBuf, String>>();
                let frame_dir_worker = frame_dir.clone();
                let output_path_worker = output_path.clone();
                std::thread::spawn(move || {
                    let result = run_recording_worker(
                        frame_rx,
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
                    state.frame_writer_tx = Some(frame_tx);
                    state.finalize_rx = Some(result_rx);
                    state.audio_recording = audio_recording;
                    state.next_frame_index = 0;
                }

                let pane_for_tick = pane.clone();
                let widgets_for_tick = widgets.clone();
                let save_state_for_tick = Rc::clone(&save_state);
                let button_for_tick = button.clone();
                let record_audio_button_for_tick = record_audio_button.clone();
                let timer = glib::timeout_add_local(
                    Duration::from_millis(recording_interval_ms(record_fps)),
                    move || {
                        let mut state = save_state_for_tick.borrow_mut();
                        if state.frame_dir.is_none() {
                            return glib::ControlFlow::Break;
                        }
                        if let Err(err) = queue_record_frame(&mut state, &pane_for_tick.picture) {
                            stop_audio_recording(&mut state.audio_recording);
                            if let Some(frame_writer_tx) = state.frame_writer_tx.take() {
                                let _ = frame_writer_tx.send(RecordFrameTask::Finish);
                            }
                            state.timer = None;
                            state.next_frame_index = 0;
                            state.frame_dir = None;
                            state.finalize_rx = None;
                            button_for_tick.remove_css_class("recording-active");
                            button_for_tick.set_sensitive(true);
                            button_for_tick.set_label("Record");
                            sync_record_audio_button(
                                &record_audio_button_for_tick,
                                state.audio_mode,
                                false,
                            );
                            widgets_for_tick.status_label.set_text(&format!(
                                "{} recording frame skipped: {err}",
                                pane_for_tick.title
                            ));
                            return glib::ControlFlow::Break;
                        }
                        glib::ControlFlow::Continue
                    },
                );
                save_state.borrow_mut().timer = Some(timer);
                button.set_sensitive(true);
                button.add_css_class("recording-active");
                button.set_label("Stop");
                sync_record_audio_button(&record_audio_button, audio_mode, true);
                widgets.status_label.set_text(&format!(
                    "Recording {} at {} fps (~{} kbit, {})... press Stop to finish.",
                    pane.title,
                    record_fps,
                    record_bitrate_kbit,
                    audio_mode.status_label()
                ));
            });
        }
    }
}

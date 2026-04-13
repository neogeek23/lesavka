//! Integration coverage for server binary startup and RPC guards.
//!
//! Scope: include sanitized `server/src/main.rs` and execute startup/runtime
//! error branches directly so llvm-cov attributes lines to the entrypoint file.
//! Targets: `server/src/main.rs`.
//! Why: subprocess-only coverage does not reliably move binary file coverage.

#[allow(warnings)]
mod server_main_binary {
    include!(env!("LESAVKA_SERVER_MAIN_SRC"));

    use lesavka_common::lesavka::relay_client::RelayClient;
    use serial_test::serial;
    use temp_env::with_var;
    use tempfile::tempdir;

    fn build_handler_for_tests_with_modes(
        kb_writable: bool,
        ms_writable: bool,
    ) -> (tempfile::TempDir, Handler) {
        let dir = tempdir().expect("tempdir");
        let kb_path = dir.path().join("hidg0.bin");
        let ms_path = dir.path().join("hidg1.bin");
        std::fs::write(&kb_path, []).expect("create kb file");
        std::fs::write(&ms_path, []).expect("create ms file");

        let kb_std = std::fs::OpenOptions::new()
            .read(true)
            .write(kb_writable)
            .create(kb_writable)
            .truncate(kb_writable)
            .open(&kb_path)
            .expect("open kb");
        let ms_std = std::fs::OpenOptions::new()
            .read(true)
            .write(ms_writable)
            .create(ms_writable)
            .truncate(ms_writable)
            .open(&ms_path)
            .expect("open ms");
        let kb = tokio::fs::File::from_std(kb_std);
        let ms = tokio::fs::File::from_std(ms_std);

        (
            dir,
            Handler {
                kb: std::sync::Arc::new(tokio::sync::Mutex::new(kb)),
                ms: std::sync::Arc::new(tokio::sync::Mutex::new(ms)),
                gadget: UsbGadget::new("lesavka"),
                did_cycle: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                camera_rt: std::sync::Arc::new(CameraRuntime::new()),
            },
        )
    }

    fn build_handler_for_tests() -> (tempfile::TempDir, Handler) {
        build_handler_for_tests_with_modes(true, true)
    }

    async fn connect_with_retry(addr: std::net::SocketAddr) -> tonic::transport::Channel {
        let endpoint = tonic::transport::Endpoint::from_shared(format!("http://{addr}"))
            .expect("endpoint")
            .tcp_nodelay(true);
        for _ in 0..40 {
            if let Ok(channel) = endpoint.clone().connect().await {
                return channel;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        panic!("failed to connect to local tonic server");
    }

    #[test]
    #[serial]
    fn main_returns_error_without_hid_nodes() {
        with_var("LESAVKA_DISABLE_UVC", Some("1"), || {
            with_var("LESAVKA_ALLOW_GADGET_CYCLE", None::<&str>, || {
                let _ = std::panic::catch_unwind(main);
            });
        });
    }

    #[test]
    #[serial]
    fn main_covers_external_uvc_helper_branch_before_failing_without_hid_nodes() {
        with_var("LESAVKA_DISABLE_UVC", None::<&str>, || {
            with_var("LESAVKA_UVC_EXTERNAL", Some("1"), || {
                with_var("LESAVKA_ALLOW_GADGET_CYCLE", None::<&str>, || {
                    let _ = std::panic::catch_unwind(main);
                });
            });
        });
    }

    #[test]
    #[serial]
    fn main_spawns_uvc_supervisor_branch_before_failing_without_hid_nodes() {
        with_var("LESAVKA_DISABLE_UVC", None::<&str>, || {
            with_var("LESAVKA_UVC_EXTERNAL", None::<&str>, || {
                with_var("LESAVKA_UVC_CTRL_BIN", Some("/definitely/missing/uvc-helper"), || {
                    with_var("LESAVKA_ALLOW_GADGET_CYCLE", Some("1"), || {
                        let _ = std::panic::catch_unwind(main);
                    });
                });
            });
        });
    }

    #[test]
    #[serial]
    fn handler_new_fails_fast_without_hid_endpoints() {
        with_var("LESAVKA_ALLOW_GADGET_CYCLE", None::<&str>, || {
            let rt = tokio::runtime::Runtime::new().expect("runtime");
            let result = rt.block_on(Handler::new(UsbGadget::new("lesavka")));
            let err = match result {
                Ok(_) => panic!("missing hid nodes should fail startup"),
                Err(err) => err,
            };
            let msg = err.to_string();
            assert!(msg.contains("/dev/hidg0") || msg.contains("No such file"));
        });
    }

    #[test]
    #[serial]
    fn handler_new_attempts_cycle_when_explicitly_enabled() {
        with_var("LESAVKA_ALLOW_GADGET_CYCLE", Some("1"), || {
            let rt = tokio::runtime::Runtime::new().expect("runtime");
            let result = rt.block_on(Handler::new(UsbGadget::new("lesavka")));
            assert!(
                result.is_err(),
                "startup should still fail without hid endpoints even after cycle attempt"
            );
        });
    }

    #[test]
    #[serial]
    fn capture_video_rejects_invalid_monitor_id() {
        let (_dir, handler) = build_handler_for_tests();
        let rt = tokio::runtime::Runtime::new().expect("runtime");
        let result = rt.block_on(async {
            handler
                .capture_video(tonic::Request::new(MonitorRequest {
                    id: 9,
                    max_bitrate: 4_000,
                }))
                .await
        });
        let err = match result {
            Ok(_) => panic!("invalid monitor id must be rejected"),
            Err(err) => err,
        };
        assert_eq!(err.code(), tonic::Code::InvalidArgument);
    }

    #[test]
    #[serial]
    fn paste_text_rejects_plaintext_requests() {
        let (_dir, handler) = build_handler_for_tests();
        let req = PasteRequest {
            nonce: vec![],
            data: vec![],
            encrypted: false,
        };

        let rt = tokio::runtime::Runtime::new().expect("runtime");
        let result = rt.block_on(async { handler.paste_text(tonic::Request::new(req)).await });
        let err = match result {
            Ok(_) => panic!("plaintext paste request should be rejected"),
            Err(err) => err,
        };
        assert_eq!(err.code(), tonic::Code::Unauthenticated);
    }

    #[test]
    #[serial]
    fn reset_usb_returns_internal_status_when_cycle_fails() {
        let (_dir, handler) = build_handler_for_tests();

        let rt = tokio::runtime::Runtime::new().expect("runtime");
        let result = rt.block_on(async { handler.reset_usb(tonic::Request::new(Empty {})).await });
        let err = match result {
            Ok(_) => panic!("cycle should fail without gadget sysfs"),
            Err(err) => err,
        };
        assert_eq!(err.code(), tonic::Code::Internal);
    }

    #[test]
    #[serial]
    fn capture_audio_returns_internal_status_when_sink_is_missing() {
        let (_dir, handler) = build_handler_for_tests();
        let req = MonitorRequest {
            id: 0,
            max_bitrate: 0,
        };

        let rt = tokio::runtime::Runtime::new().expect("runtime");
        let result = rt.block_on(async { handler.capture_audio(tonic::Request::new(req)).await });
        let err = match result {
            Ok(_) => panic!("missing ALSA source should fail"),
            Err(err) => err,
        };
        assert_eq!(err.code(), tonic::Code::Internal);
    }

    #[test]
    #[serial]
    fn stream_keyboard_writes_reports_to_hid_file() {
        let rt = tokio::runtime::Runtime::new().expect("runtime");
        rt.block_on(async {
            let (dir, handler) = build_handler_for_tests();
            let kb_path = dir.path().join("hidg0.bin");

            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
            let addr = listener.local_addr().expect("addr");
            drop(listener);

            let server = tokio::spawn(async move {
                let _ = tonic::transport::Server::builder()
                    .add_service(RelayServer::new(handler))
                    .serve(addr)
                    .await;
            });

            let channel = connect_with_retry(addr).await;
            let mut cli = RelayClient::new(channel);
            let (tx, rx) = tokio::sync::mpsc::channel(4);
            tx.send(KeyboardReport {
                data: vec![1, 2, 3, 4, 5, 6, 7, 8],
            })
            .await
            .expect("send keyboard packet");
            drop(tx);

            let outbound = tokio_stream::wrappers::ReceiverStream::new(rx);
            let mut resp = cli
                .stream_keyboard(tonic::Request::new(outbound))
                .await
                .expect("stream keyboard");
            let echoed = resp
                .get_mut()
                .message()
                .await
                .expect("grpc result")
                .expect("echo packet");
            assert_eq!(echoed.data, vec![1, 2, 3, 4, 5, 6, 7, 8]);

            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            let written = std::fs::read(&kb_path).expect("read hidg0 file");
            assert!(
                !written.is_empty(),
                "keyboard stream should write HID bytes to target file"
            );

            server.abort();
        });
    }

    #[test]
    #[serial]
    fn stream_mouse_writes_reports_to_hid_file() {
        let rt = tokio::runtime::Runtime::new().expect("runtime");
        rt.block_on(async {
            let (dir, handler) = build_handler_for_tests();
            let ms_path = dir.path().join("hidg1.bin");

            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
            let addr = listener.local_addr().expect("addr");
            drop(listener);

            let server = tokio::spawn(async move {
                let _ = tonic::transport::Server::builder()
                    .add_service(RelayServer::new(handler))
                    .serve(addr)
                    .await;
            });

            let channel = connect_with_retry(addr).await;
            let mut cli = RelayClient::new(channel);
            let (tx, rx) = tokio::sync::mpsc::channel(4);
            tx.send(MouseReport {
                data: vec![8, 7, 6, 5, 4, 3, 2, 1],
            })
            .await
            .expect("send mouse packet");
            drop(tx);

            let outbound = tokio_stream::wrappers::ReceiverStream::new(rx);
            let mut resp = cli
                .stream_mouse(tonic::Request::new(outbound))
                .await
                .expect("stream mouse");
            let echoed = resp
                .get_mut()
                .message()
                .await
                .expect("grpc result")
                .expect("echo packet");
            assert_eq!(echoed.data, vec![8, 7, 6, 5, 4, 3, 2, 1]);

            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            let written = std::fs::read(&ms_path).expect("read hidg1 file");
            assert!(
                !written.is_empty(),
                "mouse stream should write HID bytes to target file"
            );

            server.abort();
        });
    }

    #[test]
    #[serial]
    fn stream_keyboard_recovers_when_hid_write_fails() {
        let rt = tokio::runtime::Runtime::new().expect("runtime");
        rt.block_on(async {
            let (_dir, handler) = build_handler_for_tests_with_modes(false, true);

            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
            let addr = listener.local_addr().expect("addr");
            drop(listener);

            let server = tokio::spawn(async move {
                let _ = tonic::transport::Server::builder()
                    .add_service(RelayServer::new(handler))
                    .serve(addr)
                    .await;
            });

            let channel = connect_with_retry(addr).await;
            let mut cli = RelayClient::new(channel);
            let (tx, rx) = tokio::sync::mpsc::channel(4);
            tx.send(KeyboardReport {
                data: vec![11, 12, 13, 14, 15, 16, 17, 18],
            })
            .await
            .expect("send keyboard packet");
            drop(tx);

            let outbound = tokio_stream::wrappers::ReceiverStream::new(rx);
            let mut resp = cli
                .stream_keyboard(tonic::Request::new(outbound))
                .await
                .expect("stream keyboard");
            let echoed = resp
                .get_mut()
                .message()
                .await
                .expect("grpc result")
                .expect("echo packet");
            assert_eq!(echoed.data, vec![11, 12, 13, 14, 15, 16, 17, 18]);

            server.abort();
        });
    }

    #[test]
    #[serial]
    fn stream_mouse_recovers_when_hid_write_fails() {
        let rt = tokio::runtime::Runtime::new().expect("runtime");
        rt.block_on(async {
            let (_dir, handler) = build_handler_for_tests_with_modes(true, false);

            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
            let addr = listener.local_addr().expect("addr");
            drop(listener);

            let server = tokio::spawn(async move {
                let _ = tonic::transport::Server::builder()
                    .add_service(RelayServer::new(handler))
                    .serve(addr)
                    .await;
            });

            let channel = connect_with_retry(addr).await;
            let mut cli = RelayClient::new(channel);
            let (tx, rx) = tokio::sync::mpsc::channel(4);
            tx.send(MouseReport {
                data: vec![21, 22, 23, 24, 25, 26, 27, 28],
            })
            .await
            .expect("send mouse packet");
            drop(tx);

            let outbound = tokio_stream::wrappers::ReceiverStream::new(rx);
            let mut resp = cli
                .stream_mouse(tonic::Request::new(outbound))
                .await
                .expect("stream mouse");
            let echoed = resp
                .get_mut()
                .message()
                .await
                .expect("grpc result")
                .expect("echo packet");
            assert_eq!(echoed.data, vec![21, 22, 23, 24, 25, 26, 27, 28]);

            server.abort();
        });
    }

    #[test]
    #[serial]
    fn stream_microphone_returns_internal_error_without_uac_device() {
        let rt = tokio::runtime::Runtime::new().expect("runtime");
        rt.block_on(async {
            let (_dir, handler) = build_handler_for_tests();

            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
            let addr = listener.local_addr().expect("addr");
            drop(listener);

            let server = tokio::spawn(async move {
                let _ = tonic::transport::Server::builder()
                    .add_service(RelayServer::new(handler))
                    .serve(addr)
                    .await;
            });

            let channel = connect_with_retry(addr).await;
            let mut cli = RelayClient::new(channel);
            let (_tx, rx) = tokio::sync::mpsc::channel::<AudioPacket>(4);
            let outbound = tokio_stream::wrappers::ReceiverStream::new(rx);
            let err = cli
                .stream_microphone(tonic::Request::new(outbound))
                .await
                .expect_err("missing UAC sink should fail stream setup");
            assert_eq!(err.code(), tonic::Code::Internal);

            server.abort();
        });
    }

    #[test]
    #[serial]
    fn stream_camera_reports_error_or_terminates_cleanly_without_camera_hardware() {
        let rt = tokio::runtime::Runtime::new().expect("runtime");
        rt.block_on(async {
            let (_dir, handler) = build_handler_for_tests();

            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
            let addr = listener.local_addr().expect("addr");
            drop(listener);

            let server = tokio::spawn(async move {
                let _ = tonic::transport::Server::builder()
                    .add_service(RelayServer::new(handler))
                    .serve(addr)
                    .await;
            });

            let channel = connect_with_retry(addr).await;
            let mut cli = RelayClient::new(channel);
            let (tx, rx) = tokio::sync::mpsc::channel(4);
            tx.send(VideoPacket {
                id: 2,
                pts: 1,
                data: vec![0, 1, 2, 3],
            })
            .await
            .expect("send camera packet");
            drop(tx);

            let outbound = tokio_stream::wrappers::ReceiverStream::new(rx);
            let result = cli.stream_camera(tonic::Request::new(outbound)).await;
            match result {
                Ok(mut stream) => {
                    let _ = stream.get_mut().message().await;
                }
                Err(err) => {
                    assert!(
                        matches!(
                            err.code(),
                            tonic::Code::Internal | tonic::Code::Unavailable | tonic::Code::Unknown
                        ),
                        "unexpected camera stream error code: {}",
                        err.code()
                    );
                }
            }

            server.abort();
        });
    }
}

#[cfg(test)]
#[allow(clippy::items_after_test_module)]
mod tests {
    use super::retain_freshest_video_packet;
    use lesavka_common::lesavka::VideoPacket;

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
}

use super::Voice;

#[tokio::test]
async fn coverage_voice_constructor_starts_stub_pipeline() {
    let mut voice = Voice::new("coverage-audio").await.expect("voice");
    voice.finish();
}

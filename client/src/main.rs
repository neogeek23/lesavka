//! main.rs — entry point for navka-client
#![forbid(unsafe_code)]

use anyhow::Result;
use navka_client::NavkaClientApp;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt::init();

    let mut app = NavkaClientApp::new()?;
    app.run().await
}

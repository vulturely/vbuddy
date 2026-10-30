//! Native executable entry point; workflows live in application services.
#[tokio::main]
async fn main() -> Result<(), fambud_simulator::application::Error> {
    fambud_simulator::cli::run().await
}

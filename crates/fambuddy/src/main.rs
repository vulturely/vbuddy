#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    fambuddy::server::run().await
}

use tracing_subscriber;
use trading_platform::{api, matching_engine::MatchingEngine, proto::matching_engine_server::MatchingEngineServer};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Initialize tracing
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .init();

    println!("Starting Eigen Trade Matching Engine...");

    // Start gRPC server
    let addr = "127.0.0.1:50051";
    api::start_server(addr).await?;

    Ok(())
}

pub mod types;
pub mod order_book;
pub mod matching_engine;
pub mod api;

// Include the generated protobuf code
pub mod proto {
    tonic::include_proto!("matching_engine");
}
use crate::matching_engine::MatchingEngine;
use crate::types::{Order, OrderId, Side, OrderType, OrderStatus, Execution};
use crate::proto::{
    matching_engine_server::{MatchingEngine as MatchingEngineService, MatchingEngineServer},
    SubmitOrderRequest, SubmitOrderResponse, CancelOrderRequest, CancelOrderResponse,
    GetOrderBookRequest, GetOrderBookResponse, SubscribeExecutionsRequest,
    Order as ProtoOrder, Execution as ProtoExecution, OrderBookSnapshot, PriceLevel,
    Side as ProtoSide, OrderType as ProtoOrderType, OrderStatus as ProtoOrderStatus,
};
use std::sync::Arc;
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::{Stream, StreamExt};
use tonic::{Request, Response, Status, Result as TonicResult};
use std::pin::Pin;

/// gRPC service implementation for the matching engine
pub struct MatchingEngineServiceImpl {
    engine: Arc<MatchingEngine>,
    execution_tx: broadcast::Sender<ProtoExecution>,
}

impl MatchingEngineServiceImpl {
    pub fn new() -> Self {
        let engine = Arc::new(MatchingEngine::new());
        let (execution_tx, _) = broadcast::channel(1000);
        
        // Set up execution listener to broadcast events
        let tx_clone = execution_tx.clone();
        engine.add_execution_listener(move |execution| {
            let proto_execution = execution_to_proto(execution);
            if let Err(e) = tx_clone.send(proto_execution) {
                tracing::warn!("Failed to broadcast execution: {}", e);
            }
        });

        MatchingEngineServiceImpl {
            engine,
            execution_tx,
        }
    }
}

#[tonic::async_trait]
impl MatchingEngineService for MatchingEngineServiceImpl {
    async fn submit_order(
        &self,
        request: Request<SubmitOrderRequest>,
    ) -> TonicResult<Response<SubmitOrderResponse>> {
        let req = request.into_inner();
        
        // Convert proto request to internal order
        let order = match proto_to_order(req) {
            Ok(order) => order,
            Err(e) => {
                return Ok(Response::new(SubmitOrderResponse {
                    order: None,
                    executions: vec![],
                    success: false,
                    error_message: e.to_string(),
                }));
            }
        };

        // Submit to matching engine
        match self.engine.submit_order(order.clone()) {
            Ok(executions) => {
                let proto_executions = executions.iter().map(execution_to_proto).collect();
                
                Ok(Response::new(SubmitOrderResponse {
                    order: Some(order_to_proto(&order)),
                    executions: proto_executions,
                    success: true,
                    error_message: String::new(),
                }))
            }
            Err(e) => {
                Ok(Response::new(SubmitOrderResponse {
                    order: Some(order_to_proto(&order)),
                    executions: vec![],
                    success: false,
                    error_message: e.to_string(),
                }))
            }
        }
    }

    async fn cancel_order(
        &self,
        request: Request<CancelOrderRequest>,
    ) -> TonicResult<Response<CancelOrderResponse>> {
        let req = request.into_inner();
        let order_id = OrderId::from_string(req.order_id);

        match self.engine.cancel_order(&order_id, &req.owner_id) {
            Ok(cancelled_order) => {
                Ok(Response::new(CancelOrderResponse {
                    success: true,
                    error_message: String::new(),
                    cancelled_order: Some(order_to_proto(&cancelled_order)),
                }))
            }
            Err(e) => {
                Ok(Response::new(CancelOrderResponse {
                    success: false,
                    error_message: e.to_string(),
                    cancelled_order: None,
                }))
            }
        }
    }

    async fn get_order_book(
        &self,
        request: Request<GetOrderBookRequest>,
    ) -> TonicResult<Response<GetOrderBookResponse>> {
        let req = request.into_inner();
        
        if let Some(book) = self.engine.get_order_book(&req.instrument) {
            let (bids, asks) = book.get_depth(10); // Get top 10 levels
            
            let proto_bids = bids.into_iter().map(|(price, qty, count)| PriceLevel {
                price,
                quantity: qty,
                order_count: count as i32,
            }).collect();
            
            let proto_asks = asks.into_iter().map(|(price, qty, count)| PriceLevel {
                price,
                quantity: qty,
                order_count: count as i32,
            }).collect();

            let snapshot = OrderBookSnapshot {
                instrument: req.instrument,
                bids: proto_bids,
                asks: proto_asks,
                timestamp_ms: chrono::Utc::now().timestamp_millis(),
            };

            Ok(Response::new(GetOrderBookResponse {
                snapshot: Some(snapshot),
            }))
        } else {
            Err(Status::not_found(format!("Order book not found for instrument: {}", req.instrument)))
        }
    }

    type SubscribeExecutionsStream = Pin<Box<dyn Stream<Item = Result<ProtoExecution, Status>> + Send>>;

    async fn subscribe_executions(
        &self,
        request: Request<SubscribeExecutionsRequest>,
    ) -> TonicResult<Response<Self::SubscribeExecutionsStream>> {
        let _req = request.into_inner();
        let rx = self.execution_tx.subscribe();
        let stream = BroadcastStream::new(rx).map(|result| {
            result.map_err(|_| Status::internal("Stream error"))
        });
        
        Ok(Response::new(Box::pin(stream)))
    }
}

/// Convert protobuf request to internal Order type
fn proto_to_order(req: SubmitOrderRequest) -> anyhow::Result<Order> {
    let side = match req.side {
        1 => Side::Buy,
        2 => Side::Sell,
        _ => return Err(anyhow::anyhow!("Invalid side")),
    };

    let order_type = match req.order_type {
        1 => OrderType::Market,
        2 => OrderType::Limit,
        _ => return Err(anyhow::anyhow!("Invalid order type")),
    };

    let order = match order_type {
        OrderType::Market => Order::new_market(req.instrument, side, req.quantity, req.owner_id),
        OrderType::Limit => Order::new_limit(req.instrument, side, req.price, req.quantity, req.owner_id),
    };

    Ok(order)
}

/// Convert internal Order to protobuf
fn order_to_proto(order: &Order) -> ProtoOrder {
    let side = match order.side {
        Side::Buy => ProtoSide::Buy as i32,
        Side::Sell => ProtoSide::Sell as i32,
    };

    let order_type = match order.order_type {
        OrderType::Market => ProtoOrderType::Market as i32,
        OrderType::Limit => ProtoOrderType::Limit as i32,
    };

    let status = match order.status {
        OrderStatus::Pending => ProtoOrderStatus::Pending as i32,
        OrderStatus::PartiallyFilled => ProtoOrderStatus::PartiallyFilled as i32,
        OrderStatus::Filled => ProtoOrderStatus::Filled as i32,
        OrderStatus::Cancelled => ProtoOrderStatus::Cancelled as i32,
        OrderStatus::Rejected => ProtoOrderStatus::Rejected as i32,
    };

    ProtoOrder {
        order_id: order.order_id.0.clone(),
        instrument: order.instrument.clone(),
        side,
        order_type,
        price: order.price.unwrap_or(0.0),
        quantity: order.original_quantity,
        remaining_quantity: order.remaining_quantity,
        owner_id: order.owner_id.clone(),
        timestamp_ms: order.timestamp.timestamp_millis(),
        status,
    }
}

/// Convert internal Execution to protobuf
fn execution_to_proto(execution: &Execution) -> ProtoExecution {
    ProtoExecution {
        execution_id: execution.execution_id.clone(),
        buy_order_id: execution.buy_order_id.0.clone(),
        sell_order_id: execution.sell_order_id.0.clone(),
        instrument: execution.instrument.clone(),
        price: execution.price,
        quantity: execution.quantity,
        timestamp_ms: execution.timestamp.timestamp_millis(),
    }
}

/// Start the gRPC server
pub async fn start_server(addr: &str) -> Result<(), Box<dyn std::error::Error>> {
    use tonic::transport::Server;
    
    let addr = addr.parse()?;
    let matching_service = MatchingEngineServiceImpl::new();
    
    tracing::info!("Starting Matching Engine gRPC server on {}", addr);
    
    Server::builder()
        .add_service(MatchingEngineServer::new(matching_service))
        .serve(addr)
        .await?;

    Ok(())
}
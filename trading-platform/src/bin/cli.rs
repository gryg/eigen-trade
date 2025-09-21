use clap::{App, Arg, SubCommand};
use trading_platform::proto::{
    matching_engine_client::MatchingEngineClient,
    SubmitOrderRequest, CancelOrderRequest, GetOrderBookRequest, SubscribeExecutionsRequest,
    Side, OrderType,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let matches = App::new("Trading Platform CLI")
        .version("1.0")
        .about("CLI client for Eigen Trade matching engine")
        .arg(Arg::with_name("server")
            .long("server")
            .value_name("ADDRESS")
            .help("Server address")
            .default_value("http://127.0.0.1:50051"))
        .subcommand(SubCommand::with_name("submit")
            .about("Submit an order")
            .arg(Arg::with_name("instrument")
                .help("Trading instrument (e.g., BTC-USD)")
                .required(true)
                .index(1))
            .arg(Arg::with_name("side")
                .help("Order side: buy or sell")
                .required(true)
                .index(2))
            .arg(Arg::with_name("type")
                .help("Order type: limit or market")
                .required(true)
                .index(3))
            .arg(Arg::with_name("quantity")
                .help("Order quantity")
                .required(true)
                .index(4))
            .arg(Arg::with_name("owner")
                .help("Order owner ID")
                .required(true)
                .index(5))
            .arg(Arg::with_name("price")
                .long("price")
                .value_name("PRICE")
                .help("Limit order price (required for limit orders)")
                .takes_value(true)))
        .subcommand(SubCommand::with_name("cancel")
            .about("Cancel an order")
            .arg(Arg::with_name("order_id")
                .help("Order ID to cancel")
                .required(true)
                .index(1))
            .arg(Arg::with_name("owner")
                .help("Order owner ID")
                .required(true)
                .index(2)))
        .subcommand(SubCommand::with_name("book")
            .about("Get order book snapshot")
            .arg(Arg::with_name("instrument")
                .help("Trading instrument")
                .required(true)
                .index(1)))
        .subcommand(SubCommand::with_name("stream")
            .about("Stream live executions")
            .arg(Arg::with_name("instrument")
                .help("Trading instrument")
                .required(true)
                .index(1)))
        .get_matches();

    let server_addr = matches.value_of("server").unwrap().to_string();
    let mut client = MatchingEngineClient::connect(server_addr).await?;

    match matches.subcommand() {
        ("submit", Some(sub_m)) => {
            let instrument = sub_m.value_of("instrument").unwrap().to_string();
            let side_str = sub_m.value_of("side").unwrap();
            let type_str = sub_m.value_of("type").unwrap();
            let quantity: f64 = sub_m.value_of("quantity").unwrap().parse()?;
            let owner = sub_m.value_of("owner").unwrap().to_string();

            let side = match side_str.to_lowercase().as_str() {
                "buy" => Side::Buy as i32,
                "sell" => Side::Sell as i32,
                _ => {
                    eprintln!("Invalid side: {}. Use 'buy' or 'sell'", side_str);
                    return Ok(());
                }
            };

            let (order_type, price) = match type_str.to_lowercase().as_str() {
                "limit" => {
                    let price_val = sub_m.value_of("price")
                        .ok_or("Price is required for limit orders. Use --price <PRICE>")?
                        .parse::<f64>()?;
                    (OrderType::Limit as i32, Some(price_val))
                }
                "market" => (OrderType::Market as i32, None),
                _ => {
                    eprintln!("Invalid order type: {}. Use 'limit' or 'market'", type_str);
                    return Ok(());
                }
            };

            let request = tonic::Request::new(SubmitOrderRequest {
                instrument,
                side,
                order_type,
                price: price.unwrap_or(0.0),
                quantity,
                owner_id: owner,
            });

            match client.submit_order(request).await {
                Ok(response) => {
                    let resp = response.into_inner();
                    if resp.success {
                        println!("Order submitted successfully!");
                        if let Some(order) = resp.order {
                            println!("Order ID: {}", order.order_id);
                            println!("Status: {:?}", order.status);
                        }
                        if !resp.executions.is_empty() {
                            println!("Executions:");
                            for execution in resp.executions {
                                println!("  - {} @ {} qty: {}", 
                                    execution.execution_id, 
                                    execution.price, 
                                    execution.quantity);
                            }
                        }
                    } else {
                        println!("Order failed: {}", resp.error_message);
                    }
                }
                Err(e) => eprintln!("Error submitting order: {}", e),
            }
        }
        ("cancel", Some(sub_m)) => {
            let order_id = sub_m.value_of("order_id").unwrap().to_string();
            let owner = sub_m.value_of("owner").unwrap().to_string();

            let request = tonic::Request::new(CancelOrderRequest { order_id, owner_id: owner });

            match client.cancel_order(request).await {
                Ok(response) => {
                    let resp = response.into_inner();
                    if resp.success {
                        println!("Order cancelled successfully!");
                    } else {
                        println!("Failed to cancel order: {}", resp.error_message);
                    }
                }
                Err(e) => eprintln!("Error cancelling order: {}", e),
            }
        }
        ("book", Some(sub_m)) => {
            let instrument = sub_m.value_of("instrument").unwrap().to_string();

            let request = tonic::Request::new(GetOrderBookRequest { instrument });

            match client.get_order_book(request).await {
                Ok(response) => {
                    let resp = response.into_inner();
                    if let Some(book) = resp.snapshot {
                        println!("Order Book for {}", book.instrument);
                        
                        if !book.asks.is_empty() {
                            println!("Asks:");
                            for level in book.asks.iter().rev() {
                                println!("  {} @ {} ({} orders)", level.quantity, level.price, level.order_count);
                            }
                        }
                        
                        println!("---");
                        
                        if !book.bids.is_empty() {
                            println!("Bids:");
                            for level in &book.bids {
                                println!("  {} @ {} ({} orders)", level.quantity, level.price, level.order_count);
                            }
                        }
                        
                        if book.asks.is_empty() && book.bids.is_empty() {
                            println!("Order book is empty");
                        }
                    } else {
                        println!("No order book data available");
                    }
                }
                Err(e) => eprintln!("Error getting order book: {}", e),
            }
        }
        ("stream", Some(sub_m)) => {
            let instrument = sub_m.value_of("instrument").unwrap().to_string();

            let request = tonic::Request::new(SubscribeExecutionsRequest { 
                instrument, 
                owner_id: String::new() // Empty means all owners
            });

            match client.subscribe_executions(request).await {
                Ok(response) => {
                    let mut stream = response.into_inner();
                    println!("Streaming executions... (Ctrl+C to stop)");
                    
                    while let Some(execution_result) = stream.message().await? {
                        println!("Execution: {} @ {} qty: {} (buy: {}, sell: {})",
                            execution_result.execution_id,
                            execution_result.price,
                            execution_result.quantity,
                            execution_result.buy_order_id,
                            execution_result.sell_order_id);
                    }
                }
                Err(e) => eprintln!("Error streaming executions: {}", e),
            }
        }
        _ => {
            println!("Use --help to see available commands");
        }
    }

    Ok(())
}
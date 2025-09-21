use crate::order_book::OrderBook;
use crate::types::{Order, OrderId, Side, OrderType, OrderStatus, Execution};
use std::collections::HashMap;
use std::sync::RwLock;
use tracing::{info, warn};
use anyhow::{Result, anyhow};

/// Main matching engine that manages order books for multiple instruments
pub struct MatchingEngine {
    /// Order books by instrument
    order_books: RwLock<HashMap<String, OrderBook>>,
    /// All orders by order ID for quick lookup
    orders: RwLock<HashMap<OrderId, Order>>,
    /// Event listeners for executions
    execution_listeners: RwLock<Vec<Box<dyn Fn(&Execution) + Send + Sync>>>,
}

impl MatchingEngine {
    pub fn new() -> Self {
        MatchingEngine {
            order_books: RwLock::new(HashMap::new()),
            orders: RwLock::new(HashMap::new()),
            execution_listeners: RwLock::new(Vec::new()),
        }
    }

    /// Submit a new order to the matching engine
    pub fn submit_order(&self, mut order: Order) -> Result<Vec<Execution>> {
        info!(
            order_id = %order.order_id,
            instrument = %order.instrument,
            side = ?order.side,
            order_type = ?order.order_type,
            price = ?order.price,
            quantity = order.remaining_quantity,
            "Submitting order"
        );
        
        // Validate order
        self.validate_order(&order)?;

        // Get or create order book for the instrument
        {
            let mut books = self.order_books.write().unwrap();
            books.entry(order.instrument.clone())
                .or_insert_with(|| OrderBook::new(order.instrument.clone()));
        }

        // Perform matching
        let executions = match order.order_type {
            OrderType::Market => {
                self.process_market_order(&mut order)?
            }
            OrderType::Limit => {
                self.process_limit_order(&mut order)?
            }
        };

        // Store the order (if it still has remaining quantity)
        if order.remaining_quantity > 0.0 && order.status != OrderStatus::Cancelled {
            let mut orders = self.orders.write().unwrap();
            orders.insert(order.order_id.clone(), order);
        }

        // Emit execution events
        for execution in &executions {
            self.emit_execution(execution);
        }

        Ok(executions)
    }

    /// Cancel an existing order
    pub fn cancel_order(&self, order_id: &OrderId, owner_id: &str) -> Result<Order> {
        let mut orders = self.orders.write().unwrap();
        
        if let Some(mut order) = orders.remove(order_id) {
            // Verify ownership
            if order.owner_id != owner_id {
                orders.insert(order_id.clone(), order); // Put it back
                return Err(anyhow!("Unauthorized: order belongs to different owner"));
            }

            // Remove from order book
            if let Some(price) = order.price {
                let mut books = self.order_books.write().unwrap();
                if let Some(book) = books.get_mut(&order.instrument) {
                    book.remove_order(&order.order_id, order.side, price);
                }
            }

            order.status = OrderStatus::Cancelled;
            order.remaining_quantity = 0.0;

            info!(
                order_id = %order.order_id,
                instrument = %order.instrument,
                "Order cancelled"
            );

            Ok(order)
        } else {
            Err(anyhow!("Order not found: {}", order_id))
        }
    }

    /// Get order book snapshot for an instrument
    pub fn get_order_book(&self, instrument: &str) -> Option<OrderBook> {
        let books = self.order_books.read().unwrap();
        books.get(instrument).cloned()
    }

    /// Process a market order (matches immediately at best available prices)
    fn process_market_order(&self, order: &mut Order) -> Result<Vec<Execution>> {
        let mut executions = Vec::new();
        let mut books = self.order_books.write().unwrap();
        
        if let Some(book) = books.get_mut(&order.instrument) {
            match order.side {
                Side::Buy => {
                    // Buy market order matches against ask side (sell orders)
                    while order.remaining_quantity > 0.0 {
                        if let Some(best_ask_level) = book.best_ask_level() {
                            if !best_ask_level.orders.is_empty() {
                                let mut counter_order = best_ask_level.orders.pop_front().unwrap();
                                let execution = self.execute_trade(order, &mut counter_order)?;
                                executions.push(execution);

                                // Update the counter order
                                if counter_order.remaining_quantity > 0.0 {
                                    best_ask_level.orders.push_front(counter_order);
                                } else {
                                    // Remove filled order from orders map
                                    let mut orders = self.orders.write().unwrap();
                                    orders.remove(&counter_order.order_id);
                                }
                                
                                // Remove empty price levels
                                if best_ask_level.orders.is_empty() {
                                    let price = best_ask_level.price;
                                    book.asks.remove(&crate::order_book::Price(price));
                                }
                            } else {
                                // This level is empty, remove it and continue
                                let price = best_ask_level.price;
                                book.asks.remove(&crate::order_book::Price(price));
                            }
                        } else {
                            break; // No more ask levels
                        }
                    }
                }
                Side::Sell => {
                    // Sell market order matches against bid side (buy orders) 
                    while order.remaining_quantity > 0.0 {
                        if let Some(best_bid_level) = book.best_bid_level() {
                            if !best_bid_level.orders.is_empty() {
                                let mut counter_order = best_bid_level.orders.pop_front().unwrap();
                                let execution = self.execute_trade(&mut counter_order, order)?;
                                executions.push(execution);

                                // Update the counter order
                                if counter_order.remaining_quantity > 0.0 {
                                    best_bid_level.orders.push_front(counter_order);
                                } else {
                                    // Remove filled order from orders map
                                    let mut orders = self.orders.write().unwrap();
                                    orders.remove(&counter_order.order_id);
                                }
                                
                                // Remove empty price levels
                                if best_bid_level.orders.is_empty() {
                                    let price = best_bid_level.price;
                                    book.bids.remove(&crate::order_book::Price(price));
                                }
                            } else {
                                // This level is empty, remove it and continue
                                let price = best_bid_level.price;
                                book.bids.remove(&crate::order_book::Price(price));
                            }
                        } else {
                            break; // No more bid levels
                        }
                    }
                }
            }

            // Market orders that can't be fully filled are cancelled
            if order.remaining_quantity > 0.0 {
                order.status = OrderStatus::Cancelled;
                warn!(
                    order_id = %order.order_id,
                    remaining = order.remaining_quantity,
                    "Market order partially filled and cancelled - insufficient liquidity"
                );
            }
        }

        Ok(executions)
    }

    /// Process a limit order (matches if price crosses, otherwise rests in book)
    fn process_limit_order(&self, order: &mut Order) -> Result<Vec<Execution>> {
        let mut executions = Vec::new();
        let order_price = order.price.ok_or_else(|| anyhow!("Limit order must have price"))?;
        
        let mut books = self.order_books.write().unwrap();
        
        if let Some(book) = books.get_mut(&order.instrument) {
            match order.side {
                Side::Buy => {
                    // Buy limit order can match against asks at or below our price
                    while order.remaining_quantity > 0.0 && book.can_buy_match(order_price) {
                        if let Some(best_ask_level) = book.best_ask_level() {
                            if let Some(mut counter_order) = best_ask_level.orders.pop_front() {
                                let execution = self.execute_trade(order, &mut counter_order)?;
                                executions.push(execution);

                                // Update the counter order
                                if counter_order.remaining_quantity > 0.0 {
                                    best_ask_level.orders.push_front(counter_order);
                                } else {
                                    // Remove filled order from orders map
                                    let mut orders = self.orders.write().unwrap();
                                    orders.remove(&counter_order.order_id);
                                }
                            } else {
                                break;
                            }
                        } else {
                            break;
                        }
                    }

                    // Add remaining quantity to book
                    if order.remaining_quantity > 0.0 {
                        book.add_order(order.clone());
                    }
                }
                Side::Sell => {
                    // Sell limit order can match against bids at or above our price
                    while order.remaining_quantity > 0.0 && book.can_sell_match(order_price) {
                        if let Some(best_bid_level) = book.best_bid_level() {
                            if let Some(mut counter_order) = best_bid_level.orders.pop_front() {
                                let execution = self.execute_trade(&mut counter_order, order)?;
                                executions.push(execution);

                                // Update the counter order
                                if counter_order.remaining_quantity > 0.0 {
                                    best_bid_level.orders.push_front(counter_order);
                                } else {
                                    // Remove filled order from orders map
                                    let mut orders = self.orders.write().unwrap();
                                    orders.remove(&counter_order.order_id);
                                }
                            } else {
                                break;
                            }
                        } else {
                            break;
                        }
                    }

                    // Add remaining quantity to book
                    if order.remaining_quantity > 0.0 {
                        book.add_order(order.clone());
                    }
                }
            }
        }

        Ok(executions)
    }

    /// Execute a trade between two orders
    fn execute_trade(&self, buy_order: &mut Order, sell_order: &mut Order) -> Result<Execution> {
        // Determine trade quantity (minimum of both remaining quantities)
        let trade_quantity = buy_order.remaining_quantity.min(sell_order.remaining_quantity);
        
        // Trade price is always the price of the resting order (the one already in the book)
        // For market orders, we use the price of the limit order they're matching against
        let trade_price = if buy_order.timestamp < sell_order.timestamp {
            // Buy order was first, so it's resting - use its price if it has one, otherwise sell order's price
            buy_order.price.unwrap_or_else(|| sell_order.price.expect("At least one order must have a price"))
        } else {
            // Sell order was first, so it's resting - use its price if it has one, otherwise buy order's price  
            sell_order.price.unwrap_or_else(|| buy_order.price.expect("At least one order must have a price"))
        };

        // Update order quantities
        buy_order.fill(trade_quantity);
        sell_order.fill(trade_quantity);

        let execution = Execution::new(
            buy_order.order_id.clone(),
            sell_order.order_id.clone(),
            buy_order.instrument.clone(),
            trade_price,
            trade_quantity,
        );

        info!(
            execution_id = %execution.execution_id,
            buy_order = %execution.buy_order_id,
            sell_order = %execution.sell_order_id,
            price = trade_price,
            quantity = trade_quantity,
            "Trade executed"
        );

        Ok(execution)
    }

    /// Validate an order before processing
    fn validate_order(&self, order: &Order) -> Result<()> {
        if order.remaining_quantity <= 0.0 {
            return Err(anyhow!("Order quantity must be positive"));
        }

        if order.order_type == OrderType::Limit && order.price.is_none() {
            return Err(anyhow!("Limit order must have a price"));
        }

        if let Some(price) = order.price {
            if price <= 0.0 {
                return Err(anyhow!("Order price must be positive"));
            }
        }

        Ok(())
    }

    /// Add an execution listener
    pub fn add_execution_listener<F>(&self, listener: F) 
    where 
        F: Fn(&Execution) + Send + Sync + 'static,
    {
        let mut listeners = self.execution_listeners.write().unwrap();
        listeners.push(Box::new(listener));
    }

    /// Emit an execution event to all listeners
    fn emit_execution(&self, execution: &Execution) {
        let listeners = self.execution_listeners.read().unwrap();
        for listener in listeners.iter() {
            listener(execution);
        }
    }
}

impl Default for MatchingEngine {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_simple_limit_order_match() {
        let engine = MatchingEngine::new();
        
        // Add a sell order first
        let sell_order = Order::new_limit(
            "BTC-USD".to_string(),
            Side::Sell,
            50000.0,
            1.0,
            "seller".to_string(),
        );
        
        let executions = engine.submit_order(sell_order).unwrap();
        assert!(executions.is_empty()); // No match yet
        
        // Add a buy order that should match
        let buy_order = Order::new_limit(
            "BTC-USD".to_string(),
            Side::Buy,
            50000.0,
            1.0,
            "buyer".to_string(),
        );
        
        let executions = engine.submit_order(buy_order).unwrap();
        assert_eq!(executions.len(), 1);
        assert_eq!(executions[0].price, 50000.0);
        assert_eq!(executions[0].quantity, 1.0);
    }

    #[test]
    fn test_market_order() {
        let engine = MatchingEngine::new();
        
        // Add some sell orders to provide liquidity
        let sell1 = Order::new_limit("BTC-USD".to_string(), Side::Sell, 50000.0, 0.5, "seller1".to_string());
        let sell2 = Order::new_limit("BTC-USD".to_string(), Side::Sell, 50100.0, 0.5, "seller2".to_string());
        
        engine.submit_order(sell1).unwrap();
        engine.submit_order(sell2).unwrap();
        
        // Submit market buy order
        let market_buy = Order::new_market("BTC-USD".to_string(), Side::Buy, 1.0, "buyer".to_string());
        let executions = engine.submit_order(market_buy).unwrap();
        
        assert_eq!(executions.len(), 2); // Should match both sell orders
        assert_eq!(executions[0].price, 50000.0);
        assert_eq!(executions[0].quantity, 0.5);
        assert_eq!(executions[1].price, 50100.0);
        assert_eq!(executions[1].quantity, 0.5);
    }

    #[test]
    fn test_partial_fill() {
        let engine = MatchingEngine::new();
        
        // Add a small sell order
        let sell_order = Order::new_limit(
            "BTC-USD".to_string(),
            Side::Sell,
            50000.0,
            0.5,
            "seller".to_string(),
        );
        engine.submit_order(sell_order).unwrap();
        
        // Add a larger buy order
        let buy_order = Order::new_limit(
            "BTC-USD".to_string(),
            Side::Buy,
            50000.0,
            1.0,
            "buyer".to_string(),
        );
        
        let executions = engine.submit_order(buy_order).unwrap();
        assert_eq!(executions.len(), 1);
        assert_eq!(executions[0].quantity, 0.5); // Partial fill
        
        // Check that 0.5 of the buy order remains in the book
        let book = engine.get_order_book("BTC-USD").unwrap();
        assert_eq!(book.best_bid(), Some(50000.0));
    }

    #[test]
    fn test_order_cancellation() {
        let engine = MatchingEngine::new();
        
        let order = Order::new_limit(
            "BTC-USD".to_string(),
            Side::Buy,
            50000.0,
            1.0,
            "user1".to_string(),
        );
        let order_id = order.order_id.clone();
        
        // Submit order
        engine.submit_order(order).unwrap();
        
        // Cancel order
        let cancelled = engine.cancel_order(&order_id, "user1").unwrap();
        assert_eq!(cancelled.status, OrderStatus::Cancelled);
        
        // Order should be removed from book
        let book = engine.get_order_book("BTC-USD").unwrap();
        assert_eq!(book.best_bid(), None);
    }
}
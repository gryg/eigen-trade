use crate::types::{Order, OrderId, Side};
use std::collections::{BTreeMap, VecDeque};
use std::cmp::Ordering;
use tracing::{debug, warn};

/// Price type for ordering in the order book
/// For buy orders: higher price = higher priority
/// For sell orders: lower price = higher priority
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Price(pub f64);

impl Eq for Price {}

impl Ord for Price {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.partial_cmp(&other.0).unwrap_or(Ordering::Equal)
    }
}

/// A price level contains all orders at a specific price
#[derive(Debug, Clone)]
pub struct PriceLevel {
    pub price: f64,
    pub orders: VecDeque<Order>,
    pub total_quantity: f64,
}

impl PriceLevel {
    pub fn new(price: f64) -> Self {
        PriceLevel {
            price,
            orders: VecDeque::new(),
            total_quantity: 0.0,
        }
    }

    pub fn add_order(&mut self, order: Order) {
        self.total_quantity += order.remaining_quantity;
        self.orders.push_back(order);
    }

    pub fn remove_order(&mut self, order_id: &OrderId) -> Option<Order> {
        if let Some(pos) = self.orders.iter().position(|o| &o.order_id == order_id) {
            let order = self.orders.remove(pos)?;
            self.total_quantity -= order.remaining_quantity;
            Some(order)
        } else {
            None
        }
    }

    pub fn is_empty(&self) -> bool {
        self.orders.is_empty()
    }

    pub fn order_count(&self) -> usize {
        self.orders.len()
    }
}

/// Order book for a single instrument
#[derive(Debug, Clone)]
pub struct OrderBook {
    pub instrument: String,
    /// Buy orders: higher prices first (descending)
    pub bids: BTreeMap<Price, PriceLevel>,
    /// Sell orders: lower prices first (ascending)  
    pub asks: BTreeMap<Price, PriceLevel>,
}

impl OrderBook {
    pub fn new(instrument: String) -> Self {
        OrderBook {
            instrument,
            bids: BTreeMap::new(),
            asks: BTreeMap::new(),
        }
    }

    /// Get the best bid price (highest buy price)
    pub fn best_bid(&self) -> Option<f64> {
        self.bids.keys().next_back().map(|p| p.0)
    }

    /// Get the best ask price (lowest sell price)
    pub fn best_ask(&self) -> Option<f64> {
        self.asks.keys().next().map(|p| p.0)
    }

    /// Get the spread between best bid and ask
    #[allow(dead_code)]
    pub fn spread(&self) -> Option<f64> {
        match (self.best_bid(), self.best_ask()) {
            (Some(bid), Some(ask)) => Some(ask - bid),
            _ => None,
        }
    }

    /// Add an order to the appropriate side of the book
    pub fn add_order(&mut self, order: Order) {
        let price = Price(order.price.unwrap_or(0.0));
        let side = order.side;
        let instrument = &self.instrument;
        
        match side {
            Side::Buy => {
                self.bids
                    .entry(price)
                    .or_insert_with(|| PriceLevel::new(price.0))
                    .add_order(order);
            }
            Side::Sell => {
                self.asks
                    .entry(price)
                    .or_insert_with(|| PriceLevel::new(price.0))
                    .add_order(order);
            }
        }

        debug!(
            instrument = %instrument,
            side = ?side,
            price = price.0,
            "Added order to book"
        );
    }

    /// Remove an order from the book
    pub fn remove_order(&mut self, order_id: &OrderId, side: Side, price: f64) -> Option<Order> {
        let price_key = Price(price);
        
        let (side_map, side_name) = match side {
            Side::Buy => (&mut self.bids, "bid"),
            Side::Sell => (&mut self.asks, "ask"),
        };

        if let Some(level) = side_map.get_mut(&price_key) {
            let order = level.remove_order(order_id);
            
            // Remove empty price levels
            if level.is_empty() {
                side_map.remove(&price_key);
                debug!(
                    instrument = %self.instrument,
                    side = side_name,
                    price = price,
                    "Removed empty price level"
                );
            }
            
            order
        } else {
            warn!(
                instrument = %self.instrument,
                order_id = %order_id,
                side = side_name,
                price = price,
                "Order not found for removal"
            );
            None
        }
    }

    /// Get the best bid price level
    pub fn best_bid_level(&mut self) -> Option<&mut PriceLevel> {
        self.bids.values_mut().next_back()
    }

    /// Get the best ask price level
    pub fn best_ask_level(&mut self) -> Option<&mut PriceLevel> {
        self.asks.values_mut().next()
    }

    /// Check if a buy order can match with the current ask side
    pub fn can_buy_match(&self, price: f64) -> bool {
        if let Some(best_ask) = self.best_ask() {
            price >= best_ask
        } else {
            false
        }
    }

    /// Check if a sell order can match with the current bid side
    pub fn can_sell_match(&self, price: f64) -> bool {
        if let Some(best_bid) = self.best_bid() {
            price <= best_bid
        } else {
            false
        }
    }

    /// Get order book depth (top N levels)
    pub fn get_depth(&self, levels: usize) -> (Vec<(f64, f64, usize)>, Vec<(f64, f64, usize)>) {
        let bids: Vec<_> = self.bids
            .values()
            .rev()
            .take(levels)
            .map(|level| (level.price, level.total_quantity, level.order_count()))
            .collect();

        let asks: Vec<_> = self.asks
            .values()
            .take(levels)
            .map(|level| (level.price, level.total_quantity, level.order_count()))
            .collect();

        (bids, asks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_order_book_creation() {
        let book = OrderBook::new("BTC-USD".to_string());
        assert_eq!(book.instrument, "BTC-USD");
        assert!(book.bids.is_empty());
        assert!(book.asks.is_empty());
    }

    #[test]
    fn test_add_orders() {
        let mut book = OrderBook::new("BTC-USD".to_string());
        
        let buy_order = Order::new_limit(
            "BTC-USD".to_string(),
            Side::Buy,
            50000.0,
            1.0,
            "user1".to_string(),
        );
        
        let sell_order = Order::new_limit(
            "BTC-USD".to_string(),
            Side::Sell,
            51000.0,
            1.0,
            "user2".to_string(),
        );

        book.add_order(buy_order);
        book.add_order(sell_order);

        assert_eq!(book.best_bid(), Some(50000.0));
        assert_eq!(book.best_ask(), Some(51000.0));
        assert_eq!(book.spread(), Some(1000.0));
    }

    #[test]
    fn test_price_priority() {
        let mut book = OrderBook::new("BTC-USD".to_string());
        
        // Add buy orders with different prices
        let buy1 = Order::new_limit("BTC-USD".to_string(), Side::Buy, 50000.0, 1.0, "user1".to_string());
        let buy2 = Order::new_limit("BTC-USD".to_string(), Side::Buy, 50100.0, 1.0, "user2".to_string());
        let buy3 = Order::new_limit("BTC-USD".to_string(), Side::Buy, 49900.0, 1.0, "user3".to_string());

        book.add_order(buy1);
        book.add_order(buy2);
        book.add_order(buy3);

        // Best bid should be the highest price
        assert_eq!(book.best_bid(), Some(50100.0));
        
        // Add sell orders
        let sell1 = Order::new_limit("BTC-USD".to_string(), Side::Sell, 51000.0, 1.0, "user4".to_string());
        let sell2 = Order::new_limit("BTC-USD".to_string(), Side::Sell, 50900.0, 1.0, "user5".to_string());
        
        book.add_order(sell1);
        book.add_order(sell2);
        
        // Best ask should be the lowest price
        assert_eq!(book.best_ask(), Some(50900.0));
    }
}
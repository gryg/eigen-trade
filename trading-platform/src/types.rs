use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OrderId(pub String);

impl OrderId {
    pub fn new() -> Self {
        OrderId(format!("o-{}", Uuid::new_v4()))
    }
    
    pub fn from_string(s: String) -> Self {
        OrderId(s)
    }
}

impl fmt::Display for OrderId {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    Buy,
    Sell,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrderType {
    Market,
    Limit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrderStatus {
    Pending,
    PartiallyFilled,
    Filled,
    Cancelled,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Order {
    pub order_id: OrderId,
    pub instrument: String,
    pub side: Side,
    pub order_type: OrderType,
    pub price: Option<f64>, // None for market orders
    pub original_quantity: f64,
    pub remaining_quantity: f64,
    pub owner_id: String,
    pub timestamp: DateTime<Utc>,
    pub status: OrderStatus,
}

impl Order {
    pub fn new_limit(
        instrument: String,
        side: Side,
        price: f64,
        quantity: f64,
        owner_id: String,
    ) -> Self {
        Order {
            order_id: OrderId::new(),
            instrument,
            side,
            order_type: OrderType::Limit,
            price: Some(price),
            original_quantity: quantity,
            remaining_quantity: quantity,
            owner_id,
            timestamp: Utc::now(),
            status: OrderStatus::Pending,
        }
    }

    pub fn new_market(
        instrument: String,
        side: Side,
        quantity: f64,
        owner_id: String,
    ) -> Self {
        Order {
            order_id: OrderId::new(),
            instrument,
            side,
            order_type: OrderType::Market,
            price: None,
            original_quantity: quantity,
            remaining_quantity: quantity,
            owner_id,
            timestamp: Utc::now(),
            status: OrderStatus::Pending,
        }
    }

    #[allow(dead_code)]
    pub fn is_limit(&self) -> bool {
        self.order_type == OrderType::Limit
    }

    #[allow(dead_code)]
    pub fn is_market(&self) -> bool {
        self.order_type == OrderType::Market
    }

    pub fn is_filled(&self) -> bool {
        self.remaining_quantity == 0.0
    }

    pub fn fill(&mut self, quantity: f64) {
        self.remaining_quantity -= quantity;
        if self.is_filled() {
            self.status = OrderStatus::Filled;
        } else {
            self.status = OrderStatus::PartiallyFilled;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Execution {
    pub execution_id: String,
    pub buy_order_id: OrderId,
    pub sell_order_id: OrderId,
    pub instrument: String,
    pub price: f64,
    pub quantity: f64,
    pub timestamp: DateTime<Utc>,
}

impl Execution {
    pub fn new(
        buy_order_id: OrderId,
        sell_order_id: OrderId,
        instrument: String,
        price: f64,
        quantity: f64,
    ) -> Self {
        Execution {
            execution_id: format!("e-{}", Uuid::new_v4()),
            buy_order_id,
            sell_order_id,
            instrument,
            price,
            quantity,
            timestamp: Utc::now(),
        }
    }
}
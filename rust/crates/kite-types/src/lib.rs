//! Pure data types shared across crates. No behaviour.
//!
//! `instrument_token` is `u64` everywhere (maps to Postgres `BIGINT`), even though
//! current Kite tokens fit in u32 — keeps DB round-trips and lookups uniform.

use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;

/// Output of the binary tick parser.
#[derive(Debug, Clone, Serialize)]
pub struct Tick {
    pub instrument_token: u64,
    pub mode: TickMode,
    pub timestamp: DateTime<Utc>,
    pub ltp: f64,
    pub last_qty: Option<u32>,
    pub avg_price: Option<f64>,
    pub volume: Option<u64>,
    pub buy_qty: Option<u64>,
    pub sell_qty: Option<u64>,
    pub ohlc: Option<Ohlc>,
    pub change_pct: Option<f64>,
    pub oi: Option<u64>,
    pub oi_day_high: Option<u64>,
    pub oi_day_low: Option<u64>,
    pub depth: Option<MarketDepth>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum TickMode {
    Ltp,
    Quote,
    Full,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Ohlc {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct MarketDepth {
    pub bids: [DepthLevel; 5],
    pub asks: [DepthLevel; 5],
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct DepthLevel {
    pub price: f64,
    pub quantity: u32,
    pub orders: u16,
}

impl MarketDepth {
    /// Best (top-of-book) bid price, if present.
    pub fn best_bid(&self) -> Option<f64> {
        let p = self.bids[0].price;
        (p > 0.0).then_some(p)
    }

    /// Best (top-of-book) ask/offer price, if present.
    pub fn best_ask(&self) -> Option<f64> {
        let p = self.asks[0].price;
        (p > 0.0).then_some(p)
    }
}

/// A tradable instrument from the Kite instruments dump.
#[derive(Debug, Clone)]
pub struct Instrument {
    pub instrument_token: u64,
    pub tradingsymbol: String,
    pub name: Option<String>,
    pub underlying: Option<String>,
    pub expiry: Option<NaiveDate>,
    pub strike: Option<f64>,
    pub lot_size: u32,
    pub instrument_type: InstrumentType,
    pub segment: String,
    pub exchange: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum InstrumentType {
    Ce,
    Pe,
    Fut,
    Eq,
}

impl InstrumentType {
    /// True for option contracts (CE/PE).
    pub fn is_option(self) -> bool {
        matches!(self, InstrumentType::Ce | InstrumentType::Pe)
    }
}

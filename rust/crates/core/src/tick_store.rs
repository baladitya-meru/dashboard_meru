//! Concurrent in-memory map of the latest tick per instrument.

use dashmap::DashMap;
use kite_types::Tick;

#[derive(Default)]
pub struct TickStore {
    latest: DashMap<u64, Tick>,
    /// underlying -> spot override (for testing / replay)
    spot_overrides: DashMap<String, f64>,
}

impl TickStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update(&self, tick: Tick) {
        self.latest.insert(tick.instrument_token, tick);
    }

    pub fn get(&self, instrument_token: u64) -> Option<Tick> {
        self.latest.get(&instrument_token).map(|t| t.clone())
    }

    /// Last-traded price for an instrument, if present.
    pub fn ltp(&self, instrument_token: u64) -> Option<f64> {
        self.latest.get(&instrument_token).map(|t| t.ltp)
    }

    pub fn set_spot_override(&self, underlying: &str, spot: f64) {
        self.spot_overrides.insert(underlying.to_string(), spot);
    }

    pub fn get_spot(&self, underlying: &str) -> Option<f64> {
        self.spot_overrides.get(underlying).map(|v| *v)
    }

    /// Snapshot of all current ticks.
    pub fn snapshot(&self) -> Vec<Tick> {
        self.latest.iter().map(|e| e.value().clone()).collect()
    }

    pub fn len(&self) -> usize {
        self.latest.len()
    }

    pub fn is_empty(&self) -> bool {
        self.latest.is_empty()
    }
}

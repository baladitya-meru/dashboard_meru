//! Engine configuration.
//!
//! Milestone 0 loads from environment (`.env`). Later milestones add file-based
//! config (e.g. `config/option_chain.yaml`) layered on top.

use anyhow::{Context, Result};

#[derive(Debug, Clone)]
pub struct Config {
    pub database_url: String,
    /// Consumed by the IV/Greeks engine (Milestone 3).
    #[allow(dead_code)]
    pub risk_free_rate: f64,
    /// Session-gating fields, used from Milestone 2+ (subscribe/snapshot windows).
    #[allow(dead_code)]
    pub market_open: String,
    #[allow(dead_code)]
    pub market_close_equity: String,
    #[allow(dead_code)]
    pub market_close_commodity: String,
    pub kite_token_cache: String,
}

impl Config {
    /// Load from environment. Call `dotenvy::dotenv()` before this.
    pub fn load() -> Result<Self> {
        Ok(Self {
            database_url: std::env::var("DATABASE_URL").context("DATABASE_URL not set")?,
            risk_free_rate: env_f64("RISK_FREE_RATE", 0.065),
            market_open: env_str("MARKET_OPEN", "09:15"),
            market_close_equity: env_str("MARKET_CLOSE_EQUITY", "15:30"),
            market_close_commodity: env_str("MARKET_CLOSE_COMMODITY", "23:30"),
            kite_token_cache: env_str("KITE_TOKEN_CACHE", ".kite_token.json"),
        })
    }
}

fn env_str(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

fn env_f64(key: &str, default: f64) -> f64 {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

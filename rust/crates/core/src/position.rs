//! In-memory position model + DB-backed manager.
//!
//! `PositionManager` mirrors the open rows of the `positions` / `position_legs`
//! tables in memory, with indices for fast lookup on tick (`by_instrument`) and
//! for aggregation (`by_book`, `by_client`). Legs carry the instrument metadata
//! (strike / type / expiry / lot_size) needed for Greeks (M3), and the manager
//! resolves each underlying's near-month future for use as the forward.

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result};
use chrono::{DateTime, NaiveDate, Utc};
use dashmap::DashMap;
use kite_types::InstrumentType;
use sqlx::{PgPool, Row};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Long,
    Short,
}

impl Side {
    /// Parse the DB `side` text ('long' | 'short'); defaults to Long on anything else.
    pub fn from_db(s: &str) -> Side {
        if s.eq_ignore_ascii_case("short") {
            Side::Short
        } else {
            Side::Long
        }
    }

    /// +1 for long, -1 for short — the multiplier for position Greeks/MTM.
    pub fn sign(self) -> i32 {
        match self {
            Side::Long => 1,
            Side::Short => -1,
        }
    }
}

fn instrument_type_from_db(s: &str) -> InstrumentType {
    match s {
        "CE" => InstrumentType::Ce,
        "PE" => InstrumentType::Pe,
        "FUT" => InstrumentType::Fut,
        _ => InstrumentType::Eq,
    }
}

#[derive(Debug, Clone)]
pub struct Leg {
    pub leg_id: i32,
    pub instrument_token: u64,
    pub side: Side,
    pub lots: i32,
    pub entry_price: f64,
    pub strike: f64,
    pub instrument_type: InstrumentType,
    pub expiry: NaiveDate,
    pub lot_size: i32,
}

#[derive(Debug, Clone)]
pub struct Position {
    pub position_id: i32,
    pub book_id: i32,
    pub client_id: i32,
    pub strategy: String,
    pub underlying: String,
    pub expiry: NaiveDate,
    pub entry_at: DateTime<Utc>,
    pub status: String,
    pub entry_spot: Option<f64>,
    pub risk_budget: Option<f64>,
    pub legs: Vec<Leg>,
}

const POSITIONS_SQL: &str = "\
    SELECT p.position_id, p.book_id, b.client_id, p.strategy, p.underlying, \
           p.expiry, p.entry_at, p.status, \
           CAST(p.entry_spot AS DOUBLE PRECISION)  AS entry_spot, \
           CAST(p.risk_budget AS DOUBLE PRECISION) AS risk_budget \
    FROM positions p \
    JOIN books b ON b.book_id = p.book_id \
    WHERE p.status = 'open'";

const LEGS_SQL: &str = "\
    SELECT pl.leg_id, pl.position_id, pl.instrument_token, pl.side, pl.lots, \
           CAST(pl.entry_price AS DOUBLE PRECISION) AS entry_price, \
           CAST(i.strike AS DOUBLE PRECISION) AS strike, \
           i.instrument_type, i.expiry AS instr_expiry, i.lot_size \
    FROM position_legs pl \
    JOIN positions p ON p.position_id = pl.position_id \
    JOIN instruments i ON i.instrument_token = pl.instrument_token \
    WHERE pl.is_closed = FALSE AND p.status = 'open'";

// Nearest-expiry future per underlying — used as the forward for option pricing.
const FORWARDS_SQL: &str = "\
    SELECT DISTINCT ON (underlying) underlying, instrument_token \
    FROM instruments \
    WHERE instrument_type = 'FUT' AND underlying = ANY($1) \
      AND (expiry IS NULL OR expiry >= CURRENT_DATE) \
    ORDER BY underlying, expiry ASC NULLS LAST";

pub struct PositionManager {
    positions: DashMap<i32, Position>,
    by_book: DashMap<i32, HashSet<i32>>,
    by_client: DashMap<i32, HashSet<i32>>,
    /// instrument_token -> position_ids holding a leg on it (fast on-tick lookup).
    by_instrument: DashMap<u64, HashSet<i32>>,
    /// underlying -> near-month future instrument_token (the forward source).
    forward_by_underlying: DashMap<String, u64>,
    pool: PgPool,
}

impl PositionManager {
    pub fn new(pool: PgPool) -> Self {
        Self {
            positions: DashMap::new(),
            by_book: DashMap::new(),
            by_client: DashMap::new(),
            by_instrument: DashMap::new(),
            forward_by_underlying: DashMap::new(),
            pool,
        }
    }

    /// Reload all open positions + legs from the DB, rebuilding indices, and
    /// resolve each underlying's near-month future.
    pub async fn load_all(&self) -> Result<()> {
        let pos_rows = sqlx::query(POSITIONS_SQL)
            .fetch_all(&self.pool)
            .await
            .context("query open positions")?;
        let leg_rows = sqlx::query(LEGS_SQL)
            .fetch_all(&self.pool)
            .await
            .context("query open position legs")?;

        let mut legs_by_pos: HashMap<i32, Vec<Leg>> = HashMap::new();
        for r in &leg_rows {
            let position_id: i32 = r.try_get("position_id")?;
            let token: i64 = r.try_get("instrument_token")?;
            let side: String = r.try_get("side")?;
            let lots: i32 = r.try_get("lots")?;
            let entry_price: f64 = r.try_get("entry_price")?;
            let leg_id: i32 = r.try_get("leg_id")?;
            let strike: Option<f64> = r.try_get("strike")?;
            let itype: String = r.try_get("instrument_type")?;
            let instr_expiry: Option<NaiveDate> = r.try_get("instr_expiry")?;
            let lot_size: Option<i32> = r.try_get("lot_size")?;
            legs_by_pos.entry(position_id).or_default().push(Leg {
                leg_id,
                instrument_token: token as u64,
                side: Side::from_db(&side),
                lots,
                entry_price,
                strike: strike.unwrap_or(0.0),
                instrument_type: instrument_type_from_db(&itype),
                expiry: instr_expiry.unwrap_or_else(|| NaiveDate::from_ymd_opt(2100, 1, 1).unwrap()),
                lot_size: lot_size.unwrap_or(0),
            });
        }

        self.positions.clear();
        self.by_book.clear();
        self.by_client.clear();
        self.by_instrument.clear();

        let mut underlyings: HashSet<String> = HashSet::new();
        for r in &pos_rows {
            let position_id: i32 = r.try_get("position_id")?;
            let book_id: i32 = r.try_get("book_id")?;
            let client_id: i32 = r.try_get("client_id")?;
            let strategy: String = r.try_get("strategy")?;
            let underlying: String = r.try_get("underlying")?;
            let expiry: NaiveDate = r.try_get("expiry")?;
            let entry_at: DateTime<Utc> = r.try_get("entry_at")?;
            let status: String = r.try_get("status")?;
            let entry_spot: Option<f64> = r.try_get("entry_spot")?;
            let risk_budget: Option<f64> = r.try_get("risk_budget")?;
            let legs = legs_by_pos.remove(&position_id).unwrap_or_default();

            underlyings.insert(underlying.clone());
            self.by_book.entry(book_id).or_default().insert(position_id);
            self.by_client.entry(client_id).or_default().insert(position_id);
            for leg in &legs {
                self.by_instrument
                    .entry(leg.instrument_token)
                    .or_default()
                    .insert(position_id);
            }

            self.positions.insert(
                position_id,
                Position {
                    position_id,
                    book_id,
                    client_id,
                    strategy,
                    underlying,
                    expiry,
                    entry_at,
                    status,
                    entry_spot,
                    risk_budget,
                    legs,
                },
            );
        }

        // Resolve forwards (near-month futures) for the underlyings in play.
        self.forward_by_underlying.clear();
        if !underlyings.is_empty() {
            let list: Vec<String> = underlyings.into_iter().collect();
            let fwd_rows = sqlx::query(FORWARDS_SQL)
                .bind(&list)
                .fetch_all(&self.pool)
                .await
                .context("query forwards")?;
            for r in &fwd_rows {
                let underlying: String = r.try_get("underlying")?;
                let token: i64 = r.try_get("instrument_token")?;
                self.forward_by_underlying.insert(underlying, token as u64);
            }
        }
        Ok(())
    }

    pub fn get(&self, position_id: i32) -> Option<Position> {
        self.positions.get(&position_id).map(|p| p.clone())
    }

    /// Snapshot of all open positions (cloned) for iteration.
    pub fn all(&self) -> Vec<Position> {
        self.positions.iter().map(|p| p.value().clone()).collect()
    }

    /// Position IDs holding a leg on `token` (for the on-tick Greeks path).
    pub fn positions_for_instrument(&self, token: u64) -> Vec<i32> {
        self.by_instrument
            .get(&token)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default()
    }

    /// All option instrument tokens across open positions (Full-mode subscription).
    pub fn all_instrument_tokens(&self) -> Vec<u64> {
        self.by_instrument.iter().map(|e| *e.key()).collect()
    }

    /// Near-month future token for an underlying (the forward source).
    pub fn forward_token(&self, underlying: &str) -> Option<u64> {
        self.forward_by_underlying.get(underlying).map(|v| *v)
    }

    /// All resolved forward (future) tokens (Quote-mode subscription).
    pub fn forward_tokens(&self) -> Vec<u64> {
        self.forward_by_underlying.iter().map(|e| *e.value()).collect()
    }

    pub fn len(&self) -> usize {
        self.positions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.positions.is_empty()
    }
}

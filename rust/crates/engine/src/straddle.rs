//! ATM straddle series. For each target underlying: pick the ~10 listed strikes
//! nearest the CMP (nearest expiry), ensure their CE+PE are subscribed, and each
//! interval record the **anchored-min** straddle = min(CE_ltp + PE_ltp) over the
//! strikes within a band of CMP (so an illiquid far strike can't hijack it).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use chrono::{DateTime, NaiveDate, Utc};
use kite_client::KiteWebSocket;
use kite_types::TickMode;
use sqlx::{PgPool, Row};
use tracing::{info, warn};
use trading_core::TickStore;

/// A charted instrument (Spot `$instrument`) and its options underlying.
struct Target {
    chart_token: i64,
    underlying: &'static str,
}

// v1 targets — index options. (Future: drive from config / the watchlist.)
const TARGETS: &[Target] = &[
    Target { chart_token: 256265, underlying: "NIFTY" },
    Target { chart_token: 260105, underlying: "BANKNIFTY" },
];

const STRIKE_COUNT: usize = 10; // strikes nearest CMP to consider
const ANCHOR_BAND_PCT: f64 = 0.05; // ignore strikes > 5% from CMP (illiquidity guard)
const INTERVAL: Duration = Duration::from_secs(5);

#[derive(Clone)]
struct StrikeOpts {
    strike: f64,
    ce: u64,
    pe: u64,
}

struct Chain {
    expiry: NaiveDate,
    strikes: Vec<StrikeOpts>, // sorted by strike
}

/// Background task: compute + persist the anchored-min straddle per target.
pub async fn straddle_task(pool: PgPool, ticks: Arc<TickStore>, ws: Arc<KiteWebSocket>) {
    let mut chains: HashMap<&'static str, Chain> = HashMap::new();
    for t in TARGETS {
        match load_chain(&pool, t.underlying).await {
            Ok(Some(chain)) => {
                chains.insert(t.underlying, chain);
            }
            Ok(None) => warn!(underlying = t.underlying, "no options found for straddle"),
            Err(e) => warn!(underlying = t.underlying, "straddle chain load failed: {e:#}"),
        }
    }
    if chains.is_empty() {
        warn!("straddle: no chains loaded; task idle");
        return;
    }

    let mut subscribed: HashSet<u64> = HashSet::new();
    let mut ticker = tokio::time::interval(INTERVAL);
    loop {
        ticker.tick().await;
        let now = Utc::now();
        for t in TARGETS {
            let Some(chain) = chains.get(t.underlying) else {
                continue;
            };
            let Some(cmp) = ticks.ltp(t.chart_token as u64) else {
                continue; // no CMP tick yet
            };

            // Nearest STRIKE_COUNT strikes to CMP.
            let mut near: Vec<&StrikeOpts> = chain.strikes.iter().collect();
            near.sort_by(|a, b| (a.strike - cmp).abs().total_cmp(&(b.strike - cmp).abs()));
            near.truncate(STRIKE_COUNT);

            // Subscribe any of their CE/PE we haven't yet (Quote = LTP is enough).
            let mut to_sub: Vec<u64> = Vec::new();
            for s in &near {
                for tok in [s.ce, s.pe] {
                    if subscribed.insert(tok) {
                        to_sub.push(tok);
                    }
                }
            }
            if !to_sub.is_empty() {
                // Full, not Quote: the chain pipeline shares these ATM strikes and
                // needs OI + depth; first subscriber's mode wins on the diff.
                ws.add_subscription(&to_sub, TickMode::Full).await;
            }

            // Anchored-min straddle within the band around CMP.
            let band = cmp * ANCHOR_BAND_PCT;
            let mut best: Option<(f64, f64)> = None; // (straddle, strike)
            for s in &near {
                if (s.strike - cmp).abs() > band {
                    continue;
                }
                let (Some(ce), Some(pe)) = (ticks.ltp(s.ce), ticks.ltp(s.pe)) else {
                    continue;
                };
                if ce <= 0.0 || pe <= 0.0 {
                    continue;
                }
                let straddle = ce + pe;
                if best.is_none_or(|(b, _)| straddle < b) {
                    best = Some((straddle, s.strike));
                }
            }

            let Some((straddle, atm)) = best else {
                continue; // nothing ticking in-band yet
            };
            if let Err(e) = insert_straddle(&pool, now, t, chain.expiry, atm, straddle, cmp).await {
                warn!(underlying = t.underlying, "straddle insert failed: {e:#}");
            }
        }
    }
}

/// Load an underlying's nearest-expiry CE/PE pairs.
async fn load_chain(pool: &PgPool, underlying: &str) -> Result<Option<Chain>> {
    let rows = sqlx::query(
        "WITH e AS (SELECT MIN(expiry) ex FROM instruments \
                    WHERE underlying = $1 AND instrument_type IN ('CE','PE') AND expiry >= CURRENT_DATE) \
         SELECT CAST(strike AS DOUBLE PRECISION) AS strike, instrument_type, instrument_token, \
                (SELECT ex FROM e) AS expiry \
         FROM instruments \
         WHERE underlying = $1 AND instrument_type IN ('CE','PE') AND expiry = (SELECT ex FROM e)",
    )
    .bind(underlying)
    .fetch_all(pool)
    .await
    .context("query straddle chain")?;

    if rows.is_empty() {
        return Ok(None);
    }
    let expiry: NaiveDate = rows[0].try_get("expiry")?;

    // strike (×100 key) -> (ce, pe)
    let mut map: HashMap<i64, (Option<u64>, Option<u64>)> = HashMap::new();
    for r in &rows {
        let strike: f64 = r.try_get("strike")?;
        let itype: String = r.try_get("instrument_type")?;
        let token: i64 = r.try_get("instrument_token")?;
        let entry = map.entry((strike * 100.0).round() as i64).or_insert((None, None));
        if itype == "CE" {
            entry.0 = Some(token as u64);
        } else {
            entry.1 = Some(token as u64);
        }
    }
    let mut strikes: Vec<StrikeOpts> = map
        .into_iter()
        .filter_map(|(k, (ce, pe))| match (ce, pe) {
            (Some(ce), Some(pe)) => Some(StrikeOpts {
                strike: k as f64 / 100.0,
                ce,
                pe,
            }),
            _ => None,
        })
        .collect();
    strikes.sort_by(|a, b| a.strike.total_cmp(&b.strike));
    info!(underlying, %expiry, strikes = strikes.len(), "loaded straddle chain");
    Ok(Some(Chain { expiry, strikes }))
}

async fn insert_straddle(
    pool: &PgPool,
    ts: DateTime<Utc>,
    t: &Target,
    expiry: NaiveDate,
    atm: f64,
    straddle: f64,
    cmp: f64,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO straddle (ts, chart_token, underlying, expiry, atm_strike, straddle, cmp) \
         VALUES ($1, $2, $3, $4, CAST($5 AS NUMERIC), CAST($6 AS NUMERIC), CAST($7 AS NUMERIC))",
    )
    .bind(ts)
    .bind(t.chart_token)
    .bind(t.underlying)
    .bind(expiry)
    .bind(atm)
    .bind(straddle)
    .bind(cmp)
    .execute(pool)
    .await?;
    Ok(())
}

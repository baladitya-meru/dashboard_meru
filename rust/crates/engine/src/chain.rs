//! Option-chain IV pipeline (Milestone 3.5 core / P4).
//!
//! For each target underlying: subscribe the strikes nearest CMP for the next
//! few expiries (Full mode → quotes + OI + depth), derive the forward per
//! expiry from put-call parity at the min-|C−P| strike, solve per-strike IV
//! (Black-76 / Brent), compute Greeks, and persist `option_chain_snapshot` +
//! `chain_header_snapshot` rows every interval. Skew + surface read these.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use chrono::{DateTime, NaiveDate, NaiveTime, TimeZone, Utc};
use kite_client::KiteWebSocket;
use kite_types::{InstrumentType, Tick, TickMode};
use sqlx::{PgPool, Row};
use tracing::{info, warn};
use trading_core::pricing::{d1_d2, std_norm_cdf, PricingModel};
use trading_core::{compute_greeks, iv_solver::solve_iv, TickStore};

struct Target {
    underlying: &'static str,
    /// CMP anchor: index token for indices; None → resolve the near-month
    /// future at load (commodities have no spot ticker).
    index_token: Option<u64>,
}

// Config-driven later. Commodity chains live on MCX (evening session too).
const TARGETS: &[Target] = &[
    Target { underlying: "NIFTY", index_token: Some(256265) },
    Target { underlying: "BANKNIFTY", index_token: Some(260105) },
    Target { underlying: "CRUDEOIL", index_token: None },
    Target { underlying: "NATURALGAS", index_token: None },
    Target { underlying: "GOLD", index_token: None },
    Target { underlying: "GOLDM", index_token: None },
    Target { underlying: "SILVER", index_token: None },
    Target { underlying: "SILVERM", index_token: None },
];

const EXPIRY_COUNT: i64 = 4; // nearest expiries per underlying
const STRIKES_PER_EXPIRY: usize = 30; // nearest CMP, both sides counted as one pair
const SNAPSHOT_INTERVAL: Duration = Duration::from_secs(15);
// NSE index options expire at 15:30 IST = 10:00 UTC.
const EXPIRY_CUTOFF_UTC: NaiveTime = match NaiveTime::from_hms_opt(10, 0, 0) {
    Some(t) => t,
    None => panic!("valid cutoff"),
};

#[derive(Clone)]
struct StrikePair {
    strike: f64,
    ce: u64,
    pe: u64,
    lot_size: f64,
}

struct ExpirySlice {
    expiry: NaiveDate,
    pairs: Vec<StrikePair>, // sorted by strike
}

struct ChainSet {
    target: &'static Target,
    /// Instrument whose LTP anchors the strike window (index or near-month FUT).
    cmp_token: u64,
    slices: Vec<ExpirySlice>,
}

/// Background task: subscribe chains and persist IV/Greeks snapshots.
pub async fn chain_task(pool: PgPool, ticks: Arc<TickStore>, ws: Arc<KiteWebSocket>, rate: f64) {
    let mut chains: Vec<ChainSet> = Vec::new();
    for t in TARGETS {
        match load_chain_set(&pool, t).await {
            Ok(Some(set)) => chains.push(set),
            Ok(None) => warn!(underlying = t.underlying, "no chain instruments found"),
            Err(e) => warn!(underlying = t.underlying, "chain load failed: {e:#}"),
        }
    }
    if chains.is_empty() {
        warn!("chain: nothing to track; task idle");
        return;
    }

    let vix_token = resolve_vix_token(&pool).await;
    if let Some(tok) = vix_token {
        ws.add_subscription(&[tok], TickMode::Quote).await;
    }
    // Subscribe every CMP anchor (indices are usually on the watchlist already;
    // commodity near-month futures often aren't).
    let cmp_tokens: Vec<u64> = chains.iter().map(|c| c.cmp_token).collect();
    ws.add_subscription(&cmp_tokens, TickMode::Quote).await;

    let mut subscribed: HashSet<u64> = HashSet::new();
    let mut ticker = tokio::time::interval(SNAPSHOT_INTERVAL);
    loop {
        ticker.tick().await;
        let now = Utc::now();
        let vix = vix_token.and_then(|t| ticks.ltp(t));

        for set in &chains {
            let Some(cmp) = ticks.ltp(set.cmp_token) else {
                continue;
            };
            for slice in &set.slices {
                let ttm = year_fraction(now, slice.expiry);
                if ttm <= 0.0 {
                    continue; // expired slice; refreshed on next engine restart
                }

                // Window: the N pairs nearest CMP.
                let mut near: Vec<&StrikePair> = slice.pairs.iter().collect();
                near.sort_by(|a, b| (a.strike - cmp).abs().total_cmp(&(b.strike - cmp).abs()));
                near.truncate(STRIKES_PER_EXPIRY);

                let mut to_sub: Vec<u64> = Vec::new();
                for p in &near {
                    for tok in [p.ce, p.pe] {
                        if subscribed.insert(tok) {
                            to_sub.push(tok);
                        }
                    }
                }
                if !to_sub.is_empty() {
                    ws.add_subscription(&to_sub, TickMode::Full).await;
                }

                let forward = parity_forward(&near, &ticks, rate, ttm).unwrap_or(cmp);
                if let Err(e) = snapshot_slice(
                    &pool, &ticks, set.target, slice, &near, now, cmp, forward, vix, rate, ttm,
                )
                .await
                {
                    warn!(
                        underlying = set.target.underlying,
                        expiry = %slice.expiry,
                        "chain snapshot failed: {e:#}"
                    );
                }
            }
        }
    }
}

/// Fractional years to expiry (15:30 IST cutoff), clamped at 0.
fn year_fraction(now: DateTime<Utc>, expiry: NaiveDate) -> f64 {
    let cutoff = Utc.from_utc_datetime(&expiry.and_time(EXPIRY_CUTOFF_UTC));
    ((cutoff - now).num_seconds().max(0) as f64) / (365.0 * 86_400.0)
}

/// Synthetic forward via put-call parity at the strike with min |C−P|:
/// F = K + e^{rT}·(C − P).
fn parity_forward(near: &[&StrikePair], ticks: &TickStore, rate: f64, ttm: f64) -> Option<f64> {
    let mut best: Option<(f64, f64)> = None; // (|C-P|, F)
    for p in near {
        let (Some(c), Some(pe)) = (ticks.ltp(p.ce), ticks.ltp(p.pe)) else {
            continue;
        };
        if c <= 0.0 || pe <= 0.0 {
            continue;
        }
        let diff = (c - pe).abs();
        let f = p.strike + (rate * ttm).exp() * (c - pe);
        if best.is_none_or(|(d, _)| diff < d) {
            best = Some((diff, f));
        }
    }
    best.map(|(_, f)| f)
}

#[allow(clippy::too_many_arguments)]
async fn snapshot_slice(
    pool: &PgPool,
    ticks: &TickStore,
    target: &Target,
    slice: &ExpirySlice,
    near: &[&StrikePair],
    now: DateTime<Utc>,
    spot: f64,
    forward: f64,
    vix: Option<f64>,
    rate: f64,
    ttm: f64,
) -> Result<()> {
    let dte = ttm * 365.0;
    let mut tx = pool.begin().await?;

    let mut total_call_oi: i64 = 0;
    let mut total_put_oi: i64 = 0;
    let mut atm: Option<(f64, f64, Vec<f64>)> = None; // (|K-F|, strike, ivs)

    for p in near {
        let ce_tick = ticks.get(p.ce);
        let pe_tick = ticks.get(p.pe);
        let call_oi = ce_tick.as_ref().and_then(|t| t.oi).unwrap_or(0) as i64;
        let put_oi = pe_tick.as_ref().and_then(|t| t.oi).unwrap_or(0) as i64;
        total_call_oi += call_oi;
        total_put_oi += put_oi;
        let pcr_strike = if call_oi > 0 { Some(put_oi as f64 / call_oi as f64) } else { None };

        let mut ivs: Vec<f64> = Vec::new();
        for (tok, itype, tick) in [
            (p.ce, InstrumentType::Ce, &ce_tick),
            (p.pe, InstrumentType::Pe, &pe_tick),
        ] {
            let Some(tick) = tick else { continue };
            let iv = solve_iv(tick.ltp, forward, p.strike, rate, ttm, itype, PricingModel::Black76);
            if let Some(iv) = iv {
                ivs.push(iv);
            }
            insert_chain_row(
                &mut tx, now, tok, target, slice.expiry, p, itype, tick, iv, forward, spot, dte,
                rate, ttm, pcr_strike,
            )
            .await?;
        }
        let dist = (p.strike - forward).abs();
        if !ivs.is_empty() && atm.as_ref().is_none_or(|(d, _, _)| dist < *d) {
            atm = Some((dist, p.strike, ivs));
        }
    }

    let (atm_strike, atm_iv) = match &atm {
        Some((_, k, ivs)) => (Some(*k), Some(ivs.iter().sum::<f64>() / ivs.len() as f64)),
        None => (None, None),
    };
    let pcr_total =
        if total_call_oi > 0 { Some(total_put_oi as f64 / total_call_oi as f64) } else { None };

    sqlx::query(
        "INSERT INTO chain_header_snapshot \
           (ts, underlying, expiry, fut_price, india_vix, atm_strike, atm_iv, \
            total_call_oi, total_put_oi, pcr_total) \
         VALUES ($1, $2, $3, CAST($4 AS NUMERIC), CAST($5 AS NUMERIC), \
                 CAST($6 AS NUMERIC), CAST($7 AS NUMERIC), $8, $9, CAST($10 AS NUMERIC))",
    )
    .bind(now)
    .bind(target.underlying)
    .bind(slice.expiry)
    .bind(forward)
    .bind(vix)
    .bind(atm_strike)
    .bind(atm_iv)
    .bind(total_call_oi)
    .bind(total_put_oi)
    .bind(pcr_total)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn insert_chain_row(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    now: DateTime<Utc>,
    token: u64,
    target: &Target,
    expiry: NaiveDate,
    pair: &StrikePair,
    itype: InstrumentType,
    tick: &Tick,
    iv: Option<f64>,
    forward: f64,
    spot: f64,
    dte: f64,
    rate: f64,
    ttm: f64,
    pcr_strike: Option<f64>,
) -> Result<()> {
    let is_call = matches!(itype, InstrumentType::Ce);
    let ltp = tick.ltp;
    let prev_close = tick.ohlc.map(|o| o.close).filter(|c| *c > 0.0);
    let ltp_change = prev_close.map(|c| ltp - c);
    let ltp_change_pct = prev_close.map(|c| (ltp - c) / c * 100.0);
    let (bid, offer) = match &tick.depth {
        Some(d) => (d.best_bid(), d.best_ask()),
        None => (None, None),
    };
    let oi = tick.oi.map(|v| v as i64);
    let oi_lots = tick.oi.map(|v| v as f64 / pair.lot_size);

    let intrinsic_spot =
        if is_call { (spot - pair.strike).max(0.0) } else { (pair.strike - spot).max(0.0) };
    let intrinsic_fut =
        if is_call { (forward - pair.strike).max(0.0) } else { (pair.strike - forward).max(0.0) };
    let time_value = ltp - intrinsic_fut;
    let breakeven = if is_call { pair.strike + ltp } else { pair.strike - ltp };
    let breakeven_pct = if spot > 0.0 { Some((breakeven - spot) / spot * 100.0) } else { None };

    let greeks = iv.map(|iv| compute_greeks(forward, pair.strike, rate, ttm, iv, itype, PricingModel::Black76));
    let prob_itm = iv.and_then(|iv| d1_d2(forward, pair.strike, ttm, iv)).map(|(_, d2)| {
        if is_call {
            std_norm_cdf(d2)
        } else {
            std_norm_cdf(-d2)
        }
    });

    sqlx::query(
        "INSERT INTO option_chain_snapshot (ts, instrument_token, underlying, expiry, strike, \
           option_type, ltp, ltp_change, ltp_change_pct, bid, offer, volume, oi, oi_lots, iv, \
           delta, gamma, theta, vega, vanna, volga, forward, spot, dte, intrinsic_spot, \
           intrinsic_fut, time_value, breakeven, breakeven_pct, prob_itm, pcr_strike) \
         VALUES ($1, $2, $3, $4, CAST($5 AS NUMERIC), $6, CAST($7 AS NUMERIC), \
           CAST($8 AS NUMERIC), CAST($9 AS NUMERIC), CAST($10 AS NUMERIC), CAST($11 AS NUMERIC), \
           $12, $13, CAST($14 AS NUMERIC), CAST($15 AS NUMERIC), CAST($16 AS NUMERIC), \
           CAST($17 AS NUMERIC), CAST($18 AS NUMERIC), CAST($19 AS NUMERIC), CAST($20 AS NUMERIC), \
           CAST($21 AS NUMERIC), CAST($22 AS NUMERIC), CAST($23 AS NUMERIC), CAST($24 AS NUMERIC), \
           CAST($25 AS NUMERIC), CAST($26 AS NUMERIC), CAST($27 AS NUMERIC), CAST($28 AS NUMERIC), \
           CAST($29 AS NUMERIC), CAST($30 AS NUMERIC), CAST($31 AS NUMERIC))",
    )
    .bind(now)
    .bind(token as i64)
    .bind(target.underlying)
    .bind(expiry)
    .bind(pair.strike)
    .bind(if is_call { "CE" } else { "PE" })
    .bind(ltp)
    .bind(ltp_change)
    .bind(ltp_change_pct)
    .bind(bid)
    .bind(offer)
    .bind(tick.volume.map(|v| v as i64))
    .bind(oi)
    .bind(oi_lots)
    .bind(iv)
    .bind(greeks.map(|g| g.delta))
    .bind(greeks.map(|g| g.gamma))
    .bind(greeks.map(|g| g.theta))
    .bind(greeks.map(|g| g.vega))
    .bind(greeks.map(|g| g.vanna))
    .bind(greeks.map(|g| g.volga))
    .bind(forward)
    .bind(spot)
    .bind(dte)
    .bind(intrinsic_spot)
    .bind(intrinsic_fut)
    .bind(time_value)
    .bind(breakeven)
    .bind(breakeven_pct)
    .bind(prob_itm)
    .bind(pcr_strike)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Load CE/PE pairs for the nearest EXPIRY_COUNT expiries of an underlying.
async fn load_chain_set(pool: &PgPool, target: &'static Target) -> Result<Option<ChainSet>> {
    let rows = sqlx::query(
        "WITH e AS (SELECT DISTINCT expiry FROM instruments \
                    WHERE underlying = $1 AND instrument_type IN ('CE','PE') \
                      AND expiry >= CURRENT_DATE ORDER BY expiry LIMIT $2) \
         SELECT i.expiry, CAST(i.strike AS DOUBLE PRECISION) AS strike, i.instrument_type, \
                i.instrument_token, i.lot_size \
         FROM instruments i JOIN e ON e.expiry = i.expiry \
         WHERE i.underlying = $1 AND i.instrument_type IN ('CE','PE')",
    )
    .bind(target.underlying)
    .bind(EXPIRY_COUNT)
    .fetch_all(pool)
    .await
    .context("query chain instruments")?;

    if rows.is_empty() {
        return Ok(None);
    }

    // (expiry, strike×100) -> (ce, pe, lot)
    let mut map: HashMap<(NaiveDate, i64), (Option<u64>, Option<u64>, f64)> = HashMap::new();
    for r in &rows {
        let expiry: NaiveDate = r.try_get("expiry")?;
        let strike: f64 = r.try_get("strike")?;
        let itype: String = r.try_get("instrument_type")?;
        let token: i64 = r.try_get("instrument_token")?;
        let lot: i32 = r.try_get("lot_size")?;
        let entry = map
            .entry((expiry, (strike * 100.0).round() as i64))
            .or_insert((None, None, lot as f64));
        if itype == "CE" {
            entry.0 = Some(token as u64);
        } else {
            entry.1 = Some(token as u64);
        }
    }

    let mut by_expiry: HashMap<NaiveDate, Vec<StrikePair>> = HashMap::new();
    for ((expiry, k100), (ce, pe, lot)) in map {
        if let (Some(ce), Some(pe)) = (ce, pe) {
            by_expiry.entry(expiry).or_default().push(StrikePair {
                strike: k100 as f64 / 100.0,
                ce,
                pe,
                lot_size: lot.max(1.0),
            });
        }
    }
    let mut slices: Vec<ExpirySlice> = by_expiry
        .into_iter()
        .map(|(expiry, mut pairs)| {
            pairs.sort_by(|a, b| a.strike.total_cmp(&b.strike));
            ExpirySlice { expiry, pairs }
        })
        .collect();
    slices.sort_by_key(|s| s.expiry);

    let cmp_token = match target.index_token {
        Some(tok) => tok,
        None => match resolve_near_future(pool, target.underlying).await? {
            Some(tok) => tok,
            None => {
                warn!(underlying = target.underlying, "no near-month future for CMP anchor");
                return Ok(None);
            }
        },
    };

    for s in &slices {
        info!(underlying = target.underlying, expiry = %s.expiry, pairs = s.pairs.len(), "chain slice loaded");
    }
    Ok(Some(ChainSet { target, cmp_token, slices }))
}

/// Nearest unexpired future for an underlying (CMP anchor for commodities).
async fn resolve_near_future(pool: &PgPool, underlying: &str) -> Result<Option<u64>> {
    let row = sqlx::query(
        "SELECT instrument_token FROM instruments \
         WHERE underlying = $1 AND instrument_type = 'FUT' AND expiry >= CURRENT_DATE \
         ORDER BY expiry LIMIT 1",
    )
    .bind(underlying)
    .fetch_optional(pool)
    .await
    .context("resolve near future")?;
    Ok(row.map(|r| r.get::<i64, _>("instrument_token") as u64))
}

async fn resolve_vix_token(pool: &PgPool) -> Option<u64> {
    match sqlx::query(
        "SELECT instrument_token FROM instruments WHERE tradingsymbol = 'INDIA VIX' LIMIT 1",
    )
    .fetch_optional(pool)
    .await
    {
        Ok(Some(r)) => {
            let t: i64 = r.get("instrument_token");
            info!(token = t, "INDIA VIX resolved");
            Some(t as u64)
        }
        Ok(None) => {
            warn!("INDIA VIX not found in instruments");
            None
        }
        Err(e) => {
            warn!("VIX lookup failed: {e:#}");
            None
        }
    }
}

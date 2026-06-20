//! Trading engine main binary.
//!
//! Milestone 1: live tick ingestion. Connects the Kite WebSocket, decodes ticks,
//! updates the in-memory tick store, and persists them to TimescaleDB.
//! Milestone 2: loads open positions from the DB, subscribes their instruments,
//! and reloads periodically to pick up positions added via `enter-position`.
//! Milestone 3: every 5s, computes per-position Greeks/MTM off each underlying's
//! near-month future and writes position_greeks + aggregated book_greeks.
//! The alert / chain tasks are added in later milestones.

mod chain;
mod config;
mod straddle;

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use api::AppState;
use chrono::{DateTime, Utc};
use config::Config;
use kite_client::{KiteAuth, KiteWebSocket};
use kite_types::{Tick, TickMode};
use persistence::PersistenceWriter;
use sqlx::postgres::PgPoolOptions;
use sqlx::{PgPool, Row};
use tokio::sync::{broadcast, mpsc};
use tracing::{error, info, warn};
use trading_core::{compute_position_greeks, Position, PositionGreeks, PositionManager, TickStore};

/// NIFTY 50 index instrument token (NSE indices segment). Spot for the M1 chart.
const NIFTY_50_TOKEN: u64 = 256265;

/// Flush ticks to the DB at this cadence.
const FLUSH_INTERVAL: Duration = Duration::from_secs(1);

/// Bounded channel between the WS reader and the tick processor.
const TICK_CHANNEL_CAP: usize = 10_000;

/// How often to reload positions from the DB and subscribe new instruments.
const POSITION_RELOAD_INTERVAL: Duration = Duration::from_secs(30);

/// How often to compute and persist position/book Greeks.
const GREEKS_SNAPSHOT_INTERVAL: Duration = Duration::from_secs(5);

/// Default address the web-terminal API server binds to
/// (override with the `API_BIND` env var).
const DEFAULT_API_BIND: &str = "127.0.0.1:8080";

#[tokio::main]
async fn main() -> Result<()> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let config = Config::load()?;
    info!("trading-engine starting (Milestone 1: tick ingestion)");
    info!("database: {}", redact_url(&config.database_url));

    // --- Auth: env token, else the cache written by `refresh-token`. ---
    let auth = Arc::new(KiteAuth::from_env()?);
    if auth.current_token().await.is_none() {
        match load_cached_token(&config.kite_token_cache) {
            Some(token) => {
                auth.set_token(token).await;
                info!("loaded access token from cache {}", config.kite_token_cache);
            }
            None => warn!(
                "no access token (env or {}). Run `cargo run --bin refresh-token` first.",
                config.kite_token_cache
            ),
        }
    }

    // --- DB pool. ---
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&config.database_url)
        .await
        .context("failed to connect to database")?;

    // --- Positions: load open positions on startup; instruments are subscribed
    //     below and refreshed periodically to pick up new positions (M2). ---
    let positions = Arc::new(PositionManager::new(pool.clone()));
    if let Err(e) = positions.load_all().await {
        warn!("could not load positions on startup: {e:#}");
    }
    info!(open_positions = positions.len(), "loaded open positions");

    // --- Shared state + tasks. ---
    let tick_store = Arc::new(TickStore::new());
    let writer = PersistenceWriter::new(pool.clone(), FLUSH_INTERVAL);
    let (tick_tx, tick_rx) = mpsc::channel::<Tick>(TICK_CHANNEL_CAP);
    // Live tick fan-out to the web-terminal API (WebSocket subscribers).
    let (live_tx, _live_rx) = broadcast::channel::<Tick>(TICK_CHANNEL_CAP);

    let ws = Arc::new(KiteWebSocket::new(auth.clone(), tick_tx));
    ws.add_subscription(&[NIFTY_50_TOKEN], TickMode::Quote).await;

    // Subscribe instruments of already-open positions (Full mode for depth).
    let position_tokens = positions.all_instrument_tokens();
    if !position_tokens.is_empty() {
        ws.add_subscription(&position_tokens, TickMode::Full).await;
        info!(count = position_tokens.len(), "subscribed position instruments");
    }
    // Subscribe each underlying's near-month future (forward source, Quote mode).
    let forward_tokens = positions.forward_tokens();
    if !forward_tokens.is_empty() {
        ws.add_subscription(&forward_tokens, TickMode::Quote).await;
        info!(count = forward_tokens.len(), "subscribed forward futures");
    }
    // Subscribe the operator's watchlist (extra scrips to stream / chart).
    match load_watchlist(&pool).await {
        Ok(items) if !items.is_empty() => {
            subscribe_by_mode(&ws, &items).await;
            info!(count = items.len(), "subscribed watchlist instruments");
        }
        Ok(_) => {}
        Err(e) => warn!("watchlist load failed: {e:#}"),
    }

    tokio::spawn(writer.clone().run());
    tokio::spawn(tick_processor(
        tick_rx,
        tick_store.clone(),
        writer.clone(),
        live_tx.clone(),
    ));
    {
        let ws = ws.clone();
        tokio::spawn(async move {
            if let Err(e) = ws.run().await {
                error!("ws task exited: {e:#}");
            }
        });
    }
    tokio::spawn(subscription_reloader(positions.clone(), pool.clone(), ws.clone()));
    tokio::spawn(greeks_snapshot_task(
        positions.clone(),
        tick_store.clone(),
        pool.clone(),
        config.risk_free_rate,
    ));
    tokio::spawn(straddle::straddle_task(pool.clone(), tick_store.clone(), ws.clone()));
    tokio::spawn(chain::chain_task(
        pool.clone(),
        tick_store.clone(),
        ws.clone(),
        config.risk_free_rate,
    ));
    // Web-terminal API server (REST history + live tick WebSocket).
    let api_bind = std::env::var("API_BIND").unwrap_or_else(|_| DEFAULT_API_BIND.to_string());
    let api_addr: SocketAddr = api_bind.parse().expect("valid API_BIND");
    {
        let state = AppState {
            pool: pool.clone(),
            tick_store: tick_store.clone(),
            live: live_tx.clone(),
        };
        tokio::spawn(async move {
            if let Err(e) = api::serve(state, api_addr).await {
                error!("api server exited: {e:#}");
            }
        });
    }

    info!("ingesting ticks + computing Greeks (5s) + API on {api_bind}; press Ctrl-C to stop");
    tokio::signal::ctrl_c().await?;
    info!("shutdown signal received; flushing remaining ticks");
    if let Err(e) = writer.flush().await {
        error!("final flush failed: {e:#}");
    }
    Ok(())
}

/// Move ticks from the WS channel into the tick store, broadcast them to the
/// API's live subscribers, and enqueue them for persistence.
async fn tick_processor(
    mut rx: mpsc::Receiver<Tick>,
    store: Arc<TickStore>,
    writer: Arc<PersistenceWriter>,
    live: broadcast::Sender<Tick>,
) {
    while let Some(tick) = rx.recv().await {
        store.update(tick.clone());
        let _ = live.send(tick.clone()); // Err only if no subscribers — fine.
        writer.enqueue_tick(tick).await;
    }
    warn!("tick channel closed; tick processor stopping");
}

/// Periodically reload subscription sources and live-subscribe anything new:
/// position legs (Full), their forwards (Quote), and the operator's watchlist
/// (its configured mode). Picks up additions from `enter-position` and `watch`
/// without a restart.
async fn subscription_reloader(
    positions: Arc<PositionManager>,
    pool: PgPool,
    ws: Arc<KiteWebSocket>,
) {
    let mut known: HashSet<u64> = HashSet::new();
    let mut ticker = tokio::time::interval(POSITION_RELOAD_INTERVAL);
    ticker.tick().await; // consume the immediate first tick
    loop {
        ticker.tick().await;
        if let Err(e) = positions.load_all().await {
            warn!("position reload failed: {e:#}");
        }

        // Desired (token -> mode); first writer wins on conflicts.
        let mut desired: HashMap<u64, TickMode> = HashMap::new();
        for t in positions.all_instrument_tokens() {
            desired.insert(t, TickMode::Full);
        }
        for t in positions.forward_tokens() {
            desired.entry(t).or_insert(TickMode::Quote);
        }
        match load_watchlist(&pool).await {
            Ok(items) => {
                for (t, m) in items {
                    desired.entry(t).or_insert(m);
                }
            }
            Err(e) => warn!("watchlist reload failed: {e:#}"),
        }

        let added: Vec<(u64, TickMode)> = desired
            .iter()
            .filter(|(t, _)| !known.contains(*t))
            .map(|(&t, &m)| (t, m))
            .collect();
        if !added.is_empty() {
            info!(count = added.len(), "subscribing newly-added instruments");
            subscribe_by_mode(&ws, &added).await;
        }
        known.extend(desired.keys().copied());
    }
}

/// Group `(token, mode)` pairs by mode and subscribe each batch.
async fn subscribe_by_mode(ws: &KiteWebSocket, items: &[(u64, TickMode)]) {
    let mut by_mode: HashMap<TickMode, Vec<u64>> = HashMap::new();
    for &(token, mode) in items {
        by_mode.entry(mode).or_default().push(token);
    }
    for (mode, tokens) in by_mode {
        ws.add_subscription(&tokens, mode).await;
    }
}

/// Load the watchlist (instrument_token + tick mode) from the DB.
async fn load_watchlist(pool: &PgPool) -> Result<Vec<(u64, TickMode)>> {
    let rows = sqlx::query("SELECT instrument_token, mode FROM watchlist")
        .fetch_all(pool)
        .await
        .context("query watchlist")?;
    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        let token: i64 = r.try_get("instrument_token")?;
        let mode: String = r.try_get("mode")?;
        out.push((token as u64, parse_mode(&mode)));
    }
    Ok(out)
}

fn parse_mode(s: &str) -> TickMode {
    match s.to_ascii_lowercase().as_str() {
        "ltp" => TickMode::Ltp,
        "full" => TickMode::Full,
        _ => TickMode::Quote,
    }
}

/// Every `GREEKS_SNAPSHOT_INTERVAL`, compute per-position Greeks/MTM off each
/// underlying's near-month future, write `position_greeks`, and persist the
/// aggregated `book_greeks`.
async fn greeks_snapshot_task(
    positions: Arc<PositionManager>,
    ticks: Arc<TickStore>,
    pool: PgPool,
    rate: f64,
) {
    let mut ticker = tokio::time::interval(GREEKS_SNAPSHOT_INTERVAL);
    loop {
        ticker.tick().await;
        let now = Utc::now();
        let mut books: HashMap<(i32, i32), BookAcc> = HashMap::new();

        for position in positions.all() {
            let Some(fwd_token) = positions.forward_token(&position.underlying) else {
                continue; // no future resolved for this underlying yet
            };
            let Some(forward) = ticks.ltp(fwd_token) else {
                continue; // no forward tick yet
            };
            let pg = compute_position_greeks(&position, forward, rate, now, &ticks);
            if let Err(e) = insert_position_greeks(&pool, now, &position, &pg).await {
                warn!(position = position.position_id, "position_greeks insert failed: {e:#}");
                continue;
            }
            let acc = books.entry((position.book_id, position.client_id)).or_default();
            acc.delta += pg.delta;
            acc.gamma += pg.gamma;
            acc.vega += pg.vega;
            acc.theta += pg.theta;
            acc.vanna += pg.vanna;
            acc.volga += pg.volga;
            acc.mtm += pg.mtm;
            acc.num_positions += 1;
        }

        for ((book_id, client_id), acc) in books {
            if let Err(e) = insert_book_greeks(&pool, now, book_id, client_id, &acc).await {
                warn!(book = book_id, "book_greeks insert failed: {e:#}");
            }
        }
    }
}

#[derive(Default)]
struct BookAcc {
    delta: f64,
    gamma: f64,
    vega: f64,
    theta: f64,
    vanna: f64,
    volga: f64,
    mtm: f64,
    num_positions: i32,
}

async fn insert_position_greeks(
    pool: &PgPool,
    ts: DateTime<Utc>,
    p: &Position,
    g: &PositionGreeks,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO position_greeks \
            (ts, position_id, book_id, client_id, delta, gamma, vega, theta, vanna, volga, charm, mtm, spot) \
         VALUES ($1, $2, $3, $4, CAST($5 AS NUMERIC), CAST($6 AS NUMERIC), CAST($7 AS NUMERIC), \
                 CAST($8 AS NUMERIC), CAST($9 AS NUMERIC), CAST($10 AS NUMERIC), CAST($11 AS NUMERIC), \
                 CAST($12 AS NUMERIC), CAST($13 AS NUMERIC))",
    )
    .bind(ts)
    .bind(p.position_id)
    .bind(p.book_id)
    .bind(p.client_id)
    .bind(g.delta)
    .bind(g.gamma)
    .bind(g.vega)
    .bind(g.theta)
    .bind(g.vanna)
    .bind(g.volga)
    .bind(g.charm)
    .bind(g.mtm)
    .bind(g.spot)
    .execute(pool)
    .await?;
    Ok(())
}

async fn insert_book_greeks(
    pool: &PgPool,
    ts: DateTime<Utc>,
    book_id: i32,
    client_id: i32,
    acc: &BookAcc,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO book_greeks \
            (ts, book_id, client_id, delta, gamma, vega, theta, vanna, volga, mtm, num_positions) \
         VALUES ($1, $2, $3, CAST($4 AS NUMERIC), CAST($5 AS NUMERIC), CAST($6 AS NUMERIC), \
                 CAST($7 AS NUMERIC), CAST($8 AS NUMERIC), CAST($9 AS NUMERIC), CAST($10 AS NUMERIC), $11)",
    )
    .bind(ts)
    .bind(book_id)
    .bind(client_id)
    .bind(acc.delta)
    .bind(acc.gamma)
    .bind(acc.vega)
    .bind(acc.theta)
    .bind(acc.vanna)
    .bind(acc.volga)
    .bind(acc.mtm)
    .bind(acc.num_positions)
    .execute(pool)
    .await?;
    Ok(())
}

/// Read the `access_token` field from the token cache file written by `refresh-token`.
fn load_cached_token(path: &str) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    json.get("access_token")?.as_str().map(str::to_string)
}

/// Hide credentials in a Postgres URL before logging.
fn redact_url(url: &str) -> String {
    match url.split_once('@') {
        Some((_, host)) => format!("postgres://***@{host}"),
        None => url.to_string(),
    }
}

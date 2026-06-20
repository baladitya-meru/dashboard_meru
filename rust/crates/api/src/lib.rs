//! HTTP + WebSocket API for the web trading terminal.
//!
//! Read-only over the same TimescaleDB the engine writes, plus a live tick
//! WebSocket fed from the engine's in-memory broadcast. Consumed by the React
//! terminal (watchlist, live price line, straddle, later skew/surface).
//!
//! Routes (all under `/api`):
//!   GET    /health
//!   GET    /instruments/search?q=&limit=
//!   GET    /watchlist
//!   POST   /watchlist                 { "symbol": "...", "mode": "quote" }
//!   DELETE /watchlist/:symbol
//!   GET    /series?token=&minutes=    1-minute OHLC bars
//!   GET    /ltp?token=                latest tick (in-memory)
//!   GET    /live                      WebSocket; client sends {"subscribe":[tokens]}

use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::Result;
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Path, Query, State,
    },
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{delete, get},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgPool, Row};
use tokio::sync::broadcast;
use tower_http::cors::CorsLayer;
use tracing::{error, info};

use kite_types::Tick;
use trading_core::TickStore;

/// Shared state injected into every handler.
#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub tick_store: Arc<TickStore>,
    /// Live ticks broadcast by the engine's tick processor.
    pub live: broadcast::Sender<Tick>,
}

/// Build the router and serve until the listener closes.
pub async fn serve(state: AppState, addr: SocketAddr) -> Result<()> {
    let app = Router::new()
        .route("/api/health", get(health))
        .route("/api/instruments/search", get(search_instruments))
        .route("/api/watchlist", get(list_watchlist).post(add_watchlist))
        .route("/api/watchlist/:symbol", delete(remove_watchlist))
        .route("/api/series", get(series))
        .route("/api/ltp", get(ltp))
        .route("/api/straddle", get(straddle_latest))
        .route("/api/chain/iv", get(chain_iv))
        .route("/api/chain", get(chain_table))
        .route("/api/research", get(list_research).post(create_research))
        .route("/api/research/:id", axum::routing::put(update_research).delete(delete_research))
        .route("/api/live", get(live_ws))
        .with_state(state)
        // Dev: the Vite frontend runs on a different origin (5173).
        .layer(CorsLayer::permissive());

    let listener = tokio::net::TcpListener::bind(addr).await?;
    info!("api listening on http://{addr}");
    axum::serve(listener, app).await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Error type → JSON responses with a status code.
// ---------------------------------------------------------------------------
struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn not_found(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: msg.into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(err: E) -> Self {
        let err = err.into();
        error!("api error: {err:#}");
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: err.to_string(),
        }
    }
}

type ApiResult<T> = std::result::Result<T, ApiError>;

// ---------------------------------------------------------------------------
// DTOs
// ---------------------------------------------------------------------------
#[derive(Serialize)]
struct InstrumentDto {
    instrument_token: i64,
    tradingsymbol: String,
    name: Option<String>,
    segment: Option<String>,
    instrument_type: Option<String>,
}

#[derive(Serialize)]
struct WatchItem {
    instrument_token: i64,
    tradingsymbol: String,
    mode: String,
    note: Option<String>,
}

#[derive(Serialize)]
struct Bar {
    /// Unix seconds (Lightweight Charts time).
    t: i64,
    o: f64,
    h: f64,
    l: f64,
    c: f64,
    v: Option<i64>,
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------
async fn health() -> Json<serde_json::Value> {
    Json(json!({ "status": "ok" }))
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
    limit: Option<i64>,
}

async fn search_instruments(
    State(s): State<AppState>,
    Query(q): Query<SearchQuery>,
) -> ApiResult<Json<Vec<InstrumentDto>>> {
    let limit = q.limit.unwrap_or(20).clamp(1, 100);
    let rows = sqlx::query(
        "SELECT instrument_token, tradingsymbol, name, segment, instrument_type \
         FROM instruments WHERE tradingsymbol ILIKE $1 \
         ORDER BY (tradingsymbol = $2) DESC, length(tradingsymbol), tradingsymbol LIMIT $3",
    )
    .bind(format!("%{}%", q.q))
    .bind(&q.q)
    .bind(limit)
    .fetch_all(&s.pool)
    .await?;

    let out = rows
        .iter()
        .map(|r| InstrumentDto {
            instrument_token: r.get("instrument_token"),
            tradingsymbol: r.get("tradingsymbol"),
            name: r.get("name"),
            segment: r.get("segment"),
            instrument_type: r.get("instrument_type"),
        })
        .collect();
    Ok(Json(out))
}

async fn list_watchlist(State(s): State<AppState>) -> ApiResult<Json<Vec<WatchItem>>> {
    let rows = sqlx::query(
        "SELECT i.instrument_token, i.tradingsymbol, w.mode, w.note \
         FROM watchlist w JOIN instruments i ON i.instrument_token = w.instrument_token \
         ORDER BY i.tradingsymbol",
    )
    .fetch_all(&s.pool)
    .await?;

    let out = rows
        .iter()
        .map(|r| WatchItem {
            instrument_token: r.get("instrument_token"),
            tradingsymbol: r.get("tradingsymbol"),
            mode: r.get("mode"),
            note: r.get("note"),
        })
        .collect();
    Ok(Json(out))
}

#[derive(Deserialize)]
struct AddWatch {
    symbol: String,
    mode: Option<String>,
}

async fn add_watchlist(
    State(s): State<AppState>,
    Json(req): Json<AddWatch>,
) -> ApiResult<Json<WatchItem>> {
    let mode = req.mode.unwrap_or_else(|| "quote".to_string()).to_ascii_lowercase();
    let mode = if matches!(mode.as_str(), "ltp" | "quote" | "full") {
        mode
    } else {
        "quote".to_string()
    };

    let resolved = sqlx::query(
        "SELECT instrument_token, tradingsymbol FROM instruments WHERE tradingsymbol = $1 \
         ORDER BY (expiry IS NULL) DESC, expiry ASC NULLS LAST LIMIT 1",
    )
    .bind(&req.symbol)
    .fetch_optional(&s.pool)
    .await?
    .ok_or_else(|| ApiError::not_found(format!("instrument '{}' not found", req.symbol)))?;

    let token: i64 = resolved.get("instrument_token");
    let tradingsymbol: String = resolved.get("tradingsymbol");

    sqlx::query(
        "INSERT INTO watchlist (instrument_token, mode) VALUES ($1, $2) \
         ON CONFLICT (instrument_token) DO UPDATE SET mode = EXCLUDED.mode",
    )
    .bind(token)
    .bind(&mode)
    .execute(&s.pool)
    .await?;

    Ok(Json(WatchItem {
        instrument_token: token,
        tradingsymbol,
        mode,
        note: None,
    }))
}

async fn remove_watchlist(
    State(s): State<AppState>,
    Path(symbol): Path<String>,
) -> ApiResult<StatusCode> {
    sqlx::query(
        "DELETE FROM watchlist WHERE instrument_token IN \
         (SELECT instrument_token FROM instruments WHERE tradingsymbol = $1)",
    )
    .bind(&symbol)
    .execute(&s.pool)
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct SeriesQuery {
    token: i64,
    minutes: Option<i32>,
}

async fn series(State(s): State<AppState>, Query(q): Query<SeriesQuery>) -> ApiResult<Json<Vec<Bar>>> {
    let minutes = q.minutes.unwrap_or(180).clamp(1, 60 * 24 * 7);
    let rows = sqlx::query(
        "SELECT extract(epoch FROM bucket)::bigint AS t, \
                open::float8 AS o, high::float8 AS h, low::float8 AS l, close::float8 AS c, \
                volume_traded AS v \
         FROM ticks_1m \
         WHERE instrument_token = $1 AND bucket > NOW() - make_interval(mins => $2) \
         ORDER BY bucket",
    )
    .bind(q.token)
    .bind(minutes)
    .fetch_all(&s.pool)
    .await?;

    let out = rows
        .iter()
        .map(|r| Bar {
            t: r.get("t"),
            o: r.get("o"),
            h: r.get("h"),
            l: r.get("l"),
            c: r.get("c"),
            v: r.get("v"),
        })
        .collect();
    Ok(Json(out))
}

#[derive(Deserialize)]
struct LtpQuery {
    token: u64,
}

async fn ltp(State(s): State<AppState>, Query(q): Query<LtpQuery>) -> ApiResult<Json<serde_json::Value>> {
    match s.tick_store.get(q.token) {
        Some(tick) => Ok(Json(json!({
            "token": tick.instrument_token,
            "ltp": tick.ltp,
            "t": tick.timestamp.timestamp_millis(),
        }))),
        None => Err(ApiError::not_found("no tick yet for that instrument")),
    }
}

/// Latest ATM straddle for a charted instrument (null if none configured).
async fn straddle_latest(
    State(s): State<AppState>,
    Query(q): Query<LtpQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    let row = sqlx::query(
        "SELECT straddle::float8 AS straddle, atm_strike::float8 AS atm_strike \
         FROM straddle WHERE chart_token = $1 ORDER BY ts DESC LIMIT 1",
    )
    .bind(q.token as i64)
    .fetch_optional(&s.pool)
    .await?;
    Ok(Json(match row {
        Some(r) => json!({
            "straddle": r.get::<f64, _>("straddle"),
            "atm_strike": r.get::<f64, _>("atm_strike"),
        }),
        None => json!({ "straddle": null, "atm_strike": null }),
    }))
}

#[derive(Deserialize)]
struct ChainIvQuery {
    underlying: String,
}

#[derive(Serialize)]
struct IvPoint {
    expiry: String,
    dte: f64,
    strike: f64,
    iv_ce: Option<f64>,
    iv_pe: Option<f64>,
    forward: f64,
    spot: f64,
}

/// Latest per-strike IV grid for an underlying (skew + surface views).
/// One element per (expiry, strike), CE/PE IVs side by side, from the most
/// recent chain snapshot (within the last 10 minutes).
async fn chain_iv(
    State(s): State<AppState>,
    Query(q): Query<ChainIvQuery>,
) -> ApiResult<Json<Vec<IvPoint>>> {
    let rows = sqlx::query(
        "WITH latest AS (
           SELECT DISTINCT ON (instrument_token) expiry, strike::float8 AS strike,
                  option_type, iv::float8 AS iv, dte::float8 AS dte,
                  forward::float8 AS forward, spot::float8 AS spot
           FROM option_chain_snapshot
           WHERE underlying = $1 AND ts > NOW() - INTERVAL '10 minutes'
           ORDER BY instrument_token, ts DESC)
         SELECT expiry, strike,
                max(dte) AS dte, max(forward) AS forward, max(spot) AS spot,
                max(iv) FILTER (WHERE option_type = 'CE') AS iv_ce,
                max(iv) FILTER (WHERE option_type = 'PE') AS iv_pe
         FROM latest GROUP BY expiry, strike ORDER BY expiry, strike",
    )
    .bind(&q.underlying)
    .fetch_all(&s.pool)
    .await?;

    let out = rows
        .iter()
        .map(|r| IvPoint {
            expiry: r.get::<chrono::NaiveDate, _>("expiry").to_string(),
            dte: r.try_get("dte").unwrap_or(0.0),
            strike: r.get("strike"),
            iv_ce: r.get("iv_ce"),
            iv_pe: r.get("iv_pe"),
            forward: r.try_get("forward").unwrap_or(0.0),
            spot: r.try_get("spot").unwrap_or(0.0),
        })
        .collect();
    Ok(Json(out))
}

// ---------------------------------------------------------------------------
// Option chain table (Sensibull Greeks-style view).
// ---------------------------------------------------------------------------
#[derive(Deserialize)]
struct ChainQuery {
    underlying: String,
    expiry: Option<String>, // YYYY-MM-DD; default = front expiry
}

#[derive(Serialize, Default)]
struct ChainSideDto {
    ltp: Option<f64>,
    ltp_change_pct: Option<f64>,
    iv: Option<f64>,
    delta: Option<f64>,
    gamma: Option<f64>,
    theta: Option<f64>,
    vega: Option<f64>,
    oi: Option<i64>,
    oi_lots: Option<f64>,
    volume: Option<i64>,
    bid: Option<f64>,
    offer: Option<f64>,
}

#[derive(Serialize)]
struct ChainRowDto {
    strike: f64,
    ce: ChainSideDto,
    pe: ChainSideDto,
}

#[derive(Serialize)]
struct ExpiryDto {
    expiry: String,
    dte: f64,
}

#[derive(Serialize)]
struct ChainResponse {
    underlying: String,
    expiry: String,
    expiries: Vec<ExpiryDto>,
    forward: f64,
    spot: f64,
    india_vix: Option<f64>,
    atm_strike: Option<f64>,
    dte: f64,
    lot_size: Option<i32>,
    rows: Vec<ChainRowDto>,
}

/// Latest full chain for (underlying, expiry) from snapshots in the last 10 min.
async fn chain_table(
    State(s): State<AppState>,
    Query(q): Query<ChainQuery>,
) -> ApiResult<Json<ChainResponse>> {
    // Fresh expiries for the selector (front expiry first).
    let exp_rows = sqlx::query(
        "SELECT expiry, min(dte::float8) AS dte FROM option_chain_snapshot \
         WHERE underlying = $1 AND ts > NOW() - INTERVAL '10 minutes' \
         GROUP BY expiry ORDER BY expiry",
    )
    .bind(&q.underlying)
    .fetch_all(&s.pool)
    .await?;
    let expiries: Vec<ExpiryDto> = exp_rows
        .iter()
        .map(|r| ExpiryDto {
            expiry: r.get::<chrono::NaiveDate, _>("expiry").to_string(),
            dte: r.try_get("dte").unwrap_or(0.0),
        })
        .collect();
    if expiries.is_empty() {
        return Err(ApiError::not_found("no recent chain snapshots for that underlying"));
    }
    let expiry = q
        .expiry
        .filter(|e| expiries.iter().any(|x| x.expiry == *e))
        .unwrap_or_else(|| expiries[0].expiry.clone());
    let expiry_date: chrono::NaiveDate = expiry.parse().map_err(|_| ApiError {
        status: StatusCode::BAD_REQUEST,
        message: "invalid expiry".into(),
    })?;

    let rows = sqlx::query(
        "SELECT DISTINCT ON (instrument_token) \
            strike::float8 AS strike, option_type, ltp::float8 AS ltp, \
            ltp_change_pct::float8 AS ltp_change_pct, iv::float8 AS iv, \
            delta::float8 AS delta, gamma::float8 AS gamma, theta::float8 AS theta, \
            vega::float8 AS vega, oi, oi_lots::float8 AS oi_lots, volume, \
            bid::float8 AS bid, offer::float8 AS offer, \
            forward::float8 AS forward, spot::float8 AS spot, dte::float8 AS dte \
         FROM option_chain_snapshot \
         WHERE underlying = $1 AND expiry = $2 AND ts > NOW() - INTERVAL '10 minutes' \
         ORDER BY instrument_token, ts DESC",
    )
    .bind(&q.underlying)
    .bind(expiry_date)
    .fetch_all(&s.pool)
    .await?;

    let mut by_strike: std::collections::BTreeMap<i64, ChainRowDto> = Default::default();
    let (mut forward, mut spot, mut dte) = (0.0_f64, 0.0_f64, 0.0_f64);
    for r in &rows {
        let strike: f64 = r.get("strike");
        forward = r.try_get("forward").unwrap_or(forward);
        spot = r.try_get("spot").unwrap_or(spot);
        dte = r.try_get("dte").unwrap_or(dte);
        let side = ChainSideDto {
            ltp: r.get("ltp"),
            ltp_change_pct: r.get("ltp_change_pct"),
            iv: r.get("iv"),
            delta: r.get("delta"),
            gamma: r.get("gamma"),
            theta: r.get("theta"),
            vega: r.get("vega"),
            oi: r.get("oi"),
            oi_lots: r.get("oi_lots"),
            volume: r.get("volume"),
            bid: r.get("bid"),
            offer: r.get("offer"),
        };
        let entry = by_strike.entry((strike * 100.0).round() as i64).or_insert(ChainRowDto {
            strike,
            ce: ChainSideDto::default(),
            pe: ChainSideDto::default(),
        });
        let otype: String = r.get("option_type");
        if otype == "CE" {
            entry.ce = side;
        } else {
            entry.pe = side;
        }
    }
    let out_rows: Vec<ChainRowDto> = by_strike.into_values().collect();

    let atm_strike = out_rows
        .iter()
        .map(|r| r.strike)
        .min_by(|a, b| (a - forward).abs().total_cmp(&(b - forward).abs()));

    let vix: Option<f64> = sqlx::query(
        "SELECT india_vix::float8 AS v FROM chain_header_snapshot \
         WHERE underlying = $1 AND ts > NOW() - INTERVAL '10 minutes' \
         ORDER BY ts DESC LIMIT 1",
    )
    .bind(&q.underlying)
    .fetch_optional(&s.pool)
    .await?
    .and_then(|r| r.get("v"));

    let lot_size: Option<i32> = sqlx::query(
        "SELECT lot_size FROM instruments \
         WHERE underlying = $1 AND expiry = $2 AND instrument_type IN ('CE','PE') LIMIT 1",
    )
    .bind(&q.underlying)
    .bind(expiry_date)
    .fetch_optional(&s.pool)
    .await?
    .and_then(|r| r.get("lot_size"));

    Ok(Json(ChainResponse {
        underlying: q.underlying,
        expiry,
        expiries,
        forward,
        spot,
        india_vix: vix,
        atm_strike,
        dte,
        lot_size,
        rows: out_rows,
    }))
}

// ---------------------------------------------------------------------------
// Research notes (Strategies / Library tabs).
// ---------------------------------------------------------------------------
#[derive(Serialize)]
struct NoteDto {
    id: i32,
    kind: String,
    title: String,
    body: String,
    updated_at: String,
}

fn note_from_row(r: &sqlx::postgres::PgRow) -> NoteDto {
    NoteDto {
        id: r.get("id"),
        kind: r.get("kind"),
        title: r.get("title"),
        body: r.get("body"),
        updated_at: r.get::<chrono::DateTime<chrono::Utc>, _>("updated_at").to_rfc3339(),
    }
}

#[derive(Deserialize)]
struct NoteKindQuery {
    kind: String,
}

async fn list_research(
    State(s): State<AppState>,
    Query(q): Query<NoteKindQuery>,
) -> ApiResult<Json<Vec<NoteDto>>> {
    let rows = sqlx::query(
        "SELECT id, kind, title, body, updated_at FROM research_notes \
         WHERE kind = $1 ORDER BY updated_at DESC",
    )
    .bind(&q.kind)
    .fetch_all(&s.pool)
    .await?;
    Ok(Json(rows.iter().map(note_from_row).collect()))
}

#[derive(Deserialize)]
struct NoteBody {
    kind: Option<String>,
    title: String,
    body: String,
}

async fn create_research(
    State(s): State<AppState>,
    Json(n): Json<NoteBody>,
) -> ApiResult<Json<NoteDto>> {
    let kind = n.kind.unwrap_or_else(|| "library".into());
    if !matches!(kind.as_str(), "strategy" | "library") {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: "kind must be 'strategy' or 'library'".into(),
        });
    }
    let row = sqlx::query(
        "INSERT INTO research_notes (kind, title, body) VALUES ($1, $2, $3) \
         RETURNING id, kind, title, body, updated_at",
    )
    .bind(&kind)
    .bind(&n.title)
    .bind(&n.body)
    .fetch_one(&s.pool)
    .await?;
    Ok(Json(note_from_row(&row)))
}

async fn update_research(
    State(s): State<AppState>,
    Path(id): Path<i32>,
    Json(n): Json<NoteBody>,
) -> ApiResult<Json<NoteDto>> {
    let row = sqlx::query(
        "UPDATE research_notes SET title = $2, body = $3, updated_at = NOW() \
         WHERE id = $1 RETURNING id, kind, title, body, updated_at",
    )
    .bind(id)
    .bind(&n.title)
    .bind(&n.body)
    .fetch_optional(&s.pool)
    .await?
    .ok_or_else(|| ApiError::not_found("note not found"))?;
    Ok(Json(note_from_row(&row)))
}

async fn delete_research(State(s): State<AppState>, Path(id): Path<i32>) -> ApiResult<StatusCode> {
    sqlx::query("DELETE FROM research_notes WHERE id = $1")
        .bind(id)
        .execute(&s.pool)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Live WebSocket: client sends {"subscribe":[tokens]}; we push matching ticks.
// ---------------------------------------------------------------------------
#[derive(Deserialize)]
struct SubCommand {
    subscribe: Vec<u64>,
}

async fn live_ws(State(s): State<AppState>, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| handle_live(socket, s.live.subscribe()))
}

async fn handle_live(mut socket: WebSocket, mut live: broadcast::Receiver<Tick>) {
    let mut tokens: HashSet<u64> = HashSet::new();
    loop {
        tokio::select! {
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        if let Ok(cmd) = serde_json::from_str::<SubCommand>(&text) {
                            tokens = cmd.subscribe.into_iter().collect();
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(_)) => break,
                    _ => {}
                }
            }
            tick = live.recv() => {
                match tick {
                    Ok(tick) if tokens.contains(&tick.instrument_token) => {
                        let payload = json!({
                            "token": tick.instrument_token,
                            "ltp": tick.ltp,
                            "t": tick.timestamp.timestamp_millis(),
                        })
                        .to_string();
                        if socket.send(Message::Text(payload)).await.is_err() {
                            break;
                        }
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => {} // dropped some; keep going
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
}

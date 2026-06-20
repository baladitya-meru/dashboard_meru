//! Manual position-entry CLI.
//!
//! Records a position the operator executed manually at the broker. Validates the
//! instruments exist, then inserts into positions / position_legs / trades and
//! writes an audit_log row — all in one transaction. The running engine picks up
//! the new position (and subscribes its instruments) on its next reload cycle.
//!
//! Example:
//!   cargo run --bin enter-position -- \
//!     --client 1 --book commodity_vol --strategy short_strangle \
//!     --underlying CRUDEOIL --expiry 2026-02-19 \
//!     --leg "CRUDEOIL26FEB6700CE,short,2,180" \
//!     --leg "CRUDEOIL26FEB6300PE,short,2,90" \
//!     --risk-budget 50000 --profit-target 0.50 --stop-loss 1.0 --dte-force-close 7

use anyhow::{bail, Context, Result};
use chrono::NaiveDate;
use clap::Parser;
use sqlx::postgres::PgPoolOptions;
use sqlx::Row;

#[derive(Parser, Debug)]
#[command(about = "Record a manually-executed position into the database")]
struct Args {
    /// Client id that owns the book.
    #[arg(long)]
    client: i32,
    /// Book name within the client (e.g. commodity_vol, dispersion).
    #[arg(long)]
    book: String,
    /// Strategy label (short_strangle, iron_fly, calendar, ...).
    #[arg(long)]
    strategy: String,
    /// Underlying symbol (CRUDEOIL, NIFTY, ...).
    #[arg(long)]
    underlying: String,
    /// Expiry date (YYYY-MM-DD).
    #[arg(long)]
    expiry: NaiveDate,
    /// One per leg: "TRADINGSYMBOL,side,lots,price" (side = long|short). Repeatable.
    #[arg(long = "leg", required = true, value_name = "SYMBOL,side,lots,price")]
    legs: Vec<String>,
    /// Max loss tolerated for the position, INR.
    #[arg(long)]
    risk_budget: Option<f64>,
    /// Profit-target trigger as a fraction (0.50 = 50%).
    #[arg(long)]
    profit_target: Option<f64>,
    /// Stop-loss trigger as a fraction of risk budget (1.0 = 100%).
    #[arg(long)]
    stop_loss: Option<f64>,
    /// Force-close at this DTE (days).
    #[arg(long)]
    dte_force_close: Option<i32>,
    /// Sigma-distance trigger to start reducing.
    #[arg(long)]
    sigma_reduce: Option<f64>,
    /// Underlying spot at entry (optional).
    #[arg(long)]
    entry_spot: Option<f64>,
    /// Free-text note.
    #[arg(long)]
    notes: Option<String>,
    /// Who is recording this (audit actor).
    #[arg(long, default_value = "operator")]
    actor: String,
}

#[derive(Debug, PartialEq)]
struct LegSpec {
    symbol: String,
    /// "long" | "short" (DB text).
    side: String,
    lots: i32,
    price: f64,
}

fn parse_leg(s: &str) -> Result<LegSpec> {
    let parts: Vec<&str> = s.split(',').collect();
    if parts.len() != 4 {
        bail!("leg must be 'SYMBOL,side,lots,price' (got {s:?})");
    }
    let symbol = parts[0].trim().to_string();
    if symbol.is_empty() {
        bail!("leg symbol is empty in {s:?}");
    }
    let side = match parts[1].trim().to_ascii_lowercase().as_str() {
        "long" => "long".to_string(),
        "short" => "short".to_string(),
        other => bail!("leg side must be long|short (got {other:?})"),
    };
    let lots: i32 = parts[2]
        .trim()
        .parse()
        .with_context(|| format!("leg lots must be an integer in {s:?}"))?;
    if lots <= 0 {
        bail!("leg lots must be positive (got {lots})");
    }
    let price: f64 = parts[3]
        .trim()
        .parse()
        .with_context(|| format!("leg price must be a number in {s:?}"))?;
    if price < 0.0 {
        bail!("leg price must be non-negative (got {price})");
    }
    Ok(LegSpec {
        symbol,
        side,
        lots,
        price,
    })
}

#[tokio::main]
async fn main() -> Result<()> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt().with_target(false).init();
    let args = Args::parse();

    let leg_specs: Vec<LegSpec> = args
        .legs
        .iter()
        .map(|s| parse_leg(s))
        .collect::<Result<_>>()?;

    let database_url = std::env::var("DATABASE_URL").context("DATABASE_URL not set")?;
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&database_url)
        .await
        .context("failed to connect to database")?;

    let mut tx = pool.begin().await?;

    // Resolve the book.
    let book_id: i32 = sqlx::query("SELECT book_id FROM books WHERE client_id = $1 AND name = $2")
        .bind(args.client)
        .bind(&args.book)
        .fetch_optional(&mut *tx)
        .await?
        .with_context(|| format!("no book '{}' for client {}", args.book, args.client))?
        .get("book_id");

    // Insert the position.
    let position_id: i32 = sqlx::query(
        "INSERT INTO positions \
            (book_id, strategy, underlying, expiry, entry_spot, entry_at, status, notes, \
             trigger_profit_target_pct, trigger_stop_loss_pct, trigger_dte_force_close, \
             trigger_sigma_reduce, risk_budget) \
         VALUES ($1, $2, $3, $4, CAST($5 AS NUMERIC), NOW(), 'open', $6, \
                 CAST($7 AS NUMERIC), CAST($8 AS NUMERIC), $9, \
                 CAST($10 AS NUMERIC), CAST($11 AS NUMERIC)) \
         RETURNING position_id",
    )
    .bind(book_id)
    .bind(&args.strategy)
    .bind(&args.underlying)
    .bind(args.expiry)
    .bind(args.entry_spot)
    .bind(&args.notes)
    .bind(args.profit_target)
    .bind(args.stop_loss)
    .bind(args.dte_force_close)
    .bind(args.sigma_reduce)
    .bind(args.risk_budget)
    .fetch_one(&mut *tx)
    .await
    .context("insert position")?
    .get("position_id");

    // Insert legs + an opening trade per leg.
    for spec in &leg_specs {
        let token: i64 = sqlx::query(
            "SELECT instrument_token FROM instruments \
             WHERE tradingsymbol = $1 \
             ORDER BY (expiry = $2) DESC NULLS LAST \
             LIMIT 1",
        )
        .bind(&spec.symbol)
        .bind(args.expiry)
        .fetch_optional(&mut *tx)
        .await?
        .with_context(|| {
            format!(
                "instrument '{}' not found — run `python -m trading.jobs refresh_instruments` first",
                spec.symbol
            )
        })?
        .get("instrument_token");

        let leg_id: i32 = sqlx::query(
            "INSERT INTO position_legs \
                (position_id, instrument_token, side, lots, entry_price, is_closed) \
             VALUES ($1, $2, $3, $4, CAST($5 AS NUMERIC), FALSE) \
             RETURNING leg_id",
        )
        .bind(position_id)
        .bind(token)
        .bind(&spec.side)
        .bind(spec.lots)
        .bind(spec.price)
        .fetch_one(&mut *tx)
        .await
        .context("insert leg")?
        .get("leg_id");

        let trade_side = if spec.side == "long" { "buy" } else { "sell" };
        sqlx::query(
            "INSERT INTO trades (leg_id, side, lots, price, executed_at) \
             VALUES ($1, $2, $3, CAST($4 AS NUMERIC), NOW())",
        )
        .bind(leg_id)
        .bind(trade_side)
        .bind(spec.lots)
        .bind(spec.price)
        .execute(&mut *tx)
        .await
        .context("insert trade")?;
    }

    // Audit.
    let after_state = serde_json::json!({
        "position_id": position_id,
        "book_id": book_id,
        "strategy": args.strategy,
        "underlying": args.underlying,
        "expiry": args.expiry.to_string(),
        "legs": leg_specs.len(),
        "status": "open",
    })
    .to_string();
    sqlx::query(
        "INSERT INTO audit_log (actor, action, entity_type, entity_id, after_state, reason) \
         VALUES ($1, 'position_open', 'position', $2, CAST($3 AS JSONB), $4)",
    )
    .bind(&args.actor)
    .bind(position_id as i64)
    .bind(after_state)
    .bind(&args.notes)
    .execute(&mut *tx)
    .await
    .context("insert audit_log")?;

    tx.commit().await.context("commit failed")?;

    println!(
        "✓ Opened position #{position_id} ({} {} {}) with {} leg(s).",
        args.strategy,
        args.underlying,
        args.expiry,
        leg_specs.len()
    );
    println!("  The running engine will subscribe its instruments on the next reload.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_short_leg() {
        let leg = parse_leg("CRUDEOIL26FEB6700CE,short,2,180.5").unwrap();
        assert_eq!(
            leg,
            LegSpec {
                symbol: "CRUDEOIL26FEB6700CE".into(),
                side: "short".into(),
                lots: 2,
                price: 180.5,
            }
        );
    }

    #[test]
    fn trims_whitespace_and_lowercases_side() {
        let leg = parse_leg(" NIFTY24500CE , LONG , 1 , 12 ").unwrap();
        assert_eq!(leg.symbol, "NIFTY24500CE");
        assert_eq!(leg.side, "long");
        assert_eq!(leg.lots, 1);
    }

    #[test]
    fn rejects_wrong_field_count() {
        assert!(parse_leg("ONLY,three,fields").is_err());
        assert!(parse_leg("a,long,1,2,extra").is_err());
    }

    #[test]
    fn rejects_bad_side() {
        assert!(parse_leg("SYM,buy,1,2").is_err());
    }

    #[test]
    fn rejects_nonpositive_lots() {
        assert!(parse_leg("SYM,long,0,2").is_err());
        assert!(parse_leg("SYM,long,-1,2").is_err());
    }
}

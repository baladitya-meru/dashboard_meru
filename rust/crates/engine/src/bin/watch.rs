//! Watchlist CLI — manage extra scrips the engine streams (beyond positions),
//! so they can be charted on the M1 dashboard.
//!
//!   cargo run --bin watch -- --add "NIFTY BANK"
//!   cargo run --bin watch -- --add RELIANCE --mode quote --note "cash equity"
//!   cargo run --bin watch -- --add CRUDEOIL26JULFUT
//!   cargo run --bin watch -- --list
//!   cargo run --bin watch -- --remove RELIANCE
//!
//! The running engine picks up additions within ~30s (its subscription reloader).
//! Removals take effect on the next engine restart (we don't live-unsubscribe yet).

use anyhow::{bail, Context, Result};
use clap::Parser;
use sqlx::postgres::PgPoolOptions;
use sqlx::Row;

#[derive(Parser, Debug)]
#[command(about = "Manage the engine watchlist (extra scrips to stream / chart)")]
struct Args {
    /// Add a scrip by exact tradingsymbol (e.g. "NIFTY BANK", "RELIANCE", "CRUDEOIL26JULFUT").
    #[arg(long, value_name = "TRADINGSYMBOL")]
    add: Option<String>,
    /// Remove a scrip by tradingsymbol.
    #[arg(long, value_name = "TRADINGSYMBOL")]
    remove: Option<String>,
    /// List the current watchlist.
    #[arg(long)]
    list: bool,
    /// Tick mode for --add: ltp | quote | full.
    #[arg(long, default_value = "quote")]
    mode: String,
    /// Optional note for --add.
    #[arg(long)]
    note: Option<String>,
}

#[tokio::main]
async fn main() -> Result<()> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt().with_target(false).init();
    let args = Args::parse();

    let database_url = std::env::var("DATABASE_URL").context("DATABASE_URL not set")?;
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&database_url)
        .await
        .context("failed to connect to database")?;

    if let Some(symbol) = args.add.as_deref() {
        let mode = args.mode.to_ascii_lowercase();
        if !matches!(mode.as_str(), "ltp" | "quote" | "full") {
            bail!("--mode must be ltp|quote|full (got {:?})", args.mode);
        }
        // Prefer the spot/index (NULL expiry), else the nearest-expiry contract.
        let token: i64 = sqlx::query(
            "SELECT instrument_token FROM instruments WHERE tradingsymbol = $1 \
             ORDER BY (expiry IS NULL) DESC, expiry ASC NULLS LAST LIMIT 1",
        )
        .bind(symbol)
        .fetch_optional(&pool)
        .await?
        .with_context(|| {
            format!(
                "no instrument with tradingsymbol '{symbol}' — run \
                 `python -m trading.jobs refresh_instruments` first"
            )
        })?
        .get("instrument_token");

        sqlx::query(
            "INSERT INTO watchlist (instrument_token, mode, note) VALUES ($1, $2, $3) \
             ON CONFLICT (instrument_token) DO UPDATE SET mode = EXCLUDED.mode, note = EXCLUDED.note",
        )
        .bind(token)
        .bind(&mode)
        .bind(&args.note)
        .execute(&pool)
        .await
        .context("insert watchlist")?;

        println!("✓ Watching {symbol} ({mode}). The engine subscribes it within ~30s.");
        return Ok(());
    }

    if let Some(symbol) = args.remove.as_deref() {
        let res = sqlx::query(
            "DELETE FROM watchlist WHERE instrument_token IN \
             (SELECT instrument_token FROM instruments WHERE tradingsymbol = $1)",
        )
        .bind(symbol)
        .execute(&pool)
        .await
        .context("delete watchlist")?;
        if res.rows_affected() == 0 {
            println!("(nothing removed — '{symbol}' was not on the watchlist)");
        } else {
            println!("✓ Removed {symbol}. The engine stops streaming it on its next restart.");
        }
        return Ok(());
    }

    // Default action: list.
    let rows = sqlx::query(
        "SELECT i.tradingsymbol, w.mode, w.note FROM watchlist w \
         JOIN instruments i ON i.instrument_token = w.instrument_token \
         ORDER BY i.tradingsymbol",
    )
    .fetch_all(&pool)
    .await
    .context("query watchlist")?;

    if rows.is_empty() {
        println!("Watchlist is empty. Add one, e.g.: cargo run --bin watch -- --add \"NIFTY BANK\"");
    } else {
        println!("{:<30} {:<6} NOTE", "TRADINGSYMBOL", "MODE");
        for r in &rows {
            let sym: String = r.get("tradingsymbol");
            let mode: String = r.get("mode");
            let note: Option<String> = r.get("note");
            println!("{:<30} {:<6} {}", sym, mode, note.unwrap_or_default());
        }
    }
    Ok(())
}

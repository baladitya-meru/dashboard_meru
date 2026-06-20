//! Batched DB writes.
//!
//! Milestone 1: batches ticks in memory and flushes them to TimescaleDB on an
//! interval using Postgres `COPY ... FROM STDIN (FORMAT csv)`. CSV is used so
//! Postgres parses NUMERIC columns from text — this avoids encoding `f64` into
//! NUMERIC params (sqlx has no such `Encode`). Greeks/chain batches are added in
//! their milestones.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use sqlx::postgres::PgPoolCopyExt;
use sqlx::PgPool;
use tokio::sync::Mutex;
use tracing::{debug, error};

use kite_types::Tick;

/// Columns written for each tick. Depth/array columns are left NULL in M1.
const COPY_TICKS: &str = "COPY ticks \
    (ts, instrument_token, ltp, volume, oi, open_price, high_price, low_price, close_price) \
    FROM STDIN WITH (FORMAT csv, NULL '')";

pub struct PersistenceWriter {
    tick_batch: Mutex<Vec<Tick>>,
    pool: PgPool,
    flush_interval: Duration,
}

impl PersistenceWriter {
    pub fn new(pool: PgPool, flush_interval: Duration) -> Arc<Self> {
        Arc::new(Self {
            tick_batch: Mutex::new(Vec::new()),
            pool,
            flush_interval,
        })
    }

    /// Append a tick to the pending batch.
    pub async fn enqueue_tick(&self, tick: Tick) {
        self.tick_batch.lock().await.push(tick);
    }

    /// Flush the pending tick batch. Returns the number of rows written.
    pub async fn flush(&self) -> Result<usize> {
        let batch: Vec<Tick> = {
            let mut guard = self.tick_batch.lock().await;
            std::mem::take(&mut *guard)
        };
        if batch.is_empty() {
            return Ok(0);
        }
        self.copy_ticks(&batch)
            .await
            .context("failed to COPY ticks batch")?;
        debug!(rows = batch.len(), "flushed ticks");
        Ok(batch.len())
    }

    async fn copy_ticks(&self, ticks: &[Tick]) -> Result<()> {
        let mut buf = String::with_capacity(ticks.len() * 96);
        for t in ticks {
            let (o, h, l, c) = match &t.ohlc {
                Some(ohlc) => (
                    fmt_f64(ohlc.open),
                    fmt_f64(ohlc.high),
                    fmt_f64(ohlc.low),
                    fmt_f64(ohlc.close),
                ),
                None => (String::new(), String::new(), String::new(), String::new()),
            };
            buf.push_str(&format!(
                "{ts},{token},{ltp},{vol},{oi},{o},{h},{l},{c}\n",
                ts = t.timestamp.to_rfc3339(),
                token = t.instrument_token,
                ltp = fmt_f64(t.ltp),
                vol = fmt_opt_u64(t.volume),
                oi = fmt_opt_u64(t.oi),
            ));
        }

        let mut copy = self.pool.copy_in_raw(COPY_TICKS).await?;
        copy.send(buf.as_bytes()).await?;
        copy.finish().await?;
        Ok(())
    }

    /// Background task: flush on the configured interval. Spawn with
    /// `tokio::spawn(writer.clone().run())`.
    pub async fn run(self: Arc<Self>) {
        let mut ticker = tokio::time::interval(self.flush_interval);
        loop {
            ticker.tick().await;
            if let Err(e) = self.flush().await {
                error!("persistence flush failed: {e:#}");
            }
        }
    }
}

fn fmt_f64(v: f64) -> String {
    // Plain decimal (no scientific notation) for the price ranges we handle.
    format!("{v}")
}

fn fmt_opt_u64(v: Option<u64>) -> String {
    v.map(|n| n.to_string()).unwrap_or_default()
}

-- =============================================================
-- 010_straddle: ATM straddle time series (anchored-min over strikes
--   around CMP). One row per (ts, chart_token); chart_token is the
--   instrument charted on the Spot dashboard (e.g. NIFTY 50 index),
--   mapped by the engine to its options underlying.
-- =============================================================
CREATE TABLE straddle (
    ts            TIMESTAMPTZ NOT NULL,
    chart_token   BIGINT NOT NULL,         -- the charted instrument (Spot $instrument)
    underlying    TEXT NOT NULL,           -- options underlying (e.g. 'NIFTY')
    expiry        DATE,
    atm_strike    NUMERIC(20, 4),          -- strike whose CE+PE was the minimum
    straddle      NUMERIC(20, 4),          -- CE_ltp + PE_ltp at that strike
    cmp           NUMERIC(20, 4)           -- underlying CMP used for anchoring
);
SELECT create_hypertable('straddle', 'ts', chunk_time_interval => INTERVAL '1 day');
CREATE INDEX idx_straddle_token_ts ON straddle(chart_token, ts DESC);
SELECT add_retention_policy('straddle', INTERVAL '30 days');

-- =============================================================
-- 005_timescale_hypertables: all time-series tables
--   (option chain hypertables live in 008_option_chain.sql)
-- =============================================================

-- =============================================================
-- TICKS: Raw market data, hypertable
-- =============================================================
CREATE TABLE ticks (
    ts                  TIMESTAMPTZ NOT NULL,
    instrument_token    BIGINT NOT NULL,
    ltp                 NUMERIC(20, 4) NOT NULL,
    last_qty            INTEGER,
    avg_price           NUMERIC(20, 4),
    volume              BIGINT,
    buy_qty             BIGINT,
    sell_qty            BIGINT,
    open_price          NUMERIC(20, 4),
    high_price          NUMERIC(20, 4),
    low_price           NUMERIC(20, 4),
    close_price         NUMERIC(20, 4),
    oi                  BIGINT,
    oi_day_high         BIGINT,
    oi_day_low          BIGINT,
    -- Depth: arrays of 5 elements each
    bid_prices          NUMERIC(20, 4)[],
    bid_quantities      INTEGER[],
    bid_orders          INTEGER[],
    ask_prices          NUMERIC(20, 4)[],
    ask_quantities      INTEGER[],
    ask_orders          INTEGER[]
);
SELECT create_hypertable('ticks', 'ts', chunk_time_interval => INTERVAL '1 day');
CREATE INDEX idx_ticks_instr_ts ON ticks(instrument_token, ts DESC);

-- Retention: keep raw ticks 30 days
SELECT add_retention_policy('ticks', INTERVAL '30 days');

-- Compress after 1 day
ALTER TABLE ticks SET (
    timescaledb.compress,
    timescaledb.compress_segmentby = 'instrument_token',
    timescaledb.compress_orderby = 'ts DESC'
);
SELECT add_compression_policy('ticks', INTERVAL '1 day');

-- =============================================================
-- POSITION_GREEKS: Per-position Greeks snapshots (5-sec interval)
-- =============================================================
CREATE TABLE position_greeks (
    ts                  TIMESTAMPTZ NOT NULL,
    position_id         INTEGER NOT NULL,
    book_id             INTEGER NOT NULL,
    client_id           INTEGER NOT NULL,
    delta               NUMERIC(20, 4),
    gamma               NUMERIC(20, 4),
    vega                NUMERIC(20, 4),
    theta               NUMERIC(20, 4),
    vanna               NUMERIC(20, 4),
    volga               NUMERIC(20, 4),
    charm               NUMERIC(20, 4),
    mtm                 NUMERIC(20, 4),     -- mark-to-market P&L
    spot                NUMERIC(20, 4)      -- underlying spot at this snapshot
);
SELECT create_hypertable('position_greeks', 'ts', chunk_time_interval => INTERVAL '1 day');
CREATE INDEX idx_posgreeks_pos_ts ON position_greeks(position_id, ts DESC);

-- =============================================================
-- BOOK_GREEKS: Aggregated per book and per client
-- =============================================================
CREATE TABLE book_greeks (
    ts                  TIMESTAMPTZ NOT NULL,
    book_id             INTEGER NOT NULL,
    client_id           INTEGER NOT NULL,
    delta               NUMERIC(20, 4),
    gamma               NUMERIC(20, 4),
    vega                NUMERIC(20, 4),
    theta               NUMERIC(20, 4),
    vanna               NUMERIC(20, 4),
    volga               NUMERIC(20, 4),
    mtm                 NUMERIC(20, 4),
    num_positions       INTEGER
);
SELECT create_hypertable('book_greeks', 'ts', chunk_time_interval => INTERVAL '1 day');
CREATE INDEX idx_bookgreeks_book_ts ON book_greeks(book_id, ts DESC);
CREATE INDEX idx_bookgreeks_client_ts ON book_greeks(client_id, ts DESC);

-- =============================================================
-- PNL_ATTRIBUTION: P&L by Greek (snapshot every 30 sec)
-- =============================================================
CREATE TABLE pnl_attribution (
    ts                  TIMESTAMPTZ NOT NULL,
    book_id             INTEGER NOT NULL,
    client_id           INTEGER NOT NULL,
    delta_pnl           NUMERIC(20, 4),
    gamma_pnl           NUMERIC(20, 4),
    vega_pnl            NUMERIC(20, 4),
    theta_pnl           NUMERIC(20, 4),
    vanna_pnl           NUMERIC(20, 4),
    volga_pnl           NUMERIC(20, 4),
    residual            NUMERIC(20, 4),
    total               NUMERIC(20, 4)
);
SELECT create_hypertable('pnl_attribution', 'ts', chunk_time_interval => INTERVAL '7 days');

-- =============================================================
-- IV_SURFACE: Implied vols per strike/expiry (5-sec snapshots)
-- =============================================================
CREATE TABLE iv_surface (
    ts                  TIMESTAMPTZ NOT NULL,
    underlying          TEXT NOT NULL,
    expiry              DATE NOT NULL,
    strike              NUMERIC(20, 4) NOT NULL,
    option_type         TEXT NOT NULL,     -- 'CE' | 'PE'
    iv                  NUMERIC(10, 6),
    forward             NUMERIC(20, 4),
    dte                 NUMERIC(10, 4)
);
SELECT create_hypertable('iv_surface', 'ts', chunk_time_interval => INTERVAL '1 day');
CREATE INDEX idx_iv_underlying_expiry_ts ON iv_surface(underlying, expiry, ts DESC);

-- =============================================================
-- VOL_SURFACE_FIT: SVI / SABR fitted parameters
-- =============================================================
CREATE TABLE vol_surface_fit (
    ts                  TIMESTAMPTZ NOT NULL,
    underlying          TEXT NOT NULL,
    expiry              DATE NOT NULL,
    model               TEXT NOT NULL,     -- 'SVI' | 'SABR'
    params              JSONB NOT NULL,    -- model-specific parameters
    rmse                NUMERIC(10, 6),
    num_strikes_used    INTEGER
);
SELECT create_hypertable('vol_surface_fit', 'ts', chunk_time_interval => INTERVAL '7 days');

-- =============================================================
-- IMPLIED_CORRELATION: Per dispersion underlying (NIFTY/BNF)
-- =============================================================
CREATE TABLE implied_correlation (
    ts                  TIMESTAMPTZ NOT NULL,
    index_name          TEXT NOT NULL,     -- 'NIFTY' | 'BANKNIFTY' | 'FINNIFTY'
    expiry              DATE NOT NULL,
    implied_corr        NUMERIC(10, 6),
    index_atm_iv        NUMERIC(10, 6),
    weighted_constituent_iv NUMERIC(10, 6),
    num_constituents    INTEGER
);
SELECT create_hypertable('implied_correlation', 'ts', chunk_time_interval => INTERVAL '7 days');

-- =============================================================
-- REALIZED_VOL: Daily realized vol per underlying
-- =============================================================
CREATE TABLE realized_vol (
    ts                  TIMESTAMPTZ NOT NULL,  -- end-of-day timestamp
    underlying          TEXT NOT NULL,
    rv_5d               NUMERIC(10, 6),
    rv_10d              NUMERIC(10, 6),
    rv_20d              NUMERIC(10, 6),
    rv_60d              NUMERIC(10, 6),
    PRIMARY KEY (ts, underlying)
);

-- =============================================================
-- VAR_SNAPSHOTS: VaR / stress test results (15-min cadence)
-- =============================================================
CREATE TABLE var_snapshots (
    ts                  TIMESTAMPTZ NOT NULL,
    client_id           INTEGER NOT NULL,
    book_id             INTEGER,           -- nullable: NULL = aggregate
    var_95_1d           NUMERIC(20, 4),
    var_99_1d           NUMERIC(20, 4),
    var_99_10d          NUMERIC(20, 4),
    expected_shortfall_95 NUMERIC(20, 4),
    method              TEXT,              -- 'historical' | 'monte_carlo' | 'parametric'
    confidence_data_points INTEGER
);
SELECT create_hypertable('var_snapshots', 'ts', chunk_time_interval => INTERVAL '30 days');

-- =============================================================
-- STRESS_SCENARIOS: Stress test P&L per scenario
-- =============================================================
CREATE TABLE stress_scenarios (
    ts                  TIMESTAMPTZ NOT NULL,
    client_id           INTEGER NOT NULL,
    book_id             INTEGER,
    scenario_name       TEXT NOT NULL,
    pnl_impact          NUMERIC(20, 4),
    ratio_to_daily_var  NUMERIC(10, 4)
);
SELECT create_hypertable('stress_scenarios', 'ts', chunk_time_interval => INTERVAL '30 days');

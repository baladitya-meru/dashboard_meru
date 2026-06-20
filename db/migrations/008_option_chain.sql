-- =============================================================
-- 008_option_chain: full Sensibull-style option chain
-- =============================================================

-- =============================================================
-- OPTION_CHAIN_SNAPSHOT: Full per-strike chain snapshot
--   One row per (ts, instrument_token). Captures EVERY field shown
--   in a Sensibull-style chain for every strike (both CE and PE),
--   at each snapshot interval. Heaviest time series in the system —
--   compression + retention below are mandatory.
-- =============================================================
CREATE TABLE option_chain_snapshot (
    ts                  TIMESTAMPTZ NOT NULL,
    instrument_token    BIGINT NOT NULL,
    underlying          TEXT NOT NULL,
    expiry              DATE NOT NULL,
    strike              NUMERIC(20, 4) NOT NULL,
    option_type         TEXT NOT NULL,        -- 'CE' | 'PE'
    -- Quote
    ltp                 NUMERIC(20, 4),
    ltp_change          NUMERIC(20, 4),       -- vs previous close
    ltp_change_pct      NUMERIC(10, 4),
    bid                 NUMERIC(20, 4),       -- best bid (Full-mode depth)
    offer               NUMERIC(20, 4),       -- best ask (Full-mode depth)
    volume              BIGINT,
    -- Open interest
    oi                  BIGINT,
    oi_lots             NUMERIC(20, 4),       -- oi / lot_size
    oi_change           BIGINT,               -- vs day-open baseline
    oi_change_pct       NUMERIC(10, 4),
    -- Vol
    iv                  NUMERIC(10, 6),
    iv_change           NUMERIC(10, 6),       -- vs day-open baseline (per strike)
    -- Greeks (per unit of underlying; UI scales by lot_size when Per-Lot)
    delta               NUMERIC(20, 6),
    gamma               NUMERIC(20, 6),
    theta               NUMERIC(20, 6),
    vega                NUMERIC(20, 6),
    vanna               NUMERIC(20, 6),
    volga               NUMERIC(20, 6),
    -- Context used for the computation
    forward             NUMERIC(20, 4),       -- near-month future used as F
    spot                NUMERIC(20, 4),       -- cash underlying (if available)
    dte                 NUMERIC(10, 4),
    -- Derived value decomposition
    intrinsic_spot      NUMERIC(20, 4),
    intrinsic_fut       NUMERIC(20, 4),
    time_value          NUMERIC(20, 4),
    breakeven           NUMERIC(20, 4),
    breakeven_pct       NUMERIC(10, 4),
    prob_itm            NUMERIC(10, 6),       -- N(d2) call / N(-d2) put
    pcr_strike          NUMERIC(10, 4)        -- put OI / call OI at this strike
);
SELECT create_hypertable('option_chain_snapshot', 'ts', chunk_time_interval => INTERVAL '1 day');
CREATE INDEX idx_chain_underlying_expiry_ts ON option_chain_snapshot(underlying, expiry, ts DESC);
CREATE INDEX idx_chain_instr_ts ON option_chain_snapshot(instrument_token, ts DESC);

-- Retention: align with raw ticks (30 days)
SELECT add_retention_policy('option_chain_snapshot', INTERVAL '30 days');

-- Compress after 1 day (mandatory — this table grows fast)
ALTER TABLE option_chain_snapshot SET (
    timescaledb.compress,
    timescaledb.compress_segmentby = 'instrument_token',
    timescaledb.compress_orderby = 'ts DESC'
);
SELECT add_compression_policy('option_chain_snapshot', INTERVAL '1 day');

-- =============================================================
-- CHAIN_HEADER_SNAPSHOT: Per (underlying, expiry) header metrics
-- =============================================================
CREATE TABLE chain_header_snapshot (
    ts                  TIMESTAMPTZ NOT NULL,
    underlying          TEXT NOT NULL,
    expiry              DATE NOT NULL,
    fut_price           NUMERIC(20, 4),       -- near-month future LTP
    india_vix           NUMERIC(10, 4),       -- India VIX index LTP
    atm_strike          NUMERIC(20, 4),       -- strike nearest forward
    atm_iv              NUMERIC(10, 6),
    ivp                 NUMERIC(10, 4),       -- IV percentile vs ~1Y ATM-IV history
    total_call_oi       BIGINT,
    total_put_oi        BIGINT,
    pcr_total           NUMERIC(10, 4)        -- Σ put OI / Σ call OI
);
SELECT create_hypertable('chain_header_snapshot', 'ts', chunk_time_interval => INTERVAL '1 day');
CREATE INDEX idx_chainhdr_underlying_expiry_ts ON chain_header_snapshot(underlying, expiry, ts DESC);
SELECT add_retention_policy('chain_header_snapshot', INTERVAL '30 days');

-- =============================================================
-- CHAIN_LATEST: the option chain data contract (UI-agnostic).
--   Most recent snapshot per strike, enriched with instrument
--   metadata and the operator's existing-position overlay.
-- =============================================================
CREATE VIEW chain_latest AS
SELECT DISTINCT ON (s.instrument_token)
    s.*,
    i.tradingsymbol,
    i.lot_size,
    pos.net_lots          AS existing_net_lots,
    pos.position_ids      AS existing_position_ids
FROM option_chain_snapshot s
JOIN instruments i ON i.instrument_token = s.instrument_token
LEFT JOIN LATERAL (
    SELECT
        sum(CASE WHEN pl.side = 'long' THEN pl.lots ELSE -pl.lots END) AS net_lots,
        array_agg(DISTINCT pl.position_id)                              AS position_ids
    FROM position_legs pl
    JOIN positions p ON p.position_id = pl.position_id
    WHERE pl.instrument_token = s.instrument_token
      AND pl.is_closed = FALSE
      AND p.status = 'open'
) pos ON true
ORDER BY s.instrument_token, s.ts DESC;

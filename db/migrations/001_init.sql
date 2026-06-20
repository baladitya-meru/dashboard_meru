-- =============================================================
-- 001_init: extensions + foundational non-client tables
-- =============================================================
CREATE EXTENSION IF NOT EXISTS timescaledb;

-- =============================================================
-- INSTRUMENTS: Cached daily from Kite instruments dump
-- =============================================================
CREATE TABLE instruments (
    instrument_token    BIGINT PRIMARY KEY,
    exchange_token      BIGINT,
    tradingsymbol       TEXT NOT NULL,
    name                TEXT,
    underlying          TEXT,              -- 'NIFTY', 'CRUDEOIL', etc.
    expiry              DATE,
    strike              NUMERIC(20, 2),
    tick_size           NUMERIC(10, 4),
    lot_size            INTEGER,
    instrument_type     TEXT,              -- 'CE' | 'PE' | 'FUT' | 'EQ'
    segment             TEXT,              -- 'NFO-OPT', 'MCX-OPT', etc.
    exchange            TEXT,
    refreshed_at        TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_instr_underlying ON instruments(underlying, expiry, strike);
CREATE INDEX idx_instr_tradingsymbol ON instruments(tradingsymbol);

-- =============================================================
-- CONFIG_STORE: Runtime configuration (limits, parameters)
-- =============================================================
CREATE TABLE config_store (
    key                 TEXT PRIMARY KEY,
    value               JSONB NOT NULL,
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_by          TEXT
);

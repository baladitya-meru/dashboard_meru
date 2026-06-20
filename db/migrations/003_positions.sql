-- =============================================================
-- 003_positions: positions, legs, immutable trade log
-- =============================================================

-- =============================================================
-- POSITIONS: Open and closed positions
-- =============================================================
CREATE TABLE positions (
    position_id         SERIAL PRIMARY KEY,
    book_id             INTEGER NOT NULL REFERENCES books(book_id),
    strategy            TEXT NOT NULL,     -- 'strangle', 'iron_fly', 'calendar', 'risk_reversal', 'dispersion_leg', etc.
    underlying          TEXT NOT NULL,
    expiry              DATE NOT NULL,
    entry_spot          NUMERIC(20, 4),
    entry_at            TIMESTAMPTZ NOT NULL,
    closed_at           TIMESTAMPTZ,
    status              TEXT NOT NULL DEFAULT 'open',  -- 'open' | 'closed' | 'expired' | 'rolled'
    notes               TEXT,
    -- Triggers (snapshot at entry, used by alert engine)
    trigger_profit_target_pct  NUMERIC(8, 4),  -- e.g., 0.50 = 50%
    trigger_stop_loss_pct      NUMERIC(8, 4),  -- e.g., -1.0 = 100% of risk budget
    trigger_dte_force_close    INTEGER,        -- e.g., 7 days
    trigger_sigma_reduce       NUMERIC(8, 4),  -- e.g., 1.0 sigma
    risk_budget                NUMERIC(20, 2)  -- INR max loss tolerated
);
CREATE INDEX idx_pos_book_status ON positions(book_id, status);
CREATE INDEX idx_pos_underlying_expiry ON positions(underlying, expiry);

-- =============================================================
-- POSITION_LEGS: Individual option contracts within a position
-- =============================================================
CREATE TABLE position_legs (
    leg_id              SERIAL PRIMARY KEY,
    position_id         INTEGER NOT NULL REFERENCES positions(position_id),
    instrument_token    BIGINT NOT NULL REFERENCES instruments(instrument_token),
    side                TEXT NOT NULL,     -- 'long' | 'short'
    lots                INTEGER NOT NULL,
    entry_price         NUMERIC(20, 4) NOT NULL,
    entry_iv            NUMERIC(10, 6),
    closed_at           TIMESTAMPTZ,
    close_price         NUMERIC(20, 4),
    is_closed           BOOLEAN NOT NULL DEFAULT FALSE
);
CREATE INDEX idx_leg_position ON position_legs(position_id);
CREATE INDEX idx_leg_instrument ON position_legs(instrument_token);

-- =============================================================
-- TRADES: Immutable log of every fill
-- =============================================================
CREATE TABLE trades (
    trade_id            SERIAL PRIMARY KEY,
    leg_id              INTEGER NOT NULL REFERENCES position_legs(leg_id),
    side                TEXT NOT NULL,     -- 'buy' | 'sell'
    lots                INTEGER NOT NULL,
    price               NUMERIC(20, 4) NOT NULL,
    executed_at         TIMESTAMPTZ NOT NULL,
    broker_order_id     TEXT,              -- nullable; manual trades may not have one
    broker_trade_id     TEXT,
    fees                NUMERIC(20, 4) DEFAULT 0,
    notes               TEXT
);
CREATE INDEX idx_trade_leg ON trades(leg_id);

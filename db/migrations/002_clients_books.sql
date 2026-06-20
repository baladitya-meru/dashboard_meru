-- =============================================================
-- 002_clients_books: clients, per-client limits, books
-- =============================================================

-- =============================================================
-- CLIENTS: Logical strategy sub-accounts
-- =============================================================
CREATE TABLE clients (
    client_id           SERIAL PRIMARY KEY,
    name                TEXT NOT NULL UNIQUE,
    capital_allocated   NUMERIC(20, 2) NOT NULL,   -- INR
    risk_profile        TEXT NOT NULL,              -- 'conservative' | 'moderate' | 'aggressive'
    strategy_mandate    TEXT NOT NULL,              -- free text description
    active              BOOLEAN NOT NULL DEFAULT TRUE,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- =============================================================
-- CLIENT_LIMITS: Risk limits per client
-- =============================================================
CREATE TABLE client_limits (
    client_id           INTEGER PRIMARY KEY REFERENCES clients(client_id),
    max_gross_vega      NUMERIC(20, 2),    -- INR per vol point
    max_gross_gamma     NUMERIC(20, 2),    -- INR per 1% move
    max_net_delta_pct   NUMERIC(8, 4),     -- as % of capital
    max_daily_var_95    NUMERIC(20, 2),    -- INR
    max_daily_loss_pct  NUMERIC(8, 4),     -- as % of capital
    max_drawdown_pct    NUMERIC(8, 4),     -- as % of peak
    max_margin_util_pct NUMERIC(8, 4),
    max_positions       INTEGER,
    max_single_underlying_vega_pct NUMERIC(8, 4), -- concentration
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- =============================================================
-- BOOKS: Strategy family within a client
-- =============================================================
CREATE TABLE books (
    book_id             SERIAL PRIMARY KEY,
    client_id           INTEGER NOT NULL REFERENCES clients(client_id),
    name                TEXT NOT NULL,
    book_type           TEXT NOT NULL,     -- 'commodity_vol' | 'dispersion'
    capital_allocated   NUMERIC(20, 2) NOT NULL,
    active              BOOLEAN NOT NULL DEFAULT TRUE,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE(client_id, name)
);

-- =============================================================
-- 009_watchlist: extra instruments to stream beyond positions
--   The engine subscribes these (in addition to position legs +
--   forwards) so they can be charted on the M1 dashboard. Managed
--   via the `watch` CLI.
-- =============================================================
CREATE TABLE IF NOT EXISTS watchlist (
    instrument_token    BIGINT PRIMARY KEY REFERENCES instruments(instrument_token),
    mode                TEXT NOT NULL DEFAULT 'quote',  -- 'ltp' | 'quote' | 'full'
    note                TEXT,
    added_at            TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

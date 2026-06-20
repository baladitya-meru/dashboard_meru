-- =============================================================
-- 011_keep_all_data: operator decision — never delete market data.
--   Removes the 30-day retention policies added in 001/008/010.
--   Compression policies stay (they shrink old chunks, delete nothing).
-- =============================================================
SELECT remove_retention_policy('ticks', if_exists => true);
SELECT remove_retention_policy('straddle', if_exists => true);
SELECT remove_retention_policy('option_chain_snapshot', if_exists => true);
SELECT remove_retention_policy('chain_header_snapshot', if_exists => true);

-- =============================================================
-- 006_continuous_aggregates: pre-aggregated views for Grafana
-- =============================================================

-- 1-minute OHLC per instrument (for charts)
CREATE MATERIALIZED VIEW ticks_1m
WITH (timescaledb.continuous) AS
SELECT
    time_bucket('1 minute', ts) AS bucket,
    instrument_token,
    first(ltp, ts) AS open,
    max(ltp) AS high,
    min(ltp) AS low,
    last(ltp, ts) AS close,
    last(volume, ts) - first(volume, ts) AS volume_traded,
    last(oi, ts) AS oi
FROM ticks
GROUP BY bucket, instrument_token;

SELECT add_continuous_aggregate_policy('ticks_1m',
    start_offset => INTERVAL '2 hours',
    end_offset => INTERVAL '1 minute',
    schedule_interval => INTERVAL '1 minute');

-- Daily book Greeks summary
CREATE MATERIALIZED VIEW book_greeks_daily
WITH (timescaledb.continuous) AS
SELECT
    time_bucket('1 day', ts) AS day,
    book_id,
    client_id,
    avg(vega) AS avg_vega,
    max(abs(vega)) AS max_abs_vega,
    avg(gamma) AS avg_gamma,
    avg(theta) AS avg_theta,
    last(mtm, ts) AS eod_mtm
FROM book_greeks
GROUP BY day, book_id, client_id;

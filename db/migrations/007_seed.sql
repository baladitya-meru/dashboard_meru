-- =============================================================
-- 007_seed: minimal development seed data
--   Safe to delete in production. Provides one client + two books
--   so dashboards and the position CLI have something to attach to.
-- =============================================================

INSERT INTO clients (name, capital_allocated, risk_profile, strategy_mandate)
VALUES ('demo', 10000000.00, 'moderate', 'Dev/demo client — commodity vol + dispersion')
ON CONFLICT (name) DO NOTHING;

INSERT INTO client_limits (
    client_id, max_gross_vega, max_gross_gamma, max_net_delta_pct,
    max_daily_var_95, max_daily_loss_pct, max_drawdown_pct,
    max_margin_util_pct, max_positions, max_single_underlying_vega_pct
)
SELECT client_id,
       500000.00,   -- max_gross_vega (INR per vol point)
       200000.00,   -- max_gross_gamma (INR per 1% move)
       0.01,        -- max_net_delta_pct (1% of capital)
       300000.00,   -- max_daily_var_95 (INR)
       0.02,        -- max_daily_loss_pct
       0.10,        -- max_drawdown_pct
       0.75,        -- max_margin_util_pct
       10,          -- max_positions
       0.50         -- max_single_underlying_vega_pct
FROM clients WHERE name = 'demo'
ON CONFLICT (client_id) DO NOTHING;

INSERT INTO books (client_id, name, book_type, capital_allocated)
SELECT client_id, 'commodity_vol', 'commodity_vol', 5000000.00
FROM clients WHERE name = 'demo'
ON CONFLICT (client_id, name) DO NOTHING;

INSERT INTO books (client_id, name, book_type, capital_allocated)
SELECT client_id, 'dispersion', 'dispersion', 5000000.00
FROM clients WHERE name = 'demo'
ON CONFLICT (client_id, name) DO NOTHING;

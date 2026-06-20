-- =============================================================
-- 004_alerts_audit: fired alerts + state-change audit log
-- =============================================================

-- =============================================================
-- ALERTS: Fired alerts (active and historical)
-- =============================================================
CREATE TABLE alerts (
    alert_id            SERIAL PRIMARY KEY,
    fired_at            TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    client_id           INTEGER REFERENCES clients(client_id),
    book_id             INTEGER REFERENCES books(book_id),
    position_id         INTEGER REFERENCES positions(position_id),
    severity            TEXT NOT NULL,     -- 'yellow' | 'orange' | 'red' | 'black'
    category            TEXT NOT NULL,     -- 'greeks' | 'pnl' | 'position' | 'market' | 'operational'
    rule_name           TEXT NOT NULL,
    message             TEXT NOT NULL,
    payload             JSONB,             -- supporting data
    status              TEXT NOT NULL DEFAULT 'active', -- 'active' | 'acknowledged' | 'resolved'
    acknowledged_at     TIMESTAMPTZ,
    resolved_at         TIMESTAMPTZ,
    resolution_notes    TEXT
);
CREATE INDEX idx_alert_status ON alerts(status, fired_at DESC);
CREATE INDEX idx_alert_client ON alerts(client_id, fired_at DESC);

-- =============================================================
-- AUDIT_LOG: Every state-changing operation
-- =============================================================
CREATE TABLE audit_log (
    audit_id            BIGSERIAL PRIMARY KEY,
    occurred_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    actor               TEXT NOT NULL,     -- 'system' or operator name
    action              TEXT NOT NULL,     -- 'position_open' | 'position_close' | 'leg_add' | 'manual_override' | etc.
    entity_type         TEXT,              -- 'position', 'leg', 'limit', etc.
    entity_id           BIGINT,
    before_state        JSONB,
    after_state         JSONB,
    reason              TEXT
);
CREATE INDEX idx_audit_entity ON audit_log(entity_type, entity_id, occurred_at DESC);

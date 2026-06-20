-- =============================================================
-- 012_research: research notes for the terminal's RESEARCH section.
--   kind = 'strategy' (Strategies tab) | 'library' (Library tab).
-- =============================================================
CREATE TABLE research_notes (
    id          SERIAL PRIMARY KEY,
    kind        TEXT NOT NULL CHECK (kind IN ('strategy', 'library')),
    title       TEXT NOT NULL,
    body        TEXT NOT NULL DEFAULT '',
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_research_kind_updated ON research_notes(kind, updated_at DESC);

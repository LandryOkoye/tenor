-- User-created, single-market pools share the existing vault transaction and
-- settlement machinery while remaining separate from curated baskets.
ALTER TABLE basket_templates
    ADD COLUMN is_pool BOOLEAN NOT NULL DEFAULT FALSE;

CREATE INDEX basket_templates_pools_idx
    ON basket_templates (published_at DESC)
    WHERE is_pool = TRUE;

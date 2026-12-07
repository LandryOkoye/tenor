-- Early payout (ADR 0003): every early-payout transaction we build.
-- Market state itself lives on chain (HoldMarket / Ticket / Pool accounts).
CREATE TABLE early_txs (
    id                      UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id                 UUID NOT NULL REFERENCES users (id),
    market_id               TEXT NOT NULL,      -- Panta market id (= Event pubkey)
    kind                    TEXT NOT NULL,      -- hold_buy | advance | settle | attest | init_pool
    amount_usdc             BIGINT,             -- hold_buy amount / advance quoted
    built_message           BYTEA NOT NULL,
    last_valid_block_height BIGINT,
    tx_signature            TEXT,
    status                  TEXT NOT NULL DEFAULT 'built', -- built | submitted | confirmed | failed
    error_code              TEXT,
    created_at              TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at              TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX early_txs_user_idx ON early_txs (user_id);

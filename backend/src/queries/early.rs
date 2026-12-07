//! Early-payout transactions (`early_txs`, migration 0008).

use chrono::{DateTime, Utc};
use deadpool_postgres::Client;
use uuid::Uuid;

#[allow(clippy::too_many_arguments)]
pub async fn insert_tx(
    client: &Client,
    user_id: Uuid,
    market_id: &str,
    kind: &str,
    amount_usdc: Option<i64>,
    built_message: &[u8],
    last_valid_block_height: Option<i64>,
) -> Result<Uuid, tokio_postgres::Error> {
    let row = client
        .query_one(
            "INSERT INTO early_txs (user_id, market_id, kind, amount_usdc, built_message,
                                    last_valid_block_height)
             VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
            &[
                &user_id,
                &market_id,
                &kind,
                &amount_usdc,
                &built_message,
                &last_valid_block_height,
            ],
        )
        .await?;
    Ok(row.get(0))
}

pub struct EarlyTxRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub market_id: String,
    pub kind: String,
    pub amount_usdc: Option<i64>,
    pub built_message: Vec<u8>,
    pub last_valid_block_height: Option<i64>,
    pub tx_signature: Option<String>,
    pub status: String,
    pub error_code: Option<String>,
    pub created_at: DateTime<Utc>,
}

pub async fn get_tx(
    client: &Client,
    id: Uuid,
) -> Result<Option<EarlyTxRow>, tokio_postgres::Error> {
    let row = client
        .query_opt(
            "SELECT id, user_id, market_id, kind, amount_usdc, built_message,
                    last_valid_block_height, tx_signature, status, error_code, created_at
             FROM early_txs WHERE id = $1",
            &[&id],
        )
        .await?;
    Ok(row.map(|r| EarlyTxRow {
        id: r.get(0),
        user_id: r.get(1),
        market_id: r.get(2),
        kind: r.get(3),
        amount_usdc: r.get(4),
        built_message: r.get(5),
        last_valid_block_height: r.get(6),
        tx_signature: r.get(7),
        status: r.get(8),
        error_code: r.get(9),
        created_at: r.get(10),
    }))
}

/// Move an early tx `from` -> `to` (no-op otherwise). Returns true if moved.
pub async fn transition_tx(
    client: &Client,
    id: Uuid,
    from: &str,
    to: &str,
    signature: Option<&str>,
    error_code: Option<&str>,
) -> Result<bool, tokio_postgres::Error> {
    let n = client
        .execute(
            "UPDATE early_txs SET status = $3, tx_signature = COALESCE($4, tx_signature),
                                  error_code = $5, updated_at = now()
             WHERE id = $1 AND status = $2",
            &[&id, &from, &to, &signature, &error_code],
        )
        .await?;
    Ok(n == 1)
}

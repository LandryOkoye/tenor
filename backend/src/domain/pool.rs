use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

use crate::domain::{Side, VaultBuildResponse};

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CreatePoolRequest {
    pub title: String,
    pub market_id: String,
    pub side: Side,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PoolCreateResponse {
    pub slug: String,
    pub build: VaultBuildResponse,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PoolSummary {
    pub id: Uuid,
    pub slug: String,
    pub title: String,
    pub market_id: String,
    pub market_title: String,
    pub side: Side,
    pub status: String,
    pub creator_wallet: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PoolDetail {
    pub pool: PoolSummary,
    pub description: String,
    pub mint: String,
    pub vault: String,
    pub nav_usdc: Option<String>,
    pub supply: Option<String>,
    pub nav_per_token: Option<String>,
}

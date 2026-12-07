use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

use crate::domain::market::Side;
use crate::domain::order::TxSummary;

/// Early payout state of one market (ADR 0003). Everything is read on chain.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EarlyMarketView {
    pub market_id: String,
    /// The advance pool exists (early payout is set up on this deployment).
    pub enabled: bool,
    /// Panta fixed the payout pool (market left its primary phase). Advances
    /// need this; buying through Tenor needs the opposite (primary phase).
    pub graduated: bool,
    pub resolved: bool,
    /// Attested "effectively decided" outcome, if any.
    pub decision: Option<Side>,
    /// Panta paid the hold and the winner is known; tickets can settle.
    pub finalized: bool,
    pub win_side: Option<Side>,
    /// USDC a winning share pays if that side wins (Panta parimutuel), decimal string.
    pub payout_per_share_yes: Option<String>,
    pub payout_per_share_no: Option<String>,
    pub haircut_bps: Option<i32>,
    pub fee_bps: Option<i32>,
    /// Idle USDC in the advance pool (base units).
    pub pool_available_usdc: Option<String>,
    /// Shares held through Tenor on this market (all users).
    pub hold_yes_shares: String,
    pub hold_no_shares: String,
    /// The caller's ticket (when `?wallet=` is given and they hold one).
    pub ticket: Option<EarlyTicketView>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EarlyTicketView {
    pub yes_shares: String,
    pub no_shares: String,
    /// Advance already paid out (0 if none), and the fee owed on it.
    pub advanced_usdc: String,
    pub advance_fee_usdc: String,
    /// Expected Panta payout of the decided (or final) side's shares.
    pub expected_payout_usdc: Option<String>,
    /// What `advance` would pay right now, when allowed.
    pub advance_available_usdc: Option<String>,
    pub can_advance: bool,
    pub can_settle: bool,
}

/// `GET /v1/early/markets` row: markets that have a Tenor hold.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EarlyMarketRow {
    pub market_id: String,
    pub title: Option<String>,
    pub decision: Option<Side>,
}

/// `POST /v1/early/markets/{id}/hold`
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EarlyHoldRequest {
    pub side: Side,
    /// USDC base units, integer string (min 1 USDC). Panta's 2% fee is inside it.
    pub amount_usdc: String,
    /// Tolerance on shares vs simulation (1–1000, default from config).
    pub slippage_bps: Option<i32>,
}

/// `POST /v1/admin/early/markets/{id}/attest` — `null` clears the mark.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EarlyAttestRequest {
    pub outcome: Option<Side>,
}

/// `POST /v1/admin/early/pool` — create the advance pool (admin = attestor).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EarlyPoolRequest {
    pub haircut_bps: i32,
    pub fee_bps: i32,
}

/// Build response for every early-payout tx. Sign `transactions` and send
/// them to `/v1/early/txs/{tx_id}/submit`.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EarlyBuildResponse {
    pub tx_id: Uuid,
    pub transactions: Vec<String>,
    pub summary: TxSummary,
}

/// `GET /v1/early/txs/{tx_id}` and submit response.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EarlyTxView {
    pub tx_id: Uuid,
    pub market_id: String,
    /// `hold_buy` | `advance` | `settle` | `attest` | `init_pool`
    pub kind: String,
    /// `built` | `submitted` | `confirmed` | `failed`
    pub status: String,
    pub amount_usdc: Option<String>,
    pub tx_signature: Option<String>,
    pub error_code: Option<String>,
    pub created_at: DateTime<Utc>,
}

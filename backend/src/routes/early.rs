//! Early payout (ADR 0003): advances on Panta positions whose outcome is
//! effectively decided. Same guarantees as every other trade: the server
//! builds, validates and simulates; the wallet signs; submit only accepts the
//! exact bytes we built (`settlement`).
//!
//! Users:  `GET /v1/early/markets`, `GET /v1/early/markets/{id}?wallet=`,
//!         `POST /v1/early/markets/{id}/hold | advance | settle`,
//!         `POST /v1/early/txs/{tx_id}/submit`, `GET /v1/early/txs/{tx_id}`
//! Admin:  `POST /v1/admin/early/pool`, `POST /v1/admin/early/markets/{id}/attest`

use std::collections::HashMap;
use std::str::FromStr;

use axum::{
    extract::{Path, Query, State},
    Json,
};
use solana_sdk::{instruction::Instruction, pubkey::Pubkey};
use uuid::Uuid;

use crate::auth::{AdminUser, AuthUser};
use crate::domain::{
    EarlyAttestRequest, EarlyBuildResponse, EarlyHoldRequest, EarlyMarketRow, EarlyMarketView,
    EarlyPoolRequest, EarlyTicketView, EarlyTxView, Side, SubmitRequest, TxSummary,
};
use crate::early::{self, EarlyAddresses, NONE};
use crate::error::AppError;
use crate::panta;
use crate::queries;
use crate::routes::orders::encode_tx;
use crate::settlement;
use crate::solana_tx::AssembledTx;
use crate::state::AppState;
use crate::vault;

const MIN_HOLD: i64 = 1_000_000;
const BUY_CU: u32 = 300_000;
const SETTLE_CU: u32 = 400_000;
const SMALL_CU: u32 = 100_000;

struct Ctx {
    program: Pubkey,
    usdc: Pubkey,
}

fn ctx(state: &AppState) -> Result<Ctx, AppError> {
    let program =
        state.config.vault_program_id.as_deref().ok_or_else(|| {
            AppError::bad_request("EARLY_DISABLED", "early payout is not configured")
        })?;
    if state.solana.is_mock() {
        return Err(AppError::bad_request(
            "EARLY_DISABLED",
            "early payout needs a real Solana RPC (PANTA_MOCK=false)",
        ));
    }
    Ok(Ctx {
        program: parse_pk(program)?,
        usdc: parse_pk(&state.config.usdc_mint)?,
    })
}

fn parse_pk(s: &str) -> Result<Pubkey, AppError> {
    Pubkey::from_str(s)
        .map_err(|_| AppError::bad_request("INVALID_PUBKEY", format!("{s} is not a pubkey")))
}

fn side_of(v: u8) -> Option<Side> {
    match v {
        0 => Some(Side::Yes),
        1 => Some(Side::No),
        _ => None,
    }
}
fn side_u8(s: Side) -> u8 {
    match s {
        Side::Yes => 0,
        Side::No => 1,
    }
}

fn addresses(c: &Ctx, market_id: &str) -> Result<EarlyAddresses, AppError> {
    Ok(early::addresses(&c.program, &parse_pk(market_id)?, &c.usdc))
}

async fn prepare(
    state: &AppState,
    payer: &Pubkey,
    ixs: Vec<Instruction>,
    cu: u32,
) -> Result<AssembledTx, AppError> {
    let assembled = state.solana.assemble(payer, vec![ixs], None, cu).await?;
    state.solana.validate(&assembled.tx, payer, None)?;
    state.solana.simulate(&assembled.tx).await?;
    Ok(assembled)
}

#[allow(clippy::too_many_arguments)]
async fn record(
    state: &AppState,
    user_id: Uuid,
    market_id: &str,
    kind: &str,
    amount: Option<i64>,
    assembled: &AssembledTx,
    lines: Vec<String>,
    total: i64,
) -> Result<Json<EarlyBuildResponse>, AppError> {
    let client = state.db.get().await?;
    let tx_id = queries::early::insert_tx(
        &client,
        user_id,
        market_id,
        kind,
        amount,
        &assembled.message_bytes(),
        assembled.expiry(),
    )
    .await?;
    Ok(Json(EarlyBuildResponse {
        tx_id,
        transactions: vec![encode_tx(&assembled.tx)?],
        summary: TxSummary {
            summary_lines: lines,
            total_usdc: total.to_string(),
            our_fee_usdc: "0".into(),
            panta_fees_usdc: "0".into(),
            notices: vec![
                "Early payout is an advance from Tenor's pool, repaid from your Panta winnings at resolution.".into(),
                "Powered by Panta.".into(),
            ],
        },
    }))
}

fn human(v: u64) -> String {
    panta::usdc_base_to_human(v as i64)
}

// --- reads -------------------------------------------------------------------

/// `GET /v1/early/markets` — markets with a Tenor hold, and their decision.
pub async fn list(State(state): State<AppState>) -> Result<Json<Vec<EarlyMarketRow>>, AppError> {
    let c = ctx(&state)?;
    let holds = early::hold_markets(&state.solana, &c.program).await?;
    let client = state.db.get().await?;
    let mut rows = Vec::with_capacity(holds.len());
    for (event, decision) in holds {
        let id = event.to_string();
        let title = queries::markets::get_market(&client, &id)
            .await?
            .map(|m| m.title);
        rows.push(EarlyMarketRow {
            market_id: id,
            title,
            decision: side_of(decision),
        });
    }
    Ok(Json(rows))
}

/// `GET /v1/early/markets/{id}?wallet=` — on-chain early payout state.
pub async fn market(
    State(state): State<AppState>,
    Path(market_id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<EarlyMarketView>, AppError> {
    let c = ctx(&state)?;
    let a = addresses(&c, &market_id)?;
    let wallet = q.get("wallet").map(|w| parse_pk(w)).transpose()?;
    let s = early::read_state(&state.solana, &a, wallet.as_ref()).await?;
    let ev = s
        .event
        .clone()
        .ok_or_else(|| AppError::not_found("Panta market account not found"))?;
    let m = s.market.clone().unwrap_or(early::HoldMarketState {
        decision: NONE,
        win_side: NONE,
        ..Default::default()
    });
    let graduated = ev.payout_pool > 0;

    let ticket = s.ticket.as_ref().map(|t| {
        let side = if m.finalized { m.win_side } else { m.decision };
        let shares = match side {
            0 => t.yes_shares,
            1 => t.no_shares,
            _ => 0,
        };
        let expected = (side != NONE).then(|| ev.expected(side, shares));
        let quote = match (&s.pool, expected) {
            (Some(p), Some(e)) => Some(early::advance_amounts(e, p.haircut_bps, p.fee_bps)),
            _ => None,
        };
        let can_advance = !m.finalized
            && m.decision != NONE
            && graduated
            && t.advanced == 0
            && shares > 0
            && matches!((&s.pool, quote), (Some(p), Some((adv, _))) if adv > 0 && p.cash >= adv);
        EarlyTicketView {
            yes_shares: t.yes_shares.to_string(),
            no_shares: t.no_shares.to_string(),
            advanced_usdc: t.advanced.to_string(),
            advance_fee_usdc: t.advance_fee.to_string(),
            expected_payout_usdc: expected.map(|e| e.to_string()),
            advance_available_usdc: can_advance.then(|| quote.unwrap().0.to_string()),
            can_advance,
            can_settle: m.finalized || ev.resolved_at.is_some(),
        }
    });

    Ok(Json(EarlyMarketView {
        market_id,
        enabled: s.pool.is_some(),
        graduated,
        resolved: ev.resolved_at.is_some(),
        decision: side_of(m.decision),
        finalized: m.finalized,
        win_side: m.finalized.then(|| side_of(m.win_side)).flatten(),
        payout_per_share_yes: ev.rate(0).map(|r| format!("{r:.4}")),
        payout_per_share_no: ev.rate(1).map(|r| format!("{r:.4}")),
        haircut_bps: s.pool.as_ref().map(|p| p.haircut_bps as i32),
        fee_bps: s.pool.as_ref().map(|p| p.fee_bps as i32),
        pool_available_usdc: s.pool.as_ref().map(|p| p.cash.to_string()),
        hold_yes_shares: m.yes_shares.to_string(),
        hold_no_shares: m.no_shares.to_string(),
        ticket,
    }))
}

// --- user transactions -----------------------------------------------------------

/// `POST /v1/early/markets/{id}/hold` — buy through Tenor's hold so the
/// position is eligible for early payout. Simulates once to learn the shares,
/// then bakes `min_shares = expected × (1 − slippage)` into the real tx.
pub async fn hold(
    State(state): State<AppState>,
    user: AuthUser,
    Path(market_id): Path<String>,
    Json(req): Json<EarlyHoldRequest>,
) -> Result<Json<EarlyBuildResponse>, AppError> {
    let c = ctx(&state)?;
    let amount: i64 = req
        .amount_usdc
        .parse()
        .map_err(|_| AppError::bad_request("INVALID_AMOUNT", "amount must be an integer string"))?;
    if !(MIN_HOLD..=1_000_000_000).contains(&amount) {
        return Err(AppError::bad_request(
            "AMOUNT_OUT_OF_RANGE",
            "buy 1–1000 USDC",
        ));
    }
    let slippage = req
        .slippage_bps
        .unwrap_or(state.config.default_slippage_bps as i32);
    if !(1..=1_000).contains(&slippage) {
        return Err(AppError::bad_request(
            "INVALID_SLIPPAGE",
            "slippage_bps must be 1–1000",
        ));
    }
    let a = addresses(&c, &market_id)?;
    let (authority, market_vault, panta_fee) =
        vault::discover_market(&state.solana, &a.event, &c.usdc).await?;
    let user_pk = parse_pk(&user.wallet)?;
    let side = side_u8(req.side);
    let ixs = |min: u64| {
        vec![early::hold_buy_ix(
            &a,
            &user_pk,
            &authority,
            &market_vault,
            &panta_fee,
            &c.usdc,
            side,
            amount as u64,
            min,
        )]
    };

    // 1. Probe: shares this buy would credit to the ticket right now.
    let ticket = early::ticket(&c.program, &a.event, &user_pk);
    let off = if side == 0 { 72 } else { 80 };
    let read = |d: &[u8]| {
        d.get(off..off + 8)
            .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
            .unwrap_or(0)
    };
    let before = state
        .solana
        .accounts_data(&[ticket])
        .await?
        .remove(0)
        .map(|d| read(&d))
        .unwrap_or(0);
    let probe = state
        .solana
        .assemble(&user_pk, vec![ixs(1)], None, BUY_CU)
        .await?;
    let after = read(&state.solana.simulate_account(&probe.tx, &ticket).await?);
    let expected = after.saturating_sub(before);
    let min = (expected as u128 * (10_000 - slippage as u128) / 10_000).max(1) as u64;

    // 2. The real transaction.
    let assembled = prepare(&state, &user_pk, ixs(min), BUY_CU).await?;
    record(
        &state,
        user.user_id,
        &market_id,
        "hold_buy",
        Some(amount),
        &assembled,
        vec![format!(
            "You are buying {} USDC of {} through Tenor (about {} shares). Held this way, the position can be paid out early if the outcome is decided before the market resolves.",
            panta::usdc_base_to_human(amount),
            if side == 0 { "YES" } else { "NO" },
            human(expected),
        )],
        amount,
    )
    .await
}

/// `POST /v1/early/markets/{id}/advance` — take the advance on a decided market.
pub async fn advance(
    State(state): State<AppState>,
    user: AuthUser,
    Path(market_id): Path<String>,
) -> Result<Json<EarlyBuildResponse>, AppError> {
    let c = ctx(&state)?;
    let a = addresses(&c, &market_id)?;
    let user_pk = parse_pk(&user.wallet)?;
    let s = early::read_state(&state.solana, &a, Some(&user_pk)).await?;
    let (Some(pool), Some(m), Some(t), Some(ev)) = (s.pool, s.market, s.ticket, s.event) else {
        return Err(AppError::bad_request(
            "NO_TICKET",
            "you hold no Tenor position on this market",
        ));
    };
    if m.decision == NONE {
        return Err(AppError::bad_request(
            "NOT_DECIDED",
            "this market is not marked decided",
        ));
    }
    let shares = if m.decision == 0 {
        t.yes_shares
    } else {
        t.no_shares
    };
    let (adv, fee) = early::advance_amounts(
        ev.expected(m.decision, shares),
        pool.haircut_bps,
        pool.fee_bps,
    );
    let ixs = vec![
        vault::create_ata_idempotent(&user_pk, &user_pk, &c.usdc),
        early::take_advance_ix(&a, &user_pk, &c.usdc),
    ];
    let assembled = prepare(&state, &user_pk, ixs, SMALL_CU).await?;
    record(
        &state,
        user.user_id,
        &market_id,
        "advance",
        Some(adv as i64),
        &assembled,
        vec![
            format!(
                "You receive {} USDC now: {}% of the {} USDC your {} shares are expected to pay.",
                human(adv),
                (10_000 - pool.haircut_bps as u32) / 100,
                human(ev.expected(m.decision, shares)),
                if m.decision == 0 { "YES" } else { "NO" },
            ),
            format!(
                "At resolution Tenor's pool is repaid {} USDC (advance + {} USDC fee) from your winnings; you get the rest.",
                human(adv + fee),
                human(fee),
            ),
        ],
        0,
    )
    .await
}

/// `POST /v1/early/markets/{id}/settle` — after resolution: claim the hold's
/// winnings (if nobody has yet) and settle the caller's ticket.
pub async fn settle(
    State(state): State<AppState>,
    user: AuthUser,
    Path(market_id): Path<String>,
) -> Result<Json<EarlyBuildResponse>, AppError> {
    let c = ctx(&state)?;
    let a = addresses(&c, &market_id)?;
    let user_pk = parse_pk(&user.wallet)?;
    let s = early::read_state(&state.solana, &a, Some(&user_pk)).await?;
    let (Some(m), Some(_), Some(ev)) = (s.market, s.ticket, s.event) else {
        return Err(AppError::bad_request(
            "NO_TICKET",
            "you hold no Tenor position on this market",
        ));
    };
    let mut ixs = vec![vault::create_ata_idempotent(&user_pk, &user_pk, &c.usdc)];
    if !m.finalized {
        if ev.resolved_at.is_none() {
            return Err(AppError::bad_request(
                "NOT_RESOLVED",
                "the market has not resolved yet",
            ));
        }
        let (authority, market_vault, _) =
            vault::discover_market(&state.solana, &a.event, &c.usdc).await?;
        ixs.push(early::claim_hold_ix(&a, &authority, &market_vault, &c.usdc));
    }
    ixs.push(early::settle_ticket_ix(&a, &user_pk, &user_pk, &c.usdc));
    let assembled = prepare(&state, &user_pk, ixs, SETTLE_CU).await?;
    record(
        &state,
        user.user_id,
        &market_id,
        "settle",
        None,
        &assembled,
        vec!["You are collecting your Panta winnings held by Tenor; any advance and its fee are repaid to the pool first.".into()],
        0,
    )
    .await
}

// --- admin -----------------------------------------------------------------------

/// `POST /v1/admin/early/pool` — create the advance pool; the admin wallet is
/// the attestor. Fund it afterwards with a plain USDC transfer to the pool ATA.
pub async fn init_pool(
    State(state): State<AppState>,
    admin: AdminUser,
    Json(req): Json<EarlyPoolRequest>,
) -> Result<Json<EarlyBuildResponse>, AppError> {
    let c = ctx(&state)?;
    if !(0..=5_000).contains(&req.haircut_bps) || !(0..=1_000).contains(&req.fee_bps) {
        return Err(AppError::bad_request(
            "INVALID_CONFIG",
            "haircut ≤ 5000 bps, fee ≤ 1000 bps",
        ));
    }
    let admin_pk = parse_pk(&admin.user.wallet)?;
    // Any event works for deriving the pool; it does not depend on one.
    let a = early::addresses(&c.program, &Pubkey::default(), &c.usdc);
    let ix = early::init_pool_ix(
        &a,
        &admin_pk,
        &admin_pk,
        req.haircut_bps as u16,
        req.fee_bps as u16,
        &c.usdc,
    );
    let assembled = prepare(&state, &admin_pk, vec![ix], SMALL_CU).await?;
    record(
        &state,
        admin.user.user_id,
        "pool",
        "init_pool",
        None,
        &assembled,
        vec![format!(
            "Create the early-payout pool (haircut {} bps, fee {} bps). Fund it by sending USDC to {}.",
            req.haircut_bps, req.fee_bps, a.pool_usdc
        )],
        0,
    )
    .await
}

/// `POST /v1/admin/early/markets/{id}/attest` — mark the market effectively
/// decided (`outcome`), or clear the mark (`null`).
pub async fn attest(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(market_id): Path<String>,
    Json(req): Json<EarlyAttestRequest>,
) -> Result<Json<EarlyBuildResponse>, AppError> {
    let c = ctx(&state)?;
    let a = addresses(&c, &market_id)?;
    let admin_pk = parse_pk(&admin.user.wallet)?;
    let outcome = req.outcome.map(side_u8).unwrap_or(NONE);
    let assembled = prepare(
        &state,
        &admin_pk,
        vec![early::attest_ix(&a, &admin_pk, outcome)],
        SMALL_CU,
    )
    .await?;
    record(
        &state,
        admin.user.user_id,
        &market_id,
        "attest",
        None,
        &assembled,
        vec![match req.outcome {
            Some(s) => format!(
                "Mark this market effectively decided: {} wins. Holders can take advances.",
                if s == Side::Yes { "YES" } else { "NO" }
            ),
            None => "Clear the decided mark; no new advances.".into(),
        }],
        0,
    )
    .await
}

// --- submit / status ----------------------------------------------------------------

/// `POST /v1/early/txs/{tx_id}/submit` — same integrity rules as all trades.
pub async fn submit(
    State(state): State<AppState>,
    user: AuthUser,
    Path(tx_id): Path<Uuid>,
    Json(req): Json<SubmitRequest>,
) -> Result<Json<EarlyTxView>, AppError> {
    if req.signed_txs.len() != 1 {
        return Err(AppError::bad_request(
            "INVALID_REQUEST",
            "exactly one signed transaction",
        ));
    }
    let (signed, signature) = {
        let client = state.db.get().await?;
        let etx = queries::early::get_tx(&client, tx_id)
            .await?
            .filter(|t| t.user_id == user.user_id)
            .ok_or_else(|| AppError::not_found("early payout transaction not found"))?;
        let signed = settlement::decode_signed(&req.signed_txs[0])?;
        let signature = settlement::verify_signed(&signed, &etx.built_message)?;
        settlement::record_submission(
            &client,
            "early",
            tx_id,
            user.user_id,
            &signature,
            etx.last_valid_block_height,
        )
        .await?;
        (signed, signature)
    };
    settlement::broadcast_and_settle(&state, &signed, &signature).await?;
    tx_view(&state, user.user_id, tx_id).await
}

/// `GET /v1/early/txs/{tx_id}`
pub async fn tx_status(
    State(state): State<AppState>,
    user: AuthUser,
    Path(tx_id): Path<Uuid>,
) -> Result<Json<EarlyTxView>, AppError> {
    tx_view(&state, user.user_id, tx_id).await
}

async fn tx_view(
    state: &AppState,
    user_id: Uuid,
    tx_id: Uuid,
) -> Result<Json<EarlyTxView>, AppError> {
    let client = state.db.get().await?;
    let t = queries::early::get_tx(&client, tx_id)
        .await?
        .filter(|t| t.user_id == user_id)
        .ok_or_else(|| AppError::not_found("early payout transaction not found"))?;
    Ok(Json(EarlyTxView {
        tx_id: t.id,
        market_id: t.market_id,
        kind: t.kind,
        status: t.status,
        amount_usdc: t.amount_usdc.map(|v| v.to_string()),
        tx_signature: t.tx_signature,
        error_code: t.error_code,
        created_at: t.created_at,
    }))
}

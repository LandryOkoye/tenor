//! User-created pools: one-market vaults shared through an unguessable URL.
//! Deposits mint the existing vault's SPL shares; redemption is pro-rata.

use axum::{
    extract::{Path, State},
    Json,
};
use uuid::Uuid;

use crate::{
    auth::AuthUser,
    domain::{CreatePoolRequest, PoolCreateResponse, PoolDetail, PoolSummary, TxSummary},
    error::AppError,
    queries,
    routes::{markets, vault as vault_routes},
    state::AppState,
    vault::{self, VaultLeg},
};

const CREATE_CU: u32 = 200_000;

/// `POST /v1/pools` — create a shareable, single-market pool.
pub async fn create(
    State(state): State<AppState>,
    user: AuthUser,
    Json(req): Json<CreatePoolRequest>,
) -> Result<Json<PoolCreateResponse>, AppError> {
    let title = req.title.trim();
    if title.is_empty() || title.chars().count() > 80 {
        return Err(AppError::bad_request(
            "INVALID_TITLE",
            "pool title must contain 1–80 characters",
        ));
    }
    markets::ensure_market(&state, &req.market_id).await?;
    let client = state.db.get().await?;
    let market = queries::markets::get_market(&client, &req.market_id)
        .await?
        .ok_or_else(|| AppError::not_found("market not found"))?;
    if market.phase.as_deref() != Some("primary") || market.resolved {
        return Err(AppError::bad_request(
            "MARKET_NOT_TRADABLE",
            "pools can only be created for markets accepting buys",
        ));
    }
    drop(client);

    let c = vault_routes::ctx(&state)?;
    let event = vault_routes::parse_pk(&req.market_id)?;
    let (authority, market_vault, panta_fee) =
        vault::discover_market(&state.solana, &event, &c.usdc).await?;
    let pool_id = Uuid::new_v4();
    let onchain_id =
        u64::from_le_bytes(pool_id.as_bytes()[..8].try_into().unwrap()) & (i64::MAX as u64);
    let slug = format!("pool-{}-{}", slugify(title), pool_id.simple());
    let a = vault::addresses(&c.program, onchain_id, &c.usdc);
    let user_pk = vault_routes::parse_pk(&user.wallet)?;
    let fee_wallet = vault_routes::parse_pk(&state.config.fee_wallet_pubkey)?;
    let fee_usdc = vault::ata(&fee_wallet, &c.usdc);
    let leg = VaultLeg {
        market_id: req.market_id.clone(),
        event: event.to_string(),
        authority: authority.to_string(),
        market_vault: market_vault.to_string(),
        side: if req.side == crate::domain::Side::Yes {
            0
        } else {
            1
        },
        weight_bps: 10_000,
    };
    let ixs = vec![
        vault::create_ata_idempotent(&user_pk, &fee_wallet, &c.usdc),
        vault::create_basket_ix(
            &a,
            &user_pk,
            onchain_id,
            std::slice::from_ref(&leg),
            state.config.app_fee_bps as u16,
            &fee_usdc,
            &c.usdc,
        )?,
    ];
    let assembled = vault_routes::prepare(&state, &user_pk, ixs, CREATE_CU).await?;

    let mut client = state.db.get().await?;
    let template_id = queries::pools::create(
        &mut client,
        &slug,
        title,
        &req.market_id,
        req.side,
        &user.wallet,
    )
    .await?;
    queries::vault::insert_basket(
        &client,
        template_id,
        onchain_id as i64,
        &a.basket.to_string(),
        &a.vault.to_string(),
        &a.mint.to_string(),
        &panta_fee,
        &serde_json::to_value(std::slice::from_ref(&leg)).unwrap(),
    )
    .await?;
    drop(client);

    let Json(build) = vault_routes::record(
        &state,
        user.user_id,
        template_id,
        "create",
        None,
        None,
        &assembled,
        TxSummary {
            summary_lines: vec![format!(
                "Create the on-chain pool ‘{title}’ for {}.",
                market.title
            )],
            total_usdc: "0".into(),
            our_fee_usdc: "0".into(),
            panta_fees_usdc: "0".into(),
            notices: vec![
                "You pay the pool vault account rent in SOL.".into(),
                "Anyone with the pool link can contribute. Pool shares can be transferred.".into(),
                "The pool position is held until the market resolves.".into(),
            ],
        },
        None,
    )
    .await?;
    Ok(Json(PoolCreateResponse { slug, build }))
}

/// `GET /v1/pools/{slug}` — public share page data and best-effort on-chain NAV.
pub async fn detail(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> Result<Json<PoolDetail>, AppError> {
    let client = state.db.get().await?;
    let (pool, description) = queries::pools::get_by_slug(&client, &slug)
        .await?
        .ok_or_else(|| AppError::not_found("pool not found"))?;
    let row = queries::vault::get_basket_by_slug(&client, &slug)
        .await?
        .ok_or_else(|| AppError::not_found("pool vault not found"))?;
    let legs = vault_routes::legs_of(&row)?;
    drop(client);

    let nav = match vault_routes::ctx(&state) {
        Ok(c) if pool.status != "pending" => {
            vault::read_nav(&state.solana, &vault_routes::addresses_of(&c, &row), &legs)
                .await
                .ok()
        }
        _ => None,
    };
    Ok(Json(PoolDetail {
        pool,
        description,
        mint: row.mint,
        vault: row.vault_pda,
        nav_usdc: nav.map(|(n, _)| n.to_string()),
        supply: nav.map(|(_, s)| s.to_string()),
        nav_per_token: nav
            .and_then(|(n, s)| (s > 0).then(|| format!("{:.4}", n as f64 / s as f64))),
    }))
}

/// `POST /v1/pools/{slug}/close` — only the creator can stop contributions.
pub async fn close(
    State(state): State<AppState>,
    user: AuthUser,
    Path(slug): Path<String>,
) -> Result<Json<crate::domain::VaultBuildResponse>, AppError> {
    let c = vault_routes::ctx(&state)?;
    let client = state.db.get().await?;
    let (pool, _) = queries::pools::get_by_slug(&client, &slug)
        .await?
        .ok_or_else(|| AppError::not_found("pool not found"))?;
    if pool.creator_wallet != user.wallet {
        return Err(AppError::new(
            axum::http::StatusCode::FORBIDDEN,
            "FORBIDDEN",
            "only the pool creator can close contributions",
        ));
    }
    if pool.status != "live" {
        return Err(AppError::bad_request(
            "POOL_NOT_OPEN",
            "this pool is not open",
        ));
    }
    let row = queries::vault::get_basket(&client, pool.id)
        .await?
        .ok_or_else(|| AppError::not_found("pool vault not found"))?;
    drop(client);

    let user_pk = vault_routes::parse_pk(&user.wallet)?;
    let legs = vault_routes::legs_of(&row)?;
    let ix = vault::admin_ix(
        "close_deposits",
        &vault_routes::addresses_of(&c, &row),
        &user_pk,
        &legs,
    )?;
    let assembled = vault_routes::prepare(&state, &user_pk, vec![ix], CREATE_CU).await?;
    vault_routes::record(
        &state,
        user.user_id,
        pool.id,
        "close",
        None,
        None,
        &assembled,
        TxSummary {
            summary_lines: vec![format!("Close contributions to ‘{}’.", pool.title)],
            total_usdc: "0".into(),
            our_fee_usdc: "0".into(),
            panta_fees_usdc: "0".into(),
            notices: vec!["The position remains in the vault until the market resolves.".into()],
        },
        None,
    )
    .await
}

fn slugify(title: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in title.chars().flat_map(char::to_lowercase) {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
        if out.len() >= 40 {
            break;
        }
    }
    let out = out.trim_matches('-');
    if out.is_empty() {
        "pool".into()
    } else {
        out.into()
    }
}

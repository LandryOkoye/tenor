//! Early payout (ADR 0003): advances against Panta positions whose outcome is
//! effectively decided before the market officially resolves.
//!
//! Panta positions are not transferable, so whoever advances money must hold
//! the position. Users buy through a per-market **hold** PDA (Panta's buyer)
//! and get a `Ticket` for their shares. A USDC `Pool` advances
//! `expected × (1 − haircut)` to winning-side tickets once the attestor marks
//! the market decided; `expected` is Panta's parimutuel rate read on chain
//! (`Event` payout pool ÷ that side's total shares). After resolution the
//! hold claims via CPI, and each ticket settles: the pool is repaid
//! (advance + fee) first, the user gets the rest.
//!
//! PDAs:
//! - `pool`        = ["pool"]               config + authority of the pool USDC ATA
//! - `hold_market` = ["hold_market", event] per-market accounting
//! - `hold`        = ["hold", event]        system-owned, no data: Panta's buyer
//! - `ticket`      = ["ticket", event, user]

use anchor_lang::prelude::*;
use anchor_spl::associated_token::AssociatedToken;
use anchor_spl::token::{self, Mint, Token, TokenAccount, Transfer};

use crate::errors::VaultError;
use crate::{panta, MIN_DEPOSIT, SETTLE_GRACE_SECS, USDC_MINT};

pub const NONE: u8 = 2;
/// Caps the pool config can be set to.
pub const MAX_HAIRCUT_BPS: u16 = 5_000;
pub const MAX_ADVANCE_FEE_BPS: u16 = 1_000;
/// How far the claimed amount may be from the expected payout of the side we
/// infer as the winner (1%), to absorb Panta's rounding.
const INFER_TOLERANCE_BPS: u128 = 100;
const POSITION_SPACE: usize = 202;
const WIN_CLAIM_SPACE: usize = 121;

// --- pure math (unit-tested in lib.rs) --------------------------------------

/// Panta's parimutuel payout for `shares` of a side: pool × shares / side total.
pub fn expected_payout(shares: u64, side_total: u64, payout_pool: u64) -> Result<u64> {
    require!(side_total > 0, VaultError::Zero);
    let v = payout_pool as u128 * shares as u128 / side_total as u128;
    u64::try_from(v).map_err(|_| error!(VaultError::Overflow))
}

/// (advance paid to the user, fee owed to the pool on top).
pub fn advance_amounts(expected: u64, haircut_bps: u16, fee_bps: u16) -> (u64, u64) {
    let advance = (expected as u128 * (10_000 - haircut_bps as u128) / 10_000) as u64;
    let fee = (advance as u128 * fee_bps as u128 / 10_000) as u64;
    (advance, fee)
}

/// Which side the hold's claim paid for: the one whose expected payout is
/// within tolerance of what was claimed. `expected` = (YES, NO).
pub fn infer_winner(claimed: u64, expected: (u64, u64)) -> Result<u8> {
    let close = |exp: u64| {
        let diff = (claimed as i128 - exp as i128).unsigned_abs();
        exp > 0 && diff * 10_000 <= exp as u128 * INFER_TOLERANCE_BPS
    };
    match (close(expected.0), close(expected.1)) {
        (true, false) => Ok(0),
        (false, true) => Ok(1),
        (true, true) if expected.0 == expected.1 => Ok(0), // symmetric: either is fine
        _ => err!(VaultError::Ambiguous),
    }
}

/// (to pool, to user) out of a ticket's payout.
pub fn settlement_split(payout: u64, owed: u64) -> (u64, u64) {
    let to_pool = payout.min(owed);
    (to_pool, payout - to_pool)
}

// --- state ------------------------------------------------------------------

#[account]
#[derive(InitSpace)]
pub struct Pool {
    pub admin: Pubkey,
    /// Key allowed to mark markets decided.
    pub attestor: Pubkey,
    pub haircut_bps: u16,
    pub fee_bps: u16,
    pub bump: u8,
}

#[account]
#[derive(InitSpace)]
pub struct HoldMarket {
    pub event: Pubkey,
    /// Shares the hold PDA owns on Panta, per side (sum of all tickets).
    pub yes_shares: u64,
    pub no_shares: u64,
    /// Attested outcome (0 YES, 1 NO, NONE).
    pub decision: u8,
    pub decided_at: i64,
    /// Advances + fees not yet repaid to the pool.
    pub outstanding: u64,
    /// Set by `claim_hold` / `finalize_unclaimed`.
    pub finalized: bool,
    pub claimed_usdc: u64,
    pub win_side: u8,
    pub bump: u8,
    pub hold_bump: u8,
}

#[account]
#[derive(InitSpace)]
pub struct Ticket {
    pub user: Pubkey,
    pub event: Pubkey,
    pub yes_shares: u64,
    pub no_shares: u64,
    pub advanced: u64,
    pub advance_fee: u64,
    pub bump: u8,
}

fn side_shares(yes: u64, no: u64, side: u8) -> u64 {
    if side == 0 {
        yes
    } else {
        no
    }
}

#[event]
pub struct HoldBought {
    pub event: Pubkey,
    pub user: Pubkey,
    pub side: u8,
    pub amount: u64,
    pub shares: u64,
}

#[event]
pub struct Attested {
    pub event: Pubkey,
    pub outcome: u8,
}

#[event]
pub struct AdvanceTaken {
    pub event: Pubkey,
    pub user: Pubkey,
    pub advance: u64,
    pub fee: u64,
}

#[event]
pub struct TicketSettled {
    pub event: Pubkey,
    pub user: Pubkey,
    pub payout: u64,
    pub to_pool: u64,
    pub to_user: u64,
}

// --- handlers ---------------------------------------------------------------

pub fn init_pool(
    ctx: Context<InitPool>,
    attestor: Pubkey,
    haircut_bps: u16,
    fee_bps: u16,
) -> Result<()> {
    set_config(&mut ctx.accounts.pool, haircut_bps, fee_bps)?;
    let pool = &mut ctx.accounts.pool;
    pool.admin = ctx.accounts.admin.key();
    pool.attestor = attestor;
    pool.bump = ctx.bumps.pool;
    Ok(())
}

pub fn set_pool_config(
    ctx: Context<PoolAdmin>,
    attestor: Pubkey,
    haircut_bps: u16,
    fee_bps: u16,
) -> Result<()> {
    set_config(&mut ctx.accounts.pool, haircut_bps, fee_bps)?;
    ctx.accounts.pool.attestor = attestor;
    Ok(())
}

fn set_config(pool: &mut Pool, haircut_bps: u16, fee_bps: u16) -> Result<()> {
    require!(haircut_bps <= MAX_HAIRCUT_BPS, VaultError::Fee);
    require!(fee_bps <= MAX_ADVANCE_FEE_BPS, VaultError::Fee);
    pool.haircut_bps = haircut_bps;
    pool.fee_bps = fee_bps;
    Ok(())
}

/// Admin pulls idle liquidity out of the pool (v1: the admin is the only LP;
/// anyone may top it up with a plain token transfer to the pool ATA).
pub fn withdraw_pool(ctx: Context<WithdrawPool>, amount: u64) -> Result<()> {
    let seeds: &[&[u8]] = &[b"pool", &[ctx.accounts.pool.bump]];
    token::transfer(
        CpiContext::new_with_signer(
            ctx.accounts.token_program.key(),
            Transfer {
                from: ctx.accounts.pool_usdc.to_account_info(),
                to: ctx.accounts.admin_usdc.to_account_info(),
                authority: ctx.accounts.pool.to_account_info(),
            },
            &[seeds],
        ),
        amount,
    )
}

/// Buy a Panta position through the hold PDA (primary phase only, like any
/// Panta buy). Credits the shares actually received to the user's ticket.
pub fn hold_buy(ctx: Context<HoldBuy>, side: u8, amount: u64, min_shares: u64) -> Result<()> {
    require!(side <= 1, VaultError::Side);
    require!(amount >= MIN_DEPOSIT, VaultError::AmountTooSmall);
    let event_key = ctx.accounts.event.key();
    let hold_key = ctx.accounts.hold.key();
    require_keys_eq!(
        ctx.accounts.position.key(),
        panta::position_address(&event_key, &hold_key),
        VaultError::LegAccounts
    );

    let market = &mut ctx.accounts.hold_market;
    if market.event == Pubkey::default() {
        market.event = event_key;
        market.decision = NONE;
        market.win_side = NONE;
        market.bump = ctx.bumps.hold_market;
        market.hold_bump = ctx.bumps.hold;
    }
    require!(market.decision == NONE, VaultError::Decided);
    require!(!market.finalized, VaultError::Decided);
    let ticket = &mut ctx.accounts.ticket;
    if ticket.user == Pubkey::default() {
        ticket.user = ctx.accounts.user.key();
        ticket.event = event_key;
        ticket.bump = ctx.bumps.ticket;
    }

    // The hold PDA pays Panta's position + win-claim rent: top it up once.
    let rent = Rent::get()?;
    let needed = rent.minimum_balance(0)
        + rent.minimum_balance(POSITION_SPACE)
        + rent.minimum_balance(WIN_CLAIM_SPACE);
    let have = ctx.accounts.hold.lamports();
    if have < needed {
        anchor_lang::system_program::transfer(
            CpiContext::new(
                ctx.accounts.system_program.key(),
                anchor_lang::system_program::Transfer {
                    from: ctx.accounts.user.to_account_info(),
                    to: ctx.accounts.hold.to_account_info(),
                },
            ),
            needed - have,
        )?;
    }

    // Panta charges its fee on top of the order: size the order so order + fee = amount.
    let order = amount * 10_000 / (10_000 + panta::PRIMARY_FEE_BPS);
    token::transfer(
        CpiContext::new(
            ctx.accounts.token_program.key(),
            Transfer {
                from: ctx.accounts.user_usdc.to_account_info(),
                to: ctx.accounts.hold_usdc.to_account_info(),
                authority: ctx.accounts.user.to_account_info(),
            },
        ),
        amount,
    )?;

    let before = panta::position_shares(&ctx.accounts.position, &hold_key, side)?;
    let shared = panta::Shared {
        buyer: ctx.accounts.hold.as_ref(),
        buyer_usdc: (*ctx.accounts.hold_usdc).as_ref(),
        config: ctx.accounts.panta_config.as_ref(),
        fee_account: ctx.accounts.panta_fee_usdc.as_ref(),
        usdc_mint: (*ctx.accounts.usdc_mint).as_ref(),
        token_program: ctx.accounts.token_program.as_ref(),
        ata_program: ctx.accounts.associated_token_program.as_ref(),
        system_program: ctx.accounts.system_program.as_ref(),
        panta_program: ctx.accounts.panta_program.as_ref(),
    };
    let leg = panta::LegAccounts {
        event: ctx.accounts.event.as_ref(),
        market_authority: ctx.accounts.market_authority.as_ref(),
        market_vault: ctx.accounts.market_vault.as_ref(),
        position: ctx.accounts.position.as_ref(),
    };
    let hold_seeds: &[&[u8]] = &[b"hold", event_key.as_ref(), &[market.hold_bump]];
    panta::buy(&shared, &leg, side, order, &[hold_seeds])?;
    let got = panta::position_shares(&ctx.accounts.position, &hold_key, side)?
        .checked_sub(before)
        .ok_or(error!(VaultError::Overflow))?;
    require!(got > 0, VaultError::Zero);
    require!(got >= min_shares, VaultError::Slippage);

    if side == 0 {
        market.yes_shares += got;
        ticket.yes_shares += got;
    } else {
        market.no_shares += got;
        ticket.no_shares += got;
    }
    emit!(HoldBought {
        event: event_key,
        user: ticket.user,
        side,
        amount,
        shares: got,
    });
    Ok(())
}

/// Attestor marks the market effectively decided (`outcome` 0/1), or clears
/// the mark (`NONE`). A set decision can only be cleared, never flipped.
pub fn attest(ctx: Context<Attest>, outcome: u8) -> Result<()> {
    require!(outcome <= NONE, VaultError::Side);
    let market = &mut ctx.accounts.hold_market;
    require!(!market.finalized, VaultError::Decided);
    require!(
        market.decision == NONE || outcome == NONE,
        VaultError::Decided
    );
    market.decision = outcome;
    market.decided_at = Clock::get()?.unix_timestamp;
    emit!(Attested {
        event: market.event,
        outcome,
    });
    Ok(())
}

/// Ticket holder takes an advance on their winning-side shares (once).
pub fn take_advance(ctx: Context<TakeAdvance>) -> Result<()> {
    let market = &mut ctx.accounts.hold_market;
    let ticket = &mut ctx.accounts.ticket;
    require!(market.decision != NONE, VaultError::NotDecided);
    require!(!market.finalized, VaultError::Decided);
    require!(ticket.advanced == 0, VaultError::AlreadyAdvanced);
    let side = market.decision;
    let shares = side_shares(ticket.yes_shares, ticket.no_shares, side);
    require!(shares > 0, VaultError::Zero);

    let (pool_usdc_total, side_total) = panta::payout_terms(&ctx.accounts.event, side)?;
    // Panta fixes the payout pool when the market graduates; before that it
    // is 0 and still moving, so there is nothing to advance against.
    require!(pool_usdc_total > 0, VaultError::NotGraduated);
    let expected = expected_payout(shares, side_total, pool_usdc_total)?;
    let pool = &ctx.accounts.pool;
    let (advance, fee) = advance_amounts(expected, pool.haircut_bps, pool.fee_bps);
    require!(advance > 0, VaultError::Zero);
    require!(
        ctx.accounts.pool_usdc.amount >= advance,
        VaultError::PoolEmpty
    );

    let seeds: &[&[u8]] = &[b"pool", &[pool.bump]];
    token::transfer(
        CpiContext::new_with_signer(
            ctx.accounts.token_program.key(),
            Transfer {
                from: ctx.accounts.pool_usdc.to_account_info(),
                to: ctx.accounts.user_usdc.to_account_info(),
                authority: ctx.accounts.pool.to_account_info(),
            },
            &[seeds],
        ),
        advance,
    )?;
    ticket.advanced = advance;
    ticket.advance_fee = fee;
    market.outstanding += advance + fee;
    emit!(AdvanceTaken {
        event: market.event,
        user: ticket.user,
        advance,
        fee,
    });
    Ok(())
}

/// Permissionless: claim the hold's winnings via CPI once Panta resolved,
/// then record which side was paid.
pub fn claim_hold(ctx: Context<ClaimHold>) -> Result<()> {
    let market = &mut ctx.accounts.hold_market;
    require!(!market.finalized, VaultError::Decided);
    panta::resolved_at(&ctx.accounts.event)?.ok_or(error!(VaultError::NotResolved))?;
    let event_key = market.event;
    let hold_key = ctx.accounts.hold.key();
    require_keys_eq!(
        ctx.accounts.position.key(),
        panta::position_address(&event_key, &hold_key),
        VaultError::LegAccounts
    );
    require_keys_eq!(
        ctx.accounts.win_claim.key(),
        panta::win_claim_address(&event_key, &hold_key),
        VaultError::LegAccounts
    );

    let before = ctx.accounts.hold_usdc.amount;
    let shared = panta::Shared {
        buyer: ctx.accounts.hold.as_ref(),
        buyer_usdc: (*ctx.accounts.hold_usdc).as_ref(),
        config: ctx.accounts.panta_config.as_ref(),
        fee_account: ctx.accounts.panta_config.as_ref(), // unused by claim
        usdc_mint: (*ctx.accounts.usdc_mint).as_ref(),
        token_program: ctx.accounts.token_program.as_ref(),
        ata_program: ctx.accounts.associated_token_program.as_ref(),
        system_program: ctx.accounts.system_program.as_ref(),
        panta_program: ctx.accounts.panta_program.as_ref(),
    };
    let leg = panta::LegAccounts {
        event: ctx.accounts.event.as_ref(),
        market_authority: ctx.accounts.market_authority.as_ref(),
        market_vault: ctx.accounts.market_vault.as_ref(),
        position: ctx.accounts.position.as_ref(),
    };
    let hold_seeds: &[&[u8]] = &[b"hold", event_key.as_ref(), &[market.hold_bump]];
    panta::claim(&shared, &leg, &ctx.accounts.win_claim, &[hold_seeds])?;
    ctx.accounts.hold_usdc.reload()?;
    let claimed = ctx.accounts.hold_usdc.amount - before;

    let (pool_total, yes_total) = panta::payout_terms(&ctx.accounts.event, 0)?;
    let (_, no_total) = panta::payout_terms(&ctx.accounts.event, 1)?;
    let exp_yes = if yes_total > 0 {
        expected_payout(market.yes_shares, yes_total, pool_total)?
    } else {
        0
    };
    let exp_no = if no_total > 0 {
        expected_payout(market.no_shares, no_total, pool_total)?
    } else {
        0
    };
    market.win_side = infer_winner(claimed, (exp_yes, exp_no))?;
    market.claimed_usdc = claimed;
    market.finalized = true;
    Ok(())
}

/// Permissionless: if nothing was claimable (the hold only held the losing
/// side, or the market was cancelled), finalize with zero payout after the
/// grace period so tickets can close and the pool books its loss.
pub fn finalize_unclaimed(ctx: Context<FinalizeUnclaimed>) -> Result<()> {
    let market = &mut ctx.accounts.hold_market;
    require!(!market.finalized, VaultError::Decided);
    let at = panta::resolved_at(&ctx.accounts.event)?.ok_or(error!(VaultError::NotResolved))?;
    require!(
        Clock::get()?.unix_timestamp >= at + SETTLE_GRACE_SECS,
        VaultError::GracePeriod
    );
    market.win_side = NONE;
    market.claimed_usdc = 0;
    market.finalized = true;
    Ok(())
}

/// Permissionless: pay out one ticket (pool first, up to advance + fee;
/// the rest to the user) and close it.
pub fn settle_ticket(ctx: Context<SettleTicket>) -> Result<()> {
    let market = &mut ctx.accounts.hold_market;
    require!(market.finalized, VaultError::NotSettled);
    let ticket = &ctx.accounts.ticket;
    let payout = if market.win_side == NONE {
        0
    } else {
        let mine = side_shares(ticket.yes_shares, ticket.no_shares, market.win_side);
        let all = side_shares(market.yes_shares, market.no_shares, market.win_side);
        if all == 0 {
            0
        } else {
            (market.claimed_usdc as u128 * mine as u128 / all as u128) as u64
        }
    };
    let owed = ticket.advanced + ticket.advance_fee;
    let (to_pool, to_user) = settlement_split(payout, owed);
    market.outstanding = market.outstanding.saturating_sub(owed);

    let event_key = market.event;
    let seeds: &[&[u8]] = &[b"hold", event_key.as_ref(), &[market.hold_bump]];
    for (to, amount) in [
        (ctx.accounts.pool_usdc.to_account_info(), to_pool),
        (ctx.accounts.user_usdc.to_account_info(), to_user),
    ] {
        if amount > 0 {
            token::transfer(
                CpiContext::new_with_signer(
                    ctx.accounts.token_program.key(),
                    Transfer {
                        from: ctx.accounts.hold_usdc.to_account_info(),
                        to,
                        authority: ctx.accounts.hold.to_account_info(),
                    },
                    &[seeds],
                ),
                amount,
            )?;
        }
    }
    emit!(TicketSettled {
        event: event_key,
        user: ticket.user,
        payout,
        to_pool,
        to_user,
    });
    Ok(())
}

// --- accounts ---------------------------------------------------------------

#[derive(Accounts)]
pub struct InitPool<'info> {
    #[account(mut)]
    pub admin: Signer<'info>,
    #[account(init, payer = admin, space = 8 + Pool::INIT_SPACE, seeds = [b"pool"], bump)]
    pub pool: Box<Account<'info, Pool>>,
    #[account(
        init,
        payer = admin,
        associated_token::mint = usdc_mint,
        associated_token::authority = pool,
    )]
    pub pool_usdc: Box<Account<'info, TokenAccount>>,
    #[account(address = USDC_MINT)]
    pub usdc_mint: Box<Account<'info, Mint>>,
    pub token_program: Program<'info, Token>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct PoolAdmin<'info> {
    pub admin: Signer<'info>,
    #[account(mut, has_one = admin, seeds = [b"pool"], bump = pool.bump)]
    pub pool: Box<Account<'info, Pool>>,
}

#[derive(Accounts)]
pub struct WithdrawPool<'info> {
    pub admin: Signer<'info>,
    #[account(has_one = admin, seeds = [b"pool"], bump = pool.bump)]
    pub pool: Box<Account<'info, Pool>>,
    #[account(mut, associated_token::mint = usdc_mint, associated_token::authority = pool)]
    pub pool_usdc: Box<Account<'info, TokenAccount>>,
    #[account(mut, token::mint = usdc_mint)]
    pub admin_usdc: Box<Account<'info, TokenAccount>>,
    #[account(address = USDC_MINT)]
    pub usdc_mint: Box<Account<'info, Mint>>,
    pub token_program: Program<'info, Token>,
}

#[derive(Accounts)]
pub struct HoldBuy<'info> {
    #[account(mut)]
    pub user: Signer<'info>,
    #[account(
        init_if_needed,
        payer = user,
        space = 8 + HoldMarket::INIT_SPACE,
        seeds = [b"hold_market", event.key().as_ref()],
        bump,
    )]
    pub hold_market: Box<Account<'info, HoldMarket>>,
    /// CHECK: system-owned PDA with no data; Panta's buyer for this market.
    #[account(mut, seeds = [b"hold", event.key().as_ref()], bump)]
    pub hold: UncheckedAccount<'info>,
    #[account(
        init_if_needed,
        payer = user,
        associated_token::mint = usdc_mint,
        associated_token::authority = hold,
    )]
    pub hold_usdc: Box<Account<'info, TokenAccount>>,
    #[account(
        init_if_needed,
        payer = user,
        space = 8 + Ticket::INIT_SPACE,
        seeds = [b"ticket", event.key().as_ref(), user.key().as_ref()],
        bump,
    )]
    pub ticket: Box<Account<'info, Ticket>>,
    #[account(mut, token::mint = usdc_mint, token::authority = user)]
    pub user_usdc: Box<Account<'info, TokenAccount>>,
    #[account(address = USDC_MINT)]
    pub usdc_mint: Box<Account<'info, Mint>>,
    /// CHECK: Panta Event (owner checked; Panta validates the rest).
    #[account(mut, owner = panta::PROGRAM_ID)]
    pub event: UncheckedAccount<'info>,
    /// CHECK: Panta market vault authority; validated by Panta.
    pub market_authority: UncheckedAccount<'info>,
    /// CHECK: Panta market USDC vault; validated by Panta.
    #[account(mut)]
    pub market_vault: UncheckedAccount<'info>,
    /// CHECK: hold's Panta UserPosition (address checked in the handler).
    #[account(mut)]
    pub position: UncheckedAccount<'info>,
    /// CHECK: Panta MarketConfig; validated by Panta.
    #[account(owner = panta::PROGRAM_ID)]
    pub panta_config: UncheckedAccount<'info>,
    /// CHECK: Panta protocol fee USDC account; validated by Panta.
    #[account(mut)]
    pub panta_fee_usdc: UncheckedAccount<'info>,
    /// CHECK: the Panta program itself.
    #[account(address = panta::PROGRAM_ID, executable)]
    pub panta_program: UncheckedAccount<'info>,
    pub token_program: Program<'info, Token>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Attest<'info> {
    pub attestor: Signer<'info>,
    #[account(seeds = [b"pool"], bump = pool.bump, has_one = attestor)]
    pub pool: Box<Account<'info, Pool>>,
    #[account(
        mut,
        seeds = [b"hold_market", hold_market.event.as_ref()],
        bump = hold_market.bump,
    )]
    pub hold_market: Box<Account<'info, HoldMarket>>,
}

#[derive(Accounts)]
pub struct TakeAdvance<'info> {
    pub user: Signer<'info>,
    #[account(seeds = [b"pool"], bump = pool.bump)]
    pub pool: Box<Account<'info, Pool>>,
    #[account(mut, associated_token::mint = usdc_mint, associated_token::authority = pool)]
    pub pool_usdc: Box<Account<'info, TokenAccount>>,
    #[account(
        mut,
        seeds = [b"hold_market", hold_market.event.as_ref()],
        bump = hold_market.bump,
    )]
    pub hold_market: Box<Account<'info, HoldMarket>>,
    #[account(
        mut,
        has_one = user,
        seeds = [b"ticket", hold_market.event.as_ref(), user.key().as_ref()],
        bump = ticket.bump,
    )]
    pub ticket: Box<Account<'info, Ticket>>,
    #[account(mut, token::mint = usdc_mint, token::authority = user)]
    pub user_usdc: Box<Account<'info, TokenAccount>>,
    #[account(address = USDC_MINT)]
    pub usdc_mint: Box<Account<'info, Mint>>,
    /// CHECK: Panta Event; must be this hold's market (read-only).
    #[account(address = hold_market.event)]
    pub event: UncheckedAccount<'info>,
    pub token_program: Program<'info, Token>,
}

#[derive(Accounts)]
pub struct ClaimHold<'info> {
    #[account(
        mut,
        seeds = [b"hold_market", hold_market.event.as_ref()],
        bump = hold_market.bump,
    )]
    pub hold_market: Box<Account<'info, HoldMarket>>,
    /// CHECK: hold PDA (seeds checked); signs the Panta claim.
    #[account(mut, seeds = [b"hold", hold_market.event.as_ref()], bump = hold_market.hold_bump)]
    pub hold: UncheckedAccount<'info>,
    #[account(mut, associated_token::mint = usdc_mint, associated_token::authority = hold)]
    pub hold_usdc: Box<Account<'info, TokenAccount>>,
    #[account(address = USDC_MINT)]
    pub usdc_mint: Box<Account<'info, Mint>>,
    /// CHECK: Panta Event of this hold.
    #[account(address = hold_market.event)]
    pub event: UncheckedAccount<'info>,
    /// CHECK: validated by Panta.
    pub market_authority: UncheckedAccount<'info>,
    /// CHECK: validated by Panta.
    #[account(mut)]
    pub market_vault: UncheckedAccount<'info>,
    /// CHECK: address checked in the handler.
    pub position: UncheckedAccount<'info>,
    /// CHECK: address checked in the handler; created by Panta.
    #[account(mut)]
    pub win_claim: UncheckedAccount<'info>,
    /// CHECK: Panta MarketConfig; validated by Panta.
    #[account(owner = panta::PROGRAM_ID)]
    pub panta_config: UncheckedAccount<'info>,
    /// CHECK: the Panta program itself.
    #[account(address = panta::PROGRAM_ID, executable)]
    pub panta_program: UncheckedAccount<'info>,
    pub token_program: Program<'info, Token>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct FinalizeUnclaimed<'info> {
    #[account(
        mut,
        seeds = [b"hold_market", hold_market.event.as_ref()],
        bump = hold_market.bump,
    )]
    pub hold_market: Box<Account<'info, HoldMarket>>,
    /// CHECK: Panta Event of this hold.
    #[account(address = hold_market.event)]
    pub event: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct SettleTicket<'info> {
    /// Anyone may crank; the ticket's rent goes back to its user.
    pub cranker: Signer<'info>,
    /// CHECK: receives the ticket rent; must be the ticket's user.
    #[account(mut, address = ticket.user)]
    pub user: UncheckedAccount<'info>,
    #[account(seeds = [b"pool"], bump = pool.bump)]
    pub pool: Box<Account<'info, Pool>>,
    #[account(mut, associated_token::mint = usdc_mint, associated_token::authority = pool)]
    pub pool_usdc: Box<Account<'info, TokenAccount>>,
    #[account(
        mut,
        seeds = [b"hold_market", hold_market.event.as_ref()],
        bump = hold_market.bump,
    )]
    pub hold_market: Box<Account<'info, HoldMarket>>,
    /// CHECK: hold PDA (seeds checked); authority of hold_usdc.
    #[account(seeds = [b"hold", hold_market.event.as_ref()], bump = hold_market.hold_bump)]
    pub hold: UncheckedAccount<'info>,
    #[account(mut, associated_token::mint = usdc_mint, associated_token::authority = hold)]
    pub hold_usdc: Box<Account<'info, TokenAccount>>,
    #[account(
        mut,
        close = user,
        seeds = [b"ticket", hold_market.event.as_ref(), ticket.user.as_ref()],
        bump = ticket.bump,
    )]
    pub ticket: Box<Account<'info, Ticket>>,
    #[account(mut, associated_token::mint = usdc_mint, associated_token::authority = user)]
    pub user_usdc: Box<Account<'info, TokenAccount>>,
    #[account(address = USDC_MINT)]
    pub usdc_mint: Box<Account<'info, Mint>>,
    pub token_program: Program<'info, Token>,
}

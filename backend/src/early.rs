//! Off-chain side of early payout (ADR 0003, `basket_vault/src/early.rs`):
//! PDAs, instruction builders, and on-chain state reads. Layouts mirror the
//! program's `Pool`, `HoldMarket`, `Ticket` accounts and Panta's `Event`
//! parimutuel fields (docs/panta-notes.md).

use std::str::FromStr;

use solana_sdk::{
    hash::hash,
    instruction::{AccountMeta, Instruction},
    pubkey::Pubkey,
};

use crate::solana_tx::{SolanaCtx, TxError, ATA_PROGRAM, SYSTEM_PROGRAM, TOKEN_PROGRAM};
use crate::vault::{ata, panta_config, position, win_claim, PANTA_PROGRAM};

pub const NONE: u8 = 2;
/// Panta `Event` offsets.
const EVENT_RESOLVED_AT: usize = 72;
const EVENT_YES_TOTAL: usize = 88;
const EVENT_NO_TOTAL: usize = 104;
const EVENT_PAYOUT_POOL: usize = 272;

fn disc(name: &str) -> Vec<u8> {
    hash(format!("global:{name}").as_bytes()).to_bytes()[..8].to_vec()
}
fn account_disc(name: &str) -> [u8; 8] {
    hash(format!("account:{name}").as_bytes()).to_bytes()[..8]
        .try_into()
        .unwrap()
}
fn prog(s: &str) -> Pubkey {
    Pubkey::from_str(s).unwrap()
}

/// Every PDA of one market's early-payout accounts.
pub struct EarlyAddresses {
    pub program: Pubkey,
    pub event: Pubkey,
    pub pool: Pubkey,
    pub pool_usdc: Pubkey,
    pub hold_market: Pubkey,
    pub hold: Pubkey,
    pub hold_usdc: Pubkey,
}

pub fn addresses(program: &Pubkey, event: &Pubkey, usdc: &Pubkey) -> EarlyAddresses {
    let pda = |seeds: &[&[u8]]| Pubkey::find_program_address(seeds, program).0;
    let pool = pda(&[b"pool"]);
    let hold = pda(&[b"hold", event.as_ref()]);
    EarlyAddresses {
        program: *program,
        event: *event,
        pool,
        pool_usdc: ata(&pool, usdc),
        hold_market: pda(&[b"hold_market", event.as_ref()]),
        hold,
        hold_usdc: ata(&hold, usdc),
    }
}

pub fn ticket(program: &Pubkey, event: &Pubkey, user: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[b"ticket", event.as_ref(), user.as_ref()], program).0
}

fn ix(a: &EarlyAddresses, name: &str, args: &[u8], accounts: Vec<AccountMeta>) -> Instruction {
    let mut data = disc(name);
    data.extend_from_slice(args);
    Instruction {
        program_id: a.program,
        accounts,
        data,
    }
}

pub fn init_pool_ix(
    a: &EarlyAddresses,
    admin: &Pubkey,
    attestor: &Pubkey,
    haircut_bps: u16,
    fee_bps: u16,
    usdc: &Pubkey,
) -> Instruction {
    let mut args = attestor.to_bytes().to_vec();
    args.extend_from_slice(&haircut_bps.to_le_bytes());
    args.extend_from_slice(&fee_bps.to_le_bytes());
    ix(
        a,
        "init_pool",
        &args,
        vec![
            AccountMeta::new(*admin, true),
            AccountMeta::new(a.pool, false),
            AccountMeta::new(a.pool_usdc, false),
            AccountMeta::new_readonly(*usdc, false),
            AccountMeta::new_readonly(prog(TOKEN_PROGRAM), false),
            AccountMeta::new_readonly(prog(ATA_PROGRAM), false),
            AccountMeta::new_readonly(prog(SYSTEM_PROGRAM), false),
        ],
    )
}

#[allow(clippy::too_many_arguments)]
pub fn hold_buy_ix(
    a: &EarlyAddresses,
    user: &Pubkey,
    market_authority: &Pubkey,
    market_vault: &Pubkey,
    panta_fee_usdc: &Pubkey,
    usdc: &Pubkey,
    side: u8,
    amount: u64,
    min_shares: u64,
) -> Instruction {
    let mut args = vec![side];
    args.extend_from_slice(&amount.to_le_bytes());
    args.extend_from_slice(&min_shares.to_le_bytes());
    ix(
        a,
        "hold_buy",
        &args,
        vec![
            AccountMeta::new(*user, true),
            AccountMeta::new(a.hold_market, false),
            AccountMeta::new(a.hold, false),
            AccountMeta::new(a.hold_usdc, false),
            AccountMeta::new(ticket(&a.program, &a.event, user), false),
            AccountMeta::new(ata(user, usdc), false),
            AccountMeta::new_readonly(*usdc, false),
            AccountMeta::new(a.event, false),
            AccountMeta::new_readonly(*market_authority, false),
            AccountMeta::new(*market_vault, false),
            AccountMeta::new(position(&a.event, &a.hold), false),
            AccountMeta::new_readonly(panta_config(), false),
            AccountMeta::new(*panta_fee_usdc, false),
            AccountMeta::new_readonly(prog(PANTA_PROGRAM), false),
            AccountMeta::new_readonly(prog(TOKEN_PROGRAM), false),
            AccountMeta::new_readonly(prog(ATA_PROGRAM), false),
            AccountMeta::new_readonly(prog(SYSTEM_PROGRAM), false),
        ],
    )
}

/// `outcome`: 0 YES, 1 NO, `NONE` clears.
pub fn attest_ix(a: &EarlyAddresses, attestor: &Pubkey, outcome: u8) -> Instruction {
    ix(
        a,
        "attest",
        &[outcome],
        vec![
            AccountMeta::new_readonly(*attestor, true),
            AccountMeta::new_readonly(a.pool, false),
            AccountMeta::new(a.hold_market, false),
        ],
    )
}

pub fn take_advance_ix(a: &EarlyAddresses, user: &Pubkey, usdc: &Pubkey) -> Instruction {
    ix(
        a,
        "take_advance",
        &[],
        vec![
            AccountMeta::new_readonly(*user, true),
            AccountMeta::new_readonly(a.pool, false),
            AccountMeta::new(a.pool_usdc, false),
            AccountMeta::new(a.hold_market, false),
            AccountMeta::new(ticket(&a.program, &a.event, user), false),
            AccountMeta::new(ata(user, usdc), false),
            AccountMeta::new_readonly(*usdc, false),
            AccountMeta::new_readonly(a.event, false),
            AccountMeta::new_readonly(prog(TOKEN_PROGRAM), false),
        ],
    )
}

pub fn claim_hold_ix(
    a: &EarlyAddresses,
    market_authority: &Pubkey,
    market_vault: &Pubkey,
    usdc: &Pubkey,
) -> Instruction {
    ix(
        a,
        "claim_hold",
        &[],
        vec![
            AccountMeta::new(a.hold_market, false),
            AccountMeta::new(a.hold, false),
            AccountMeta::new(a.hold_usdc, false),
            AccountMeta::new_readonly(*usdc, false),
            AccountMeta::new_readonly(a.event, false),
            AccountMeta::new_readonly(*market_authority, false),
            AccountMeta::new(*market_vault, false),
            AccountMeta::new_readonly(position(&a.event, &a.hold), false),
            AccountMeta::new(win_claim(&a.event, &a.hold), false),
            AccountMeta::new_readonly(panta_config(), false),
            AccountMeta::new_readonly(prog(PANTA_PROGRAM), false),
            AccountMeta::new_readonly(prog(TOKEN_PROGRAM), false),
            AccountMeta::new_readonly(prog(ATA_PROGRAM), false),
            AccountMeta::new_readonly(prog(SYSTEM_PROGRAM), false),
        ],
    )
}

pub fn settle_ticket_ix(
    a: &EarlyAddresses,
    cranker: &Pubkey,
    user: &Pubkey,
    usdc: &Pubkey,
) -> Instruction {
    ix(
        a,
        "settle_ticket",
        &[],
        vec![
            AccountMeta::new_readonly(*cranker, true),
            AccountMeta::new(*user, false),
            AccountMeta::new_readonly(a.pool, false),
            AccountMeta::new(a.pool_usdc, false),
            AccountMeta::new(a.hold_market, false),
            AccountMeta::new_readonly(a.hold, false),
            AccountMeta::new(a.hold_usdc, false),
            AccountMeta::new(ticket(&a.program, &a.event, user), false),
            AccountMeta::new(ata(user, usdc), false),
            AccountMeta::new_readonly(*usdc, false),
            AccountMeta::new_readonly(prog(TOKEN_PROGRAM), false),
        ],
    )
}

// --- state reads ----------------------------------------------------------------

fn u64_at(d: &[u8], off: usize) -> u64 {
    d.get(off..off + 8)
        .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
        .unwrap_or(0)
}

#[derive(Debug, Clone)]
pub struct PoolState {
    pub attestor: Pubkey,
    pub haircut_bps: u16,
    pub fee_bps: u16,
    pub cash: u64,
}

#[derive(Debug, Clone, Default)]
pub struct HoldMarketState {
    pub yes_shares: u64,
    pub no_shares: u64,
    pub decision: u8,
    pub outstanding: u64,
    pub finalized: bool,
    pub claimed_usdc: u64,
    pub win_side: u8,
}

#[derive(Debug, Clone, Default)]
pub struct TicketState {
    pub yes_shares: u64,
    pub no_shares: u64,
    pub advanced: u64,
    pub advance_fee: u64,
}

#[derive(Debug, Clone)]
pub struct EventTerms {
    pub resolved_at: Option<i64>,
    pub yes_total: u64,
    pub no_total: u64,
    pub payout_pool: u64,
}

impl EventTerms {
    /// USDC a winning share of `side` pays (Panta parimutuel), 1e6-scaled.
    pub fn rate(&self, side: u8) -> Option<f64> {
        let total = if side == 0 {
            self.yes_total
        } else {
            self.no_total
        };
        (self.payout_pool > 0 && total > 0).then(|| self.payout_pool as f64 / total as f64)
    }
    pub fn expected(&self, side: u8, shares: u64) -> u64 {
        let total = if side == 0 {
            self.yes_total
        } else {
            self.no_total
        };
        if total == 0 {
            return 0;
        }
        (self.payout_pool as u128 * shares as u128 / total as u128) as u64
    }
}

/// Same math as the program's `advance_amounts`.
pub fn advance_amounts(expected: u64, haircut_bps: u16, fee_bps: u16) -> (u64, u64) {
    let advance = (expected as u128 * (10_000 - haircut_bps as u128) / 10_000) as u64;
    (advance, (advance as u128 * fee_bps as u128 / 10_000) as u64)
}

pub struct EarlyState {
    pub pool: Option<PoolState>,
    pub market: Option<HoldMarketState>,
    pub ticket: Option<TicketState>,
    pub event: Option<EventTerms>,
}

/// One RPC round trip for everything the market page needs.
pub async fn read_state(
    solana: &SolanaCtx,
    a: &EarlyAddresses,
    user: Option<&Pubkey>,
) -> Result<EarlyState, TxError> {
    let mut keys = vec![a.pool, a.pool_usdc, a.hold_market, a.event];
    if let Some(u) = user {
        keys.push(ticket(&a.program, &a.event, u));
    }
    let data = solana.accounts_data(&keys).await?;
    let is = |d: &Option<Vec<u8>>, name: &str| {
        d.as_ref()
            .filter(|d| d.get(..8) == Some(&account_disc(name)[..]))
            .cloned()
    };
    let pool = is(&data[0], "Pool").map(|d| PoolState {
        attestor: Pubkey::new_from_array(d[40..72].try_into().unwrap()),
        haircut_bps: u16::from_le_bytes(d[72..74].try_into().unwrap()),
        fee_bps: u16::from_le_bytes(d[74..76].try_into().unwrap()),
        cash: data[1].as_ref().map(|t| u64_at(t, 64)).unwrap_or(0),
    });
    // HoldMarket: disc 8 | event 32 | yes @40 | no @48 | decision @56 | decided_at @57
    //             | outstanding @65 | finalized @73 | claimed @74 | win_side @82
    let market = is(&data[2], "HoldMarket").map(|d| HoldMarketState {
        yes_shares: u64_at(&d, 40),
        no_shares: u64_at(&d, 48),
        decision: d[56],
        outstanding: u64_at(&d, 65),
        finalized: d[73] == 1,
        claimed_usdc: u64_at(&d, 74),
        win_side: d[82],
    });
    let event = data[3].as_ref().map(|d| EventTerms {
        resolved_at: Some(u64_at(d, EVENT_RESOLVED_AT) as i64).filter(|t| *t > 0),
        yes_total: u64_at(d, EVENT_YES_TOTAL),
        no_total: u64_at(d, EVENT_NO_TOTAL),
        payout_pool: u64_at(d, EVENT_PAYOUT_POOL),
    });
    // Ticket: disc 8 | user 32 | event 32 | yes @72 | no @80 | advanced @88 | fee @96
    let ticket = data
        .get(4)
        .and_then(|d| is(d, "Ticket"))
        .map(|d| TicketState {
            yes_shares: u64_at(&d, 72),
            no_shares: u64_at(&d, 80),
            advanced: u64_at(&d, 88),
            advance_fee: u64_at(&d, 96),
        });
    Ok(EarlyState {
        pool,
        market,
        ticket,
        event,
    })
}

/// Event pubkeys of every market with a hold (HoldMarket accounts, 85 bytes).
pub async fn hold_markets(
    solana: &SolanaCtx,
    program: &Pubkey,
) -> Result<Vec<(Pubkey, u8)>, TxError> {
    let res = solana
        .rpc_json(
            "getProgramAccounts",
            serde_json::json!([program.to_string(), {
                "encoding": "base64",
                "dataSlice": {"offset": 8, "length": 49},
                "filters": [{"dataSize": 85}],
            }]),
        )
        .await?;
    use base64::Engine;
    Ok(res
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            let b = base64::engine::general_purpose::STANDARD
                .decode(a["account"]["data"][0].as_str()?)
                .ok()?;
            Some((
                Pubkey::new_from_array(b.get(..32)?.try_into().ok()?),
                *b.get(48)?,
            ))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_match_program() {
        // Space = 8 + INIT_SPACE of the program's accounts.
        assert_eq!(8 + 32 + 8 + 8 + 1 + 8 + 8 + 1 + 8 + 1 + 1 + 1, 85);
        let usdc = Pubkey::new_unique();
        let a = addresses(&Pubkey::new_unique(), &Pubkey::new_unique(), &usdc);
        let user = Pubkey::new_unique();
        let buy = hold_buy_ix(&a, &user, &user, &user, &user, &usdc, 0, 1, 1);
        assert_eq!(buy.accounts.len(), 17);
        assert_eq!(buy.data.len(), 8 + 1 + 8 + 8);
        assert_eq!(settle_ticket_ix(&a, &user, &user, &usdc).accounts.len(), 11);
    }

    #[test]
    fn advance_math_matches_program() {
        // Same vectors as the program's unit test (Ac817 mainnet claim).
        let t = EventTerms {
            resolved_at: None,
            yes_total: 1,
            no_total: 14_786_176,
            payout_pool: 9_920_000,
        };
        assert_eq!(t.expected(1, 5_982_049), 4_013_338);
        assert_eq!(advance_amounts(4_000_000, 1_000, 100), (3_600_000, 36_000));
    }
}

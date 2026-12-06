//! Early payout e2e (early.sh): three markets cloned from mainnet.
//!
//! A. live PRIMARY market: real `hold_buy` via CPI; advance must fail (not graduated)
//! B. graduated OPEN market: injected hold position + HoldMarket + Ticket;
//!    attest -> take_advance pays Panta's parimutuel expectation minus haircut
//! C. RESOLVED market (NO won): injected hold state with an advance outstanding;
//!    claim_hold via CPI -> settle_ticket repays the pool first, user gets the rest
use super::*;

const HAIRCUT_BPS: u16 = 1_000;
const FEE_BPS: u16 = 100;
const POOL_FUNDING: u64 = 80_000_000;

/// "event authority market_vault [source_position]" per scenario, from early.sh.
fn market(var: &str) -> Vec<Pubkey> {
    std::env::var(var)
        .unwrap_or_else(|_| panic!("{var} not set (see early.sh)"))
        .split_whitespace()
        .map(pk)
        .collect()
}

fn program_pda(seeds: &[&[u8]]) -> (Pubkey, u8) {
    Pubkey::find_program_address(seeds, &pk(VAULT_PROGRAM))
}
fn hold(event: &Pubkey) -> (Pubkey, u8) {
    program_pda(&[b"hold", event.as_ref()])
}
fn hold_market(event: &Pubkey) -> (Pubkey, u8) {
    program_pda(&[b"hold_market", event.as_ref()])
}
fn ticket(event: &Pubkey, user: &Pubkey) -> (Pubkey, u8) {
    program_pda(&[b"ticket", event.as_ref(), user.as_ref()])
}
fn pool() -> (Pubkey, u8) {
    program_pda(&[b"pool"])
}
fn panta_pda(seed: &[u8], event: &Pubkey, owner: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[seed, event.as_ref(), owner.as_ref()], &pk(PANTA)).0
}
fn account_disc(name: &str) -> Vec<u8> {
    hash(format!("account:{name}").as_bytes()).to_bytes()[..8].to_vec()
}

struct HoldState {
    yes: u64,
    no: u64,
    decision: u8,
    outstanding: u64,
}
fn hold_market_data(event: &Pubkey, s: &HoldState) -> Vec<u8> {
    let mut d = account_disc("HoldMarket");
    d.extend_from_slice(event.as_ref());
    d.extend_from_slice(&s.yes.to_le_bytes());
    d.extend_from_slice(&s.no.to_le_bytes());
    d.push(s.decision);
    d.extend_from_slice(&0i64.to_le_bytes()); // decided_at
    d.extend_from_slice(&s.outstanding.to_le_bytes());
    d.push(0); // finalized
    d.extend_from_slice(&0u64.to_le_bytes()); // claimed_usdc
    d.push(2); // win_side NONE
    d.push(hold_market(event).1);
    d.push(hold(event).1);
    d
}
fn ticket_data(event: &Pubkey, user: &Pubkey, yes: u64, no: u64, adv: u64, fee: u64) -> Vec<u8> {
    let mut d = account_disc("Ticket");
    d.extend_from_slice(user.as_ref());
    d.extend_from_slice(event.as_ref());
    for v in [yes, no, adv, fee] {
        d.extend_from_slice(&v.to_le_bytes());
    }
    d.push(ticket(event, user).1);
    d
}
fn token_account(mint: &Pubkey, owner: &Pubkey, amount: u64) -> Vec<u8> {
    let mut d = Vec::with_capacity(165);
    d.extend_from_slice(mint.as_ref());
    d.extend_from_slice(owner.as_ref());
    d.extend_from_slice(&amount.to_le_bytes());
    d.extend_from_slice(&[0u8; 36]);
    d.push(1);
    d.extend_from_slice(&[0u8; 12]);
    d.extend_from_slice(&0u64.to_le_bytes());
    d.extend_from_slice(&[0u8; 36]);
    d
}

/// Writes every injected account and prints "address file" per line.
pub fn fixtures(out: &std::path::Path, admin: &Keypair, user: &Keypair) {
    let main = RpcClient::new(
        std::env::var("MAINNET_RPC").unwrap_or("https://api.mainnet-beta.solana.com".into()),
    );
    let usdc = pk(USDC);
    let mut n = 0;
    let mut write = |addr: Pubkey, owner: &str, lamports: u64, data: Vec<u8>| {
        n += 1;
        let file = out.join(format!("acct{n}.json"));
        let j = serde_json::json!({"pubkey": addr.to_string(), "account": {
            "lamports": lamports, "data": [base64::engine::general_purpose::STANDARD.encode(&data), "base64"],
            "owner": owner, "executable": false, "rentEpoch": 0, "space": data.len()}});
        std::fs::write(&file, j.to_string()).unwrap();
        println!("{addr} {}", file.display());
    };
    const SYSTEM: &str = "11111111111111111111111111111111";
    write(ata(&admin.pubkey(), &usdc), TOKEN, 2_039_280, token_account(&usdc, &admin.pubkey(), 100_000_000));
    write(ata(&user.pubkey(), &usdc), TOKEN, 2_039_280, token_account(&usdc, &user.pubkey(), 20_000_000));

    // B and C: hold PDA (SOL for WinClaim rent), its USDC ATA, a copy of a
    // real position re-pointed at the hold, and our HoldMarket + Ticket.
    for (var, advanced) in [("E2E_EARLY_B", None), ("E2E_EARLY_C", Some(3_000_000u64))] {
        let m = market(var);
        let (event, mvault, src) = (m[0], m[2], m[3]);
        let (h, _) = hold(&event);
        write(h, SYSTEM, 10_000_000, vec![]);
        write(ata(&h, &usdc), TOKEN, 2_039_280, token_account(&usdc, &h, 0));
        let acct = main.get_account(&src).expect("fetch source position");
        let mut d = acct.data.clone();
        let (pos, bump) =
            Pubkey::find_program_address(&[b"position", event.as_ref(), h.as_ref()], &pk(PANTA));
        d[41..73].copy_from_slice(h.as_ref());
        d[73] = bump;
        let yes = u64::from_le_bytes(d[74..82].try_into().unwrap());
        let no = u64::from_le_bytes(d[90..98].try_into().unwrap());
        write(pos, PANTA, acct.lamports, d);
        let (adv, fee) = match advanced {
            Some(a) => (a, a * FEE_BPS as u64 / 10_000),
            None => (0, 0),
        };
        let state = HoldState {
            yes,
            no,
            decision: if advanced.is_some() { 1 } else { 2 },
            outstanding: adv + fee,
        };
        write(hold_market(&event).0, VAULT_PROGRAM, 10_000_000, hold_market_data(&event, &state));
        write(
            ticket(&event, &user.pubkey()).0,
            VAULT_PROGRAM,
            10_000_000,
            ticket_data(&event, &user.pubkey(), yes, no, adv, fee),
        );
        if advanced.is_some() {
            // Real winners drained the resolved market's vault: top it up.
            let mv = main.get_account(&mvault).expect("fetch market vault");
            let mut md = mv.data.clone();
            md[64..72].copy_from_slice(&100_000_000u64.to_le_bytes());
            write(mvault, TOKEN, mv.lamports, md);
        }
    }
}

fn read_u64(rpc: &RpcClient, acct: &Pubkey, offset: usize) -> u64 {
    let d = rpc.get_account_data(acct).unwrap();
    u64::from_le_bytes(d[offset..offset + 8].try_into().unwrap())
}

fn ix(name: &str, args: &[u8], accounts: Vec<AccountMeta>) -> Instruction {
    let mut data = disc(name);
    data.extend_from_slice(args);
    Instruction {
        program_id: pk(VAULT_PROGRAM),
        accounts,
        data,
    }
}

fn expect_err(step: &str, r: Result<(), String>) {
    report(
        step,
        if r.is_err() {
            Ok(())
        } else {
            Err("succeeded but should have failed".into())
        },
    );
}

pub fn run(admin: &Keypair, user: &Keypair) {
    let rpc = RpcClient::new_with_commitment(
        "http://127.0.0.1:8899".to_string(),
        CommitmentConfig::confirmed(),
    );
    let usdc = pk(USDC);
    let system = solana_sdk::pubkey!("11111111111111111111111111111111");
    let (pool_pk, _) = pool();
    let pool_usdc = ata(&pool_pk, &usdc);
    let admin_usdc = ata(&admin.pubkey(), &usdc);
    let user_usdc = ata(&user.pubkey(), &usdc);
    rpc.request_airdrop(&user.pubkey(), 2_000_000_000).ok();
    std::thread::sleep(std::time::Duration::from_secs(2));
    let cu = || ComputeBudgetInstruction::set_compute_unit_limit(400_000);

    // Pool: attestor = admin, 10% haircut, 1% advance fee; fund 80 USDC.
    let mut args = admin.pubkey().to_bytes().to_vec();
    args.extend_from_slice(&HAIRCUT_BPS.to_le_bytes());
    args.extend_from_slice(&FEE_BPS.to_le_bytes());
    let init = ix(
        "init_pool",
        &args,
        vec![
            AccountMeta::new(admin.pubkey(), true),
            AccountMeta::new(pool_pk, false),
            AccountMeta::new(pool_usdc, false),
            AccountMeta::new_readonly(usdc, false),
            AccountMeta::new_readonly(pk(TOKEN), false),
            AccountMeta::new_readonly(pk(ATA), false),
            AccountMeta::new_readonly(system, false),
        ],
    );
    let mut t = vec![3u8];
    t.extend_from_slice(&POOL_FUNDING.to_le_bytes());
    let fund = Instruction {
        program_id: pk(TOKEN),
        accounts: vec![
            AccountMeta::new(admin_usdc, false),
            AccountMeta::new(pool_usdc, false),
            AccountMeta::new_readonly(admin.pubkey(), true),
        ],
        data: t,
    };
    report("init_pool + fund 80 USDC", send(&rpc, &[init, fund], admin, &[]));

    let attest = |event: &Pubkey, outcome: u8| {
        ix(
            "attest",
            &[outcome],
            vec![
                AccountMeta::new_readonly(admin.pubkey(), true),
                AccountMeta::new_readonly(pool_pk, false),
                AccountMeta::new(hold_market(event).0, false),
            ],
        )
    };
    let take_advance = |event: &Pubkey| {
        ix(
            "take_advance",
            &[],
            vec![
                AccountMeta::new_readonly(user.pubkey(), true),
                AccountMeta::new_readonly(pool_pk, false),
                AccountMeta::new(pool_usdc, false),
                AccountMeta::new(hold_market(event).0, false),
                AccountMeta::new(ticket(event, &user.pubkey()).0, false),
                AccountMeta::new(user_usdc, false),
                AccountMeta::new_readonly(usdc, false),
                AccountMeta::new_readonly(*event, false),
                AccountMeta::new_readonly(pk(TOKEN), false),
            ],
        )
    };

    // --- A: real hold_buy on a live primary market --------------------------
    let a = market("E2E_EARLY_A");
    let (ev_a, (hold_a, _)) = (a[0], hold(&a[0]));
    let mut args = vec![0u8]; // YES
    args.extend_from_slice(&2_000_000u64.to_le_bytes());
    args.extend_from_slice(&1u64.to_le_bytes());
    let buy = ix(
        "hold_buy",
        &args,
        vec![
            AccountMeta::new(user.pubkey(), true),
            AccountMeta::new(hold_market(&ev_a).0, false),
            AccountMeta::new(hold_a, false),
            AccountMeta::new(ata(&hold_a, &usdc), false),
            AccountMeta::new(ticket(&ev_a, &user.pubkey()).0, false),
            AccountMeta::new(user_usdc, false),
            AccountMeta::new_readonly(usdc, false),
            AccountMeta::new(ev_a, false),
            AccountMeta::new_readonly(a[1], false),
            AccountMeta::new(a[2], false),
            AccountMeta::new(panta_pda(b"position", &ev_a, &hold_a), false),
            AccountMeta::new_readonly(pk(CONFIG), false),
            AccountMeta::new(pk(PANTA_FEE), false),
            AccountMeta::new_readonly(pk(PANTA), false),
            AccountMeta::new_readonly(pk(TOKEN), false),
            AccountMeta::new_readonly(pk(ATA), false),
            AccountMeta::new_readonly(system, false),
        ],
    );
    let u0 = balance(&rpc, &user_usdc);
    report("A: hold_buy 2 USDC YES (Panta CPI, hold PDA buyer)", send(&rpc, &[cu(), buy], user, &[]));
    // Ticket layout: disc 8, user 32, event 32, yes @72, no @80.
    let shares = read_u64(&rpc, &ticket(&ev_a, &user.pubkey()).0, 72);
    println!("  user USDC {u0} -> {}, ticket YES shares = {shares}", balance(&rpc, &user_usdc));
    report("A: ticket credited", if shares > 0 { Ok(()) } else { Err("0 shares".into()) });
    report("A: attest YES", send(&rpc, &[attest(&ev_a, 0)], admin, &[]));
    expect_err(
        "A: advance before graduation rejected (expected error)",
        send(&rpc, &[take_advance(&ev_a)], user, &[]),
    );

    // --- B: advance on a graduated open market -------------------------------
    let b = market("E2E_EARLY_B");
    let ev_b = b[0];
    let pool_total = read_u64(&rpc, &ev_b, 272);
    let no_total = read_u64(&rpc, &ev_b, 104);
    let no_shares = read_u64(&rpc, &ticket(&ev_b, &user.pubkey()).0, 80);
    let expected = (pool_total as u128 * no_shares as u128 / no_total as u128) as u64;
    let want = (expected as u128 * (10_000 - HAIRCUT_BPS as u128) / 10_000) as u64;
    report("B: attest NO", send(&rpc, &[attest(&ev_b, 1)], admin, &[]));
    expect_err(
        "B: flipping a decision rejected (expected error)",
        send(&rpc, &[attest(&ev_b, 0)], admin, &[]),
    );
    let u0 = balance(&rpc, &user_usdc);
    report("B: take_advance", send(&rpc, &[take_advance(&ev_b)], user, &[]));
    let got = balance(&rpc, &user_usdc) - u0;
    println!(
        "  {no_shares} NO shares, Panta rate {:.4}/share -> expected {expected}, advance {got} (want {want})",
        pool_total as f64 / no_total as f64
    );
    report("B: advance = expected x (1 - haircut)", if got == want { Ok(()) } else { Err(format!("got {got}")) });
    expect_err(
        "B: second advance rejected (expected error)",
        send(&rpc, &[take_advance(&ev_b)], user, &[]),
    );

    // --- C: claim + settle on a resolved market -------------------------------
    let c = market("E2E_EARLY_C");
    let ev_c = c[0];
    let (hold_c, _) = hold(&ev_c);
    let hold_c_usdc = ata(&hold_c, &usdc);
    let claim = ix(
        "claim_hold",
        &[],
        vec![
            AccountMeta::new(hold_market(&ev_c).0, false),
            AccountMeta::new(hold_c, false),
            AccountMeta::new(hold_c_usdc, false),
            AccountMeta::new_readonly(usdc, false),
            AccountMeta::new_readonly(ev_c, false),
            AccountMeta::new_readonly(c[1], false),
            AccountMeta::new(c[2], false),
            AccountMeta::new_readonly(panta_pda(b"position", &ev_c, &hold_c), false),
            AccountMeta::new(panta_pda(b"win_claim", &ev_c, &hold_c), false),
            AccountMeta::new_readonly(pk(CONFIG), false),
            AccountMeta::new_readonly(pk(PANTA), false),
            AccountMeta::new_readonly(pk(TOKEN), false),
            AccountMeta::new_readonly(pk(ATA), false),
            AccountMeta::new_readonly(system, false),
        ],
    );
    report("C: claim_hold (Panta claim via CPI)", send(&rpc, &[cu(), claim], admin, &[]));
    // HoldMarket: ... finalized @73, claimed_usdc @74, win_side @82.
    let hm = rpc.get_account_data(&hold_market(&ev_c).0).unwrap();
    let claimed = u64::from_le_bytes(hm[74..82].try_into().unwrap());
    println!("  claimed {claimed}, inferred winner = {}", if hm[82] == 1 { "NO" } else { "YES/none" });
    report("C: winner inferred as NO", if hm[73] == 1 && hm[82] == 1 { Ok(()) } else { Err("wrong".into()) });

    let settle = ix(
        "settle_ticket",
        &[],
        vec![
            AccountMeta::new_readonly(admin.pubkey(), true),
            AccountMeta::new(user.pubkey(), false),
            AccountMeta::new_readonly(pool_pk, false),
            AccountMeta::new(pool_usdc, false),
            AccountMeta::new(hold_market(&ev_c).0, false),
            AccountMeta::new_readonly(hold_c, false),
            AccountMeta::new(hold_c_usdc, false),
            AccountMeta::new(ticket(&ev_c, &user.pubkey()).0, false),
            AccountMeta::new(user_usdc, false),
            AccountMeta::new_readonly(usdc, false),
            AccountMeta::new_readonly(pk(TOKEN), false),
        ],
    );
    let (p0, u0) = (balance(&rpc, &pool_usdc), balance(&rpc, &user_usdc));
    report("C: settle_ticket", send(&rpc, &[settle], admin, &[]));
    let (dp, du) = (balance(&rpc, &pool_usdc) - p0, balance(&rpc, &user_usdc) - u0);
    let owed = 3_000_000 + 3_000_000 * FEE_BPS as u64 / 10_000;
    println!("  pool +{dp} (owed {owed}), user +{du}");
    report(
        "C: pool repaid first, user gets the rest",
        if dp == owed && du == claimed - owed { Ok(()) } else { Err("split wrong".into()) },
    );
    report(
        "C: ticket closed",
        if rpc.get_account(&ticket(&ev_c, &user.pubkey()).0).is_err() { Ok(()) } else { Err("still open".into()) },
    );
}

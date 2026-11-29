# ADR 0004 — Early payout (advances on effectively decided markets)

Status: accepted (29 November 2026). Builds on ADR 0002 (same program, `basket_vault`).

## Context

Some outcomes are settled long before the market can resolve: a team is mathematically
eliminated, but the market ends with the season. Holders of the winning side wait weeks for
money that is, in practice, already theirs.

What Panta gives us (docs/panta-notes.md, verified on mainnet data):

- Positions are **not transferable** (`UserPosition` PDA per owner). Whoever advances money
  must hold the position, or nothing enforces repayment.
- A **PDA can buy** (`primary_order_usdc`) **and claim** (`claim_win_usdc`) via CPI.
- Payout is **parimutuel**: a winning share pays `Event[272]` (payout pool, fixed at
  graduation) ÷ that side's total shares (`Event[88]` / `Event[104]`). So the payout for each
  possible outcome is readable on chain before resolution.
- Resolution is `SubmitOracleResultUsdc` then `ResolveEventUsdc` 1 h later. The long lag is
  the market's end date, not Panta.
- Panta has a thin on-chain secondary book (`SecondaryLimitOrderUsdc`), an alternative exit
  we do not use here.

## Decision

New instructions in `basket_vault` (`src/early.rs`), no second program to deploy:

- **Hold** (`hold_buy`): users buy a Panta position through a per-market system-owned PDA
  `["hold", event]`. Shares received (measured from the position before/after) are credited
  to a `Ticket` `["ticket", event, user]`; totals live in `HoldMarket` `["hold_market", event]`.
  Buys only work in Panta's primary window (Panta's rule) and stop once a market is decided.
- **Pool** (`init_pool`, `set_pool_config`, `withdraw_pool`): a USDC pool `["pool"]` with an
  `attestor`, `haircut_bps` (≤ 50%) and `fee_bps` (≤ 10%). v1: the admin is the only LP
  (anyone can top it up by transfer; only the admin withdraws).
- **Attest** (`attest(outcome)`): the attestor marks a market decided (0 YES / 1 NO), or
  clears the mark. A decision can be cleared but never flipped.
- **Advance** (`take_advance`): once per ticket, on the decided side's shares:
  `expected = shares × pool / side_total` (read from the Panta `Event`),
  `advance = expected × (1 − haircut)`, `fee = advance × fee_bps`. Requires the market to have
  graduated (`Event[272] > 0`; before that the pool is still moving).
- **Claim** (`claim_hold`, permissionless): after resolution, claim via CPI into the hold's
  USDC; the winning side is **inferred** from the claimed amount (it must be within 1% of one
  side's expected payout). `finalize_unclaimed` (permissionless, after the 72 h grace)
  covers markets where nothing was claimable.
- **Settle** (`settle_ticket`, permissionless): ticket payout = its winning shares' pro-rata
  share of the claim; the pool is repaid `advance + fee` first, the user gets the rest; the
  ticket closes (rent to the user).

Defaults for the demo: haircut 10%, fee 1%.

## Consequences / known limits (v1)

- **Attestor trust.** A wrong attestation lets winners of the wrong side take advances; the
  pool loses them (settle pays what it can). The haircut and fee are the only buffer. Later:
  multiple attestors / an oracle feed, per-market caps.
- **Only positions bought through Tenor** qualify; existing wallet positions cannot be moved.
- **Panta layout coupling** grows: `Event` 88/104/272 and `UserPosition` 74/90 (+ the claim
  flow). Checks fail closed on discriminator/owner mismatch.
- **Program size** is now ~545 KB, about 3.8 SOL of rent for a mainnet deploy.
- Verified end to end on a local validator cloning mainnet Panta: `onchain/e2e/early.sh`
  (real buy on a primary market; advance on a graduated market; claim + settle on a resolved
  one, using injected hold state).

# Tenor — tokenized prediction-market baskets on Solana

Prediction markets today are single bets or all-or-nothing parlays. **Tenor sells baskets**: a
curated bundle of markets around one view ("AFCON 2027: Super Eagles", "Naija Macro Mix"),
bought in **one signature**. Unlike a parlay, **every leg pays on its own**, so being partly
right still pays.

At its core is `basket_vault`, an **Anchor program** that holds prediction-market positions
itself and issues **SPL tokens** against them, priced at net asset value (NAV). A position that
used to be locked until resolution becomes a token you can hold, transfer or split with friends.
Markets and liquidity come from [Panta](https://panta.market), a Solana prediction-market
protocol, which the vault calls directly on chain.

> **Status: not on mainnet yet.** The `basket_vault` program runs on a local validator that
> clones Solana mainnet (Panta's real program and live market accounts). It has not been deployed
> to mainnet and is **unaudited**. See [Run it](#run-it) to reproduce the demo; nothing is spent.

## What's on chain

| | |
|---|---|
| **`basket_vault` program** | Anchor 1.1 program (`onchain/programs/basket_vault`): `create_basket`, `deposit`, `close_deposits`, `claim_leg`, `settle`, `settle_after_grace`, `redeem`. |
| **Program-owned positions** | A vault PDA is the buyer. It signs Panta's `primary_order_usdc` via `invoke_signed`, pays from its own off-curve USDC account, and owns the resulting positions. |
| **SPL basket tokens at NAV** | Each deposit buys every leg, then values *all* holdings at post-trade prices. Depositors get `supply × value_added / value_before`, so nobody is diluted by someone else's price impact. |
| **Pooled positions** | A one-leg vault lets friends share one market position: contribute USDC, receive pro-rata SPL pool shares, redeem winnings after resolution. Shares are transferable; payouts are pull-based. |
| **On-chain slippage guard** | Panta's program has no slippage argument, so the vault enforces `min_tokens_out` itself. |
| **Permissionless settlement** | After resolution anyone can crank `claim_leg` to pull winnings into the vault; `settle_after_grace` stops an absent admin from blocking redemptions. |
| **One-transaction baskets** | Without the vault, every leg's buy plus Tenor's fee is packed into a single v0 transaction: all legs fill or none do. |

Design notes: [`docs/adr/0002-tokenized-baskets.md`](docs/adr/0002-tokenized-baskets.md),
[`docs/adr/0003-pooled-positions.md`](docs/adr/0003-pooled-positions.md).

## Funds protection

Tenor holds no keys. Every unsigned transaction is checked before a wallet sees it: a program
allowlist, a fee audit and a payer check, then a simulation. Submit only accepts the
**byte-identical** transaction we built (`backend/src/solana_tx.rs`).

## Reading Panta's program directly

Panta documents an HTTP API, not its program. To build a vault on top of it we reverse-engineered
the on-chain layer from mainnet transactions (all findings in
[`docs/panta-notes.md`](docs/panta-notes.md)):

- Program `6gM5afTQBq5VZCfgpGqcsqzfWd5maLSCKWtGjbEobZMp` is an Anchor program.
  `primary_order_usdc(side: u8, amount: u64)` takes 12 accounts; the buyer is the only signer.
- Shares are **not SPL tokens**: they live in a per-owner `UserPosition` PDA
  `["position", event, owner]`; claims write a `WinClaim` PDA `["win_claim", event, owner]`.
- **A PDA can be the buyer.** Proven on a local validator cloning the mainnet program. This is
  what makes tokenized baskets possible.
- `Event` layout the vault reads for NAV and timing: YES price (1e9 scale) at offset 152;
  buy-window end, market end, resolution time and creation time at offsets 40/48/56/64.

The backend also uses Panta's API (`backend/src/panta`) for the market catalog, quotes, positions
and trade attribution, through a typed client with rate limiting, retries and an offline mock.
The API key never leaves the server.

## Architecture

```mermaid
flowchart LR
  W[Wallet<br/>signs only] -->|signed tx| API
  FE[React app] -->|HTTPS JSON| API[Rust API<br/>axum]
  API -->|X-Api-Key| P[Panta API]
  API --> DB[(Postgres)]
  API -->|simulate / broadcast| RPC[Solana RPC]
  WK[Rust worker] --> DB
  WK --> P
  WK --> RPC
  RPC --> V[basket_vault program] -->|CPI buy / claim| PP[Panta program]
  RPC --> PP
```

- `onchain/programs/basket_vault` — the Anchor program.
- `onchain/e2e` — end-to-end test against Panta's real program on a local validator.
- `backend/` — one Rust crate, two binaries: `api` and `worker`
  (market sync, price snapshots, basket guard, resolution watch, `tx_confirm`, `vault_crank`).
- `frontend/` — React + Vite + Solana wallet adapter. API contract: [`docs/api.md`](docs/api.md).

## Run it

**Vault demo on a local validator** (clones Panta's mainnet program and live markets; no real
funds move):

```bash
cd onchain && anchor build
E2E_MARKET2="<event> <market authority> <market vault>" ./e2e/run.sh
```

Both legs must be markets still in Panta's primary window. `E2E_MARKET1` has a default; pass a
second open market as `E2E_MARKET2`.

**App with mock data** (no keys, no money):

```bash
./scripts/dev-mock.sh                 # Postgres + API on :8080 with mock Panta + 3 seeded baskets
cd backend && cargo test              # 100+ unit tests (tx safety, NAV math, settlement, …)
cd backend && SMOKE_API=http://localhost:8080 cargo run --example smoke   # end-to-end API flow
```

Requires Rust stable, Docker, Solana CLI 3.x and Anchor 1.1. To run against the real Panta API,
copy `.env.example` → `backend/.env` and set `PANTA_MOCK=false` plus your API key.

## Status and honest limits

- **Not on mainnet.** `basket_vault` has only run on a local validator cloning mainnet. It is
  unaudited; an audit and legal review come before any real user funds.
- Panta has no testnet, so real buys need mainnet USDC. Development used mock mode and the local
  validator.
- Panta's primary windows are short, so the two-leg e2e needs two markets open at once.
- `settle` is admin-triggered in v1, with the permissionless `settle_after_grace` fallback. Both
  refuse to settle until every leg's market has resolved on chain.
- Basket tokens are transferable SPL tokens, but there is no trading venue for them yet.

## Next

- Deploy `basket_vault` to mainnet after an audit.
- A liquidity pool for basket tokens, so holders can exit before resolution.
- Build Panta buy instructions from on-chain reads instead of Panta's build endpoint.
- Solana Actions (Blinks) for pool invite links.

## Feedback for Panta

Things that would help integrators (details in `docs/panta-notes.md`): publish the program id
and an IDL; expose market vault authority / fee accounts on market detail; consistent time
formats; `avgPrice` in quotes; and a documented way for programs (PDAs) to trade and be
attributed.

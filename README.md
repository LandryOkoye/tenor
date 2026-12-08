# Tenor: prediction markets you can bundle, share and cash out early, on Solana

> **Be partly right and still get paid. Back a market with your friends. Get your winnings
> before the market even closes.**

Prediction markets today give you two choices: a single yes/no bet, or an all-or-nothing parlay
where one wrong pick wipes you out. Your money is then locked until the market resolves, often
weeks after the outcome is already obvious.

**Tenor fixes all three problems with one on-chain program.**

| Problem today | Tenor's answer |
|---|---|
| Parlays are all-or-nothing | **Baskets**: a curated bundle of markets bought with one signature, where **every leg pays on its own**. |
| Betting is solo, and small stakes are not worth the effort | **Social pools**: friends share one position through a link, each holding transferable on-chain shares. |
| Winnings stay locked until resolution | **Early (partial) payouts**: once an outcome is effectively decided, take most of your expected payout now. |

Tenor is built on [Panta](https://panta.market), a Solana prediction-market protocol. Our
Anchor program, `basket_vault`, **calls Panta's program directly on chain**: it buys, holds and
claims real Panta positions itself, then turns them into SPL tokens and advances that anyone
can hold or transfer.

<!-- Add before submitting:
**Demo video:** <link> · **Live app:** <link> · **API:** <link>
-->

---

## Why judges should care

- **We built a program on top of a protocol that has no published program interface.** Panta only
  documents an HTTP API. We reverse-engineered its on-chain program from mainnet transactions
  (instruction layout, PDA seeds, account offsets) and showed that **a program-owned address can
  buy and claim Panta positions**. Everything Tenor does depends on that finding, and it is all
  written up in [`docs/panta-notes.md`](docs/panta-notes.md).
- **It runs against the real protocol, not a mock.** Our end-to-end tests start a local validator
  that **clones Panta's mainnet program and live market accounts**, then run real buys, claims,
  advances and settlements through it.
- **Three products, one program.** Baskets, pools and early payouts share one Anchor
  program (`basket_vault`, 16 instructions), so there is one contract to deploy, one to audit, and
  one source of truth.
- **The full stack is done.** It has a Rust API and background worker, a React app with wallet
  sign-in, transaction safety checks, CI, and a one-command offline demo.
- **Built for a real audience.** The seeded baskets ("AFCON 2027: Super Eagles", "Naija Macro Mix")
  target African users, where small stakes, low fees and group betting matter most.

---

## Features

### 1. Baskets: be partly right and still get paid

A basket is a curated bundle of markets around one view, for example "AFCON 2027: Super Eagles".

- **One signature, all legs.** Every leg's buy plus Tenor's fee goes into **one versioned (v0)
  Solana transaction**, so all legs fill or none do. You never end up half-filled.
- **No all-or-nothing.** Unlike a parlay, each leg settles and pays on its own. Get 3 of 4 right
  and you collect on 3.
- **Tokenized baskets.** In vault mode, a vault PDA owns the Panta positions and mints **SPL basket
  tokens priced at net asset value (NAV)**. A position that used to be locked becomes a token you
  can hold, transfer or split.
- **Fair pricing.** Each deposit buys every leg, then values *all* holdings at post-trade
  prices. Depositors receive `supply × value_added / value_before`, so nobody is diluted by
  someone else's price impact.
- **Slippage protection on chain.** Panta's buy instruction has no slippage argument, so the vault
  enforces `min_tokens_out` itself.
- **Nobody can block a payout.** After resolution anyone can crank `claim_leg` to pull winnings
  into the vault, and `settle_after_grace` stops an absent admin from blocking redemptions.
- **Admin curation.** A basket guard worker watches legs and prices, and admins curate the
  catalogue.

Design: [`docs/adr/0002-tokenized-baskets.md`](docs/adr/0002-tokenized-baskets.md)

### 2. Social pools: back a market together

Pick a market, pick a side, create a pool and **share the link**.

- Friends each contribute USDC. The pool vault PDA buys the position on Panta and mints each
  contributor **pro-rata SPL pool shares** at NAV.
- **Shares are real tokens.** They can be transferred, and redemption rights follow the token
  balance.
- **Pull-based payouts.** After resolution the pool claims winnings once, then each member redeems
  their own shares. No transaction has to loop over every member, so the size of a pool is not
  limited by transaction size.
- The pool creator pays the account rent and closes deposits when the group is in.

Pages: create a pool from any market page, then share `/pools/:slug`. API: `POST /v1/pools`,
`GET /v1/pools/{slug}`, `POST /v1/pools/{slug}/close`.
Design: [`docs/adr/0003-pooled-positions.md`](docs/adr/0003-pooled-positions.md)

### 3. Early (partial) payouts: get paid before the market closes

Some outcomes are decided long before their market resolves: a team is mathematically
eliminated, but the market only ends with the season. Winners wait weeks for money that is
already theirs.

- **Hold through Tenor.** Buy a Panta position through Tenor's per-market hold PDA. Your shares are
  recorded in an on-chain `Ticket`.
- **Attest.** When an outcome is effectively decided, an attestor marks it on chain. A decision can
  be cleared, but **never flipped**.
- **Take an advance.** Because Panta is parimutuel and its pool is on chain, the program
  **computes your expected payout from on-chain data before resolution**:
  `expected = shares × payout_pool / side_total`. You can take
  `expected × (1 − haircut)` immediately (demo defaults: 10% haircut, 1% fee).
- **Settle without trust.** After resolution, anyone can claim the winnings via CPI. The program
  works out the winning side from the claimed amount, repays the liquidity pool
  `advance + fee` first, and sends you the rest. `finalize_unclaimed` covers edge cases after a
  72 h grace period.

API: `/v1/early/markets`, `…/{id}/hold`, `…/{id}/advance`, `…/{id}/settle`.
Design: [`docs/adr/0004-early-payout.md`](docs/adr/0004-early-payout.md)

### And around them

- **Markets** list and detail pages with a buy panel, and a **portfolio** page with positions,
  claims and activity.
- **Resolution centre** with timelines, outcomes and creator scorecards.
- **Sign-In With Solana (SIWS)** session, wallet adapter, and a review dialog that shows every
  transaction before signing.
- **Funds protection.** Tenor holds no user keys. Every unsigned transaction is checked against a
  program allowlist, a fee audit and a payer check, then simulated. The submit endpoint only
  accepts the **byte-identical** transaction we built (`backend/src/solana_tx.rs`).

---

## Why Solana (and why it could not be anywhere else)

Tenor is not a web app with a blockchain added on. Each feature depends on a specific Solana
capability:

| Solana capability | What it enables in Tenor |
|---|---|
| **Composability through CPI** | `basket_vault` calls Panta's program directly (`primary_order_usdc`, `claim_win_usdc`). We build on Panta's liquidity instead of starting a new market from zero. |
| **Program Derived Addresses (PDAs)** | A PDA is the buyer and signs with `invoke_signed`. Funds and positions are held by **code, not by a company wallet**: the basis of tokenized baskets, pools and holds. |
| **SPL Token standard** | Basket and pool shares are ordinary SPL tokens: they show up in any wallet, are transferable at once, and can later trade on any Solana DEX. |
| **Atomic versioned (v0) transactions** | Every leg of a basket plus the fee is in one transaction: all or nothing, one signature. |
| **Sub-cent fees** | A ₦1,000 bet among friends still makes sense. On a chain with dollar-level gas, pools of small contributions and multi-leg baskets would cost more in fees than they risk. |
| **~400 ms blocks, fast finality** | Buying a basket or joining a pool feels like a normal app. Primary market windows on Panta are short, so speed matters. |
| **Native USDC** | Users deposit and get paid in a stable dollar, not a volatile token. |
| **Readable on-chain state** | The program reads Panta's `Event` accounts directly for prices, timing and the parimutuel pool. That is what makes **NAV pricing and early-payout maths verifiable on chain**. |
| **Permissionless cranks** | Anyone can trigger `claim_leg`, `settle_after_grace`, `claim_hold` and `settle_ticket`. Users never have to rely on Tenor's servers to get their money. |
| **Wallet sign-in (SIWS)** | No passwords or accounts: the wallet is the identity. |

On a general-purpose L2 or an off-chain sportsbook you would lose either the direct composition
with an existing prediction market (Panta exists only on Solana) or the fees and speed that make
small, social, multi-leg bets viable.

---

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

| Path | What it is |
|---|---|
| `onchain/programs/basket_vault` | Anchor 1.1 program: baskets (`create_basket`, `deposit`, `close_deposits`, `claim_leg`, `settle`, `settle_after_grace`, `redeem`) and early payouts (`init_pool`, `set_pool_config`, `withdraw_pool`, `hold_buy`, `attest`, `take_advance`, `claim_hold`, `finalize_unclaimed`, `settle_ticket`). Pools are one-leg baskets. |
| `onchain/e2e` | End-to-end tests against Panta's **real** mainnet program on a cloned local validator. |
| `backend/` | One Rust crate, two binaries: `api` (axum) and `worker` (market sync, price snapshots, basket guard, resolution watch, `tx_confirm`, `vault_crank`). |
| `frontend/` | React + Vite + Tailwind + Solana wallet adapter. API contract: [`docs/api.md`](docs/api.md). |

### What we learned about Panta's program

Panta publishes no IDL, so we worked from mainnet transactions:

- Program `6gM5afTQBq5VZCfgpGqcsqzfWd5maLSCKWtGjbEobZMp` is an Anchor program.
  `primary_order_usdc(side: u8, amount: u64)` takes 12 accounts, and the buyer is the only signer.
- Shares are **not SPL tokens**. They live in a per-owner `UserPosition` PDA
  `["position", event, owner]`, and claims write a `WinClaim` PDA `["win_claim", event, owner]`.
- **A PDA can be the buyer and the claimer.** We proved this on a validator cloning mainnet.
- `Event` offsets used on chain: YES price at 152, times at 40/48/56/64, side totals at 88/104,
  and the parimutuel payout pool at 272.

---

## Run it

### Requirements

Rust stable, Docker, Node 20+ with pnpm, Solana CLI 3.x and Anchor 1.1.

### 1. The full app, offline (no keys, no money)

```bash
# Terminal 1: Postgres + API on :8080 with mock Panta and 3 seeded baskets
./scripts/dev-mock.sh

# Terminal 2: the web app
cd frontend
pnpm install
VITE_API_BASE_URL=http://localhost:8080 pnpm dev      # http://localhost:5173
```

The dev admin wallet (fixed keypair, no funds) is `GmaDrppBC7P5ARKV8g3djiwP89vz1jLK23V2GBjuAEGB`.

To use only the frontend with built-in demo data (no backend at all), run `pnpm dev:mock`.

To use the real Panta API, copy `.env.example` to `backend/.env`, then set `PANTA_MOCK=false`
and your API key. The key stays on the server.

### 2. The on-chain program against real Panta (local validator)

Each script starts `solana-test-validator`, clones Panta's mainnet program, USDC and live
market accounts, deploys `basket_vault`, and runs the scenario. **Nothing touches mainnet.**

```bash
cd onchain && anchor build

# Tokenized basket: two-leg deposit, NAV pricing, redeem.
# Both markets must still be in Panta's primary window.
E2E_MARKET2="<event> <market authority> <market vault>" ./e2e/run.sh

# Claim Panta winnings via CPI with the vault PDA as signer (resolved market)
./e2e/claim.sh

# Early payout: real hold buy, advance on a graduated market, claim + settle on a resolved one
./e2e/early.sh
```

### 3. Deploy a demo

`render.yaml` is a one-click Render Blueprint (API with jobs in-process plus Supabase Postgres),
and the frontend deploys to Vercel. Step-by-step guide: [`docs/deploy.md`](docs/deploy.md).

---

## Testing

```bash
cd backend && cargo test                 # tx safety, NAV maths, settlement, basket engine, …
cd backend && SMOKE_API=http://localhost:8080 cargo run --example smoke   # end-to-end API flow (needs dev-mock running)
cd onchain && cargo test                 # program maths: deposit pricing, redemption, leg validation
cd frontend && pnpm test                 # money/time helpers (vitest)
cd frontend && pnpm typecheck && pnpm lint
```

CI (`.github/workflows/ci.yml`) runs `cargo fmt --check`, `cargo clippy -D warnings`,
`cargo test`, regenerates and checks the TypeScript API types, builds the frontend, and fails
if an API key ever ends up in the bundle.

---

## Honest status

We would rather tell you than have you find out:

- **Not on mainnet yet.** `basket_vault` has only run on a local validator cloning mainnet. It
  is **unaudited**, and an audit and legal review come before any real user funds.
- **Panta has no testnet**, so real buys need mainnet USDC. Development used mock mode and the
  cloned validator.
- **Early payouts trust an attestor.** A wrong attestation is absorbed by the liquidity pool; the
  haircut and fee are the buffer. Next: multiple attestors or an oracle feed, and per-market caps.
- **Pools are join-by-link.** Anyone with the link can join; invite-only needs on-chain admission
  checks.
- **Basket tokens have no trading venue yet**, so holders exit at resolution (or through early
  payouts).
- Program size is about 545 KB, roughly 3.8 SOL of rent to deploy on mainnet.

## Roadmap

1. Audit, then deploy `basket_vault` to mainnet.
2. **Solana Actions / Blinks** for pool invites: join a pool straight from an X post or a WhatsApp
   link.
3. A liquidity pool for basket tokens, so holders can exit before resolution.
4. Decentralised attestation for early payouts (several attestors or an oracle).
5. Build Panta instructions from on-chain reads instead of Panta's build endpoint.

## Feedback for Panta

Things that would help integrators (details in `docs/panta-notes.md`): publish the program id
and an IDL; expose market vault authority and fee accounts on market detail; use consistent time
formats; add `avgPrice` to quotes; and document a way for programs (PDAs) to trade and be
attributed.

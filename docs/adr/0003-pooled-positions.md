# ADR 0003 — pooled single-market positions

Status: in progress. Mainnet deployment is explicitly out of scope.

## Decision

Friends share one Panta position through a one-leg instance of `basket_vault`.
The pool vault PDA is the Panta buyer. Each USDC contribution buys the chosen
side and mints pro-rata SPL pool shares at the vault's NAV. The pool PDA claims
winning USDC after resolution; each share holder redeems their own balance for
their proportional payout.

This reuses the existing vault accounting and Panta CPI path. The contract
accepts one leg for a pool while
curated basket creation remains constrained to multiple legs in the backend.

## Pool sharing model

- A pool has one market and one side, set when it is created.
- The creator pays the on-chain vault account rent and controls deposit closure.
- Pool access is by an unguessable share URL. Anyone who gets that URL can join.
- SPL pool shares are transferable. Ownership and redemption rights follow the
  token balance, so a member can transfer their share to another wallet.
- Payouts are pull-based: after settlement, each holder redeems their own shares.
  The contract calculates each payout from token supply and vault USDC, avoiding
  a push transaction that must enumerate every member.

## Limits and follow-up

- Panta positions cannot be sold before the market resolves.
- The on-chain contract and account layouts need an independent audit before
  any real funds are accepted on mainnet.
- Invite-only membership would need on-chain admission checks; a link alone is
  shareable and does not enforce a friends-only group.
- Pool lifecycle and settlement remain off-mainnet until explicitly approved.

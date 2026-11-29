#!/usr/bin/env bash
# Verifies basket_vault can claim Panta winnings via CPI (claim_win_usdc with
# the vault PDA as signer) on a local validator cloning a RESOLVED mainnet
# market. A copy of a real winner's UserPosition is injected, re-pointed at
# our vault PDA, and the (already drained) market vault is topped up so the
# payout can be paid. Nothing touches mainnet state.
#
#   ./onchain/e2e/claim.sh            (after `anchor build` in onchain/)
#
# E2E_CLAIM = "event market_authority market_vault winner_position side other_event"
#   winner_position: a mainnet UserPosition on the winning side
#   other_event:     any second Panta event (baskets need >= 2 legs)
set -euo pipefail
: "${E2E_CLAIM:=Ac817WrxA2wupCbrnTDZKRBfm7ryN6X584dy7MmWU6Yn rupYcrCP2xow7aKexUbw7inXnrcC7rQ4YEhbUX2yLK4 bLLPhAmXdHDegset7DtEjawNPJg5WwGwrKTcg3bLASZ 2N9SHHbU1XTk1A3gFCcAgwrCZJ56uSts9SWezFouKyZb 1 9VtNyG5qqGa3kQsje9rtG2zRByR5wx57EX8YW97PpP8X}"
export E2E_CLAIM
read -r EVENT AUTH MVAULT _ _ _ <<< "$E2E_CLAIM"

HERE="$(cd "$(dirname "$0")" && pwd)"
ONCHAIN="$(dirname "$HERE")"
TARGET="${CARGO_TARGET_DIR:-$HERE/target}"
WORK="$(mktemp -d)"
trap 'kill $VALIDATOR 2>/dev/null || true; rm -rf "$WORK"' EXIT

(cd "$HERE" && CARGO_TARGET_DIR="$TARGET" cargo build -q)
E2E="$TARGET/debug/vault_e2e"
"$E2E" fixtures "$WORK" > /dev/null # ensures keys exist
ADMIN=$(solana-keygen pubkey "$HERE/keys/admin.json")
POSITION=$("$E2E" claim-fixtures "$WORK")

solana-test-validator --ledger "$WORK/ledger" --reset --quiet \
  --url https://api.mainnet-beta.solana.com \
  --clone-upgradeable-program 6gM5afTQBq5VZCfgpGqcsqzfWd5maLSCKWtGjbEobZMp \
  --clone EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v \
  --clone 8mJjfx7SuWwS4yfVZXtqC2cvzxr3TQHsCgKyjpuDWKAP \
  --clone "$EVENT" --clone "$AUTH" \
  --account "$MVAULT" "$WORK/market_vault.json" \
  --account "$POSITION" "$WORK/vault_position.json" \
  --bpf-program AGrL8gCofvFTvsLDXmwThAWd1Wdz9ULPYwHWCzVDnF7u "$ONCHAIN/target/deploy/basket_vault.so" \
  --mint "$ADMIN" > "$WORK/validator.log" 2>&1 &
VALIDATOR=$!

for _ in $(seq 1 60); do
  solana -u localhost cluster-version >/dev/null 2>&1 && break
  kill -0 $VALIDATOR 2>/dev/null || { cat "$WORK/validator.log"; exit 1; }
  sleep 2
done

"$E2E" claim

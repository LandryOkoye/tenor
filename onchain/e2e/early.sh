#!/usr/bin/env bash
# Early payout (ADR 0004) end-to-end on a local validator cloning three
# mainnet Panta markets; see src/early.rs for the scenarios. Nothing touches
# mainnet state.
#
#   ./onchain/e2e/early.sh            (after `anchor build` in onchain/)
#
# Each scenario: "event market_authority market_vault [source_position]".
#   A: a market still in Panta's primary window (real buy)
#   B: a graduated, unresolved market + a real position to copy
#   C: a resolved market + a WINNING position to copy
set -euo pipefail
: "${E2E_EARLY_A:=2dmktYbPfNTarJkw5GBoY7vyc83cAyoLKhJnmVGnfjSR DbMvZsGM731eGK2k31gKnYM6R1YB8saMxfohYjKtHYsb hx17rwBPq29Y7uYe5fXKLBndvHyniUXGSLGUkRZTdA1}"
: "${E2E_EARLY_B:=7XBE2pD4nucSbvkvVU28wzh5PKFciq57PA3pp4cm6kui 4dadDrpLXvqdRXFLmn3j4SuMVTdTkrpQVGM9RUFB2p71 2E1YjDsjF4RjkfwmKxJge5d8DFJGdFb2uuB3zkoGwvmM G9nooq7apjerJzXmEMWxfuHDn9PYH6hiTxoeB4Ei4jXR}"
: "${E2E_EARLY_C:=Ac817WrxA2wupCbrnTDZKRBfm7ryN6X584dy7MmWU6Yn rupYcrCP2xow7aKexUbw7inXnrcC7rQ4YEhbUX2yLK4 bLLPhAmXdHDegset7DtEjawNPJg5WwGwrKTcg3bLASZ 2N9SHHbU1XTk1A3gFCcAgwrCZJ56uSts9SWezFouKyZb}"
export E2E_EARLY_A E2E_EARLY_B E2E_EARLY_C
read -r EV_A AUTH_A MV_A <<< "$E2E_EARLY_A"
read -r EV_B AUTH_B MV_B _ <<< "$E2E_EARLY_B"
read -r EV_C AUTH_C _ _ <<< "$E2E_EARLY_C"

HERE="$(cd "$(dirname "$0")" && pwd)"
ONCHAIN="$(dirname "$HERE")"
TARGET="${CARGO_TARGET_DIR:-$HERE/target}"
WORK="$(mktemp -d)"
trap 'kill $VALIDATOR 2>/dev/null || true; rm -rf "$WORK"' EXIT

(cd "$HERE" && CARGO_TARGET_DIR="$TARGET" cargo build -q)
E2E="$TARGET/debug/vault_e2e"
"$E2E" fixtures "$WORK" > /dev/null # ensures keys exist
ADMIN=$(solana-keygen pubkey "$HERE/keys/admin.json")
ACCOUNTS=()
while read -r addr file; do ACCOUNTS+=(--account "$addr" "$file"); done < <("$E2E" early-fixtures "$WORK")

solana-test-validator --ledger "$WORK/ledger" --reset --quiet \
  --url https://api.mainnet-beta.solana.com \
  --clone-upgradeable-program 6gM5afTQBq5VZCfgpGqcsqzfWd5maLSCKWtGjbEobZMp \
  --clone EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v \
  --clone 8mJjfx7SuWwS4yfVZXtqC2cvzxr3TQHsCgKyjpuDWKAP \
  --clone 9hwZLD2JZuWFDDQXEnHsnny7EF2LeyHqwcMFVssYEGpC \
  --clone "$EV_A" --clone "$AUTH_A" --clone "$MV_A" \
  --clone "$EV_B" --clone "$AUTH_B" --clone "$MV_B" \
  --clone "$EV_C" --clone "$AUTH_C" \
  "${ACCOUNTS[@]}" \
  --bpf-program AGrL8gCofvFTvsLDXmwThAWd1Wdz9ULPYwHWCzVDnF7u "$ONCHAIN/target/deploy/basket_vault.so" \
  --mint "$ADMIN" > "$WORK/validator.log" 2>&1 &
VALIDATOR=$!

for _ in $(seq 1 60); do
  solana -u localhost cluster-version >/dev/null 2>&1 && break
  kill -0 $VALIDATOR 2>/dev/null || { cat "$WORK/validator.log"; exit 1; }
  sleep 2
done

"$E2E" early

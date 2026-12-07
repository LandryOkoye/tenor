import { useEffect, useState, type ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { CheckCircle, Info, Lightning, XCircle } from "@phosphor-icons/react";
import type { EarlyBuildResponse, EarlyMarketView, Side } from "@/api/types";
import { api } from "@/api/endpoints";
import { useEarlyMarket } from "@/api/queries";
import { Button, Spinner } from "@/components/ui/Button";
import { Badge, Card } from "@/components/ui/primitives";
import { formatShares, formatUsdc, toBaseUnits } from "@/lib/money";
import { useSession } from "@/wallet/session";
import { useTenorWallet } from "@/wallet/useTenorWallet";
import { AmountInput } from "@/features/trade/AmountInput";
import { SignReview } from "@/features/trade/SignReview";
import { useEarlyTx } from "./useEarlyTx";

const sideLabel = (s: Side) => (s === "yes" ? "YES" : "NO");

/**
 * Early payout (ADR 0003): positions bought through Tenor's hold can take an
 * advance once the outcome is effectively decided, long before the market
 * officially resolves. Renders nothing when the feature is off.
 */
export function EarlyPayoutCard({ marketId }: { marketId: string }) {
  const wallet = useTenorWallet();
  const { data: e } = useEarlyMarket(marketId, wallet.address);
  if (!e || !e.enabled) return null;

  const status = e.finalized
    ? { label: e.win_side ? `Paid · ${sideLabel(e.win_side)} won` : "Finalized", tone: "accent" as const }
    : e.resolved
      ? { label: "Resolved · collect winnings", tone: "accent" as const }
      : e.decision
        ? { label: `Decided · ${sideLabel(e.decision)} wins`, tone: "yes" as const }
        : { label: "Not decided yet", tone: "neutral" as const };

  return (
    <Card className="p-5 sm:p-6">
      <div className="flex items-start justify-between gap-3">
        <div>
          <h2 className="flex items-center gap-2 text-lg font-semibold tracking-tight">
            <Lightning size={20} aria-hidden="true" /> Early payout
          </h2>
          <p className="mt-0.5 text-sm text-muted">
            When the outcome is settled before the market can resolve, Tenor advances your winnings now and is repaid from them at resolution.
          </p>
        </div>
        <Badge tone={status.tone}>{status.label}</Badge>
      </div>

      <dl className="mt-4 grid grid-cols-3 gap-3 rounded-2xl bg-sunk p-4 text-sm">
        <div>
          <dt className="text-xs text-muted">Pays per YES share</dt>
          <dd className="mt-0.5 font-medium num">{e.payout_per_share_yes ? `$${e.payout_per_share_yes}` : "–"}</dd>
        </div>
        <div>
          <dt className="text-xs text-muted">Pays per NO share</dt>
          <dd className="mt-0.5 font-medium num">{e.payout_per_share_no ? `$${e.payout_per_share_no}` : "–"}</dd>
        </div>
        <div>
          <dt className="text-xs text-muted">Advance</dt>
          <dd className="mt-0.5 font-medium num">{e.haircut_bps != null ? `${(10_000 - e.haircut_bps) / 100}% now` : "–"}</dd>
        </div>
      </dl>
      <p className="mt-2 text-xs text-accent-ink">
        Panta pays winners from a shared pool, so a share can pay more or less than $1. Rates are read on chain: Tenor analysis.
      </p>

      <div className="mt-5">
        <Body e={e} marketId={marketId} />
      </div>
    </Card>
  );
}

function Body({ e, marketId }: { e: EarlyMarketView; marketId: string }) {
  const wallet = useTenorWallet();
  const t = e.ticket;
  if (!wallet.address) {
    return <Button className="w-full" variant="secondary" onClick={wallet.openModal}>Connect wallet to check your position</Button>;
  }
  if (t && t.can_settle) {
    return <Action marketId={marketId} label="Collect winnings" build={() => api.earlySettle(marketId)} done="Collected. Any advance was repaid to the pool and the rest is in your wallet." />;
  }
  if (t && t.can_advance && t.advance_available_usdc) {
    return (
      <div>
        <p className="text-sm">
          Your {formatShares(e.decision === "yes" ? t.yes_shares : t.no_shares)} {e.decision && sideLabel(e.decision)} shares are expected to pay{" "}
          <span className="font-medium num">{formatUsdc(t.expected_payout_usdc)}</span>.
        </p>
        <Action
          marketId={marketId}
          label={`Take ${formatUsdc(t.advance_available_usdc)} now`}
          build={() => api.earlyAdvance(marketId)}
          done="Advance sent to your wallet. The rest arrives when the market resolves."
        />
      </div>
    );
  }
  if (t && t.advanced_usdc !== "0") {
    return (
      <Note>
        Advance of {formatUsdc(t.advanced_usdc)} paid. At resolution the pool is repaid {formatUsdc(String(Number(t.advanced_usdc) + Number(t.advance_fee_usdc)))} from your winnings and you receive the rest.
      </Note>
    );
  }
  if (t && (t.yes_shares !== "0" || t.no_shares !== "0")) {
    return (
      <Note>
        You hold {t.yes_shares !== "0" && `${formatShares(t.yes_shares)} YES`}
        {t.yes_shares !== "0" && t.no_shares !== "0" && " and "}
        {t.no_shares !== "0" && `${formatShares(t.no_shares)} NO`} shares through Tenor.{" "}
        {e.decision
          ? `This market is decided for ${sideLabel(e.decision)}; your shares are on the losing side.`
          : !e.graduated
            ? "Advances open once the market leaves its launch phase and the outcome is decided."
            : "If the outcome is decided before the market resolves, you can take an advance here."}
      </Note>
    );
  }
  if (!e.graduated && !e.decision && !e.resolved) return <HoldForm marketId={marketId} />;
  return <Note>Only positions bought through Tenor's hold can be paid out early. You don't hold one on this market.</Note>;
}

function Note({ children }: { children: ReactNode }) {
  return (
    <p className="flex gap-2 rounded-xl bg-sunk px-3 py-2.5 text-sm text-muted">
      <Info size={18} className="shrink-0" aria-hidden="true" /> <span>{children}</span>
    </p>
  );
}

function HoldForm({ marketId }: { marketId: string }) {
  const [side, setSide] = useState<Side>("yes");
  const [amount, setAmount] = useState("10");
  const base = toBaseUnits(amount);
  const n = base ? Number(amount) : 0;
  const err = !amount ? null : !base ? "Enter a valid amount" : n < 1 || n > 1000 ? "Buy $1 to $1,000" : null;
  return (
    <div>
      <p className="text-sm text-muted">Buy through Tenor's hold to make this position eligible for early payout.</p>
      <div className="mt-3 grid grid-cols-2 gap-2" role="radiogroup" aria-label="Side">
        {(["yes", "no"] as const).map((s) => (
          <button
            key={s}
            role="radio"
            aria-checked={side === s}
            onClick={() => setSide(s)}
            className={`h-11 rounded-full border text-[15px] font-semibold ${side === s ? (s === "yes" ? "border-yes bg-yes text-white" : "border-no bg-no text-white") : "border-line bg-surface"}`}
          >
            {sideLabel(s)}
          </button>
        ))}
      </div>
      <div className="mt-3">
        <AmountInput label="Amount" value={amount} onChange={setAmount} min={1} max={1000} error={err} />
      </div>
      <Action
        marketId={marketId}
        label={`Buy ${sideLabel(side)} via Tenor`}
        disabled={!base || !!err}
        build={() => api.earlyHold(marketId, { side, amount_usdc: base!, slippage_bps: 150 })}
        done="Bought. Your shares are held for you and eligible for early payout."
      />
    </div>
  );
}

function Action({ marketId, label, build, done: doneText, disabled }: { marketId: string; label: string; build: () => Promise<EarlyBuildResponse>; done: string; disabled?: boolean }) {
  const { ensureSession } = useSession();
  const qc = useQueryClient();
  const { flow, tx, done } = useEarlyTx(async () => {
    await ensureSession();
    return build();
  });
  useEffect(() => {
    if (done) qc.invalidateQueries({ queryKey: ["early", marketId] });
  }, [done, qc, marketId]);

  return (
    <>
      {tx && done ? (
        <div className="mt-3 rounded-2xl border border-line p-4 text-center" aria-live="polite">
          {tx.status === "confirmed" ? <CheckCircle size={28} weight="fill" className="mx-auto text-yes" /> : <XCircle size={28} weight="fill" className="mx-auto text-no" />}
          <p className="mt-2 font-medium">{tx.status === "confirmed" ? doneText : `Transaction failed${tx.error_code ? ` (${tx.error_code})` : ""}. Nothing moved.`}</p>
          <Button variant="secondary" className="mt-3 w-full" onClick={() => flow.reset()}>OK</Button>
        </div>
      ) : tx ? (
        <p className="mt-3 flex items-center justify-center gap-2 text-sm text-muted" aria-live="polite"><Spinner /> Confirming…</p>
      ) : (
        <>
          {flow.error && <p role="alert" className="mt-3 rounded-xl bg-no-soft px-3 py-2.5 text-sm text-no">{flow.error}</p>}
          <Button size="lg" className="mt-3 w-full" onClick={flow.start} loading={flow.phase === "building"} disabled={disabled}>
            {label}
          </Button>
        </>
      )}
      <SignReview
        open={flow.phase === "review" || flow.phase === "signing"}
        onClose={flow.cancel}
        onSign={flow.sign}
        summary={flow.built?.summary ?? null}
        expiresAt={null}
        txCount={flow.built?.transactions.length ?? 1}
        signing={flow.phase === "signing"}
        title={label}
        error={flow.error}
      />
    </>
  );
}

/** Admin: mark a market decided / clear it, or create the pool. */
export function AdminEarlyButton({ label, build }: { label: string; build: () => Promise<EarlyBuildResponse> }) {
  const { flow, tx, done } = useEarlyTx(build);
  if (tx) return <Badge tone={!done ? "warn" : tx.status === "confirmed" ? "yes" : "no"}>{!done ? `${label}…` : tx.status === "confirmed" ? `${label}: done` : `${label}: failed`}</Badge>;
  return (
    <>
      <Button size="sm" variant="secondary" onClick={flow.start} loading={flow.phase === "building"} title={flow.error ?? undefined}>
        {label}
      </Button>
      {flow.error && flow.phase === "idle" && <span role="alert" className="text-xs text-no">{flow.error}</span>}
      <SignReview
        open={flow.phase === "review" || flow.phase === "signing"}
        onClose={flow.cancel}
        onSign={flow.sign}
        summary={flow.built?.summary ?? null}
        expiresAt={null}
        txCount={flow.built?.transactions.length ?? 1}
        signing={flow.phase === "signing"}
        title={label}
        error={flow.error}
      />
    </>
  );
}

import { useEffect, useState } from "react";
import { Link, useParams } from "react-router";
import { ArrowLeft, CheckCircle, Copy, Users, XCircle } from "@phosphor-icons/react";
import { useQueryClient } from "@tanstack/react-query";
import { api } from "@/api/endpoints";
import { usePool } from "@/api/queries";
import { Button, Spinner } from "@/components/ui/Button";
import { Badge, Card, ErrorState, SideBadge, Skeleton } from "@/components/ui/primitives";
import { useVaultTx } from "@/features/vault/useVaultTx";
import { AmountInput } from "@/features/trade/AmountInput";
import { SignReview } from "@/features/trade/SignReview";
import { QuoteRow } from "@/features/trade/QuoteRows";
import { useSession } from "@/wallet/session";
import { useTenorWallet } from "@/wallet/useTenorWallet";
import { formatShares, formatUsdc, toBaseUnits } from "@/lib/money";

export default function PoolPage() {
  const { slug = "" } = useParams();
  const q = usePool(slug);
  const wallet = useTenorWallet();
  const [copied, setCopied] = useState(false);
  if (q.isError) return <ErrorState error={q.error} onRetry={() => q.refetch()} />;
  if (q.isLoading || !q.data) return <Skeleton className="h-[28rem]" />;
  const { pool, description } = q.data;
  const share = async () => {
    try {
      await navigator.clipboard.writeText(window.location.href);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 2000);
    } catch { /* clipboard can be unavailable in non-secure contexts */ }
  };
  const status = pool.status === "live" ? "Open for contributions" : pool.status === "settled" ? "Ready to redeem" : pool.status === "closed" ? "Closed · awaiting resolution" : "Launching";

  return (
    <div className="mx-auto max-w-4xl">
      <Link to="/markets" className="inline-flex items-center gap-1.5 text-sm text-muted hover:text-ink"><ArrowLeft size={16} /> Markets</Link>
      <div className="mt-5 grid gap-6 lg:grid-cols-[1fr_360px]">
        <div className="space-y-5">
          <Card className="p-6 sm:p-8">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="flex items-center gap-2"><Users size={19} /><span className="label-mono text-muted">Shared pool</span></div>
              <Badge tone={pool.status === "live" ? "yes" : pool.status === "settled" ? "accent" : "warn"}>{status}</Badge>
            </div>
            <h1 className="mt-6 text-3xl font-semibold tracking-tight sm:text-4xl">{pool.title}</h1>
            <p className="mt-4"><SideBadge side={pool.side} /> <Link className="ml-2 font-medium underline underline-offset-4" to={`/markets/${encodeURIComponent(pool.market_id)}`}>{pool.market_title}</Link></p>
            <p className="mt-4 text-sm leading-relaxed text-muted">{description}</p>
            <p className="mt-5 text-xs text-muted">Created by <span className="font-mono">{pool.creator_wallet.slice(0, 4)}…{pool.creator_wallet.slice(-4)}</span>. Anyone with this link can contribute. Pool shares can be transferred.</p>
            <Button variant="secondary" className="mt-5" onClick={share}><Copy size={16} /> {copied ? "Link copied" : "Copy pool link"}</Button>
            {pool.status === "live" && wallet.address === pool.creator_wallet && <ClosePoolButton slug={pool.slug} />}
            {q.data.nav_usdc && <dl className="mt-6 grid grid-cols-3 gap-3 rounded-2xl bg-sunk p-4 text-sm">
              <QuoteRow label="Pool value" value={formatUsdc(q.data.nav_usdc)} />
              <QuoteRow label="Share supply" value={formatShares(q.data.supply)} />
              <QuoteRow label="Value / share" value={q.data.nav_per_token ? `$${Number(q.data.nav_per_token).toFixed(4)}` : "–"} />
            </dl>}
          </Card>
          <Card className="p-5 text-sm text-muted">
            <h2 className="font-semibold text-ink">How the pool works</h2>
            <p className="mt-2">Contributions buy this one position through Panta. Your wallet receives pool shares in proportion to the value you add. When the market resolves, the vault claims any winnings and share holders can redeem their portion for USDC from Portfolio.</p>
            <p className="mt-2">Panta positions cannot be sold before resolution. Only contribute money you are comfortable leaving in the pool until then.</p>
          </Card>
        </div>
        {pool.status === "settled" ? <PoolRedeemPanel poolId={pool.id} /> : <PoolDepositPanel poolId={pool.id} status={pool.status} />}
      </div>
    </div>
  );
}

function PoolRedeemPanel({ poolId }: { poolId: string }) {
  const wallet = useTenorWallet();
  const { ensureSession } = useSession();
  const qc = useQueryClient();
  const [tokens, setTokens] = useState("");
  const base = toBaseUnits(tokens);
  const amountErr = !tokens ? null : !base ? "Enter a positive share amount" : null;
  const { flow, tx, done } = useVaultTx(async () => {
    await ensureSession();
    return api.vaultRedeem(poolId, { tokens: base! });
  });
  useEffect(() => {
    if (done) {
      qc.invalidateQueries({ queryKey: ["portfolio"] });
      qc.invalidateQueries({ queryKey: ["pool"] });
    }
  }, [done, qc]);
  return <Card className="h-fit p-5 sm:p-6">
    <h2 className="text-lg font-semibold">Redeem your pool shares</h2>
    <p className="mt-1 text-sm text-muted">Enter the number of shares in your wallet. This also works for shares transferred to you.</p>
    {tx && done ? <div className="mt-4 rounded-2xl bg-sunk p-4 text-center">
      {tx.status === "confirmed" ? <CheckCircle size={25} weight="fill" className="mx-auto text-yes" /> : <XCircle size={25} weight="fill" className="mx-auto text-no" />}
      <p className="mt-2 text-sm font-medium">{tx.status === "confirmed" ? "Shares redeemed for USDC." : `Redemption failed${tx.error_code ? ` (${tx.error_code})` : ""}`}</p>
    </div> : <>
      <label className="mt-5 block text-sm font-medium" htmlFor="pool-shares">Shares to redeem</label>
      <input id="pool-shares" inputMode="decimal" value={tokens} onChange={(e) => setTokens(e.target.value.replace(/[^\d.]/g, "").replace(/(\..*)\./g, "$1"))} className="mt-2 h-12 w-full rounded-xl border border-line bg-surface px-3 num" />
      {amountErr && <p className="mt-2 text-xs text-no">{amountErr}</p>}
      {flow.error && <p role="alert" className="mt-2 text-sm text-no">{flow.error}</p>}
      {!wallet.address ? <Button className="mt-4 w-full" onClick={wallet.openModal}>Connect wallet</Button> : <Button className="mt-4 w-full" onClick={flow.start} loading={flow.phase === "building"} disabled={!base || !!amountErr || flow.phase !== "idle" || (!!tx && !done)}>Review redemption</Button>}
    </>}
    <SignReview open={flow.phase === "review" || flow.phase === "signing"} onClose={flow.cancel} onSign={flow.sign} summary={flow.built?.summary ?? null} expiresAt={null} txCount={flow.built?.transactions.length ?? 1} signing={flow.phase === "signing"} title="Redeem pool shares" error={flow.error} />
  </Card>;
}

function ClosePoolButton({ slug }: { slug: string }) {
  const { ensureSession } = useSession();
  const qc = useQueryClient();
  const { flow, tx, done } = useVaultTx(async () => {
    await ensureSession();
    return api.closePool(slug);
  });
  useEffect(() => {
    if (done && tx?.status === "confirmed") qc.invalidateQueries({ queryKey: ["pool", slug] });
  }, [done, tx?.status, qc, slug]);
  return <div className="mt-4">
    {flow.error && <p className="mb-2 text-sm text-no" role="alert">{flow.error}</p>}
    {tx?.status === "confirmed" ? <p className="text-sm text-muted">Contributions closed.</p> : <Button variant="secondary" size="sm" onClick={flow.start} loading={flow.phase === "building"} disabled={flow.phase !== "idle" || (!!tx && !done)}>Close contributions</Button>}
    <SignReview open={flow.phase === "review" || flow.phase === "signing"} onClose={flow.cancel} onSign={flow.sign} summary={flow.built?.summary ?? null} expiresAt={null} txCount={flow.built?.transactions.length ?? 1} signing={flow.phase === "signing"} title="Close pool contributions" error={flow.error} />
  </div>;
}

function PoolDepositPanel({ poolId, status }: { poolId: string; status: string }) {
  const wallet = useTenorWallet();
  const { ensureSession } = useSession();
  const qc = useQueryClient();
  const [amount, setAmount] = useState("25");
  const [built, setBuilt] = useState<import("@/api/types").VaultBuildResponse | null>(null);
  const base = toBaseUnits(amount);
  const n = base ? Number(amount) : 0;
  const amountErr = !amount ? null : !base ? "Enter a valid amount" : n < 1 || n > 1000 ? "Contribute $1 to $1,000" : null;
  const { flow, tx, done } = useVaultTx(async () => {
    await ensureSession();
    return api.vaultDeposit(poolId, { amount_usdc: base!, slippage_bps: 150 });
  }, setBuilt);
  useEffect(() => {
    if (done) {
      qc.invalidateQueries({ queryKey: ["portfolio"] });
      qc.invalidateQueries({ queryKey: ["pool"] });
    }
  }, [done, qc]);

  return <Card className="h-fit p-5 sm:p-6">
    <h2 className="text-lg font-semibold">Chip in</h2>
    <p className="mt-1 text-sm text-muted">Receive transferable pool shares for your contribution.</p>
    {status === "live" ? <>
      <div className="mt-5"><AmountInput label="USDC contribution" value={amount} onChange={setAmount} min={1} max={1000} error={amountErr} /></div>
      {tx && done ? <div className="mt-4 rounded-2xl bg-sunk p-4 text-center" aria-live="polite">
        {tx.status === "confirmed" ? <CheckCircle size={25} weight="fill" className="mx-auto text-yes" /> : <XCircle size={25} weight="fill" className="mx-auto text-no" />}
        <p className="mt-2 text-sm font-medium">{tx.status === "confirmed" ? `Contribution confirmed · ${formatShares(tx.tokens)} shares` : `Contribution failed${tx.error_code ? ` (${tx.error_code})` : ""}`}</p>
        <Button variant="secondary" className="mt-3 w-full" onClick={() => { flow.reset(); setBuilt(null); }}>Contribute again</Button>
      </div> : tx ? <p className="mt-5 flex items-center justify-center gap-2 text-sm text-muted"><Spinner /> Confirming contribution…</p> : <>
        {flow.error && <p role="alert" className="mt-3 text-sm text-no">{flow.error}</p>}
        {!wallet.address ? <Button className="mt-4 w-full" onClick={wallet.openModal}>Connect wallet</Button> : <Button className="mt-4 w-full" onClick={flow.start} loading={flow.phase === "building"} disabled={!base || !!amountErr || flow.phase !== "idle" || (!!tx && !done)}>Review contribution</Button>}
      </>}
    </> : <p className="mt-4 rounded-xl bg-sunk p-3 text-sm text-muted">{status === "settled" ? "The market resolved. Redeem your pool shares from Portfolio." : status === "closed" ? "Contributions are closed until the market resolves." : "The creator is setting up the pool vault."}</p>}
    <SignReview open={flow.phase === "review" || flow.phase === "signing"} onClose={flow.cancel} onSign={flow.sign} summary={flow.built?.summary ?? null} expiresAt={null} txCount={flow.built?.transactions.length ?? 1} signing={flow.phase === "signing"} title="Review pool contribution" error={flow.error} extra={built && <dl className="rounded-2xl border border-line px-4 py-2"><QuoteRow strong label="Estimated shares" value={formatShares(built.expected_tokens)} /><QuoteRow label="Minimum or transaction reverts" value={formatShares(built.min_tokens_out)} /></dl>} />
  </Card>;
}

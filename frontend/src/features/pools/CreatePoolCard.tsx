import { useEffect, useState } from "react";
import { useNavigate } from "react-router";
import { Users } from "@phosphor-icons/react";
import type { MarketDetail, Side } from "@/api/types";
import { api } from "@/api/endpoints";
import { Button } from "@/components/ui/Button";
import { Card, SideBadge } from "@/components/ui/primitives";
import { SignReview } from "@/features/trade/SignReview";
import { useSession } from "@/wallet/session";
import { useTenorWallet } from "@/wallet/useTenorWallet";
import { useVaultTx } from "@/features/vault/useVaultTx";

export function CreatePoolCard({ market }: { market: MarketDetail }) {
  const wallet = useTenorWallet();
  const navigate = useNavigate();
  const [slug, setSlug] = useState<string | null>(null);
  const [title, setTitle] = useState(`${market.title.slice(0, 58)} pool`);
  const [side, setSide] = useState<Side>("yes");
  const { ensureSession } = useSession();
  const { flow, tx, done } = useVaultTx(async () => {
    await ensureSession();
    const result = await api.createPool({ title, market_id: market.id, side });
    setSlug(result.slug);
    return result.build;
  });

  useEffect(() => {
    if (done && tx?.status === "confirmed" && slug) navigate(`/pools/${slug}`);
  }, [done, tx?.status, slug, navigate]);

  if (market.phase !== "primary" || market.stale) return null;
  return <Card className="p-5 sm:p-6">
    <div className="flex items-center gap-2 text-lg font-semibold"><Users size={20} /> Pool this position</div>
    <p className="mt-1 text-sm text-muted">Create a shared on-chain position and send the link to friends. Contributions buy one position; each contributor receives pool shares.</p>
    <label className="mt-4 block text-sm font-medium" htmlFor="pool-title">Pool name</label>
    <input id="pool-title" value={title} maxLength={80} onChange={(e) => setTitle(e.target.value)} className="mt-1 h-11 w-full rounded-xl border border-line bg-surface px-3 text-sm" />
    <div className="mt-3 grid grid-cols-2 gap-2">
      {(["yes", "no"] as const).map((s) => <button key={s} aria-pressed={side === s} onClick={() => setSide(s)} className={`h-11 rounded-full border font-medium ${side === s ? s === "yes" ? "border-yes bg-yes text-white" : "border-no bg-no text-white" : "border-line bg-surface"}`}><SideBadge side={s} /></button>)}
    </div>
    {flow.error && <p className="mt-3 text-sm text-no" role="alert">{flow.error}</p>}
    {tx && !done && <p className="mt-3 text-sm text-muted">Confirming pool creation…</p>}
    {tx && done && tx.status !== "confirmed" && <p className="mt-3 text-sm text-no">Pool creation failed{tx.error_code ? ` (${tx.error_code})` : ""}. No pool was created on chain.</p>}
    {!wallet.address ? <Button className="mt-4 w-full" onClick={wallet.openModal}>Connect wallet to create</Button> : <Button className="mt-4 w-full" onClick={flow.start} loading={flow.phase === "building"} disabled={!title.trim() || flow.phase !== "idle" || (!!tx && !done)}>Create {side.toUpperCase()} pool</Button>}
    {tx && done && tx.status !== "confirmed" && <Button variant="secondary" className="mt-2 w-full" onClick={() => { flow.reset(); setSlug(null); }}>Try again</Button>}
    <p className="mt-3 text-xs text-muted">You pay the vault account rent in SOL. Anyone with the link can join, and pool shares are transferable.</p>
    <SignReview open={flow.phase === "review" || flow.phase === "signing"} onClose={flow.cancel} onSign={flow.sign} summary={flow.built?.summary ?? null} expiresAt={null} txCount={flow.built?.transactions.length ?? 1} signing={flow.phase === "signing"} title="Create shared pool" signLabel="Create pool" error={flow.error} />
  </Card>;
}

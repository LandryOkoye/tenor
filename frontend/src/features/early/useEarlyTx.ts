import { useQuery } from "@tanstack/react-query";
import type { EarlyBuildResponse, EarlyTxView } from "@/api/types";
import { api } from "@/api/endpoints";
import { useSignFlow } from "@/features/trade/useSignFlow";

const DONE = ["confirmed", "failed"];

/** build → sign → `/v1/early/txs/{id}/submit` → poll while `submitted`. */
export function useEarlyTx(build: () => Promise<EarlyBuildResponse>) {
  const flow = useSignFlow<EarlyTxView>({
    build: async () => {
      const b = await build();
      return { id: b.tx_id, transactions: b.transactions, summary: b.summary, expires_at: null };
    },
    submit: (id, signed) => api.earlySubmit(id, { signed_txs: signed }),
  });
  const txId = flow.result?.tx_id;
  const tx = useQuery({
    queryKey: ["early-tx", txId],
    queryFn: () => api.earlyTx(txId!),
    enabled: !!txId,
    initialData: flow.result ?? undefined,
    refetchInterval: (q) => (q.state.data && DONE.includes(q.state.data.status) ? false : 2500),
  });
  return { flow, tx: tx.data ?? null, done: !!tx.data && DONE.includes(tx.data.status) };
}

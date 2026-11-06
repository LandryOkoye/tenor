import type { Side, VaultBuildResponse } from "./types";

export type CreatePoolRequest = { title: string; market_id: string; side: Side };
export type PoolCreateResponse = { slug: string; build: VaultBuildResponse };
export type PoolDetail = {
  pool: {
    id: string;
    slug: string;
    title: string;
    market_id: string;
    market_title: string;
    side: Side;
    status: string;
    creator_wallet: string;
    created_at: string;
  };
  description: string;
  mint: string;
  vault: string;
  nav_usdc: string | null;
  supply: string | null;
  nav_per_token: string | null;
};

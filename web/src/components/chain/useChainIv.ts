import { useEffect, useState } from "react";
import { getChainIv, type IvPoint } from "../../api";

export const UNDERLYINGS = [
  "NIFTY",
  "BANKNIFTY",
  "CRUDEOIL",
  "NATURALGAS",
  "GOLD",
  "GOLDM",
  "SILVER",
  "SILVERM",
] as const;
const POLL_MS = 10_000;

/** Poll the latest IV grid for an underlying. */
export function useChainIv(underlying: string): { points: IvPoint[]; stale: boolean } {
  const [points, setPoints] = useState<IvPoint[]>([]);
  const [stale, setStale] = useState(false);

  useEffect(() => {
    let cancelled = false;
    setPoints([]);
    const load = async () => {
      try {
        const p = await getChainIv(underlying);
        if (!cancelled) {
          setPoints(p);
          setStale(p.length === 0);
        }
      } catch {
        if (!cancelled) setStale(true);
      }
    };
    void load();
    const id = window.setInterval(load, POLL_MS);
    return () => {
      cancelled = true;
      window.clearInterval(id);
    };
  }, [underlying]);

  return { points, stale };
}

/** Mid IV in percent: average of whichever sides are present. */
export function midIvPct(p: IvPoint): number | null {
  const ivs = [p.iv_ce, p.iv_pe].filter((v): v is number => v != null);
  if (!ivs.length) return null;
  return (ivs.reduce((a, b) => a + b, 0) / ivs.length) * 100;
}

/** Linear interpolation of y at x over a sorted curve; null outside its range. */
export function interpAt(xs: number[], ys: number[], x: number): number | null {
  if (!xs.length || x < xs[0] || x > xs[xs.length - 1]) return null;
  const i = xs.findIndex((v) => v >= x);
  if (i < 0) return null;
  if (xs[i] === x || i === 0) return ys[i];
  const w = (x - xs[i - 1]) / (xs[i] - xs[i - 1]);
  return ys[i - 1] * (1 - w) + ys[i] * w;
}

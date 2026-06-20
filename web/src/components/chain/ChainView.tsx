import { useCallback, useEffect, useMemo, useState, type ReactNode } from "react";
import { getChain, type ChainResponse, type ChainSide } from "../../api";
import { UnderlyingBar } from "./UnderlyingBar";

const POLL_MS = 10_000;

const fmt = (v: number | null | undefined, dp: number): string =>
  v == null ? "–" : v.toFixed(dp);

/** One side (CE or PE) of a chain row. Calls render mirrored (LTP innermost). */
function SideCells({
  side,
  maxOiLots,
  itm,
  mirror,
}: {
  side: ChainSide;
  maxOiLots: number;
  itm: boolean;
  mirror: boolean;
}) {
  const chg = side.ltp_change_pct;
  const oiPct = side.oi_lots && maxOiLots > 0 ? Math.min(100, (side.oi_lots / maxOiLots) * 100) : 0;
  const cls = itm ? "itm" : undefined;
  const cells: ReactNode[] = [
    <td key="oi" className={"ct-oi" + (itm ? " itm" : "")}>
      <div className={"ct-oibar" + (mirror ? " right" : "")} style={{ width: `${oiPct}%` }} />
      <span>{side.oi_lots != null ? Math.round(side.oi_lots).toLocaleString() : "–"}</span>
    </td>,
    <td key="vega" className={cls}>{fmt(side.vega, 1)}</td>,
    <td key="theta" className={cls}>{fmt(side.theta, 1)}</td>,
    <td key="gamma" className={cls}>{fmt(side.gamma, 4)}</td>,
    <td key="delta" className={cls}>{fmt(side.delta, 2)}</td>,
    <td key="iv" className={"ct-iv" + (itm ? " itm" : "")}>
      {side.iv != null ? (side.iv * 100).toFixed(1) : "–"}
    </td>,
    <td key="ltp" className={"ct-ltp" + (itm ? " itm" : "")}>
      <b>{fmt(side.ltp, 2)}</b>
      {chg != null && (
        <span className={"ct-chg " + (chg >= 0 ? "up" : "down")}>
          {chg >= 0 ? "+" : ""}
          {chg.toFixed(1)}%
        </span>
      )}
    </td>,
  ];
  // Natural order is OI → … → LTP (calls, left of strike). Puts mirror it so
  // LTP sits innermost on both sides.
  if (mirror) cells.reverse();
  return <>{cells}</>;
}

export default function ChainView() {
  const [underlying, setUnderlying] = useState("NIFTY");
  const [expiry, setExpiry] = useState<string | undefined>(undefined);
  const [data, setData] = useState<ChainResponse | null>(null);
  const [error, setError] = useState<string | null>(null);

  const changeUnderlying = useCallback((u: string) => {
    setExpiry(undefined); // back to front expiry
    setData(null);
    setUnderlying(u);
  }, []);

  useEffect(() => {
    let cancelled = false;
    const load = async () => {
      try {
        const d = await getChain(underlying, expiry);
        if (!cancelled) {
          setData(d);
          setError(null);
        }
      } catch (e) {
        if (!cancelled) setError(String(e));
      }
    };
    void load();
    const id = window.setInterval(load, POLL_MS);
    return () => {
      cancelled = true;
      window.clearInterval(id);
    };
  }, [underlying, expiry]);

  const maxOi = useMemo(() => {
    if (!data) return { ce: 0, pe: 0 };
    return {
      ce: Math.max(0, ...data.rows.map((r) => r.ce.oi_lots ?? 0)),
      pe: Math.max(0, ...data.rows.map((r) => r.pe.oi_lots ?? 0)),
    };
  }, [data]);

  return (
    <div className="chain-view">
      <UnderlyingBar
        title="Option Chain"
        value={underlying}
        onChange={changeUnderlying}
        note={error ? "no recent chain snapshots for this underlying" : undefined}
      >
        {data && (
          <span className="chain-toggle">
            {data.expiries.map((e) => (
              <button
                key={e.expiry}
                className={"chain-btn" + (data.expiry === e.expiry ? " active" : "")}
                onClick={() => setExpiry(e.expiry)}
              >
                {e.expiry.slice(5)} ({Math.round(e.dte)}d)
              </button>
            ))}
          </span>
        )}
      </UnderlyingBar>

      {data && (
        <div className="ct-header">
          <span>
            Fut/Fwd <b>{data.forward.toFixed(1)}</b>
          </span>
          <span>
            Spot <b>{data.spot.toFixed(1)}</b>
          </span>
          {data.india_vix != null && (
            <span>
              INDIA VIX <b>{data.india_vix.toFixed(2)}</b>
            </span>
          )}
          <span>
            ATM <b>{data.atm_strike ?? "–"}</b>
          </span>
          <span>
            DTE <b>{data.dte.toFixed(1)}</b>
          </span>
          {data.lot_size != null && (
            <span>
              Lot <b>{data.lot_size}</b>
            </span>
          )}
        </div>
      )}

      <div className="ct-scroll">
        <table className="chain-table">
          <thead>
            <tr className="ct-group">
              <th colSpan={7} className="ct-calls">
                CALLS
              </th>
              <th className="ct-strike">STRIKE</th>
              <th colSpan={7} className="ct-puts">
                PUTS
              </th>
            </tr>
            <tr>
              <th>OI (lots)</th>
              <th>Vega</th>
              <th>θ</th>
              <th>Γ</th>
              <th>Δ</th>
              <th>IV%</th>
              <th>LTP</th>
              <th className="ct-strike"></th>
              <th>LTP</th>
              <th>IV%</th>
              <th>Δ</th>
              <th>Γ</th>
              <th>θ</th>
              <th>Vega</th>
              <th>OI (lots)</th>
            </tr>
          </thead>
          <tbody>
            {data?.rows.map((r) => {
              const isAtm = data.atm_strike != null && r.strike === data.atm_strike;
              const ceItm = r.strike < data.forward;
              const peItm = r.strike > data.forward;
              return (
                <tr key={r.strike} className={isAtm ? "ct-atm" : ""}>
                  <SideCells side={r.ce} maxOiLots={maxOi.ce} itm={ceItm} mirror={false} />
                  <td className={"ct-strike" + (isAtm ? " atm" : "")}>{r.strike}</td>
                  <SideCells side={r.pe} maxOiLots={maxOi.pe} itm={peItm} mirror={true} />
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
    </div>
  );
}

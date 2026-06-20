import { useCallback, useEffect, useMemo, useState } from "react";
import { EChart } from "./EChart";
import { UnderlyingBar } from "./UnderlyingBar";
import { interpAt, midIvPct, useChainIv } from "./useChainIv";

const PALETTE = ["#ff8833", "#3d71d9", "#6ccf8e", "#c678dd"];
const WINGS = [1, 2] as const; // ±wing width in log-moneyness %

export default function ConvexityView() {
  const [underlying, setUnderlying] = useState("NIFTY");
  const [wing, setWing] = useState<number>(1);
  const [legendSel, setLegendSel] = useState<Record<string, boolean>>({});
  const onLegendSelect = useCallback((sel: Record<string, boolean>) => setLegendSel(sel), []);
  const changeUnderlying = useCallback((u: string) => {
    setLegendSel({});
    setUnderlying(u);
  }, []);
  const { points, stale } = useChainIv(underlying);

  // Default: only the front expiry on (overlapping fly curves get noisy).
  // Runs when the legend map is empty (fresh view / underlying switch); any
  // user toggle afterwards yields a full map, so this never fights the user.
  useEffect(() => {
    if (Object.keys(legendSel).length || !points.length) return;
    const sel: Record<string, boolean> = {};
    let first = true;
    for (const p of points) {
      const name = `${p.expiry} (${Math.round(p.dte)}d)`;
      if (!(name in sel)) {
        sel[name] = first;
        first = false;
      }
    }
    setLegendSel(sel);
  }, [points, legendSel]);

  const option = useMemo(() => {
    // Smile convexity as a centered butterfly in vol points:
    //   fly(m) = (IV(m−w) + IV(m+w))/2 − IV(m)
    // on the log-moneyness grid (wings interpolated). Positive = convex smile.
    const byExpiry = new Map<string, { m: number; iv: number; strike: number }[]>();
    for (const p of points) {
      const iv = midIvPct(p);
      if (iv == null || p.forward <= 0) continue;
      const arr = byExpiry.get(p.expiry) ?? [];
      arr.push({ m: Math.log(p.strike / p.forward) * 100, iv, strike: p.strike });
      byExpiry.set(p.expiry, arr);
    }

    const names: string[] = [];
    const series: object[] = [...byExpiry.entries()].map(([expiry, pts], i) => {
      const name = `${expiry} (${Math.round(points.find((p) => p.expiry === expiry)?.dte ?? 0)}d)`;
      names.push(name);
      const sorted = pts.sort((a, b) => a.m - b.m);
      const xs = sorted.map((p) => p.m);
      const ys = sorted.map((p) => p.iv);
      const data: [number, number, number][] = [];
      for (const p of sorted) {
        const lo = interpAt(xs, ys, p.m - wing);
        const hi = interpAt(xs, ys, p.m + wing);
        if (lo == null || hi == null) continue;
        const fly = (lo + hi) / 2 - p.iv;
        data.push([+p.m.toFixed(3), +fly.toFixed(3), p.strike]);
      }
      return {
        name,
        type: "line" as const,
        smooth: true,
        symbolSize: 5,
        lineStyle: { width: 2 },
        color: PALETTE[i % PALETTE.length],
        data,
      };
    });
    // ATM + zero reference lines on a legend-proof series.
    series.push({
      name: "__ref",
      type: "line" as const,
      data: [],
      silent: true,
      markLine: {
        symbol: "none",
        lineStyle: { color: "#8e8e9b", type: "dashed" as const },
        label: { color: "#8e8e9b" },
        data: [
          { xAxis: 0, label: { formatter: "ATM (F)" } },
          { yAxis: 0, label: { formatter: "flat" } },
        ],
      },
    });

    return {
      backgroundColor: "transparent",
      animation: false,
      textStyle: { fontFamily: "Inter, sans-serif" },
      tooltip: {
        trigger: "axis",
        backgroundColor: "#22252b",
        borderColor: "#3a3f48",
        textStyle: { color: "#ccccdc" },
        formatter: (params: unknown) => {
          const list = params as { seriesName: string; value: number[]; marker: string }[];
          return list
            .filter((p) => p.seriesName !== "__ref" && Array.isArray(p.value))
            .map(
              (p) =>
                `${p.marker} ${p.seriesName}&nbsp;&nbsp;<b>${p.value[1] >= 0 ? "+" : ""}${p.value[1].toFixed(2)} vol</b> @ ${p.value[2]}`,
            )
            .join("<br/>");
        },
      },
      legend: { data: names, textStyle: { color: "#ccccdc" }, top: 8, selected: legendSel },
      grid: { left: 56, right: 24, top: 48, bottom: 44 },
      xAxis: {
        type: "value",
        name: "log-moneyness ln(K/F) ×100",
        nameLocation: "middle",
        nameGap: 28,
        nameTextStyle: { color: "#8e8e9b" },
        scale: true,
        axisLabel: { color: "#8e8e9b", formatter: "{value}%" },
        splitLine: { lineStyle: { color: "#2c3235" } },
      },
      yAxis: {
        type: "value",
        name: `fly ±${wing}% (vol pts)`,
        nameLocation: "middle",
        nameRotate: 90,
        nameGap: 40,
        nameTextStyle: { color: "#8e8e9b" },
        scale: true,
        axisLabel: { color: "#8e8e9b" },
        splitLine: { lineStyle: { color: "#2c3235" } },
      },
      series,
    };
  }, [points, legendSel, wing]);

  return (
    <div className="chain-view">
      <UnderlyingBar
        title="Smile Convexity"
        value={underlying}
        onChange={changeUnderlying}
        note={stale ? "no recent chain snapshots — engine running & market data needed" : undefined}
      >
        <span className="chain-toggle">
          {WINGS.map((w) => (
            <button
              key={w}
              className={"chain-btn" + (wing === w ? " active" : "")}
              onClick={() => setWing(w)}
            >
              ±{w}%
            </button>
          ))}
        </span>
      </UnderlyingBar>
      <EChart option={option} onLegendSelect={onLegendSelect} />
    </div>
  );
}

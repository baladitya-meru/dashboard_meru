import { useCallback, useEffect, useMemo, useState } from "react";
import { EChart } from "./EChart";
import { UnderlyingBar } from "./UnderlyingBar";
import { midIvPct, useChainIv } from "./useChainIv";

const PALETTE = ["#ff8833", "#3d71d9", "#6ccf8e", "#c678dd"];

type MoneynessScale = "pct" | "log";

export default function SkewView() {
  const [underlying, setUnderlying] = useState("NIFTY");
  const [scale, setScale] = useState<MoneynessScale>("log");
  // Legend (expiry) on/off state — kept here so the 10s data refresh, which
  // rebuilds the chart options, doesn't reset the user's selection.
  const [legendSel, setLegendSel] = useState<Record<string, boolean>>({});
  const onLegendSelect = useCallback((sel: Record<string, boolean>) => setLegendSel(sel), []);
  const changeUnderlying = useCallback((u: string) => {
    setLegendSel({});
    setUnderlying(u);
  }, []);
  const { points, stale } = useChainIv(underlying);

  // Default: only the front expiry on; the rest are a legend click away.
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
    // X axis is moneyness vs each expiry's own forward, aligning ATM across
    // expiries; raw strikes stay in the tooltip. Two scales:
    //   pct: (K/F − 1)·100   log: ln(K/F)·100 (symmetric up/down moves)
    const byExpiry = new Map<string, { m: number; iv: number; strike: number }[]>();
    for (const p of points) {
      const iv = midIvPct(p);
      if (iv == null || p.forward <= 0) continue;
      const ratio = p.strike / p.forward;
      const m = (scale === "log" ? Math.log(ratio) : ratio - 1) * 100;
      const arr = byExpiry.get(p.expiry) ?? [];
      arr.push({ m, iv, strike: p.strike });
      byExpiry.set(p.expiry, arr);
    }
    const names: string[] = [];
    const series: object[] = [...byExpiry.entries()].map(([expiry, pts], i) => {
      const name = `${expiry} (${Math.round(points.find((p) => p.expiry === expiry)?.dte ?? 0)}d)`;
      names.push(name);
      return {
        name,
        type: "line" as const,
        smooth: true,
        symbolSize: 5,
        lineStyle: { width: 2 },
        color: PALETTE[i % PALETTE.length],
        // [moneyness%, IV%, strike] — strike rides along for the tooltip.
        data: pts.sort((a, b) => a.m - b.m).map((p) => [+p.m.toFixed(3), +p.iv.toFixed(2), p.strike]),
      };
    });
    // ATM marker as its own series, so legend toggles can't hide it.
    series.push({
      name: "__atm",
      type: "line" as const,
      data: [],
      silent: true,
      markLine: {
        symbol: "none",
        lineStyle: { color: "#8e8e9b", type: "dashed" as const },
        label: { color: "#8e8e9b", formatter: "ATM (F)" },
        data: [{ xAxis: 0 }],
      },
    });

    return {
      backgroundColor: "transparent",
      // Live data: update in place, no re-entry animation on each poll.
      animation: false,
      textStyle: { fontFamily: "Inter, sans-serif" },
      tooltip: {
        trigger: "axis",
        backgroundColor: "#22252b",
        borderColor: "#3a3f48",
        textStyle: { color: "#ccccdc" },
        formatter: (params: unknown) => {
          const list = params as { seriesName: string; value: number[]; marker: string }[];
          const rows = list
            .filter((p) => p.seriesName !== "__atm" && Array.isArray(p.value))
            .map(
              (p) =>
                `${p.marker} ${p.seriesName}&nbsp;&nbsp;<b>${p.value[1]}%</b> @ ${p.value[2]} (${
                  p.value[0] > 0 ? "+" : ""
                }${p.value[0].toFixed(1)}%)`,
            );
          return rows.join("<br/>");
        },
      },
      legend: { data: names, textStyle: { color: "#ccccdc" }, top: 8, selected: legendSel },
      grid: { left: 56, right: 24, top: 48, bottom: 44 },
      xAxis: {
        type: "value",
        name: scale === "log" ? "log-moneyness ln(K/F) ×100" : "moneyness (K/F − 1)",
        nameLocation: "middle",
        nameGap: 28,
        nameTextStyle: { color: "#8e8e9b" },
        scale: true,
        axisLabel: { color: "#8e8e9b", formatter: "{value}%" },
        splitLine: { lineStyle: { color: "#2c3235" } },
      },
      yAxis: {
        type: "value",
        // Rotated onto the axis; the default end-of-axis spot collides with
        // the legend / ATM label band at the top of the chart.
        name: "IV %",
        nameLocation: "middle",
        nameRotate: 90,
        nameGap: 36,
        nameTextStyle: { color: "#8e8e9b" },
        scale: true,
        axisLabel: { color: "#8e8e9b" },
        splitLine: { lineStyle: { color: "#2c3235" } },
      },
      series,
    };
  }, [points, legendSel, scale]);

  return (
    <div className="chain-view">
      <UnderlyingBar
        title="IV Skew"
        value={underlying}
        onChange={changeUnderlying}
        note={stale ? "no recent chain snapshots — engine running & market data needed" : undefined}
      >
        <span className="chain-toggle">
          {(["pct", "log"] as const).map((s) => (
            <button
              key={s}
              className={"chain-btn" + (scale === s ? " active" : "")}
              onClick={() => setScale(s)}
            >
              {s === "pct" ? "%" : "log"}
            </button>
          ))}
        </span>
      </UnderlyingBar>
      <EChart option={option} onLegendSelect={onLegendSelect} />
    </div>
  );
}

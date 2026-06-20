import { useMemo, useState } from "react";
import "echarts-gl"; // registers the 3D series/axes
import { EChart } from "./EChart";
import { UnderlyingBar } from "./UnderlyingBar";
import { interpAt, midIvPct, useChainIv } from "./useChainIv";

interface Curve {
  dte: number;
  strikes: number[]; // sorted
  ivs: number[];
}

export default function SurfaceView() {
  const [underlying, setUnderlying] = useState("NIFTY");
  const { points, stale } = useChainIv(underlying);

  const option = useMemo(() => {
    // One IV curve per expiry.
    const byExpiry = new Map<string, Curve>();
    for (const p of points) {
      const iv = midIvPct(p);
      if (iv == null) continue;
      const c = byExpiry.get(p.expiry) ?? { dte: p.dte, strikes: [], ivs: [] };
      c.strikes.push(p.strike);
      c.ivs.push(iv);
      byExpiry.set(p.expiry, c);
    }
    const curves = [...byExpiry.values()]
      .map((c) => {
        const order = c.strikes.map((_, i) => i).sort((a, b) => c.strikes[a] - c.strikes[b]);
        return {
          dte: c.dte,
          strikes: order.map((i) => c.strikes[i]),
          ivs: order.map((i) => c.ivs[i]),
        };
      })
      .sort((a, b) => a.dte - b.dte);

    // Common strike axis: the range covered by every expiry, on the union grid.
    const lo = Math.max(...curves.map((c) => c.strikes[0] ?? Infinity));
    const hi = Math.min(...curves.map((c) => c.strikes[c.strikes.length - 1] ?? -Infinity));
    const axis = [...new Set(curves.flatMap((c) => c.strikes))]
      .filter((k) => k >= lo && k <= hi)
      .sort((a, b) => a - b);

    const data: [number, number, number][] = [];
    for (const c of curves) {
      for (const k of axis) {
        const iv = interpAt(c.strikes, c.ivs, k);
        if (iv != null) data.push([k, +c.dte.toFixed(2), +iv.toFixed(2)]);
      }
    }
    const ivs = data.map((d) => d[2]);
    const [zmin, zmax] = ivs.length ? [Math.min(...ivs), Math.max(...ivs)] : [0, 1];

    return {
      backgroundColor: "transparent",
      // Live data: update in place, no re-entry animation on each poll.
      animation: false,
      textStyle: { fontFamily: "Inter, sans-serif" },
      tooltip: {},
      visualMap: {
        min: zmin,
        max: zmax,
        dimension: 2,
        inRange: {
          color: ["#3d71d9", "#6ccf8e", "#e5c07b", "#ff8833", "#f2495c"],
        },
        textStyle: { color: "#8e8e9b" },
        right: 16,
        top: "middle",
      },
      xAxis3D: { type: "value", name: "strike", min: "dataMin", max: "dataMax",
        axisLabel: { color: "#8e8e9b" }, nameTextStyle: { color: "#ccccdc" } },
      yAxis3D: { type: "value", name: "DTE", min: 0,
        axisLabel: { color: "#8e8e9b" }, nameTextStyle: { color: "#ccccdc" } },
      zAxis3D: { type: "value", name: "IV %",
        axisLabel: { color: "#8e8e9b" }, nameTextStyle: { color: "#ccccdc" } },
      grid3D: {
        boxWidth: 160,
        boxDepth: 90,
        axisLine: { lineStyle: { color: "#3a3f48" } },
        splitLine: { lineStyle: { color: "#2c3235" } },
        environment: "transparent",
        light: { main: { intensity: 1.1 }, ambient: { intensity: 0.4 } },
        viewControl: { autoRotate: false, distance: 240 },
      },
      series: [
        {
          type: "surface",
          wireframe: { show: true, lineStyle: { color: "rgba(0,0,0,0.25)" } },
          shading: "color",
          data,
        },
      ],
    };
  }, [points]);

  return (
    <div className="chain-view">
      <UnderlyingBar
        title="Vol Surface"
        value={underlying}
        onChange={setUnderlying}
        note={stale ? "no recent chain snapshots — engine running & market data needed" : undefined}
      />
      <EChart option={option} />
    </div>
  );
}

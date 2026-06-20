import { useEffect, useRef } from "react";
import * as echarts from "echarts";

// Generic ECharts host: init once, setOption on change, resize with container.
// Lives in the lazy-loaded chain chunk so echarts stays out of the main bundle.
export function EChart({
  option,
  onLegendSelect,
}: {
  option: echarts.EChartsCoreOption;
  /** Fired when the user toggles legend entries (full selected-map). */
  onLegendSelect?: (selected: Record<string, boolean>) => void;
}) {
  const elRef = useRef<HTMLDivElement>(null);
  const chartRef = useRef<echarts.ECharts | null>(null);

  useEffect(() => {
    if (!elRef.current) return;
    const chart = echarts.init(elRef.current);
    chartRef.current = chart;
    const ro = new ResizeObserver(() => chart.resize());
    ro.observe(elRef.current);
    return () => {
      ro.disconnect();
      chart.dispose();
      chartRef.current = null;
    };
  }, []);

  useEffect(() => {
    const chart = chartRef.current;
    if (!chart || !onLegendSelect) return;
    const handler = (p: unknown) =>
      onLegendSelect({ ...(p as { selected: Record<string, boolean> }).selected });
    chart.on("legendselectchanged", handler);
    return () => {
      chart.off("legendselectchanged", handler);
    };
  }, [onLegendSelect]);

  useEffect(() => {
    // Merge updates (keeps view state like 3D camera angle) but fully replace
    // the series list so removed expiries don't linger.
    chartRef.current?.setOption(option, { replaceMerge: ["series"] });
  }, [option]);

  return <div className="echart-host" ref={elRef} />;
}

import { lazy, Suspense, useCallback, useEffect, useRef, useState } from "react";
import { Sidebar, type NavItem, type NavSection } from "./components/Sidebar";
import { Watchlist } from "./components/Watchlist";
import { GrafanaEmbed } from "./components/GrafanaEmbed";
import { getWatchlist, liveSocket, type LiveTick, type WatchItem } from "./api";

// Heavy ECharts views load on demand (code-split chunks).
const SkewView = lazy(() => import("./components/chain/SkewView"));
const SurfaceView = lazy(() => import("./components/chain/SurfaceView"));
const ChainView = lazy(() => import("./components/chain/ChainView"));
const ConvexityView = lazy(() => import("./components/chain/ConvexityView"));
const ResearchView = lazy(() => import("./components/research/ResearchView"));

interface Selection {
  token: number;
  symbol: string;
}

// Two menu sections: MARKETS = market-wide analytics (any scrip/chain);
// BOOK = your own positions and their risk. Grafana-backed views carry a
// dashboard uid; Skew/Surface are native ECharts.
const SECTIONS: NavSection[] = [
  { id: "markets", label: "Markets" },
  { id: "book", label: "Book" },
  { id: "research", label: "Research" },
];
const NAV: NavItem[] = [
  { id: "spot", label: "Spot", icon: "∿", grafana: "m1-nifty-spot", section: "markets" },
  { id: "chain", label: "Chain", icon: "≣", section: "markets" },
  { id: "skew", label: "Skew", icon: "⌒", section: "markets" },
  { id: "convexity", label: "Convexity", icon: "⌣", section: "markets" },
  { id: "surface", label: "Surface", icon: "◮", section: "markets" },
  { id: "greeks", label: "Greeks", icon: "Σ", grafana: "m3-greeks", section: "book" },
  { id: "positions", label: "Positions", icon: "▦", grafana: "m2-positions", section: "book" },
  { id: "strategies", label: "Strategies", icon: "⚑", section: "research" },
  { id: "library", label: "Library", icon: "❖", section: "research" },
];

export default function App() {
  const [watch, setWatch] = useState<WatchItem[]>([]);
  const [selected, setSelected] = useState<Selection | null>(null);
  const [quotes, setQuotes] = useState<Record<number, LiveTick>>({});
  const [activeId, setActiveId] = useState("spot");
  const [collapsed, setCollapsed] = useState(false);
  const sock = useRef<ReturnType<typeof liveSocket> | null>(null);
  const selectedRef = useRef<Selection | null>(null);
  selectedRef.current = selected;

  const refreshWatch = useCallback(async () => {
    const items = await getWatchlist();
    setWatch(items);
    if (!selectedRef.current && items.length) {
      setSelected({ token: items[0].instrument_token, symbol: items[0].tradingsymbol });
    }
    return items;
  }, []);

  // Live tick socket — drives the watchlist LTP column.
  useEffect(() => {
    const s = liveSocket((tick) => setQuotes((q) => ({ ...q, [tick.token]: tick })));
    sock.current = s;
    return () => s.close();
  }, []);

  useEffect(() => {
    void refreshWatch();
  }, [refreshWatch]);

  useEffect(() => {
    sock.current?.setTokens(watch.map((w) => w.instrument_token));
  }, [watch]);

  const active = NAV.find((n) => n.id === activeId) ?? NAV[0];

  return (
    <div className="app">
      <Sidebar
        sections={SECTIONS}
        items={NAV}
        activeId={activeId}
        collapsed={collapsed}
        onToggle={() => setCollapsed((c) => !c)}
        onSelect={setActiveId}
      />
      <main className="content">
        {active.grafana ? (
          <GrafanaEmbed
            uid={active.grafana}
            instrument={active.id === "spot" ? selected?.token : undefined}
          />
        ) : (
          <Suspense fallback={<div className="empty">loading…</div>}>
            {active.id === "chain" ? (
              <ChainView />
            ) : active.id === "skew" ? (
              <SkewView />
            ) : active.id === "convexity" ? (
              <ConvexityView />
            ) : active.id === "surface" ? (
              <SurfaceView />
            ) : (
              <ResearchView kind={active.id === "strategies" ? "strategy" : "library"} />
            )}
          </Suspense>
        )}
      </main>
      <Watchlist
        items={watch}
        quotes={quotes}
        selected={selected?.token}
        onSelect={(it) => setSelected({ token: it.instrument_token, symbol: it.tradingsymbol })}
        onChanged={refreshWatch}
      />
    </div>
  );
}

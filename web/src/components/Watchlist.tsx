import { AddSymbol } from "./AddSymbol";
import { removeWatch, type LiveTick, type WatchItem } from "../api";

export function Watchlist({
  items,
  quotes,
  selected,
  onSelect,
  onChanged,
}: {
  items: WatchItem[];
  quotes: Record<number, LiveTick>;
  selected?: number;
  onSelect: (item: WatchItem) => void;
  onChanged: () => Promise<unknown>;
}) {
  return (
    <aside className="watchlist">
      <div className="panel-title">Watchlist</div>
      <AddSymbol onAdded={onChanged} />
      <div className="wl-head">
        <span>Symbol</span>
        <span>LTP</span>
      </div>
      <div className="wl-rows">
        {items.map((it) => {
          const ltp = quotes[it.instrument_token]?.ltp;
          return (
            <div
              key={it.instrument_token}
              className={"wl-row" + (selected === it.instrument_token ? " sel" : "")}
              onClick={() => onSelect(it)}
            >
              <span className="wl-sym">{it.tradingsymbol}</span>
              <span className="wl-ltp">{ltp != null ? ltp.toFixed(2) : "–"}</span>
              <button
                className="wl-del"
                title="remove"
                onClick={async (e) => {
                  e.stopPropagation();
                  await removeWatch(it.tradingsymbol);
                  await onChanged();
                }}
              >
                ×
              </button>
            </div>
          );
        })}
        {items.length === 0 && <div className="wl-empty">No instruments yet — add one above.</div>}
      </div>
    </aside>
  );
}

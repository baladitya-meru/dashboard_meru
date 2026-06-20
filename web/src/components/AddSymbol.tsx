import { useEffect, useRef, useState } from "react";
import { addWatch, searchInstruments, type InstrumentDto } from "../api";

export function AddSymbol({ onAdded }: { onAdded: () => Promise<unknown> }) {
  const [q, setQ] = useState("");
  const [results, setResults] = useState<InstrumentDto[]>([]);
  const [open, setOpen] = useState(false);
  const timer = useRef<number | undefined>(undefined);

  useEffect(() => {
    if (!q.trim()) {
      setResults([]);
      return;
    }
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(async () => {
      try {
        setResults(await searchInstruments(q.trim()));
        setOpen(true);
      } catch {
        /* ignore */
      }
    }, 200);
    return () => window.clearTimeout(timer.current);
  }, [q]);

  async function pick(symbol: string) {
    try {
      await addWatch(symbol);
      setQ("");
      setResults([]);
      setOpen(false);
      await onAdded();
    } catch (e) {
      alert(String(e));
    }
  }

  return (
    <div className="add-symbol">
      <input
        value={q}
        placeholder="Add symbol…"
        onChange={(e) => setQ(e.target.value)}
        onFocus={() => setOpen(true)}
        onBlur={() => window.setTimeout(() => setOpen(false), 150)}
      />
      {open && results.length > 0 && (
        <div className="add-results">
          {results.map((r) => (
            <div key={r.instrument_token} className="add-result" onMouseDown={() => pick(r.tradingsymbol)}>
              <span className="ar-sym">{r.tradingsymbol}</span>
              <span className="ar-name">{r.name ?? r.segment ?? ""}</span>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

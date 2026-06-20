// Thin client for the engine's web-terminal API (proxied at /api in dev).

export interface WatchItem {
  instrument_token: number;
  tradingsymbol: string;
  mode: string;
  note: string | null;
}

export interface InstrumentDto {
  instrument_token: number;
  tradingsymbol: string;
  name: string | null;
  segment: string | null;
  instrument_type: string | null;
}

export interface Bar {
  t: number; // unix seconds
  o: number;
  h: number;
  l: number;
  c: number;
  v: number | null;
}

export interface LiveTick {
  token: number;
  ltp: number;
  t: number; // unix millis
}

const BASE = "/api";

async function json<T>(res: Response): Promise<T> {
  if (!res.ok) {
    const body = await res.json().catch(() => ({}));
    throw new Error((body as { error?: string }).error ?? `HTTP ${res.status}`);
  }
  return res.json() as Promise<T>;
}

export async function getWatchlist(): Promise<WatchItem[]> {
  return json(await fetch(`${BASE}/watchlist`));
}

export async function addWatch(symbol: string, mode = "quote"): Promise<WatchItem> {
  return json(
    await fetch(`${BASE}/watchlist`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ symbol, mode }),
    }),
  );
}

export async function removeWatch(symbol: string): Promise<void> {
  await fetch(`${BASE}/watchlist/${encodeURIComponent(symbol)}`, { method: "DELETE" });
}

export async function searchInstruments(q: string): Promise<InstrumentDto[]> {
  return json(await fetch(`${BASE}/instruments/search?q=${encodeURIComponent(q)}&limit=15`));
}

export async function getSeries(token: number, minutes = 480): Promise<Bar[]> {
  return json(await fetch(`${BASE}/series?token=${token}&minutes=${minutes}`));
}

export interface IvPoint {
  expiry: string; // YYYY-MM-DD
  dte: number;
  strike: number;
  iv_ce: number | null;
  iv_pe: number | null;
  forward: number;
  spot: number;
}

export async function getChainIv(underlying: string): Promise<IvPoint[]> {
  return json(await fetch(`${BASE}/chain/iv?underlying=${encodeURIComponent(underlying)}`));
}

export interface ChainSide {
  ltp: number | null;
  ltp_change_pct: number | null;
  iv: number | null;
  delta: number | null;
  gamma: number | null;
  theta: number | null;
  vega: number | null;
  oi: number | null;
  oi_lots: number | null;
  volume: number | null;
  bid: number | null;
  offer: number | null;
}

export interface ChainRow {
  strike: number;
  ce: ChainSide;
  pe: ChainSide;
}

export interface ChainResponse {
  underlying: string;
  expiry: string;
  expiries: { expiry: string; dte: number }[];
  forward: number;
  spot: number;
  india_vix: number | null;
  atm_strike: number | null;
  dte: number;
  lot_size: number | null;
  rows: ChainRow[];
}

export async function getChain(underlying: string, expiry?: string): Promise<ChainResponse> {
  const ex = expiry ? `&expiry=${encodeURIComponent(expiry)}` : "";
  return json(await fetch(`${BASE}/chain?underlying=${encodeURIComponent(underlying)}${ex}`));
}

export type NoteKind = "strategy" | "library";

export interface Note {
  id: number;
  kind: NoteKind;
  title: string;
  body: string;
  updated_at: string;
}

export async function listNotes(kind: NoteKind): Promise<Note[]> {
  return json(await fetch(`${BASE}/research?kind=${kind}`));
}

export async function createNote(kind: NoteKind, title: string, body: string): Promise<Note> {
  return json(
    await fetch(`${BASE}/research`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ kind, title, body }),
    }),
  );
}

export async function updateNote(id: number, title: string, body: string): Promise<Note> {
  return json(
    await fetch(`${BASE}/research/${id}`, {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ title, body }),
    }),
  );
}

export async function deleteNote(id: number): Promise<void> {
  await fetch(`${BASE}/research/${id}`, { method: "DELETE" });
}

/** Open the live tick socket. Returns handles to (re)subscribe and close. */
export function liveSocket(onTick: (tick: LiveTick) => void): {
  setTokens: (tokens: number[]) => void;
  close: () => void;
} {
  const proto = location.protocol === "https:" ? "wss" : "ws";
  const ws = new WebSocket(`${proto}://${location.host}${BASE}/live`);
  let pending: number[] | null = null;

  ws.onopen = () => {
    if (pending) ws.send(JSON.stringify({ subscribe: pending }));
  };
  ws.onmessage = (e) => {
    try {
      onTick(JSON.parse(e.data) as LiveTick);
    } catch {
      /* ignore malformed frames */
    }
  };

  return {
    setTokens: (tokens) => {
      if (ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify({ subscribe: tokens }));
      else pending = tokens;
    },
    close: () => ws.close(),
  };
}

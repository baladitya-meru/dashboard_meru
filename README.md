# Trading Terminal

An options trading & monitoring terminal for Zerodha Kite Connect. A **Rust** engine ingests
live ticks and computes Greeks into **TimescaleDB**, and serves a REST + WebSocket API to a
**React/Vite** web terminal with embedded **Grafana** panels.

> **Signals & monitoring only — no order placement.** Manual execution.

## Layout

```
rust/      Cargo workspace: kite-client, kite-types, core, persistence, api, engine
web/       React + Vite web terminal (Markets / Book / Research)
db/        SQL migrations (applied on DB init, in filename order)
grafana/   provisioning + dashboards (embedded in the terminal)
config/    runtime config
scripts/   kite-auth helper
```

The **database is the contract**: the engine writes, the web terminal reads via the API.

## Terminal views

- **Markets** — Spot, Chain, Skew, Convexity, Surface
- **Book** — Greeks, Positions
- **Research** — Strategies, Library (notes)

## Run it locally

Local development services:

| Service | URL |
| --- | --- |
| Web terminal | <http://localhost:5175> |
| Engine API + live WS | <http://127.0.0.1:8081> |
| Postgres (Timescale) | `127.0.0.1:5433` |
| Grafana | <http://localhost:3001> |

**Prerequisites:** Rust 1.75+, Node 18+, Docker + Docker Compose.

1. **Configure env**
   ```bash
   cp .env.example .env
   # set KITE_API_KEY, KITE_API_SECRET, DB_PASSWORD, GRAFANA_PASSWORD (API_BIND defaults to :8081)
   ```

2. **Start the database + Grafana** (migrations apply automatically on first init)
   ```bash
   docker compose up -d
   ```

3. **Run the engine** (serves the API on `127.0.0.1:8081`)
   ```bash
   cd rust && cargo run --release --bin engine
   ```

4. **Run the web terminal**
   ```bash
   cd web && npm install && npm run dev   # http://localhost:5175
   ```

The UI runs against an empty database without any live feed (panels show "No data"). For live
data you need a **Kite Connect** subscription and a daily access token.

## Live data (optional)

Kite access tokens expire ~06:00 IST daily. Refresh one with:

```bash
# open https://kite.zerodha.com/connect/login?v=3&api_key=<KITE_API_KEY>, log in,
# copy ?request_token=XXX from the redirect, then:
cd rust && cargo run --bin refresh-token -- --request-token XXX
```

This writes the token cache (`.kite_token.json`) the engine reads on startup.

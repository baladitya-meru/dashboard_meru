// Embeds a Grafana dashboard inside the terminal (kiosk mode hides Grafana's
// own chrome). For the Spot dashboard, `instrument` drives its $instrument
// template variable, so the native watchlist selection controls the chart.
// Requires GF_SECURITY_ALLOW_EMBEDDING + anonymous viewer (see docker-compose.yml).
const GRAFANA_BASE = "http://localhost:3001";

export function GrafanaEmbed({ uid, instrument }: { uid: string; instrument?: number }) {
  let src = `${GRAFANA_BASE}/d/${uid}?kiosk&theme=dark`;
  if (instrument != null) src += `&var-instrument=${instrument}`;
  return <iframe className="grafana-frame" src={src} title="grafana-dashboard" />;
}

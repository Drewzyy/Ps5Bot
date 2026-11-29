// The market conditions risk dial (SPEC 6e) and the active metas. Display only: nothing here can place a trade.
import type { Meta } from "../types";
import type { EngineState } from "../useEngine";
import { MODE_NAME, factorSign, isBetaSize, metaCoinLabel, modeEffect } from "../marketText";

/** The chip at the top of the dashboard: the mode with the reasons behind it. */
export function MarketChip({ engine }: { engine: EngineState }) {
  const m = engine.market;
  if (!m || !m.enabled) return null;
  const since = m.sinceMs ? new Date(m.sinceMs).toLocaleString() : "";
  return (
    <section className={`card market-card mm-${m.mode}`} data-testid="market-mode" aria-label="Market mode">
      <div className="mm-head">
        <span className={`mm-chip ${m.mode}`} data-testid="market-mode-chip">Market mode: {MODE_NAME[m.mode]}</span>
        <span className="mm-effect">{modeEffect(m)}</span>
        <span className="hint">{m.demo ? "DEMO data. " : ""}{m.updatedMs ? `Read every 10 minutes${since ? `, in this mode since ${since}` : ""}.` : "First reading comes about 15 seconds after the app starts."}</span>
      </div>
      {m.factors.length > 0 && (
        <ul className="mm-reasons" data-testid="market-mode-reasons">
          {m.factors.map((f) => (
            <li key={f.name} className={f.points > 0 ? "up" : f.points < 0 ? "down" : ""}><b>{factorSign(f.points)}</b> {f.text}</li>
          ))}
        </ul>
      )}
    </section>
  );
}

function MetaRow({ m }: { m: Meta }) {
  return (
    <div className="xnarr meta-row" data-testid="meta-row">
      <b>{m.label}: {m.coins.length} coins{m.active ? "" : " (volume under the line, not active)"}</b>
      <span> runner {m.runnerSymbol}, {m.runnerMcapSol.toFixed(0)} SOL{m.runnerDropPct >= 1 ? `, ${m.runnerDropPct.toFixed(0)}% under its peak` : ""}. {m.volumeSol.toFixed(0)} SOL traded. Theme from {m.source === "x" ? "a shared X post, community or account" : "names, tickers and descriptions"}.</span>
      <div className="meta-coins">
        {m.coins.slice(0, 8).map((c) => (
          <span className={`chip meta-coin${c.isRunner ? " runner" : isBetaSize(c) ? " beta" : ""}`} key={c.mint} title={c.isRunner ? "The runner: the highest market cap of the theme" : `${c.runnerPct.toFixed(1)}% of the runner's market cap${c.runnerPct <= 10 ? ", small enough for a beta play" : ""}`}>
            {metaCoinLabel(c)}
          </span>
        ))}
      </div>
    </div>
  );
}

/** The active metas for the Thesis Finder card. */
export function MetaList({ engine }: { engine: EngineState }) {
  const metas = engine.market?.metas ?? [];
  return (
    <div data-testid="metas">
      <h4 className="xh">Metas right now <span className="hint">3 or more coins on one theme within 60 minutes</span></h4>
      {metas.length === 0 ? (
        <div className="empty">No meta right now. A meta is a theme with 3 or more live coins and enough combined volume.</div>
      ) : (
        metas.slice(0, 6).map((m) => <MetaRow key={m.theme} m={m} />)
      )}
    </div>
  );
}

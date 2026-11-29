// Strategy Lab (SPEC 6d): replay the recorded feed through every lane, and the live paper leaderboard of all lanes.
// Paper only. Nothing on this screen can place a trade: the buttons only start or stop a replay and switch paper lanes on or off.
import { useState, type ReactNode } from "react";
import { api } from "../source";
import type { Board, LabLane, LabView, LaneLive } from "../types";
import type { EngineState } from "../useEngine";

const sol = (x: number) => `${x >= 0 ? "+" : ""}${x.toFixed(3)}`;
const pct = (x: number | null) => (x == null ? "n/a" : `${x >= 0 ? "+" : ""}${x.toFixed(1)}%`);
const ci = (b: Board) => (b.ciLowPct == null || b.ciHighPct == null ? "n/a" : `${pct(b.ciLowPct)} to ${pct(b.ciHighPct)}`);
const pf = (x: number | null) => (x == null ? "n/a" : x.toFixed(2));

export const UPPER_BOUND = "These replay numbers are an upper bound: the replay skips the checks that need the network (RugCheck, X, funder chain, holders, metadata), so the real bot would take fewer of these trades.";

function VerdictChip({ b }: { b: Board }) {
  const cls = b.verdict === "promising" ? "picked" : b.verdict === "losing" ? "blocked" : "checking";
  return <span className={`chip ${cls}`}>{b.verdictText}</span>;
}

function BoardRows({ rows }: { rows: { key: string; name: string; b: Board; slow?: Board; extra?: ReactNode }[] }) {
  return (
    <div className="lab-table" role="table">
      <div className="lab-row lab-head" role="row">
        <span>Lane</span><span>Trades</span><span>Win rate</span><span>Net P&amp;L (SOL)</span><span>Average (SOL)</span>
        <span>Profit factor</span><span>Max drawdown</span><span>95% range of mean</span><span>At 2.5 s</span><span>Verdict</span>
      </div>
      {rows.map((r) => (
        <div className="lab-row" role="row" key={r.key}>
          <span><b>{r.name}</b>{r.extra}</span>
          <span>{r.b.trades}</span>
          <span>{r.b.trades ? `${r.b.winRatePct.toFixed(0)}%` : "n/a"}</span>
          <span className={r.b.netPnlSol >= 0 ? "lab-pos" : "lab-neg"}>{sol(r.b.netPnlSol)}</span>
          <span>{r.b.trades ? sol(r.b.avgPnlSol) : "n/a"}</span>
          <span>{pf(r.b.profitFactor)}</span>
          <span>{r.b.maxDrawdownSol.toFixed(3)}</span>
          <span>{ci(r.b)}</span>
          <span>{r.slow ? `${sol(r.slow.netPnlSol)} (${r.slow.trades})` : "live"}</span>
          <span><VerdictChip b={r.b} /></span>
        </div>
      ))}
    </div>
  );
}

const labRows = (lanes: LabLane[]) => lanes.map((l) => ({ key: l.lane, name: l.name, b: l.board, slow: l.slow }));

function Progress({ lab }: { lab: LabView }) {
  return (
    <div className="lab-progress">
      <div className="bar"><div style={{ width: `${Math.min(100, Math.max(0, lab.progressPct))}%` }} /></div>
      <span>{lab.progressPct.toFixed(0)}% {lab.stage}</span>
    </div>
  );
}

function useLabCommand() {
  const [note, setNote] = useState("");
  const send = async (cmd: string) => {
    try {
      setNote(await api.learning(cmd));
    } catch (e) {
      setNote(`Could not send: ${String(e)}`);
    }
  };
  return { note, send };
}

/** Dashboard widget: the live paper leaderboard and the last Lab result in short. */
export function LabCard({ engine, openSettings }: { engine: EngineState; openSettings: () => void }) {
  const { note, send } = useLabCommand();
  const lab = engine.lab;
  const live = engine.lanes;
  return (
    <section className="card" data-testid="lab-card">
      <h3>Strategy Lab <span className="hint">paper only, every lane side by side</span></h3>
      <p className="lab-note">Most strategies lose after fees. The Lab finds out which ones work on your own recorded data.</p>
      <div className="btns">
        <button className="btn small" disabled={!!lab?.running} onClick={() => send("lab-run")}>Run on recorded data</button>
        {lab?.running && <button className="btn ghost small" onClick={() => send("lab-cancel")}>Stop</button>}
        <button className="btn ghost small" onClick={openSettings}>Open the Lab page</button>
      </div>
      {note && <p className="hint-saved">{note}</p>}
      {lab?.running && <Progress lab={lab} />}
      {lab?.error && <p className="lab-err">{lab.error}</p>}
      {lab && !lab.running && lab.lanes.length > 0 && (
        <>
          <h4>Replay result <span className="hint">{lab.range}, {lab.coinsWithTrades} coins, fills at 1 s and 2.5 s</span></h4>
          <Coverage lab={lab} />
          <BoardRows rows={labRows(lab.lanes)} />
          <p className="lab-note">{UPPER_BOUND}</p>
        </>
      )}
      <h4>Live paper leaderboard</h4>
      {!live || live.lanes.length === 0 ? (
        <div className="empty">No paper trades closed yet. Each lane fills this table as it trades.</div>
      ) : (
        <BoardRows rows={live.lanes.map((l) => ({ key: l.lane, name: l.name, b: l.board, extra: laneTag(l) }))} />
      )}
    </section>
  );
}

function laneTag(l: LaneLive) {
  if (!l.on) return <span className="chip checking lab-tag">off</span>;
  if (l.paused) return <span className="chip blocked lab-tag" title={l.paused}>paused</span>;
  return null;
}

/** Settings page section: run options, the full result, the score check, and the lane switches. */
export function LabSettings({ engine }: { engine: EngineState }) {
  const { note, send } = useLabCommand();
  const [days, setDays] = useState(0);
  const lab = engine.lab;
  const live = engine.lanes;
  const sc = lab?.scoreCheck;
  return (
    <div data-testid="lab-settings">
      <p className="acc-blurb">
        Run on recorded data replays every coin the recorder saved through every lane (Momentum, Dip variant, Deep sprint, Graduation confirm, Early crowd, Breakout, Second wave), filled 1 s and 2.5 s after the signal, with fees and the paper fail rates. It runs in the background. Everything here is paper: no lane can trade real money.
      </p>
      <div className="btns">
        <label>Days to replay (0 = everything recorded){" "}
          <input type="number" min={0} max={60} value={days} onChange={(e) => setDays(Math.max(0, Number(e.target.value) || 0))} style={{ width: 70 }} />
        </label>
        <button className="btn small" disabled={!!lab?.running} onClick={() => send(days ? `lab-run:${JSON.stringify({ days })}` : "lab-run")}>Run on recorded data</button>
        {lab?.running && <button className="btn ghost small" onClick={() => send("lab-cancel")}>Stop</button>}
      </div>
      {note && <p className="hint-saved">{note}</p>}
      {lab?.running && <Progress lab={lab} />}
      {lab?.error && <p className="lab-err">{lab.error}</p>}
      {lab && lab.lanes.length > 0 && (
        <>
          <p className="acc-blurb">
            {lab.range}. {lab.files} files, {lab.launches} launches, {lab.coinsWithTrades} coins with trades, {lab.gaps} feed gaps skipped. Buy fail {lab.buyFailPct}%, sell fail {lab.sellFailPct}%. A lane needs {lab.minTrades} trades before it gets a verdict.
          </p>
          <Coverage lab={lab} />
          <BoardRows rows={labRows(lab.lanes)} />
          <div className="rows">
            {lab.lanes.map((l) => (
              <div className="row" key={l.lane}>
                <span className="l">{l.name}</span>
                <span className="r">
                  {l.coins} coins looked at, {l.rejected} rejected by its rules, {l.failedBuys} failed buys. Price moved {pct(l.drift1sPct)} after 1 s and {pct(l.drift25sPct)} after 2.5 s ({l.driftSignals} signals). Newest 30%: {l.holdoutNote}
                </span>
              </div>
            ))}
          </div>
          <p className="lab-note">{lab.limits || UPPER_BOUND}</p>
        </>
      )}
      {sc && (
        <>
          <h4>Why the momentum score sits low</h4>
          <div className="rows">
            <div className="row"><span className="l">Coins scored</span><span className="r">{sc.coins} ({sc.silentCoins} had no trade in their first 60 s)</span></div>
            <div className="row"><span className="l">Score</span><span className="r">average {sc.meanScore.toFixed(0)}, top 10% {sc.p90Score.toFixed(0)}, best {sc.maxScore.toFixed(0)}. {sc.reachBarPct.toFixed(1)}% reach the bar</span></div>
            <div className="row"><span className="l">Typical coin</span><span className="r">{sc.medianTrades.toFixed(0)} trades and {sc.medianWallets.toFixed(0)} wallets in its first minute. {sc.coinsWith5Buyers} coins had 5 or more buyers</span></div>
            <div className="row"><span className="l">Average points per part</span><span className="r">{sc.partNames.map((n, i) => `${n} ${(sc.parts[i] ?? 0).toFixed(1)}`).join(", ")}</span></div>
            {sc.blockers.slice(0, 5).map((b) => <div className="row" key={b.label}><span className="l">Stopped by</span><span className="r">{b.label}: {b.count}</span></div>)}
          </div>
        </>
      )}
      <h4>Lanes</h4>
      <p className="acc-blurb">
        Switch a paper lane on or off. A lane whose 95% range is fully below 0 after {live?.minTrades ?? 30} trades is paused by itself; press Resume to try it again.
      </p>
      {!live || live.lanes.length === 0 ? (
        <div className="empty">The engine has not sent its lanes yet.</div>
      ) : (
        <>
          <div className="rows">
            {live.lanes.map((l) => (
              <div className="row" key={l.lane}>
                <span className="l">{l.name} {laneTag(l)}</span>
                <span className="r">
                  {l.open} open. {l.paused && `${l.paused} `}
                  {l.switchable && <button className="btn ghost small" onClick={() => send(`lane-set:${l.lane}:${l.on ? "off" : "on"}`)}>{l.on ? "Switch off" : "Switch on"}</button>}{" "}
                  {l.paused && <button className="btn small" onClick={() => send(`lane-resume:${l.lane}`)}>Resume</button>}
                </span>
              </div>
            ))}
          </div>
          <BoardRows rows={live.lanes.map((l) => ({ key: l.lane, name: l.name, b: l.board, extra: laneTag(l) }))} />
        </>
      )}
    </div>
  );
}

/** Coins seen and trades decoded per recorded day, so it is clear how much of pump.fun the replay really covers. */
function Coverage({ lab }: { lab: LabView }) {
  if (!lab.days?.length) return null;
  return (
    <div className="kvrows" data-testid="lab-coverage">
      {lab.days.map((d) => (
        <div key={d.day}><span className="k">{d.day}</span><b>{d.coins} coins seen, {d.trades.toLocaleString("en-US")} trades decoded, {d.launches} launches</b></div>
      ))}
    </div>
  );
}

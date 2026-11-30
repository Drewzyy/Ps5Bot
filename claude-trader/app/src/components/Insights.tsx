// SPEC 6g panels in Settings > Strategy Lab: launch metadata boost, deployer reputation, block-0 fee impact, the post-grad-boost lane and
// the exit sweep. Paper only. Nothing here applies a setting: the sweep only suggests, and the learning loop tests changes itself.
import { useState } from "react";
import type { EngineState } from "../useEngine";
import type { SweepResult } from "../types";
import { block0Line, deployerHeadline, pText, ratePair, sweepSetting, sweepVerdict, tierClass, tierLabel } from "../insightsText";

const short = (w: string) => (w.length > 10 ? `${w.slice(0, 4)}...${w.slice(-4)}` : w);

export function InsightsSettings({ engine, send, days }: { engine: EngineState; send: (c: string) => void; days: number }) {
  const i = engine.insights;
  if (!i) return <div className="empty" data-testid="insights-wait">The engine has not sent the launch and creator numbers yet.</div>;
  const d = i.deployers;
  const lb = i.launchBoost;
  const b0 = i.block0;
  const bl = i.boost;
  return (
    <div data-testid="insights">
      <h4>Launch metadata boost</h4>
      <p className="acc-blurb">
        {lb.note} The boost is {lb.enabled ? `on, at most ${lb.maxPoints.toFixed(1)} points` : "off"}. For the strategy lanes, which have no score, the same points lower the lane's buyer bar by that many percent. It is a boost, never a lane of its own. The learning loop may move it by 20%, never above 8 points.
      </p>
      <div className="rows">
        <div className="row"><span className="l">Last 24 hours</span><span className="r">{lb.coins} coins logged. Telegram link {lb.telegramPct.toFixed(0)}%, {lb.meanSocials.toFixed(1)} social links on average, initial market cap over 30 SOL {lb.overMcapPct.toFixed(0)}%, average boost {lb.meanBoost.toFixed(1)} points.</span></div>
        <div className="row"><span className="l">Creator rules</span><span className="r">{lb.serialSkips} coins skipped as serial launchers (2 or more other launches by the same creator in the last hour), {lb.creatorBlocks} blocked by the creator's record.</span></div>
      </div>

      <h4>Deployer reputation <span className={`chip ${d.building ? "checking" : "picked"}`}>{d.building ? "building" : "ready"}</span></h4>
      <p className="acc-blurb" data-testid="deployer-headline">{deployerHeadline(d)} {d.note}</p>
      {d.rows.length === 0 ? (
        <div className="empty">No creator has launched twice in our records yet.</div>
      ) : (
        <div className="rows">
          {d.rows.map((r) => (
            <div className="row" key={r.creator} data-testid="deployer-row">
              <span className="l"><span className={`chip ${tierClass(r.tier)}`}>{tierLabel(r.tier)}</span> {short(r.creator)}</span>
              <span className="r">{r.launches} launches, {r.bonds} bonded. {ratePair(r)}.</span>
            </div>
          ))}
        </div>
      )}
      <p className="lab-note">Proven: at least 5 launches, 5 bonds, a bond rate of 40% over all time and 50% over the last 30 days (cutoffs from a vendor, a claim without a published method). A proven creator gets a small score boost. A creator with 5 or more launches and no bond is blocked. Wallets funded by the same funder count as one creator. Both need the history above; until then neither acts.{d.gradRate24hPct != null ? ` Graduation rate over the last 24 hours: ${d.gradRate24hPct.toFixed(1)}% of launches (also a market mode input).` : ""}</p>

      <h4>Block-0 fee impact</h4>
      <p className="acc-blurb">pump.fun announced a fee on non-creator buys in a coin's creation block, starting {b0.feeStartDate} (the rate is not published yet). This only measures; nothing trades on it.</p>
      <div className="rows" data-testid="block0">
        <div className="row"><span className="l">{b0.before.label}</span><span className="r">{block0Line(b0.before)}</span></div>
        <div className="row"><span className="l">{b0.after.label}</span><span className="r">{block0Line(b0.after)}</span></div>
        {b0.days.slice(0, 7).map((x) => (
          <div className="row" key={x.day}><span className="l">{x.day}{x.afterFee ? " (after)" : ""}</span><span className="r">{x.coins} coins, bundled {x.bundledPct == null ? "n/a" : `${x.bundledPct.toFixed(0)}%`}, graduated {x.graduationPct == null ? "n/a" : `${x.graduationPct.toFixed(1)}%`}</span></div>
        ))}
      </div>
      <p className="lab-note">{b0.note}</p>

      <h4>Post-graduation BOOST lane (paper) <span className={`chip ${bl.status === "observed" ? "picked" : "checking"}`}>{bl.status}</span></h4>
      <p className="acc-blurb">After a coin graduates to PumpSwap, BOOST is said to buy and burn tokens for about 5 minutes. This lane buys within 30 seconds of the migration and sells at 5 minutes or a 15% drop. It is off by default and waits until the buy-and-burn has been seen on {bl.needs} different coins. No real BOOST transaction has been seen yet, so the detector is a guess until it is.</p>
      <div className="btns">
        <button className="btn small" aria-pressed={bl.enabled} onClick={() => send(`boost-set:${bl.enabled ? "off" : "on"}`)}>{bl.enabled ? "Switch off" : "Switch on (paper)"}</button>
      </div>
      <div className="rows">
        <div className="row"><span className="l">Detector</span><span className="r">{bl.note}</span></div>
        <div className="row"><span className="l">Paper trades</span><span className="r">{bl.board.trades} closed, {bl.open} open{bl.board.trades ? `, win rate ${bl.board.winRatePct.toFixed(0)}%, net ${bl.board.netPnlSol.toFixed(3)} SOL, average ${bl.board.meanRetPct.toFixed(1)}% per trade. ${bl.board.verdictText}` : "."}</span></div>
      </div>

      <SweepBox engine={engine} send={send} days={days} />
    </div>
  );
}

function SweepBox({ engine, send, days }: { engine: EngineState; send: (c: string) => void; days: number }) {
  const lanes = (engine.lanes?.lanes ?? []).filter((l) => l.switchable);
  const [lane, setLane] = useState("");
  const [all, setAll] = useState(false);
  const chosen = lane || lanes[0]?.lane || "breakout";
  const s: SweepResult | null | undefined = engine.lab?.exitSweep;
  const f = (x: number, d = 2) => x.toFixed(d);
  return (
    <div data-testid="exit-sweep">
      <h4>Exit sweep</h4>
      <p className="acc-blurb">
        Pick a lane. The Lab replays its entries through 378 exit settings (trailing stop 10 to 50%, hard stop -10 to -40%, time stop 2 to 30 minutes) and reports each one's expectancy. With that many tries some look better by luck, so a setting is only suggested when it stays better than the lane's current exits after a Holm correction for all 378 tests and also on the newest 30% of the trades. A suggestion is advice: you do not apply it. The learning loop may test a move toward it, by at most 20% of the shipped value, in the lane's test lane first. Another study of 416 exit and filter variants found none significantly positive after this kind of correction.
      </p>
      <div className="btns">
        <label>Lane{" "}
          <select value={chosen} onChange={(e) => setLane(e.target.value)}>
            {(lanes.length ? lanes : [{ lane: "breakout", name: "Breakout" }]).map((l) => <option key={l.lane} value={l.lane}>{l.name}</option>)}
          </select>
        </label>
        <button className="btn small" disabled={!!engine.lab?.running} onClick={() => send(`lab-sweep:${JSON.stringify({ lane: chosen, days })}`)}>Sweep exits</button>
      </div>
      {s && (
        <>
          <p className="acc-blurb" data-testid="sweep-verdict"><b>{s.name}</b>, {s.trades} trades. {sweepVerdict(s)}</p>
          {s.rows.length > 0 && (
            <>
              <p className="lab-note">Current exits ({sweepSetting(s.baseline)}): {f(s.baselineMeanRetPct)}% per trade, {f(s.baselineExpectancySol, 4)} SOL expectancy. {s.suggested ? <span className="chip picked">suggested</span> : null}</p>
              <div className="rows">
                {(all ? s.rows : s.rows.slice(0, 12)).map((r) => (
                  <div className="row" key={`${r.trailPct}/${r.hardPct}/${r.timeMin}`}>
                    <span className="l">{sweepSetting(r)} {r.survives && <span className="chip picked">suggested</span>}</span>
                    <span className="r">{f(r.expectancySol, 4)} SOL per trade ({f(r.meanRetPct)}%, {r.diffPct >= 0 ? "+" : ""}{f(r.diffPct)} points against the current exits), win rate {f(r.winRatePct, 0)}%. Chance of luck {pText(r.pRaw)}, after correction {pText(r.pHolm)}, newest 30% {r.holdoutDiffPct >= 0 ? "+" : ""}{f(r.holdoutDiffPct)}.</span>
                  </div>
                ))}
              </div>
              <div className="btns"><button className="btn ghost small" onClick={() => setAll(!all)}>{all ? "Show the best 12" : `Show all ${s.rows.length} settings`}</button></div>
            </>
          )}
          <p className="lab-note">Simplified model: one position, no partial sells, the first price that crosses a level fills, the creator's first sale and the graduation line close the trade. Replays skip the network checks, so every number is an upper bound.</p>
        </>
      )}
    </div>
  );
}

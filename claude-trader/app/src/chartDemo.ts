import type { PositionView } from "./types";

/** DEMO position for the chart (only used with ?demo=1): a tiny-priced coin whose stop and targets sit far from the candles. */
export function demoPositions(now: number): PositionView[] {
  const entryTs = now - 150_000;
  const entry = 0.00000059;
  const ticks: [number, number][] = [];
  let p = entry * 0.97;
  let seed = 7;
  const rnd = () => ((seed = (seed * 16807) % 2147483647) / 2147483647) - 0.5;
  for (let t = entryTs - 45_000; t <= now; t += 700) {
    p *= 1 + rnd() * 0.012 + (t > entryTs ? 0.0004 : 0.0002);
    ticks.push([t, p]);
  }
  const cur = ticks[ticks.length - 1][1];
  return [{
    id: 901, lane: "momentum", mint: "DEMOCHART".padEnd(44, "x"), symbol: "DEMO", state: "OPEN", entryTs, entryPrice: entry, currentPrice: cur,
    sizeSol: 0.1, tokensRemaining: 0.1 / entry, pnlSol: 0.1 * (cur / entry - 1) - 0.0056, pnlPct: (cur / entry - 1) * 100 - 5.6, pricePct: (cur / entry - 1) * 100,
    holdSeconds: 150, nextAction: "DEMO: waiting for take profit 1", softStop: entry * 0.88, hardStop: entry * 0.75, takeProfits: [entry * 1.5, entry * 2, entry * 3],
    tranchesDone: 0, exits: [], exitReason: "", ticks, replay: false,
  }];
}

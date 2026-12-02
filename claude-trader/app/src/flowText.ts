// Plain texts of the trades-per-day stat and the "why no trade" breakdown (paper only). No React here so they can be tested with node.
import type { FlowView, LaneFlow } from "./types";

/** "12 paper trades in the last 24 hours, 18 under the goal of 30". */
export function perDayText(f: Pick<FlowView, "total24h" | "target">): string {
  const n = f.total24h;
  const word = n === 1 ? "paper trade" : "paper trades";
  if (f.target <= 0) return `${n} ${word} in the last 24 hours.`;
  if (n >= f.target) return `${n} ${word} in the last 24 hours, the goal of ${f.target} is met.`;
  return `${n} ${word} in the last 24 hours, ${f.target - n} under the goal of ${f.target}.`;
}

/** When a lane last traded, in words. */
export function lastTradeText(now: number, ms: number): string {
  if (!ms) return "never";
  const s = Math.max(0, Math.round((now - ms) / 1000));
  if (s < 90) return `${s} s ago`;
  if (s < 5400) return `${Math.round(s / 60)} min ago`;
  return `${Math.round(s / 3600)} h ago`;
}

/** The biggest blocker of a lane as one sentence, or why there is none. */
export function topBlockerText(l: LaneFlow): string {
  if (l.offReason) return l.offReason;
  const b = l.blockers[0];
  if (!b) return l.trades24h > 0 ? "Nothing was turned down that the app recorded." : "No coin reached this lane's rules yet.";
  const share = l.turnedDown > 0 ? ` (${Math.round((b.count / l.turnedDown) * 100)}% of the ${l.turnedDown} turned down)` : "";
  return `${b.gate}: ${b.count} coins${share}`;
}

/** A lane with no trade for the idle time and nothing else explaining it. */
export function quietText(l: LaneFlow, idleHours: number): string {
  if (!l.on || l.offReason) return "";
  if (l.trades6h === 0 && l.trades24h === 0) return `No trade in 24 hours.`;
  if (l.trades6h === 0) return `No trade in the last ${idleHours} hours.`;
  return "";
}

/** What the exploration budget did to a lane. */
export function exploreText(l: LaneFlow): string {
  if (l.explore.length === 0) return "";
  const last = l.explore[l.explore.length - 1]!;
  return `${l.explore.length} exploration step(s): ${last.label} ${trim(last.before)} to ${trim(last.after)}.`;
}

const trim = (x: number) => (Math.abs(x - Math.round(x)) < 1e-9 ? String(Math.round(x)) : x.toFixed(3).replace(/0+$/, "").replace(/\.$/, ""));

/** The lanes sorted for the table: most trades first, then by name. */
export function sortLanes(lanes: LaneFlow[]): LaneFlow[] {
  return [...lanes].sort((a, b) => b.trades24h - a.trades24h || a.name.localeCompare(b.name));
}

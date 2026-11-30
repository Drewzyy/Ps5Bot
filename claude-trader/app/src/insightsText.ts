// Plain texts for the SPEC 6g panels. No React here so they can be tested with node.
import type { DeployerView, Block0Period, SweepResult, SweepRow } from "./types";

const pct = (x: number | null | undefined, d = 1) => (x == null ? "n/a" : `${x.toFixed(d)}%`);

export function tierLabel(t: string): string {
  return ({ proven: "Proven", good: "Good", blocked: "Blocked", neutral: "Neutral", new: "New" } as Record<string, string>)[t] ?? t;
}

export function tierClass(t: string): string {
  return t === "proven" ? "picked" : t === "blocked" ? "blocked" : "checking";
}

/** The header line of the deployer table: building until our own history is long enough. */
export function deployerHeadline(d: DeployerView): string {
  if (!d.enabled) return "The deployer table is off.";
  if (d.building) return `Building: ${d.historyDays.toFixed(1)} of ${d.daysNeeded} days of our own history. Nothing is boosted or blocked yet.`;
  return `${d.creators} creators, ${d.launches} launches, ${d.bonds} bonded. ${d.proven} proven, ${d.good} good, ${d.blocked} blocked.`;
}

export function ratePair(r: Pick<DeployerView["rows"][number], "lifetimeRatePct" | "recentRatePct" | "recentLaunches">): string {
  return `${pct(r.lifetimeRatePct, 0)} all time, ${r.recentLaunches > 0 ? `${pct(r.recentRatePct, 0)} last 30 days` : "no launch in 30 days"}`;
}

export function block0Line(p: Block0Period): string {
  if (p.coins === 0) return `${p.label}: no coins logged yet.`;
  return `${p.label}: ${p.coins} coins over ${p.days} day(s). Bundled in the creation block ${pct(p.bundledPct)}, supply taken there ${pct(p.meanBlock0SupplyPct)}, first buy by someone else ${p.medianFirstBuyOffsetSlots == null ? "n/a" : `${p.medianFirstBuyOffsetSlots.toFixed(0)} slot(s)`} after creation, graduated ${pct(p.graduationPct)}.`;
}

export function sweepSetting(r: Pick<SweepRow, "trailPct" | "hardPct" | "timeMin">): string {
  return `trail ${r.trailPct}%, hard stop ${r.hardPct}%, time stop ${r.timeMin} min`;
}

/** What the sweep concluded, in one sentence. A suggestion is advice only: the learning loop tests it, the user applies nothing. */
export function sweepVerdict(s: SweepResult): string {
  if (s.status === "not enough trades") return s.note;
  if (s.suggested) {
    return `Suggested: ${sweepSetting(s.suggested)}. ${s.survivors} of ${s.tests} settings survive the correction. The learning loop may test a move toward it (at most 20% from the shipped value); nothing is applied for you.`;
  }
  return `No setting is reliably better than the current exits (${sweepSetting(s.baseline)}). Nothing is suggested.`;
}

export function pText(p: number): string {
  return p < 0.0001 ? "under 0.0001" : p.toFixed(4);
}

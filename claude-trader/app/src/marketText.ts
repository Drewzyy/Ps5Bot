// Plain texts of the market mode chip and the meta list (SPEC 6e). No React here so they can be tested with node.
import type { Meta, MarketView } from "./types";

export const MODE_NAME = { hot: "Hot", normal: "Normal", cold: "Cold" } as const;

/** What the mode does to trading, in one sentence. */
export function modeEffect(m: Pick<MarketView, "mode" | "pausedLanes">): string {
  if (m.mode === "cold") {
    return `Cold: half the trade size, at most half the open positions in each lane, and ${m.pausedLanes.length} fresh-launch lanes paused (${m.pausedLanes.join(", ")}).`;
  }
  if (m.mode === "hot") return "Hot: normal size. The dial never raises the size above the configured maximum.";
  return "Normal: nothing is changed.";
}

/** The sign shown in front of a factor: +1 hot, -1 cold, 0 nothing. */
export const factorSign = (points: number) => (points > 0 ? "+1" : points < 0 ? "-1" : "0");

/** One coin of a meta as a short chip label. */
export function metaCoinLabel(c: Meta["coins"][number]): string {
  return `${c.symbol} ${c.isRunner ? "runner" : `${c.runnerPct.toFixed(0)}%`}${c.gaining ? " rising" : ""}`;
}

/** A beta is at most 10% of the runner's market cap (Spyzer). */
export const isBetaSize = (c: Meta["coins"][number]) => !c.isRunner && c.runnerPct <= 10;

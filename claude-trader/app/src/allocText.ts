// Plain texts of the Strategy allocator card (paper only). No React here so they can be tested with node.
import type { AllocRow } from "./types";

export const MODE_LABEL: Record<string, string> = { hot: "Hot", normal: "Normal", cold: "Cold" };

/** "100%" for a full weight, "5%" for the floor, "paused" at 0. */
export const weightText = (w: number) => (w <= 0 ? "paused" : `${Math.round(w * 100)}%`);

/** The status as a short label for a chip. */
export function statusLabel(status: string): string {
  switch (status) {
    case "winning": return "Winning";
    case "exploring": return "Exploring";
    case "unclear": return "Unclear";
    case "losing": return "Losing";
    case "paused": return "Paused";
    case "probing": return "Testing again";
    case "off": return "Off";
    default: return status;
  }
}

/** The chip colour class for a status. */
export const statusClass = (status: string) => (status === "winning" ? "picked" : status === "losing" || status === "paused" ? "blocked" : "checking");

/** What the weight does to the lane, in one sentence. */
export function effectText(r: Pick<AllocRow, "weight" | "sizeSol" | "maxOpen">): string {
  if (r.weight <= 0) return "No new entries in this market mode.";
  return `Trades ${r.sizeSol.toFixed(3)} SOL at a time, at most ${r.maxOpen} open.`;
}

/** The range of the mean return per trade as text. */
export function rangeText(lo: number | null | undefined, hi: number | null | undefined): string {
  if (lo == null || hi == null) return "n/a";
  const f = (x: number) => `${x >= 0 ? "+" : ""}${x.toFixed(1)}%`;
  return `${f(lo)} to ${f(hi)}`;
}

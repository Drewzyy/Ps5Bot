// Plain texts of the followed X accounts (a thesis and narrative source, NOT copy trading). No React here so they can be tested with node.
import type { FollowAccount, FollowSignal, FollowView } from "./types";

/** "just now", "5 min ago", "2 h ago", "3 days ago". */
export function agoText(now: number, ms: number): string {
  if (!ms) return "never";
  const s = Math.max(0, Math.round((now - ms) / 1000));
  if (s < 60) return "just now";
  if (s < 5400) return `${Math.round(s / 60)} min ago`;
  if (s < 172800) return `${Math.round(s / 3600)} h ago`;
  return `${Math.round(s / 86400)} days ago`;
}

/** What the post named: a coin by address, by ticker, or a theme. */
export function namedText(s: Pick<FollowSignal, "kind" | "symbol" | "theme">): string {
  if (s.kind === "theme") return `the theme "${s.theme}"`;
  const coin = s.symbol ? `$${s.symbol}` : "a coin";
  return s.kind === "ca" ? `${coin} (by its address)` : `${coin} (by its ticker)`;
}

const pct = (x: number) => `${x >= 0 ? "+" : ""}${x.toFixed(0)}%`;

/** How the signal stands now, in one sentence. */
export function signalStatus(s: FollowSignal, now: number, outcomeMins = 30): string {
  if (s.state === "untracked") return s.skipReason || "Not tracked.";
  if (s.state === "judged") {
    const words = s.outcome === "hit" ? "Went up 50% or more" : s.outcome === "miss" ? "Went down 50% or more" : "Stayed in between";
    return `${words} (peak ${pct(s.peakPct)}, low ${pct(s.lowPct)}, ${pct(s.endPct)} at the end).`;
  }
  if (s.state === "unknown") return "No trade in the window, so it was not judged.";
  const left = Math.max(0, Math.ceil((s.postMs + outcomeMins * 60_000 - now) / 60_000));
  if (s.skipReason) return `Skipped: ${s.skipReason}. Still tracked for the account's record, ${left} min left.`;
  return `Open: +${s.points.toFixed(1)} points for the coin, judged in ${left} min.`;
}

/** The chip class for a signal. */
export function signalChip(s: FollowSignal): string {
  if (s.state === "judged") return s.outcome === "hit" ? "picked" : s.outcome === "miss" ? "blocked" : "checking";
  if (s.skipReason || s.state === "untracked") return "blocked";
  return "checking";
}

export function signalChipText(s: FollowSignal): string {
  if (s.state === "judged") return s.outcome === "hit" ? "Hit" : s.outcome === "miss" ? "Miss" : "Flat";
  if (s.state === "untracked") return "Not tracked";
  if (s.state === "unknown") return "Not judged";
  return s.skipReason ? "Skipped" : "Open";
}

/** One line for an account's row: record or the reason there is none. */
export function recordText(a: FollowAccount): string {
  if (a.judged === 0) return a.signals === 0 ? "No signals yet" : `${a.signals} signal(s), none judged yet`;
  return `${a.hits} of ${a.judged} went up 50% (${a.hitRatePct.toFixed(0)}%), average ${pct(a.avgEndPct)}`;
}

/** The account's status chip: Muted (by you or automatic), Rated, or New. */
export function accountChip(a: FollowAccount): { cls: string; text: string } {
  if (a.muted) return { cls: "blocked", text: a.mutedAuto ? "Muted automatically" : "Muted" };
  if (a.judged >= 10 && a.hitRatePct >= 50 && a.avgEndPct > 0) return { cls: "picked", text: "Good record" };
  return { cls: "checking", text: a.judged < 10 ? "Too few to rate" : "Average" };
}

/** What the followed accounts use of the hour. */
export function budgetText(f: Pick<FollowView, "pagesHour" | "pagesBudget" | "sharePct" | "minPollMins" | "accounts">): string {
  const live = f.accounts.filter((a) => !a.muted).length;
  return `${f.pagesHour} of ${f.pagesBudget} pages this hour (${f.sharePct}% of the hourly budget). Each account is read at most every ${f.minPollMins} minutes, so ${live} account(s) use about ${Math.min(live * Math.floor(60 / f.minPollMins), f.pagesBudget)} pages an hour.`;
}

/** A handle typed by the user: "@Name", "name" or a profile link. Returns the clean handle or null. */
export function cleanHandle(input: string): string | null {
  let s = input.trim().replace(/^https?:\/\//i, "").replace(/^(www\.|mobile\.)/i, "").replace(/^(x|twitter)\.com\//i, "").replace(/^@+/, "");
  s = s.split(/[/?#]/)[0] ?? "";
  if (!/^[A-Za-z0-9_]{1,15}$/.test(s)) return null;
  const reserved = ["home", "i", "compose", "intent", "search", "explore", "settings", "notifications", "messages", "login", "logout", "signup", "share", "hashtag"];
  return reserved.includes(s.toLowerCase()) ? null : s.toLowerCase();
}

/** The directions shown when the list is empty (the app ships no starter accounts: nothing in the research justifies one). */
export const EMPTY_DIRECTIONS =
  "The list is empty on purpose. Nothing we researched shows that any particular X account gives a reliable lead, so none is added for you. " +
  "Add the handles of accounts you trust to name coins early, or turn on Auto-discover and accept the ones it suggests from our own data. " +
  "Each account is then judged on its own record: a signal counts when the coin goes up 50% or down 50% within 30 minutes of the post.";

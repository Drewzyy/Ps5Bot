// Search over every setting, Simple and Advanced. Pure functions, no React, so they can be tested with node --test.

export interface SearchEntry {
  /** Unique id. */
  id: string;
  /** Plain name shown in the result. */
  title: string;
  /** Where it lives, shown under the name: "Simple" or "Advanced > Selling rules". */
  where: string;
  /** Extra words that should find it (not shown). */
  keywords?: string;
  /** The explanation text (matched, not shown in full). */
  text?: string;
  /** Where a click goes. */
  target: Target;
}

export interface Target {
  view: "simple" | "advanced";
  /** Advanced section id to open. */
  section?: string;
  /** A lane to open in the Strategies table. */
  lane?: string;
  /** What to scroll to and highlight: a data-setting or data-anchor value. */
  anchor: string;
}

/** Words that mean about the same thing. A word in a group finds every entry that has any other word of the group. */
export const SYNONYMS: string[][] = [
  ["stop", "hard stop", "soft stop", "trailing", "stop loss", "stoploss", "stop-loss", "stopped"],
  ["key", "api", "helius", "secret", "password", "rpc"],
  ["loss", "losses", "lose", "losing", "drawdown", "daily loss", "loss limit"],
  ["fee", "fees", "cost", "costs", "priority", "tip", "jito", "commission", "slippage"],
  ["size", "trade size", "amount", "bet", "stake", "bankroll"],
  ["kill", "kill switch", "emergency", "panic", "halt", "pause"],
  ["scam", "rug", "rugcheck", "shield", "honeypot", "safety", "filter", "filters"],
  ["theme", "dark", "light", "appearance", "colors", "colour", "look"],
  ["update", "updates", "upgrade", "version", "install", "auto update"],
  ["chrome", "extension", "browser", "pair", "pairing", "side panel"],
  ["obsidian", "vault", "notes", "markdown"],
  ["discord", "webhook", "notify", "notification", "alert", "alerts", "connector", "connectors"],
  ["folder", "data folder", "storage", "disk", "path", "move", "files"],
  ["help", "tips", "glossary", "walkthrough", "guide", "explain"],
  ["x", "twitter", "tweet", "kol", "follow", "followed", "account", "accounts"],
  ["strategy", "strategies", "lane", "lanes", "style"],
  ["target", "goal", "per day", "daily trades", "volume", "explore", "exploration"],
  ["paper", "pretend", "practice", "simulation", "mode", "live"],
  ["sell", "exit", "exits", "take profit", "tranche", "tranches", "ladder"],
  ["buy", "entry", "entries", "enter", "momentum", "score"],
  ["record", "recording", "recorder", "replay", "backtest", "lab"],
  ["learn", "learning", "review", "tune", "tuning", "allocator", "preset", "presets"],
];

const MIN_GROUP_WORD = 2;

export function normalize(s: string): string {
  return s
    .toLowerCase()
    .replace(/[‘’]/g, "'")
    .replace(/[^a-z0-9%$.\-' ]+/g, " ")
    .replace(/\s+/g, " ")
    .trim();
}

/** Words a query word stands for: itself, plus every word of a group that holds it (or starts with it, from 2 letters on). */
export function expandWord(word: string): string[] {
  const w = normalize(word);
  if (!w) return [];
  const out = new Set<string>([w]);
  for (const g of SYNONYMS) {
    const hit = g.some((t) => t === w || (w.length >= MIN_GROUP_WORD + 1 && t.startsWith(w) && !t.includes(" ")) || (w.length >= 3 && w.startsWith(t) && t.length >= 3));
    if (hit) for (const t of g) out.add(t);
  }
  return [...out];
}

export function haystack(e: SearchEntry): string {
  return normalize(`${e.title} ${e.where} ${e.keywords ?? ""} ${e.text ?? ""}`);
}

function titleOf(e: SearchEntry): string {
  return normalize(e.title);
}

/** Higher is better; 0 means no match. Every word of the query must match (as a part of a word, any case). */
export function scoreEntry(e: SearchEntry, query: string, hay = haystack(e)): number {
  const words = normalize(query).split(" ").filter(Boolean);
  if (words.length === 0) return 0;
  const title = titleOf(e);
  let score = 0;
  for (const w of words) {
    let best = 0;
    if (title.includes(w)) best = title.split(" ").some((t) => t.startsWith(w)) ? 100 : 80;
    else if (hay.includes(w)) best = 40;
    else {
      // synonyms count less than the word itself
      for (const alt of expandWord(w)) {
        if (alt === w) continue;
        if (title.includes(alt)) best = Math.max(best, 30);
        else if (hay.includes(alt)) best = Math.max(best, 15);
      }
    }
    if (best === 0) return 0;
    score += best;
  }
  if (title === normalize(query)) score += 50;
  return score;
}

export function searchEntries(entries: SearchEntry[], query: string, limit = 14): SearchEntry[] {
  const q = normalize(query);
  if (q.length < 1) return [];
  const scored: { e: SearchEntry; s: number; i: number }[] = [];
  entries.forEach((e, i) => {
    const s = scoreEntry(e, q);
    if (s > 0) scored.push({ e, s, i });
  });
  scored.sort((a, b) => b.s - a.s || a.i - b.i);
  return scored.slice(0, limit).map((x) => x.e);
}

export function noMatchText(query: string): string {
  return `Nothing found for ${query.trim()}`;
}

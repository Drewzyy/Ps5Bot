/** Pure math for the position chart: candles, Y scale, off-scale levels, price text. Tested in chartScale.test.ts. */

export interface Candle { t: number; o: number; h: number; l: number; c: number }
export type YMode = "auto" | "levels" | "log";
export type ZoomPreset = "1m" | "5m" | "15m" | "all";
export type IntervalPick = "auto" | 1000 | 5000 | 15000 | 60000;

export const INTERVALS = [1000, 5000, 15000, 60000] as const;
export const ZOOM_MS: Record<ZoomPreset, number | null> = { "1m": 60_000, "5m": 300_000, "15m": 900_000, all: null };
export const MIN_BODY_PX = 2;
export const MIN_CANDLE_W = 3;

/** Groups [time, price] ticks into OHLC candles of `step` ms, sorted by time. */
export function aggregate(ticks: [number, number][], step: number): Candle[] {
  const m = new Map<number, Candle>();
  for (const [ts, pr] of ticks) {
    if (!(pr > 0) || !Number.isFinite(pr)) continue;
    const k = Math.floor(ts / step) * step;
    const c = m.get(k);
    if (!c) m.set(k, { t: k, o: pr, h: pr, l: pr, c: pr });
    else {
      if (pr > c.h) c.h = pr;
      if (pr < c.l) c.l = pr;
      c.c = pr;
    }
  }
  return [...m.values()].sort((a, b) => a.t - b.t);
}

/** The interval giving 30 to 80 candles over `spanMs` (closest to about 50 when several fit). */
export function pickInterval(spanMs: number): number {
  let best: number = INTERVALS[0], bestScore = Infinity;
  for (const s of INTERVALS) {
    const n = spanMs / s;
    const score = n >= 30 && n <= 80 ? Math.abs(n - 50) : 1000 + Math.min(Math.abs(n - 30), Math.abs(n - 80));
    if (score < bestScore) { best = s; bestScore = score; }
  }
  return best;
}

export interface YRange { lo: number; hi: number; log: boolean }

/**
 * Y range. "auto" fits the candles plus the entry; "levels" and "log" also include stop and targets.
 * `pad` is the share of the range added on each side.
 */
export function yRange(cs: Candle[], entry: number, levels: number[], mode: YMode, pad = 0.08): YRange {
  const vals: number[] = [];
  for (const c of cs) vals.push(c.h, c.l);
  if (entry > 0) vals.push(entry);
  if (mode !== "auto") for (const v of levels) if (v > 0) vals.push(v);
  const ok = vals.filter((v) => v > 0 && Number.isFinite(v));
  if (!ok.length) return { lo: 0, hi: 1, log: mode === "log" };
  const log = mode === "log";
  const f = log ? Math.log : (v: number) => v;
  const g = log ? Math.exp : (v: number) => v;
  let lo = f(Math.min(...ok)), hi = f(Math.max(...ok));
  let span = hi - lo;
  if (!(span > 0)) span = log ? 0.02 : Math.abs(hi) * 0.02 || 1;
  lo -= span * pad;
  hi += span * pad;
  if (!log && lo < 0 && Math.min(...ok) >= 0) lo = 0;
  return { lo: g(lo), hi: g(hi), log };
}

/** Maps a price to a pixel row between `top` and `bottom`, and back. */
export function yScale(r: YRange, top: number, bottom: number) {
  const f = r.log ? Math.log : (v: number) => v;
  const a = f(r.lo), b = f(r.hi);
  const y = (v: number) => top + (1 - (f(v) - a) / (b - a)) * (bottom - top);
  const inv = (px: number) => {
    const u = a + (1 - (px - top) / (bottom - top)) * (b - a);
    return r.log ? Math.exp(u) : u;
  };
  return { y, inv };
}

/** Where a horizontal level sits relative to the visible range. */
export function levelSide(v: number, r: YRange): "in" | "above" | "below" {
  return v > r.hi ? "above" : v < r.lo ? "below" : "in";
}

/** Candle body rectangle with a minimum height so flat candles stay visible. */
export function bodyRect(yo: number, yc: number, min = MIN_BODY_PX) {
  const top = Math.min(yo, yc), h = Math.abs(yo - yc);
  if (h >= min) return { y: top, h };
  const mid = (yo + yc) / 2;
  return { y: mid - min / 2, h: min };
}

/** Candle width from pixels per interval, at least MIN_CANDLE_W. */
export function candleWidth(plotW: number, spanMs: number, step: number) {
  return Math.max(MIN_CANDLE_W, Math.min(24, (plotW / Math.max(1, spanMs / step)) * 0.7));
}

const SUB = "₀₁₂₃₄₅₆₇₈₉";

/**
 * Readable price text. Small prices use subscript zeros: 0.00000059 is "0.0₆59".
 * `sig` is the number of significant digits kept.
 */
export function fmtPrice(p: number, sig = 4): string {
  if (!Number.isFinite(p)) return "-";
  if (p === 0) return "0";
  const neg = p < 0, a = Math.abs(p);
  let s: string;
  if (a >= 1e6 || a < 1e-15) s = a.toExponential(sig - 1);
  else if (a >= 1) s = trim(a.toFixed(Math.max(0, sig - 1 - Math.floor(Math.log10(a)))));
  else {
    let zeros = -Math.floor(Math.log10(a)) - 1;
    let n = Math.round(a * 10 ** (zeros + sig));
    if (n >= 10 ** sig) { zeros -= 1; n = Math.round(n / 10); }
    if (zeros < 0) return (neg ? "-" : "") + "1";
    const digits = trim(String(n).padStart(sig, "0"), true);
    if (zeros < 4) s = `0.${"0".repeat(zeros)}${digits}`;
    else s = `0.0${String(zeros).split("").map((d) => SUB[Number(d)]).join("")}${digits}`;
  }
  return neg ? `-${s}` : s;
}

function trim(s: string, digitsOnly = false) {
  if (digitsOnly) return s.replace(/0+$/, "") || "0";
  return s.includes(".") ? s.replace(/\.?0+$/, "") : s;
}

/** Visible time window: preset or wheel span, ending at `end` (or the live edge when null). */
export function timeWindow(dataStart: number, dataEnd: number, spanMs: number | null, end: number | null) {
  const full = Math.max(1000, dataEnd - dataStart);
  const span = spanMs == null ? full : Math.max(5000, Math.min(spanMs, full));
  const e = Math.min(dataEnd, Math.max(dataStart + span, end ?? dataEnd));
  return { start: e - span, end: e };
}

/** Zoom by `factor` (under 1 zooms in) around time `at`, keeping `at` under the cursor. */
export function zoomAt(start: number, end: number, at: number, factor: number) {
  const span = (end - start) * factor;
  const frac = (at - start) / (end - start);
  const s = at - frac * span;
  return { span, end: s + span };
}

export interface ChartSettings { yMode: YMode; zoom: ZoomPreset; interval: IntervalPick }
export const DEFAULT_SETTINGS: ChartSettings = { yMode: "auto", zoom: "all", interval: "auto" };

export function parseSettings(raw: string | null): ChartSettings {
  try {
    const o = JSON.parse(raw ?? "null") ?? {};
    return {
      yMode: (["auto", "levels", "log"] as const).includes(o.yMode) ? o.yMode : DEFAULT_SETTINGS.yMode,
      zoom: o.zoom in ZOOM_MS ? o.zoom : DEFAULT_SETTINGS.zoom,
      interval: o.interval === "auto" || (INTERVALS as readonly number[]).includes(o.interval) ? o.interval : DEFAULT_SETTINGS.interval,
    };
  } catch {
    return { ...DEFAULT_SETTINGS };
  }
}

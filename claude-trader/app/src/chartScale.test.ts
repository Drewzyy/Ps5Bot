import test from "node:test";
import assert from "node:assert/strict";
import { aggregate, pickInterval, yRange, yScale, levelSide, bodyRect, candleWidth, fmtPrice, timeWindow, zoomAt, parseSettings, MIN_CANDLE_W } from "./chartScale.ts";

test("aggregate builds OHLC per interval and skips bad prices", () => {
  const cs = aggregate([[1000, 5], [1500, 7], [1900, 4], [2100, 6], [2200, 0], [2300, NaN]], 1000);
  assert.deepEqual(cs, [{ t: 1000, o: 5, h: 7, l: 4, c: 4 }, { t: 2000, o: 6, h: 6, l: 6, c: 6 }]);
  assert.equal(aggregate([[3000, 1], [1000, 2]], 1000)[0].t, 1000);
});

test("pickInterval gives 30 to 80 candles", () => {
  for (const span of [45_000, 195_000, 600_000, 1_800_000, 3_600_000]) {
    const s = pickInterval(span);
    const n = span / s;
    assert.ok(n >= 30 && n <= 80, `span ${span} step ${s} gives ${n}`);
  }
  assert.equal(pickInterval(10_000), 1000);
});

const cs = [{ t: 0, o: 100, h: 104, l: 98, c: 102 }, { t: 1, o: 102, h: 106, l: 101, c: 105 }];

test("auto fit covers candles and entry with padding, ignores far levels", () => {
  const r = yRange(cs, 99, [50, 300], "auto", 0.1);
  assert.ok(r.lo < 98 && r.lo > 96, String(r.lo));
  assert.ok(r.hi > 106 && r.hi < 108, String(r.hi));
  assert.equal(levelSide(300, r), "above");
  assert.equal(levelSide(50, r), "below");
  assert.equal(levelSide(100, r), "in");
  const withEntry = yRange(cs, 90, [], "auto", 0);
  assert.equal(withEntry.lo, 90);
});

test("include levels widens the range to every level", () => {
  const r = yRange(cs, 99, [50, 300], "levels", 0);
  assert.equal(r.lo, 50);
  assert.equal(r.hi, 300);
});

test("flat data still gets a non-zero range", () => {
  const r = yRange([{ t: 0, o: 5e-7, h: 5e-7, l: 5e-7, c: 5e-7 }], 5e-7, [], "auto");
  assert.ok(r.hi > r.lo && r.lo > 0);
});

test("log scale is symmetric in ratio and inverts", () => {
  const r = yRange([], 1, [0.5, 2], "log", 0);
  assert.ok(r.log);
  assert.ok(Math.abs(r.lo - 0.5) < 1e-12 && Math.abs(r.hi - 2) < 1e-12);
  const { y, inv } = yScale(r, 0, 100);
  assert.ok(Math.abs(y(1) - 50) < 1e-9);
  assert.ok(Math.abs(inv(25) - Math.SQRT2) < 1e-9);
  const lin = yScale({ lo: 0, hi: 10, log: false }, 10, 110);
  assert.equal(lin.y(5), 60);
  assert.equal(lin.inv(60), 5);
});

test("candle body and width have minimum sizes", () => {
  assert.deepEqual(bodyRect(50, 50), { y: 49, h: 2 });
  assert.deepEqual(bodyRect(40, 60), { y: 40, h: 20 });
  assert.equal(candleWidth(100, 3_600_000, 1000), MIN_CANDLE_W);
  assert.ok(candleWidth(800, 60_000, 1000) > MIN_CANDLE_W);
});

test("price text for tiny and normal prices", () => {
  assert.equal(fmtPrice(0.00000059), "0.0₆59");
  assert.equal(fmtPrice(0.000000591234), "0.0₆5912");
  assert.equal(fmtPrice(0.0000000000123), "0.0₁₀123");
  assert.equal(fmtPrice(0.0123), "0.0123");
  assert.equal(fmtPrice(0.00099999), "0.001");
  assert.equal(fmtPrice(1.5), "1.5");
  assert.equal(fmtPrice(123.456), "123.5");
  assert.equal(fmtPrice(0), "0");
});

test("time window and wheel zoom", () => {
  assert.deepEqual(timeWindow(0, 100_000, null, null), { start: 0, end: 100_000 });
  assert.deepEqual(timeWindow(0, 100_000, 60_000, null), { start: 40_000, end: 100_000 });
  assert.deepEqual(timeWindow(0, 100_000, 60_000, 10_000), { start: 0, end: 60_000 });
  const z = zoomAt(0, 100, 50, 0.5);
  assert.equal(z.span, 50);
  assert.equal(z.end, 75);
});

test("settings parse with fallbacks", () => {
  assert.deepEqual(parseSettings(null), { yMode: "auto", zoom: "all", interval: "auto" });
  assert.deepEqual(parseSettings('{"yMode":"log","zoom":"5m","interval":15000}'), { yMode: "log", zoom: "5m", interval: 15000 });
  assert.deepEqual(parseSettings('{"yMode":"x","zoom":"9m","interval":7}'), { yMode: "auto", zoom: "all", interval: "auto" });
  assert.deepEqual(parseSettings("{bad"), { yMode: "auto", zoom: "all", interval: "auto" });
});

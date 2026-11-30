import test from "node:test";
import assert from "node:assert/strict";
import { block0Line, deployerHeadline, pText, ratePair, sweepSetting, sweepVerdict, tierClass, tierLabel } from "./insightsText.ts";
import type { DeployerView, SweepResult } from "./types.ts";

const dep = (o: Partial<DeployerView>): DeployerView => ({ enabled: true, building: false, historyDays: 5, daysNeeded: 3, creators: 10, launches: 80, bonds: 6, proven: 1, good: 2, blocked: 1, rows: [], gradRate24hPct: null, note: "", ...o });

test("the deployer table says building until there is history", () => {
  assert.match(deployerHeadline(dep({ building: true, historyDays: 1.2 })), /Building: 1\.2 of 3 days/);
  assert.match(deployerHeadline(dep({})), /1 proven, 2 good, 1 blocked/);
  assert.match(deployerHeadline(dep({ enabled: false })), /off/);
});

test("tiers have plain labels and colours", () => {
  assert.equal(tierLabel("proven"), "Proven");
  assert.equal(tierClass("blocked"), "blocked");
  assert.equal(tierClass("proven"), "picked");
  assert.match(ratePair({ lifetimeRatePct: 45, recentRatePct: 60, recentLaunches: 3 }), /45% all time, 60% last 30 days/);
  assert.match(ratePair({ lifetimeRatePct: 45, recentRatePct: 0, recentLaunches: 0 }), /no launch in 30 days/);
});

test("the block 0 lines handle empty and full periods", () => {
  assert.match(block0Line({ label: "After", days: 0, coins: 0, measured: 0, bundledPct: null, meanBlock0SupplyPct: null, medianFirstBuyOffsetSlots: null, graduationPct: null }), /no coins logged yet/);
  assert.match(block0Line({ label: "Before", days: 2, coins: 20, measured: 20, bundledPct: 50, meanBlock0SupplyPct: 12.3, medianFirstBuyOffsetSlots: 1, graduationPct: 5 }), /bundled in the creation block 50\.0%/i);
});

const sweep = (o: Partial<SweepResult>): SweepResult => ({ lane: "breakout", name: "Breakout", trades: 80, tests: 378, alpha: 0.05, baseline: { trailPct: 25, hardPct: -30, timeMin: 10 }, baselineMeanRetPct: 1, baselineExpectancySol: 0.001, rows: [], survivors: 0, suggested: null, status: "no better setting", note: "n", builtMs: 0, ...o });

test("a sweep verdict is advice, never an instruction to apply", () => {
  const none = sweepVerdict(sweep({}));
  assert.match(none, /No setting is reliably better/);
  const row = { trailPct: 20, hardPct: -25, timeMin: 5, trades: 80, winRatePct: 40, meanRetPct: 4, expectancySol: 0.004, diffPct: 3, pRaw: 0.0001, pHolm: 0.02, holdoutDiffPct: 2, survives: true };
  const yes = sweepVerdict(sweep({ suggested: row, survivors: 4, status: "suggested" }));
  assert.match(yes, /Suggested: trail 20%, hard stop -25%, time stop 5 min/);
  assert.match(yes, /nothing is applied for you/);
  assert.equal(sweepVerdict(sweep({ status: "not enough trades", note: "The lane made 5 trades" })), "The lane made 5 trades");
  assert.equal(sweepSetting(row), "trail 20%, hard stop -25%, time stop 5 min");
  assert.equal(pText(0.00001), "under 0.0001");
});

test("no text of the new panels uses an em dash", () => {
  const all = [deployerHeadline(dep({ building: true })), deployerHeadline(dep({})), tierLabel("new"), sweepVerdict(sweep({})), block0Line({ label: "x", days: 1, coins: 1, measured: 1, bundledPct: 1, meanBlock0SupplyPct: 1, medianFirstBuyOffsetSlots: 1, graduationPct: 1 })];
  for (const s of all) assert.ok(!s.includes("—"));
});

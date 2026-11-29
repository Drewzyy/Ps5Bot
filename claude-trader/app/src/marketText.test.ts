import test from "node:test";
import assert from "node:assert/strict";
import { factorSign, isBetaSize, metaCoinLabel, modeEffect } from "./marketText.ts";

test("the chip says what each mode does and never claims Hot raises the size", () => {
  const cold = modeEffect({ mode: "cold", pausedLanes: ["quick-scalp", "meta-beta"] });
  assert.match(cold, /half the trade size/);
  assert.match(cold, /2 fresh-launch lanes paused \(quick-scalp, meta-beta\)/);
  assert.match(modeEffect({ mode: "hot", pausedLanes: [] }), /never raises the size above the configured maximum/);
  assert.equal(modeEffect({ mode: "normal", pausedLanes: [] }), "Normal: nothing is changed.");
});

test("factor signs", () => {
  assert.deepEqual([factorSign(1), factorSign(-1), factorSign(0)], ["+1", "-1", "0"]);
});

test("meta coin labels and the beta size line", () => {
  const runner = { mint: "a", symbol: "CYBER", mcapSol: 600, runnerPct: 100, isRunner: true, gaining: true };
  const beta = { mint: "b", symbol: "DOG", mcapSol: 48, runnerPct: 8.0, isRunner: false, gaining: false };
  const big = { mint: "c", symbol: "APE", mcapSol: 140, runnerPct: 23.3, isRunner: false, gaining: false };
  assert.equal(metaCoinLabel(runner), "CYBER runner rising");
  assert.equal(metaCoinLabel(beta), "DOG 8%");
  assert.deepEqual([isBetaSize(runner), isBetaSize(beta), isBetaSize(big)], [false, true, false]);
});

test("no em dashes in the texts the screen shows", () => {
  const all = [modeEffect({ mode: "cold", pausedLanes: ["a"] }), modeEffect({ mode: "hot", pausedLanes: [] }), modeEffect({ mode: "normal", pausedLanes: [] })].join(" ");
  assert.ok(!all.includes("—"));
});

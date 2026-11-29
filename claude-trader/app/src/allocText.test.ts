import test from "node:test";
import assert from "node:assert/strict";
import { effectText, rangeText, statusClass, statusLabel, weightText } from "./allocText.ts";

test("weights read as percents, and a zero weight reads as paused", () => {
  assert.equal(weightText(1), "100%");
  assert.equal(weightText(0.05), "5%");
  assert.equal(weightText(0), "paused");
});

test("statuses have plain labels and the right colours", () => {
  assert.equal(statusLabel("winning"), "Winning");
  assert.equal(statusLabel("probing"), "Testing again");
  assert.equal(statusClass("winning"), "picked");
  assert.equal(statusClass("paused"), "blocked");
  assert.equal(statusClass("exploring"), "checking");
});

test("the effect line says what the lane may do", () => {
  assert.match(effectText({ weight: 0.5, sizeSol: 0.05, maxOpen: 2 }), /0\.050 SOL at a time, at most 2 open/);
  assert.match(effectText({ weight: 0, sizeSol: 0, maxOpen: 0 }), /No new entries/);
  assert.equal(rangeText(1.234, 5.5), "+1.2% to +5.5%");
  assert.equal(rangeText(null, 5), "n/a");
});

test("no text on the allocator card uses an em dash", () => {
  for (const s of [weightText(0.3), statusLabel("exploring"), effectText({ weight: 1, sizeSol: 0.1, maxOpen: 3 }), rangeText(-1, 2)]) assert.ok(!s.includes("—"));
});

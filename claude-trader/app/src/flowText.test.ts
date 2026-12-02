import test from "node:test";
import assert from "node:assert/strict";
import { exploreText, lastTradeText, perDayText, quietText, sortLanes, topBlockerText } from "./flowText.ts";
import type { LaneFlow } from "./types.ts";

const lane = (o: Partial<LaneFlow> = {}): LaneFlow => ({ lane: "grad-confirm", name: "Graduation confirm", on: true, offReason: "", trades24h: 0, trades6h: 0, lastTradeMs: 0, turnedDown: 0, blockers: [], explore: [], ...o });

test("trades per day against the goal", () => {
  assert.equal(perDayText({ total24h: 12, target: 30 }), "12 paper trades in the last 24 hours, 18 under the goal of 30.");
  assert.equal(perDayText({ total24h: 30, target: 30 }), "30 paper trades in the last 24 hours, the goal of 30 is met.");
  assert.equal(perDayText({ total24h: 1, target: 30 }), "1 paper trade in the last 24 hours, 29 under the goal of 30.");
  assert.equal(perDayText({ total24h: 4, target: 0 }), "4 paper trades in the last 24 hours.");
});

test("the biggest blocker of a lane in one sentence", () => {
  assert.equal(topBlockerText(lane({ turnedDown: 20, blockers: [{ gate: "Buyers # (needs #)", count: 15 }] })), "Buyers # (needs #): 15 coins (75% of the 20 turned down)");
  assert.equal(topBlockerText(lane({ offReason: "Switched off" })), "Switched off");
  assert.equal(topBlockerText(lane()), "No coin reached this lane's rules yet.");
  assert.equal(topBlockerText(lane({ trades24h: 3 })), "Nothing was turned down that the app recorded.");
});

test("a quiet lane is named, a lane that is off is not", () => {
  assert.equal(quietText(lane(), 6), "No trade in 24 hours.");
  assert.equal(quietText(lane({ trades24h: 4 }), 6), "No trade in the last 6 hours.");
  assert.equal(quietText(lane({ trades24h: 4, trades6h: 1 }), 6), "");
  assert.equal(quietText(lane({ on: false }), 6), "");
});

test("exploration steps are told with the gate and the numbers", () => {
  assert.equal(exploreText(lane()), "");
  assert.equal(exploreText(lane({ explore: [{ id: 1, ts: 0, key: "k", label: "Buyers needed", before: 6, after: 5 }, { id: 2, ts: 0, key: "k2", label: "Largest share (%)", before: 10, after: 10.5 }] })), "2 exploration step(s): Largest share (%) 10 to 10.5.");
});

test("times and sorting", () => {
  assert.equal(lastTradeText(1_000_000, 0), "never");
  assert.equal(lastTradeText(1_000_000, 1_000_000 - 30_000), "30 s ago");
  assert.equal(lastTradeText(1_000_000_000, 1_000_000_000 - 7_200_000), "2 h ago");
  assert.deepEqual(sortLanes([lane({ name: "B", trades24h: 1 }), lane({ name: "A", trades24h: 1 }), lane({ name: "C", trades24h: 9 })]).map((l) => l.name), ["C", "A", "B"]);
});

import test from "node:test";
import assert from "node:assert/strict";
import { autoInstallDecision, readAutoInstall, doneText, AUTO_KEY } from "./autoUpdate.ts";

const base = { enabled: true, phase: "ready", version: "0.2.0", openPositions: 0, checkCount: 1, failedAtCheck: null as number | null };

test("installs when a signed update is ready and no position is open", () => {
  assert.equal(autoInstallDecision(base), "install");
});

test("waits while any position is open, then installs the moment the last one closes, and never sells to make room", () => {
  assert.equal(autoInstallDecision({ ...base, openPositions: 2 }), "wait");
  assert.equal(autoInstallDecision({ ...base, openPositions: 1 }), "wait");
  assert.equal(autoInstallDecision({ ...base, openPositions: 0 }), "install");
});

test("does nothing when the switch is off, nothing is ready, or no version is known", () => {
  assert.equal(autoInstallDecision({ ...base, enabled: false }), "skip");
  for (const phase of ["idle", "checking", "uptodate", "downloading", "installing", "closing", "confirm", "error"]) assert.equal(autoInstallDecision({ ...base, phase }), "skip", phase);
  assert.equal(autoInstallDecision({ ...base, version: "" }), "skip");
});

test("a failed install is retried at the next check and does not loop", () => {
  assert.equal(autoInstallDecision({ ...base, failedAtCheck: 1, checkCount: 1 }), "skip");
  assert.equal(autoInstallDecision({ ...base, failedAtCheck: 1, checkCount: 2 }), "install");
});

test("the switch is on by default and off only when the person turned it off", () => {
  assert.equal(readAutoInstall(null), true);
  assert.equal(readAutoInstall({ getItem: () => null }), true);
  assert.equal(readAutoInstall({ getItem: (k) => (k === AUTO_KEY ? "off" : null) }), false);
  assert.equal(readAutoInstall({ getItem: () => { throw new Error("blocked"); } }), true);
  assert.equal(doneText("0.2.0"), "Updated to v0.2.0 by itself");
});

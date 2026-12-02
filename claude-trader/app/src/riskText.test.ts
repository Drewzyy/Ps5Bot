import test from "node:test";
import assert from "node:assert/strict";
import { command, confirmBody, dashboardLossLimit, lossLimitHelp, needsConfirm, OFF_STILL_ON, PAPER_NOTE } from "./riskText.ts";

test("the dashboard says off clearly when the limit is off", () => {
  assert.equal(dashboardLossLimit(false, 7.5), "off");
  assert.equal(dashboardLossLimit(true, 7.5), "7.5%");
  assert.equal(dashboardLossLimit(undefined, 7.5), "7.5%", "an older config without the flag counts as on");
});

test("live mode needs a confirmation to turn the limit off, paper does not, and on never does", () => {
  assert.equal(needsConfirm("live", false), true);
  assert.equal(needsConfirm("paper", false), false);
  assert.equal(needsConfirm("live", true), false);
  assert.equal(needsConfirm("paper", true), false);
});

test("the command word follows the choice", () => {
  assert.equal(command(true, false), "on");
  assert.equal(command(false, false), "off");
  assert.equal(command(false, true), "off-confirmed");
});

test("the confirm text states the risk and what stays on, in plain words with no em dash", () => {
  const t = confirmBody(7.5).join(" ");
  assert.match(t, /real money/);
  assert.match(t, /7\.5%/);
  assert.match(t, /kill switch/);
  assert.ok(!t.includes("—"));
  assert.ok(!OFF_STILL_ON.includes("—") && !PAPER_NOTE.includes("—"));
});

test("the help line says what is on", () => {
  assert.match(lossLimitHelp(true, 7.5, "paper"), /7\.5%/);
  assert.match(lossLimitHelp(false, 7.5, "paper"), /pretend/);
  assert.match(lossLimitHelp(false, 7.5, "live"), /Other limits still apply/);
});

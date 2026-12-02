import test from "node:test";
import assert from "node:assert/strict";
import { expandWord, noMatchText, normalize, searchEntries } from "./settingsSearch.ts";
import type { SearchEntry } from "./settingsSearch.ts";

const e = (id: string, title: string, where: string, text = "", keywords = ""): SearchEntry => ({ id, title, where, text, keywords, target: { view: "advanced", anchor: id } });

const ENTRIES: SearchEntry[] = [
  e("loss", "Daily loss limit", "Simple", "Stops trading after a bad day", "drawdown"),
  e("hard", "Hard stop (%)", "Advanced > Selling rules", "Sells everything when the price falls this far"),
  e("soft", "Soft stop (%)", "Advanced > Selling rules", "Sells if the price does not recover"),
  e("trail", "Trailing stop (%)", "Advanced > Selling rules", "Follows the price up and sells on a drop"),
  e("fee", "Fees per side (%)", "Advanced > Risk and fees", "The cost of each trade"),
  e("prio", "Priority fee (SOL)", "Advanced > Risk and fees", "Extra fee that makes a trade land faster"),
  e("helius", "Helius key", "Simple > Connections", "A free key that gives the app a steadier line"),
  e("obs", "Obsidian notes", "Simple > Connections", "Writes your trades into your vault", "markdown"),
  e("dark", "Appearance", "Simple", "Light, dark or system"),
  e("size", "Trade size", "Simple", "How much each trade uses"),
];

const ids = (q: string) => searchEntries(ENTRIES, q).map((x) => x.id);

test("normalize lowercases and trims", () => {
  assert.equal(normalize("  Hard   STOP "), "hard stop");
});

test("case does not matter", () => {
  assert.deepEqual(ids("HELIUS"), ids("helius"));
  assert.ok(ids("HeLiUs").includes("helius"));
});

test("partial words match", () => {
  assert.ok(ids("obsid").includes("obs"));
  assert.ok(ids("trail").includes("trail"));
  assert.ok(ids("hel").includes("helius"));
});

test("loss finds the daily loss limit first", () => {
  assert.equal(ids("loss")[0], "loss");
});

test("fee finds fees and the priority fee", () => {
  const r = ids("fee");
  assert.ok(r.includes("fee") && r.includes("prio"));
});

test("stop finds hard stop, soft stop and trailing stop", () => {
  const r = ids("stop");
  for (const x of ["hard", "soft", "trail"]) assert.ok(r.includes(x), x);
});

test("trailing is a synonym of stop: it also finds the hard and soft stops", () => {
  const r = ids("trailing");
  assert.equal(r[0], "trail");
  assert.ok(r.includes("hard") && r.includes("soft"));
});

test("key finds the Helius key by synonym", () => {
  assert.ok(ids("key").includes("helius"));
  assert.ok(ids("api").includes("helius"), "api is a synonym of key");
});

test("obsidian and its synonyms find the Obsidian connector", () => {
  assert.ok(ids("obsidian").includes("obs"));
  assert.ok(ids("vault").includes("obs"));
});

test("a synonym ranks below a real word match", () => {
  const r = ids("size");
  assert.equal(r[0], "size");
});

test("every word of the query must match", () => {
  assert.deepEqual(ids("hard stop"), ["hard"].concat(ids("hard stop").slice(1)));
  assert.deepEqual(ids("helius zzz"), []);
});

test("dark finds Appearance through its text", () => {
  assert.ok(ids("dark").includes("dark"));
});

test("an empty query lists nothing and no match says so", () => {
  assert.deepEqual(ids(""), []);
  assert.deepEqual(ids("qqqq"), []);
  assert.equal(noMatchText("qqqq "), "Nothing found for qqqq");
});

test("expandWord keeps the word and adds its group", () => {
  const x = expandWord("Stop");
  assert.ok(x.includes("stop") && x.includes("trailing") && x.includes("hard stop"));
  assert.deepEqual(expandWord(""), []);
});

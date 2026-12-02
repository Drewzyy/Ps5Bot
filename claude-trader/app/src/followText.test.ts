import test from "node:test";
import assert from "node:assert/strict";
import { accountChip, agoText, budgetText, cleanHandle, EMPTY_DIRECTIONS, namedText, recordText, signalChip, signalChipText, signalStatus } from "./followText.ts";
import type { FollowAccount, FollowSignal } from "./types.ts";

const NOW = 1_800_000_000_000;
const acct = (o: Partial<FollowAccount> = {}): FollowAccount => ({ handle: "kolacct", addedMs: 0, source: "user", muted: false, mutedAuto: false, mutedMs: 0, muteNote: "", lastPollMs: 0, lastOkMs: 0, lastError: "", postsSeen: 0, signals: 0, skipped: 0, untracked: 0, judged: 0, hits: 0, misses: 0, flats: 0, hitRatePct: 0, avgEndPct: 0, lastSignalMs: 0, points: 3, verdict: "", ...o });
const sig = (o: Partial<FollowSignal> = {}): FollowSignal => ({ id: 1, ts: NOW, handle: "kolacct", postId: "1", postUrl: "https://x.com/kolacct/status/1", postText: "$CAT", postMs: NOW - 60_000, kind: "ticker", mint: "M", symbol: "CAT", theme: "", state: "open", skipReason: "", price0: 1, mcap0: 30, preRisePct: null, points: 3, outcome: "", peakPct: 0, lowPct: 0, endPct: 0, resolvedMs: 0, tradeId: 0, ...o });

test("ages read in plain words", () => {
  assert.equal(agoText(NOW, NOW - 20_000), "just now");
  assert.equal(agoText(NOW, NOW - 5 * 60_000), "5 min ago");
  assert.equal(agoText(NOW, NOW - 3 * 3_600_000), "3 h ago");
  assert.equal(agoText(NOW, NOW - 3 * 86_400_000), "3 days ago");
  assert.equal(agoText(NOW, 0), "never");
});

test("a signal says what the post named", () => {
  assert.equal(namedText(sig()), "$CAT (by its ticker)");
  assert.equal(namedText(sig({ kind: "ca" })), "$CAT (by its address)");
  assert.equal(namedText(sig({ kind: "theme", theme: "cyber", symbol: "" })), 'the theme "cyber"');
  assert.equal(namedText(sig({ symbol: "" })), "a coin (by its ticker)");
});

test("a signal's status: open with the minutes left, skipped, judged, not tracked", () => {
  assert.match(signalStatus(sig(), NOW), /Open: \+3\.0 points for the coin, judged in 29 min/);
  assert.match(signalStatus(sig({ skipReason: "the coin already rose 80%" }), NOW), /^Skipped: the coin already rose 80%\. Still tracked/);
  assert.match(signalStatus(sig({ state: "judged", outcome: "hit", peakPct: 72, lowPct: -4, endPct: 40 }), NOW), /Went up 50% or more \(peak \+72%, low -4%, \+40% at the end\)/);
  assert.match(signalStatus(sig({ state: "judged", outcome: "miss", peakPct: 3, lowPct: -61, endPct: -55 }), NOW), /Went down 50% or more/);
  assert.match(signalStatus(sig({ state: "judged", outcome: "flat" }), NOW), /Stayed in between/);
  assert.match(signalStatus(sig({ state: "unknown" }), NOW), /not judged/);
  assert.equal(signalStatus(sig({ state: "untracked", skipReason: "$AAA matches 2 live coins" }), NOW), "$AAA matches 2 live coins");
  assert.deepEqual([signalChip(sig({ state: "judged", outcome: "hit" })), signalChip(sig({ state: "judged", outcome: "miss" })), signalChip(sig()), signalChip(sig({ skipReason: "x" }))], ["picked", "blocked", "checking", "blocked"]);
  assert.deepEqual([signalChipText(sig({ state: "judged", outcome: "flat" })), signalChipText(sig({ state: "untracked" })), signalChipText(sig({ skipReason: "x" })), signalChipText(sig())], ["Flat", "Not tracked", "Skipped", "Open"]);
});

test("an account's record and chip", () => {
  assert.equal(recordText(acct()), "No signals yet");
  assert.equal(recordText(acct({ signals: 3 })), "3 signal(s), none judged yet");
  assert.equal(recordText(acct({ signals: 12, judged: 10, hits: 6, hitRatePct: 60, avgEndPct: 12 })), "6 of 10 went up 50% (60%), average +12%");
  assert.deepEqual(accountChip(acct()), { cls: "checking", text: "Too few to rate" });
  assert.deepEqual(accountChip(acct({ judged: 12, hitRatePct: 58, avgEndPct: 8 })), { cls: "picked", text: "Good record" });
  assert.deepEqual(accountChip(acct({ judged: 12, hitRatePct: 40, avgEndPct: 8 })), { cls: "checking", text: "Average" });
  assert.deepEqual(accountChip(acct({ muted: true, mutedAuto: true })), { cls: "blocked", text: "Muted automatically" });
  assert.deepEqual(accountChip(acct({ muted: true })), { cls: "blocked", text: "Muted" });
});

test("the page budget says the share and the pace", () => {
  const t = budgetText({ pagesHour: 12, pagesBudget: 48, sharePct: 40, minPollMins: 10, accounts: [acct(), acct({ handle: "b" }), acct({ handle: "c", muted: true })] });
  assert.match(t, /12 of 48 pages this hour \(40% of the hourly budget\)/);
  assert.match(t, /at most every 10 minutes, so 2 account\(s\) use about 12 pages an hour/);
});

test("handles are cleaned and reserved words are refused", () => {
  assert.equal(cleanHandle("@CryptoKing"), "cryptoking");
  assert.equal(cleanHandle(" https://x.com/CryptoKing/status/1?s=2 "), "cryptoking");
  assert.equal(cleanHandle("twitter.com/some_one"), "some_one");
  for (const bad of ["", "@", "home", "has space", "waytoolonghandle_xx", "a-b"]) assert.equal(cleanHandle(bad), null, bad);
});

test("the empty list explains why it is empty, says nothing about copying and uses no em dash", () => {
  assert.match(EMPTY_DIRECTIONS, /empty on purpose/);
  assert.match(EMPTY_DIRECTIONS, /Auto-discover/);
  assert.ok(!EMPTY_DIRECTIONS.includes("—") && !EMPTY_DIRECTIONS.includes("–"));
});

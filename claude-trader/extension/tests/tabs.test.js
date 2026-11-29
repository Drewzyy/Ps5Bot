// Bot tabs: the extension closes only the tabs it opened itself, hands a tab over once you touch it, and remembers its
// list across a worker restart. A fake Chrome and a fake clock.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import { createTabKeeper, tabRules, stillOurs } from "../lib/tabkeeper.js";
import { requiredPages, requiredNow, planOpen, checklist, summary } from "../lib/pages.js";
import { createXRunner } from "../xrunner.js";

const M1 = "So11111111111111111111111111111111111111112";
const M2 = "7GCihgDB8fe6KNjn2MYtkzZcRjQy3t9GHdC8uHYmW2hr";
const MIN = 60_000;

function fakeChrome() {
  const tabs = new Map();
  let next = 100;
  const removed = [];
  const chrome = {
    tabs: {
      async create({ url, active = true }) {
        const t = { id: next++, url, active, windowId: 1 };
        tabs.set(t.id, t);
        return { ...t };
      },
      async get(id) {
        if (!tabs.has(id)) throw new Error("No tab with id");
        return { ...tabs.get(id) };
      },
      async update(id, p) {
        if (!tabs.has(id)) throw new Error("No tab with id");
        Object.assign(tabs.get(id), p);
        return { ...tabs.get(id) };
      },
      async remove(id) {
        if (!tabs.has(id)) throw new Error("No tab with id");
        tabs.delete(id);
        removed.push(id);
      },
      async query({ active, windowId } = {}) {
        return [...tabs.values()].filter((t) => (active === undefined || t.active === active) && (windowId === undefined || t.windowId === windowId)).map((t) => ({ ...t }));
      },
      async sendMessage() {
        throw new Error("no content script");
      },
    },
  };
  // the user's own tab, open before the bot started
  const user = (url, extra = {}) => {
    const t = { id: next++, url, active: false, windowId: 1, ...extra };
    tabs.set(t.id, t);
    return t.id;
  };
  return { chrome, tabs, removed, user };
}

function sessionStore() {
  const data = {};
  return { data, get: async (k) => (data[k] === undefined ? undefined : JSON.parse(JSON.stringify(data[k]))), set: async (k, v) => void (data[k] = JSON.parse(JSON.stringify(v))) };
}

function setup() {
  const f = fakeChrome();
  const store = sessionStore();
  const clock = { t: 1_000_000 };
  const released = [];
  const mk = () => createTabKeeper({ chrome: f.chrome, store, now: () => clock.t, onRelease: (r) => released.push(r.id) });
  return { ...f, store, clock, released, keeper: mk(), mk };
}
const rules = tabRules({});

test("defaults: close idle tabs on, X tab after 3 minutes, pages after 10, charts closed when the position closes", () => {
  assert.deepEqual(tabRules({}), { closeIdle: true, xIdleMin: 3, pageIdleMin: 10, closeDex: true });
  assert.deepEqual(tabRules({ closeIdleTabs: false, xTabIdleMin: 5, pageIdleMin: 0, closeTabOnClose: false }), { closeIdle: false, xIdleMin: 5, pageIdleMin: 10, closeDex: false });
  assert.equal(tabRules({ xTabIdleMin: "junk" }).xIdleMin, 3);
});

test("never closes the user's own tabs, even ones on the same pages", async () => {
  const s = setup();
  const own = [s.user("https://pump.fun/"), s.user("https://x.com/home"), s.user(`https://dexscreener.com/solana/${M1}`)];
  const bot = await s.chrome.tabs.create({ url: "https://pump.fun/", active: false });
  await s.keeper.track(bot.id, { kind: "page", pageId: "pump-home", url: "https://pump.fun/" });
  s.clock.t += 60 * MIN;
  await s.keeper.sweep({ rules, required: new Set(), held: new Set(), xBusy: false });
  await s.keeper.closeMint(M1);
  await s.keeper.closeAll();
  for (const id of own) assert.ok(s.tabs.has(id), `user tab ${id} is still open`);
  assert.deepEqual(s.removed, [bot.id]);
  // a tab id the keeper never saw is refused outright
  assert.equal(await s.keeper.closeTab(own[0]), false);
  assert.ok(s.tabs.has(own[0]));
});

test("a bot tab you click, focus or send elsewhere is handed over and never closed", async () => {
  const s = setup();
  const a = await s.chrome.tabs.create({ url: "https://pump.fun/", active: false });
  const b = await s.chrome.tabs.create({ url: `https://dexscreener.com/solana/${M1}`, active: false });
  const c = await s.chrome.tabs.create({ url: "https://x.com/home", active: false });
  const d = await s.chrome.tabs.create({ url: "https://pump.fun/", active: false });
  await s.keeper.track(a.id, { kind: "page", pageId: "pump-home", url: a.url });
  await s.keeper.track(b.id, { kind: "dex", pageId: `dex-${M1}`, mint: M1, url: b.url });
  await s.keeper.track(c.id, { kind: "x", pageId: "x", url: c.url });
  await s.keeper.track(d.id, { kind: "page", pageId: "pump-home", url: d.url });

  await s.keeper.onActivated({ tabId: a.id }); // you clicked it
  await s.keeper.onUpdated(b.id, { url: "https://www.google.com/search?q=cat" }); // you went somewhere else in it
  s.tabs.get(c.id).active = true;
  await s.keeper.onFocus(1); // its window got focus while it was the active tab
  await s.keeper.onUpdated(d.id, { url: "https://pump.fun/board" }); // same site: still the bot's

  assert.deepEqual((await s.keeper.list()).map((r) => r.id), [d.id]);
  assert.deepEqual(s.released.sort(), [a.id, b.id, c.id].sort());
  s.clock.t += 60 * MIN;
  await s.keeper.sweep({ rules, required: new Set(), held: new Set(), xBusy: false });
  await s.keeper.closeAll();
  assert.ok(s.tabs.has(a.id) && s.tabs.has(b.id) && s.tabs.has(c.id), "handed-over tabs stay open");
  assert.deepEqual(s.removed, [d.id]);
});

test("a tab that is active, or on another site, at closing time is handed over instead of closed", async () => {
  const s = setup();
  const a = await s.chrome.tabs.create({ url: "https://pump.fun/", active: false });
  const b = await s.chrome.tabs.create({ url: "https://pump.fun/", active: false });
  await s.keeper.track(a.id, { kind: "page", pageId: "pump-home", url: a.url });
  await s.keeper.track(b.id, { kind: "page", pageId: "pump-home", url: b.url });
  s.tabs.get(a.id).active = true; // missed the event
  s.tabs.get(b.id).url = "https://mail.example.com/"; // missed the event
  await s.keeper.closeAll();
  assert.deepEqual(s.removed, []);
  assert.deepEqual(await s.keeper.list(), []);
  assert.equal(stillOurs({ kind: "dex", mint: M1 }, `https://dexscreener.com/solana/${M2}`), false);
  assert.equal(stillOurs({ kind: "x", host: "x.com" }, "https://x.com/i/flow/login"), true);
});

test("the X tab closes after 3 idle minutes with no job, and the reader opens a new one on the next job", async () => {
  const s = setup();
  const session = {};
  let busy = false;
  const runner = createXRunner({
    chrome: s.chrome,
    ask: async () => ({}),
    connected: () => true,
    now: () => s.clock.t,
    sleep: async (ms) => void (s.clock.t += ms), // a job with no data waits its 28 s on the fake clock
    rand: () => 0,
    getSettings: () => ({ enabled: true, known: true, pace: {} }),
    store: { get: async (k) => session[k], set: async (k, v) => void (session[k] = v) },
    onTab: (what, id, url) => (what === "opened" ? s.keeper.track(id, { kind: "x", pageId: "x", url }) : s.keeper.used(id)),
  });
  const job = (n) => ({ id: `j${n}`, kind: "profile", key: `cat${n}`, handle: `cat${n}`, url: `https://x.com/cat${n}` });
  await runner.runJob(job(1));
  await s.keeper.idle();
  const first = session.xTab;
  assert.ok(s.tabs.has(first));
  assert.equal((await s.keeper.list())[0].kind, "x");

  // 2 minutes: still open; busy at 4 minutes: still open
  s.clock.t += 2 * MIN;
  await s.keeper.sweep({ rules, xBusy: busy });
  assert.ok(s.tabs.has(first));
  s.clock.t += 2 * MIN;
  busy = true;
  await s.keeper.sweep({ rules, xBusy: busy });
  assert.ok(s.tabs.has(first), "never closed while a job runs");
  // idle again: closed
  busy = false;
  await s.keeper.sweep({ rules, xBusy: busy });
  assert.ok(!s.tabs.has(first), "closed after 3 idle minutes");
  // the reader finds its tab gone and opens a fresh one on the next job
  await runner.runJob(job(2));
  await s.keeper.idle();
  assert.notEqual(session.xTab, first);
  assert.ok(s.tabs.has(session.xTab));
  assert.equal(s.tabs.get(session.xTab).active, false, "opened in the background");
  assert.deepEqual((await s.keeper.list()).map((r) => r.id), [session.xTab]);
  // a job keeps it fresh
  s.clock.t += 2 * MIN;
  await runner.runJob(job(3));
  await s.keeper.idle();
  s.clock.t += 2 * MIN;
  await s.keeper.sweep({ rules, xBusy: false });
  assert.ok(s.tabs.has(session.xTab), "used 2 minutes ago");
  // with the setting off nothing idle is closed
  s.clock.t += 60 * MIN;
  await s.keeper.sweep({ rules: tabRules({ closeIdleTabs: false }), xBusy: false });
  assert.ok(s.tabs.has(session.xTab));
});

test("a chart tab closes when its position closes; another coin's chart and your own chart stay", async () => {
  const s = setup();
  const mine = s.user(`https://dexscreener.com/solana/${M1}`);
  const c1 = await s.chrome.tabs.create({ url: `https://dexscreener.com/solana/${M1}`, active: false });
  const c2 = await s.chrome.tabs.create({ url: `https://dexscreener.com/solana/${M2}`, active: false });
  await s.keeper.track(c1.id, { kind: "dex", pageId: `dex-${M1}`, mint: M1, url: c1.url });
  await s.keeper.track(c2.id, { kind: "dex", pageId: `dex-${M2}`, mint: M2, url: c2.url });
  assert.equal(await s.keeper.closeMint(M1), 1);
  assert.ok(!s.tabs.has(c1.id) && s.tabs.has(c2.id) && s.tabs.has(mine));
  // the sweep catches a close it missed (worker asleep), but only once positions are known
  await s.keeper.sweep({ rules, held: null });
  assert.ok(s.tabs.has(c2.id), "positions not known yet: charts are left alone");
  await s.keeper.sweep({ rules, held: new Set([M2]) });
  assert.ok(s.tabs.has(c2.id), "still held");
  await s.keeper.sweep({ rules: tabRules({ closeTabOnClose: false }), held: new Set() });
  assert.ok(s.tabs.has(c2.id), "setting off: kept");
  await s.keeper.sweep({ rules, held: new Set() });
  assert.ok(!s.tabs.has(c2.id));
  assert.ok(s.tabs.has(mine));
});

test("the list survives a worker restart (storage.session), and the new worker closes the old tabs", async () => {
  const s = setup();
  const x = await s.chrome.tabs.create({ url: "https://x.com/cat", active: false });
  const p = await s.chrome.tabs.create({ url: "https://pump.fun/", active: false });
  await s.keeper.track(x.id, { kind: "x", pageId: "x", url: x.url });
  await s.keeper.track(p.id, { kind: "page", pageId: "pump-home", url: p.url });
  const own = s.user("https://pump.fun/");
  // the worker sleeps; a new one starts with nothing in memory
  const fresh = s.mk();
  assert.deepEqual((await fresh.list()).map((r) => r.id), [x.id, p.id]);
  s.clock.t += 4 * MIN;
  await fresh.sweep({ rules, required: new Set(["pump-home"]) });
  assert.ok(!s.tabs.has(x.id), "the X tab idle time counted across the restart");
  assert.ok(s.tabs.has(p.id), "still required by the checklist");
  s.clock.t += 7 * MIN;
  await fresh.sweep({ rules, required: new Set() });
  assert.ok(!s.tabs.has(p.id));
  assert.ok(s.tabs.has(own));
  // a tab closed by hand is forgotten
  const q = await s.chrome.tabs.create({ url: "https://pump.fun/", active: false });
  await fresh.track(q.id, { kind: "page", pageId: "pump-home", url: q.url });
  await s.chrome.tabs.remove(q.id);
  await fresh.forget(q.id);
  assert.deepEqual(await s.mk().list(), []);
});

test("pump.fun home and x.com are optional: never opened by themselves, shown as standby, not counted as missing", () => {
  const r = requiredPages({ settings: { pages: { pumpFunHome: true, dexscreenerHeld: true } }, xmon: { enabled: true }, held: [{ mint: M1, symbol: "CAT" }] });
  assert.deepEqual(planOpen(r, [], {}, false).open.map((p) => p.id), [`dex-${M1}`]);
  assert.deepEqual(planOpen(r, [], {}, true).open.map((p) => p.id), ["pump-home", "x", `dex-${M1}`], "the button still opens them");
  const items = checklist(r, [], {});
  assert.deepEqual(items.map((i) => i.state), ["standby", "standby", "missing"]);
  assert.deepEqual(summary(items), { ok: 0, need: 1, missing: 1, loggedOut: 0 });
  assert.deepEqual([...requiredNow(r)], [`dex-${M1}`]);
});

test("the worker wires the bot-tab list to Chrome's tab events and to the side panel", () => {
  const bg = fs.readFileSync(new URL("../background.js", import.meta.url), "utf8");
  for (const s of ["onActivated.addListener", "onFocusChanged", "keeper.onUpdated", "keeper.forget", "closeBotTabs", "keeper.sweep", "keeper.closeMint"]) assert.ok(bg.includes(s), s);
  assert.ok(!/chrome\.tabs\.remove\(/.test(bg), "the worker itself closes nothing; only the keeper does, and only its own tabs");
  const panel = fs.readFileSync(new URL("../sidepanel.js", import.meta.url), "utf8");
  assert.ok(panel.includes("Close all bot tabs") && panel.includes("closeBotTabs"));
});

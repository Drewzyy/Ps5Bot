// The background worker must never put an error in chrome://extensions for an expected situation. Here every chrome.* call
// rejects (or throws), the app is closed (the WebSocket fails), and every event listener is fired. No unhandled rejection
// and no uncaught error may come out.
import test from "node:test";
import assert from "node:assert/strict";

test("the worker survives a Chrome whose every API rejects, with the app closed", async () => {
  const unhandled = [];
  const onRej = (e) => unhandled.push(e);
  const onExc = (e) => unhandled.push(e);
  process.on("unhandledRejection", onRej);
  process.on("uncaughtException", onExc);

  const listeners = {};
  const boom = (path) => () => Promise.reject(new Error(`${path} failed`));
  const throwing = (path) => () => {
    throw new Error(`${path} threw`);
  };
  let n = 0;
  // every API: half reject, half throw at once, so both kinds are covered
  const api = (path) =>
    new Proxy(function () {}, {
      get(_t, k) {
        if (typeof k === "symbol") return undefined;
        const p = `${path}.${k}`;
        if (k === "addListener") return (f) => (listeners[path] = listeners[path] || []).push(f);
        if (k === "then") return undefined;
        if (p === "chrome.runtime.getManifest") return () => ({ version: "0.1.99" });
        if (p === "chrome.runtime.getURL") return (s) => `chrome-extension://id/${s}`;
        if (/^chrome\.[a-zA-Z]+$/.test(p) || /^chrome\.[a-zA-Z]+\.on[A-Z]\w*$/.test(p) || p === "chrome.storage.local" || p === "chrome.storage.session") return api(p);
        return n++ % 2 ? boom(p) : throwing(p);
      },
    });
  globalThis.chrome = api("chrome");
  globalThis.self = globalThis;
  class FailingSocket {
    static OPEN = 1;
    static CONNECTING = 0;
    constructor() {
      this.readyState = 0;
      setTimeout(() => {
        this.readyState = 3;
        this.onerror && this.onerror(new Error("refused"));
        this.onclose && this.onclose();
      }, 1).unref();
    }
    send() {
      throw new Error("not open");
    }
    close() {}
  }
  globalThis.WebSocket = FailingSocket;
  // keep the worker's timers from holding the test open
  const realSetTimeout = globalThis.setTimeout;
  const realSetInterval = globalThis.setInterval;
  globalThis.setInterval = (f, ms) => realSetInterval(f, ms).unref();
  globalThis.setTimeout = (f, ms, ...a) => {
    const t = realSetTimeout(f, ms, ...a);
    t.unref?.();
    return t;
  };
  const logs = [];
  const realLog = console.log;
  const realErr = console.error;
  console.log = (...a) => logs.push(a.join(" "));
  console.error = (...a) => logs.push(`ERROR ${a.join(" ")}`);
  try {
    await import(`../background.js?t=${Date.now()}`);
    const wait = (ms) => new Promise((r) => realSetTimeout(r, ms));
    await wait(50);
    // fire every listener with plausible arguments
    const sender = { tab: { id: 5, url: "https://pump.fun/" } };
    const replies = [];
    const fire = async (path, ...args) => {
      for (const f of listeners[path] || []) {
        try {
          f(...args);
        } catch (e) {
          unhandled.push(e);
        }
      }
      await wait(20);
    };
    for (const t of ["getState", "pair", "unpair", "reconnect", "cmd", "setPrefs", "openPages", "openCoin", "resolve", "verdict", "check", "closeBotTabs", "nope"]) {
      await fire("chrome.runtime.onMessage", { t, code: "ABC", cmd: "kill", prefs: { badge: "pnl" }, mint: "So11111111111111111111111111111111111111112", hint: { host: "pump.fun", pathMint: "x" } }, {}, () => {
        replies.push(t);
        throw new Error("the panel closed");
      });
    }
    await fire("chrome.runtime.onMessage", { t: "xhello" }, sender, () => {});
    await fire("chrome.runtime.onConnect", { name: "panel", postMessage() { throw new Error("gone"); }, onDisconnect: { addListener() {} } });
    await fire("chrome.tabs.onRemoved", 7);
    await fire("chrome.tabs.onActivated", { tabId: 7 });
    await fire("chrome.tabs.onUpdated", 7, { url: "https://x.com/a", status: "complete" });
    await fire("chrome.windows.onFocusChanged", 1);
    await fire("chrome.alarms.onAlarm", { name: "keepalive" });
    await fire("chrome.alarms.onAlarm", { name: "xrunner" });
    await fire("chrome.runtime.onInstalled", {});
    await fire("chrome.runtime.onStartup");
    await wait(400); // the badge timer, the socket retries
    assert.ok(replies.length >= 10, "messages were answered (and a closed sender did not raise)");
  } finally {
    console.log = realLog;
    console.error = realErr;
    globalThis.setInterval = realSetInterval;
    globalThis.setTimeout = realSetTimeout;
    process.off("unhandledRejection", onRej);
    process.off("uncaughtException", onExc);
  }
  assert.deepEqual(unhandled.map((e) => String(e && e.stack || e)), [], "no unhandled rejection or uncaught error");
  assert.deepEqual(logs.filter((l) => l.startsWith("ERROR")), [], "expected problems are logged with console.log, not console.error");
});

// Bot tabs: every tab this extension opened, so it can close the ones the bot is no longer using.
// Kept in chrome.storage.session (survives a worker restart, cleared when the browser closes, which is also when tab ids reset).
//
// Rules:
//   - Only tabs listed here are ever closed. A tab the user opened is never listed, so it is never closed.
//   - A listed tab the user interacts with is handed over: it is removed from the list for good and never closed or reused.
//     Interaction means it became the active tab, its window got focus while it was the active tab, or its address left
//     the site the bot opened it for.
//   - Right before closing, the tab is looked up again. If it is gone, active, or on another site, it is not closed.
//
// Everything Chrome-specific is passed in, so the same code runs in tests with a fake browser and a fake clock.

export const DEFAULT_TAB_RULES = { closeIdle: true, xIdleMin: 3, pageIdleMin: 10, closeDex: true };
const KEY = "botTabs";

const hostOf = (u) => {
  try {
    return new URL(u).hostname.replace(/^www\./, "");
  } catch {
    return "";
  }
};
const clampMin = (v, d) => (Number.isFinite(Number(v)) && Number(v) >= 1 ? Math.min(Number(v), 240) : d);

/** The tab rules from the app's startup settings (missing values use the defaults). */
export function tabRules(startup) {
  const s = startup || {};
  return {
    closeIdle: s.closeIdleTabs !== false,
    xIdleMin: clampMin(s.xTabIdleMin, DEFAULT_TAB_RULES.xIdleMin),
    pageIdleMin: clampMin(s.pageIdleMin, DEFAULT_TAB_RULES.pageIdleMin),
    closeDex: s.closeTabOnClose !== false,
  };
}

/** Is this address still the page the bot opened the tab for? */
export function stillOurs(rec, url) {
  if (!url) return true; // still loading
  const h = hostOf(url);
  if (rec.kind === "dex") return h === "dexscreener.com" && (!rec.mint || url.includes(rec.mint));
  return h === rec.host;
}

export function createTabKeeper({ chrome, store, now, onRelease = () => {}, log = () => {} }) {
  let queue = Promise.resolve();
  // never rejects: a failed tab call is logged and the answer is undefined (nothing here may become an unhandled rejection)
  const serial = (fn) => {
    const p = queue.then(fn).catch((e) => {
      try {
        log(`bot tabs: ${(e && e.message) || e}`);
      } catch {
        /* ignore */
      }
      return undefined;
    });
    queue = p;
    return p;
  };
  const load = async () => {
    try {
      return { ...((await store.get(KEY)) || {}) };
    } catch {
      return {};
    }
  };
  const save = async (m) => {
    try {
      await store.set(KEY, m);
    } catch {
      /* storage full or gone: the list lives on in memory for this call */
    }
  };

  function track(tabId, { kind, pageId = "", mint = "", url = "" }) {
    if (tabId == null) return Promise.resolve();
    return serial(async () => {
      const m = await load();
      const t = now();
      m[tabId] = { id: tabId, kind, pageId: pageId || kind, mint, url, host: hostOf(url), openedAt: t, usedAt: t };
      await save(m);
    });
  }

  /** The bot used this tab just now (the X reader loaded a page in it). */
  function used(tabId) {
    return serial(async () => {
      const m = await load();
      if (!m[tabId]) return;
      m[tabId].usedAt = now();
      await save(m);
    });
  }

  function forget(tabId) {
    return serial(async () => {
      const m = await load();
      if (!m[tabId]) return;
      delete m[tabId];
      await save(m);
    });
  }

  async function releaseNow(m, tabId, why) {
    const rec = m[tabId];
    if (!rec) return false;
    delete m[tabId];
    await save(m);
    log(`tab ${tabId} (${rec.kind}) handed over to you: ${why}`);
    try {
      onRelease(rec, why);
    } catch {
      /* ignore */
    }
    return true;
  }

  /** Hand a tab over to the user: it is never closed or reused by the bot again. */
  function release(tabId, why = "used") {
    return serial(async () => releaseNow(await load(), tabId, why));
  }

  const onActivated = (info) => release(info && info.tabId, "you opened it");

  function onUpdated(tabId, info) {
    if (!info || !info.url) return Promise.resolve();
    return serial(async () => {
      const m = await load();
      const rec = m[tabId];
      if (!rec) return;
      if (!stillOurs(rec, info.url)) return releaseNow(m, tabId, "its address was changed");
    });
  }

  function onFocus(windowId) {
    if (windowId == null || windowId < 0) return Promise.resolve();
    return serial(async () => {
      let tabs = [];
      try {
        tabs = await chrome.tabs.query({ active: true, windowId });
      } catch {
        return;
      }
      const m = await load();
      for (const t of tabs) if (m[t.id]) await releaseNow(m, t.id, "you opened its window");
    });
  }

  /** Close one listed tab. Re-checks first: a tab that is gone, active or on another site is not closed. */
  async function closeNow(m, tabId, why) {
    const rec = m[tabId];
    if (!rec) return false;
    let tab = null;
    try {
      tab = await chrome.tabs.get(Number(tabId));
    } catch {
      tab = null;
    }
    if (!tab) {
      delete m[tabId];
      await save(m);
      return false;
    }
    if (tab.active || !stillOurs(rec, tab.url || tab.pendingUrl || "")) {
      await releaseNow(m, tabId, tab.active ? "it was the active tab" : "its address was changed");
      return false;
    }
    delete m[tabId];
    await save(m);
    try {
      await chrome.tabs.remove(Number(tabId));
      log(`closed bot tab ${tabId} (${rec.kind}): ${why}`);
      return true;
    } catch {
      return false;
    }
  }

  const closeTab = (tabId, why = "closed") => serial(async () => closeNow(await load(), tabId, why));

  /** The chart tab of a coin whose position closed. */
  function closeMint(mint, why = "its position closed") {
    return serial(async () => {
      const m = await load();
      let n = 0;
      for (const id of Object.keys(m)) if (m[id].kind === "dex" && m[id].mint === mint && (await closeNow(m, id, why))) n++;
      return n;
    });
  }

  /**
   * Close the tabs the bot is not using. `rules` from tabRules(), `required` the page ids the checklist needs open right now,
   * `held` the mints of open positions (null when not known yet, then charts are left alone), `xBusy` true while an X job runs.
   */
  function sweep({ rules, required = new Set(), held = null, xBusy = false }) {
    return serial(async () => {
      const m = await load();
      const t = now();
      const closed = [];
      for (const id of Object.keys(m)) {
        const r = m[id];
        if (r.kind === "dex") {
          if (rules.closeDex && held && r.mint && !held.has(r.mint) && (await closeNow(m, id, "its position closed"))) closed.push(id);
          continue;
        }
        if (!rules.closeIdle) continue;
        if (r.kind === "x") {
          if (!xBusy && t - r.usedAt >= rules.xIdleMin * 60_000 && (await closeNow(m, id, "no X job"))) closed.push(id);
          continue;
        }
        if (!required.has(r.pageId) && t - r.usedAt >= rules.pageIdleMin * 60_000 && (await closeNow(m, id, "not needed"))) closed.push(id);
      }
      return closed;
    });
  }

  function closeAll() {
    return serial(async () => {
      const m = await load();
      let n = 0;
      for (const id of Object.keys(m)) if (await closeNow(m, id, "Close all bot tabs")) n++;
      return n;
    });
  }

  async function list() {
    const m = await load();
    return Object.values(m).sort((a, b) => a.openedAt - b.openedAt);
  }

  const has = async (tabId) => !!(await load())[tabId];

  return { track, used, forget, release, onActivated, onUpdated, onFocus, closeTab, closeMint, sweep, closeAll, list, has, idle: () => queue };
}

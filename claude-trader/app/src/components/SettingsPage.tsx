import { useEffect, useMemo, useRef, useState } from "react";
import type { Config } from "../types";
import type { EngineState } from "../useEngine";
import { flatten } from "../settingsMeta";
import { allEntries, routeFor } from "../settingsLayout";
import type { Target } from "../settingsSearch";
import { OPEN_KEY, PENDING_KEY, SECTION_EVENT } from "../nav";
import SettingsSearch from "./SettingsSearch";
import SimpleSettings from "./SimpleSettings";
import type { Jump } from "./SimpleSettings";
import AdvancedSettings from "./AdvancedSettings";
import { readOpen } from "./settingsParts";

type View = "simple" | "advanced";

function readPending(): string | null {
  try {
    const v = localStorage.getItem(PENDING_KEY);
    if (v) localStorage.removeItem(PENDING_KEY);
    return v;
  } catch {
    return null;
  }
}

/** Scroll to a setting and light it up for a moment. Retries while a section or lane is still opening. */
function reveal(anchor: string) {
  let tries = 0;
  const attempt = () => {
    const el = document.querySelector<HTMLElement>(`[data-setting="${anchor}"], [data-anchor="${anchor}"]`);
    if (el) {
      el.scrollIntoView({ behavior: "smooth", block: "center" });
      el.classList.add("hl");
      setTimeout(() => el.classList.remove("hl"), 2200);
    } else if (tries++ < 14) {
      setTimeout(attempt, 100);
    }
  };
  setTimeout(attempt, 60);
}

export default function SettingsPage({ config, engine, onConfig, replay }: { config: Config; engine: EngineState; onConfig: (c: Config) => void; replay: () => void }) {
  const [view, setView] = useState<View>("simple");
  const [open, setOpen] = useState<string[]>(readOpen);
  const [jump, setJump] = useState<Jump | null>(null);
  const searchRef = useRef<{ focus: () => void }>(null);

  const entries = useMemo(() => {
    const cfg = config as unknown as Record<string, unknown>;
    return allEntries(flatten(cfg), cfg);
  }, [config]);

  const toggle = (id: string) => {
    setOpen((cur) => {
      const next = cur.includes(id) ? cur.filter((x) => x !== id) : [...cur, id];
      try {
        localStorage.setItem(OPEN_KEY, JSON.stringify(next));
      } catch {
        /* storage can be blocked: the sections still work, they just do not remember */
      }
      return next;
    });
  };

  const go = (t: Target) => {
    setView(t.view);
    if (t.section) {
      const id = t.section;
      setOpen((cur) => {
        if (cur.includes(id)) return cur;
        const next = [...cur, id];
        try {
          localStorage.setItem(OPEN_KEY, JSON.stringify(next));
        } catch {
          /* see toggle */
        }
        return next;
      });
    }
    setJump({ anchor: t.anchor, lane: t.lane, nonce: Date.now() });
    reveal(t.anchor);
  };

  // "open this section" from the top bar or an update message, and from before this page was mounted
  useEffect(() => {
    const pending = readPending();
    if (pending) go(routeFor(pending));
    const on = (e: Event) => {
      readPending();
      go(routeFor(String((e as CustomEvent<string>).detail)));
    };
    window.addEventListener(SECTION_EVENT, on);
    return () => window.removeEventListener(SECTION_EVENT, on);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  return (
    <div className="settings-page">
      <div className="set-top">
        <h1 className="set-title">Settings</h1>
        <div className="seg" role="radiogroup" aria-label="Settings view">
          <button role="radio" aria-checked={view === "simple"} onClick={() => setView("simple")} data-testid="view-simple">Simple</button>
          <button role="radio" aria-checked={view === "advanced"} onClick={() => setView("advanced")} data-testid="view-advanced">Advanced</button>
        </div>
      </div>
      <SettingsSearch ref={searchRef} entries={entries} onPick={go} />
      {view === "simple" ? (
        <>
          <SimpleSettings config={config} engine={engine} onConfig={onConfig} replay={replay} jump={jump} />
          <section className="card s-card adv-entry">
            <h2>Advanced</h2>
            <p className="s-help">Buying and selling rules, fees, every strategy, learning, X pacing and the Lab. Most people never need these.</p>
            <button className="btn ghost" onClick={() => setView("advanced")} data-testid="open-advanced">Open Advanced settings</button>
          </section>
        </>
      ) : (
        <>
          <div className="adv-top">
            <button className="btn ghost small" onClick={() => setView("simple")} data-testid="back-simple">Back to Simple</button>
            <span className="s-help">Each section has its own Reset to recommended.</span>
          </div>
          <AdvancedSettings config={config} engine={engine} onConfig={onConfig} open={open} toggle={toggle} jump={jump} />
        </>
      )}
    </div>
  );
}

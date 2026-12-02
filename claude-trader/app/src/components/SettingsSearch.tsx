import { forwardRef, useEffect, useImperativeHandle, useRef, useState } from "react";
import { noMatchText, searchEntries } from "../settingsSearch";
import type { SearchEntry, Target } from "../settingsSearch";

export interface SearchHandle {
  focus: () => void;
}

/** The search box at the top of Settings. It looks through Simple and Advanced. Ctrl+F or "/" focuses it. */
const SettingsSearch = forwardRef<SearchHandle, { entries: SearchEntry[]; onPick: (t: Target) => void }>(function SettingsSearch({ entries, onPick }, ref) {
  const [q, setQ] = useState("");
  const [active, setActive] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  useImperativeHandle(ref, () => ({ focus: () => { input.current?.focus(); input.current?.select(); } }));
  const results = q.trim() ? searchEntries(entries, q) : [];
  useEffect(() => setActive(0), [q]);

  useEffect(() => {
    const on = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement | null;
      const typing = !!t && (t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.tagName === "SELECT" || t.isContentEditable);
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "f") {
        e.preventDefault();
        input.current?.focus();
        input.current?.select();
      } else if (e.key === "/" && !typing && !e.ctrlKey && !e.metaKey && !e.altKey) {
        e.preventDefault();
        input.current?.focus();
      }
    };
    window.addEventListener("keydown", on);
    return () => window.removeEventListener("keydown", on);
  }, []);

  const pick = (e: SearchEntry) => {
    onPick(e.target);
    setQ("");
    input.current?.blur();
  };
  const onKey = (e: React.KeyboardEvent) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setActive((a) => Math.min(results.length - 1, a + 1));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setActive((a) => Math.max(0, a - 1));
    } else if (e.key === "Enter" && results[active]) {
      e.preventDefault();
      pick(results[active]);
    } else if (e.key === "Escape") {
      setQ("");
      input.current?.blur();
    }
  };
  return (
    <div className="ssearch" role="search">
      <input
        ref={input}
        type="search"
        value={q}
        onChange={(e) => setQ(e.target.value)}
        onKeyDown={onKey}
        placeholder="Search all settings (press / or Ctrl+F)"
        aria-label="Search all settings"
        aria-expanded={q.trim() !== ""}
        aria-controls="ssearch-list"
        autoComplete="off"
        spellCheck={false}
        data-testid="settings-search"
      />
      {q.trim() !== "" && (
        <ul className="ssearch-list" id="ssearch-list" role="listbox" data-testid="search-results">
          {results.length === 0 ? (
            <li className="ssearch-none" data-testid="search-none">{noMatchText(q)}</li>
          ) : (
            results.map((r, i) => (
              <li key={r.id} role="option" aria-selected={i === active}>
                <button className={i === active ? "on" : ""} onMouseEnter={() => setActive(i)} onClick={() => pick(r)}>
                  <span className="rt">{r.title}</span>
                  <span className="rw">{r.where}</span>
                </button>
              </li>
            ))
          )}
        </ul>
      )}
    </div>
  );
});

export default SettingsSearch;

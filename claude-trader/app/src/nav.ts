// Open a Settings item from anywhere (the top-bar chip, the update message). The open Advanced sections are remembered in localStorage;
// this remembers the request, goes to Settings, and the Settings page opens and highlights the item.
export const OPEN_KEY = "claudeTrader.settingsOpen.v1";
export const SECTION_EVENT = "ct-open-section";
/** A Settings jump asked for before the Settings page was on screen. The page reads and clears it. */
export const PENDING_KEY = "claudeTrader.settingsJump.v1";

export function openSection(id: string): void {
  try {
    localStorage.setItem(PENDING_KEY, id);
  } catch {
    /* storage blocked: the section just does not stay open */
  }
  if (window.location.hash !== "#/settings") window.location.hash = "#/settings";
  window.dispatchEvent(new CustomEvent(SECTION_EVENT, { detail: id }));
}

// "Install updates by themselves" (Settings > About and updates). Pure decision, tested in autoUpdate.test.ts.
//
// Rules: only when the switch is on and a signed update is ready; never while any position is open (paper or live: the
// install waits for zero open positions and never sells anything to make room); an install that failed is not tried
// again until the next check has run, so a broken release cannot make a loop.

export const AUTO_KEY = "ct.autoInstallUpdates";
export const AUTO_DONE_KEY = "ct.autoUpdatedTo";

export type AutoDecision = "install" | "wait" | "skip";

export interface AutoInput {
  enabled: boolean;
  /** Phase of the updater: only "ready" can install. */
  phase: string;
  version: string;
  openPositions: number;
  /** How many checks have finished so far (startup counts as the first). */
  checkCount: number;
  /** The check number after which an install failed, or null. */
  failedAtCheck: number | null;
}

export function autoInstallDecision(i: AutoInput): AutoDecision {
  if (!i.enabled || i.phase !== "ready" || !i.version) return "skip";
  if (i.failedAtCheck !== null && i.failedAtCheck >= i.checkCount) return "skip";
  if (i.openPositions > 0) return "wait";
  return "install";
}

/** The switch is ON unless the person turned it off. */
export function readAutoInstall(store: { getItem(k: string): string | null } | null): boolean {
  try {
    return store?.getItem(AUTO_KEY) !== "off";
  } catch {
    return true;
  }
}

export function doneText(version: string): string {
  return `Updated to v${version} by itself`;
}

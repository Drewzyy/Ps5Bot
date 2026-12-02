// Words for the daily loss limit switch. Plain text, tested with node --test.

export const PAPER_NOTE = "Paper only: losses are pretend.";

export function lossLimitHelp(on: boolean, pct: number, mode: string): string {
  if (on) return `Stops new trades for the day after a ${pct}% loss.`;
  return mode === "live" ? "Off. A bad day will not stop trading. Other limits still apply." : "Off. A bad day will not stop trading. Other limits still apply, and losses are pretend.";
}

export const OFF_STILL_ON = "The kill switch, stops on each trade, trade size limits, the open position limit and each lane's losing streak stop stay on.";

export function confirmTitle(): string {
  return "Turn off the daily loss limit?";
}

/** The live mode dialog. It says plainly what can go wrong. */
export function confirmBody(pct: number): string[] {
  return [
    `With this on, trading stops for the day after a ${pct}% loss. With it off, nothing stops the app after a bad day, and it can keep losing real money until you press the kill switch.`,
    OFF_STILL_ON,
    "You can turn it back on at any time.",
  ];
}

/** What the dashboard shows. */
export function dashboardLossLimit(enabled: boolean | undefined, pct: number): string {
  return enabled === false ? "off" : `${pct}%`;
}

/** Live mode needs the confirmed form to turn the limit off. Turning it on never needs one. */
export function needsConfirm(mode: string, turningOn: boolean): boolean {
  return mode === "live" && !turningOn;
}

/** Which word to send to the engine. */
export function command(turningOn: boolean, confirmed: boolean): "on" | "off" | "off-confirmed" {
  if (turningOn) return "on";
  return confirmed ? "off-confirmed" : "off";
}

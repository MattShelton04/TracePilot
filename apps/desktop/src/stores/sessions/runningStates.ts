import type { RunningSessionState } from "@tracepilot/client";
import type { SessionListItem } from "@tracepilot/types";

/** Preserve the array and item identities on an idle tick. */
export function withRunningStates(
  sessions: SessionListItem[],
  running: readonly RunningSessionState[],
): SessionListItem[] {
  const byId = new Map(running.map((entry) => [entry.id, entry]));
  let next: SessionListItem[] | undefined;
  for (const [index, session] of sessions.entries()) {
    const live = byId.get(session.id);
    const isRunning = live !== undefined;
    if (session.isRunning === isRunning && session.runStatus === live?.runStatus) continue;
    next ??= sessions.slice();
    const { runStatus: _, ...rest } = session;
    next[index] =
      live?.runStatus === undefined
        ? { ...rest, isRunning }
        : { ...rest, isRunning, runStatus: live.runStatus };
  }
  return next ?? sessions;
}

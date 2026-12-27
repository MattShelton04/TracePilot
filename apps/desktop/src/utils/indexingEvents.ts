/**
 * True when an `INDEXING_FINISHED` event explicitly reports that no session
 * rows were indexed, pruned, or purged. Events without a `changed` boolean
 * (older producers or test stubs calling listeners with no args) are treated
 * as changed so callers refresh conservatively.
 */
export function isNoopIndexingFinished(event: unknown): boolean {
  if (!event || typeof event !== "object" || !("payload" in event)) return false;
  const payload = (event as { payload?: unknown }).payload;
  return (
    !!payload &&
    typeof payload === "object" &&
    "changed" in payload &&
    (payload as { changed?: unknown }).changed === false
  );
}

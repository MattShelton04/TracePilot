// biome-ignore-all assist/source/organizeImports: mocks must register before the store import.
import { createDeferred, setupPinia } from "@tracepilot/test-utils";
import type { SessionListItem } from "@tracepilot/types";
import { beforeEach, describe, expect, it, vi } from "vitest";

const listeners = vi.hoisted(() => new Map<string, (event?: unknown) => void>());
vi.mock("@/utils/tauriEvents", () => ({
  safeListen: vi.fn(async (event: string, handler: (event?: unknown) => void) => {
    listeners.set(event, handler);
    return () => listeners.delete(event);
  }),
}));

const mockListSessions = vi.fn();
const mockGetRunningSessions = vi.fn();
const mockReindexSessions = vi.fn();

vi.mock("@tracepilot/client", async () => {
  const { createClientMock } = await import("../mocks/client");
  return createClientMock({
    listSessions: (...args: unknown[]) => mockListSessions(...args),
    getRunningSessions: (...args: unknown[]) => mockGetRunningSessions(...args),
    reindexSessions: (...args: unknown[]) => mockReindexSessions(...args),
  });
});

import { IPC_EVENTS } from "@tracepilot/client";
import { flushPromises } from "@vue/test-utils";
import { useSessionsStore } from "../../stores/sessions";

function session(id: string, isRunning = false, runStatus?: "busy" | "waiting"): SessionListItem {
  return {
    id,
    updatedAt: "2025-01-01T00:00:00Z",
    isRunning,
    ...(runStatus ? { runStatus } : {}),
  } as SessionListItem;
}

describe("sessions store zero-churn refresh & wire coalescing", () => {
  beforeEach(() => {
    setupPinia();
    listeners.clear();
    mockListSessions.mockReset().mockResolvedValue([]);
    mockGetRunningSessions.mockReset().mockResolvedValue([]);
    mockReindexSessions.mockReset();
  });

  it("skips reloading the session list when INDEXING_FINISHED reports changed: false", async () => {
    mockListSessions.mockResolvedValue([session("s1")]);
    const store = useSessionsStore();
    await store.watchIndexUpdates();
    await store.fetchSessions();
    expect(mockListSessions).toHaveBeenCalledTimes(1);

    listeners.get(IPC_EVENTS.INDEXING_FINISHED)?.({ payload: { changed: false } });
    await flushPromises();
    expect(mockListSessions).toHaveBeenCalledTimes(1);

    listeners.get(IPC_EVENTS.INDEXING_FINISHED)?.({ payload: { changed: true } });
    await flushPromises();
    expect(mockListSessions).toHaveBeenCalledTimes(2);
  });

  it("polls getRunningSessions instead of listSessions on no-op background ensureIndex", async () => {
    const initial = [session("s1", false), session("s2", true, "busy")];
    mockListSessions.mockResolvedValue(initial);
    const store = useSessionsStore();
    await store.watchIndexUpdates();
    await store.fetchSessions();
    const initialRef = store.sessions;

    // Idle tick with no session changes and unchanged running states keeps the array ref.
    mockReindexSessions.mockImplementation(async () => {
      listeners.get(IPC_EVENTS.INDEXING_FINISHED)?.({ payload: { changed: false } });
      return [0, 2];
    });
    mockGetRunningSessions.mockResolvedValue([{ id: "s2", runStatus: "busy" }]);
    await store.ensureIndex({ force: true, userInitiated: false });
    await flushPromises();

    expect(mockListSessions).toHaveBeenCalledTimes(1);
    expect(mockGetRunningSessions).toHaveBeenCalledTimes(1);
    expect(store.sessions).toBe(initialRef);

    // Next idle tick where s1 starts and s2 stops patches only the changed items in place.
    mockGetRunningSessions.mockResolvedValue([{ id: "s1" }]);
    await store.ensureIndex({ force: true, userInitiated: false });
    await flushPromises();

    expect(mockListSessions).toHaveBeenCalledTimes(1);
    expect(mockGetRunningSessions).toHaveBeenCalledTimes(2);
    expect(store.sessions.map((s) => [s.id, s.isRunning, s.runStatus])).toEqual([
      ["s1", true, undefined],
      ["s2", false, undefined],
    ]);
  });

  it("does not apply an older liveness poll to a newer full list", async () => {
    mockListSessions.mockResolvedValueOnce([session("s1")]);
    const store = useSessionsStore();
    await store.fetchSessions();
    const poll = createDeferred<[]>();
    mockReindexSessions.mockResolvedValue([0, 1]);
    mockGetRunningSessions.mockReturnValueOnce(poll.promise);
    const pending = store.ensureIndex({ force: true });
    await flushPromises();
    mockListSessions.mockResolvedValueOnce([session("s1", true, "busy")]);
    await store.refreshSessions();
    poll.resolve([]);
    await pending;
    expect(store.sessions[0]?.runStatus).toBe("busy");
  });

  it("retries a failed list refresh even when the next tick is idle", async () => {
    mockListSessions
      .mockResolvedValueOnce([session("s1")])
      .mockRejectedValueOnce(new Error("busy"))
      .mockResolvedValueOnce([session("s2")]);
    const store = useSessionsStore();
    await store.fetchSessions();
    mockReindexSessions.mockResolvedValueOnce([1, 1]).mockResolvedValueOnce([0, 1]);
    await store.ensureIndex({ force: true });
    await store.ensureIndex({ force: true });
    expect(store.sessions[0]?.id).toBe("s2");
    expect(mockGetRunningSessions).not.toHaveBeenCalled();
  });

  it("falls back to listSessions when total count differs or refresh is user-initiated", async () => {
    mockListSessions.mockResolvedValue([session("s1"), session("s2")]);
    const store = useSessionsStore();
    await store.fetchSessions();

    // A session was pruned (total dropped from 2 to 1): must reload full list.
    mockReindexSessions.mockResolvedValue([0, 1]);
    mockListSessions.mockResolvedValue([session("s1")]);
    await store.ensureIndex({ force: true, userInitiated: false });
    expect(mockListSessions).toHaveBeenCalledTimes(2);
    expect(mockGetRunningSessions).not.toHaveBeenCalled();

    // User-initiated Refresh always does a full reload even on [0, total].
    mockReindexSessions.mockResolvedValue([0, 1]);
    await store.ensureIndex({ force: true, userInitiated: true });
    expect(mockListSessions).toHaveBeenCalledTimes(3);
    expect(mockGetRunningSessions).not.toHaveBeenCalled();
  });

  it("coalesces INDEXING_FINISHED { changed: true } with ensureIndex into one listSessions call", async () => {
    mockListSessions.mockResolvedValueOnce([session("s1")]);
    const store = useSessionsStore();
    await store.watchIndexUpdates();
    await store.fetchSessions();

    const freshList = createDeferred<SessionListItem[]>();
    mockListSessions.mockReturnValueOnce(freshList.promise);
    mockReindexSessions.mockImplementation(async () => {
      listeners.get(IPC_EVENTS.INDEXING_FINISHED)?.({ payload: { changed: true } });
      return [1, 2];
    });

    const p = store.ensureIndex({ force: true, userInitiated: false });
    await flushPromises();
    expect(mockListSessions).toHaveBeenCalledTimes(2);

    freshList.resolve([session("s1"), session("s2")]);
    await p;
    await flushPromises();

    expect(mockListSessions).toHaveBeenCalledTimes(2);
    expect(store.sessions.map((s) => s.id)).toEqual(["s1", "s2"]);
  });
});

import { useAsyncGuard } from "@tracepilot/ui";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { effectScope } from "vue";
import { createSearchExecutor } from "../../../stores/search/executor";
import { createFacetsSlice } from "../../../stores/search/facets";
import { createQuerySlice } from "../../../stores/search/query";

const mockSearchContent = vi.fn();
const mockGetSearchFacets = vi.fn();

vi.mock("@tracepilot/client", async () => {
  const { createClientMock } = await import("../../mocks/client");
  return createClientMock({
    searchContent: (...args: unknown[]) => mockSearchContent(...args),
    getSearchFacets: (...args: unknown[]) => mockGetSearchFacets(...args),
  });
});

function setup() {
  const scope = effectScope();
  const built = scope.run(() => {
    const q = createQuerySlice();
    const f = createFacetsSlice(q);
    const guard = useAsyncGuard();
    const executor = createSearchExecutor({
      query: q,
      facets: f,
      guard,
      recordRecentSearch: vi.fn(),
    });
    return { q, f, executor };
  }) as {
    q: ReturnType<typeof createQuerySlice>;
    f: ReturnType<typeof createFacetsSlice>;
    executor: ReturnType<typeof createSearchExecutor>;
  };
  return { ...built, dispose: () => scope.stop() };
}

describe("search executor pagination facet caching", () => {
  beforeEach(() => {
    mockSearchContent.mockReset();
    mockGetSearchFacets.mockReset();
  });

  it("skips redundant getSearchFacets when paginating the same search and refetches after invalidation", async () => {
    const { q, f, executor, dispose } = setup();
    const pageResult = {
      results: [{ id: 1, sessionId: "s1", contentType: "user_message" }],
      totalCount: 120,
      hasMore: true,
      query: "refactor",
      latencyMs: 3.2,
    };
    const facetsResult: NonNullable<typeof f.facets.value> = {
      byContentType: [["user_message", 120]],
      byRepository: [["org/repo", 120]],
      byToolName: [],
      totalMatches: 120,
      sessionCount: 14,
    };
    mockSearchContent.mockResolvedValue(pageResult);
    mockGetSearchFacets.mockResolvedValue(facetsResult);

    try {
      q.query.value = "refactor";
      await executor.executeSearch();
      await Promise.resolve();
      expect(mockSearchContent).toHaveBeenCalledTimes(1);
      expect(mockGetSearchFacets).toHaveBeenCalledTimes(1);
      expect(q.facetSessionCount.value).toBe(14);

      // Page 2 of the exact same search skips fetching identical facets.
      q.page.value = 2;
      await executor.executeSearch();
      await Promise.resolve();
      expect(mockSearchContent).toHaveBeenCalledTimes(2);
      expect(mockGetSearchFacets).toHaveBeenCalledTimes(1);
      expect(q.facetSessionCount.value).toBe(14);

      // After index invalidation, facets must refetch even if totalCount happens to match.
      f.invalidateFacetsCache();
      q.page.value = 3;
      await executor.executeSearch();
      await Promise.resolve();
      expect(mockSearchContent).toHaveBeenCalledTimes(3);
      expect(mockGetSearchFacets).toHaveBeenCalledTimes(2);

      // An independent fetch may have replaced the visible facets.
      f.facets.value = { ...facetsResult, sessionCount: 1 };
      q.page.value = 4;
      await executor.executeSearch();
      expect(mockGetSearchFacets).toHaveBeenCalledTimes(3);
      expect(q.facetSessionCount.value).toBe(14);
    } finally {
      dispose();
    }
  });
});

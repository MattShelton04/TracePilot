import assert from "node:assert/strict";
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, it } from "node:test";
import {
  digestDifferences,
  extractSearchMetrics,
  formatMarkdownSummary,
  formatSpeedup,
  generateClaude,
  median,
  parseArgs,
} from "./synthetic-suite.mjs";

describe("synthetic-suite CLI and summary formatting", () => {
  it("parses defaults and overrides", () => {
    const defaults = parseArgs([]);
    assert.equal(defaults.scale, "large");
    assert.equal(defaults.claudeDir, "-");
    assert.equal(defaults.build, true);

    const custom = parseArgs([
      "--scale",
      "typical",
      "--search-sessions",
      "100",
      "--search-rows",
      "50",
      "--repeats",
      "3",
      "--no-build",
    ]);
    assert.equal(custom.scale, "typical");
    assert.equal(custom.searchSessions, 100);
    assert.equal(custom.searchRows, 50);
    assert.equal(custom.repeats, 3);
    assert.equal(custom.build, false);
  });

  it("rejects invalid counts, conflicting inputs and missing values", () => {
    for (const args of [
      ["--repeats", "2x"],
      ["--search-rows", "0"],
      ["--scale", "medium"],
      ["--mixed", "--claude-dir", "dir"],
      ["--json", "--no-build"],
    ]) {
      assert.throws(() => parseArgs(args));
    }
  });

  it("keeps mixed fixture sessions and their subagent directories distinct", (t) => {
    const root = mkdtempSync(join(tmpdir(), "tracepilot-mixed-"));
    t.after(() => rmSync(root, { recursive: true, force: true }));
    generateClaude(root, 2);
    const projects = join(root, "projects");
    const dir = join(projects, readdirSync(projects)[0]);
    const parents = readdirSync(dir).filter((name) => name.endsWith(".jsonl"));
    assert.equal(parents.length, 2);
    for (const name of parents) {
      const id = name.slice(0, -6);
      const lines = readFileSync(join(dir, name), "utf8").trim().split("\n");
      assert.equal(JSON.parse(lines.at(-1)).sessionId, id);
      assert.ok(readdirSync(join(dir, id, "subagents")).length > 0);
    }
    assert.throws(() => generateClaude(root, 1), { code: "EEXIST" });
  });

  it("reports changed and missing digests on either side", () => {
    const a = { digest: "a" };
    const b = { digest: "b" };
    assert.deepEqual(
      digestDifferences({ same: a, changed: b, extra: b }, { same: a, changed: a, missing: b }),
      ["changed", "extra", "missing"],
    );
  });

  it("extracts median latencies from search_query_probe output", () => {
    assert.equal(median([9, 1, 5]), 5);
    assert.equal(median([10, 2, 6, 4]), 5);
    const parsed = extractSearchMetrics({
      operations: [
        {
          query: "browse",
          filter: "all",
          facets: { output_digest: "abc", samples_ms: [1.8, 1.2, 1.4] },
          count: { output_digest: "def", samples_ms: [0.1, 0.2, 0.15] },
        },
      ],
    });
    assert.deepEqual(parsed["browse|all|facets"], { median_ms: 1.4, digest: "abc" });
    assert.deepEqual(parsed["browse|all|count"], { median_ms: 0.15, digest: "def" });
  });

  it("formats speedups, DB sizes, RSS deltas, and comparison tables", () => {
    assert.equal(formatSpeedup(100, 25), "4.00x");
    assert.equal(formatSpeedup(100, 0), "n/a");

    const md = formatMarkdownSummary(
      {
        db_bytes: 60 * 1024 * 1024,
        indexing: { first: { elapsed_ms: 1000, peak_rss_kib: 400 * 1024 } },
        search: { "browse|all|facets": { median_ms: 1.5 } },
      },
      {
        db_bytes: 75 * 1024 * 1024,
        indexing: { first: { elapsed_ms: 2000, peak_rss_kib: 600 * 1024 } },
        search: { "browse|all|facets": { median_ms: 60.0 } },
      },
    );
    assert.match(md, /db:index\.db \| 75\.00 MiB \| 60\.00 MiB \| -20\.0%/);
    assert.match(md, /indexing:first \| 2000 ms \| 1000 ms \| 2\.00x/);
    assert.match(md, /rss:first \| 600\.0 MiB \| 400\.0 MiB \| -33\.3%/);
    assert.match(md, /search:browse\\\|all\\\|facets \| 60\.00 ms \| 1\.50 ms \| 40\.00x/);
  });
});

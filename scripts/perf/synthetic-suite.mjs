#!/usr/bin/env node
/**
 * Cross-platform headless synthetic benchmark suite for TracePilot.
 *
 * Generates (or reuses) deterministic synthetic corpora in an ignored scratch
 * directory and runs `indexing_workloads`, `performance_probe`, and
 * `search_query_probe`. Optionally compares against pre-built baseline probe
 * binaries (`--baseline-bin-dir <dir>`).
 *
 * Usage:
 *   node scripts/perf/synthetic-suite.mjs [options]
 *
 * Options:
 *   --out-dir <dir>           Scratch root (default: .agent/perf-suite)
 *   --scale <small|medium|large>  Copilot corpus scale (default: large)
 *   --copilot-dir <dir>       Use an existing Copilot session-state folder
 *   --claude-dir <dir>        Include a Claude Code config folder (default: -)
 *   --search-sessions <n>     Sessions in synthetic search DB (default: 600)
 *   --search-rows <n>         Rows per session in search DB (default: 500)
 *   --repeats <n>             Repeats for search_query_probe (default: 5)
 *   --baseline-bin-dir <dir>  Compare against baseline binaries in <dir>
 *   --no-build                Skip `cargo build --release` for probes
 *   --json <path>             Write JSON summary to <path>
 */

import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const EXE = process.platform === "win32" ? ".exe" : "";

export function parseArgs(argv) {
  const opts = {
    outDir: path.join(REPO_ROOT, ".agent", "perf-suite"),
    scale: "large",
    copilotDir: null,
    claudeDir: "-",
    searchSessions: 600,
    searchRows: 500,
    repeats: 5,
    baselineBinDir: null,
    build: true,
    jsonOut: null,
  };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    const next = () => {
      if (i + 1 >= argv.length) throw new Error(`Missing value for ${arg}`);
      return argv[++i];
    };
    switch (arg) {
      case "--out-dir":
        opts.outDir = path.resolve(next());
        break;
      case "--scale":
        opts.scale = next();
        break;
      case "--copilot-dir":
        opts.copilotDir = path.resolve(next());
        break;
      case "--claude-dir":
        opts.claudeDir = next() === "-" ? "-" : path.resolve(argv[i]);
        break;
      case "--search-sessions":
        opts.searchSessions = Number.parseInt(next(), 10);
        break;
      case "--search-rows":
        opts.searchRows = Number.parseInt(next(), 10);
        break;
      case "--repeats":
        opts.repeats = Number.parseInt(next(), 10);
        break;
      case "--baseline-bin-dir":
        opts.baselineBinDir = path.resolve(next());
        break;
      case "--no-build":
        opts.build = false;
        break;
      case "--json":
        opts.jsonOut = path.resolve(next());
        break;
      case "-h":
      case "--help":
        opts.help = true;
        break;
      default:
        throw new Error(`Unknown option: ${arg}`);
    }
  }
  return opts;
}

export function formatSpeedup(baseMs, headMs) {
  if (!Number.isFinite(baseMs) || !Number.isFinite(headMs) || headMs <= 0) return "n/a";
  return `${(baseMs / headMs).toFixed(2)}x`;
}

export function median(values) {
  if (!Array.isArray(values) || values.length === 0) return null;
  const sorted = [...values].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 1 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
}

export function extractSearchMetrics(searchRaw) {
  const search = {};
  for (const row of searchRaw.operations ?? []) {
    for (const op of ["response", "count", "facets"]) {
      const entry = row[op];
      if (!entry) continue;
      const med = median(entry.samples_ms);
      if (med != null) {
        search[`${row.query}|${row.filter}|${op}`] = {
          median_ms: med,
          digest: entry.output_digest,
        };
      }
    }
  }
  return search;
}

export function formatMarkdownSummary(head, base = null) {
  const lines = [];
  if (base) {
    lines.push("| Workload | Baseline | Current | Change |");
    lines.push("| --- | ---: | ---: | ---: |");
    if (base.db_bytes && head.db_bytes) {
      const bMib = (base.db_bytes / (1024 * 1024)).toFixed(2);
      const hMib = (head.db_bytes / (1024 * 1024)).toFixed(2);
      const pct = (((head.db_bytes - base.db_bytes) / base.db_bytes) * 100).toFixed(1);
      lines.push(`| db:index.db | ${bMib} MiB | ${hMib} MiB | ${pct}% |`);
    }
    for (const [key, val] of Object.entries(head.indexing ?? {})) {
      const b = base.indexing?.[key];
      if (b?.elapsed_ms != null && val?.elapsed_ms != null) {
        lines.push(
          `| indexing:${key} | ${b.elapsed_ms} ms | ${val.elapsed_ms} ms | ${formatSpeedup(b.elapsed_ms, val.elapsed_ms)} |`,
        );
      }
      if (b?.peak_rss_kib && val?.peak_rss_kib && (key === "first" || key === "search-rebuild")) {
        const bMib = (b.peak_rss_kib / 1024).toFixed(1);
        const hMib = (val.peak_rss_kib / 1024).toFixed(1);
        const pct = (((val.peak_rss_kib - b.peak_rss_kib) / b.peak_rss_kib) * 100).toFixed(1);
        lines.push(`| rss:${key} | ${bMib} MiB | ${hMib} MiB | ${pct}% |`);
      }
    }
    for (const [key, val] of Object.entries(head.search ?? {})) {
      const b = base.search?.[key];
      if (b?.median_ms != null && val?.median_ms != null) {
        lines.push(
          `| search:${key} | ${b.median_ms.toFixed(2)} ms | ${val.median_ms.toFixed(2)} ms | ${formatSpeedup(b.median_ms, val.median_ms)} |`,
        );
      }
    }
  } else {
    lines.push("| Workload | Measurement | Notes |");
    lines.push("| --- | ---: | --- |");
    if (head.db_bytes) {
      lines.push(
        `| db:index.db | ${(head.db_bytes / (1024 * 1024)).toFixed(2)} MiB | after first |`,
      );
    }
    for (const [key, val] of Object.entries(head.indexing ?? {})) {
      if (val?.elapsed_ms != null) {
        const rss = val.peak_rss_kib ? `peak ${(val.peak_rss_kib / 1024).toFixed(1)} MiB` : "";
        lines.push(`| indexing:${key} | ${val.elapsed_ms} ms | ${rss} |`);
      }
    }
    for (const [key, val] of Object.entries(head.search ?? {})) {
      if (val?.median_ms != null) {
        lines.push(`| search:${key} | ${val.median_ms.toFixed(2)} ms | median |`);
      }
    }
  }
  return lines.join("\n");
}

function runJson(bin, args) {
  const stdout = execFileSync(bin, args, {
    cwd: REPO_ROOT,
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
  });
  const line = stdout
    .trim()
    .split(/\r?\n/)
    .reverse()
    .find((l) => l.trim().startsWith("{"));
  if (!line) throw new Error(`No JSON output from ${bin} ${args.join(" ")}`);
  return JSON.parse(line);
}

function binPath(dir, name) {
  return path.join(dir, `${name}${EXE}`);
}

function runSuiteForBins(
  binDir,
  { copilotDir, claudeDir, searchSessions, searchRows, scratchDir, repeats },
) {
  fs.mkdirSync(scratchDir, { recursive: true });
  const dbPath = path.join(scratchDir, "index.db");
  const searchDb = path.join(scratchDir, `search-${searchSessions}x${searchRows}.db`);
  for (const base of [dbPath, searchDb]) {
    for (const suffix of ["", "-wal", "-shm"]) {
      fs.rmSync(`${base}${suffix}`, { force: true });
    }
  }
  const workloadsBin = binPath(binDir, "indexing_workloads");
  const searchBin = binPath(binDir, "search_query_probe");

  const first = runJson(workloadsBin, ["first", copilotDir, claudeDir, dbPath]);
  const dbBytes = fs.existsSync(dbPath) ? fs.statSync(dbPath).size : 0;
  const tick = runJson(workloadsBin, ["tick", copilotDir, claudeDir, dbPath]);
  const incr = runJson(workloadsBin, ["incr", copilotDir, claudeDir, dbPath]);
  const searchRebuild = runJson(workloadsBin, ["search-rebuild", copilotDir, claudeDir, dbPath]);

  execFileSync(searchBin, ["generate", searchDb, String(searchSessions), String(searchRows)], {
    cwd: REPO_ROOT,
    stdio: "pipe",
  });
  const searchRaw = runJson(searchBin, ["measure", searchDb, String(repeats)]);
  const search = extractSearchMetrics(searchRaw);

  return {
    db_bytes: dbBytes,
    indexing: {
      first,
      tick,
      incr,
      "search-rebuild": searchRebuild,
    },
    search,
  };
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (opts.help) {
    console.log("See file header in scripts/perf/synthetic-suite.mjs for options.");
    return;
  }

  if (opts.build) {
    const res = spawnSync(
      "cargo",
      [
        "build",
        "--release",
        "-p",
        "tracepilot-bench",
        "--example",
        "performance_probe",
        "--example",
        "indexing_workloads",
        "--example",
        "search_query_probe",
      ],
      { cwd: REPO_ROOT, stdio: "inherit" },
    );
    if (res.status !== 0) process.exit(res.status ?? 1);
  }

  const headBins = path.join(REPO_ROOT, "target", "release", "examples");
  fs.mkdirSync(opts.outDir, { recursive: true });

  const copilotRoot = path.join(opts.outDir, `corpus-${opts.scale}`);
  const copilotDir = opts.copilotDir ?? path.join(copilotRoot, "copilot", "session-state");
  if (!opts.copilotDir && !fs.existsSync(copilotDir)) {
    execFileSync(
      binPath(headBins, "performance_probe"),
      ["generate", "--root", copilotRoot, "--scale", opts.scale],
      { cwd: REPO_ROOT, stdio: "inherit" },
    );
  }

  const head = runSuiteForBins(headBins, {
    copilotDir,
    claudeDir: opts.claudeDir,
    searchSessions: opts.searchSessions,
    searchRows: opts.searchRows,
    scratchDir: path.join(opts.outDir, "run-head"),
    repeats: opts.repeats,
  });

  const base = opts.baselineBinDir
    ? runSuiteForBins(opts.baselineBinDir, {
        copilotDir,
        claudeDir: opts.claudeDir,
        searchSessions: opts.searchSessions,
        searchRows: opts.searchRows,
        scratchDir: path.join(opts.outDir, "run-base"),
        repeats: opts.repeats,
      })
    : null;

  const report = { head, base };
  if (opts.jsonOut) {
    fs.writeFileSync(opts.jsonOut, `${JSON.stringify(report, null, 2)}\n`, "utf8");
  }
  console.log(formatMarkdownSummary(head, base));
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main();
}

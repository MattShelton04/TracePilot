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
 *   --scale <small|typical|large|massive>  Copilot corpus scale (default: large)
 *   --mixed                   Add 100 synthetic Claude sessions with subagents
 *   --baseline-first          Run baseline first for alternating trials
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

import { buildClaudeCodeSessions, claudeLanternSessionId } from "../fixtures/claude-code.mjs";
import { Transcript, text, toolUse } from "../fixtures/claude-transcript.mjs";

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const EXE = process.platform === "win32" ? ".exe" : "";

export function parseArgs(argv) {
  const opts = {
    outDir: path.join(REPO_ROOT, ".agent", "perf-suite"),
    scale: "large",
    mixed: false,
    baselineFirst: false,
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
      if (i + 1 >= argv.length || argv[i + 1].startsWith("--"))
        throw new Error(`Missing value for ${arg}`);
      return argv[++i];
    };
    const positive = () => {
      const value = next();
      if (!/^[1-9]\d*$/.test(value) || !Number.isSafeInteger(Number(value))) {
        throw new Error(`Expected a positive integer for ${arg}`);
      }
      return Number(value);
    };
    switch (arg) {
      case "--mixed":
        opts.mixed = true;
        break;
      case "--baseline-first":
        opts.baselineFirst = true;
        break;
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
        opts.searchSessions = positive();
        break;
      case "--search-rows":
        opts.searchRows = positive();
        break;
      case "--repeats":
        opts.repeats = positive();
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
  if (!["small", "typical", "large", "massive"].includes(opts.scale))
    throw new Error("Invalid scale");
  if (opts.mixed && (opts.claudeDir !== "-" || opts.copilotDir))
    throw new Error("--mixed requires synthetic inputs");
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
          `| search:${key.replaceAll("|", "\\|")} | ${b.median_ms.toFixed(2)} ms | ${val.median_ms.toFixed(2)} ms | ${formatSpeedup(b.median_ms, val.median_ms)} |`,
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
        lines.push(
          `| search:${key.replaceAll("|", "\\|")} | ${val.median_ms.toFixed(2)} ms | median |`,
        );
      }
    }
  }
  if (base) {
    const mismatches = digestDifferences(head.search, base.search);
    lines.push(
      "",
      mismatches.length
        ? "Search digest differences (review before interpreting timings) — " +
            mismatches.join(", ")
        : "All search digests agree.",
    );
  }
  return lines.join("\n");
}

export function digestDifferences(head, base) {
  const keys = new Set([...Object.keys(head), ...Object.keys(base)]);
  return [...keys].filter((key) => !head[key]?.digest || head[key].digest !== base[key]?.digest);
}

// Reuse the desktop fixture's parent/child links and add a long sequence of
// reads. The native result and message both contain the file text.
export function generateClaude(root, count = 100) {
  const template = buildClaudeCodeSessions().find((s) => s.id === claudeLanternSessionId);
  const usage = { input: 200, cacheRead: 1000, cacheWrite: 100, output: 120 };
  const content = "Synthetic file contents for indexing and search.\n".repeat(143);
  for (let i = 0; i < count; i++) {
    const sessionId = `b0010000-0000-4000-8000-${i.toString(16).padStart(12, "0")}`;
    for (const file of template.files) {
      const dest = path.join(root, file.path.replace(template.id, sessionId));
      fs.mkdirSync(path.dirname(dest), { recursive: true });
      let body = file.content.replaceAll(template.id, sessionId);
      if (dest.endsWith(`${sessionId}.jsonl`)) {
        const t = new Transcript({
          sessionId,
          cwd: "C:\\synthetic\\lantern",
          branch: "main",
          namespace: "b0020000",
          start: "2026-03-15T15:00:00Z",
        });
        t.lastUuid = body
          .trim()
          .split("\n")
          .map((line) => JSON.parse(line))
          .findLast((record) => record.uuid).uuid;
        for (let j = 0; j < 130; j++) {
          const id = `read_${j}`;
          t.prompt(`Review file ${j}`);
          t.call(`call_${j}`, [toolUse(id, "Read", { file_path: `file${j}` })], usage, "tool_use");
          t.toolResult(id, content, { type: "text", file: { content } });
          t.call(`reply_${j}`, [text(`Reviewed file ${j}`)], usage, "end_turn");
        }
        body += t.toJsonl();
      }
      fs.writeFileSync(dest, body, { flag: "wx" });
    }
  }
  return root;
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
  const workloadsBin = binPath(binDir, "indexing_workloads");
  const searchBin = binPath(binDir, "search_query_probe");

  const first = runJson(workloadsBin, ["first", copilotDir, claudeDir, dbPath]);
  const dbBytes = fs.statSync(dbPath).size;
  if (!dbBytes || !/^indexed=[1-9]/.test(first.steps?.phase1?.result ?? "")) {
    throw new Error("No sessions indexed. Check the provider roots before benchmarking.");
  }
  const tick = runJson(workloadsBin, ["tick", copilotDir, claudeDir, dbPath]);
  const incr = runJson(workloadsBin, ["incr", copilotDir, claudeDir, dbPath]);
  const searchRebuild = runJson(workloadsBin, ["search-rebuild", copilotDir, claudeDir, dbPath]);

  execFileSync(searchBin, ["generate", searchDb, String(searchSessions), String(searchRows)], {
    cwd: REPO_ROOT,
    stdio: "pipe",
  });
  const searchRaw = runJson(searchBin, ["measure", searchDb, String(repeats)]);
  const search = extractSearchMetrics(searchRaw);
  if (Object.keys(search).length !== 45 || Object.values(search).some((op) => !op.digest)) {
    throw new Error("Incomplete search probe output");
  }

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

  if (opts.jsonOut && fs.existsSync(opts.jsonOut)) {
    throw new Error("Choose a new --json path to preserve the previous report");
  }
  if (opts.build) {
    const res = spawnSync(
      "cargo",
      [
        "build",
        "--locked",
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

  for (const dir of [opts.copilotDir, opts.claudeDir]) {
    if (dir && dir !== "-" && !fs.statSync(dir).isDirectory())
      throw new Error("Expected a corpus directory");
  }
  // Never delete an existing index or reuse a half-generated fixture.
  const run = fs.mkdtempSync(path.join(opts.outDir, "suite-"));
  console.log("Scratch directory", run);
  const copilotRoot = path.join(run, "corpus");
  const copilotDir = opts.copilotDir ?? path.join(copilotRoot, "copilot", "session-state");
  if (!opts.copilotDir) {
    execFileSync(
      binPath(headBins, "performance_probe"),
      ["generate", "--root", copilotRoot, "--scale", opts.scale],
      { cwd: REPO_ROOT, stdio: "inherit" },
    );
  }
  const claudeDir = opts.mixed ? generateClaude(path.join(run, "claude")) : opts.claudeDir;
  const measure = (bins, name) =>
    runSuiteForBins(bins, {
      ...opts,
      copilotDir,
      claudeDir,
      scratchDir: path.join(run, name),
    });
  const baseline = () => (opts.baselineBinDir ? measure(opts.baselineBinDir, "run-base") : null);
  let base = opts.baselineFirst ? baseline() : null;
  const head = measure(headBins, "run-head");
  if (!opts.baselineFirst) base = baseline();

  const differences = base ? digestDifferences(head.search, base.search) : [];
  const report = { head, base, differences, baselineFirst: opts.baselineFirst };
  if (opts.jsonOut) {
    fs.mkdirSync(path.dirname(opts.jsonOut), { recursive: true });
    fs.writeFileSync(opts.jsonOut, `${JSON.stringify(report, null, 2)}\n`, { flag: "wx" });
  }
  console.log(formatMarkdownSummary(head, base));
  // Old versions left tied facet ordering unspecified. Surface those for
  // inspection, but a changed result page or count is always a failed check.
  if (differences.some((key) => !key.endsWith("|facets"))) process.exitCode = 1;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main();
}

# Changelog

All notable changes to TracePilot will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project loosely adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.9.4] - 2026-11-29

### Added

- **Linked pull requests** — Sessions show the GitHub pull requests they created, updated, merged or reviewed, in the session header, on session cards and in an Overview section with each pull request's other sessions. Open sessions keep each pull request's status, checks and review current through your GitHub CLI sign-in, which you can turn off in Settings → General. Paste a pull request URL or number into the session list search to find its sessions. Existing sessions pick up their links with a one-time re-index on first launch (#1071, #1073, #1082).
- **Readable tool calls** — Claude Code task lists and plan updates show as status checklists, Copilot CLI's macOS and Linux shell tools show terminal output, and JSON results from MCP and other tools are indented and highlighted (#1072, #1076, #1077).

### Changed

- **Lighter live refresh** — Auto-refresh uses about 60% less CPU when nothing has changed, reads a changed session once instead of twice, and pauses for views that are hidden (#1074, #1089, #1090).
- **Model pricing** — Copilot and Claude Code rates are refreshed for November 2026, adding GPT-6.1 Terra, GPT-6.2 Astra and Sol, Claude Fable 5.2, Claude Mythos 5.2, four Gemini 4 models and MAI Code 2 and 2 Flash (#1088).
- **Session list remembers your view** — Sort order and the repository and source filters are kept across restarts, and card footers stay on one line with exact values on hover (#1071, #1083).

### Fixed

- **Conversation and Timeline** — Replies sit between the tool calls they came between, and times show their date when a session runs past midnight or resumes another day. Claude Code slash-command output appears below its command, and sub-tabs keep your scroll position (#1077, #1079, #1081, #1084, #1086).
- **Analytics accuracy** — Custom ranges include runs from sessions resumed after them, the daily cost adds up to the headline, and errors land on the day they happened. Rebuilding analytics works for Claude Code–only users and keeps your filters (#1070, #1073, #1075, #1078, #1080, #1085, #1086).
- **Search** — Sessions with blank or NUL-filled tool output now finish indexing and become searchable. View in session lands on the matching tool call with its output showing, and results show local times (#1074, #1079, #1081, #1087, #1089).
- **Export** — Markdown exports summarize every tool call with the app's tool names, and redaction covers skill contents and Windows paths with spaces. Presets keep their privacy options, and a failed export no longer leaves an empty or broken file (#1072, #1077, #1078, #1080, #1081, #1084, #1087).
- **Smaller fixes** — A session that fails to open offers Retry, the tab strip keeps the active session in view, numbers round into the next unit ("1M", "1m 0s"), Reset Everything clears all remembered state, and update-check errors say what went wrong (#1074, #1082, #1083, #1086).

## [0.9.3] - 2026-10-18

### Added

- **Recorded requests** — For Claude Code 2.1.301 and later, a session's Context tab shows each request's system prompt, tool list and settings for the main agent and each subagent. Those sessions also open several times faster (#1064, #1066).
- **More of Claude Code sessions** — A Todos tab rebuilt from the session's task list, `ExitPlanMode` plans shown as Markdown with their approval, prompts typed mid-turn with their pasted images, and the session scratchpad in the Explorer (#1031, #1038, #1053, #1054).
- **Event payloads and message copy** — Events tab rows open to show their JSON, and each chat prompt and reply has a copy button (#1046, #1052).

### Changed

- **Costs in dollars everywhere** — Copilot costs show in USD (AI Credits at $0.01 each) like Claude Code, with AI Credits kept as secondary detail (#1033).
- **New data folder** — New installs keep TracePilot's data in `~/.tracepilot`. Existing installs keep using `~/.copilot/tracepilot`, and nothing is moved (#1032).
- **Redesigned Metrics tab** — Headline numbers, cost by token kind and model, ranked model and agent breakdowns, a prompt-cache plot and a changed-files tree (#1055).
- **Remembers where you were** — Session tabs keep their views, Analytics its filters and Export its options across restarts, and going back returns the session list and Search to the same scroll position (#1046, #1060).
- **Better search** — Ctrl+K finds sessions by name, repository, folder, branch or ID; terms like `index.ts` match as written; `and`, `or` and `not` in lowercase are searched as words; whole long replies are indexed; and Ctrl+Enter opens a result at its turn (#1046, #1052, #1061, #1062, #1064).
- **Faster** — The session list appears straight away with hundreds of sessions, and indexing, search and export do less repeated work (#1027, #1059).

### Fixed

- **Costs and credits** — Claude Code sessions closed before saving their totals, resumed runs and 1M-context models are priced fully, with `≥` marking lower bounds. Running Copilot sessions show the AI Credits already recorded (#1034, #1051, #1056, #1067).
- **Analytics accuracy** — Date ranges count only usage inside them, presets cover exact UTC days, resumed sessions fill their days, errors count apart from rate limits, and small day-chart bars reach their value (#1043, #1045, #1049, #1058, #1063).
- **One repository filter** — Every page offers the same repositories and folders as the session list, including Claude Code sessions that record only their folder, and the filter keeps one width (#1053, #1056, #1061, #1066).
- **Sessions with a cut-off line** — A session whose last line was cut off by a crash or closed terminal is listed, searchable and counted again (#1047, #1048, #1050, #1058).
- **Session detail** — Unfinished tool calls in ended sessions read "Did not finish", events sit in turn order, Timeline opens on a view with data, and tabs no longer show zeros before loading (#1035, #1043, #1057, #1058, #1061, #1062).
- **Export and Compare** — Markdown exports keep code fences and tables intact and include Claude Code cost, presets apply their full options, failures say why, and Compare shows unknown values as "—" (#1039, #1045, #1052, #1057, #1061, #1062).
- **Smaller fixes** — Setup finishes without Copilot CLI, Escape and arrow keys act on the dialog on top, Copy Resume Command starts in the session's folder, worktree clean-up asks first, and the app stays usable at the 960×640 minimum (#1028, #1036, #1056, #1057, #1063, #1067).
- **Security updates** — Updated rustls and quinn-proto to fix published advisories (#1027, #1068).

## [0.9.2] - 2026-10-11

### Added

- **Claude Code sessions (experimental)** — Claude Code sessions appear alongside Copilot CLI sessions in the session list, Conversation, Metrics, Analytics, Search and Export, with estimated API-equivalent costs, reasoning effort and an estimated context breakdown. First-run setup turns it on when sessions are found, and **Settings → Claude Code** can raise the transcript cleanup period in one click (#897, #900, #920, #921, #927, #929, #959, #960, #974, #1000, #1002, #1003, #1008).
- **Live state and resume** — Running Claude Code and Copilot CLI sessions show **Busy** or **Waiting**, and **Resume in Terminal** reopens a Claude Code session in its folder (#936, #951, #1001).
- **Update check in the version popup** — Click the version number to check for and install updates (#970).
- **Background task results** — Background agents and shells show how they finished on the card that started them, and notifications that wake a session read as short cards (#933, #950, #958, #979).

### Changed

- **Redesigned Overview, Analytics, Tools and Code** — The session Overview opens with headline numbers, a turn-activity chart and tiles for outcome, incidents and changes. Analytics, Tools and Code share a dashboard of per-day charts whose choices are remembered, and Analytics loads from a background cache (#994, #1004, #1009).
- **Source switch** — Sessions, Analytics and Search switch between All, Copilot and Claude Code, and Search accepts `source:copilot` and `source:claude` (#919, #953, #978).
- **Project folders** — Sessions without a repository show and filter by their working folder (#952, #975).
- **Models page charts** — Four charts compare cost efficiency, spend share, model profiles and model mix, replacing the radar and scatter charts (#932).
- **Cost across sources** — With both sources, Analytics and Models total cost in USD, counting AI Credits at $0.01 each (#971).
- **Format diagnostics** — Copilot CLI and Claude Code format diagnostics live in **Settings → Logs & Diagnostics** (#934, #972).
- **Faster indexing and search** — First-time indexing uses several cores, startup maintenance no longer blocks indexing, and Search and export previews load from cache (#962, #981, #996, #997, #1010).
- **Model pricing** — Refreshed Copilot rates for 10 October 2026 and Claude Code estimates, adding Claude Haiku 5.5 and Claude Mythos 5 and 5.1 (#964, #991).
- **Sessions branch filter removed** — Branch names stay searchable and visible on session cards (#923).
- **Website and development** — The landing page shows the current app, including Claude Code sessions, and local Rust builds are faster for parallel worktrees (#931, #1012).

### Fixed

- **macOS and Linux** — Detect & Connect and Launch UI Server work outside Windows, a slow login shell no longer delays launching from the Dock, and launching with a prompt works on macOS 12 (#956, #998).
- **Smaller fixes** — Search deep-links land on the right turn, graphs zoom only with Ctrl + scroll so they no longer trap page scrolling, running Claude Code sessions count changed lines, token counts in the billions read as `12.6B`, redacted exports also redact subagent descriptions, and pop-out windows load Metrics (#973, #987, #990, #1007, #1014, #1015, #1016, #1017).

## [0.9.1] - 2026-10-05

### Added

- **macOS preview build** — Releases include an Apple Silicon disk image. The app isn't notarized, so the first launch needs **Open Anyway** in Privacy & Security. After that it updates in one click from inside the app. The update dialog explains macOS steps, including moving the app out of the disk image so it can update itself. A Copilot CLI installed through Homebrew, npm or a version manager is found even when TracePilot is opened from Finder (#877).
- **Reasoning effort** — The session header, Overview and Metrics show the reasoning effort the session is using, and each turn in the Compact and Timeline views shows the effort it ran at (#882).
- **Motion** — Charts draw in the first time their data appears, headline numbers count up, and tab underlines slide between tabs. The system reduced-motion setting is now respected across the whole app (#873).
- **Website** — TracePilot has a [landing page](https://mattshelton04.github.io/TracePilot/) with a live demo and platform-aware download buttons (#871, #872, #878, #883).

### Changed

- **Copilot CLI 1.0.91 support** — All persisted event types are recognized, including repeated skill invocations and the skill context the model received. Existing indexes refresh once on launch (#876).
- **Shell exit codes** — A shell command that exits non-zero now shows an amber `exit N` chip instead of a success tick. It isn't marked as a failed tool, because agents often run tests and linters that are expected to fail (#882).
- **Timeline phases** — Steering messages and background-agent notifications no longer start a new phase in the Timeline swimlanes (#882).
- **Model pricing** — Refreshed Copilot rates for 4 October 2026, adding Claude Sonnet 5.5 and GPT-6.1 Sol. Models GitHub no longer lists keep their last known rates for estimates (#874).
- **Development workflow** — Faster CI with stronger validation, and parallel isolated app instances with task cards for autonomous agents (#879, #884, #885).

### Fixed

- **Indexing and skill accuracy** — Sessions with fractional AI Credit totals or truncated emoji output index again, and unedited skills are no longer marked "Changed since used" (#876).
- **Analytics and metrics consistency** — Tool and daily activity figures agree between Analytics and session Metrics, sessions with missing usage telemetry show as unavailable rather than zero, and cost estimates are complete. Live conversations reuse already-rendered turns while streaming (#881).
- **Search palette** — Results from an earlier query no longer replace those for the current one (#886).
- **Quieter logs** — A disabled SDK, a deleted open session and overlapping indexing are no longer reported as failures (#876).

## [0.9.0] - 2026-09-27

### Added

- **Live terminal sessions** — Watch Copilot CLI sessions running in a terminal as they happen. TracePilot joins sessions started with `--ui-server` as an observer, which is now the default for sessions it launches or resumes in a terminal. The session list marks them Live or Watching, and Settings controls auto-attach (#853).
- **Inter-agent communication** — A new Timeline → Messages mode shows how a session's agents communicated, as a sequence diagram, time lanes or a playback graph, with a shared message log. Subagent panels show the messages each agent received and sent. `read_agent`, `write_agent` and `list_agents` render as rich results with named agent chips, and Analytics adds cross-session messaging stats (#851).
- **Agents explorer** — Configuration → Agents lists built-in, personal and project agents, plus agents seen only in sessions, with per-agent usage, a definition editor, an effective-config view and `/subagents` overrides. Analytics gains an Agents panel (#831, #847).
- **Skills usage analytics** — The Skills Manager, a new Usage tab in the Skill Editor and an Analytics panel show how often each skill is invoked, what triggered it and how many tokens it injected. Unused, dormant, drifted and shadowed skills are flagged, and skill calls in a conversation link to their usage (#841).
- **Prompt-cache insights** — See whether a session's prompt cache is warm, expiring or expired, with a live countdown in the session header and at the end of the conversation. Resume dividers explain likely cache breaks. Metrics adds a Prompt Cache section with estimated miss cost, Model Comparison shows observed cache TTLs, and Analytics summarises resumes after expiry (#830, #842, #847).
- **Model changes in the conversation** — Mid-session `/model` switches, auto-mode choices and reasoning-effort changes now appear in the conversation. The current model is derived from the event log, so running and resumed sessions show the model actually in use (#847).

### Changed

- **Official Copilot SDK** — The Copilot SDK Bridge now uses the official `github-copilot-sdk`. Its settings lead with connection status and terminal sessions, with connection targets ("Private CLI" or "CLI server") under Advanced. Detaching never shuts down a CLI session, SDK-launched sessions approve tool permissions only when Auto-approve is on, and the sidebar SDK button shows progress (#852, #853).
- **Rich tool results** — Tool results show complete data by default, including web search source cards and citations, SQL results, grouped search and glob results from current CLIs, and titled `ask_user` choices. Full-output controls now behave the same across renderers (#854, #856).
- **Reasoning previews** — Collapsed reasoning previews every section heading, and expanded reasoning shows later headings as section labels (#842, #847).
- **Copilot CLI built-in discovery** — Built-in skills and agents are found for every installation method, including npm, nvm, fnm, Volta, pnpm, Bun, Homebrew, `COPILOT_CLI_DIST_DIR` and `PATH`. Personal skills also load from `~/.agents/skills` and `COPILOT_SKILLS_DIRS` (#844).
- **Model pricing** — Refreshed Copilot rates for 27 September 2026, adding Claude Opus 5.5, GPT-6 Sol, GPT-6 Luna and Grok 4.7 with their long-context tiers (#855).
- **Performance** — Faster first-run indexing, with build progress shown on the session list and after Skip setup. Long conversations lay out only visible turns, and overlapping index requests queue instead of failing (#832, #849, #857).
- **Index upgrade** — Existing indexes refresh automatically on first launch to backfill session models, prompt-cache windows, and skill and agent usage.
- **Development workflow** — Pull requests get whole-PR visual reports with difference images, per-chunk bundle comparisons, base-vs-head benchmarks and native Windows installer tests (#833, #843, #848, #849).

### Fixed

- **Prompt-cache accuracy** — Fewer false "likely cache break" warnings, correct handling of auto mode, and recorded cache expiry shown for ended sessions (#830, #842, #847).
- **Large sessions** — Metrics for very large sessions stay responsive, and the Prompt Cache table pages and filters long idle histories (#847, #854).
- **Reliability** — Hardened settings persistence, factory reset, indexing and SDK lifecycles, cancelled stale indexing work cleanly, and removed vulnerable Rust dependencies (#849, #857).
- **Configuration views** — Config Injector model selects show models the registry doesn't list, and Worktree Manager rows align correctly (#847, #854).

## [0.8.2] - 2026-09-13

### Added

- **Per-agent session metrics** — Compare main and nested agent usage, with sortable tables, activity links and cache-read breakdowns (#811).

### Changed

- **Copilot CLI compatibility** — Support 1.0.83 with more accurate agent status and usage totals, while preserving older sessions. Existing indexes refresh for corrected accounting (#811).
- **Model pricing** — Updated Copilot model rates for September 2026, including GPT-6 Astra (#810).
- **Skills management** — Improved imports, editing and token estimates, with protection for unsaved edits and existing asset files (#789, #813).

### Fixed

- **Desktop usability and reliability** — Improved smaller-window layouts and keyboard access, and fixed settings, analytics, exports and macOS/Linux session launching (#788, #812, #813).

## [0.8.1] - 2026-08-02

### Fixed
- **Session Explorer file-content copying** — Restored the file viewer's copy-content action so file contents can be copied directly from Session Explorer (#785)

## [0.8.0] - 2026-07-26

### Added
- **Exact Context Capture** — See the precise request payload sent to the LLM for any given session, including the full system prompt, tool definitions, and conversation history as the model received them (#773)
- **Builtin skill browsing in the Skill Editor** — Packaged Copilot CLI skills are now surfaced directly in the Skills Manager (#782)
- **Month-to-date time range for Analytics** — A new date range preset aligned to the current billing cycle is available across all analytics views (#782)

### Changed
- **"Experimental Features" → "Additional Features"** — The settings section has been reorganized into two groups: Recommended (Skills, Export, Exact Context Capture) and Experimental (MCP Servers, Session Replay, Copilot SDK Bridge, Config Injector, Alerts), with a clear stability warning on the latter (#781)
- **Lower default session cache** — The in-memory session cache now defaults to 10 (previously 30) and is user-configurable in Settings, with prioritized foreground loading and optimized prefetch (#778)
- **CSV export removed** — CSV has been dropped as a session export format; JSON and Markdown remain available (#780)
- **CI/CD pipeline optimizations** — GitHub Actions workflows restructured with dedicated composite actions for Node/pnpm, Rust, and Tauri Linux setup; improved caching, concurrency controls, and dependency pinning (#774)
- **Repository reliability improvements** — Pinned Node.js version, upgraded workspace dependencies, hardened external link handling, improved config persistence, and expanded test coverage across the CLI, UI, and Rust backend (#775)
- **Context Visualizer module decomposition** — The Context tab, context window builder, and session-DB parser were split into focused sub-modules with dedicated test suites (#779)

### Fixed
- **Release notes visible before downloading updates** — The What's New modal can now display changelogs for an upcoming release while the update is still downloading, rather than requiring the install to complete first (#777)
- **Context Timeline accuracy for subagents** — Fixed ownership attribution so main-agent context is no longer conflated with subagent context; added system prompt size estimation before shutdown and snapshot tracking across turns (#783)

## [0.7.1] - 2026-07-21

### Added
- **Session Explorer overhaul** — Safely preview raster images with zoom/pan, inspect JSON/JSONL trees, browse CSV/TSV tables with remembered format view modes, search session files by name or content with auto-expanding folders, find matches within open files, and expand large previews up to 16 MiB

### Fixed
- **Analytics, pricing, and chart usability** — Keep chart tooltips within the viewport, simplify AIC fallback pricing in settings, and refine interactive hit areas across Analytics, Code Impact, and Tool views (#751)

## [0.7.0] - 2026-07-19

### Added
- **Context Visualizer** — A new Context tab charts how session context changes by turn or elapsed time, separates system prompt, tool definition, and conversation tokens, marks compactions and session events, and ranks the tool types and individual calls contributing the most context
- **Session Explorer file actions** — Copy a selected file's absolute path from the viewer, or right-click files and folders to copy paths or contents and open their locations in the system file browser

### Changed
- **AI Credits are now a first-class cost metric** — Observed AIC now flows through session summaries, per-model and per-segment metrics, analytics, comparisons, CLI output, and Markdown exports; compatible historical sessions fall back to clearly labelled token-based estimates
- **Copilot CLI v1.0.71 telemetry** — Added tracking for usage checkpoints and session-limit changes, including context tiers and AIC caps, and corrected accounting for cumulative shutdown snapshots across resumed sessions
- **Copilot CLI package path compatibility** — Config injection and version discovery now resolve platform-specific package directories on Windows, macOS, and Linux, with a fallback to the legacy `universal` layout
- **Current model and pricing data** — Updated the registry with new Copilot models, refreshed AIC and token rates, and long-context pricing tiers selected by input-token thresholds

## [0.6.7] - 2026-05-17

### Added
- **Project Skill Discovery** — The Skills Manager now automatically discovers and surfaces skills encountered within your active projects

### Changed
- **Copilot CLI alignment** — Session names now read the new `name` field from Copilot's `workspace.yaml`
- **UI Refinements** — Improved timeline alignments, sticky headers for the subagent panel, and internal refactoring of Export and Analytics views for better maintainability

### Fixed
- **CLI Turn Snippets** — Terminal turn previews now safely normalize snippets instead of lossily stripping HTML

## [0.6.6] - 2026-05-10

### Added
- **Inline skill invocation rendering** — conversation views now show skill calls as dedicated session events instead of burying them inside generic tool activity

### Changed
- **Usage-based Copilot pricing support** — pricing settings, session metrics, analytics, and model comparison now understand the newer AI Credit / usage-based billing model
- **Better objective and cost visibility** — active session objectives are surfaced more clearly, and analytics cost series/distributions are easier to interpret
- **UI polish across core surfaces** — sidebar, search palette, session views, and shared tool-renderer chrome now feel more consistent and readable

### Fixed
- **Copilot CLI 1.0.40 compatibility** — newer permission-related events and payload shapes now parse and render correctly

## [0.6.5] - 2026-05-03

### Added
- **Custom storage path support** — setup and Data & Storage now support custom Copilot and TracePilot home directories, including custom session directories, without breaking session discovery
- **Richer tool-call rendering** — `apply_patch` diffs and `ask_user` prompts now render in dedicated UI components instead of generic fallbacks

### Changed
- **Live session viewing is more reliable** — Copilot SDK deltas render correctly, tool partial output now appears inline, pop-out windows keep auto-scroll behavior, and unnecessary SDK refresh work is skipped when the feature is disabled
- **Session metadata is more accurate** — indexed sessions now preserve Copilot CLI version attribution more consistently, with supporting SQLite schema improvements under the hood
- **Storage/path handling is more consistent** — setup, settings, launcher integration, and backend session discovery now share a centralized path model

### Fixed
- **Security hardening for detached terminal launch** — detached process spawning is now protected against command injection
- Nested folders now render correctly in file-browser trees
- Explorer tab width is constrained more cleanly, and disabled button states are more consistent and accessible across the UI

### Removed
- The experimental AI Tasks surface, including its task dashboard, preset-management views, and related backend orchestration plumbing
- Session health scoring
- The Token Flow Sankey tab

## [0.6.4] - 2026-04-27

### Added
- **GPT-5.5 model support** in the model registry and config injector
- **Bespoke syntax highlighter overhaul** — correct Rust lifetimes, TS template literals and regex-vs-division, JSX/TSX, YAML anchors; ReDoS-hardened with a bounded LRU cache

### Changed
- **Copilot CLI 2026-04 `settings.json` migration support** — config injector reads both `settings.json` and the legacy commented `config.json`, surfaces parse errors, and only writes user-editable keys back
- **Improved Copilot SDK integration** — bridge survives app reloads, pop-out windows can drive their own session, and assistant/reasoning deltas stream live in chat; clicking a system notification opens the matching session
- **More aggressive session preloading** — direct UUID path resolution eliminates redundant directory scans (was running 6× per prefetch); session caches grow from 10 → 30 to match the prefetch window
- **Tech debt** — continued backend module decomposition, typed `SessionId` newtype across hot paths, consolidated error taxonomy, expanded typed Tauri bindings, and new CI checks (CSP, doc links, ADRs, public-API baseline)

### Fixed
- Markdown bullets and numbered lists now render in chat (a global CSS reset was stripping list markers)
- Session File Explorer no longer flashes or scroll-jumps on auto-refresh; new sessions and todos are picked up between reindexes
- SQLite session-DB viewer: added Schema tab, resizable columns, cell-expand modal, and always-on headers for empty tables
- Subagent Panel consolidated into a single unified view with a chronological reasoning + tool activity stream

## [0.6.3] - 2026-04-19

### Added
- **Pop-out session windows** — open any session in its own dedicated window by dragging a tab out of the strip, or Ctrl+clicking a session in the list. Multi-tab session viewing with drag-to-reorder, keyboard navigation, context menu, and tab state persisted across restarts
- **Session File Explorer** — new Explorer tab in session detail lets you browse and view all files inside a session's state directory directly in the app, with type-aware rendering for Markdown, code, JSONL, YAML, TOML, and more; binary and SQLite files shown as placeholders; path traversal protected
- **System prompt visibility** — `system.message` events (e.g. injected system prompts) now appear as a collapsible panel above session events in the conversation view
- **Structured checkpoint rendering** — checkpoints with the standard XML schema now render with collapsible sections, section icons, and a raw/structured toggle; the checkpoint list is redesigned as a compact vertical timeline with expand-all; compaction events link directly to their associated checkpoint

### Changed
- **Session export now on by default** — the Export button is now accessible directly from the session detail panel without enabling a feature flag; new presets (Full Archive, Minimal Team Log, Agent Context, Full-Fidelity Backup), raw zip export option, and richer subagent metadata in Markdown output
- **Session indexing performance** — session event parsing now uses an LRU cache (keyed on file size + mtime) to eliminate redundant re-parses; reindex is debounced within a 2-minute window; FTS health and browse-facet results are cached, significantly reducing latency when navigating between views
- **Reduced SQLite allocation pressure** — SQL placeholder string generation now uses a single pre-allocated buffer instead of hundreds of heap allocations per batch; search filter helpers updated to match
- **Session launcher supports complex prompts** — the `--interactive` prompt argument is now reliably encoded on all platforms using PowerShell stop-parsing / Base64 decode, supporting prompts with quotes, backslashes, and newlines that previously caused launch failures
- **Tech debt: major codebase decomposition** — IPC hardening and Tauri capability scoping (main vs viewer windows), `runAction`/`runMutation` codemod across all 14 Pinia stores, `tauri-specta` type binding generation, `PageShell` layout adoption across 13 views, and comprehensive security hardening in the Rust backend (input validation, error scrubbing, safe path handling)

### Fixed
- Subagent model attribution corrected; a warning badge is shown when a subagent's reported model doesn't match the session model
- Rich tool rendering compatibility with real session data; several display regressions resolved

## [0.6.2] - 2026-04-12

### Added
- **AI Tasks** (experimental) — define reusable task presets with context-aware prompts, dispatch them through a Copilot CLI orchestrator, and monitor runs from dedicated dashboard, detail, and preset-management views. Enable in **Settings → Experimental**. Very rough implementation (not recommended yet)
- **Live session steering via Copilot SDK** (experimental) — connect TracePilot to an active Copilot CLI session and send follow-up messages from the chat view. Enable in **Settings → Experimental**. Prone to bugs - not recommended for use yet.

### Changed
- **Copilot CLI v1.0.24 support** — added coverage for new session fields including reasoning tokens, request IDs, and subagent performance metrics, improving compatibility and analytics fidelity on newer sessions
- Search and indexing are more robust — CLI search now includes assistant and tool content, while index DB maintenance and opening safeguards reduce bloat and improve refresh reliability

### Removed
- Deprecated `exportSession()` client API — use `exportSessions()` instead (same functionality, accepts a single config)

## [0.6.1] - 2026-03-31

### Added
- **Skills Manager** — create, edit, and manage Copilot CLI skills from the desktop; import from a local path, file, or any GitHub repository (including private repos via the `gh` CLI); IDE-style editor with live Markdown preview, YAML frontmatter editing, and an integrated asset browser. Enable in **Settings → Features**
- **MCP Server Manager** — add, configure, and health-check MCP servers with full Copilot CLI config compatibility; import server definitions from file or GitHub; browse available tools with expandable input schemas. Enable in **Settings → Features**
- TracePilot App Automation skill — built-in Copilot CLI `SKILL.md` for automating the desktop app via WebView2 CDP, with launch, connect, and smoke-test e2e scripts

### Fixed
- Session overview and chat now auto-refresh when background subagents complete; `read_agent` calls are visible inline and in-progress durations no longer show 0 ms
- Search facet and stats queries silently discarded results on SQLite row errors; errors now propagate correctly
- CLI showed a raw stack trace when `~/.copilot/session-state` was absent; replaced with a clean, actionable error message
- Chat scrollbar visibility; light-mode chart hover styling
- 9 missing CSS design token variables that caused silent visual regressions across multiple views

## [0.6.0] - 2026-03-29

### Added
- **Session Export/Import** (experimental) — export sessions to JSON (lossless `.tpx.json`), Markdown, or CSV with preset configurations, granular section selection, privacy-aware redaction (paths, secrets, PII), and live preview. Import `.tpx.json` archives with conflict resolution. Enable in **Settings → Features**
- **Conversation Chat overhaul** — subagent activity now renders as interactive cards with slide-out detail panels instead of inline tool dumps; progressive disclosure collapses tool-heavy turns; cross-turn subagent aggregation groups child activity under the originating agent; intent and memory shown as inline pills
- **Parallel session indexing** — sessions now index concurrently via Rayon with an optimized release profile and parser preallocation, significantly reducing initial and incremental indexing time
- **4.8× faster search indexing** — bulk FTS5 write strategy eliminates per-row trigger overhead for large reindexes (41 s → 9.3 s on 275 sessions / 327K rows)
- **Theme-aware shell renderer** — PowerShell and terminal tool output now follows your active theme instead of a fixed dark palette
- **Performance monitoring infrastructure** — tracing spans across hot Rust paths, IPC timing instrumentation, perf budgets, and bundle analysis CI workflow
- **Update check on startup** is now enabled by default for new installations — disable in **Settings → Updates**

### Changed
- Consolidated structured logging across the entire desktop app; silent catch blocks now surface warnings via `logWarn`
- Smoother loading screen animations tuned for faster indexing runs
- CSS design system: hardcoded colors replaced with theme tokens, refined micro-interactions and animations
- Search browse presets streamlined; duplicate search calls on pagination reset and view navigation eliminated

### Fixed
- FTS turn attribution now correctly matches reconstructor turn boundaries
- Missing or corrupt `workspace.yaml` no longer causes FK constraint errors during search indexing
- Markdown export: proper newline spacing between blockquotes; links open externally
- Shared formatters hardened against non-finite numeric inputs
- Chart tooltips restored; search first-run empty state properly styled

## [0.5.1] - 2026-03-26

### Added
- **Search overhaul**: tool results indexing (2.5× more searchable content), session-grouped results with collapsible headers, and FTS health status bar
- **Token/cost attribution improvements** with session activity display (#133)
- **BranchSelector** with inline search, custom values, and default reset (#128)
- Replay turn-load failure surfacing with retry support (#115)

### Changed
- Consolidated shared utilities (formatters, chart geometry, SQLite helpers, error handling) into `@tracepilot/types` (#136, #140, #149, #118)
- Typed `IndexerError` replaces `anyhow::Result` in tracepilot-indexer (#110)
- Extracted `useAsyncGuard` composable for race-condition-safe async (#152)
- Split monolithic test file and `types/index.ts` into focused modules (#116, #106)

### Fixed
- FTS wildcard queries and integrity checks (#155)
- Session start detection (#156) and Copilot path warnings (#159)
- Ctrl+K no longer hijacks focus while typing in inputs (#111)
- Timeline overlap detection (#109)

## [0.5.0] - 2026-03-24

### Added
- **Search browse mode** with presets (All Errors, User Messages, Tool Calls) and event-level deep-linking to exact tool calls (#87)
- **Unified Session View** in Agent Tree with failure reasons and expandable outputs (#86)
- **Worktree favourites** (#85)
- **Accessibility**: focus trap, ARIA semantics, and keyboard navigation in search palette and tabs (#102)

### Changed
- **Security hardening**: tightened CSP and trimmed Tauri capabilities (#98, #102)
- **Typed error handling**: all Tauri commands return structured `BindingsError` instead of raw strings (#102)
- **Modular Rust backend**: split monolithic `lib.rs` into domain command modules (#102)
- Read-only DB connections for all query operations (#87)
- Significant deduplication: shared composables, formatters, chart styles, and SQL helpers (#81, #88, #90, #91, #93, #96)

### Fixed
- Race conditions in preferences, search facets, and session detail loads via generation tokens (#98)
- Turn model attribution no longer inherits from subagent child tool calls (#86)
- FTS query sanitisation for special characters (#87)
- Setup wizard restart when shutdown midway through (#101)
- External link handling, CLI argument validation, TypeScript/Rust type alignment (#98, #103)

## [0.4.0] - 2026-03-23

### Added
- **Full-text search** with global search palette (`Ctrl+K` / `⌘K`), dedicated search view with content-type filters, facets, BM25 relevance ranking, and deep-link to matching conversation turn (#78)
- Auto-indexing of search content after session indexing; manual "Rebuild Search Index" button in **Settings → Data & Storage** (#78)
- **Session replay overhaul**: transport bar with play/pause/step controls and playback speed, event ticker, step navigator sidebar, and rich per-step content rendering. Currently an experimental feature (#58)
- **In-app auto-updater** with progress bar and one-click relaunch for installed builds; install-type-aware update instructions detect source, installed, or portable and show appropriate steps. Will go-live when repo becomes public (#62)
- **Launcher template system overhaul**: new default templates (Multi Agent Code Review, Write Tests), emoji icons, dismissable defaults, and usage tracking (#66)
- **Content width presets** (Standard, Wide, Full Width, Custom) and **UI scale slider** in **Settings → Appearance** (#71)
- **Markdown rendering** in conversation messages, replay content, and tool results — opt-in via Settings (#72)
- **Session Plan card** on Overview tab with collapsible Markdown rendering; expandable checkpoint content with inline Markdown preview (#73)
- **One-click CLI interactive session** launch with prompt from the desktop app (#77)
- Structured logging system with `tauri-plugin-log` — captures all Rust (`tracing::*!`) and frontend logs to rotating log files (#59)
- **Settings → Logs & Diagnostics** section: view log directory, open in explorer, export all logs to a single file, and configure log level (#59)
- Frontend error logging: `ErrorBoundary` and global error handler now write to log file (not just devtools console) (#59)
- Per-target log filtering to suppress noisy third-party crate output (tao, wry, reqwest, etc.) (#59)
- **Session data optimization**: LRU turn cache (instant repeat visits), freshness-based auto-refresh (skip redundant fetches), server-computed argument summaries, stripped `transformedUserMessage` from IPC (#67)
- Command Centre: repository count in hero card, 5-minute data cache with background refresh (#66)
- `pnpm start` convenience command for quick clone-and-run setup (#62)

### Changed
- App-wide **toast notification system** replaces inline messages and `alert()` calls; styled confirm dialogs replace browser `confirm()`; consistent loading spinners and error states with retry across all views (#70)
- **Session list cards redesigned** with icon-based stats and restructured toolbar layout (#76)
- Config Injector improvements: batch backup, backupable-files picker, backup diff preview for restores (#61, #75)
- User messages visually separated in Compact conversation mode (#75)
- Removed "Settings are stored locally" stub banner from Settings page

### Fixed
- Chart layout fixes in Code Impact view; comma formatting for large numbers and costs across all analytics views (#75)
- Config Injector "Reset All Defaults" now correctly re-syncs model dropdowns (#61)
- Worktree create modal now shows repo dropdown and auto-loads branches in All Worktrees mode (#77)
- Factory reset no longer leaves a ghost `config.toml` that skips the setup wizard on relaunch
- **Security hardening**: path traversal prevention for template IDs, parameterized SQL limits, 1 MB file size cap on template reads, env var name validation in shell commands (#69)

## [0.3.0] - 2026-03-21

### Added
- Orchestration feature (preview): launch Copilot CLI sessions, manage git worktrees, and inject config — all from the desktop app (#48)
- Config injection: set default models for Copilot CLI subagents (explore, task, code-review, general-purpose) to increase their effectiveness (#48)
- Git worktree management with repo registry persistence, disk usage tracking, branch listing, and lock/unlock support (#54)
- Session incident tracking with health scoring incidents displayed in overview tab and analytics dashboard (#50)
- Compaction and rate limit event rendering in conversation view (#52)
- What's New improvements: sidebar version link reopens modal, "View Release Notes" button in Settings, update notification moved to sidebar footer (#55)
- External link support via tauri-plugin-opener with Tauri/browser fallback (#55)
- Automated Windows installer and standalone exe builds in release workflow (#53)
- Feature flags system with experimental features toggle in Settings (#49)
- Time range filter enhancements for analytics views (#50)

### Changed
- Decomposed SettingsView into 8 focused sub-components for maintainability (#49)
- Decomposed SetupWizard into step components with extracted navigation composable (#49)
- Refactored data access layer: centralised database queries and preferences storage with `prefsStore.whenReady` for reliable config hydration at startup (#51)
- Improved CLI tool reliability and command utilities (#47)

### Fixed
- Terminal instances no longer shut down when the application exits — new 3-tier detach strategy (`CREATE_BREAKAWAY_FROM_JOB` → WMI `Win32_Process.Create` → graceful `CREATE_NEW_CONSOLE` fallback) (#56)
- Agent Tree and Todo dependency graph rendering bugs (#52)
- External links now open in system browser instead of failing silently (#55)
- What's New modal no longer shows "Updated from v0.0.0" when manually opened (#55)

## [0.2.0] - 2026-03-19

### Added
- Session explorer with searchable, filterable card grid and full-text search (SQLite FTS5)
- Conversation viewer with three modes (Chat, Compact, Timeline) and subagent attribution
- 19 specialized tool renderers (code diffs, grep results, shell output, SQL, web search, etc.)
- Analytics dashboard with token usage, sessions per day, cost trends, and model distribution
- Tool analysis with invocation frequency, success rates, and day × hour activity heatmap
- Code impact analysis with file type breakdown, most-modified files, and additions/deletions over time
- Model comparison with per-model token stats, cost breakdown, and radar charts
- Cost tracking: Copilot premium request cost + wholesale API cost with configurable prices
- Todo dependency graph visualisation
- Session comparison with normalization modes (raw, per-turn, per-minute)
- Active session detection with terminal resume capability
- Dark, light, and system themes with indigo accent
- Setup wizard with directory validation and live indexing progress
- Single source of truth versioning (workspace Cargo.toml → all crates + Tauri app)
- Update detection: opt-in GitHub API check with 24-hour caching
- "What's New" modal shown automatically on version change
- Manual update check and git info display in Settings
- CI/CD workflows for testing, linting, and automated GitHub releases
- Conventional commits enforcement via lefthook and git-cliff changelog generation
- Version bump script for monorepo-wide releases

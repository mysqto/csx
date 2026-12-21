# AGENTS.md — working in the `csx` repo

A guide for coding agents. Read it before touching this tree. `csx` is a local
full-text + hybrid search engine over AI-coding session transcripts (Claude
Code, Codex CLI, Devin CLI). The whole design exists to keep one invariant true:

> **Every real OS/network side effect sits behind a trait whose only real
> implementation lives in a `*_shim.rs` file. All decision logic lives outside
> shims and is unit-tested. Coverage target: ≥98% line AND region.**

If you internalize one thing, make it that.

---

## Build / test / lint

```sh
cargo build
cargo test
cargo fmt
cargo clippy --all-targets --all-features -- -D warnings
```

All four must be green before you finish. `cargo fmt` and a clippy run with
`-D warnings` are non-negotiable.

Dependencies are lean and pinned in `Cargo.toml`; do not add crates casually.
The sanctioned set: `rusqlite` (feature `bundled` — ships SQLite incl. FTS5 +
trigram), `ureq` (blocking HTTP), `notify` (FS watch), std `UnixListener`
(sockets), `serde`/`serde_json`, `clap` (derive), `sha2`, `walkdir`,
`thiserror`/`anyhow`. Do **not** use `sqlite-vec`; embeddings are `f32` BLOBs
compared with cosine in Rust.

There is a hard project rule: one specific company code-name (the four-letter
string used internally at the author's employer) must never appear anywhere in
this repo — code, comments, tests, fixtures, docs, or sample data.

---

## Coverage discipline (the important part)

Run coverage with Homebrew LLVM so `llvm-cov`/`llvm-profdata` match the
toolchain:

```sh
LLVM_COV="$(brew --prefix llvm)/bin/llvm-cov" \
LLVM_PROFDATA="$(brew --prefix llvm)/bin/llvm-profdata" \
cargo llvm-cov \
  --all-features \
  --ignore-filename-regex '(_shim\.rs$|/main\.rs$)' \
  --summary-only
```

**Ignore regex:** `(_shim\.rs$|/main\.rs$)`. That is the coverage boundary — the
`*_shim.rs` adapters plus the trivial `main.rs` entry point (which only
delegates to `csx::run`). Everything else must be covered.

Rules that keep coverage reachable:

- A `*_shim.rs` file holds a trait's **real** adapter and *nothing a test needs
  to reach*: no branching, no parsing, no decisions. If you find yourself
  writing an `if`/`match` that matters inside a shim, it belongs in a non-shim
  module behind the trait.
- Reading files/dirs under a **temp root** is testable — do it directly, no
  shim. Only the live FS *watcher* and the network/sockets/stdio/`git`-binary
  need shims.
- Every non-shim module carries its own `#[cfg(test)] mod tests` exercising all
  branches with fakes, `tempfile`-style temp dirs, and `:memory:` SQLite.

---

## Architecture / module map

Ports (traits) are consumed by pure logic; the matching `*_shim.rs` supplies the
one real adapter.

| Module              | Role                                                                 | Port(s) → shim                          |
| ------------------- | -------------------------------------------------------------------- | --------------------------------------- |
| `model.rs`          | Canonical domain types: `Tool`, `Role`, `Account`, `MessageRecord`, `SessionMeta`. | —                          |
| `error.rs`          | `Error` / `Result`.                                                  | —                                       |
| `db/mod.rs`         | `Db` over `rusqlite`; owns schema (FTS5 + trigram), upserts, scoped `search`. Tested on `:memory:`. | — (no shim needed)   |
| `source/mod.rs`     | `SessionSource` trait + `SessionFile` / `ParsedDelta`.               | `SessionSource` (adapters, no shim — read temp roots) |
| `source/claude.rs`  | `ClaudeSource` adapter (`~/.claude`).                                | —                                       |
| `source/codex.rs`   | `CodexSource` adapter (`~/.codex`).                                  | —                                       |
| `source/devin.rs`   | `DevinSource` adapter (`~/.local/share/devin/cli/sessions.db`, opened read-only). | —                         |
| `source/jsonl.rs`   | JSONL read helpers (whole-file + offset).                            | —                                       |
| `source/fileid.rs`  | Stable file keys, size/mtime.                                        | —                                       |
| `index.rs`          | `sync` — the incremental indexer (watermarks, repo resolution).      | —                                       |
| `refresh.rs`        | Stale-index check for `tabs --closed`: stamp and lock files, `maybe_refresh`. | consumes `Spawner`                      |
| `refresh_shim.rs`   | `RealSpawner` (detached `csx sync` child process in its own process group). | `Spawner` → **shim**             |
| `repo.rs`           | Stable repo-id resolution from git output.                           | consumes `GitRunner`                    |
| `git_shim.rs`       | Real `git` subprocess adapter.                                       | `GitRunner` → **shim**                  |
| `output.rs`         | Pure `Format` (Human/JSON) rendering of every result type.           | —                                       |
| `cli.rs`            | clap types, per-command handlers, `dispatch`, `AskEngine` and `TabsRunner` ports. | —                  |
| `cli_shim.rs`       | `run`, the one impure entry point (real env, stdout, on-disk db), and `RealTabs`, the `TabsRunner` adapter (macOS only). | **shim** |
| `daemon.rs`         | `Clock`, `Debouncer`, `watch_loop`, request handler / `serve_*`.     | consumes `Clock`, `FileWatcher`, `Listener`/`Conn` |
| `clock_shim.rs`     | `SystemClock` (monotonic `Instant`).                                 | `Clock` → **shim**                      |
| `watch_shim.rs`     | `NotifyWatcher` (the `notify` crate).                                | `FileWatcher` → **shim**                |
| `transport_shim.rs` | `UnixSocketListener` / `UnixConn`.                                   | `Listener` / `Conn` → **shim**          |
| `mcp.rs`            | Pure JSON-RPC handler: `initialize`, `tools/list`, `tools/call`.     | —                                       |
| `mcp_shim.rs`       | Line-delimited stdio transport pumping the handler.                  | **shim**                                |
| `embed.rs`          | `Embedder` port, `cosine`, `rrf`, `EmbeddingStore` (BLOB vectors).   | consumes `Embedder`                     |
| `embed_shim.rs`     | `VoyageEmbedder` HTTP adapter.                                       | `Embedder` → **shim**                   |
| `rag.rs`            | `ChatClient` port, hybrid `retrieve`, cited prompt assembly, `RagEngine` (`AskEngine` impl). | consumes `ChatClient`, `Embedder` |
| `chat_shim.rs`      | `AnthropicChat` — the Messages HTTP adapter.                         | `ChatClient` → **shim**                 |
| `analyze.rs`        | Session analysis (`Analyzer`, entities, prompt hashing) + store.     | consumes `Embedder`/`ChatClient` ports  |
| `tabs/mod.rs`       | Tab and agent types, the OS ports (`OsaRunner`, `CommandRunner`, `TtyWriter`, `Sleeper`), `TerminalBackend`, sorting and query matching; `TERMINALS`, `installed_terminals` (Spotlight by bundle id) and `launch` (start a terminal, poll until ready). | defines the ports |
| `tabs/app.rs`       | The list pipeline (join tabs, tmux and herdr panes, and agents) and `focus` routing by ref. | consumes the ports |
| `tabs/ghostty.rs`, `iterm2.rs`, `terminal_app.rs`, `kitty.rs`, `wezterm.rs`, `rex.rs` | One `TerminalBackend` per terminal: build commands, parse output, open a tab that types a line (`open_tab`). `rex.rs` also lists remote Rex hosts with `rex -S <label>` and builds their agents from Rex's block methods (`process`, `program_status`, `title`, `program_resume_records`), because csx cannot read another machine's process table or session files. A backend can add per-host warnings through `list_with_warnings`. | consume `OsaRunner` / `CommandRunner` / `Sleeper` |
| `tabs/inner.rs`     | Inner layers: nest the panes of a multiplexer after the outer tab that runs its client, and find a session's client ttys. | — |
| `tabs/tmux.rs`, `tabs/herdr.rs`, `tabs/process.rs` | tmux and herdr panes and clients in the `inner` shapes; the `ps` process table. | consume `CommandRunner` |
| `tabs/closed.rs`    | Closed sessions for `csx tabs --closed`: indexed sessions no detected agent runs, with title, last prompt and resume command. | — (reads the index and transcripts under a root) |
| `tabs/open.rs`      | `csx tabs open`: look the session up in the index, check folder and id, focus the tab that already runs it, else `open_tab` with the resume line. | consumes the ports |
| `tabs/render.rs`    | Pure human, JSON and Alfred rendering of a `TabsReport`.              | —                                       |
| `tabs/os_shim.rs`   | `RealOsa`, `RealCommand`, `RealTty`, `RealSleeper`.                   | tab ports → **shim**                    |
| `agent/*`           | `Agent` trait, `registry()`, `detect`; `claude.rs`, `codex.rs`, `generic.rs` (process-name agents). | consume `ProcessTable`   |
| `agent/devin.rs`    | Devin agent: session from the pid lock file, details from `sessions.db` (read-only). | —                        |
| `alfred/mod.rs`     | `prefs_dir` and `install`: writes the embedded workflow from `contrib/alfred/csx-tabs/` (`info.plist`, `csx.sh`, and `open.sh`, the terminal picker and `csx tabs open` step). Keeps `prefs.plist`, where Alfred stores the user's keywords and saved terminal. Its tests run `open.sh` with stub `csx` and `osascript` commands. | consumes `CommandRunner` |

`contrib/raycast/csx-tabs/` is a separate TypeScript project, the Raycast
extension. It runs `csx tabs --json`, `csx tabs --closed --json`, `csx tabs focus -- <ref>`,
`csx tabs terminals --json` and `csx tabs open`, so the JSON shape is its contract. The Raycast
Store wants only what users run in the extension folder, so its tests live in
`contrib/raycast/test/`. `test/fixtures/report.json` there holds one report, with `rows`,
`warnings` and `closed`, and both `render_json_matches_raycast_fixture` in `tabs/render.rs` and
the extension tests check it. If you rename or remove a field in `tabs/mod.rs`, update the
fixture, `src/lib/rows.ts`, `src/lib/terminals.ts` (the TS side of the `terminals` JSON) and the
demo csx together. `contrib/raycast/demo/` holds a stand-in `csx` that prints made-up rows for
store screenshots. Run the checks in `contrib/raycast/csx-tabs`: `npm run build`,
`node --test ../test/*.test.ts ../demo/demo.test.ts`, `npx tsc -p ../test/tsconfig.json`,
`npx eslint src`, `npx prettier --check .` and
`npx prettier --config .prettierrc --check ../test ../demo`.

Data flow: **sources → `index::sync` → `Db` (FTS5/trigram + `embeddings`
BLOBs) → `search` / `rag::retrieve` → `output` / `AskEngine` → CLI, daemon, or
MCP surface.**

---

## How to add an agent

An agent is an AI coding tool that `csx tabs` can recognize in the process
table. It does not need an indexed transcript, so it has its own string id and
does not touch `Tool` in `model.rs`.

1. If the tool only needs to be recognized by its process name, add its name
   to `GENERIC_TOOLS` in `src/agent/generic.rs` and a test next to the others.
2. If the tool keeps local session data (id, title, last prompt, status), add
   `src/agent/<tool>.rs` and implement `Agent`: `tool()` (stable id),
   `matches(process)`, and `enrich(process, ctx)` to fill an `AgentInfo`. Read files
   under the injectable paths in `AgentContext`, never a hard-coded `~`.
3. Register it in `registry()` in `src/agent/mod.rs`.
4. Origin: csx hides agents that a program or another agent started. The
   process ancestry rule in `agent::detect` covers every tool with no work.
   If the tool has a print or headless mode, add its flags: override
   `Agent::origin` (see `automated_if_marker`), or fill `print_markers` for a
   generic tool. Add only flags that you checked in the tool's own help. If
   the tool's session data records who started it, set `AgentInfo::origin`
   in `enrich`; the process result wins when both exist.
5. Test with temp directories and fixture session files. No shim is needed.
6. Add the tool to the README if users should know about it.

## How to add an inner layer

An inner layer is a multiplexer, such as tmux or herdr, that runs inside an
outer terminal tab. `tabs/inner.rs` does the nesting and the client lookup.

1. Add `src/tabs/<layer>.rs` with an `ID` and a list function. It returns
   `InnerPane` and `InnerClient` values. The pane ref is `<ID>:<rest>`. The
   pane and client ttys have no `/dev/`.
2. Find the clients in the `ps` process table: a client is a process on a tty.
   Its `session` must match the session of the panes that it shows.
3. Add a focus function that switches the layer to the pane.
4. In `tabs/app.rs`, collect the panes and clients in `list`, and add a
   `focus` route by `ID`. The route switches the pane, then calls `focus_tty`
   on each tty from `inner::client_ttys`, as `focus_herdr` does.
5. Add the id to the filter ids if users can pick it with `--terminal`, and
   add a display name to `contrib/raycast/csx-tabs/src/lib/rows.ts`.

---

## The canonical `MessageRecord` contract

Every adapter must normalize to exactly this (`src/model.rs`). Do not add
tool-specific fields; put tool quirks in the adapter, not the schema.

```rust
pub struct MessageRecord {
    pub session_id: String,   // session this message belongs to
    pub tool: Tool,           // Tool::ClaudeCode | Tool::Codex | Tool::Devin
    pub seq: u64,             // 0-based monotonic order within the session
    pub ts: i64,              // unix seconds
    pub role: Role,           // User | Assistant | Tool | System
    pub tool_name: Option<String>, // set when role == Tool
    pub uuid: Option<String>, // source-provided id, when available
    pub text: String,         // extracted plain-text body (what gets indexed)
    pub cwd: Option<String>,  // working dir recorded for the message, if any
}
```

Session-level aggregate is `SessionMeta` (`session_id`, `tool`,
`project_path`, `repo_id`, `project_name`, `git_branch`, `account`, `first_ts`,
`last_ts`). `Tool` and `Role` have stable lowercase string forms
(`as_str`/`from_str`) — `claude-code`, `codex`, `devin`; `user`, `assistant`, `tool`,
`system` — and those strings are what land in storage and CLI flags. Keep them
stable.

---

## Adding a new `SessionSource` adapter

1. Create `src/source/<tool>.rs`. Implement `SessionSource`:
   - `tool(&self) -> Tool` — add a variant to `Tool` in `model.rs` first
     (extend `as_str`/`from_str` and their roundtrip test).
   - `discover(&self) -> Result<Vec<SessionFile>>` — walk files under an
     **injectable root** (`Self::new(root)` for tests, `Self::from_env()` for
     production). Never hard-code `~`.
   - `parse(&self, f, from_watermark) -> Result<ParsedDelta>` — parse only
     content past the watermark; return normalized `MessageRecord`s, a
     `SessionMeta`, and the `new_watermark`.
   - Set `SessionMeta::origin` when the transcript records who started the
     session (`Origin::User`, `Automated` or `Subagent`). Leave it `None`
     when this parse cannot tell; the index keeps the stored value. Store
     user-role text that the person did not type (subagent tasks, injected
     context) as `Role::System`.
   - Optionally override `account()` and `config_dir()`.
   - Bump `parser_version()` whenever a change alters what `parse` stores.
     The indexer then reads every session of the source again, in place.
2. Reuse `source/jsonl.rs` (read-whole / read-from-offset) and
   `source/fileid.rs` (file keys, size/mtime) — do not re-implement them.
3. Because discovery/parsing read a temp-rootable directory, **no shim is
   needed**: unit-test the adapter directly against a temp dir with fixture
   transcripts.
4. Re-export from `source/mod.rs` and (if part of the public surface) `lib.rs`.
5. Wire the new source into `default_sources()` in `cli_shim.rs` (the impure
   wiring point) — that file has no logic to test, so this stays covered.
6. Add fixtures (below) and tests covering: empty file, watermark resumption,
   malformed lines, and account attribution (or its absence).

Nothing else needs to change: index, search, RAG, MCP, and the daemon are
tool-agnostic by construction.

---

## Fixtures

Test fixtures live under `tests/fixtures/`, mirroring each tool's real on-disk
layout:

- `tests/fixtures/claude/.claude.json` — account attribution source.
- `tests/fixtures/claude/projects/<project>/…/*.jsonl` — Claude transcripts.
  Real Claude Code writes them as `projects/<encoded-cwd>/<uuid>.jsonl` (directly
  in the project dir); discovery accepts any `*.jsonl` under `projects/`, so a
  `sessions/` subdir works too.
- `tests/fixtures/codex/sessions/YYYY/MM/DD/*.jsonl` — Codex rollouts.

Add fixtures for a new adapter under `tests/fixtures/<tool>/…` matching its real
directory shape. Keep fixtures small and synthetic, and observe the naming
rule above (the forbidden company code-name) in every fixture and sample.

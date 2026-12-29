# Changelog

All notable changes to csx are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.4.0] - 2026-12-29

### Added

- **Remote Rex hosts.** `csx tabs` also lists the tabs of the other Rex
  servers in `rex hosts list`, with a 3-second limit per host. A remote row
  shows its host (`rex@studio` in the table and Alfred, `Rex · studio` in
  Raycast) and has a `rex:@<host>/<session>/<window>/<block>` ref. csx takes
  the agent details from Rex: the tool from the program in the block, the
  title, busy or idle and the current activity from the status the agent
  reports, and the session id from its resume command. A host that does not
  answer is skipped. Remote rows have no last prompt and no resume command.
- **Focus a remote tab.** `csx tabs focus` selects the session and tab in the
  Rex app when the app is connected to the host. If it is not connected,
  csx says to switch to the host in Rex first.
- JSON rows gain `host` and agents gain `activity`. Both are left out when
  empty. Search matches them too.

### Security

- Text from a remote host loses its control characters, and the human table
  strips them from every cell and warning. Remote session, window and block
  ids must be ASCII letters, digits, `:`, `-`, `_` or `.` and must not start
  with `-`. csx skips other ids and refuses a ref that contains one.

## [0.3.0] - 2026-12-08

### Added

- **Devin CLI sessions are indexed.** `csx sync`, `serve` and `mcp` read
  `~/.local/share/devin/cli/sessions.db` (or `$XDG_DATA_HOME/devin/cli`) with
  tool id `devin`, so `--tool devin` scopes queries to them. csx opens the
  database read-only and never writes to it. Messages that context compaction
  or a retry copies are indexed once, and system prompts are skipped.
  User-role messages that Devin did not mark `is_user_input` are stored with
  role `system`.
- **`csx tabs` recognizes Devin.** A running `devin` process shows its session
  id, title, last prompt, working directory and last activity, and a resume
  command (`cd '<cwd>' && devin -r <id>`).
- `csx-pick.fish` resumes Devin sessions with `devin -r <id>`.
- **Raycast extension.** `contrib/raycast/csx-tabs/` adds Search AI Sessions
  and Search Terminal Tabs to Raycast. Both list rows from `csx tabs --json`,
  focus the tab on Return, and copy the resume command, session id or folder.
- **Resume closed sessions.** `csx tabs --closed [--closed-limit N]` lists
  closed Claude Code, Codex and Devin sessions from the index after the open
  rows, and `--json` adds a `closed` array. csx skips a session that runs, has
  a missing or unsafe folder, or has a folder path that is not absolute. If
  the process list is unreadable, csx hides the list and warns.
- **Rex support.** `csx tabs` lists the tabs and panes of Rex, focuses them,
  and opens a tab to resume a closed session (`--terminal rex`). Alfred and
  Raycast show Rex. csx finds the `rex` command on PATH or in the Rex app
  folder, and never starts a Rex server to list or focus.
- **herdr support.** herdr panes are listed under the terminal tab that runs
  their herdr client, like tmux panes, and agents in them are detected. Focus
  switches herdr to the pane, then focuses that tab.
- **`csx tabs terminals [--json]`** lists the installed terminals.
  **`csx tabs open --terminal <id> <tool> <session id>`** opens a new tab in
  the session folder and runs the resume command. If the session already runs
  in a tab, csx focuses it. Terminal.app opens a new window.
- **Background index refresh.** With `--closed`, csx starts `csx sync` in the
  background if `~/.csx/last-sync` is older than 60 seconds and no fresh
  `~/.csx/sync.lock` exists. `csx sync` and `csx serve` update the stamp.
- **Alfred and Raycast resume closed sessions.** Closed sessions come last in
  the AI sessions list. Return opens one in the saved terminal, or asks for a
  terminal and saves it. In Alfred, Ctrl+Return picks a terminal for one
  session. In Raycast, use Resume in Another Terminal. The Alfred workflow
  gets a "Terminal" setting.
- **Only your sessions by default.** csx records who started each session:
  you, a program (`claude -p`, an SDK, `codex exec`) or another agent. It
  reads Claude Code `entrypoint`, Codex `session_meta.source` and, for
  running agents of every tool, the process ancestry and print-mode flags.
  `csx tabs`, Alfred and Raycast hide automated and subagent sessions. Use
  `csx tabs --automated`, or the "Show automated sessions" setting in Alfred
  and Raycast, to show them. JSON rows and closed sessions gain `origin`.
- **Subagent prompts no longer count as yours.** Claude Code subagent files
  stay with their parent session, but their prompts are stored as system
  messages. Titles, last prompts and search show only what you typed.
- **Sessions are read again after a parser change.** Each source has a
  parser version. The next `csx sync` reads sessions from older versions
  again, one session per transaction, so lists never show a gap.
- **Alfred shows the last active time.** Open AI session rows and closed
  sessions show how long ago the session was last active, for example
  `5m ago` or `2d ago`. Raycast shows it as a date on the right, with the full
  time in the tooltip.

## [0.2.0] - 2026-10-27

### Added

- **`csx tabs`** lists the tabs of Ghostty, iTerm2, Terminal.app, kitty and
  WezTerm, and the tmux panes inside them. It shows the AI agent that runs in
  each tab (Claude Code, Codex and other tools), with session title, last
  prompt and busy or idle status. Options: `--agents`, `--terminal`, `--json`
  (an object with `rows` and `warnings`), `--alfred`, `--kitty-socket` and
  query words.
- **`csx tabs focus <ref>`** brings a tab to the front.
- **`csx alfred install`** installs the Alfred workflow from the binary, keeps
  the keyword of the older Claude Tabs workflow and removes that workflow.
- **`--tabs-hotkey <SPEC>` and `--agents-hotkey <SPEC>`** on `csx alfred install`
  set the hotkeys of the "Terminal tabs" and "AI sessions" triggers, for
  example `--agents-hotkey alt+a`. A hotkey needs at least one modifier.
  Reinstalling keeps a hotkey you set in Alfred.
- kitty sockets: `--kitty-socket` (also on `focus`), then `KITTY_LISTEN_ON`, then
  `<TMPDIR>/kitty-<pid>` of each running kitty.
- Agents without a tty (such as `codex app-server`) are not listed. A resumed
  Codex session (`codex resume <id>`) gets its title from the rollout with that id.
- macOS only. On other systems `csx tabs` prints an empty list.
- The iTerm2, kitty and WezTerm backends are built from documentation and are
  not tested live.

## [0.1.1] — 2026-07-06

### Changed

- **`serve` and `mcp` are now runnable.** The daemon (file-watching + socket
  query server) and the MCP stdio server were present as tested logic in 0.1.0
  but their CLI commands were placeholders; both are now wired end-to-end.
  `csx serve` runs the daemon; `csx mcp` speaks MCP JSON-RPC over stdio.

## [0.1.0] — 2026-07-06

First release.

### Added

- **Index** — reads AI-coding session transcripts into a local SQLite database
  with two FTS5 indexes (a word tokenizer for prose, a trigram tokenizer for
  substring/code search).
- **Adapters** — `SessionSource` implementations for **Claude Code** and
  **Codex CLI** (both JSONL), sharing one canonical `MessageRecord`.
- **Scoped query** — BM25 + recency ranking with snippets, filterable by
  account, org, profile, tool, repo, cwd, branch, session, role, tool-call, and
  time range; `--code` selects the trigram index.
- **Repo-level grouping** — sessions are keyed by a stable `repo_id`
  (normalized origin remote → root-commit SHA → path), so one repo is one unit
  across worktrees, machines, and accounts.
- **Incremental indexing** — per-file watermarks (byte offset for JSONL) and
  file-identity dedup; re-sync cost scales with new conversation, not history.
- **Daemon** — a resident query + index service with a file watcher and a
  socket query server.
- **Hybrid search + RAG** — vector cosine + reciprocal-rank fusion over the
  keyword results, and `csx ask` for cited answers.
- **MCP server** — exposes `search_sessions`, `get_session`, and `ask_sessions`
  so an MCP client can search your history.
- **CLI** — `sync`, `query`, `list`, `sessions`, `show`, `current`, `ask`,
  `serve`, `mcp`, with human and `--json` output.
- **Docs & tooling** — README, `AGENTS.md`, a `csx-pick` fish integration under
  `contrib/fish/`, a GitHub release workflow, and a Homebrew cask.

### Notes

- Test suite covers logic to ≥98% line and region; OS/network I/O lives in
  `*_shim.rs` files behind traits (see `AGENTS.md`).

[0.4.0]: https://github.com/mysqto/csx/releases/tag/v0.4.0
[0.3.0]: https://github.com/mysqto/csx/releases/tag/v0.3.0
[0.2.0]: https://github.com/mysqto/csx/releases/tag/v0.2.0
[0.1.0]: https://github.com/mysqto/csx/releases/tag/v0.1.0

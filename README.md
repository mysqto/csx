# csx

**Fast local full-text + hybrid search over your AI-coding session transcripts.**

`csx` indexes the transcripts that Claude Code, the Codex CLI and the Devin CLI
leave on disk and makes them searchable from your terminal: full-text (BM25), code-substring
(trigram), and hybrid semantic retrieval — all scoped by account, org, repo,
tool, branch, working directory, role, and time. It runs entirely on your
machine against an embedded SQLite database; nothing leaves your laptop unless
you explicitly turn on the retrieval-augmented `ask` command.

- **Multi-tool.** One index spans every AI-coding tool you use. Adapters
  normalize each tool's on-disk format into a single message schema.
- **Scoped.** Every query narrows by any combination of scope flags.
- **Local and fast.** Embedded SQLite with FTS5 + trigram; no server required.
- **Optional daemon, MCP, and RAG.** Keep the index warm with a file-watching
  daemon, expose search to agents over MCP, or ask grounded questions.

---

## Install

### Homebrew (macOS & Linux)

```sh
brew tap mysqto/csx https://github.com/mysqto/csx
brew trust mysqto/csx        # newer Homebrew requires trusting a third-party tap
brew install --cask csx
```

The cask is regenerated with real checksums by each release
(`.github/workflows/release.yml`), so it tracks the latest tag.

> Recent Homebrew refuses to load a cask from an untrusted tap until you run
> `brew trust <tap>` (a one-time consent). Skipping it yields "Refusing to load …
> from untrusted tap"; `brew trust mysqto/csx` fixes it.

### Prebuilt binary

Download the tarball for your platform from the [latest release][releases],
extract it, and put `csx` on your `PATH`. Assets are named
`csx-<tag>-<target>.tar.gz`, each with a matching `.sha256`:

| Platform | Target |
| --- | --- |
| macOS Apple Silicon | `aarch64-apple-darwin` |
| macOS Intel | `x86_64-apple-darwin` |
| Linux x86_64 | `x86_64-unknown-linux-gnu` |
| Linux ARM64 | `aarch64-unknown-linux-gnu` |

### From source

```sh
cargo install --git https://github.com/mysqto/csx   # or, in a clone: cargo install --path .
```

Every method produces a single `csx` binary. SQLite (with the FTS5 and trigram
extensions) is compiled in via `rusqlite`'s `bundled` feature, so there is no
system SQLite dependency.

[releases]: https://github.com/mysqto/csx/releases/latest

### Configuration via environment

| Variable             | Purpose                                                        | Default               |
| -------------------- | -------------------------------------------------------------- | --------------------- |
| `CSX_DB`             | Path to the index database.                                    | `~/.csx/index.sqlite` |
| `CLAUDE_CONFIG_DIR`  | Claude Code config root to index.                              | `~/.claude`           |
| `CODEX_HOME`         | Codex CLI config root to index.                                | `~/.codex`            |
| `XDG_DATA_HOME`      | Devin CLI data root is `$XDG_DATA_HOME/devin/cli` when set.     | `~/.local/share/devin/cli` |
| `ANTHROPIC_API_KEY`  | Enables the `ask` command (RAG answers).                       | unset (ask disabled)  |
| `CSX_CHAT_MODEL`     | Chat model `ask` uses when `ANTHROPIC_API_KEY` is set.         | `claude-opus-4-8`     |
| `VOYAGE_API_KEY`     | Adds dense embeddings to `ask` for hybrid retrieval.           | unset (BM25 only)     |
| `CSX_EMBED_MODEL`    | Embedding model id used when `VOYAGE_API_KEY` is set.          | `voyage-3`            |

When `ANTHROPIC_API_KEY` is unset, `ask` reports that it is not configured
rather than fabricating an answer; every other command works fully offline.

---

## Usage tour

Point `csx` at your transcripts once with `sync`, then query. Re-run `sync`
whenever you want to pick up new sessions, or run the daemon (`serve`) to keep
the index warm automatically.

### `csx sync`

Walks the configured sources, incrementally parses any new transcript content
(watermarked per file, so re-syncs are cheap), resolves each session's repo id
via `git`, and upserts messages into the FTS + trigram indexes.

```sh
csx sync          # human summary
csx sync --json   # { "files_seen", "messages_added", "sessions_touched", ... }
```

### `csx query <text>`

Full-text search across all indexed messages, newest-relevant first.

```sh
csx query "flaky retry backoff"
csx query "TODO(perf)" --code            # trigram substring match (exact, code-aware)
csx query "panic" --tool codex --limit 5 --json
```

- `--code` switches from the BM25 full-text index to the trigram substring
  index — use it for literal code fragments, identifiers, and punctuation that
  a tokenizer would drop.
- `--limit N` caps the number of hits (default 20).
- `--json` emits machine-readable hits.

### `csx list`

Summarizes the indexed sources: each account/profile per tool, with message and
session counts. Answers "whose transcripts, from which tool, are in here?"

```sh
csx list
csx list --json
```

### `csx sessions`

Lists sessions (most recent last-activity first), honoring every scope flag.
This is the command the `ccswitch` integration pipes into a fuzzy finder.

```sh
csx sessions --tool claude-code --repo github.com/acme/api --limit 20
csx sessions --branch main --since 1719792000 --json
```

### `csx show <session-id>`

Prints a single session's full message stream in order.

```sh
csx show 4f2a...c19
csx show 4f2a...c19 --json
```

### `csx current`

Shows the active account per tool (the identity most recently seen indexing),
so you can confirm which login `sync` is attributing sessions to.

```sh
csx current
csx current --json
```

### `csx ask <question>`  (RAG)

Answers a natural-language question grounded in your transcripts. Retrieval
fuses the BM25 ranking with a vector-cosine ranking (reciprocal-rank fusion)
when embeddings are available, assembles the top passages into a cited context,
and asks the model to answer only from that context — with `[n]` citations back
to the sessions used.

```sh
export ANTHROPIC_API_KEY=sk-...      # required for ask
export VOYAGE_API_KEY=pa-...         # optional, enables hybrid (dense) retrieval
csx ask "how did we end up fixing the parser deadlock?" --repo github.com/acme/api
csx ask "what did I try for the CI timeout?" --tool codex --limit 8 --json
```

### `csx serve`  (daemon)

Runs a background daemon that watches the source directories, debounces bursts
of writes into a single incremental re-index, and answers scoped query requests
over a Unix socket. Keeps the index continuously up to date without repeated
manual `sync` runs.

### `csx mcp`  (Model Context Protocol)

Speaks MCP JSON-RPC over stdio so an agent can search your sessions as a tool.
It advertises three tools: `search_sessions` (query + optional scope),
`get_session` (by id), and `ask_sessions` (RAG question + optional scope). Wire
it into any MCP-capable client as a stdio server whose command is `csx mcp`.

### Scope flags

Every scoped command (`query`, `sessions`, `ask`) accepts any combination of
these; they are ANDed together:

| Flag              | Restricts to…                                        |
| ----------------- | ---------------------------------------------------- |
| `--account <uuid>`| a source account UUID                                |
| `--org <uuid>`    | a source organization UUID                           |
| `--profile <name>`| a named profile                                      |
| `--tool <id>`     | a tool: `claude-code`, `codex` or `devin`            |
| `--repo <id>`     | a repository id (normalized remote, root-commit, …)  |
| `--cwd <path>`    | a session working directory / project path           |
| `--branch <name>` | a git branch                                         |
| `--session <id>`  | a single session                                     |
| `--role <role>`   | a message role: `user`, `assistant`, `tool`, `system`|
| `--tool-call <n>` | messages that invoked tool call `<n>`                |
| `--since <unix>`  | messages at or after a unix timestamp (seconds)      |
| `--until <unix>`  | messages at or before a unix timestamp (seconds)     |

---

## Terminal tabs, Alfred and Raycast

`csx tabs` lists the tabs of your terminal apps. It also shows which tab
runs an AI coding agent, such as Claude Code, Codex or Devin. You can then jump to
any tab from the command line or from Alfred. This feature works on macOS
only. On other systems `csx tabs` prints an empty list.

```sh
csx tabs                      # every tab of every running terminal
csx tabs --agents             # only tabs that run an agent
csx tabs --terminal ghostty   # only one terminal (repeat the flag for more)
csx tabs fix login            # only rows that match every word
csx tabs --json               # {"rows": [...], "warnings": [...]}
csx tabs --alfred             # Alfred script filter JSON
csx tabs --closed             # also list closed sessions you can resume
csx tabs --closed --closed-limit 20  # list at most 20 closed sessions
csx tabs --closed --automated # also list sessions that a program started
csx tabs focus <ref>          # bring one tab to the front
csx tabs terminals --json     # installed terminals that `open` can use
csx tabs open --terminal ghostty codex <session id>  # resume in a new tab
csx alfred install            # install or update the Alfred workflow
```

`--json` prints one object. `rows` holds the tabs. `warnings` holds short
messages about terminals that could not be read. `--alfred` and `--json`
cannot be used together. Each row has a `ref`. Pass it to `csx tabs focus`.
A row can have no `ref`. You cannot focus it, but you can still copy from it.

### Closed sessions

A closed session is an indexed Claude Code, Codex or Devin session that no
tab runs now. Add `--closed` to list them after the open rows. With `--json`,
they are in a `closed` array. Each entry has the tool, session id, title,
folder, last prompt, last activity and resume command. The default limit is
50. Use `--closed-limit <N>` to change it.

csx skips a session in these cases:

- An agent still runs the session.
- The folder of the session no longer exists, or is not an absolute path.
- The folder name has a control character or a backslash. csx cannot type it
  safely.
- The session has no folder in the index, its id is not valid, or its config
  folder has a control character or a backslash.

If csx cannot read the process list, it hides the closed list and prints a
warning.

The list comes from the index. If you add `--closed`, csx checks the file
`~/.csx/last-sync`, next to the index. If it is older than 60 seconds, csx
starts `csx sync` in the background. It does not start a second sync while a
`~/.csx/sync.lock` file is younger than 5 minutes. `csx sync` and `csx serve`
update the stamp too. The list you see now can be a little old. The next
call shows the new sessions.

### Your sessions and automated sessions

Some sessions are not yours. A script, an SDK or another AI agent started
them. Examples are `claude -p`, `codex exec`, review jobs that a hook starts,
and subagents. `csx tabs` hides these agents and sessions. Add `--automated`
to show them too. In that case, the Alfred subtitle and the table name the
origin, for example `automated` or `subagent`.

Each agent and each closed session has an `origin` in the JSON:

| `origin`      | Meaning                                                        |
| ------------- | -------------------------------------------------------------- |
| `"user"`      | You started it in a terminal or an editor.                     |
| `"automated"` | A program started it: print mode, an SDK, `codex exec`.        |
| `"subagent"`  | Another AI agent started it.                                   |
| `null`        | csx cannot tell. These rows are always shown.                  |

For indexed sessions, csx reads the origin from the session files:

| Tool        | Source of the origin                                                       |
| ----------- | -------------------------------------------------------------------------- |
| Claude Code | `entrypoint`: `cli` and editor values are yours, `sdk-*` values are automated. |
| Codex       | `session_meta.source`: `cli` and `vscode` are yours, `exec` and `mcp` are automated, `subagent` is a subagent. |
| Devin       | Devin records no origin, so Devin sessions are always shown.               |

Claude Code writes each subagent to its own file under the session folder.
csx keeps those messages with the parent session, but it does not count the
subagent prompts as your prompts. Titles, last prompts and search use only
what you typed.

For running agents, csx reads the process list. This works for every agent
that csx knows:

- An agent that another agent process started is a subagent. One exception
  is a launcher: an `npm` wrapper of the same tool, such as `node .../codex`.
- `claude -p`, `claude --print`, `devin -p`, `devin --print` and
  `codex exec` are automated.

If any part of a session says that you drove it, csx keeps it as yours. A
`claude -p` session that you later resume in a terminal is shown. If a
session runs in a hidden agent, it still does not show as closed.

Some apps drive Claude Code through its SDK. Their sessions look automated,
so add `--automated` to see them.

After an upgrade that changes how csx reads sessions, the next `csx sync`
reads the affected sessions again. csx replaces each session in one step, so
the lists show the old data until the new data is ready.

### Resume a closed session

```sh
csx tabs terminals --json                     # terminals you can open a session in
csx tabs open --terminal ghostty codex <session id>
```

`csx tabs terminals` lists the installed terminals. `csx tabs open` needs a
terminal id from that list, the tool and the session id. csx takes the
folder from its index and builds the resume command itself. It opens a new
tab, goes to the folder with `cd`, and runs the resume command in your login
shell. Then it brings the terminal to the front.

- If an agent already runs the session in a tab, csx focuses that tab and
  prints `focused <ref>`.
- If the agent runs outside a tab, csx stops with an error.
- If the config folder of the session is not the default, csx passes it as
  `CLAUDE_CONFIG_DIR`, `CODEX_HOME` or `XDG_DATA_HOME`.
- Terminal.app opens a new window, because its AppleScript has no "new tab".
- If Ghostty, iTerm2, WezTerm, Rex or Terminal is not running, csx starts it. An
  extra empty tab or window can appear. Terminal can open its default window
  as well as the new one.
- kitty must run, and it needs remote control. See "kitty setup".
- Rex opens the new tab in the session that the Rex app shows. If no session
  exists, csx creates one.

### Supported terminals

| Terminal     | List                                                  | Focus                                   | tty                         | Status |
| ------------ | ----------------------------------------------------- | --------------------------------------- | --------------------------- | ------ |
| Ghostty 1.3+ | AppleScript: windows, tabs, terminals                 | `focus` the terminal, then `activate`   | not reported (title marker) | Checked live |
| Terminal.app | AppleScript: windows, tabs                            | select the tab, raise the window        | yes                         | Checked live |
| iTerm2       | AppleScript: windows, tabs, sessions                  | select the session, tab and window      | yes                         | Built from documentation, not tested live |
| kitty        | `kitten @ ls` (needs remote control)                  | `kitten @ focus-window`, then activate  | from the foreground process | Built from documentation, not tested live |
| WezTerm      | `wezterm cli list --format json`                      | `wezterm cli activate-pane`             | yes                         | Built from documentation, not tested live |
| Rex 1.0+     | `rex ls`, `rex session inspect`, `rex block call`     | select the session and tab, then `rex focus` | from the foreground process | Checked live |

tmux and herdr panes are listed under the terminal tab that shows their
client. To focus a pane, csx switches tmux or herdr to it, then focuses that
terminal tab. herdr panes on another machine (`--remote`) are not listed.

csx never starts a Rex server to list or focus. The `rex` command is often not
on PATH, so csx also looks in the Rex app folder,
`~/Library/Application Support/com.superlogical.rex/RexServer/Versions/Current/Rex Server.app/Contents/MacOS/rex`.

### Remote Rex hosts

csx also lists the tabs of the other Rex servers in `rex hosts list`. It reads
each host with `rex -S <label>`, with a 3-second limit per call.

- A remote row shows its host, as `rex@studio` in the table and Alfred, and as
  `Rex · studio` in Raycast. Its ref is `rex:@<host>/<session>/<window>/<block>`.
- csx cannot read the process table or the agents' session files on another
  machine. It recognizes an agent from the program in the Rex block, and it
  takes the details from Rex: the terminal title, busy or idle from the status
  the agent reports (OSC 7501), the current activity, the last activity time,
  and the session id from the resume command the agent reports (OSC 7577).
- A remote row has no last prompt and no resume command. Closed sessions on a
  remote host are not listed.
- To focus a remote tab, the Rex app must run and be connected to that host.
  csx then selects the session and tab in the app. If the app is not connected,
  csx asks Rex to connect (Rex allows this only for a host the app paused). If
  that does not work, csx tells you to switch to the host in Rex first.
- A host that does not answer is skipped without a warning. A host that answers
  with an error adds a warning, and the other rows stay.
- csx skips a host that is this Mac's own Rex server, so its tabs do not show
  twice.

### Supported agents

| Agent (tool id)        | How csx finds the session                                      | Details shown |
| ---------------------- | -------------------------------------------------------------- | ------------- |
| Claude Code (`claude-code`) | `sessions/<pid>.json` in each Claude config dir           | session id, title, last prompt, busy or idle, working directory, resume command |
| Codex (`codex`)        | the rollout that started with the process, or the `codex resume <id>` id | session id, title (first prompt), working directory, last activity, resume command |
| Devin (`devin`)        | `session_locks/<id>.lock` that holds the process id, then `sessions.db` | session id, title, last prompt, working directory, last activity, resume command (`devin -r <id>`) |
| gemini, opencode, copilot, cursor-agent, aider, qwen, goose, amp, crush, droid | process name only | tool, pid and tty |

Devin data is read from `~/.local/share/devin/cli` (or
`$XDG_DATA_HOME/devin/cli`). csx opens Devin's `sessions.db` read-only and
never writes to it.

### kitty setup

kitty must allow remote control. Add these lines to `kitty.conf`, then
restart kitty:

```
allow_remote_control socket-only
listen_on unix:${TMPDIR}/kitty
```

kitty expands environment variables in `listen_on`. `TMPDIR` is a private
folder for your user on macOS. kitty adds its process id to the socket name,
so the socket is really `<TMPDIR>/kitty-<pid>`. You do not need to know that.
csx finds the socket in this order:

1. the `--kitty-socket` flag (also accepted by `csx tabs focus`),
2. the `KITTY_LISTEN_ON` environment variable,
3. `<TMPDIR>/kitty-<pid>` for each running kitty, using the first one that
   answers. csx never looks in a shared folder such as `/tmp`. If `TMPDIR` is
   not set, this step is skipped.

Alfred does not pass `KITTY_LISTEN_ON`, so step 3 is what Alfred uses.

### Ghostty title flash

Ghostty does not report the tty of a tab. To focus an agent that csx cannot
match by title, `csx tabs focus` briefly sets the tab title to a marker. It
then puts the old title back. You may see the title flash for up to about
one second. Listing never does this.

### Permission prompt

The first time csx reads or focuses a terminal, macOS asks whether to allow
the app that runs csx (or Alfred) to control that terminal. Click Allow.
macOS asks once for each terminal app. You can change the choice later in
System Settings, under Privacy & Security, then Automation.

### Alfred workflow

Run this once, and again after you update csx:

```sh
csx alfred install
```

It finds your Alfred preferences folder, including a sync folder, and writes
the workflow there. Use `--prefs <path to Alfred.alfredpreferences>` to
choose the folder yourself. If you used the older Claude Tabs workflow, csx
keeps your keyword and removes the old workflow.

Set the hotkeys when you install:

```sh
csx alfred install --agents-hotkey alt+a --tabs-hotkey alt+t
```

`--tabs-hotkey` sets the hotkey of "Terminal tabs" (keyword `tt`).
`--agents-hotkey` sets the hotkey of "AI sessions" (keyword `ct`). A hotkey is
one or more modifiers and one key, joined with `+`, for example `alt+a`,
`cmd+shift+space` or `ctrl+alt+1`. The modifiers are `shift`, `ctrl`,
`alt` (or `opt`), and `cmd`. The keys are the letters, the digits and `space`.
You must give at least one modifier. csx stops with an error, and writes
nothing, if the hotkey is not valid.

You can also set a hotkey in Alfred: open Alfred Preferences, then Workflows,
then csx tabs, click the hotkey box and press a key. Alfred keeps the hotkey
inside the workflow, and `csx alfred install` keeps it when you install
again. A flag replaces the kept hotkey of that trigger only.

A hotkey such as `alt+a` takes the key from other apps. Option+A no longer
types its special character in any app. Choose another hotkey if you need
that character.

Each AI session row shows when the session was last active, for example
`○ idle · 5m ago · claude-code · ghostty · ~/work/app`. Closed sessions read
`closed · 2d ago · codex · ~/work/app`.

In the result list, press Return to focus the tab. Press Cmd+Return to copy
the session id (or the working directory). Press Option+Return to copy a
resume command, when the agent supports one.

Closed sessions come last in the AI sessions list (keyword `ct`). They need
csx 0.3.0 or newer.

- Return opens the session in your saved terminal. If you saved none, Alfred
  shows a list of installed terminals. Pick one. The workflow saves it after the
  session opens.
- Ctrl+Return shows the list for one session. It does not save the choice.
- Cmd+Return copies the session id. Option+Return copies the resume command.

To set the terminal yourself, open Alfred Preferences, then Workflows, then
csx tabs, then Configure Workflow. Change the setting "Terminal". If an open
fails, Alfred shows the error and saves nothing.

The lists hide sessions that a program or another agent started (see "Your
sessions and automated sessions"). To show them, tick "Show automated
sessions" in Configure Workflow. `csx alfred install` keeps this setting.

Alfred does not read your shell `PATH`. The workflow looks for `csx` in the
usual install folders. If yours is elsewhere, set the `csx_path` workflow
variable.

### Raycast extension

The CSX Tabs extension for Raycast has two commands. Search AI Sessions lists
the tabs that run an agent, and Search Terminal Tabs lists every tab. Press
Return to focus the tab. The Action Panel copies the resume command, the
session id or the folder. To set a hotkey, open Raycast Settings, then
Extensions, then CSX Tabs, and record a hotkey for a command.

Search AI Sessions also lists closed sessions in a Closed Sessions section. They
need csx 0.3.0 or newer. Press Return to resume one in a new tab. The first
time, the extension asks for a terminal and remembers it after the session
opens. Resume in Another Terminal and Change Default Terminal are in the
Action Panel. The extension README has the details.

The extension calls `csx tabs --json`, so install csx first. It looks for csx
in the same folders as the Alfred workflow, and you can set the path in the
extension preferences. The source is in `contrib/raycast/csx-tabs/`. To run it
from a clone, install Node.js, then run this command in that folder:

```sh
npm install && npm run dev
```

## The multi-tool adapter model

`csx` treats each AI-coding tool as a **`SessionSource`** — an adapter that
knows how to (a) discover that tool's transcript files under a config root and
(b) incrementally parse them into the canonical `MessageRecord` /
`SessionMeta` types. Three adapters ship today:

- **`ClaudeSource`** — reads `<root>/projects/<encoded-cwd>/*.jsonl` under
  `~/.claude` (or `CLAUDE_CONFIG_DIR`) — Claude Code writes one
  `<session-uuid>.jsonl` per session directly in the project dir (a `sessions/`
  subdir is also accepted) — with account attribution from `.claude.json`'s
  `oauthAccount`.
- **`CodexSource`** — reads `<root>/sessions/**/*.jsonl` under `~/.codex` (or
  `CODEX_HOME`); Codex rollout lines map `session_meta`, `message`,
  `reasoning`, `function_call`, and `function_call_output` payloads onto the
  same schema. Codex has no account object, so those sessions carry no
  attribution.
- **`DevinSource`** — reads `<root>/sessions.db` under
  `~/.local/share/devin/cli` (or `$XDG_DATA_HOME/devin/cli`). csx opens the
  database read-only (`SQLITE_OPEN_READ_ONLY` and `PRAGMA query_only`) and
  never writes to it. Each visible session is indexed on its own. Copies of a
  message that context compaction or a retry makes (same `message_id`) are
  indexed once, and system prompts are skipped. A user-role message that
  Devin did not mark `is_user_input` (text the person did not type) is stored
  with role `system`, so `--role user` shows typed prompts only. Devin has no account object,
  so those sessions carry no attribution.

Because every source normalizes to one schema, the index, search, RAG, MCP, and
daemon layers are tool-agnostic — adding a new tool is just a new adapter (see
`AGENTS.md`).

---

## The daemon / MCP / RAG features

Both `csx serve` and `csx mcp` are live: the CLI wires the real adapters onto
the pure logic below. `serve` runs the file-watching daemon (an initial `sync`
warms the index, then it watches and re-indexes as sessions change while a
background thread answers socket queries); `mcp` runs the stdio JSON-RPC server.

- **Daemon (`serve`).** A `notify`-backed file watcher over the configured
  source roots feeds a debouncer that coalesces write bursts into one
  incremental re-index; a Unix-socket listener answers scoped query requests on
  a background thread. All the coalescing and request logic is pure and
  unit-tested; only the OS watcher and socket transport are thin adapters. The
  socket path is `$CSX_SOCK`, defaulting to `~/.csx/csx.sock`.
- **MCP (`mcp`).** A pure JSON-RPC handler implements the `initialize`,
  `tools/list`, and `tools/call` methods over a line-delimited stdio transport,
  exposing search / get-session / ask to agents. Point any MCP-capable client
  at `csx mcp` as its stdio command.
- **RAG (`ask`).** Hybrid retrieval (BM25 ⊕ vector cosine via RRF) → cited
  context assembly → a grounded chat completion → answer plus session
  citations. Vectors are stored as little-endian `f32` BLOBs and compared in
  Rust (no vector-database extension).

---

## Building for coverage

The test suite targets ≥98% line **and** region coverage. Coverage runs with
`cargo llvm-cov`, which needs an `llvm-cov`/`llvm-profdata` pair that matches
the Rust toolchain's LLVM. On macOS the simplest match is Homebrew LLVM:

```sh
brew install llvm

LLVM_COV="$(brew --prefix llvm)/bin/llvm-cov" \
LLVM_PROFDATA="$(brew --prefix llvm)/bin/llvm-profdata" \
cargo llvm-cov \
  --all-features \
  --ignore-filename-regex '(_shim\.rs$|/main\.rs$)' \
  --summary-only
```

(`$(brew --prefix llvm)` resolves to `/usr/local/opt/llvm` on Intel and
`/opt/homebrew/opt/llvm` on Apple Silicon.)

The `_shim.rs` files are the ports-and-adapters boundary — the only code that
touches the live filesystem watcher, sockets, HTTP, the MCP stdio transport, or
the `git` binary. Together with the trivial `main.rs` entry point they contain
no branching logic and are excluded from coverage via the ignore regex above. Everything else is decision logic and is
unit-tested with fakes, temp directories, and in-memory SQLite. See `AGENTS.md`
for the full discipline.

---

## Development

```sh
cargo build
cargo test
cargo fmt
cargo clippy --all-targets --all-features -- -D warnings
```

## License

MIT — see [`LICENSE`](LICENSE). Copyright (c) 2026 Chen Lei.

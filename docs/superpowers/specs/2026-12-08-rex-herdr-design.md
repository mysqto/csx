# Rex and herdr support

Date: 2026-12-08. Status: approved by the owner in chat ("1. yes install
herdr 2. yes").

## Intent

`csx tabs`, Alfred and Raycast list the terminal tabs and the AI agents that
run in them. They also focus a tab and open a new tab to resume a closed
session. The owner uses two more tools and wants csx to support them:

- Rex (`com.superlogical.rex`), a terminal app with its own multiplexer and
  a `rex` command-line tool.
- herdr, a terminal workspace manager for AI coding agents. It runs inside
  another terminal, like tmux, and has a `herdr` command-line tool.

## Decisions the owner made

- csx supports both tools.
- Rex also opens tabs, so that resuming a closed session can use Rex.

## Rex: a terminal backend

Rex works like the WezTerm backend. It is a `TerminalBackend` with the id
`rex` and the name `Rex`.

| Task | Rex command |
|------|-------------|
| Rex is running | `pgrep -x Rex` |
| Sessions | `rex --autostart=false ls --json` |
| Tabs and panes of a session | `rex --autostart=false session inspect SESSION --json` |
| Process in a pane | `rex --autostart=false block call -b BLOCK process` |
| The app client | `rex --autostart=false client ls --json`, the client with `info.kind == "app"` |
| Show a session and tab | `rex -C CLIENT do session.select session_id=S window_id=W` |
| Focus a pane | `rex focus -s SESSION BLOCK` |
| New tab | `rex window new LABEL -s SESSION -c CWD --json` |
| Type a line | `rex send -b BLOCK LINE`, then `rex send-key -b BLOCK enter` |

- `--autostart=false` keeps csx from starting a Rex server.
- Rex calls a tab a window and a pane a block. Each block is one csx row.
  The csx window number is the session's position, and the tab index is the
  Rex window's position in its session.
- The pane's tty comes from the process table: the tty of the foreground
  process that `block call process` reports. Agents then attach by tty, as
  for every other terminal.
- The title is the Rex window label. A generated label such as
  `Window 7e0cdee6` gives way to the block label.
- The ref is `rex:<session id>/<window id>/<block id>`.
- A new tab goes to the session that the app shows. That is the first
  session whose clients include the app. Without one, csx uses the first
  session. Without any session, csx creates one with `rex new`.
- The `rex` tool is often not on PATH. csx looks on PATH first, then at
  `~/Library/Application Support/com.superlogical.rex/RexServer/Versions/Current/Rex Server.app/Contents/MacOS/rex`.

## herdr: an inner layer

herdr works like tmux: its panes are listed under the terminal tab that runs
its client. A shared module, `tabs::inner`, now holds the nesting that tmux
used alone, so a third inner layer needs only its own listing and focus.

| Task | herdr command |
|------|---------------|
| Running sessions | `herdr session list --json` |
| Workspaces, tabs and panes | `herdr --session NAME api snapshot` |
| Shell of a pane | `herdr --session NAME pane process-info --pane PANE` |
| Focus a pane with an agent | `herdr --session NAME agent focus PANE` |
| Focus another pane | `herdr --session NAME tab focus TAB` |

- A pane's tty is the tty of its shell process.
- A client is a `herdr` process on a tty that runs no subcommand, or runs
  `session attach NAME`. Its session is `--session NAME`, the attach name,
  or `default`. A client with `--remote` or `--machine` shows another
  machine, so csx skips it.
- The title is `<workspace label>/<tab label>`.
- The ref is `herdr:<session>/<pane id>`.
- Focus switches herdr to the pane, then focuses the terminal tab on a
  client's tty, trying each client in turn, as for tmux.
- herdr has no single call that returns every pane's process, so csx asks
  once per pane.

## Plugins

- Raycast: the display names `Rex` and `herdr`, and the descriptions.
- Alfred: Rex in the message about installed terminals.
- If Spotlight finds the Rex app, `csx tabs terminals` lists Rex.

## Non-goals

- herdr's own agent status (working, blocked, idle). csx keeps its own
  status detection. This can come later.
- herdr and Rex on remote machines.

## Constraints

- csx rules in AGENTS.md apply: side effects only behind `*_shim.rs` ports,
  line and region coverage at 98% or more, fmt and clippy clean.
- Build on branch `feat/rex-herdr`.

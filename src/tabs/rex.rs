//! Rex terminal backend, built from Rex 1.0.1 and its `rex` CLI: `rex ls`
//! and `rex session inspect` list sessions, windows (tabs) and blocks
//! (panes), `rex block call process` names the process in a block, and
//! `session.select` with `rex focus` shows a block.
//!
//! Rex also reaches the other Rex servers in `rex hosts list` with
//! `rex -S <label>`. On those remote hosts csx cannot see the process table
//! or the agents' session files, so a remote row takes everything from Rex:
//! the process in the block, the status programs report with OSC 7501
//! (`program_status`), the terminal title and the resume record (OSC 7577).

use super::process::{Process, ProcessTable};
use super::{launch, AgentInfo, AgentStatus, Ports, Tab, TerminalBackend, REX};
use crate::error::{Error, Result};
use serde::Deserialize;
use std::path::{Path, PathBuf};

const REF_PREFIX: &str = "rex:";

/// How long one `rex` call to a remote host may take. A host that does not
/// answer in time is skipped.
pub const REMOTE_TIMEOUT: &str = "3s";

/// How many times focus checks that the app joined a remote host, and the
/// time between two checks in milliseconds.
const CONNECT_POLLS: u32 = 10;
const CONNECT_POLL_MS: u64 = 200;

/// Where the Rex app keeps its CLI, under the home folder.
pub const APP_CLI: &str = "Library/Application Support/com.superlogical.rex/RexServer/Versions/Current/Rex Server.app/Contents/MacOS/rex";

/// The Rex backend. `cli` is the `rex` program to run.
pub struct Rex {
    /// Path or name of the `rex` CLI.
    pub cli: String,
}

/// The `rex` CLI to run: the one inside the Rex app when it exists, else a
/// `rex` on `path`, else plain `rex`. The app's copy comes first because
/// other tools are also named `rex`.
pub fn find_cli(path: Option<&str>, home: Option<&Path>, exists: &dyn Fn(&Path) -> bool) -> String {
    let app = home.map(|h| h.join(APP_CLI));
    let on_path = path
        .into_iter()
        .flat_map(|p| p.split(':'))
        .filter(|d| !d.is_empty())
        .map(|d| PathBuf::from(d).join("rex"));
    app.into_iter()
        .chain(on_path)
        .find(|p| exists(p))
        .map_or_else(|| "rex".to_string(), |p| p.to_string_lossy().into_owned())
}

#[derive(Deserialize)]
struct SessionList {
    #[serde(default)]
    sessions: Vec<SessionRef>,
}

#[derive(Deserialize)]
struct SessionRef {
    session_id: String,
}

#[derive(Deserialize)]
struct Session {
    #[serde(default)]
    windows: Vec<Window>,
    #[serde(default)]
    clients: Vec<Client>,
}

#[derive(Deserialize)]
struct Window {
    window_id: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    layers: Vec<Layer>,
}

#[derive(Deserialize)]
struct Layer {
    #[serde(default)]
    blocks: Vec<Block>,
}

#[derive(Deserialize)]
struct Block {
    block_id: String,
    #[serde(default)]
    label: String,
}

#[derive(Deserialize)]
struct ClientList {
    #[serde(default)]
    clients: Vec<Client>,
}

#[derive(Deserialize)]
struct Client {
    client_id: String,
    #[serde(default)]
    info: Option<ClientInfo>,
}

#[derive(Deserialize)]
struct ClientInfo {
    #[serde(default)]
    kind: String,
}

impl Client {
    fn is_app(&self) -> bool {
        self.info.as_ref().is_some_and(|i| i.kind == "app")
    }
}

#[derive(Deserialize)]
struct ProcessReport {
    #[serde(default)]
    foreground: Option<ProcInfo>,
    #[serde(default)]
    child: Option<ProcInfo>,
}

#[derive(Deserialize)]
struct ProcInfo {
    pid: u32,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    argv0: Option<String>,
    #[serde(default)]
    path: Option<String>,
}

/// The process a report came from. Rex reuses pids, so the name counts too.
#[derive(Deserialize)]
struct Owner {
    pid: u32,
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct StatusList {
    #[serde(default)]
    records: Vec<StatusRecord>,
}

/// One OSC 7501 status record. The root record has no `id`; the others are
/// tasks of the program, such as a subagent.
#[derive(Deserialize)]
struct StatusRecord {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    state: String,
    #[serde(default)]
    app: Option<String>,
    #[serde(default)]
    msg: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
    #[serde(default)]
    owner: Option<Owner>,
}

#[derive(Deserialize)]
struct TitleReport {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    owner: Option<Owner>,
}

#[derive(Deserialize)]
struct ResumeList {
    #[serde(default)]
    records: Vec<ResumeRecord>,
}

/// One OSC 7577 record: the command that starts the program again.
#[derive(Deserialize)]
struct ResumeRecord {
    #[serde(default)]
    owner: Option<Owner>,
    #[serde(default)]
    chosen: bool,
    #[serde(default)]
    command: Vec<String>,
}

#[derive(Deserialize)]
struct HostList {
    #[serde(default)]
    home: Option<Home>,
    #[serde(default)]
    hosts: Vec<HostEntry>,
}

#[derive(Deserialize)]
struct Home {
    #[serde(default)]
    endpoint: String,
    #[serde(default)]
    this_machine: bool,
}

#[derive(Deserialize)]
struct HostEntry {
    host: HostInfo,
}

#[derive(Deserialize)]
struct HostInfo {
    #[serde(default)]
    label: String,
    #[serde(default)]
    endpoints: Vec<String>,
}

#[derive(Deserialize)]
struct Created {
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    window_id: Option<String>,
    #[serde(default)]
    block_ids: Vec<String>,
    #[serde(default)]
    initial_windows: Vec<CreatedWindow>,
}

#[derive(Deserialize)]
struct CreatedWindow {
    window_id: String,
    #[serde(default)]
    block_ids: Vec<String>,
}

/// One block in a session, with what the tab row needs.
struct Pane {
    session: String,
    window_id: String,
    block_id: String,
    title: String,
    window: u32,
    index: u32,
    tty: Option<String>,
    cwd: Option<String>,
}

fn parse<'a, T: Deserialize<'a>>(what: &str, json: &'a str) -> Result<T> {
    serde_json::from_str(json).map_err(|e| Error::parse(format!("rex {what}: {e}")))
}

/// True for a label Rex made up, such as `Window 7e0cdee6`.
fn generated_label(label: &str) -> bool {
    label
        .strip_prefix("Window ")
        .is_some_and(|h| h.len() == 8 && h.chars().all(|c| c.is_ascii_hexdigit()))
}

/// A block named by a Rex ref: `rex:<session>/<window>/<block>` on this Mac,
/// or `rex:@<host>/<session>/<window>/<block>` on a remote host.
#[derive(Debug, PartialEq, Eq)]
struct Target<'a> {
    host: Option<&'a str>,
    session: &'a str,
    window: &'a str,
    block: &'a str,
}

/// Split a Rex ref into its host, session, window and block.
fn parse_ref(tab_ref: &str) -> Result<Target<'_>> {
    let bad = || Error::other(format!("rex: bad tab ref {tab_ref}"));
    let rest = tab_ref.strip_prefix(REF_PREFIX).ok_or_else(bad)?;
    let (host, rest) = match rest.strip_prefix('@') {
        Some(r) => {
            let (h, r) = r.split_once('/').ok_or_else(bad)?;
            (Some(h), r)
        }
        None => (None, rest),
    };
    let parts: Vec<&str> = rest.split('/').collect();
    match parts[..] {
        [session, window, block]
            if host != Some("") && [session, window, block].iter().all(|p| safe_id(p)) =>
        {
            Ok(Target {
                host,
                session,
                window,
                block,
            })
        }
        _ => Err(bad()),
    }
}

/// The ref of a block on a remote host.
fn remote_ref(host: &str, session: &str, window: &str, block: &str) -> String {
    format!("{REF_PREFIX}@{host}/{session}/{window}/{block}")
}

/// The labels of the remote hosts to list, in the order Rex gives them. A
/// host that is this Mac's own server is left out, so its tabs do not show
/// twice, and so is a label that a ref cannot hold.
fn remote_hosts(list: HostList) -> Vec<String> {
    let own = list
        .home
        .filter(|h| h.this_machine && !h.endpoint.is_empty())
        .map(|h| h.endpoint);
    list.hosts
        .into_iter()
        .map(|e| e.host)
        .filter(|h| !h.label.is_empty() && !h.label.contains('/'))
        .filter(|h| own.as_ref().is_none_or(|o| !h.endpoints.contains(o)))
        .map(|h| h.label)
        .collect()
}

/// True when a report came from `p`: the same pid, and the same name when
/// both are known.
fn owned_by(owner: Option<&Owner>, p: &ProcInfo) -> bool {
    owner.is_some_and(|o| {
        o.pid == p.pid
            && (o.name.is_empty()
                || p.name
                    .as_deref()
                    .is_none_or(|n| n.is_empty() || n == o.name))
    })
}

/// The tool id of an agent in a remote block: the app it reports in its
/// status when that is a tool csx knows, else the first tool whose program
/// matches the process. `None` when the block runs no known agent.
fn remote_tool(app: Option<&str>, p: &ProcInfo) -> Option<String> {
    let agents = crate::agent::registry();
    if let Some(app) = app {
        if let Some(a) = agents.iter().find(|a| a.tool() == app) {
            return Some(a.tool().to_string());
        }
    }
    let names = [p.argv0.as_deref(), p.path.as_deref(), p.name.as_deref()];
    names.into_iter().flatten().find_map(|n| {
        let proc = Process {
            pid: p.pid,
            ppid: 0,
            pgid: 0,
            tpgid: 0,
            tty: None,
            elapsed_secs: 0,
            args: n.to_string(),
        };
        agents
            .iter()
            .find(|a| a.matches(&proc))
            .map(|a| a.tool().to_string())
    })
}

/// The session id in a resume command: the word after `--resume`, `-r` or
/// `resume`, when it passes the tool's id check.
fn session_from_command(tool: &str, command: &[String]) -> Option<String> {
    let at = command
        .iter()
        .position(|w| matches!(w.as_str(), "--resume" | "-r" | "resume"))?;
    let id = command.get(at + 1)?;
    crate::agent::resume_command(tool, id).map(|_| id.clone())
}

/// An RFC 3339 time, such as `2026-12-21T16:03:36.940593+08:00`, in unix
/// milliseconds. `None` when it does not parse.
fn rfc3339_ms(s: &str) -> Option<i64> {
    let secs = crate::source::claude::parse_iso8601_secs(s)?;
    let rest = s.get(19..)?;
    let (frac, zone) = match rest.strip_prefix('.') {
        Some(r) => {
            let end = r.find(|c: char| !c.is_ascii_digit()).unwrap_or(r.len());
            (&r[..end], &r[end..])
        }
        None => ("", rest),
    };
    let ms: i64 = format!("{frac:0<3}").get(..3)?.parse().ok()?;
    let offset = match zone {
        "Z" | "z" => 0,
        z => {
            let sign = match z.get(..1)? {
                "+" => 1,
                "-" => -1,
                _ => return None,
            };
            let h: i64 = z.get(1..3)?.parse().ok()?;
            let m: i64 = z.get(4..6)?.parse().ok()?;
            if z.len() != 6 || z.get(3..4) != Some(":") {
                return None;
            }
            sign * (h * 3600 + m * 60)
        }
    };
    Some((secs - offset) * 1000 + ms)
}

/// `s` without control characters. Text from a remote host goes through it,
/// so it cannot carry escape sequences to a terminal that shows it.
fn plain(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

/// True for an id that is safe to pass to `rex` and to put in a ref: ASCII
/// letters, digits, `:`, `-`, `_` and `.`, not starting with `-`. A remote
/// host could otherwise send an id that `rex` reads as a flag.
fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('-')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '-' | '_' | '.'))
}

/// A title without control characters and without the glyphs and spaces some
/// agents put first, such as Claude Code's `✳ `. `None` when nothing is left.
fn clean_title(s: &str) -> Option<String> {
    let s = plain(s);
    let t = s.trim_start_matches(|c: char| !c.is_alphanumeric()).trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// A block's title: its window's label, else the block's label when Rex made
/// the window label up or there is none.
fn pane_title(window: &str, block: &str) -> String {
    if generated_label(window) || window.is_empty() {
        plain(block)
    } else {
        plain(window)
    }
}

/// The last folder name of `cwd`, for a new tab's label.
fn folder_label(cwd: &str) -> String {
    Path::new(cwd)
        .file_name()
        .map_or_else(|| "csx".to_string(), |n| n.to_string_lossy().into_owned())
}

impl Rex {
    /// `rex --autostart=false ARGS`, so csx never starts a Rex server.
    fn rex(&self, ports: &Ports, args: &[&str]) -> Result<String> {
        self.rex_at(ports, None, args)
    }

    /// [`rex`](Self::rex) on `host`, a remote host's label, with
    /// `-S <host> --timeout` [`REMOTE_TIMEOUT`]; `None` is this Mac.
    fn rex_at(&self, ports: &Ports, host: Option<&str>, args: &[&str]) -> Result<String> {
        let mut all = vec!["--autostart=false"];
        if let Some(h) = host {
            all.extend(["-S", h, "--timeout", REMOTE_TIMEOUT]);
        }
        all.extend(args);
        ports.cmd.run(&self.cli, &all)
    }

    /// The JSON result of block method `method`, or `None` when the call or
    /// the parse fails.
    fn block_call<T: for<'de> Deserialize<'de>>(
        &self,
        ports: &Ports,
        host: Option<&str>,
        block: &str,
        method: &str,
    ) -> Option<T> {
        let out = self
            .rex_at(ports, host, &["block", "call", "-b", block, method])
            .ok()?;
        serde_json::from_str(&out).ok()
    }

    /// The labels of the remote hosts. Empty when Rex lists none or the list
    /// fails, as it does with a Rex older than hosts.
    fn hosts(&self, ports: &Ports) -> Vec<String> {
        self.rex(ports, &["hosts", "list", "--json"])
            .ok()
            .and_then(|out| serde_json::from_str(&out).ok())
            .map(remote_hosts)
            .unwrap_or_default()
    }

    /// The tabs of remote host `host`. `Ok(None)` when the host does not
    /// answer, so a host that is off adds no warning.
    fn remote_tabs(&self, ports: &Ports, host: &str) -> Result<Option<Vec<Tab>>> {
        let at = Some(host);
        let Ok(out) = self.rex_at(ports, at, &["ls", "--json"]) else {
            return Ok(None);
        };
        let list: SessionList = parse("ls", &out)?;
        let mut tabs = Vec::new();
        // Ids that are not safe are skipped, with what they hold.
        let sessions = list.sessions.iter().filter(|s| safe_id(&s.session_id));
        for (si, s) in sessions.enumerate() {
            let out = self.rex_at(ports, at, &["session", "inspect", &s.session_id, "--json"])?;
            let view: Session = parse("session inspect", &out)?;
            let windows = view.windows.iter().filter(|w| safe_id(&w.window_id));
            for (wi, w) in windows.enumerate() {
                let blocks = w.layers.iter().flat_map(|l| &l.blocks);
                for b in blocks.filter(|b| safe_id(&b.block_id)) {
                    let fg = self
                        .block_call::<ProcessReport>(ports, at, &b.block_id, "process")
                        .and_then(|r| r.foreground);
                    let agent = fg
                        .as_ref()
                        .and_then(|p| self.remote_agent(ports, host, &b.block_id, p));
                    tabs.push(Tab {
                        terminal: REX.id.into(),
                        ref_: Some(remote_ref(host, &s.session_id, &w.window_id, &b.block_id)),
                        title: pane_title(&w.label, &b.label),
                        cwd: fg.and_then(|p| p.cwd).map(|c| plain(&c)),
                        tty: None,
                        window: si as u32 + 1,
                        index: wi as u32 + 1,
                        agent,
                        host: Some(host.to_string()),
                    });
                }
            }
        }
        Ok(Some(tabs))
    }

    /// The agent that process `p` in remote block `block` is, built from
    /// what Rex reports. `None` when `p` is no known agent.
    fn remote_agent(
        &self,
        ports: &Ports,
        host: &str,
        block: &str,
        p: &ProcInfo,
    ) -> Option<AgentInfo> {
        let at = Some(host);
        let records = self
            .block_call::<StatusList>(ports, at, block, "program_status")
            .map(|l| l.records)
            .unwrap_or_default();
        let mine: Vec<&StatusRecord> = records
            .iter()
            .filter(|r| owned_by(r.owner.as_ref(), p))
            .collect();
        let root = mine.iter().find(|r| r.id.is_none()).copied();
        let tool = remote_tool(root.and_then(|r| r.app.as_deref()), p)?;
        let title = self
            .block_call::<TitleReport>(ports, at, block, "title")
            .filter(|t| owned_by(t.owner.as_ref(), p))
            .and_then(|t| t.title)
            .and_then(|t| clean_title(&t));
        let session_id = self
            .block_call::<ResumeList>(ports, at, block, "program_resume_records")
            .and_then(|l| {
                l.records
                    .into_iter()
                    .find(|r| r.chosen && owned_by(r.owner.as_ref(), p))
            })
            .and_then(|r| session_from_command(&tool, &r.command));
        let status = match root.map(|r| r.state.as_str()) {
            Some("working") => AgentStatus::Busy,
            Some(_) => AgentStatus::Idle,
            None => AgentStatus::Unknown,
        };
        let updated_at = mine
            .iter()
            .filter_map(|r| r.updated_at.as_deref().and_then(rfc3339_ms))
            .max();
        Some(AgentInfo {
            tool,
            pid: p.pid,
            cwd: p.cwd.as_deref().map(plain),
            session_id,
            title,
            status,
            updated_at,
            activity: root.and_then(|r| r.msg.as_deref()).and_then(clean_title),
            ..AgentInfo::default()
        })
    }

    fn running(ports: &Ports) -> bool {
        ports.cmd.run("pgrep", &["-x", "Rex"]).is_ok()
    }

    fn sessions(&self, ports: &Ports) -> Result<Vec<String>> {
        let list: SessionList = parse("ls", &self.rex(ports, &["ls", "--json"])?)?;
        Ok(list.sessions.into_iter().map(|s| s.session_id).collect())
    }

    fn inspect(&self, ports: &Ports, session: &str) -> Result<Session> {
        let out = self.rex(ports, &["session", "inspect", session, "--json"])?;
        parse("session inspect", &out)
    }

    /// The pid and cwd of the process in `block`: its foreground process, else
    /// its child. `None` when Rex does not say.
    fn process(&self, ports: &Ports, block: &str) -> Option<(u32, Option<String>)> {
        let out = self
            .rex(ports, &["block", "call", "-b", block, "process"])
            .ok()?;
        let r: ProcessReport = serde_json::from_str(&out).ok()?;
        let p = r.foreground.or(r.child)?;
        Some((p.pid, p.cwd))
    }

    /// `None` when Rex is not running.
    fn panes(&self, ports: &Ports) -> Result<Option<Vec<Pane>>> {
        if !Self::running(ports) {
            return Ok(None);
        }
        let table = ProcessTable::load(ports.cmd).ok();
        let mut panes = Vec::new();
        for (si, session) in self.sessions(ports)?.iter().enumerate() {
            let s = self.inspect(ports, session)?;
            for (wi, w) in s.windows.iter().enumerate() {
                for b in w.layers.iter().flat_map(|l| &l.blocks) {
                    let proc = self.process(ports, &b.block_id);
                    let tty = proc
                        .as_ref()
                        .and_then(|(pid, _)| table.as_ref()?.get(*pid)?.tty.clone());
                    let title = pane_title(&w.label, &b.label);
                    panes.push(Pane {
                        session: session.clone(),
                        window_id: w.window_id.clone(),
                        block_id: b.block_id.clone(),
                        title,
                        window: si as u32 + 1,
                        index: wi as u32 + 1,
                        tty,
                        cwd: proc.and_then(|(_, cwd)| cwd),
                    });
                }
            }
        }
        Ok(Some(panes))
    }

    /// The id of the Rex app's client, when the app is connected.
    fn app_client(&self, ports: &Ports) -> Option<String> {
        self.app_client_at(ports, None)
    }

    /// The id of the Rex app's client on `host` (`None` is this Mac), when
    /// the app is connected to it.
    fn app_client_at(&self, ports: &Ports, host: Option<&str>) -> Option<String> {
        let out = self.rex_at(ports, host, &["client", "ls", "--json"]).ok()?;
        let list: ClientList = serde_json::from_str(&out).ok()?;
        list.clients
            .into_iter()
            .find(Client::is_app)
            .map(|c| c.client_id)
    }

    /// Show `window` of `session` in the app, focus `block` and bring Rex to
    /// the front. Without a connected app, only the block is focused.
    fn show(&self, ports: &Ports, session: &str, window: &str, block: Option<&str>) -> Result<()> {
        if let Some(client) = self.app_client(ports) {
            let s = format!("session_id={session}");
            let w = format!("window_id={window}");
            self.rex(ports, &["-C", &client, "do", "session.select", &s, &w])?;
        }
        if let Some(block) = block {
            self.rex(ports, &["focus", "-s", session, block])?;
        }
        ports.osa.run_jxa(r#"Application("Rex").activate()"#)?;
        Ok(())
    }

    /// Show a block on remote host `host`: ask the app on this Mac to connect
    /// to the host, wait until its client there shows up, select the session
    /// and window, focus the block and bring Rex to the front.
    fn show_remote(&self, ports: &Ports, t: &Target) -> Result<()> {
        let host = t.host.unwrap_or_default();
        let app = self
            .app_client(ports)
            .ok_or_else(|| Error::other("rex: the Rex app is not running"))?;
        let mut client = self.app_client_at(ports, Some(host));
        let h = format!("host={host}");
        // Rex offers Connect Host only for a host the app has paused; when it
        // refuses, the check below reports the problem.
        if client.is_none()
            && self
                .rex(ports, &["-C", &app, "do", "client.host.connect", &h])
                .is_ok()
        {
            for _ in 0..CONNECT_POLLS {
                ports.sleep.sleep_ms(CONNECT_POLL_MS);
                client = self.app_client_at(ports, Some(host));
                if client.is_some() {
                    break;
                }
            }
        }
        let client = client.ok_or_else(|| {
            Error::other(format!(
                "rex: the Rex app is not connected to {host}. Switch to {host} in Rex (Switch Host), then try again"
            ))
        })?;
        let s = format!("session_id={}", t.session);
        let w = format!("window_id={}", t.window);
        let at = Some(host);
        self.rex_at(ports, at, &["-C", &client, "do", "session.select", &s, &w])?;
        self.rex_at(ports, at, &["focus", "-s", t.session, t.block])?;
        ports.osa.run_jxa(r#"Application("Rex").activate()"#)?;
        Ok(())
    }

    /// The session a new tab goes to: the first one the app shows, else the
    /// first one. `None` when there is no session.
    fn target_session(&self, ports: &Ports) -> Result<Option<String>> {
        let sessions = self.sessions(ports)?;
        for s in &sessions {
            if self.inspect(ports, s)?.clients.iter().any(Client::is_app) {
                return Ok(Some(s.clone()));
            }
        }
        Ok(sessions.into_iter().next())
    }
}

impl TerminalBackend for Rex {
    fn id(&self) -> &'static str {
        REX.id
    }

    fn list(&self, ports: &Ports) -> Result<Option<Vec<Tab>>> {
        self.list_with_warnings(ports, &mut Vec::new())
    }

    /// The tabs on this Mac, then the tabs of each remote host. A remote host
    /// that fails adds a warning and leaves the other rows.
    fn list_with_warnings(
        &self,
        ports: &Ports,
        warnings: &mut Vec<String>,
    ) -> Result<Option<Vec<Tab>>> {
        let Some(panes) = self.panes(ports)? else {
            return Ok(None);
        };
        let mut tabs: Vec<Tab> = panes
            .into_iter()
            .map(|p| Tab {
                terminal: REX.id.into(),
                ref_: Some(format!(
                    "{REF_PREFIX}{}/{}/{}",
                    p.session, p.window_id, p.block_id
                )),
                title: p.title,
                cwd: p.cwd,
                tty: p.tty,
                window: p.window,
                index: p.index,
                agent: None,
                host: None,
            })
            .collect();
        for host in self.hosts(ports) {
            match self.remote_tabs(ports, &host) {
                Ok(remote) => tabs.extend(remote.unwrap_or_default()),
                Err(e) => warnings.push(format!("rex: host {host}: {e}")),
            }
        }
        Ok(Some(tabs))
    }

    fn focus(&self, ports: &Ports, tab_ref: &str) -> Result<()> {
        let t = parse_ref(tab_ref)?;
        match t.host {
            Some(_) => self.show_remote(ports, &t),
            None => self.show(ports, t.session, t.window, Some(t.block)),
        }
    }

    fn focus_tty(&self, ports: &Ports, tty: &str) -> Result<bool> {
        let Some(panes) = self.panes(ports)? else {
            return Ok(false);
        };
        match panes.iter().find(|p| p.tty.as_deref() == Some(tty)) {
            Some(p) => self
                .show(ports, &p.session, &p.window_id, Some(&p.block_id))
                .map(|_| true),
            None => Ok(false),
        }
    }

    /// A new window (tab) in the session the app shows, or a new session when
    /// there is none. `rex send` then types `line`, and `send-key` presses
    /// Enter.
    fn open_tab(&self, ports: &Ports, cwd: &str, line: &str) -> Result<()> {
        if !Self::running(ports) {
            launch(ports, &REX, &|p| self.app_client(p).is_some())?;
        }
        let label = folder_label(cwd);
        let (session, window, block) = match self.target_session(ports)? {
            Some(s) => {
                let out = self.rex(
                    ports,
                    &["window", "new", &label, "-s", &s, "-c", cwd, "--json"],
                )?;
                let c: Created = parse("window new", &out)?;
                (s, c.window_id, c.block_ids.into_iter().next())
            }
            None => {
                let out = self.rex(ports, &["new", &label, "-c", cwd, "--json"])?;
                let c: Created = parse("new", &out)?;
                let w = c.initial_windows.into_iter().next();
                let session = c
                    .session_id
                    .ok_or_else(|| Error::other("rex new: no session id"))?;
                let window = w.as_ref().map(|w| w.window_id.clone());
                let block = w.and_then(|w| w.block_ids.into_iter().next());
                (session, window, block)
            }
        };
        let (Some(window), Some(block)) = (window, block) else {
            return Err(Error::other("rex: the new tab has no terminal"));
        };
        self.rex(ports, &["send", "-b", &block, line])?;
        self.rex(ports, &["send-key", "-b", &block, "enter"])?;
        self.show(ports, &session, &window, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabs::test_support::{log, FakeOs};

    const CLI: &str = "/x/rex";
    const LS: &str = r#"{"sessions":[{"session_id":"session:a","label":"A"},{"session_id":"session:b","label":"B"}]}"#;
    const INSPECT_A: &str = r#"{"session_id":"session:a","windows":[
        {"window_id":"window:1","label":"Window 7e0cdee6","layers":[{"blocks":[
            {"block_id":"block:1","label":"shell"},{"block_id":"block:2","label":"claude"}]}]},
        {"window_id":"window:2","label":"Logs","layers":[{"blocks":[{"block_id":"block:3","label":"tail"}]}]}],
        "clients":[{"client_id":"client:cli","info":{"kind":"cli"}}]}"#;
    const INSPECT_B: &str = r#"{"session_id":"session:b","windows":[
        {"window_id":"window:9","label":"","layers":[{"blocks":[{"block_id":"block:9","label":"zsh"}]}]}],
        "clients":[{"client_id":"client:app","info":{"kind":"app"}}]}"#;
    const CLIENTS: &str = r#"{"clients":[{"client_id":"client:x"},{"client_id":"client:app","info":{"kind":"app","name":"Rex"}}]}"#;

    fn rex() -> Rex {
        Rex { cli: CLI.into() }
    }

    fn line(args: &str) -> String {
        format!("{CLI} --autostart=false {args}")
    }

    fn running_os(l: &crate::tabs::test_support::Log) -> FakeOs {
        FakeOs::new(l)
            .answer("pgrep -x", "51793")
            .answer(
                "ps -axo",
                "501 1 501 501 ttys011 01:00 -zsh\n502 1 502 502 ttys012 01:00 claude\n",
            )
            .answer_line(&line("ls --json"), LS)
            .answer_line(&line("session inspect session:a --json"), INSPECT_A)
            .answer_line(&line("session inspect session:b --json"), INSPECT_B)
            .answer_line(
                &line("block call -b block:1 process"),
                r#"{"foreground":{"pid":501,"cwd":"/w/one"},"child":{"pid":501}}"#,
            )
            .answer_line(
                &line("block call -b block:2 process"),
                r#"{"foreground":null,"child":{"pid":502,"cwd":"/w/two"}}"#,
            )
            .answer_line(&line("block call -b block:3 process"), r#"{}"#)
            .answer_line(&line("block call -b block:9 process"), "not json")
            .answer_line(&line("client ls --json"), CLIENTS)
    }

    #[test]
    fn find_cli_prefers_the_app_copy_then_path() {
        let home = Path::new("/Users/me");
        let app = home.join(APP_CLI);
        let all = |_: &Path| true;
        assert_eq!(
            find_cli(Some("/a:/b"), Some(home), &all),
            app.to_string_lossy()
        );
        let path_only = |p: &Path| p == Path::new("/b/rex");
        assert_eq!(find_cli(Some("/a::/b"), Some(home), &path_only), "/b/rex");
        let none = |_: &Path| false;
        assert_eq!(find_cli(None, None, &none), "rex");
    }

    /// Ref, title, window, index, tty and cwd of one row.
    type Row<'a> = (&'a str, &'a str, u32, u32, Option<&'a str>, Option<&'a str>);

    #[test]
    fn list_makes_one_row_per_block() {
        let l = log();
        let os = running_os(&l);
        let tabs = rex().list(&os.ports()).unwrap().unwrap();
        let got: Vec<Row> = tabs
            .iter()
            .map(|t| {
                (
                    t.ref_.as_deref().unwrap(),
                    t.title.as_str(),
                    t.window,
                    t.index,
                    t.tty.as_deref(),
                    t.cwd.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                (
                    "rex:session:a/window:1/block:1",
                    "shell",
                    1,
                    1,
                    Some("ttys011"),
                    Some("/w/one")
                ),
                (
                    "rex:session:a/window:1/block:2",
                    "claude",
                    1,
                    1,
                    Some("ttys012"),
                    Some("/w/two")
                ),
                ("rex:session:a/window:2/block:3", "Logs", 1, 2, None, None),
                ("rex:session:b/window:9/block:9", "zsh", 2, 1, None, None),
            ]
        );
        assert!(tabs.iter().all(|t| t.terminal == "rex"));
    }

    #[test]
    fn list_is_none_when_rex_is_not_running() {
        let l = log();
        let os = FakeOs::new(&l).fail("pgrep -x", "exit 1");
        assert!(rex().list(&os.ports()).unwrap().is_none());
        assert!(!rex().focus_tty(&os.ports(), "ttys011").unwrap());
    }

    #[test]
    fn list_reports_a_broken_answer() {
        let l = log();
        let os = FakeOs::new(&l)
            .answer("pgrep -x", "1")
            .answer("ps -axo", "")
            .answer_line(&line("ls --json"), "nope");
        let e = rex().list(&os.ports()).unwrap_err();
        assert!(e.to_string().contains("rex ls"), "{e}");
    }

    #[test]
    fn focus_selects_the_session_and_focuses_the_block() {
        let l = log();
        let os = running_os(&l)
            .answer_line(
                &line("-C client:app do session.select session_id=session:a window_id=window:2"),
                "",
            )
            .answer_line(&line("focus -s session:a block:3"), "");
        rex()
            .focus(&os.ports(), "rex:session:a/window:2/block:3")
            .unwrap();
        let calls = l.borrow().clone();
        assert!(calls.contains(&format!(
            "run:{CLI} --autostart=false -C client:app do session.select session_id=session:a window_id=window:2"
        )));
        assert!(calls.contains(&format!(
            "run:{CLI} --autostart=false focus -s session:a block:3"
        )));
        assert_eq!(calls.last().unwrap(), "osa");
        assert!(os.scripts.borrow()[0].contains(r#"Application("Rex").activate()"#));
    }

    #[test]
    fn focus_without_the_app_still_focuses_the_block() {
        let l = log();
        let os = FakeOs::new(&l)
            .answer_line(&line("client ls --json"), r#"{"clients":[]}"#)
            .answer_line(&line("focus -s s block:1"), "");
        rex().focus(&os.ports(), "rex:s/w/block:1").unwrap();
        assert!(!l.borrow().iter().any(|c| c.contains("session.select")));
    }

    #[test]
    fn focus_rejects_bad_refs() {
        let l = log();
        let os = FakeOs::new(&l);
        for bad in ["rex:s/w", "rex:s/w/b/x", "rex:/w/b", "iterm2:1", "rex:s//b"] {
            let e = rex().focus(&os.ports(), bad).unwrap_err();
            assert!(e.to_string().contains("bad tab ref"), "{bad}");
        }
    }

    #[test]
    fn focus_tty_finds_the_block_on_that_tty() {
        let l = log();
        let os = running_os(&l)
            .answer_line(
                &line("-C client:app do session.select session_id=session:a window_id=window:1"),
                "",
            )
            .answer_line(&line("focus -s session:a block:2"), "");
        assert!(rex().focus_tty(&os.ports(), "ttys012").unwrap());
        assert!(!rex().focus_tty(&os.ports(), "ttys099").unwrap());
    }

    #[test]
    fn open_tab_adds_a_window_to_the_session_the_app_shows() {
        let l = log();
        let os = running_os(&l)
            .answer_line(
                &line("window new proj -s session:b -c /w/proj --json"),
                r#"{"window_id":"window:new","block_ids":["block:new"]}"#,
            )
            .answer_line(&line("send -b block:new claude --resume x"), "")
            .answer_line(&line("send-key -b block:new enter"), "")
            .answer_line(
                &line("-C client:app do session.select session_id=session:b window_id=window:new"),
                "",
            );
        rex()
            .open_tab(&os.ports(), "/w/proj", "claude --resume x")
            .unwrap();
        let calls = l.borrow().clone();
        let sent = calls
            .iter()
            .position(|c| c.ends_with("send -b block:new claude --resume x"))
            .unwrap();
        let enter = calls
            .iter()
            .position(|c| c.ends_with("send-key -b block:new enter"))
            .unwrap();
        assert!(sent < enter);
        assert!(!calls.iter().any(|c| c.contains(" focus -s")));
        assert_eq!(calls.last().unwrap(), "osa");
    }

    #[test]
    fn open_tab_falls_back_to_the_first_session_then_a_new_one() {
        // No session shows the app: the first session gets the tab.
        let l = log();
        let os = FakeOs::new(&l)
            .answer("pgrep -x", "1")
            .answer_line(&line("ls --json"), r#"{"sessions":[{"session_id":"s1"}]}"#)
            .answer_line(&line("session inspect s1 --json"), r#"{"windows":[]}"#)
            .answer_line(
                &line("window new csx -s s1 -c / --json"),
                r#"{"window_id":"w","block_ids":["b"]}"#,
            )
            .answer_line(&line("send -b b go"), "")
            .answer_line(&line("send-key -b b enter"), "")
            .answer_line(&line("client ls --json"), r#"{"clients":[]}"#);
        rex().open_tab(&os.ports(), "/", "go").unwrap();

        // No session at all: `rex new` makes one.
        let l = log();
        let os = FakeOs::new(&l)
            .answer("pgrep -x", "1")
            .answer_line(&line("ls --json"), r#"{"sessions":[]}"#)
            .answer_line(
                &line("new proj -c /w/proj --json"),
                r#"{"session_id":"s9","initial_windows":[{"window_id":"w9","block_ids":["b9"]}]}"#,
            )
            .answer_line(&line("send -b b9 go"), "")
            .answer_line(&line("send-key -b b9 enter"), "")
            .answer_line(&line("client ls --json"), r#"{"clients":[]}"#);
        rex().open_tab(&os.ports(), "/w/proj", "go").unwrap();
        assert!(l.borrow().iter().any(|c| c.ends_with("send -b b9 go")));
    }

    #[test]
    fn open_tab_reports_a_tab_without_a_terminal() {
        let l = log();
        let os = FakeOs::new(&l)
            .answer("pgrep -x", "1")
            .answer_line(&line("ls --json"), r#"{"sessions":[]}"#)
            .answer_line(
                &line("new w -c /w --json"),
                r#"{"session_id":"s","initial_windows":[]}"#,
            );
        let e = rex().open_tab(&os.ports(), "/w", "go").unwrap_err();
        assert!(e.to_string().contains("no terminal"), "{e}");

        let os = FakeOs::new(&l)
            .answer("pgrep -x", "1")
            .answer_line(&line("ls --json"), r#"{"sessions":[]}"#)
            .answer_line(&line("new w -c /w --json"), r#"{"initial_windows":[]}"#);
        let e = rex().open_tab(&os.ports(), "/w", "go").unwrap_err();
        assert!(e.to_string().contains("no session id"), "{e}");
    }

    #[test]
    fn open_tab_starts_rex_when_it_is_not_running() {
        let l = log();
        let os = FakeOs::new(&l)
            .fail("pgrep -x", "exit 1")
            .answer("open -b", "")
            .answer_line(&line("client ls --json"), CLIENTS)
            .answer_line(&line("ls --json"), r#"{"sessions":[]}"#)
            .answer_line(
                &line("new w -c /w --json"),
                r#"{"session_id":"s","initial_windows":[{"window_id":"w1","block_ids":["b1"]}]}"#,
            )
            .answer_line(&line("send -b b1 go"), "")
            .answer_line(&line("send-key -b b1 enter"), "")
            .answer_line(
                &line("-C client:app do session.select session_id=s window_id=w1"),
                "",
            );
        rex().open_tab(&os.ports(), "/w", "go").unwrap();
        assert!(l
            .borrow()
            .contains(&"run:open -b com.superlogical.rex".to_string()));
    }

    fn rline(host: &str, args: &str) -> String {
        format!("{CLI} --autostart=false -S {host} --timeout {REMOTE_TIMEOUT} {args}")
    }

    const HOSTS: &str = r#"{"home":{"label":"","endpoint":"unix:///me/rex.sock","this_machine":true,"reached":true},
        "hosts":[
            {"host":{"id":"host:1","label":"studio","endpoints":["tcp://studio:7000"]},"from":"home"},
            {"host":{"id":"host:2","label":"laptop","endpoints":["tcp://laptop:7000"]},"from":"home"},
            {"host":{"id":"host:3","label":"broken","endpoints":["tcp://broken:7000"]},"from":"home"}],
        "warnings":[]}"#;
    const STUDIO_INSPECT: &str = r#"{"windows":[
        {"window_id":"window:r1","label":"Window 0a1b2c3d","layers":[{"blocks":[
            {"block_id":"block:r1","label":"shell"},{"block_id":"block:r2","label":"build"}]}]},
        {"window_id":"window:r2","label":"Logs","layers":[{"blocks":[{"block_id":"block:r3","label":"tail"}]}]}]}"#;
    const CLAUDE_UUID: &str = "4a5b6c7d-0000-4000-8000-00000000beef";

    /// Local Rex with no sessions, and three remote hosts: `studio` answers,
    /// `laptop` is off, and `broken` fails while listing.
    fn remote_os(l: &crate::tabs::test_support::Log) -> FakeOs {
        let status = r#"{"records":[
            {"state":"working","app":"claude-code","effective_app":"claude-code","msg":"Running   the tests",
             "updated_at":"2026-12-21T16:03:36.940593+08:00","owner":{"pid":700,"name":"2.1.346"}},
            {"id":"a0bb","state":"working","app":"claude-code","title":"Fix the flaky tests",
             "updated_at":"2026-12-21T16:05:00Z","owner":{"pid":700,"name":"2.1.346"}},
            {"state":"done","app":"claude-code","updated_at":"2026-12-22T00:00:00Z","owner":{"pid":9,"name":"old"}}]}"#;
        let resume = format!(
            r#"{{"records":[
            {{"owner":{{"pid":9,"name":"old"}},"chosen":true,"command":["claude","--resume","00000000-0000-4000-8000-000000000000"]}},
            {{"owner":{{"pid":700,"name":"2.1.346"}},"chosen":true,"trusted":true,"program":"claude",
              "command":["claude","--resume","{CLAUDE_UUID}"]}}]}}"#
        );
        FakeOs::new(l)
            .answer("pgrep -x", "1")
            .answer("ps -axo", "")
            .answer_line(&line("ls --json"), r#"{"sessions":[]}"#)
            .answer_line(&line("hosts list --json"), HOSTS)
            .answer_line(
                &rline("studio", "ls --json"),
                r#"{"sessions":[{"session_id":"session:r"}]}"#,
            )
            .answer_line(&rline("studio", "session inspect session:r --json"), STUDIO_INSPECT)
            // block:r1 runs Claude Code, which reports status, title and resume.
            .answer_line(
                &rline("studio", "block call -b block:r1 process"),
                r#"{"foreground":{"pid":700,"name":"2.1.346","argv0":"claude","path":"/u/.local/share/claude/versions/2.1.346","cwd":"/home/me/api"}}"#,
            )
            .answer_line(&rline("studio", "block call -b block:r1 program_status"), status)
            .answer_line(
                &rline("studio", "block call -b block:r1 title"),
                r#"{"title":"✳ Fix the parser","owner":{"pid":700,"name":"2.1.346"}}"#,
            )
            .answer_line(
                &rline("studio", "block call -b block:r1 program_resume_records"),
                &resume,
            )
            // block:r2 runs cargo, which reports a status but is no agent.
            .answer_line(
                &rline("studio", "block call -b block:r2 process"),
                r#"{"foreground":{"pid":701,"name":"cargo","argv0":"cargo","cwd":"/home/me/api"}}"#,
            )
            .answer_line(
                &rline("studio", "block call -b block:r2 program_status"),
                r#"{"records":[{"state":"working","app":"cargo","owner":{"pid":701,"name":"cargo"}}]}"#,
            )
            // block:r3 reports no process.
            .answer_line(&rline("studio", "block call -b block:r3 process"), "{}")
            .fail(&format!("{CLI} --autostart=false"), "unused")
            .answer_line(
                &rline("broken", "ls --json"),
                r#"{"sessions":[{"session_id":"session:x"}]}"#,
            )
            .answer_line(&rline("broken", "session inspect session:x --json"), "not json")
    }

    #[test]
    fn list_adds_the_tabs_of_each_remote_host() {
        let l = log();
        let os = remote_os(&l);
        let mut warnings = Vec::new();
        let tabs = rex()
            .list_with_warnings(&os.ports(), &mut warnings)
            .unwrap()
            .unwrap();
        assert_eq!(tabs.len(), 3);
        assert!(tabs
            .iter()
            .all(|t| t.host.as_deref() == Some("studio") && t.tty.is_none()));
        let refs: Vec<&str> = tabs.iter().map(|t| t.ref_.as_deref().unwrap()).collect();
        assert_eq!(
            refs,
            [
                "rex:@studio/session:r/window:r1/block:r1",
                "rex:@studio/session:r/window:r1/block:r2",
                "rex:@studio/session:r/window:r2/block:r3",
            ]
        );
        let titles: Vec<&str> = tabs.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["shell", "build", "Logs"]);
        assert_eq!(
            tabs.iter().map(|t| (t.window, t.index)).collect::<Vec<_>>(),
            [(1, 1), (1, 1), (1, 2)]
        );
        let a = tabs[0].agent.as_ref().unwrap();
        assert_eq!(
            *a,
            AgentInfo {
                tool: "claude-code".into(),
                pid: 700,
                cwd: Some("/home/me/api".into()),
                session_id: Some(CLAUDE_UUID.into()),
                title: Some("Fix the parser".into()),
                status: AgentStatus::Busy,
                // The newest record of this process: the task at 16:05 UTC.
                updated_at: Some(rfc3339_ms("2026-12-21T16:05:00Z").unwrap()),
                activity: Some("Running   the tests".into()),
                ..AgentInfo::default()
            }
        );
        assert_eq!(tabs[0].cwd.as_deref(), Some("/home/me/api"));
        assert!(tabs[1].agent.is_none());
        assert!(tabs[2].agent.is_none() && tabs[2].cwd.is_none());
        // laptop is off and adds nothing; broken fails while listing.
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(
            warnings[0].starts_with("rex: host broken: "),
            "{warnings:?}"
        );
        assert!(warnings[0].contains("rex session inspect"), "{warnings:?}");
        // A plain list drops the warning and keeps the rows.
        assert_eq!(rex().list(&os.ports()).unwrap().unwrap().len(), 3);
    }

    #[test]
    fn remote_hosts_that_answer_badly_add_warnings() {
        let hosts = r#"{"hosts":[{"host":{"label":"a"}},{"host":{"label":"b"}}]}"#;
        let l = log();
        let os = FakeOs::new(&l)
            .answer("pgrep -x", "1")
            .answer("ps -axo", "")
            .answer_line(&line("ls --json"), r#"{"sessions":[]}"#)
            .answer_line(&line("hosts list --json"), hosts)
            .answer_line(&rline("a", "ls --json"), "not json")
            .answer_line(
                &rline("b", "ls --json"),
                r#"{"sessions":[{"session_id":"s"}]}"#,
            )
            .fail(&format!("{CLI} --autostart=false"), "timed out");
        let mut warnings = Vec::new();
        let tabs = rex()
            .list_with_warnings(&os.ports(), &mut warnings)
            .unwrap()
            .unwrap();
        assert!(tabs.is_empty());
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings[0].starts_with("rex: host a: ") && warnings[0].contains("rex ls"));
        assert_eq!(warnings[1], "rex: host b: timed out");
    }

    #[test]
    fn list_is_local_only_when_rex_lists_no_hosts() {
        let l = log();
        let os = running_os(&l).answer_line(&line("hosts list --json"), "not json");
        let tabs = rex().list(&os.ports()).unwrap().unwrap();
        assert_eq!(tabs.len(), 4);
        assert!(tabs.iter().all(|t| t.host.is_none()));
        assert!(!l.borrow().iter().any(|c| c.contains(" -S ")));
    }

    /// The agent `remote_agent` builds for one block of host `h`, from the
    /// given process, status, title and resume answers.
    fn agent_from(
        process: &str,
        status: Option<&str>,
        title: Option<&str>,
        resume: Option<&str>,
    ) -> Option<AgentInfo> {
        let l = log();
        let mut os = FakeOs::new(&l);
        for (method, answer) in [
            ("program_status", status),
            ("title", title),
            ("program_resume_records", resume),
        ] {
            if let Some(a) = answer {
                os = os.answer_line(&rline("h", &format!("block call -b b {method}")), a);
            }
        }
        let p: ProcInfo = serde_json::from_str(process).unwrap();
        rex().remote_agent(&os.ports(), "h", "b", &p)
    }

    #[test]
    fn remote_agent_cases() {
        // No status: the tool comes from the program name; status unknown.
        let a = agent_from(r#"{"pid":5,"argv0":"codex","cwd":"/w"}"#, None, None, None).unwrap();
        assert_eq!(
            (a.tool.as_str(), a.status, a.updated_at),
            ("codex", AgentStatus::Unknown, None)
        );
        assert_eq!(a.cwd.as_deref(), Some("/w"));
        // Status of another process is ignored; the path names the tool.
        let a = agent_from(
            r#"{"pid":5,"name":"node","argv0":"node","path":"/usr/bin/devin"}"#,
            Some(r#"{"records":[{"state":"working","app":"claude-code","owner":{"pid":6,"name":"x"}}]}"#),
            Some(r#"{"title":"Other","owner":{"pid":6,"name":"x"}}"#),
            None,
        )
        .unwrap();
        assert_eq!(
            (a.tool.as_str(), a.status, a.title),
            ("devin", AgentStatus::Unknown, None)
        );
        // A known app wins over the program name; a state other than working
        // is idle; an empty title is no title.
        let a = agent_from(
            r#"{"pid":5,"name":"sh","argv0":"sh"}"#,
            Some(r#"{"records":[{"state":"blocked","app":"gemini","msg":"  ","owner":{"pid":5,"name":""}}]}"#),
            Some(r#"{"title":" ✳ ","owner":{"pid":5,"name":"sh"}}"#),
            Some(r#"{"records":[{"owner":{"pid":5,"name":"sh"},"chosen":true,"command":["gemini","--resume","x"]}]}"#),
        )
        .unwrap();
        assert_eq!((a.tool.as_str(), a.status), ("gemini", AgentStatus::Idle));
        assert_eq!((a.title, a.activity, a.session_id), (None, None, None));
        // Only task records: the state is unknown, the time still counts.
        let a = agent_from(
            r#"{"pid":5,"name":"opencode"}"#,
            Some(r#"{"records":[{"id":"t","state":"working","updated_at":"2026-01-01T00:00:00Z","owner":{"pid":5}}]}"#),
            Some("not json"),
            Some(r#"{"records":[{"owner":{"pid":5},"command":["opencode"]}]}"#),
        )
        .unwrap();
        assert_eq!(
            (a.tool.as_str(), a.status),
            ("opencode", AgentStatus::Unknown)
        );
        assert_eq!(a.updated_at, rfc3339_ms("2026-01-01T00:00:00Z"));
        // A plain shell is no agent.
        assert!(agent_from(
            r#"{"pid":5,"name":"fish","argv0":"-fish"}"#,
            None,
            None,
            None
        )
        .is_none());
        assert!(agent_from(
            r#"{"pid":5,"name":"cargo"}"#,
            Some(r#"{"records":[{"state":"working","app":"cargo","owner":{"pid":5,"name":"cargo"}}]}"#),
            None,
            None
        )
        .is_none());
    }

    #[test]
    fn remote_hosts_skip_this_mac_and_bad_labels() {
        let list = |json: &str| remote_hosts(serde_json::from_str(json).unwrap());
        assert_eq!(list(HOSTS), ["studio", "laptop", "broken"]);
        let json = r#"{"home":{"endpoint":"unix:///me/rex.sock","this_machine":true},"hosts":[
            {"host":{"label":"self","endpoints":["unix:///me/rex.sock"]}},
            {"host":{"label":"","endpoints":["tcp://a:1"]}},
            {"host":{"label":"a/b","endpoints":["tcp://a:1"]}},
            {"host":{"label":"ok","endpoints":[]}}]}"#;
        assert_eq!(list(json), ["ok"]);
        // A home on another device is no reason to skip a host.
        let json = r#"{"home":{"endpoint":"tcp://h:1","this_machine":false},"hosts":[
            {"host":{"label":"h","endpoints":["tcp://h:1"]}}]}"#;
        assert_eq!(list(json), ["h"]);
        assert!(list(r#"{}"#).is_empty());
    }

    #[test]
    fn owners_match_by_pid_and_name() {
        let p: ProcInfo = serde_json::from_str(r#"{"pid":5,"name":"claude"}"#).unwrap();
        let o = |json: &str| serde_json::from_str::<Owner>(json).unwrap();
        assert!(owned_by(Some(&o(r#"{"pid":5,"name":"claude"}"#)), &p));
        assert!(owned_by(Some(&o(r#"{"pid":5,"name":""}"#)), &p));
        assert!(!owned_by(Some(&o(r#"{"pid":5,"name":"bash"}"#)), &p));
        assert!(!owned_by(Some(&o(r#"{"pid":6,"name":"claude"}"#)), &p));
        assert!(!owned_by(None, &p));
        let unnamed: ProcInfo = serde_json::from_str(r#"{"pid":5,"name":""}"#).unwrap();
        assert!(owned_by(Some(&o(r#"{"pid":5,"name":"bash"}"#)), &unnamed));
    }

    #[test]
    fn session_ids_come_from_resume_commands() {
        let c = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let id = CLAUDE_UUID;
        assert_eq!(
            session_from_command("claude-code", &c(&["claude", "--resume", id])).as_deref(),
            Some(id)
        );
        assert_eq!(
            session_from_command("codex", &c(&["/x/codex", "resume", id])).as_deref(),
            Some(id)
        );
        assert_eq!(
            session_from_command("devin", &c(&["devin", "-r", "quiet-otter"])).as_deref(),
            Some("quiet-otter")
        );
        assert_eq!(
            session_from_command("claude-code", &c(&["claude", "--resume", "nope"])),
            None
        );
        assert_eq!(
            session_from_command("claude-code", &c(&["claude", "--resume"])),
            None
        );
        assert_eq!(session_from_command("claude-code", &c(&["claude"])), None);
        assert_eq!(
            session_from_command("gemini", &c(&["gemini", "--resume", id])),
            None
        );
    }

    #[test]
    fn rfc3339_times_in_milliseconds() {
        let base = rfc3339_ms("2026-12-21T08:03:36Z").unwrap();
        assert_eq!(base, 1_797_840_216_000);
        assert_eq!(
            rfc3339_ms("2026-12-21T16:03:36.940593+08:00"),
            Some(base + 940)
        );
        assert_eq!(rfc3339_ms("2026-12-21T02:33:36.5-05:30"), Some(base + 500));
        assert_eq!(rfc3339_ms("2026-12-21T08:03:36.12z"), Some(base + 120));
        for bad in [
            "nope",
            "2026-12-21T08:03:36",
            "2026-12-21T08:03:36+0800",
            "2026-12-21T08:03:36*08:00",
            "2026-12-21T08:03:36+08-00",
            "2026-12-21T08:03:36+0x:00",
            "2026-12-21T08:03:36+08:0x",
            "2026-12-21T08:03:36+",
        ] {
            assert_eq!(rfc3339_ms(bad), None, "{bad}");
        }
    }

    #[test]
    fn remote_text_loses_control_characters_and_unsafe_ids_are_skipped() {
        assert_eq!(plain("a\x1b]0;x\x07b\u{9b}c"), "a]0;xbc");
        assert_eq!(
            clean_title("\x1b[31m✳ Fix\x07").as_deref(),
            Some("31m✳ Fix")
        );
        assert_eq!(pane_title("Window 0a1b2c3d", "sh\x1b[2J"), "sh[2J");
        for ok in ["session:01a2-b3", "block:1", "w", "a_b.c"] {
            assert!(safe_id(ok), "{ok}");
        }
        for bad in ["", "--server=evil", "-S", "a/b", "a b", "a\x1b", "é"] {
            assert!(!safe_id(bad), "{bad}");
        }
        let hosts = r#"{"hosts":[{"host":{"label":"h"}}]}"#;
        let l = log();
        let os = FakeOs::new(&l)
            .answer("pgrep -x", "1")
            .answer("ps -axo", "")
            .answer_line(&line("ls --json"), r#"{"sessions":[]}"#)
            .answer_line(&line("hosts list --json"), hosts)
            .answer_line(
                &rline("h", "ls --json"),
                r#"{"sessions":[{"session_id":"--server=evil"},{"session_id":"session:ok"}]}"#,
            )
            .answer_line(
                &rline("h", "session inspect session:ok --json"),
                r#"{"windows":[
                    {"window_id":"-w","layers":[{"blocks":[{"block_id":"block:a"}]}]},
                    {"window_id":"window:ok","label":"T\u001b]0;x\u0007","layers":[{"blocks":[
                        {"block_id":"-b"},{"block_id":"block:ok"}]}]}]}"#,
            )
            .answer_line(
                &rline("h", "block call -b block:ok process"),
                r#"{"foreground":{"pid":3,"name":"fish","cwd":"/x\u001b[2J"}}"#,
            )
            .fail(&format!("{CLI} --autostart=false"), "unexpected call");
        let tabs = rex().list(&os.ports()).unwrap().unwrap();
        assert_eq!(tabs.len(), 1);
        assert_eq!(
            tabs[0].ref_.as_deref(),
            Some("rex:@h/session:ok/window:ok/block:ok")
        );
        assert_eq!(tabs[0].title, "T]0;x");
        assert_eq!(tabs[0].cwd.as_deref(), Some("/x[2J"));
        assert!(!l
            .borrow()
            .iter()
            .any(|c| c.contains("evil") || c.contains(" -b -b")));
        // A ref with an unsafe id is refused before rex runs.
        for bad in ["rex:@h/--server=x/w/b", "rex:s/-w/b", "rex:s/w/b c"] {
            assert!(parse_ref(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn clean_titles() {
        assert_eq!(clean_title("✳ Fix login ").as_deref(), Some("Fix login"));
        assert_eq!(clean_title("⠂ 2 tasks").as_deref(), Some("2 tasks"));
        assert_eq!(clean_title(" ✳ "), None);
        assert_eq!(clean_title(""), None);
    }

    #[test]
    fn refs_name_a_host_or_this_mac() {
        assert_eq!(
            parse_ref("rex:s/w/b").unwrap(),
            Target {
                host: None,
                session: "s",
                window: "w",
                block: "b"
            }
        );
        assert_eq!(
            parse_ref("rex:@studio/session:s/window:w/block:b").unwrap(),
            Target {
                host: Some("studio"),
                session: "session:s",
                window: "window:w",
                block: "block:b"
            }
        );
        assert_eq!(remote_ref("studio", "s", "w", "b"), "rex:@studio/s/w/b");
        for bad in [
            "rex:@studio",
            "rex:@/s/w/b",
            "rex:@h/s/w",
            "rex:@h/s/w/b/x",
            "rex:@h/s//b",
        ] {
            let e = parse_ref(bad).unwrap_err();
            assert!(e.to_string().contains("bad tab ref"), "{bad}");
        }
    }

    fn remote_focus_os(l: &crate::tabs::test_support::Log) -> FakeOs {
        FakeOs::new(l)
            .answer_line(&line("client ls --json"), CLIENTS)
            .answer_line(
                &rline(
                    "studio",
                    "-C client:rapp do session.select session_id=session:s window_id=window:w",
                ),
                "",
            )
            .answer_line(&rline("studio", "focus -s session:s block:b"), "")
    }

    const REMOTE_CLIENTS: &str =
        r#"{"clients":[{"client_id":"client:rapp","info":{"kind":"app"}}]}"#;
    const REF: &str = "rex:@studio/session:s/window:w/block:b";

    #[test]
    fn focus_on_a_host_the_app_already_joined() {
        let l = log();
        let os =
            remote_focus_os(&l).answer_line(&rline("studio", "client ls --json"), REMOTE_CLIENTS);
        rex().focus(&os.ports(), REF).unwrap();
        let calls = l.borrow().clone();
        assert!(!calls.iter().any(|c| c.contains("client.host.connect")));
        assert!(calls.contains(&format!(
            "run:{}",
            rline("studio", "focus -s session:s block:b")
        )));
        assert_eq!(calls.last().unwrap(), "osa");
        assert!(os.scripts.borrow()[0].contains(r#"Application("Rex").activate()"#));
    }

    #[test]
    fn focus_connects_the_app_to_the_host_and_waits_for_it() {
        let l = log();
        let none = r#"{"clients":[{"client_id":"client:cli","info":{"kind":"cli"}}]}"#;
        let os = remote_focus_os(&l)
            .answer_once(&rline("studio", "client ls --json"), none)
            .answer_once(&rline("studio", "client ls --json"), none)
            .answer_line(&rline("studio", "client ls --json"), REMOTE_CLIENTS)
            .answer_line(
                &line("-C client:app do client.host.connect host=studio"),
                "",
            );
        rex().focus(&os.ports(), REF).unwrap();
        let calls = l.borrow().clone();
        let connect = calls
            .iter()
            .position(|c| c.contains("client.host.connect"))
            .unwrap();
        let select = calls
            .iter()
            .position(|c| c.contains("session.select"))
            .unwrap();
        assert!(connect < select);
        assert_eq!(calls.iter().filter(|c| *c == "sleep:200").count(), 2);
    }

    #[test]
    fn focus_on_a_host_reports_a_failed_step() {
        let l = log();
        let os = FakeOs::new(&l)
            .answer_line(&line("client ls --json"), CLIENTS)
            .answer_line(&rline("studio", "client ls --json"), REMOTE_CLIENTS)
            .fail(&format!("{CLI} --autostart=false"), "select failed");
        let e = rex().focus(&os.ports(), REF).unwrap_err();
        assert_eq!(e.to_string(), "select failed");
        let os = remote_focus_os(&log())
            .answer_line(&rline("studio", "client ls --json"), REMOTE_CLIENTS)
            .osa_fail("not allowed");
        let e = rex().focus(&os.ports(), REF).unwrap_err();
        assert_eq!(e.to_string(), "not allowed");
    }

    #[test]
    fn focus_on_a_host_fails_without_the_app_or_a_connection() {
        // The app is not running.
        let l = log();
        let os = FakeOs::new(&l).answer_line(&line("client ls --json"), r#"{"clients":[]}"#);
        let e = rex().focus(&os.ports(), REF).unwrap_err();
        assert_eq!(e.to_string(), "rex: the Rex app is not running");
        // The app never shows up on the host.
        let l = log();
        let os = remote_focus_os(&l)
            .fail(&format!("{CLI} --autostart=false"), "unused")
            .answer_line(
                &line("-C client:app do client.host.connect host=studio"),
                "",
            );
        let e = rex().focus(&os.ports(), REF).unwrap_err();
        let msg = "rex: the Rex app is not connected to studio. Switch to studio in Rex (Switch Host), then try again";
        assert_eq!(e.to_string(), msg);
        assert_eq!(
            l.borrow().iter().filter(|c| *c == "sleep:200").count(),
            CONNECT_POLLS as usize
        );
        // Rex refuses the connect request, as it does for a host the app has
        // not paused: no waiting, the same advice.
        let l = log();
        let os = remote_focus_os(&l).fail(
            &format!("{CLI} --autostart=false"),
            "\"Connect Host…\" isn't available here right now.",
        );
        let e = rex().focus(&os.ports(), REF).unwrap_err();
        assert_eq!(e.to_string(), msg);
        assert!(!l.borrow().iter().any(|c| c == "sleep:200"));
    }

    #[test]
    fn labels_and_folders() {
        assert!(generated_label("Window 7e0cdee6"));
        assert!(!generated_label("Window 7e0cdeeX"));
        assert!(!generated_label("Window 7e0"));
        assert!(!generated_label("Logs"));
        assert_eq!(folder_label("/w/proj"), "proj");
        assert_eq!(folder_label("/"), "csx");
    }
}

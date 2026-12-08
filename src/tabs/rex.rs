//! Rex terminal backend, built from Rex 1.0.1 and its `rex` CLI: `rex ls`
//! and `rex session inspect` list sessions, windows (tabs) and blocks
//! (panes), `rex block call process` names the process in a block, and
//! `session.select` with `rex focus` shows a block.

use super::process::ProcessTable;
use super::{launch, Ports, Tab, TerminalBackend, REX};
use crate::error::{Error, Result};
use serde::Deserialize;
use std::path::{Path, PathBuf};

const REF_PREFIX: &str = "rex:";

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

/// Split a Rex ref into session, window and block ids.
fn parse_ref(tab_ref: &str) -> Result<(&str, &str, &str)> {
    let bad = || Error::other(format!("rex: bad tab ref {tab_ref}"));
    let rest = tab_ref.strip_prefix(REF_PREFIX).ok_or_else(bad)?;
    let mut parts = rest.split('/');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(s), Some(w), Some(b), None) if !s.is_empty() && !w.is_empty() && !b.is_empty() => {
            Ok((s, w, b))
        }
        _ => Err(bad()),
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
        let mut all = vec!["--autostart=false"];
        all.extend(args);
        ports.cmd.run(&self.cli, &all)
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
                    let title = if generated_label(&w.label) || w.label.is_empty() {
                        b.label.clone()
                    } else {
                        w.label.clone()
                    };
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
        let out = self.rex(ports, &["client", "ls", "--json"]).ok()?;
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
        let Some(panes) = self.panes(ports)? else {
            return Ok(None);
        };
        let tabs = panes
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
            })
            .collect();
        Ok(Some(tabs))
    }

    fn focus(&self, ports: &Ports, tab_ref: &str) -> Result<()> {
        let (session, window, block) = parse_ref(tab_ref)?;
        self.show(ports, session, window, Some(block))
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

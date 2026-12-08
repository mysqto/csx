//! herdr as an inner layer: its panes nested under the outer terminal tab
//! that runs a herdr client, focused with `herdr agent focus` or
//! `herdr tab focus`. Built from herdr 0.9.5 and its CLI reference.

use super::inner::{InnerClient, InnerPane};
use super::process::{Process, ProcessTable};
use super::CommandRunner;
use crate::error::{Error, Result};
use serde::Deserialize;

/// Terminal id of herdr rows and refs.
pub const ID: &str = "herdr";

#[derive(Deserialize)]
struct SessionList {
    sessions: Vec<SessionEntry>,
}

#[derive(Deserialize)]
struct SessionEntry {
    name: String,
    #[serde(default)]
    running: bool,
}

#[derive(Deserialize)]
struct Envelope<T> {
    result: T,
}

#[derive(Deserialize)]
struct SnapshotResult {
    snapshot: Snapshot,
}

/// The parts of `herdr api snapshot` that csx reads.
#[derive(Debug, Default, Deserialize)]
pub struct Snapshot {
    #[serde(default)]
    panes: Vec<SnapPane>,
    #[serde(default)]
    tabs: Vec<SnapTab>,
    #[serde(default)]
    workspaces: Vec<SnapWorkspace>,
}

#[derive(Debug, Deserialize)]
struct SnapPane {
    pane_id: String,
    tab_id: String,
    workspace_id: String,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    foreground_cwd: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SnapTab {
    tab_id: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    number: u32,
}

#[derive(Debug, Deserialize)]
struct SnapWorkspace {
    workspace_id: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    number: u32,
}

#[derive(Deserialize)]
struct ProcessInfoResult {
    process_info: ProcessInfo,
}

#[derive(Deserialize)]
struct ProcessInfo {
    shell_pid: Option<u32>,
}

fn herdr(cmd: &dyn CommandRunner, session: &str, args: &[&str]) -> Result<String> {
    let mut all = vec!["--session", session];
    all.extend(args);
    cmd.run(ID, &all)
}

/// Names of the running herdr sessions. `None` when herdr does not answer.
fn running_sessions(cmd: &dyn CommandRunner) -> Option<Vec<String>> {
    let out = cmd.run(ID, &["session", "list", "--json"]).ok()?;
    let list: SessionList = serde_json::from_str(&out).ok()?;
    Some(
        list.sessions
            .into_iter()
            .filter(|s| s.running)
            .map(|s| s.name)
            .collect(),
    )
}

fn snapshot(cmd: &dyn CommandRunner, session: &str) -> Result<Snapshot> {
    let out = herdr(cmd, session, &["api", "snapshot"])?;
    let env: Envelope<SnapshotResult> =
        serde_json::from_str(&out).map_err(|e| Error::parse(format!("herdr api snapshot: {e}")))?;
    Ok(env.result.snapshot)
}

fn shell_pid(cmd: &dyn CommandRunner, session: &str, pane: &str) -> Option<u32> {
    let out = herdr(cmd, session, &["pane", "process-info", "--pane", pane]).ok()?;
    let env: Envelope<ProcessInfoResult> = serde_json::from_str(&out).ok()?;
    env.result.process_info.shell_pid
}

fn panes_of(
    cmd: &dyn CommandRunner,
    table: Option<&ProcessTable>,
    session: &str,
    snap: &Snapshot,
) -> Vec<InnerPane> {
    snap.panes
        .iter()
        .map(|p| {
            let tab = snap.tabs.iter().find(|t| t.tab_id == p.tab_id);
            let ws = snap
                .workspaces
                .iter()
                .find(|w| w.workspace_id == p.workspace_id);
            let tty = table.and_then(|t| {
                let pid = shell_pid(cmd, session, &p.pane_id)?;
                t.get(pid)?.tty.clone()
            });
            InnerPane {
                terminal: ID,
                ref_: format!("{ID}:{session}/{}", p.pane_id),
                session: session.to_string(),
                window: ws.map_or(0, |w| w.number),
                pane: tab.map_or(0, |t| t.number),
                tty,
                cwd: p.foreground_cwd.clone().or_else(|| p.cwd.clone()),
                title: format!(
                    "{}/{}",
                    ws.map_or("", |w| w.label.as_str()),
                    tab.map_or("", |t| t.label.as_str())
                ),
            }
        })
        .collect()
}

/// The session a herdr process shows, when it is a local client: a `herdr`
/// process with no subcommand, or `herdr session attach NAME`. Its session is
/// `--session NAME`, the attach name, or `default`. `--remote` and
/// `--machine` clients show another machine, so they are not local.
fn client_session(p: &Process) -> Option<String> {
    if p.program() != ID {
        return None;
    }
    let args = p.arguments();
    let mut session = None;
    let mut words = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i];
        if let Some(v) = a.strip_prefix("--session=") {
            session = Some(v.to_string());
        } else if a == "--session" {
            session = args.get(i + 1).map(|s| s.to_string());
            i += 1;
        } else if a.starts_with("--remote") || a.starts_with("--machine") {
            return None;
        } else if !a.starts_with('-') {
            words.push(a);
        }
        i += 1;
    }
    match words.as_slice() {
        [] => Some(session.unwrap_or_else(|| "default".into())),
        ["session", "attach", name] => Some((*name).to_string()),
        _ => None,
    }
}

/// herdr clients found in the process table: local clients on a tty.
pub fn clients(table: &ProcessTable) -> Vec<InnerClient> {
    table
        .procs
        .iter()
        .filter_map(|p| {
            let tty = p.tty.clone()?;
            Some(InnerClient {
                terminal: ID,
                tty,
                session: client_session(p)?,
            })
        })
        .collect()
}

/// Panes and clients of every running session. `None` when herdr is not
/// installed or does not answer. Without `table`, panes have no tty and no
/// client is found. A session whose snapshot fails is skipped.
pub fn list(
    cmd: &dyn CommandRunner,
    table: Option<&ProcessTable>,
) -> Option<(Vec<InnerPane>, Vec<InnerClient>)> {
    let sessions = running_sessions(cmd)?;
    let mut panes = Vec::new();
    for s in &sessions {
        if let Ok(snap) = snapshot(cmd, s) {
            panes.extend(panes_of(cmd, table, s, &snap));
        }
    }
    let clients = table.map(clients).unwrap_or_default();
    Some((panes, clients))
}

/// Split a herdr ref's rest, `<session>/<pane id>`.
pub fn parse_ref(rest: &str) -> Result<(&str, &str)> {
    rest.split_once('/')
        .filter(|(s, p)| !s.is_empty() && !p.is_empty())
        .ok_or_else(|| Error::other(format!("herdr: bad tab ref {ID}:{rest}")))
}

/// Switch herdr to the pane: `agent focus` when an agent runs in it, else
/// `tab focus` on the pane's tab. Errors when the pane is gone.
pub fn focus_pane(cmd: &dyn CommandRunner, session: &str, pane: &str) -> Result<()> {
    if herdr(cmd, session, &["agent", "focus", pane]).is_ok() {
        return Ok(());
    }
    let snap = snapshot(cmd, session)?;
    let p = snap
        .panes
        .iter()
        .find(|p| p.pane_id == pane)
        .ok_or_else(|| Error::other(format!("herdr pane {pane} not found")))?;
    herdr(cmd, session, &["tab", "focus", &p.tab_id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const SESSIONS: &str = r#"{"sessions":[
        {"default":true,"name":"default","running":false},
        {"default":false,"name":"work","running":true},
        {"default":false,"name":"broken","running":true}]}"#;

    const SNAPSHOT: &str = r#"{"id":"cli:api:snapshot","result":{"snapshot":{
        "panes":[
          {"pane_id":"w1:p1","tab_id":"w1:t1","workspace_id":"w1","cwd":"/w","foreground_cwd":"/w/sub"},
          {"pane_id":"w1:p2","tab_id":"w1:t2","workspace_id":"w1","cwd":"/w"},
          {"pane_id":"w2:p1","tab_id":"w2:t9","workspace_id":"w9"}],
        "tabs":[{"tab_id":"w1:t1","label":"1","number":1},{"tab_id":"w1:t2","label":"logs","number":2}],
        "workspaces":[{"workspace_id":"w1","label":"api","number":3}]},
        "type":"session_snapshot"}}"#;

    struct Fake {
        sessions: Option<&'static str>,
        fail: Vec<String>,
        calls: RefCell<Vec<String>>,
    }

    impl Fake {
        fn new() -> Self {
            Fake {
                sessions: Some(SESSIONS),
                fail: vec![],
                calls: RefCell::new(vec![]),
            }
        }
    }

    impl CommandRunner for Fake {
        fn run(&self, program: &str, args: &[&str]) -> Result<String> {
            assert_eq!(program, "herdr");
            let line = args.join(" ");
            self.calls.borrow_mut().push(line.clone());
            if self.fail.iter().any(|f| line.contains(f.as_str())) {
                return Err(Error::other("exit 1"));
            }
            let out = match args {
                ["session", "list", "--json"] => self.sessions.unwrap_or("not json"),
                ["--session", "broken", "api", "snapshot"] => return Err(Error::other("gone")),
                ["--session", _, "api", "snapshot"] => SNAPSHOT,
                ["--session", _, "pane", "process-info", "--pane", "w1:p1"] => {
                    r#"{"result":{"process_info":{"shell_pid":101,"pane_id":"w1:p1"}}}"#
                }
                ["--session", _, "pane", "process-info", "--pane", "w1:p2"] => {
                    r#"{"result":{"process_info":{"shell_pid":999}}}"#
                }
                ["--session", _, "pane", "process-info", ..] => r#"{"error":{}}"#,
                _ => "{}",
            };
            Ok(out.to_string())
        }
    }

    fn proc(pid: u32, tty: &str, args: &str) -> String {
        format!("{pid} 1 {pid} {pid} {tty} 01:00 {args}")
    }

    fn table(lines: &[String]) -> ProcessTable {
        ProcessTable::parse(&lines.join("\n"))
    }

    #[test]
    fn list_reads_running_sessions_panes_and_ttys() {
        let t = table(&[
            proc(101, "ttys010", "-zsh"),
            proc(200, "ttys001", "herdr --session work"),
        ]);
        let f = Fake::new();
        let (panes, clients) = list(&f, Some(&t)).unwrap();
        assert_eq!(panes.len(), 3, "the broken session is skipped");
        let p = &panes[0];
        assert_eq!(p.ref_, "herdr:work/w1:p1");
        assert_eq!(p.session, "work");
        assert_eq!((p.window, p.pane), (3, 1));
        assert_eq!(p.tty.as_deref(), Some("ttys010"));
        assert_eq!(p.cwd.as_deref(), Some("/w/sub"), "foreground cwd first");
        assert_eq!(p.title, "api/1");
        assert_eq!(panes[1].tty, None, "pid 999 is not in the table");
        assert_eq!(panes[1].cwd.as_deref(), Some("/w"));
        assert_eq!(panes[1].title, "api/logs");
        assert_eq!(panes[2].tty, None, "no process info");
        assert_eq!((panes[2].window, panes[2].pane), (0, 0));
        assert_eq!(panes[2].title, "/");
        assert_eq!(panes[2].cwd, None);
        assert_eq!(
            clients,
            [InnerClient {
                terminal: "herdr",
                tty: "ttys001".into(),
                session: "work".into(),
            }]
        );
        assert!(!f.calls.borrow().iter().any(|c| c.contains("default")));
    }

    #[test]
    fn list_without_a_table_asks_for_no_processes() {
        let f = Fake::new();
        let (panes, clients) = list(&f, None).unwrap();
        assert!(panes.iter().all(|p| p.tty.is_none()));
        assert!(clients.is_empty());
        assert!(!f.calls.borrow().iter().any(|c| c.contains("process-info")));
    }

    #[test]
    fn list_is_none_when_herdr_does_not_answer() {
        let mut f = Fake::new();
        f.fail = vec!["session list".into()];
        assert!(list(&f, None).is_none());
        let mut f = Fake::new();
        f.sessions = None;
        assert!(list(&f, None).is_none(), "unreadable session list");
    }

    #[test]
    fn clients_are_local_herdr_processes_without_a_subcommand() {
        let t = table(&[
            proc(1, "ttys001", "herdr"),
            proc(2, "ttys002", "/opt/local/bin/herdr --session=api"),
            proc(3, "ttys003", "herdr session attach work"),
            proc(4, "ttys004", "herdr --session csx server"),
            proc(5, "ttys005", "herdr pane list"),
            proc(6, "ttys006", "herdr --remote box"),
            proc(7, "ttys007", "herdr --machine=box"),
            proc(8, "??", "herdr"),
            proc(9, "ttys009", "vim herdr"),
            proc(10, "ttys010", "herdr --session"),
        ]);
        let got: Vec<(String, String)> = clients(&t)
            .into_iter()
            .map(|c| (c.tty, c.session))
            .collect();
        let want = [
            ("ttys001", "default"),
            ("ttys002", "api"),
            ("ttys003", "work"),
            ("ttys010", "default"),
        ];
        let want: Vec<(String, String)> = want
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect();
        assert_eq!(got, want);
    }

    #[test]
    fn parse_ref_splits_session_and_pane() {
        assert_eq!(parse_ref("work/w1:p2").unwrap(), ("work", "w1:p2"));
        for bad in ["work", "/w1:p1", "work/"] {
            assert!(parse_ref(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn focus_prefers_the_agent_then_the_tab() {
        let f = Fake::new();
        focus_pane(&f, "work", "w1:p2").unwrap();
        assert_eq!(*f.calls.borrow(), ["--session work agent focus w1:p2"]);

        let mut f = Fake::new();
        f.fail = vec!["agent focus".into()];
        focus_pane(&f, "work", "w1:p2").unwrap();
        assert_eq!(
            f.calls.borrow().last().unwrap(),
            "--session work tab focus w1:t2"
        );
    }

    #[test]
    fn focus_errors_when_the_pane_or_herdr_is_gone() {
        let mut f = Fake::new();
        f.fail = vec!["agent focus".into()];
        let e = focus_pane(&f, "work", "w7:p7").unwrap_err();
        assert!(e.to_string().contains("w7:p7 not found"));
        let mut f = Fake::new();
        f.fail = vec!["agent focus".into(), "tab focus".into()];
        assert!(focus_pane(&f, "work", "w1:p1").is_err());
        let e = focus_pane(&f, "broken", "w1:p1").unwrap_err();
        assert!(e.to_string().contains("gone"));
    }

    #[test]
    fn a_bad_snapshot_is_a_parse_error() {
        struct Bad;
        impl CommandRunner for Bad {
            fn run(&self, _: &str, args: &[&str]) -> Result<String> {
                Ok(if args[0] == "agent" || args.contains(&"agent") {
                    return Err(Error::other("no agent"));
                } else {
                    "not json".into()
                })
            }
        }
        let e = focus_pane(&Bad, "s", "p").unwrap_err();
        assert!(e.to_string().contains("herdr api snapshot"));
    }
}

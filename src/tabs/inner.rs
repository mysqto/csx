//! Inner layers: multiplexers such as tmux and herdr that run inside an outer
//! terminal tab. Their panes are listed right after the outer tab that runs
//! one of their clients. A new inner layer only lists its panes and clients
//! in these shapes and focuses a pane; nesting and client lookup live here.

use super::Tab;

/// One pane of an inner layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InnerPane {
    /// Terminal id of the layer, for example `tmux`.
    pub terminal: &'static str,
    /// Ref that focuses the pane, for example `tmux:%3`.
    pub ref_: String,
    /// Session the pane belongs to.
    pub session: String,
    /// Window, workspace or tab number, used when no outer tab hosts it.
    pub window: u32,
    /// Pane or tab number, used when no outer tab hosts it.
    pub pane: u32,
    /// Pane tty without `/dev/`.
    pub tty: Option<String>,
    /// Working directory of the pane.
    pub cwd: Option<String>,
    /// Pane title.
    pub title: String,
}

/// One attached client of an inner layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InnerClient {
    /// Terminal id of the layer.
    pub terminal: &'static str,
    /// Client tty without `/dev/`.
    pub tty: String,
    /// Session the client shows.
    pub session: String,
}

fn hosts(c: &InnerClient, p: &InnerPane) -> bool {
    c.terminal == p.terminal && c.session == p.session
}

fn pane_tab(p: &InnerPane, ref_: Option<String>, window: u32, index: u32) -> Tab {
    Tab {
        terminal: p.terminal.into(),
        ref_,
        title: p.title.clone(),
        cwd: p.cwd.clone(),
        tty: p.tty.clone(),
        window,
        index,
        agent: None,
        host: None,
    }
}

/// Panes as tabs: each directly after the outer tab whose tty is a client tty
/// of the pane's session (nested panes take that outer tab's window and index).
/// Panes of a session with no matching outer tab keep their own window and
/// pane numbers and are appended at the end. They still get a ref when their
/// session has a client, because that client may run in a tab whose tty no
/// backend reports (Ghostty), which `tty:` focus can still find. Panes of a
/// session with no client get no ref.
pub fn nest(outer: Vec<Tab>, panes: &[InnerPane], clients: &[InnerClient]) -> Vec<Tab> {
    let mut placed = vec![false; panes.len()];
    let mut out = Vec::with_capacity(outer.len() + panes.len());
    for tab in outer {
        let mut nested = Vec::new();
        for (i, p) in panes.iter().enumerate() {
            let hosted = clients
                .iter()
                .any(|c| hosts(c, p) && tab.tty.as_deref() == Some(c.tty.as_str()));
            if !placed[i] && hosted {
                placed[i] = true;
                nested.push(pane_tab(p, Some(p.ref_.clone()), tab.window, tab.index));
            }
        }
        out.push(tab);
        out.extend(nested);
    }
    for (p, _) in panes.iter().zip(&placed).filter(|(_, done)| !**done) {
        let attached = clients.iter().any(|c| hosts(c, p));
        let ref_ = attached.then(|| p.ref_.clone());
        out.push(pane_tab(p, ref_, p.window, p.pane));
    }
    out
}

/// Client ttys of `session` in layer `terminal`, in client order.
pub fn client_ttys(terminal: &str, session: &str, clients: &[InnerClient]) -> Vec<String> {
    clients
        .iter()
        .filter(|c| c.terminal == terminal && c.session == session)
        .map(|c| c.tty.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outer(tty: &str, window: u32, index: u32) -> Tab {
        Tab {
            terminal: "ghostty".into(),
            ref_: Some(format!("ghostty:{tty}")),
            tty: Some(tty.into()),
            window,
            index,
            ..Tab::default()
        }
    }

    fn pane(terminal: &'static str, session: &str, id: &str) -> InnerPane {
        InnerPane {
            terminal,
            ref_: format!("{terminal}:{id}"),
            session: session.into(),
            window: 4,
            pane: 5,
            tty: Some(format!("tty-{id}")),
            cwd: Some("/w".into()),
            title: id.into(),
        }
    }

    fn client(terminal: &'static str, tty: &str, session: &str) -> InnerClient {
        InnerClient {
            terminal,
            tty: tty.into(),
            session: session.into(),
        }
    }

    #[test]
    fn panes_follow_the_outer_tab_of_their_layer_and_session() {
        // Both layers have a session named "main"; each nests under its own client.
        let rows = nest(
            vec![outer("ttys001", 1, 1), outer("ttys002", 1, 2)],
            &[pane("tmux", "main", "%1"), pane("herdr", "main", "w1:p1")],
            &[
                client("herdr", "ttys001", "main"),
                client("tmux", "ttys002", "main"),
            ],
        );
        let got: Vec<(String, u32, u32)> = rows
            .iter()
            .map(|r| (r.ref_.clone().unwrap(), r.window, r.index))
            .collect();
        assert_eq!(
            got,
            [
                ("ghostty:ttys001".to_string(), 1, 1),
                ("herdr:w1:p1".to_string(), 1, 1),
                ("ghostty:ttys002".to_string(), 1, 2),
                ("tmux:%1".to_string(), 1, 2),
            ]
        );
        assert_eq!(rows[1].terminal, "herdr");
        assert_eq!(rows[1].cwd.as_deref(), Some("/w"));
        assert_eq!(rows[1].tty.as_deref(), Some("tty-w1:p1"));
    }

    #[test]
    fn unhosted_panes_come_last_with_a_ref_only_when_attached() {
        let rows = nest(
            vec![outer("ttys001", 1, 1)],
            &[pane("herdr", "a", "w1:p1"), pane("herdr", "b", "w1:p2")],
            &[client("herdr", "ttys009", "a")],
        );
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].ref_.as_deref(), Some("herdr:w1:p1"));
        assert_eq!((rows[1].window, rows[1].index), (4, 5));
        assert_eq!(rows[2].ref_, None);
    }

    #[test]
    fn client_ttys_keep_order_and_match_layer_and_session() {
        let clients = [
            client("tmux", "ttys003", "s"),
            client("herdr", "ttys001", "s"),
            client("herdr", "ttys002", "s"),
            client("herdr", "ttys004", "other"),
        ];
        assert_eq!(client_ttys("herdr", "s", &clients), ["ttys001", "ttys002"]);
        assert!(client_ttys("herdr", "none", &clients).is_empty());
    }
}

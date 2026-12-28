//! "Close session", from the Command center: that session and no other, in any
//! workspace, with the close, the undo and the questions a tab has. It asks
//! first when something is cut short or its server can't undo it.

use gentle_core::command_center::SessionState;
use gentle_core::remote_machines::THIS_MACHINE;
use gentle_core::remote_tab_close::RemoteTabClose;
use pi_rpc::remote::relay::UNDO_CLOSE_SECS;

use super::all_sessions::{lists, machine_key, session_ref};
use super::closed::{Closed, Slot};
use super::*;
use crate::features::remote;
use crate::features::session::command_center::Loaded;

impl Workspace {
    /// Close the session `key`, once the user agrees when it isn't quiet.
    pub(super) fn close_session(
        &mut self,
        key: &SessionKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (sessions, _) = self.all_sessions(cx);
        let Some(entry) = sessions.into_iter().find(|entry| entry.key == *key) else {
            return;
        };
        let agent = match key {
            SessionKey::Pane(pane) => self.pane_agent(*pane, cx),
            _ => None,
        };
        let agent = agent.as_ref().map(|agent| agent.read(cx));
        let loading = agent.is_some_and(|agent| agent.loaded(cx) == Loaded::Loading);
        let starting = loading || entry.state == SessionState::Starting;
        let cut = [
            (
                entry.state == SessionState::Working,
                "command_center.close.working",
            ),
            (
                entry.running_subagents > 0,
                "command_center.close.subagents",
            ),
            (starting, "command_center.close.starting"),
            (
                entry.state == SessionState::NeedsYou,
                "command_center.close.asks",
            ),
            (
                agent.is_some_and(|agent| agent.holds_message()),
                "command_center.close.message",
            ),
        ];
        let cut = cut.into_iter().filter(|(is, _)| *is);
        let mut says: Vec<_> = cut.map(|(_, what)| language::text(cx, what)).collect();
        let kept = format!("{}.", language::text(cx, "workspace.close.kept"));
        let machine = agent.and_then(|agent| agent.remote_machine());
        let machine = machine.map(str::to_owned);
        let undo = self.can_undo(key, cx);
        let (key, title) = (key.clone(), entry.title);
        if let Some(machine) = machine.filter(|_| !undo) {
            if remote_close::choice(cx) != RemoteTabClose::End {
                if !says.is_empty() {
                    says.push(kept);
                }
                let name = title.clone();
                let answered = move |this: &mut Self,
                                     answer,
                                     remember,
                                     window: &mut Window,
                                     cx: &mut Context<Self>| {
                    if remember {
                        remote_close::set_choice(answer, cx);
                    }
                    let leave = answer == RemoteTabClose::Leave;
                    this.close_session_now(&key, &name, leave, window, cx);
                };
                let says = says.join(" ");
                self.ask_remote_close_question(title, machine, says, window, cx, answered);
                return;
            }
        } else if !undo {
            says.push(language::text(cx, "command_center.close.no_undo"));
        }
        if says.is_empty() {
            self.close_session_now(&key, &title, false, window, cx);
            return;
        }
        says.push(kept);
        let asks = language::text(cx, "workspace.remote_close.title").replace("{}", &title);
        let says = says.join(" ");
        let this = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let (this, key, title) = (this.clone(), key.clone(), title.clone());
            alert
                .title(asks.clone())
                .description(says.clone())
                .ok_text(language::text(cx, "command_center.close_session"))
                .ok_variant(ButtonVariant::Danger)
                .cancel_text(language::text(cx, "workspace.remote_close.cancel"))
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.close_session_now(&key, &title, false, window, cx)
                    });
                    true
                })
        });
    }

    /// The machine whose server runs the session `key`, and its id there;
    /// none for an agent of the app's own.
    fn session_at(&self, key: &SessionKey, cx: &App) -> Option<(String, String)> {
        let here = |id: &str| (THIS_MACHINE.to_owned(), id.to_owned());
        match key {
            SessionKey::Pane(pane) => {
                let agent = self.pane_agent(*pane, cx)?;
                let agent = agent.read(cx);
                let far = agent.remote_session();
                let far = far.map(|at| (at.machine.clone(), at.session.clone()));
                let served = agent.served().filter(|_| agent.follows_a_server());
                far.or_else(|| served.map(here))
            }
            SessionKey::Saved { tab, leaf } => {
                let mut tabs = self.spaces.iter().flat_map(|space| &space.tabs);
                let tab = tabs.find(|found| found.id == *tab)?;
                let panes = tab.state.unbuilt()?.layout.leaves();
                panes.get(*leaf)?.served.as_deref().map(here)
            }
            SessionKey::Detached { machine, session } => Some((machine.clone(), session.clone())),
        }
    }

    /// Whether closing the session `key` can be undone: with no tab, it comes
    /// back in one, which goes in a workspace.
    fn can_undo(&self, key: &SessionKey, cx: &App) -> bool {
        let listed = self.session_at(key, cx);
        let listed = listed.and_then(|(machine, id)| session_ref(&machine, &id, cx));
        let goes = self.spaces.is_empty() && matches!(key, SessionKey::Detached { .. });
        !goes && listed.is_none_or(|at| remote::offers_close_undo(&at.machine, cx))
    }

    /// Close the session `key`, called `title`: its server first, so its tab
    /// stays when it can't be told, and then its pane, or its tab when it is
    /// alone there. With `leave`, only that: its agent goes on where it runs.
    fn close_session_now(
        &mut self,
        key: &SessionKey,
        title: &str,
        leave: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let undo = self.can_undo(key, cx);
        let at = self.session_at(key, cx);
        let listed = at.as_ref();
        let listed = listed.and_then(|(machine, id)| session_ref(machine, id, cx));
        // As it opens from its server's list, which won't have it.
        let back = listed.clone().filter(|_| undo).map(|at| {
            let (cwd, file) = self.listed_place(&at, cx);
            let space = self.workspace_holding(cwd.as_deref());
            let slot = match at.machine == THIS_MACHINE {
                true => Slot::Closed(SavedPane {
                    kind: PaneKind::Agent,
                    cwd: cwd.map_or_else(|| self.root(), PathBuf::from),
                    path: None,
                    session: file.map(PathBuf::from),
                    title: Some(at.title.clone()),
                    served: Some(at.session),
                }),
                false => Slot::Remote(at),
            };
            (space.unwrap_or(self.current), slot)
        });
        if let Some((machine, session)) = at.as_ref().filter(|_| !leave) {
            let told = match &listed {
                Some(at) => {
                    let secs = undo.then_some(UNDO_CLOSE_SECS);
                    remote::close_session(&at.machine, session, secs, cx).is_ok()
                }
                // Known not to be there, there is nothing to tell its server.
                None => match lists(machine, cx) {
                    Some(machine) => machine.sessions_known(),
                    None => machine == THIS_MACHINE,
                },
            };
            if !told {
                self.not_closed("command_center.close.away", title, cx);
                return;
            }
            if let Some(at) = listed.filter(|_| undo) {
                self.follow_close(at, title.to_owned(), window, cx);
            }
        }
        // What was written to it stays with it, back or not.
        if let (Some((machine, session)), Some((view, _))) = (at, &self.command_center)
            && !matches!(key, SessionKey::Detached { .. })
        {
            let machine = lists(&machine, cx).map_or(machine.as_str(), machine_key);
            let to = SessionKey::Detached {
                machine: machine.to_owned(),
                session,
            };
            view.update(cx, |view, cx| view.rekey(key, to, cx));
        }
        let find = |holds: &dyn Fn(&Tab) -> bool| {
            let mut spaces = self.spaces.iter().enumerate();
            spaces.find_map(|(space, found)| Some((space, found.tabs.iter().position(holds)?)))
        };
        match key {
            SessionKey::Pane(pane) => {
                let Some((space, index)) = find(&|tab| tab.state.contains(pane)) else {
                    return;
                };
                if let Some(agent) = self.pane_agent(*pane, cx) {
                    // Its server was told already.
                    agent.update(cx, |agent, _| agent.leave_running());
                }
                if self.spaces[space].tabs[index].state.len() > 1 {
                    self.close_panes_now_in_tab(space, index, &[*pane], window, cx);
                } else {
                    self.remove_built_tab(space, index, cx);
                    self.tab_closed(space, index, window, cx);
                }
            }
            SessionKey::Saved { tab, .. } => {
                let found = find(&|found| found.id == *tab && !found.is_built());
                if let Some((space, index)) = found {
                    self.remove_unbuilt_tab(space, index, cx);
                    self.tab_closed(space, index, window, cx);
                }
            }
            SessionKey::Detached { .. } => {
                if let Some((space, slot)) = back {
                    let tab = self.alloc_id();
                    let index = self.spaces[space].tabs.len();
                    let title = title.to_owned().into();
                    self.keep_closed(Closed::listed(space, tab, index, slot, title));
                    self.announce_close(window, cx);
                }
            }
        }
        cx.notify();
    }

    /// Once its server acted on the close of `at`, called `title`: one that
    /// another device follows only lets go of this one, and still lists it.
    fn follow_close(
        &self,
        at: remote::SessionRef,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let acted = remote::acted_on_close(&at.machine, &at.session, cx);
        cx.spawn_in(window, async move |this, cx| {
            let acted = match acted {
                Some(acted) => acted.recv().await.is_ok(),
                None => false,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if !acted {
                    this.not_closed("command_center.close.unknown", &title, cx);
                } else if remote::listed_session(&at.machine, &at.session, cx).is_some() {
                    window.remove_notification::<Closed>(cx);
                    this.not_closed("command_center.close.followed", &title, cx);
                }
            });
        })
        .detach();
    }

    /// The Command center says `why` the session `title` didn't close.
    fn not_closed(&self, why: &'static str, title: &str, cx: &mut Context<Self>) {
        if let Some((view, _)) = &self.command_center {
            let why = language::text(cx, why).replace("{}", title);
            view.update(cx, |view, cx| view.refused(why, cx));
        }
    }
}

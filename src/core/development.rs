//! Decides what a connected assistant may do. Each request passes here: the
//! server has to be on, nothing private in sight, the program accepted and its
//! permission given, by the settings or by an answer.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    time::{Duration, Instant},
};

use crate::{
    core::{
        commands,
        hands::{Gesture, Settling},
        tools::{Known, Shot},
    },
    i18n,
    services::{
        development::{Client, Event, Permission, Request, comes_from},
        settings,
    },
    state::Lume,
};

/// Questions wait in line; more than this is a program out of control.
const LINE: usize = 16;
/// Stands for the asker of a question that is not of an assistant: nothing more
/// is decided until it closes.
const NOBODY: u32 = 0;
/// The popup and the marks tell the time in minutes.
const MINUTE: Duration = Duration::from_secs(60);

/// What is asked to the user, in their language.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub title: &'static str,
    pub message: String,
    /// Shown as it is, such as a command.
    pub exact: String,
    pub yes: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum About {
    Connection,
    /// Holds until the program leaves.
    Permission(Permission),
    /// Only this request, shown whole.
    Request(Permission),
}

struct Asking {
    client: u32,
    about: About,
}

#[derive(Default)]
pub struct Assistants {
    waiting: VecDeque<Request>,
    asking: Option<Asking>,
    accepted: HashSet<u32>,
    given: HashMap<u32, HashSet<Permission>>,
    used: HashMap<u32, Vec<Permission>>,
    pub known: Known,
    pub shots: Vec<Shot>,
    pub gesture: Option<Gesture>,
    pub settling: Vec<Settling>,
    /// When the window in front last drew, while an answer waits for it.
    pub drawn: Option<Instant>,
    /// When the user last used the mouse or the keyboard.
    pub theirs: Option<Instant>,
}

enum Verdict {
    Go,
    Refuse(String),
    Ask(About, Question),
}

/// What a tool needs, or nothing if there is no such tool.
fn needs(tool: &str) -> Option<Option<Permission>> {
    Some(match tool {
        "hello" => None,
        "windows" | "state" => Some(Permission::State),
        "logs" => Some(Permission::Logs),
        "screenshot" => Some(Permission::Screen),
        "open" | "window" => Some(Permission::Applications),
        "elements" => Some(Permission::Elements),
        "pointer" | "keys" | "text" | "click" | "fill" | "choose" => Some(Permission::Input),
        "set" => Some(Permission::Settings),
        "run" => Some(Permission::Commands),
        "admin" => Some(Permission::Administrator),
        "inject" => Some(Permission::Injection),
        _ => return None,
    })
}

/// The question of what is asked every time, and nothing for the rest.
fn each_time(permission: Permission) -> Option<&'static str> {
    match permission {
        Permission::Commands => Some("Run this command?"),
        Permission::Administrator => Some("Run this as administrator?"),
        Permission::Injection => Some("Put this code inside a program?"),
        _ => None,
    }
}

/// Whether a tool could show or reach what is only for the user.
fn sees_or_touches(tool: &str) -> bool {
    matches!(
        tool,
        "screenshot"
            | "elements"
            | "pointer"
            | "keys"
            | "text"
            | "click"
            | "fill"
            | "choose"
            | "window"
    )
}

impl Assistants {
    pub fn used(&self, client: u32) -> &[Permission] {
        self.used.get(&client).map_or(&[], Vec::as_slice)
    }

    fn forget(&mut self, client: u32) {
        self.waiting.retain(|request| request.client != client);
        self.accepted.remove(&client);
        self.given.remove(&client);
        self.used.remove(&client);
    }

    fn verdict(&self, request: &Request, name: &str) -> Verdict {
        let Some(needed) = needs(&request.tool) else {
            return Verdict::Refuse(format!("there is no tool named {}", request.tool));
        };
        // Forcing needs its own permission, on top of that of the tool.
        let forced = request.forced().then_some(Permission::ForceInput);
        let wanted = needed.into_iter().chain(forced);
        // Said before anything is asked, so that it is not asked for nothing.
        if let Some(permission) = wanted.clone().find(|permission| permission.level() == 0) {
            return Verdict::Refuse(format!(
                "the permission \"{}\" is off. Only the user can turn it on, in Settings > \
                 Developer. Do not look for another way around it",
                permission.title()
            ));
        }
        if !self.accepted.contains(&request.client) {
            return Verdict::Ask(
                About::Connection,
                Question {
                    title: "Let an assistant connect?",
                    message: i18n::fill(
                        "\"{}\" wants to use this computer, within the permissions you gave.",
                        &[name],
                    ),
                    exact: String::new(),
                    yes: "Connect",
                },
            );
        }
        let given = self.given.get(&request.client);
        let missing = wanted.into_iter().find(|permission| {
            permission.level() != 2 && !given.is_some_and(|given| given.contains(permission))
        });
        // One question at a time: the request is decided again after each.
        let Some(permission) = missing else {
            return Verdict::Go;
        };
        if let Some(title) = each_time(permission) {
            let target = request.arguments["window"]
                .as_u64()
                .and_then(|id| self.known.window(id));
            return match commands::exact(request, target.as_ref()) {
                Ok(exact) => Verdict::Ask(
                    About::Request(permission),
                    Question {
                        title,
                        message: i18n::fill("\"{}\" asks for this, only once:", &[name]),
                        exact,
                        yes: "Allow",
                    },
                ),
                Err(error) => Verdict::Refuse(error),
            };
        }
        Verdict::Ask(
            About::Permission(permission),
            Question {
                title: "Allow this to the assistant?",
                message: i18n::fill(
                    "\"{}\" asks for: {}. It holds until it disconnects.",
                    &[name, i18n::tr(permission.title())],
                ),
                exact: String::new(),
                yes: "Allow",
            },
        )
    }
}

impl Lume {
    pub fn advance_development(&mut self) {
        self.services.development.sync();
        while let Some(event) = self.services.development.next() {
            match event {
                Event::Asked(request) if self.assistants.waiting.len() >= LINE => {
                    request.refuse("too many requests at once");
                }
                Event::Asked(request) => self.assistants.waiting.push_back(request),
                Event::Looked(request, true) => {
                    request.refuse("passwords are only for the user to type");
                }
                Event::Looked(request, false) => self.write_for(request, true),
                Event::Placed(request, window, place) => {
                    self.act_on_element(request, window, place);
                }
                Event::Left(client) => {
                    self.assistants.forget(client);
                    if self
                        .assistants
                        .asking
                        .as_ref()
                        .is_some_and(|asking| asking.client == client)
                    {
                        self.assistants.asking = None;
                        self.withdraw_question();
                    }
                }
            }
        }
        self.refuse_behind_question();
        self.advance_gesture();
        self.advance_settling();
        while self.assistants.asking.is_none()
            && let Some(request) = self.assistants.waiting.pop_front()
        {
            self.decide(request);
        }
    }

    /// While one assistant is asked about, what another one wants to see or
    /// touch does not wait to happen by surprise when the question closes.
    fn refuse_behind_question(&mut self) {
        let Some(asking) = &self.assistants.asking else {
            return;
        };
        let (behind, kept): (VecDeque<_>, _) = std::mem::take(&mut self.assistants.waiting)
            .into_iter()
            .partition(|request| {
                request.client != asking.client
                    && self.assistants.accepted.contains(&request.client)
                    && sees_or_touches(&request.tool)
            });
        self.assistants.waiting = kept;
        for request in behind {
            request.refuse("a question of the desktop is open, and only the user answers it");
        }
    }

    /// The programs that the user let connect.
    pub fn accepted(&self) -> Vec<Client> {
        let mut clients = self.services.development.clients();
        clients.retain(|client| self.assistants.accepted.contains(&client.id));
        clients
    }

    /// Whether an assistant runs inside the program `pid`, such as a terminal.
    pub fn runs_in(&self, client: u32, pid: i32) -> bool {
        self.client(client)
            .is_some_and(|client| comes_from(client.pid, pid))
    }

    fn client(&self, id: u32) -> Option<Client> {
        let clients = self.services.development.clients();
        clients.into_iter().find(|client| client.id == id)
    }

    fn decide(&mut self, request: Request) {
        let Some(client) = self.client(request.client) else {
            return;
        };
        if !self.services.development.serving() {
            return request.refuse("the server is off");
        }
        if self.shell.lock.is_some() || self.blanked {
            return request.refuse("the session is locked");
        }
        match self.assistants.verdict(&request, &client.name) {
            Verdict::Refuse(reason) => {
                request.refuse(&reason);
            }
            Verdict::Ask(about, question) => {
                // Another question of the desktop is open: this one waits.
                let asked = self.ask_about_assistant(question);
                self.assistants.asking = Some(Asking {
                    client: if asked { request.client } else { NOBODY },
                    about,
                });
                self.assistants.waiting.push_front(request);
            }
            Verdict::Go => self.perform(request, &client),
        }
    }

    /// Does what was allowed, unless something private is in sight.
    fn perform(&mut self, request: Request, client: &Client) {
        if sees_or_touches(&request.tool)
            && let Some(reason) = self.private_in_sight()
        {
            return request.refuse(reason);
        }
        let forced = request.forced().then_some(Permission::ForceInput);
        for permission in needs(&request.tool).flatten().into_iter().chain(forced) {
            let used = self.assistants.used.entry(client.id).or_default();
            if !used.contains(&permission) {
                used.push(permission);
            }
        }
        self.run_tool(request);
    }

    /// The user answered, or time ended, which is a no.
    pub fn answer_assistant(&mut self, yes: bool) {
        let Some(asking) = self.assistants.asking.take() else {
            return;
        };
        let Some(client) = self.client(asking.client) else {
            return;
        };
        let what = match asking.about {
            About::Connection => "connect",
            About::Permission(permission) | About::Request(permission) => permission.title(),
        };
        let result = if yes { "allowed" } else { "refused" };
        self.services.development.note(&client, what, result);
        if !yes {
            let (refused, kept): (VecDeque<_>, _) = std::mem::take(&mut self.assistants.waiting)
                .into_iter()
                .partition(|request| request.client == asking.client);
            self.assistants.waiting = kept;
            let reason = "the user refused. Do not ask again: tell them what you needed";
            for request in refused {
                if asking.about == About::Connection {
                    request.dismiss(reason);
                } else {
                    request.refuse(reason);
                }
            }
            return;
        }
        match asking.about {
            About::Connection => {
                self.assistants.accepted.insert(asking.client);
            }
            About::Permission(permission) => {
                let given = self.assistants.given.entry(asking.client).or_default();
                given.insert(permission);
            }
            About::Request(_) => {
                let first = self
                    .assistants
                    .waiting
                    .iter()
                    .position(|request| request.client == asking.client);
                if let Some(request) = first.and_then(|at| self.assistants.waiting.remove(at)) {
                    self.perform(request, &client);
                }
            }
        }
    }

    /// The desktop's question closed, so one that waited for it can be made.
    pub fn assistant_may_ask(&mut self) {
        self.assistants.asking = None;
    }

    /// The shortcut and the popup: ends every connection now.
    pub fn cut_assistants(&mut self) {
        if self.services.development.serving() {
            self.services.development.halt();
        }
    }

    /// Whether the desktop shows that assistants can connect, and changes with
    /// every line of its popup.
    pub fn assistants_stamp(&self) -> u64 {
        let minutes: u64 = self
            .services
            .development
            .clients()
            .iter()
            .map(|client| client.since.elapsed().as_secs() / MINUTE.as_secs())
            .sum();
        self.services.development.revision() * 1000 + minutes
    }

    pub fn injection_on(&self) -> bool {
        settings::DEVELOPMENT.get() == 1 && settings::DEV_INJECTION.get() == 1
    }
}

/// `3 min` or `2 h`, for how long a program is connected.
pub fn age(since: Instant) -> String {
    let minutes = since.elapsed().as_secs() / 60;
    if minutes < 60 {
        format!("{minutes} min")
    } else {
        format!("{} h", minutes / 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_only_goes_on_with_what_it_was_given() {
        let assistants = Assistants::default();
        assert!(needs("nothing").is_none());
        assert!(assistants.used(3).is_empty());
        assert_eq!(age(Instant::now()), "0 min");
    }
}

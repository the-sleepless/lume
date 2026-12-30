//! Decides what a connected assistant may do. Each request passes here: the
//! server has to be on, nothing private in sight, the program accepted and its
//! permission given, by the settings or by an answer.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};

use smithay::{
    desktop::Window,
    reexports::wayland_server::{Client, backend::ClientId},
};

use crate::{
    core::{
        commands,
        ghost::Ghosts,
        hands::{Gesture, Settling},
        held::Held,
        loan::Loan,
        shots::Shots,
        tools::Known,
        wake::wake,
    },
    i18n,
    services::{
        development::{self, Client as Program, Event, Permission, Request, Ticket, comes_from},
        elements, settings,
    },
    state::Lume,
};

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
    /// A program that can be let in for ever, by its path.
    pub remember: Option<String>,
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
    /// The request that brought the question.
    ticket: Arc<Ticket>,
}

#[derive(Default)]
pub struct Assistants {
    waiting: VecDeque<Request>,
    asking: Option<Asking>,
    accepted: HashSet<u32>,
    given: HashMap<u32, HashSet<Permission>>,
    /// Those that the user did not want to give priority to.
    declined: HashSet<u32>,
    used: HashMap<u32, Vec<Permission>>,
    pub known: Known,
    /// The actions that go on, each with its hand: the next for it waits.
    hands: Vec<(Hand, Arc<Ticket>)>,
    pub ghosts: Ghosts,
    pub loan: Option<Loan>,
    pub shots: Shots,
    pub gesture: Option<Gesture>,
    pub settling: Vec<Settling>,
    /// When the window in front last drew, while an answer waits for it.
    pub drawn: Option<Instant>,
    /// What the user touched and waits.
    pub held: Held,
    /// When the user last used the mouse or the keyboard.
    pub theirs: Option<Instant>,
}

/// The user has one pointer and keyboard, and each application that is not in
/// front can have its own.
#[derive(Clone, PartialEq)]
enum Hand {
    Front,
    Behind(ClientId),
}

/// How long an action waits for the user to leave its application alone.
const PATIENCE: Duration = Duration::from_secs(5);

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
        "screenshot" | "filters" => Some(Permission::Screen),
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
            | "filters"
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

/// Whether a tool moves the pointer or types, which only one can do at a time.
fn uses_hand(tool: &str) -> bool {
    matches!(tool, "pointer" | "keys" | "text" | "click" | "fill")
}

impl Assistants {
    /// Whether a request stays in line, while the ones behind it may pass.
    fn must_wait(&self, request: &Request) -> bool {
        // While a question is open only what needs none goes on, and nothing
        // that would see or touch the question.
        self.asking.is_some()
            && (sees_or_touches(&request.tool)
                || !matches!(self.verdict(request, "", None), Verdict::Go))
    }

    fn holds(&self, hand: &Hand) -> bool {
        self.hands
            .iter()
            .any(|(held, ticket)| held == hand && !ticket.done())
    }

    /// Whether the action was started for a window that is not in front.
    pub fn goes_behind(&self, request: &Request) -> bool {
        self.hands.iter().any(|(hand, ticket)| {
            matches!(hand, Hand::Behind(_)) && Arc::ptr_eq(ticket, &request.ticket)
        })
    }

    /// Whether the actions of a program go on whatever the user touches.
    fn has_priority(&self, client: u32) -> bool {
        match Permission::ForceInput.level() {
            0 => false,
            2 => true,
            _ => self
                .given
                .get(&client)
                .is_some_and(|given| given.contains(&Permission::ForceInput)),
        }
    }

    pub fn used(&self, client: u32) -> &[Permission] {
        self.used.get(&client).map_or(&[], Vec::as_slice)
    }

    fn forget(&mut self, client: u32) {
        self.waiting.retain(|request| request.client != client);
        self.accepted.remove(&client);
        self.given.remove(&client);
        self.declined.remove(&client);
        self.used.remove(&client);
        self.shots.forget(client);
    }

    fn verdict(&self, request: &Request, name: &str, program: Option<&str>) -> Verdict {
        let Some(needed) = needs(&request.tool) else {
            return Verdict::Refuse(format!("there is no tool named {}", request.tool));
        };
        // Priority is asked with the input, and a no leaves the input as it is.
        let priority = (needed == Some(Permission::Input)
            && Permission::ForceInput.level() == 1
            && !self.declined.contains(&request.client))
        .then_some(Permission::ForceInput);
        let wanted = needed.into_iter().chain(priority);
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
                    exact: program.unwrap_or_default().to_string(),
                    yes: "Connect",
                    remember: program.map(str::to_string),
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
                        remember: None,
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
                remember: None,
            },
        )
    }
}

impl Lume {
    pub fn advance_development(&mut self) {
        self.services.development.sync();
        while let Some(event) = self.services.development.next() {
            match event {
                Event::Asked(mut request) => {
                    // Games only listen to the window in front.
                    let looks = request.tool == "pointer" && request.arguments["action"] == "look";
                    let holds = request.tool == "keys" && !request.arguments["hold"].is_null();
                    if (looks || holds) && request.arguments.is_object() {
                        request.arguments["focus"] = true.into();
                    }
                    self.assistants.waiting.push_back(request);
                }
                Event::Looked(request, true) => {
                    request.refuse("passwords are only for the user to type");
                }
                Event::Looked(request, false) => self.write_for(request, true),
                Event::Pressed(request, window, before) => {
                    match self.assistants.known.window(u64::from(window)) {
                        Some(window) => self.settle_behind(request, before, &window),
                        None => self.settle(request, before, None),
                    }
                    self.settle_pressed();
                }
                Event::Placed(request, window, place) => {
                    self.act_on_element(request, window, place);
                }
                Event::Cancelled => self.drop_cancelled(),
                Event::Left(client) => {
                    self.drop_cancelled();
                    self.assistants.forget(client);
                }
            }
        }
        self.refuse_behind_question();
        self.advance_gesture();
        self.advance_ghosts();
        self.advance_loan();
        self.advance_held();
        self.advance_settling();
        self.advance_shots();
        let mut at = 0;
        while let Some(request) = self.assistants.waiting.get(at) {
            if self.assistants.must_wait(request) || self.hand_is_busy(request) {
                at += 1;
                // Nothing else may tell when its turn comes.
                wake();
            } else if let Some(request) = self.assistants.waiting.remove(at) {
                self.decide(request, at);
            }
        }
    }

    /// The window that an action names, by itself or by an element of it.
    fn named(&self, request: &Request) -> Option<Window> {
        let element = elements::number(&request.arguments["element"])
            .and_then(|number| self.services.elements.known(number))
            .map(|element| u64::from(element.window));
        let id = request.arguments["window"].as_u64().or(element)?;
        self.assistants.known.window(id)
    }

    /// The hand that an action takes. A Wayland window that is not in front gets
    /// one of its own, unless it was asked to come to the front.
    fn hand_for(&self, request: &Request) -> (Hand, Option<Client>) {
        self.named(request)
            .filter(|window| request.arguments["focus"] != true && window.toplevel().is_some())
            .filter(|window| !self.is_front(window))
            .and_then(|window| self.client_of(&window))
            .map_or((Hand::Front, None), |client| {
                (Hand::Behind(client.id()), Some(client))
            })
    }

    /// Whether an action has to wait for the one before, or for a moment when
    /// the user does not need what it takes.
    fn hand_is_busy(&self, request: &Request) -> bool {
        if !uses_hand(&request.tool) {
            return false;
        }
        let (hand, client) = self.hand_for(request);
        // The hand is not free before the keyboard is back with the user.
        let lent = hand == Hand::Front && self.assistants.loan.is_some();
        if self.assistants.holds(&hand) || lent {
            return true;
        }
        if self.assistants.has_priority(request.client) || request.since.elapsed() >= PATIENCE {
            return false;
        }
        match client {
            Some(client) => self.user_is_in(&client),
            None => {
                self.named(request)
                    .is_some_and(|window| self.needs_loan(request, &window))
                    && (self.user_is_busy() || self.user_holds())
            }
        }
    }

    /// Ends what nobody waits for any more. Commands look at their tickets.
    fn drop_cancelled(&mut self) {
        let assistants = &mut self.assistants;
        assistants
            .waiting
            .retain(|request| !request.ticket.cancelled());
        assistants.shots.drop_cancelled();
        assistants.settling.retain(|settling| !settling.cancelled());
        if assistants
            .asking
            .as_ref()
            .is_some_and(|asking| asking.client != NOBODY && asking.ticket.cancelled())
        {
            assistants.asking = None;
            self.withdraw_question();
        }
        self.drop_cancelled_gesture();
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
    pub fn accepted(&self) -> Vec<Program> {
        let mut clients = self.services.development.clients();
        clients.retain(|client| self.assistants.accepted.contains(&client.id));
        clients
    }

    /// Whether an assistant runs inside the program `pid`, such as a terminal.
    pub fn runs_in(&self, client: u32, pid: i32) -> bool {
        self.client(client)
            .is_some_and(|client| comes_from(client.pid, pid))
    }

    fn client(&self, id: u32) -> Option<Program> {
        let clients = self.services.development.clients();
        clients.into_iter().find(|client| client.id == id)
    }

    fn decide(&mut self, request: Request, at: usize) {
        let Some(client) = self.client(request.client) else {
            return;
        };
        if !self.services.development.serving() {
            return request.refuse("the server is off");
        }
        if self.shell.lock.is_some() || self.blanked {
            return request.refuse("the session is locked");
        }
        let known = |program| development::programs().contains(program);
        if client.program.as_ref().is_some_and(known) && self.assistants.accepted.insert(client.id)
        {
            let development = &self.services.development;
            development.note(&client, "connect", "remembered");
        }
        let program = client.program.as_deref();
        match self.assistants.verdict(&request, &client.name, program) {
            Verdict::Refuse(reason) => {
                request.refuse(&reason);
            }
            Verdict::Ask(about, question) => {
                // Another question of the desktop is open: this one waits.
                let asked = self.ask_about_assistant(question);
                self.assistants.asking = Some(Asking {
                    client: if asked { request.client } else { NOBODY },
                    about,
                    ticket: request.ticket.clone(),
                });
                self.assistants.waiting.insert(at, request);
            }
            Verdict::Go => self.perform(request, &client),
        }
    }

    /// Does what was allowed, unless something private is in sight.
    fn perform(&mut self, mut request: Request, client: &Program) {
        if sees_or_touches(&request.tool)
            && let Some(reason) = self.private_in_sight()
        {
            return request.refuse(reason);
        }
        let needed = needs(&request.tool).flatten();
        request.priority =
            needed == Some(Permission::Input) && self.assistants.has_priority(client.id);
        let priority = request.priority.then_some(Permission::ForceInput);
        for permission in needed.into_iter().chain(priority) {
            let used = self.assistants.used.entry(client.id).or_default();
            if !used.contains(&permission) {
                used.push(permission);
            }
        }
        if uses_hand(&request.tool) {
            let (hand, _) = self.hand_for(&request);
            let hands = &mut self.assistants.hands;
            hands.retain(|(_, ticket)| !ticket.done());
            hands.push((hand, request.ticket.clone()));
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
        // Without priority the input still works.
        if !yes && matches!(asking.about, About::Permission(Permission::ForceInput)) {
            self.assistants.declined.insert(asking.client);
            return;
        }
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
                    .position(|request| Arc::ptr_eq(&request.ticket, &asking.ticket));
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
        settings::DEVELOPMENT.get() == 1 && settings::DEV_INJECTION.get() > 0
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
        for tool in ["pointer", "keys", "text", "click", "fill"] {
            assert_eq!(needs(tool), Some(Some(Permission::Input)));
            assert!(uses_hand(tool) && sees_or_touches(tool));
        }
        assert!(assistants.used(3).is_empty());
        assert_eq!(age(Instant::now()), "0 min");
    }

    #[test]
    fn only_one_action_has_the_hand() {
        let mut assistants = Assistants::default();
        let request = |tool: &str| {
            let mut request = Request::for_test();
            request.tool = tool.into();
            request
        };
        let first = request("keys");
        assistants.hands = vec![(Hand::Front, first.ticket.clone())];
        assert!(assistants.holds(&Hand::Front) && !assistants.goes_behind(&first));
        assert!(!assistants.must_wait(&request("windows")));
        first.refuse("over");
        assert!(!assistants.holds(&Hand::Front));
        // Behind a question, what has no permission yet waits.
        assistants.asking = Some(Asking {
            client: 1,
            about: About::Connection,
            ticket: first.ticket.clone(),
        });
        assert!(assistants.must_wait(&request("windows")));
        assert!(assistants.must_wait(&request("screenshot")));
    }
}

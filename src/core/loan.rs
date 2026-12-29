//! The keyboard and the pointer lent for a moment to an X11 window that is not
//! in front. XWayland has one of each for all its windows, so these cannot have
//! a hand of their own (`core::ghost`). Everything goes back to where it was,
//! and what the user types meanwhile reaches the window where they were.

use std::{sync::Arc, time::Duration};

use smithay::{
    backend::input::KeyState,
    desktop::Window,
    utils::{IsAlive, Logical, Point, SERIAL_COUNTER},
};

use crate::{
    core::{
        hands::{Step, Windows},
        xwayland::{Focus, surface_of, unmanaged},
    },
    services::development::{Request, Ticket},
    state::Lume,
};

/// XWayland hears of the focus and of the keys by different ways, so there is a
/// little time between them, before and after.
pub const AROUND: Duration = Duration::from_millis(60);

type Place = (Window, Point<i32, Logical>, usize);

/// Where the window was, when it was not on the screen.
enum Kept {
    Shown,
    Minimized(Place, bool),
    OnAnotherDesktop(Place),
}

pub struct Loan {
    ticket: Arc<Ticket>,
    pub window: Window,
    kept: Kept,
    front: Option<Window>,
    /// From bottom to top.
    order: Vec<Window>,
    recent: Vec<Window>,
    pointer: Point<f64, Logical>,
    /// The windows as they were, to tell what changed.
    pub before: Windows,
    /// The keys of the user since then.
    typed: Vec<(u32, bool)>,
}

impl Lume {
    /// Whether a request needs what only the user has: an X11 window that is not
    /// in front, and that it did not ask to stay there.
    pub fn needs_loan(&self, request: &Request, window: &Window) -> bool {
        window.x11_surface().is_some()
            && !unmanaged(window)
            && request.arguments["focus"] != true
            && self.focused_window().as_ref() != Some(window)
    }

    /// Whether the user has something pressed, which must not be cut in two.
    pub fn user_holds(&self) -> bool {
        let keys = self.seat.get_keyboard();
        let pointer = self.seat.get_pointer();
        keys.is_some_and(|keyboard| !keyboard.pressed_keys().is_empty())
            || pointer.is_some_and(|pointer| pointer.is_grabbed())
    }

    /// Gives the keyboard to a window, and with `pointed` the pointer too, which
    /// needs it over the others.
    pub fn lend(
        &mut self,
        request: &Request,
        window: &Window,
        pointed: bool,
    ) -> Result<(), String> {
        let front = self.focused_window();
        let full = front
            .as_ref()
            .and_then(surface_of)
            .is_some_and(|surface| self.is_fullscreen(&surface));
        if full && !request.forced() {
            return Err(
                "the user has an application in full screen, and this window needs the keyboard \
                 for a moment. Ask them, or use force"
                    .into(),
            );
        }
        let before = self.windows_now();
        let order: Vec<Window> = self.space.elements().cloned().collect();
        let taken = |list: &mut Vec<Place>| {
            let index = list.iter().position(|(other, ..)| other == window)?;
            Some(list.remove(index))
        };
        let kept = if let Some(place) = taken(&mut self.windows.minimized) {
            let aside = self.windows.set_aside.contains(window);
            Kept::Minimized(place, aside)
        } else if let Some(place) = taken(&mut self.windows.parked) {
            Kept::OnAnotherDesktop(place)
        } else if self.space.element_location(window).is_some() {
            Kept::Shown
        } else {
            return Err("the window is not in sight".into());
        };
        let recent = self.windows.recent.clone();
        let pointer = self.seat.get_pointer();
        self.assistants.loan = Some(Loan {
            ticket: request.ticket.clone(),
            window: window.clone(),
            front,
            recent,
            pointer: pointer.map_or_else(Point::default, |pointer| pointer.current_location()),
            before,
            typed: Vec::new(),
            order: order.clone(),
            kept,
        });
        if let Some(Loan {
            kept: Kept::Minimized(place, _) | Kept::OnAnotherDesktop(place),
            ..
        }) = &self.assistants.loan
        {
            self.space.map_element(window.clone(), place.1, false);
        }
        if pointed {
            self.focus(Some(window.clone()));
            return Ok(());
        }
        // Keys do not need it in sight, so nothing moves on the screen.
        self.restack(&order);
        if let Some(surface) = window.x11_surface().cloned() {
            if let Some(xwm) = &mut self.xwm
                && let Err(error) = xwm.raise_window(&surface)
            {
                eprintln!("xwayland: {error}");
            }
            window.set_activated(true);
            if let Some(keyboard) = self.seat.get_keyboard() {
                self.end_x11_grab();
                let serial = SERIAL_COUNTER.next_serial();
                keyboard.set_focus(self, Some(Focus::X11(surface)), serial);
            }
        }
        Ok(())
    }

    fn restack(&mut self, order: &[Window]) {
        for window in order {
            if window.alive() && self.space.element_location(window).is_some() {
                self.space.raise_element(window, false);
            }
        }
    }

    /// What goes around the steps of a loan.
    pub fn around(&self, steps: Vec<Step>) -> Vec<Step> {
        if self.assistants.loan.is_none() {
            return steps;
        }
        [Step::Wait(AROUND)]
            .into_iter()
            .chain(steps)
            .chain([Step::Wait(AROUND)])
            .collect()
    }

    /// Keeps a key of the user until the loan ends. Returns whether it did.
    pub fn keep_key(&mut self, code: u32, state: KeyState) -> bool {
        let Some(loan) = &mut self.assistants.loan else {
            return false;
        };
        loan.typed.push((code, state == KeyState::Pressed));
        true
    }

    /// Whether the user types while their keyboard is lent.
    pub fn is_missed(&self) -> bool {
        let loan = self.assistants.loan.as_ref();
        loan.is_some_and(|loan| !loan.typed.is_empty())
    }

    /// Ends a loan whose request ended by another way than its last step.
    pub fn advance_loan(&mut self) {
        let over = |loan: &Loan| loan.ticket.done() || loan.ticket.cancelled();
        if self.assistants.gesture.is_none() && self.assistants.loan.as_ref().is_some_and(over) {
            self.end_loan();
        }
    }

    /// Everything goes back to where it was.
    pub fn end_loan(&mut self) -> Option<Windows> {
        let loan = self.assistants.loan.take()?;
        // Unless the application or the user took the keyboard elsewhere.
        let still = self
            .front_window()
            .is_none_or(|window| window == loan.window || !window.alive());
        let there = loan.window.alive();
        match loan.kept {
            Kept::Shown => {}
            Kept::Minimized(place, aside) if there => {
                self.hide_again(&loan.window);
                self.windows.minimized.push(place);
                if aside && !self.windows.set_aside.contains(&loan.window) {
                    self.windows.set_aside.push(loan.window.clone());
                }
            }
            Kept::OnAnotherDesktop(place) if there => {
                self.hide_again(&loan.window);
                self.windows.parked.push(place);
            }
            _ => {}
        }
        if still {
            loan.window.set_activated(false);
            let front = loan
                .front
                .filter(|front| front.alive() && self.space.element_location(front).is_some());
            self.focus(front);
            self.restack(&loan.order);
            // Windows that came meanwhile stay at the front of the list.
            let new = |window: &Window| !loan.recent.contains(window);
            let mut recent: Vec<Window> = self
                .windows
                .recent
                .iter()
                .filter(|window| new(window))
                .cloned()
                .collect();
            recent.extend(loan.recent.iter().filter(|window| window.alive()).cloned());
            self.windows.recent = recent;
        }
        let time = self.start_time.elapsed().as_millis() as u32;
        self.on_motion(loan.pointer, time);
        for (code, down) in loan.typed {
            self.type_again(code, down);
        }
        Some(loan.before)
    }

    fn hide_again(&mut self, window: &Window) {
        window.set_activated(false);
        self.space.unmap_elem(window);
        self.windows.transitions.retain(|t| t.window != *window);
    }
}

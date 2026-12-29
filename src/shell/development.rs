//! What shows that an assistant is connected: the popup of the tray icon, where
//! everything can be turned off, and a mark on every monitor without a tray.

use smithay::{
    backend::renderer::{
        element::{Kind, memory::MemoryRenderBufferRenderElement},
        gles::GlesRenderer,
    },
    input::pointer::CursorIcon,
    utils::{Logical, Point, Rectangle},
};

use crate::{
    core::{development::age, render::Element},
    i18n,
    services::{
        development::{Client, INJECTION, Permission},
        settings,
    },
    shell::{
        flyout::{self, Action, Look, Painter},
        pointer::clickable,
        theme::{self, Canvas},
    },
    state::Lume,
};

const WIDTH: i32 = 270;
const HEIGHT: i32 = 36;
pub const POPUP: i32 = 380;
const ENTRY: i32 = 84;

/// The height of the popup with so many programs.
pub fn popup_height(clients: usize, injecting: bool) -> i32 {
    58 + clients.max(1) as i32 * ENTRY + 52 + if injecting { 44 } else { 0 }
}

pub fn paint_popup(
    p: &mut Painter,
    clients: &[(Client, Vec<Permission>)],
    injecting: bool,
    width: i32,
) {
    p.header("Assistants", "assistant", width);
    let right = width - 18;
    let mut y = 58;
    if clients.is_empty() {
        p.text("Nothing is connected", 18, y + 30, right, theme::text());
        p.caption("The server is on and waits.", 18, y + 52, right);
        y += ENTRY;
    }
    for (client, used) in clients {
        let title = format!("{} · {}", client.name, age(client.since));
        p.raw(&title, 18, y + 20, right - 130, theme::text());
        let last = if client.last.is_empty() {
            i18n::tr("Waiting for your answer").to_string()
        } else {
            i18n::fill("Last: {}", &[&client.last])
        };
        p.caption(&last, 18, y + 40, right);
        let used: Vec<_> = used
            .iter()
            .map(|permission| i18n::tr(permission.title()))
            .collect();
        p.caption(&used.join(", "), 18, y + 58, right);
        let area = (right - 118, y, 118, 30);
        p.button(
            area,
            "Disconnect",
            Action::Disconnect(client.id),
            Look::Plain,
        );
        y += ENTRY;
    }
    if injecting {
        let area = (18, y, width - 36, 34);
        let label = "Turn code injection off";
        p.button(area, label, Action::StopInjection, Look::Primary);
        y += 44;
    }
    let area = (18, y + 4, width - 36, 34);
    p.button(area, "Turn the server off", Action::StopServer, Look::Plain);
}

impl Lume {
    pub fn connected(&self) -> Vec<(Client, Vec<Permission>)> {
        let clients = self.services.development.clients();
        clients
            .into_iter()
            .map(|client| {
                let used = self.assistants.used(client.id).to_vec();
                (client, used)
            })
            .collect()
    }

    /// The icon of the tray tells it. The mark is for panels without a tray.
    fn marked(&self) -> bool {
        let development = &self.services.development;
        development.serving() && self.shell.lock.is_none() && !self.has_tray()
    }

    fn mark_area(&self, screen: Rectangle<i32, Logical>) -> Rectangle<i32, Logical> {
        let (top, ..) = self.reserved_on(screen);
        // Beside the mark of screen sharing, which is in the middle.
        let down = if self.shell.casts.is_empty() { 0 } else { 44 };
        let at = |x: i32| {
            let corner = screen.loc + Point::from((x, top + 8 + down));
            Rectangle::new(corner, (WIDTH, HEIGHT).into())
        };
        let middle = at((screen.size.w - WIDTH) / 2);
        // The menu has its search there.
        if self.menu_area().is_some_and(|menu| menu.overlaps(middle)) {
            return at(12);
        }
        middle
    }

    /// Above everything, on the monitor at `origin`.
    pub fn assistant_mark(
        &mut self,
        renderer: &mut GlesRenderer,
        origin: Point<i32, Logical>,
    ) -> Option<Element> {
        if !self.marked() {
            return None;
        }
        let area = self.mark_area(self.output_at(origin)?);
        let clients = self.accepted();
        let label = match clients.as_slice() {
            [] => i18n::tr("Assistants can connect").to_string(),
            [client] => i18n::fill("Assistant connected: {}", &[&client.name]),
            clients => i18n::fill("{} assistants connected", &[&clients.len().to_string()]),
        };
        let alarming = self.injection_on();
        let key = format!(
            "assistant-{label}-{alarming}-{}-{:?}",
            settings::light(),
            theme::accent()
        );
        let sprite = self
            .shell
            .art
            .cached(key, (WIDTH, HEIGHT), |canvas: &mut Canvas, font, _| {
                canvas.card((0, 0, WIDTH, HEIGHT), 12);
                let color = if alarming {
                    theme::alarm()
                } else {
                    theme::accent()
                };
                canvas.glyph("assistant", (12, 9), 18, color);
                if let Some(font) = font {
                    canvas.raw(font, &label, (40, 23), WIDTH - 12, theme::text());
                }
            });
        let location = (area.loc - origin).to_f64().to_physical(self.scale());
        MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            location,
            &sprite.buffer,
            None,
            Some(sprite.source()),
            Some(sprite.size),
            Kind::Unspecified,
        )
        .ok()
        .map(Element::Memory)
    }

    fn over_mark(&self, position: Point<f64, Logical>) -> bool {
        self.marked()
            && self
                .output_at(position.to_i32_floor())
                .is_some_and(|screen| self.mark_area(screen).to_f64().contains(position))
    }

    pub fn mark_cursor(&self, position: Point<f64, Logical>) -> Option<CursorIcon> {
        self.over_mark(position).then(|| clickable(true))
    }

    /// Returns whether the press was on the mark, which opens the popup.
    pub fn click_mark(&mut self, position: Point<f64, Logical>) -> bool {
        let over = self.over_mark(position);
        if over {
            self.toggle_flyout(flyout::Kind::Assistants, None);
        }
        over
    }
}

/// The color of the tray icon tells what is going on.
pub fn icon_color(connected: bool, injecting: bool) -> [u8; 4] {
    if injecting {
        theme::alarm()
    } else if connected {
        theme::accent()
    } else {
        theme::text()
    }
}

/// Permissions apart from the others in the page, because of what they risk.
pub fn dangerous(index: usize) -> bool {
    index >= INJECTION
}

use std::{
    io::Read,
    os::fd::{AsFd, OwnedFd},
    sync::mpsc,
    thread,
    time::Instant,
};

use crate::core::wake::wake;
use crate::shell::theme::Sprite;
use smithay::{
    reexports::wayland_server::protocol::{wl_data_source::WlDataSource, wl_surface::WlSurface},
    utils::{Logical, Point, Size},
    wayland::selection::data_device::with_source_metadata,
};

use crate::{
    core::clipboard::Copied,
    services::{desktop, launchers, uri},
    shell::theme::{self, text},
    state::Lume,
};

const URIS: &str = "text/uri-list";
const LARGEST: u64 = 64 * 1024;
const MOST: usize = 8;
const THRESHOLD: f64 = 8.0;
const DELAY: f32 = 0.4;

type Place = (u32, Option<usize>);

pub struct Drops {
    pub source: Option<WlDataSource>,
    pub icon: Option<WlSurface>,
    menu: Option<(String, Point<f64, Logical>, bool)>,
    tooltip: Option<(String, Instant)>,
    sender: mpsc::Sender<(Place, String)>,
    receiver: mpsc::Receiver<(Place, String)>,
}

impl Drops {
    pub fn new() -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            source: None,
            icon: None,
            menu: None,
            tooltip: None,
            sender,
            receiver,
        }
    }
}

impl Lume {
    fn place_at(&self, position: Point<f64, Logical>) -> Option<Place> {
        let panel = self.panel_under(position)?;
        Some((panel, self.spot_at(position).map(|(spot, _)| spot.index)))
    }

    pub fn press_menu_app(&mut self, id: String, position: Point<f64, Logical>) {
        self.shell.drops.menu = Some((id, position, false));
    }

    pub fn drag_menu_app(&mut self, position: Point<f64, Logical>) {
        if let Some((_, origin, moved)) = &mut self.shell.drops.menu {
            let offset = position - *origin;
            *moved |= offset.x.abs().max(offset.y.abs()) > THRESHOLD;
        }
    }

    pub fn release_menu_app(&mut self, position: Point<f64, Logical>) {
        let Some((id, _, moved)) = self.shell.drops.menu.take() else {
            return;
        };
        if !moved {
            self.launch_app(id.trim_end_matches(".desktop"));
        } else if let Some((panel, index)) = self.place_at(position) {
            self.shell.menu.open = false;
            self.pin_at(panel, index, &id);
        }
    }

    pub fn receive_drop(&mut self, position: Point<f64, Logical>) {
        let Some(source) = self.shell.drops.source.take() else {
            return;
        };
        let Some(place) = self.place_at(position) else {
            return;
        };
        let offered =
            with_source_metadata(&source, |meta| meta.mime_types.iter().any(|m| m == URIS));
        if !offered.unwrap_or(false) {
            return;
        }
        let Ok((reader, writer)) = std::io::pipe() else {
            return;
        };
        let writer: OwnedFd = writer.into();
        source.send(URIS.to_string(), writer.as_fd());
        let sender = self.shell.drops.sender.clone();
        thread::spawn(move || {
            let mut data = String::new();
            if reader.take(LARGEST).read_to_string(&mut data).is_ok() {
                let _ = sender.send((place, data));
                wake();
            }
        });
    }

    pub fn advance_drops(&mut self) {
        while let Ok(((panel, index), list)) = self.shell.drops.receiver.try_recv() {
            for (offset, path) in uri::files(&list, MOST).iter().enumerate() {
                match launchers::from_file(path) {
                    Ok(id) => {
                        self.launchers_changed();
                        self.pin_at(panel, index.map(|index| index + offset), &id);
                    }
                    Err(error) => eprintln!("cannot add {}: {error}", path.display()),
                }
            }
        }
    }

    pub fn drag_icon_layer(&mut self) -> Option<(Sprite, Point<i32, Logical>, f32)> {
        const SIDE: i32 = 40;
        let position = self
            .seat
            .get_pointer()?
            .current_location()
            .to_i32_round::<i32>();
        let name = match &self.shell.drops.menu {
            Some((id, _, true)) => self.shell.menu.icon_for(id.trim_end_matches(".desktop")),
            _ if let Some(copied) = self.clipboard.dragged() => match copied {
                Copied::Files(files) => files
                    .first()
                    .map_or("text-x-generic", |path| desktop::icon_for(path))
                    .to_string(),
                Copied::Image(_) => "image-x-generic".to_string(),
                Copied::Text(_) => "text-x-generic".to_string(),
            },
            _ => {
                let (panel, from) = self.shell.panels.dragged()?;
                let item = self.shell.panels.get(panel)?.items.get(from)?.clone();
                self.launcher_icon(&item)
            }
        };
        let buffer =
            self.shell
                .art
                .cached(format!("ghost-{name}"), (SIDE, SIDE), |canvas, _, icons| {
                    if let Some(pixmap) = icons.get(&name, SIDE as u32) {
                        canvas.pixmap(pixmap, (0, 0));
                    } else {
                        canvas.rounded((0, 0, SIDE, SIDE), 11, theme::soft());
                    }
                });
        Some((buffer, position - Point::from((SIDE / 2, SIDE / 2)), 0.85))
    }

    pub fn tooltip_layer(&mut self) -> Option<(Sprite, Point<i32, Logical>, f32)> {
        let idle = self.shell.context.is_none()
            && self.shell.flyout.is_none()
            && !self.shell.menu.open
            && self.shell.lock.is_none()
            && !self.shell.overview.open
            && self.shell.panels.drag.is_none()
            && self.preview_area().is_none();
        let position = self.seat.get_pointer()?.current_location();
        let hovered = idle.then(|| self.spot_at(position)).flatten();
        let Some((spot, cell)) =
            hovered.filter(|(_, cell)| cell.id == "menu" || self.app_of_item(&cell.id).is_some())
        else {
            self.shell.drops.tooltip = None;
            return None;
        };
        let since = match &self.shell.drops.tooltip {
            Some((id, since)) if *id == cell.id => *since,
            _ => {
                self.shell.drops.tooltip = Some((cell.id.clone(), Instant::now()));
                return None;
            }
        };
        if since.elapsed().as_secs_f32() < DELAY {
            return None;
        }
        let described = self
            .app_of_item(&cell.id)
            .and_then(|app| self.shell.menu.id_for(&app))
            .and_then(|id| self.shell.menu.description_of(&id).map(str::to_string));
        let description = described.unwrap_or_else(|| crate::shell::edit::item_name(&cell.id));
        let width = (theme::text_width(self.shell.art.font.as_ref(), &description) + 24).min(420);
        let size = Size::from((width, 30));
        let buffer = self.shell.art.cached(
            format!("tip-{description}"),
            (width, 30),
            |canvas, font, _| {
                if let Some(font) = font {
                    canvas.text(font, &description, (12, 20), width - 8, text());
                }
            },
        );
        let center = cell.area.loc + Point::from((cell.area.size.w / 2, cell.area.size.h / 2));
        Some((
            buffer,
            self.beside(Some(spot.panel), Some(center), size),
            1.0,
        ))
    }
}

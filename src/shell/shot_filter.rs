//! The filter of assistants that the screenshot tool makes: what was selected in
//! a window is ignored by their pictures from then on, or waited for.

use std::{sync::Arc, thread};

use image::{GrayImage, RgbaImage, imageops};
use smithay::{
    backend::renderer::gles::GlesRenderer,
    utils::{Logical, Point, Rectangle, Size},
};

use crate::{
    core::{changes::Gray, render::Element},
    i18n,
    services::{
        filters::{self, Rule},
        settings,
    },
    shell::{
        font::Font,
        theme::{self, Canvas},
    },
    state::Lume,
};

const WIDE: i32 = 150;
const HEIGHT: i32 = 44;
const TOP: i32 = 24;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    IgnoreArea,
    IgnorePicture,
    WaitPicture,
    Cancel,
}

pub const CHOICES: [(Kind, &str); 4] = [
    (Kind::IgnoreArea, "Ignore area"),
    (Kind::IgnorePicture, "Ignore picture"),
    (Kind::WaitPicture, "Wait for picture"),
    (Kind::Cancel, "Cancel"),
];

/// What was selected, until the user says what to do with it.
pub struct Choice {
    pub app: String,
    /// The selection inside the window.
    pub area: Rectangle<i32, Logical>,
    /// The same on the screen.
    pub shown: Rectangle<i32, Logical>,
    pub picture: RgbaImage,
}

/// Whether there are assistants to make filters for.
pub fn offered() -> bool {
    settings::DEVELOPMENT.get() == 1 && settings::DEV_SERVER.get() == 1
}

fn bar(width: i32) -> Rectangle<i32, Logical> {
    let wide = WIDE * CHOICES.len() as i32 + 8;
    Rectangle::new(((width - wide) / 2, TOP).into(), (wide, HEIGHT).into())
}

pub fn choice_at(width: i32, point: Point<i32, Logical>) -> Option<Kind> {
    let bar = bar(width);
    if !bar.contains(point) {
        return None;
    }
    let index = ((point.x - bar.loc.x - 4) / WIDE).clamp(0, CHOICES.len() as i32 - 1);
    Some(CHOICES[index as usize].0)
}

/// The toolbar of the choices, and where it goes.
pub fn toolbar(width: i32, font: Option<&Font>) -> (Canvas, Point<i32, Logical>) {
    let bar = bar(width);
    let mut canvas = Canvas::new(bar.size.w, bar.size.h);
    canvas.rounded((0, 0, bar.size.w, bar.size.h), 14, theme::raised());
    if let Some(font) = font {
        for (index, (_, label)) in CHOICES.iter().enumerate() {
            let label = i18n::tr(label);
            let x = 4 + index as i32 * WIDE;
            let left = x + (WIDE - theme::text_width(Some(font), label)) / 2;
            canvas.text(font, label, (left, 27), bar.size.w, theme::text());
        }
    }
    (canvas, bar.loc)
}

impl Lume {
    /// Keeps the filter that was chosen and says so. Writing its picture is
    /// done aside.
    pub fn keep_filter(&mut self, kind: Kind, choice: Choice, zoom: f64) {
        if kind == Kind::Cancel {
            return;
        }
        let notifications = self.services.notifications.poster();
        thread::spawn(move || {
            let tell = |title: &str, detail: &str| {
                notifications.post("capture", i18n::tr(title), detail);
            };
            let gray = |picture: &RgbaImage| -> Option<GrayImage> {
                let gray = Gray::from_rgba(
                    picture.as_raw(),
                    picture.width() as usize,
                    picture.height() as usize,
                );
                GrayImage::from_raw(picture.width(), picture.height(), gray.pixels)
            };
            let area = choice.area;
            let watch = kind == Kind::WaitPicture;
            let (rule, detail) = match kind {
                Kind::IgnoreArea => (
                    Rule::Area([area.loc.x, area.loc.y, area.size.w, area.size.h]),
                    choice.app.clone(),
                ),
                Kind::IgnorePicture | Kind::WaitPicture => {
                    // One pixel for each logical one, whatever the zoom.
                    let size: Size<i32, Logical> = area.size;
                    let logical = imageops::resize(
                        &choice.picture,
                        (f64::from(choice.picture.width()) / zoom).round() as u32,
                        (f64::from(choice.picture.height()) / zoom).round() as u32,
                        imageops::FilterType::Triangle,
                    );
                    let Some(picture) = gray(&logical) else {
                        return tell("Filter not added", &format!("{size:?}"));
                    };
                    if filters::refused(&picture).is_some() {
                        return tell(
                            "Filter not added",
                            i18n::tr("Choose a small part with details"),
                        );
                    }
                    (Rule::Picture(Arc::new(picture)), choice.app.clone())
                }
                Kind::Cancel => return,
            };
            match filters::add(&choice.app, watch, rule) {
                Ok(_) => tell("Filter added", &detail),
                Err(error) => tell("Filter not added", &error.to_string()),
            }
        });
    }

    pub fn filter_elements(
        &self,
        renderer: &mut GlesRenderer,
        zoom: f64,
        width: i32,
    ) -> Option<Element> {
        let (canvas, at) = toolbar(width, self.shell.art.font.as_ref());
        crate::shell::screenshot::element(renderer, zoom, &canvas.into_buffer(), at, None, None)
    }
}

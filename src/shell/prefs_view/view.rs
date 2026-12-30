use super::*;

pub(super) struct View<'a> {
    pub(super) values: std::collections::BTreeMap<String, String>,
    pub(super) max_scale: usize,
    pub(super) canvas: Canvas,
    pub(super) font: Option<&'a Font>,
    pub(super) bold: Option<&'a Font>,
    pub(super) icons: &'a mut Icons,
    pub(super) slides: &'a mut crate::shell::slides::Slides,
    pub(super) hover: Option<Act>,
    pub(super) confirm: Option<Act>,
    pub(super) hits: Vec<(Area, Act)>,
    pub(super) tracks: Vec<(Knob, i32, i32)>,
    pub(super) drag: Option<Knob>,
    pub(super) order: Vec<(Area, Act)>,
    pub(super) thumbnails: &'a std::collections::HashMap<String, Vec<u8>>,
    pub(super) focus: Option<Field>,
    pub(super) trash: (usize, f32),
}

impl View<'_> {
    pub(super) fn value(&self, setting: &Setting) -> usize {
        self.values
            .get(setting.key)
            .and_then(|value| value.parse().ok())
            .unwrap_or_else(|| setting.get())
    }

    pub(super) fn text_value(&self, key: &str) -> String {
        self.values
            .get(key)
            .cloned()
            .unwrap_or_else(|| settings::read(key))
    }

    pub(super) fn write(&mut self, value: &str, x: i32, y: i32, right: i32, color: [u8; 4]) {
        if let Some(font) = self.font {
            self.canvas.text(font, value, (x, y), right, color);
        }
    }

    pub(super) fn width(&self, value: &str) -> i32 {
        theme::text_width(self.font, value)
    }

    pub(super) fn title(&mut self, value: &str, size: f32, x: i32, y: i32, right: i32) {
        if let Some(font) = self.bold.or(self.font) {
            self.canvas.sized(font, size, value, (x, y), right, text());
        }
    }

    pub(super) fn caption(&mut self, value: &str, x: i32, y: i32, right: i32) {
        if let Some(font) = self.font {
            self.canvas
                .sized(font, CAPTION, value, (x, y), right, dim());
        }
    }

    /// A value that ends at `right`.
    pub(super) fn write_end(&mut self, value: &str, right: i32, y: i32, color: [u8; 4]) {
        let x = right - self.width(value);
        self.write(value, x, y, right + 1, color);
    }

    pub(super) fn hit(&mut self, area: Area, act: Act) {
        if !self.order.iter().any(|(_, other)| other == &act) {
            self.order.push((area, act.clone()));
        }
        let (top, bottom) = self.canvas.clip;
        let start = area.1.max(top);
        let end = (area.1 + area.3).min(bottom);
        if end > start {
            self.hits.push(((area.0, start, area.2, end - start), act));
        }
    }

    pub(super) fn button(&mut self, area: Area, label: &str, act: Act, active: bool) {
        let asking = self.confirm.as_ref() == Some(&act);
        let hovered = self.hover.as_ref() == Some(&act);
        if asking {
            self.canvas.rounded(area, 9, theme::alarm());
        } else if active {
            self.canvas.primary(area, 9, hovered);
        } else {
            self.canvas.button(area, 9, hovered);
        }
        let label = if asking { "Confirm" } else { label };
        let x = area.0 + (area.2 - self.width(label)).max(0) / 2;
        let color = if asking {
            theme::ink_on(theme::alarm())
        } else if active {
            on_accent()
        } else {
            text()
        };
        self.write(label, x, area.1 + area.3 / 2 + 5, area.0 + area.2, color);
        self.hit(area, act);
    }

    /// Plain text that acts, for what should not call for attention.
    pub(super) fn link(&mut self, x: i32, y: i32, label: &str, act: Act) {
        let asking = self.confirm.as_ref() == Some(&act);
        let label = if asking { "Confirm" } else { label };
        let color = if asking {
            theme::alarm()
        } else if self.hover.as_ref() == Some(&act) {
            text()
        } else {
            dim()
        };
        let width = self.width(label);
        self.write(label, x, y + 19, x + width + 1, color);
        self.hit((x - 2, y, width + 4, 28), act);
    }

    pub(super) fn button_width(&self, label: &str) -> i32 {
        (self.width(label) + 28).max(if self.confirm.is_some() { 92 } else { 38 })
    }

    /// The icon a desktop file names, or a terminal for a bare command.
    pub(super) fn app_icon(&mut self, name: &str, x: i32, y: i32) {
        if let Some(pixmap) = self.icons.get(name, 30) {
            self.canvas.pixmap(pixmap, (x, y));
        } else {
            self.canvas.rounded((x, y, 30, 30), 8, soft());
            self.canvas.glyph("terminal", (x + 6, y + 6), 18, dim());
        }
    }

    pub(super) fn trash_button(&mut self, area: Area, glow: f32, act: Act) {
        let mix = |from: [u8; 4], to: [u8; 4]| -> [u8; 4] {
            std::array::from_fn(|i| (from[i] as f32 + (to[i] as f32 - from[i] as f32) * glow) as u8)
        };
        let ink = mix(text(), theme::ink_on(theme::alarm()));
        self.canvas
            .rounded(area, 9, mix(theme::raised(), theme::alarm()));
        let (x, y) = (area.0 + 8, area.1 + 6);
        self.canvas.rounded((x + 3, y, 6, 3), 1, ink);
        self.canvas.rounded((x, y + 2, 12, 2), 1, ink);
        self.canvas.rounded((x + 1, y + 5, 10, 11), 3, ink);
        let slot = mix(theme::raised(), theme::alarm());
        self.canvas.rounded((x + 4, y + 7, 1, 7), 0, slot);
        self.canvas.rounded((x + 7, y + 7, 1, 7), 0, slot);
        self.hit(area, act);
    }
}

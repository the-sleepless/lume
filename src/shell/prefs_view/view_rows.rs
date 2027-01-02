use super::*;

impl View<'_> {
    pub(super) fn switch(&mut self, x: i32, y: i32, (name, on): (&str, bool), act: Act) {
        let hovered = self.hover.as_ref() == Some(&act);
        let shown = self
            .slides
            .at(&format!("switch-{name}"), f32::from(u8::from(on)));
        self.canvas.toggle((x, y), shown, hovered);
        self.hit((x, y, 42, 24), act);
    }

    pub(super) fn slider(
        &mut self,
        knob: Knob,
        fraction: f32,
        (x, y, width): (i32, i32, i32),
        lit: bool,
    ) {
        let act = Act::Slide(knob);
        let hot = self.drag == Some(knob) || self.hover.as_ref() == Some(&act);
        self.canvas.slider((x, y, width), fraction, hot, lit);
        self.tracks.push((knob, x, width));
        self.hit((x - 10, y - 16, width + 20, 32), act);
    }

    pub(super) fn control_width(&self, control: &Control, width: i32) -> i32 {
        match control {
            Control::Segments(setting) => self.segments(setting, width).0.0,
            Control::Buttons(buttons) => {
                let buttons: i32 = buttons
                    .iter()
                    .map(|(label, _)| self.button_width(label) + 8)
                    .sum();
                buttons - 8
            }
            Control::Select(..) => CONTROL.min(width),
            Control::Picture(..) => 370.min(width),
            Control::Blocked => self.width("Unavailable"),
            Control::Slider(_, value) => (CONTROL + self.width(value) + 16).min(width),
            Control::Level(..) => (CONTROL + 104).min(width),
            Control::Value(value) => self.width(value).min(width - 230),
            Control::Progress(_) => PROGRESS,
            Control::Switch(..) => 42,
            Control::Library(..) => 220,
            Control::Shipped(..) => 120,
            Control::Toggle(_, _, remove) => 42 + if remove.is_some() { 112 } else { 0 },
            Control::Field(..) => 360.min(width),
            Control::Accents(setting, _) => setting.options.len() as i32 * SWATCH - 8,
            _ => 0,
        }
    }

    pub(super) fn carded_height(&self, item: &Row, width: i32) -> Option<i32> {
        match &item.control {
            Control::Heading
            | Control::Note
            | Control::Themes
            | Control::Tabs(_)
            | Control::Wallpapers(_)
            | Control::Keyboard(_) => None,
            Control::Shortcut(..) | Control::AppShortcut(..) | Control::GlobalShortcut(..) => {
                Some(46)
            }
            control => {
                let wide = self.control_width(control, width);
                let mut height = if wide > 0 && width - wide < 220 {
                    TALL_ROW
                } else {
                    ROW
                };
                if let Control::Segments(setting) = control {
                    height += self.segments(setting, width).0.1 - 34;
                }
                Some(height)
            }
        }
    }

    pub(super) fn rows(&mut self, rows: Vec<Row>, x: i32, mut y: i32, width: i32) -> i32 {
        const INSET: i32 = 16;
        let inner = width - INSET * 2;
        let mut rows = rows.into_iter().peekable();
        // The first heading of a page needs no air above it.
        if rows
            .peek()
            .is_some_and(|item| matches!(item.control, Control::Heading))
        {
            y -= 10;
        }
        while let Some(item) = rows.next() {
            if self.carded_height(&item, inner).is_none() {
                y += self.row(item, x, y, width);
                continue;
            }
            let mut group = vec![item];
            while let Some(next) = rows.next_if(|next| self.carded_height(next, inner).is_some()) {
                group.push(next);
            }
            let tall: i32 = group
                .iter()
                .filter_map(|item| self.carded_height(item, inner))
                .sum();
            self.canvas.card((x, y, width, tall), 12);
            for (index, item) in group.into_iter().enumerate() {
                if index > 0 {
                    self.canvas.divider(x + INSET, y, inner);
                }
                y += self.row(item, x + INSET, y, inner);
            }
            y += 8;
        }
        y
    }

    pub(super) fn row(&mut self, item: Row, x: i32, y: i32, width: i32) -> i32 {
        let right = x + width;
        let has_detail = !item.detail.is_empty();
        let control_width = self.control_width(&item.control, width);
        let stacked = control_width > 0 && width - control_width < 220;
        let text_right = if stacked || control_width == 0 {
            right
        } else {
            right - control_width - 16
        };
        // Shortcut rows are low and draw their icon here, others further down.
        let shift = if item.icon.is_some() { 42 } else { 0 };
        if shift > 0
            && matches!(
                item.control,
                Control::AppShortcut(..) | Control::GlobalShortcut(..)
            )
            && let Some(icon) = &item.icon
        {
            self.app_icon(icon, x, y + 8);
        }
        if let Some(height) = self.plain_row(&item, x, y, width, shift) {
            return height;
        }
        let title_y = if has_detail { y + 23 } else { y + 32 };
        let mut words = x;
        if let Some(icon) = &item.icon {
            self.app_icon(icon, x, y + (ROW - 30) / 2);
            words += 42;
        }
        self.write(&item.title, words, title_y, text_right, text());
        if has_detail {
            self.caption(&item.detail, words, y + 42, text_right);
        }
        let mut height = if stacked { TALL_ROW } else { ROW };
        // The middle of the line the control sits on.
        let middle = if stacked { y + 71 } else { y + ROW / 2 };
        let left = if stacked { x } else { right - control_width };
        match item.control {
            Control::Switch(on, act) => {
                self.switch(right - 42, middle - 12, (&item.title, on), act)
            }
            Control::Library(active, remove) => self.library(active, remove, right, middle),
            Control::Shipped(loads) => self.shipped(loads, right, middle),
            Control::Toggle(on, act, remove) => {
                self.switch(right - 42, middle - 12, (&item.title, on), act);
                if let Some(remove) = remove {
                    self.button((right - 154, middle - 16, 100, 32), "Remove", remove, false);
                }
            }
            Control::Segments(setting) => {
                height += self.segmented(setting, (left, middle), width);
            }
            Control::Buttons(buttons) => {
                let mut at = left;
                for (label, act) in buttons {
                    let button = self.button_width(&label);
                    self.button((at, middle - 16, button, 32), &label, act, false);
                    at += button + 8;
                }
            }
            Control::Select(value, menu) => {
                self.select(&value, menu, (left, middle), control_width);
            }
            Control::Picture(key, name) => {
                self.picture(key, &name, (left, middle), control_width);
            }
            Control::Blocked => {
                self.write("Unavailable", left, middle + 5, right + 1, dim());
            }
            Control::Slider(setting, value) => {
                self.setting_slider(setting, &value, (left, middle), control_width);
            }
            Control::Level(target, level) => {
                self.level(target, level, (left, middle), control_width);
            }
            Control::Progress(percent) => {
                let label = percent.map_or("…".to_string(), |percent| format!("{percent}%"));
                self.write(
                    &label,
                    right - self.width(&label),
                    middle + 5,
                    right + 1,
                    dim(),
                );
                let fraction = percent.unwrap_or(0) as f32 / 100.0;
                self.canvas
                    .progress((left, middle, PROGRESS - 52), fraction);
            }
            Control::Value(value) => {
                self.write(&value, left, middle + 5, right + 1, dim());
            }
            Control::Field(value, placeholder, field, submit) => {
                let submit = (field, submit);
                self.field(&value, placeholder, submit, (left, middle), control_width);
            }
            Control::Accents(setting, hue) => self.accents(setting, hue, (left, middle)),
            Control::Wallpapers(chosen) => height = self.wallpaper_cards(chosen, (x, y), width),
            Control::Themes => {
                height = self.theme_cards(x, y, width);
            }
            Control::Keyboard(keys) => height = self.keyboard(&keys, (x, y), width),
            _ => {}
        }
        height
    }

    /// The rows that are not a title with a control: their height, or `None`.
    fn plain_row(&mut self, item: &Row, x: i32, y: i32, width: i32, shift: i32) -> Option<i32> {
        let right = x + width;
        match item.control {
            Control::Tabs(system) => Some(self.injection_tabs(system, x, y)),
            Control::Heading => {
                self.title(&item.title, BODY, x, y + 25, right);
                Some(38)
            }
            Control::Note => {
                self.caption(&item.title, x, y + 18, right);
                Some(30)
            }
            Control::Shortcut(index, recording) => {
                let keys = shortcuts::keys(index, &|key| self.text_value(key));
                let changed = shortcuts::changed(index, &|key| self.text_value(key));
                let reset = changed.then_some(("Reset", Act::RestoreShortcut(index)));
                let keys = (keys, recording, Act::Record(index), reset);
                self.shortcut(keys, &item.title, (x, y, width));
                Some(46)
            }
            Control::AppShortcut(ref app, ref keys, recording) => {
                let stored = self.text_value(&shortcuts::app_key(app));
                let label = if stored.is_empty() { "Remove" } else { "Reset" };
                let clear = Some((label, Act::ClearApp(app.clone())));
                let keys = (keys.clone(), recording, Act::RecordApp(app.clone()), clear);
                self.shortcut(keys, &item.title, (x + shift, y, width - shift));
                Some(46)
            }
            Control::GlobalShortcut(ref key, recording) => {
                let keys = shortcuts::decode(&self.text_value(key))
                    .map(|(mods, sym)| shortcuts::names(mods, sym))
                    .unwrap_or_default();
                let clear = (!keys.is_empty()).then(|| ("Remove", Act::ClearGlobal(key.clone())));
                // Without keys there would be nothing to click.
                let keys = if keys.is_empty() {
                    vec![i18n::tr("Choose…").to_string()]
                } else {
                    keys
                };
                let keys = (keys, recording, Act::RecordGlobal(key.clone()), clear);
                self.shortcut(keys, &item.title, (x + shift, y, width - shift));
                Some(46)
            }
            _ => None,
        }
    }

    fn segmented(
        &mut self,
        setting: &'static Setting,
        (left, middle): (i32, i32),
        width: i32,
    ) -> i32 {
        let ((total, tall), areas) = self.segments(setting, width);
        let top = middle - 17;
        self.canvas.track((left, top, total, tall));
        let picked = self.value(setting);
        if let Some((_, (at_x, at_y, span))) = offered(setting)
            .into_iter()
            .zip(&areas)
            .find(|((option, _), _)| *option == picked)
        {
            let key = setting.key;
            // From the start of the track: a place in the window would slide,
            // and repaint the page each frame, whenever the window is resized.
            let x = left as f32 + self.slides.at(&format!("{key}-x"), *at_x as f32);
            let wide = self.slides.at(&format!("{key}-w"), *span as f32);
            self.canvas.chosen((x as i32, top + at_y, wide as i32, 28));
        }
        for ((option, name), (at_x, at_y, span)) in offered(setting).into_iter().zip(areas) {
            let area = (left + at_x, top + at_y, span, 28);
            let act = Act::Set(index_of(setting), option);
            let chosen = self.value(setting) == option;
            if !chosen && self.hover.as_ref() == Some(&act) {
                self.canvas.rounded(area, 7, soft());
            }
            let font = if chosen {
                self.bold.or(self.font)
            } else {
                self.font
            };
            if let Some(font) = font {
                let label = theme::text_width(Some(font), name);
                let at = (area.0 + (span - label) / 2, area.1 + 19);
                let color = if chosen { theme::on_chosen() } else { dim() };
                self.canvas.text(font, name, at, area.0 + span, color);
            }
            self.hit(area, act);
        }
        tall - 34
    }

    fn select(&mut self, value: &str, menu: Menu, (left, middle): (i32, i32), wide: i32) {
        let area = (left, middle - 17, wide, 34);
        let act = Act::Open(menu);
        self.canvas.rounded(area, 9, theme::well());
        self.canvas.ring(area, 9, 1, theme::line());
        if self.hover.as_ref() == Some(&act) {
            self.canvas.rounded(area, 9, soft());
        }
        self.write(value, left + 13, middle + 5, left + wide - 32, text());
        let (cx, cy) = ((left + wide - 17) as f32, (middle - 2) as f32);
        self.canvas.line((cx - 4.0, cy), (cx, cy + 4.0), dim());
        self.canvas.line((cx, cy + 4.0), (cx + 4.0, cy), dim());
        self.hit(area, act);
    }

    fn picture(&mut self, key: &'static str, name: &str, (left, middle): (i32, i32), wide: i32) {
        let shown = if name.is_empty() { "No picture" } else { name };
        // The buttons keep to the end; the name gives them the room.
        let short = 370 - wide;
        self.write(shown, left, middle + 5, left + 172 - short, dim());
        let choose = if name.is_empty() { 282 } else { 180 } - short;
        self.button(
            (left + choose, middle - 16, 88, 32),
            "Choose…",
            Act::PickFile(key),
            false,
        );
        if !name.is_empty() {
            let remove = Act::Choose(key, String::new());
            let at = left + 276 - short;
            self.button((at, middle - 16, 94, 32), "Remove", remove, false);
        }
    }

    fn setting_slider(
        &mut self,
        setting: &'static Setting,
        value: &str,
        (left, middle): (i32, i32),
        control_width: i32,
    ) {
        let largest = if std::ptr::eq(setting, &settings::SCALE) {
            self.max_scale
        } else {
            setting.max
        };
        let shown = self.value(setting).min(largest);
        let fraction =
            shown.saturating_sub(setting.min) as f32 / (largest - setting.min).max(1) as f32;
        let knob = Knob::Setting(index_of(setting));
        let track = CONTROL.min(control_width - self.width(value) - 16);
        let start = left + control_width - track;
        self.write_end(value, start - 16, middle + 5, dim());
        self.slider(knob, fraction, (start, middle, track), true);
    }

    fn level(
        &mut self,
        target: Target,
        level: Level,
        (left, middle): (i32, i32),
        control_width: i32,
    ) {
        let act = Act::Mute(target);
        let mute = (left, middle - 17, 34, 34);
        self.canvas
            .button(mute, 9, self.hover.as_ref() == Some(&act));
        let icon = match (target, level.muted) {
            (Target::Microphone, _) => "mic",
            (_, true) => "mute",
            (_, false) => "volume",
        };
        let color = if level.muted { dim() } else { text() };
        self.canvas.glyph(icon, (left + 8, middle - 9), 18, color);
        self.hit(mute, act);
        let value = if level.muted {
            "Muted".to_string()
        } else {
            format!("{}%", level.volume)
        };
        let track = CONTROL.min(control_width - 104);
        let start = left + control_width - track;
        self.write_end(&value, start - 16, middle + 5, dim());
        self.slider(
            Knob::Level(target),
            level.volume as f32 / 100.0,
            (start, middle, track),
            !level.muted,
        );
    }

    fn field(
        &mut self,
        value: &Input,
        placeholder: &str,
        (field, submit): (Field, Option<(&str, Act)>),
        (left, middle): (i32, i32),
        wide: i32,
    ) {
        // The button beside it takes 96.
        let long = 264.min(wide - 96);
        let area = (left, middle - 17, long, 34);
        let style = Style {
            secret: field == Field::Password,
            search: false,
            focused: self.focus == Some(field),
        };
        value.paint(&mut self.canvas, self.font, area, placeholder, style);
        self.hit(area, Act::Focus(field));
        if let Some(submit) = submit {
            let (label, act) = submit;
            self.button((left + long + 8, middle - 16, 88, 32), label, act, false);
        }
    }

    fn accents(
        &mut self,
        accent_setting: &'static Setting,
        hue: &'static Setting,
        (left, middle): (i32, i32),
    ) {
        let mut order: Vec<usize> = (0..accent_setting.options.len()).collect();
        // The accent of the default look comes first.
        order.sort_by_key(|&option| option != settings::WHITE_ACCENT);
        for (place, option) in order.into_iter().enumerate() {
            let at = left + place as i32 * SWATCH;
            let act = Act::Set(index_of(accent_setting), option);
            let around = |by: i32| (at + 2 - by, middle - 12 - by, 24 + by * 2, 24 + by * 2);
            if self.value(accent_setting) == option {
                self.canvas.rounded(around(4), 16, text());
                self.canvas.rounded(around(2), 14, theme::raised());
            } else if self.hover.as_ref() == Some(&act) {
                self.canvas.rounded(around(4), 16, soft());
            }
            let swatch = theme::accent_of(option, self.value(hue) as i32);
            self.canvas.rounded(around(0), 12, swatch);
            self.hit(around(2), act);
        }
    }

    fn wallpaper_cards(&mut self, chosen: &'static Setting, (x, y): (i32, i32), width: i32) -> i32 {
        let count = chosen.options.len() as i32;
        let each = ((width - 14 * (count - 1)) / count).min(220);
        let tall = each * 9 / 16;
        for option in 0..count {
            let at = x + option * (each + 14);
            let act = Act::Set(index_of(chosen), option as usize);
            let frame = (at - 3, y + 49, each + 6, tall + 6);
            if self.value(chosen) == option as usize {
                self.canvas.rounded(frame, 13, accent());
            } else if self.hover.as_ref() == Some(&act) {
                self.canvas.rounded(frame, 13, dim());
            }
            if self.canvas.shows(y + 52, tall) {
                let preview =
                    theme::remembered(format!("wallpaper-{option}-{each}x{tall}"), || {
                        wallpaper::draw(each, tall, option as usize, settings::beacon())
                    });
                self.canvas.blit(&preview, (at, y + 52), 10);
            }
            self.hit((at, y + 52, each, tall), act);
        }
        tall + 70
    }

    fn keyboard(&mut self, keys: &[Vec<String>], (x, y): (i32, i32), width: i32) -> i32 {
        let unit = (width / 14).min(44);
        for (line, symbols) in keys.iter().enumerate() {
            let offset = [0, unit * 3 / 2, unit * 7 / 4, unit][line.min(3)];
            for (column, symbol) in symbols.iter().enumerate() {
                let area = (
                    x + offset + column as i32 * unit,
                    y + 40 + line as i32 * unit,
                    unit - 4,
                    unit - 4,
                );
                self.canvas.rounded(area, 7, soft());
                let label_x = area.0 + (area.2 - self.width(symbol)) / 2;
                self.write(
                    symbol,
                    label_x,
                    area.1 + area.3 / 2 + 5,
                    area.0 + area.2,
                    text(),
                );
            }
        }
        40 + unit * 4 + 12
    }

    pub(super) fn shortcut(
        &mut self,
        (keys, recording, act, extra): (Vec<String>, bool, Act, Option<(&str, Act)>),
        title: &str,
        (x, y, width): (i32, i32, i32),
    ) {
        let right = x + width;
        let widths: Vec<i32> = keys
            .iter()
            .map(|key| (self.width(key) + 22).max(34))
            .collect();
        let prompt = "Press the keys";
        let total = if recording {
            self.width(prompt) + 28
        } else {
            widths.iter().sum::<i32>() + 6 * (keys.len() as i32 - 1).max(0)
        };
        let left = right - total;
        let area = (left - 8, y + 5, total + 16, 36);
        self.write(title, x, y + 28, area.0 - 130, text());
        if recording {
            self.canvas.rounded(area, 9, theme::fill());
            self.write(prompt, left + 14, y + 28, right, on_accent());
        } else {
            if self.hover.as_ref() == Some(&act) {
                self.canvas.rounded(area, 10, soft());
            }
            let mut at = left;
            for (key, key_width) in keys.iter().zip(widths) {
                self.canvas.button((at, y + 10, key_width, 27), 7, false);
                self.write(
                    key,
                    at + (key_width - self.width(key)) / 2,
                    y + 29,
                    at + key_width,
                    text(),
                );
                at += key_width + 6;
            }
        }
        self.hit(area, act);
        if let Some((label, act)) = extra
            && !recording
        {
            let wide = (self.width(i18n::tr(label)) + 24).max(62);
            self.button((area.0 - wide - 8, y + 8, wide, 30), label, act, false);
        }
    }

    pub(super) fn theme_cards(&mut self, x: i32, y: i32, width: i32) -> i32 {
        const GAP: i32 = 14;
        let columns = ((width + GAP) / 194).clamp(2, 4);
        let each = ((width - GAP * (columns - 1)) / columns).min(224);
        let tall = (each - 12) * 9 / 16;
        let card = tall + 42;
        let cards = themes::contents();
        let current = themes::current(&cards);
        for (index, (name, content, own)) in cards.iter().enumerate() {
            let (column, line) = (index as i32 % columns, index as i32 / columns);
            let (left, top) = (x + column * (each + GAP), y + 6 + line * (card + GAP));
            let act = Act::ApplyTheme(index);
            let frame = (left - 3, top - 3, each + 6, card + 6);
            if current == Some(index) {
                self.canvas.rounded(frame, 15, accent());
            } else if self.hover.as_ref() == Some(&act) {
                self.canvas.rounded(frame, 15, theme::groove());
            }
            self.canvas.card((left, top, each, card), 12);
            self.hit((left, top, each, card), act);
            self.theme_preview(content, (left + 6, top + 6, each - 12, tall));
            let room = each - 16;
            let start = left + 8 + (room - self.width(name)).max(0) / 2;
            self.write(name, start, top + tall + 29, left + each - 8, text());
            if *own {
                let delete = Act::DeleteTheme(index - themes::BUILTIN.len());
                let slot = index - themes::BUILTIN.len();
                let glow = if self.trash.0 == slot {
                    self.trash.1
                } else {
                    0.0
                };
                self.trash_button((left + each - 40, top + 18, 28, 28), glow, delete);
            }
        }
        let lines = (cards.len() as i32 + columns - 1) / columns;
        lines * (card + GAP) + 10
    }

    pub(super) fn theme_preview(&mut self, content: &str, (x, y, width, height): Area) {
        if !self.canvas.shows(y, height) {
            return;
        }
        let look = themes::look(content);
        let drawn = wallpaper::drawn(look.wallpaper, look.beacon);
        let thumbnails = self.thumbnails;
        let ready = |path: &str| thumbnails.get(path).filter(|pixels| !pixels.is_empty());
        let chosen = ready(&look.picture);
        let picture = chosen.or_else(|| ready(&drawn));
        // What the preview is made of: it is painted again only when this changes.
        let key = format!(
            "theme-{content}-{width}x{height}-{}-{}-{}",
            chosen.is_some(),
            picture.is_some(),
            settings::light()
        );
        let preview = theme::remembered(key, || {
            let mut preview = Canvas::new(width, height);
            preview.rounded((0, 0, width, height), 0, theme::INK);
            if let Some(pixels) = picture {
                preview.image(pixels, wallpaper::THUMBNAIL, (0, 0, width, height));
            }
            let accent = theme::accent_of(look.accent, look.hue);
            let (surface, side, ink) = if look.beacon {
                if look.light {
                    (
                        [255, 255, 255, 255],
                        [242, 242, 242, 255],
                        [26, 26, 26, 150],
                    )
                } else {
                    ([0, 0, 0, 255], [10, 10, 10, 255], [217, 217, 217, 140])
                }
            } else if look.light {
                (
                    [238, 242, 243, 244],
                    [220, 229, 232, 255],
                    [20, 34, 46, 150],
                )
            } else {
                ([11, 16, 21, 244], [19, 26, 33, 255], [232, 238, 242, 140])
            };

            preview.rounded((0, 0, width, 10), 0, surface);
            preview.rounded((5, 2, 6, 6), 3, accent);
            preview.rounded((width / 2 - 12, 4, 24, 3), 1, ink);
            for dot in 0..3 {
                preview.rounded((width - 10 - dot * 8, 3, 4, 4), 2, ink);
            }

            let (left, top) = (width / 5, 20);
            let (wide, tall) = (width * 3 / 5, height - 48);
            preview.rounded((left - 2, top + 1, wide + 4, tall + 3), 9, [0, 0, 20, 70]);
            preview.rounded((left, top, wide, tall), 7, surface);
            for (dot, color) in [accent, ink, ink].into_iter().enumerate() {
                preview.rounded((left + wide - 10 - dot as i32 * 8, top + 4, 5, 5), 2, color);
            }
            preview.rounded((left + 8, top + 5, 30, 3), 1, ink);
            let body = top + 13;
            preview.rounded((left + 4, body, wide / 4, tall - 17), 4, side);
            preview.rounded((left + 7, body + 4, wide / 4 - 6, 6), 3, accent);
            for line in 0..2 {
                preview.rounded((left + 9, body + 15 + line * 8, wide / 4 - 12, 3), 1, ink);
            }
            let start = left + wide / 4 + 12;
            let span = wide - wide / 4 - 20;
            for (line, share) in [100, 80, 90].into_iter().enumerate() {
                let at = body + 5 + line as i32 * 9;
                preview.rounded((start, at, span * share / 100, 3), 1, ink);
            }
            preview.rounded((left + wide - 34, top + tall - 14, 28, 9), 4, accent);

            let dock = width / 2 - 33;
            preview.rounded((dock, height - 21, 66, 17), 7, surface);
            for (icon, color) in [accent, theme::accent_of(2, 0), theme::accent_of(3, 0), ink]
                .into_iter()
                .enumerate()
            {
                preview.rounded((dock + 6 + icon as i32 * 15, height - 18, 11, 11), 3, color);
            }
            preview
        });
        self.canvas.blit(&preview, (x, y), 8);
    }

    /// Size of a row of choices and where each sits in it: one line as wide
    /// as their names, or a grid when they do not fit.
    pub(super) fn segments(&self, setting: &Setting, width: i32) -> Choices {
        let widths: Vec<i32> = offered(setting)
            .iter()
            .map(|(_, name)| theme::text_width(self.bold.or(self.font), name) + 30)
            .collect();
        let total: i32 = widths.iter().sum::<i32>() + 6;
        if total <= width {
            let mut at = 3;
            let areas = widths
                .iter()
                .map(|wide| {
                    at += wide;
                    (at - wide, 3, *wide)
                })
                .collect();
            return ((total, 34), areas);
        }
        let span = widths.iter().copied().max().unwrap_or(60);
        let count = widths.len().max(1) as i32;
        let columns = ((width - 6) / span).clamp(1, count);
        let lines = (count + columns - 1) / columns;
        let areas = (0..count)
            .map(|at| (3 + at % columns * span, 3 + at / columns * 30, span))
            .collect();
        ((span * columns + 6, lines * 30 + 4), areas)
    }
}

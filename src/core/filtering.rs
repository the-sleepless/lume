//! Applies the filters of an application to the pictures that are compared:
//! what is ignored is made to look as in the last picture, and what is watched
//! for is looked for where the picture changed.

use image::{GrayImage, imageops};

use crate::{
    core::changes::{Area, Gray},
    services::filters::{Filter, Rule},
};

/// The difference that makes a pixel another one.
const LEAST: u8 = 24;
/// Pixels that have to differ before something is looked for.
const FEW: usize = 6;
/// Of the pixels of a cut picture, one in so many may differ and it is found.
const ODD: usize = 5;
/// The same for what stands out from its background, or a cut with much of it
/// would be found anywhere that is as plain.
const ODD_DETAIL: usize = 4;

/// The filters of a view, ready for its pictures.
#[derive(Clone, Default)]
pub struct Sieve {
    areas: Vec<Area>,
    ignored: Vec<GrayImage>,
    watched: Vec<GrayImage>,
}

impl Sieve {
    /// `scale` is pixels of the compared picture for each logical one, and
    /// `from` the corner of the picture inside the window.
    pub fn new<'a>(
        filters: impl Iterator<Item = &'a Filter>,
        scale: f64,
        from: (i32, i32),
    ) -> Self {
        let mut sieve = Self::default();
        for filter in filters {
            match &filter.rule {
                Rule::Area([x, y, width, height]) => {
                    let place = |side: i32| (f64::from(side) * scale).round().max(0.0) as usize;
                    let (left, top) = (place(x - from.0), place(y - from.1));
                    let right = place(x - from.0 + width);
                    let bottom = place(y - from.1 + height);
                    if right > left && bottom > top && !filter.watch {
                        sieve.areas.push([left, top, right - left, bottom - top]);
                    }
                }
                Rule::Picture(picture) => {
                    let side = |side: u32| (f64::from(side) * scale).round().max(1.0) as u32;
                    let scaled = imageops::resize(
                        picture.as_ref(),
                        side(picture.width()),
                        side(picture.height()),
                        imageops::FilterType::Triangle,
                    );
                    match filter.watch {
                        true => sieve.watched.push(scaled),
                        false => sieve.ignored.push(scaled),
                    }
                }
            }
        }
        sieve
    }

    /// Whether pictures wait for something, instead of any change.
    pub fn watches(&self) -> bool {
        !self.watched.is_empty()
    }

    /// Makes what is ignored look as it did in `told`.
    pub fn cover(&self, told: &Gray, now: &mut Gray) {
        if (told.width, told.height) != (now.width, now.height) {
            return;
        }
        for area in &self.areas {
            paste(told, now, *area);
        }
        for picture in &self.ignored {
            let Some(changed) = changed(told, now) else {
                return;
            };
            let size = [picture.width() as usize, picture.height() as usize];
            let mut found = find(told, picture, changed);
            found.extend(find(now, picture, changed));
            for [x, y] in found {
                paste(told, now, [x, y, size[0], size[1]]);
            }
        }
    }

    /// Where something that is watched for is, that was not there in `told`.
    pub fn appeared(&self, told: &Gray, now: &Gray) -> Option<Vec<Area>> {
        if (told.width, told.height) != (now.width, now.height) {
            return None;
        }
        let changed = changed(told, now)?;
        let mut places = Vec::new();
        for picture in &self.watched {
            if find(told, picture, changed).is_empty()
                && let Some(&[x, y]) = find(now, picture, changed).first()
            {
                places.push([x, y, picture.width() as usize, picture.height() as usize]);
            }
        }
        (!places.is_empty()).then_some(places)
    }
}

fn paste(from: &Gray, on: &mut Gray, [x, y, width, height]: Area) {
    let right = (x + width).min(on.width);
    for row in y..(y + height).min(on.height) {
        if x < right {
            let span = row * on.width + x..row * on.width + right;
            on.pixels[span.clone()].copy_from_slice(&from.pixels[span]);
        }
    }
}

/// The place that holds all that differs.
fn changed(a: &Gray, b: &Gray) -> Option<Area> {
    let (mut left, mut top, mut right, mut bottom, mut count) = (usize::MAX, usize::MAX, 0, 0, 0);
    for y in 0..a.height {
        for x in 0..a.width {
            let at = y * a.width + x;
            if a.pixels[at].abs_diff(b.pixels[at]) > LEAST {
                (left, top) = (left.min(x), top.min(y));
                (right, bottom) = (right.max(x + 1), bottom.max(y + 1));
                count += 1;
            }
        }
    }
    (count >= FEW).then(|| [left, top, right - left, bottom - top])
}

/// The corners where a cut picture is, among those that would touch the place
/// that changed.
fn find(picture: &Gray, cut: &GrayImage, [x, y, width, height]: Area) -> Vec<[usize; 2]> {
    let (wide, high) = (cut.width() as usize, cut.height() as usize);
    if wide > picture.width || high > picture.height {
        return Vec::new();
    }
    let cut = cut.as_raw();
    let mut shades = cut.clone();
    let middle = shades.len() / 2;
    let background = *shades.select_nth_unstable(middle).1;
    let details: Vec<(usize, usize)> = (0..cut.len())
        .filter(|at| cut[*at].abs_diff(background) > LEAST)
        .map(|at| (at % wide, at / wide))
        .collect();
    let differs = |left: usize, top: usize, across: usize, down: usize| {
        let at = (top + down) * picture.width + left + across;
        picture.pixels[at].abs_diff(cut[down * wide + across]) > LEAST
    };
    // A few places spread over it, to leave most corners at once.
    let samples: Vec<(usize, usize)> = (0..16)
        .map(|index| {
            (
                (index % 4 * 2 + 1) * wide / 8,
                (index / 4 * 2 + 1) * high / 8,
            )
        })
        .collect();
    let mut found: Vec<[usize; 2]> = Vec::new();
    for top in y.saturating_sub(high - 1)..(y + height).min(picture.height - high + 1) {
        for left in x.saturating_sub(wide - 1)..(x + width).min(picture.width - wide + 1) {
            let odd = samples
                .iter()
                .filter(|(across, down)| differs(left, top, *across, *down))
                .count();
            if odd > 6 {
                continue;
            }
            let mut left_over = wide * high / ODD;
            let fits = (0..high).all(|down| {
                let odd = (0..wide)
                    .filter(|across| differs(left, top, *across, down))
                    .count();
                let fits = odd <= left_over;
                left_over = left_over.saturating_sub(odd);
                fits
            });
            let detailed = || {
                let odd = details
                    .iter()
                    .filter(|(across, down)| differs(left, top, *across, *down));
                odd.take(details.len() / ODD_DETAIL + 1).count() <= details.len() / ODD_DETAIL
            };
            if fits && detailed() {
                found.push([left, top]);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(watch: bool, rule: Rule) -> Filter {
        Filter {
            id: 1,
            app: "game".into(),
            watch,
            rule,
        }
    }

    fn blank() -> Gray {
        Gray {
            width: 160,
            height: 96,
            pixels: vec![30; 160 * 96],
        }
    }

    /// A small figure with details.
    fn shade(x: usize, y: usize) -> u8 {
        if (x / 3 + y / 4) % 2 == 0 { 220 } else { 90 }
    }

    fn figure(on: &mut Gray, left: usize, top: usize) {
        for y in 0..20 {
            for x in 0..16 {
                on.pixels[(top + y) * on.width + left + x] = shade(x, y);
            }
        }
    }

    fn cut() -> Rule {
        let picture =
            GrayImage::from_fn(16, 20, |x, y| image::Luma([shade(x as usize, y as usize)]));
        Rule::Picture(std::sync::Arc::new(picture))
    }

    #[test]
    fn a_cut_picture_that_moves_is_ignored() {
        let (mut told, mut now) = (blank(), blank());
        figure(&mut told, 20, 30);
        figure(&mut now, 90, 50);
        let filters = [filter(false, cut())];
        Sieve::new(filters.iter(), 1.0, (0, 0)).cover(&told, &mut now);
        assert!(now.pixels == told.pixels);
        // Something else still shows.
        now.pixels[5 * 160..5 * 160 + 40].fill(250);
        Sieve::new(filters.iter(), 1.0, (0, 0)).cover(&told, &mut now);
        assert!(now.pixels != told.pixels);
    }

    #[test]
    fn a_watched_picture_is_told_when_it_appears() {
        let (told, mut now) = (blank(), blank());
        let filters = [filter(true, cut())];
        let sieve = Sieve::new(filters.iter(), 1.0, (0, 0));
        assert!(sieve.watches());
        now.pixels[..200].fill(250);
        assert!(sieve.appeared(&told, &now).is_none());
        figure(&mut now, 40, 40);
        let places = sieve.appeared(&told, &now).unwrap();
        assert!(places[0][0].abs_diff(40) <= 2 && places[0][1].abs_diff(40) <= 2);
        assert!(sieve.appeared(&now, &now).is_none());
    }

    #[test]
    fn a_cut_with_much_background_is_not_found_in_the_background() {
        // Only the top fifth of the cut has something.
        let picture = GrayImage::from_fn(40, 50, |x, y| {
            image::Luma([if y < 10 && x % 6 < 3 { 220 } else { 30 }])
        });
        let found = find(&blank(), &picture, [0, 0, 160, 96]);
        assert!(found.is_empty());
    }

    #[test]
    fn an_area_is_ignored_at_the_scale_of_the_picture() {
        let (told, mut now) = (blank(), blank());
        now.pixels[20 * 160 + 30] = 250;
        let filters = [filter(false, Rule::Area([50, 30, 30, 30]))];
        Sieve::new(filters.iter(), 0.5, (0, 0)).cover(&told, &mut now);
        assert!(now.pixels == told.pixels);
    }
}

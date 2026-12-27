use std::collections::HashMap;

/// Where the moving parts of controls are on their way to where they belong.
/// Surfaces are repainted while `stamp` changes.
#[derive(Default)]
pub struct Slides {
    values: HashMap<String, (f32, f32)>,
    pub stamp: u64,
}

impl Slides {
    /// The current value of `key`, which starts where it is first asked to be.
    pub fn at(&mut self, key: &str, target: f32) -> f32 {
        let value = self
            .values
            .entry(key.to_string())
            .or_insert((target, target));
        value.1 = target;
        value.0
    }

    pub fn advance(&mut self, step: f32) -> bool {
        let mut moved = false;
        for (current, target) in self.values.values_mut() {
            if current != target {
                *current += (*target - *current) * step;
                if (*target - *current).abs() < 0.01 {
                    *current = *target;
                }
                moved = true;
            }
        }
        self.stamp += u64::from(moved);
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_reached_over_some_frames() {
        let mut slides = Slides::default();
        assert_eq!(slides.at("a", 0.0), 0.0);
        assert_eq!(slides.at("a", 1.0), 0.0);
        assert!(slides.advance(0.5));
        assert_eq!(slides.at("a", 1.0), 0.5);
        while slides.advance(0.5) {}
        assert_eq!(slides.at("a", 1.0), 1.0);
    }
}

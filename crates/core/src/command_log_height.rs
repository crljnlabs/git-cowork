//! CommandLogHeight.swift: how tall the command log drawer is. It keeps the
//! height it was dragged to, unless the panels above it would get shorter
//! than their minimum: then the log gives up room, down to its own minimum.
//! Like the sidebar's width, the saved height itself stays, so it comes back
//! in a taller window.

/// The log's header and about two commands.
pub const MINIMUM: f32 = 100.;
pub const IDEAL: f32 = 200.;
/// What the panels above keep at least: their header and a few rows.
pub const PANELS_MINIMUM: f32 = 240.;

/// The height to show where panels, the line between them and the log
/// together have `available` pixels.
pub fn fitted(saved: f32, available: f32) -> f32 {
    saved.max(MINIMUM).min(range(available).1)
}

/// How far the line may be dragged now (lowest, highest).
pub fn range(available: f32) -> (f32, f32) {
    (MINIMUM, MINIMUM.max(available - PANELS_MINIMUM - 1.))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_saved_height() {
        assert_eq!(fitted(200., 800.), 200.);
        assert_eq!(fitted(350., 800.), 350.);
    }

    #[test]
    fn stays_above_its_minimum() {
        assert_eq!(fitted(20., 800.), 100.);
        assert_eq!(fitted(-5., 800.), 100.);
    }

    #[test]
    fn leaves_the_panels_their_minimum() {
        // 800 - 240 for the panels - 1 for the line.
        assert_eq!(fitted(700., 800.), 559.);
        assert_eq!(range(800.), (100., 559.));
    }

    #[test]
    fn a_short_window_still_shows_the_minimum() {
        assert_eq!(fitted(300., 200.), 100.);
        assert_eq!(range(200.), (100., 100.));
        assert_eq!(range(0.), (100., 100.));
    }
}

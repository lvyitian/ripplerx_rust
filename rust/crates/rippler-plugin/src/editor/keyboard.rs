//! The on-screen MIDI keyboard.
//!
//! Port of the `juce::MidiKeyboardComponent` of the JUCE editor, which is
//! bound to the processor's `juce::MidiKeyboardState`. The state is shared
//! with the plugin, so the notes the keyboard plays never leave the plugin.
//!
//! The keyboard is drawn in a band at the bottom of the editor, the way it
//! is in the JUCE editor, and it plays the notes from 24 to 100.

use egui::{Pos2, Rect, vec2};

/// The lowest note the keyboard plays.
pub(crate) const LOWEST_NOTE: u8 = 24;

/// The highest note the keyboard plays.
pub(crate) const HIGHEST_NOTE: u8 = 100;

/// The height of the keyboard's band, in points.
pub(crate) const HEIGHT: f32 = 60.0;

/// The margin on the left and the right of the keyboard's band.
pub(crate) const MARGIN: f32 = 10.0;

/// The velocity the keyboard plays at.
pub(crate) const VELOCITY: f32 = 1.0;

/// The width of a black key, as a fraction of a white key's width.
const BLACK_WIDTH: f32 = 0.6;

/// The height of a black key, as a fraction of the band's height.
const BLACK_HEIGHT: f32 = 0.6;

/// Whether the note is a black key.
///
/// The black keys are the notes a semitone above the white ones: the C
/// sharp, the D sharp, the F sharp, the G sharp and the A sharp.
const fn is_black(note: u8) -> bool {
    matches!(note % 12, 1 | 3 | 6 | 8 | 10)
}

/// The number of white keys of the keyboard.
const WHITE_KEYS: usize = count_white_keys();

/// Counts the white keys of the keyboard.
const fn count_white_keys() -> usize {
    let mut count = 0;
    let mut note = LOWEST_NOTE;
    while note <= HIGHEST_NOTE {
        if !is_black(note) {
            count += 1;
        }
        note += 1;
    }
    count
}

/// The band the keyboard is drawn in.
///
/// The band is at the bottom of the editor, with a margin on the left and
/// the right, the way the JUCE editor puts the keyboard there.
pub(crate) fn band(editor: Rect) -> Rect {
    Rect::from_min_size(
        Pos2::new(editor.left() + MARGIN, editor.bottom() - HEIGHT),
        vec2(editor.width() - 2.0 * MARGIN, HEIGHT),
    )
}

/// The width of a white key.
fn white_width(area: Rect) -> f32 {
    area.width() / WHITE_KEYS as f32
}

/// The number of white keys below the note.
fn white_keys_below(note: u8) -> usize {
    (LOWEST_NOTE..note).filter(|key| !is_black(*key)).count()
}

/// The note of the white key at the index.
fn white_note(index: usize) -> u8 {
    let mut note = LOWEST_NOTE;
    for _ in 0..index {
        note += 1;
        while is_black(note) {
            note += 1;
        }
    }
    note
}

/// The rectangle of a white key.
fn white_rect(note: u8, area: Rect) -> Rect {
    let width = white_width(area);
    Rect::from_min_size(
        Pos2::new(
            area.left() + white_keys_below(note) as f32 * width,
            area.top(),
        ),
        vec2(width, area.height()),
    )
}

/// The rectangle of a black key.
///
/// The black key sits on the boundary between the two white keys around it.
fn black_rect(note: u8, area: Rect) -> Rect {
    let width = white_width(area);
    let centre = area.left() + white_keys_below(note) as f32 * width;
    Rect::from_min_size(
        Pos2::new(centre - width * BLACK_WIDTH / 2.0, area.top()),
        vec2(width * BLACK_WIDTH, area.height() * BLACK_HEIGHT),
    )
}

/// The note at a horizontal position, if there is one.
///
/// The black keys are on top of the white ones, so they win where they
/// overlap.
///
/// The band's left edge is inside it and its right edge is not, the way
/// egui's `Rect::contains` works.
fn note_at_x(x: f32, area: Rect) -> Option<u8> {
    let local = x - area.left();
    if local < 0.0 || local >= area.width() {
        return None;
    }

    let width = white_width(area);
    for note in LOWEST_NOTE..=HIGHEST_NOTE {
        if !is_black(note) {
            continue;
        }
        let centre = white_keys_below(note) as f32 * width;
        if (local - centre).abs() < width * BLACK_WIDTH / 2.0 {
            return Some(note);
        }
    }

    let index = (local / width) as usize;
    if index >= WHITE_KEYS {
        return None;
    }
    Some(white_note(index))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The editor the keyboard is drawn in.
    ///
    /// `Rect::from_min_size` is not a `const fn`, so this is a function.
    fn editor_rect() -> Rect {
        Rect::from_min_size(Pos2::ZERO, vec2(650.0, 485.0))
    }

    /// The band the keyboard is drawn in.
    fn test_band() -> Rect {
        band(editor_rect())
    }

    /// The middle of a white key.
    fn white_centre(note: u8) -> f32 {
        let band = test_band();
        white_rect(note, band).center().x
    }

    /// The middle of a black key.
    fn black_centre(note: u8) -> f32 {
        let band = test_band();
        black_rect(note, band).center().x
    }

    #[test]
    fn the_range_is_the_one_of_the_juce_build() {
        assert_eq!(LOWEST_NOTE, 24);
        assert_eq!(HIGHEST_NOTE, 100);
    }

    #[test]
    fn the_band_is_the_one_of_the_juce_build() {
        let band = test_band();

        assert_eq!(band.left(), 10.0);
        assert_eq!(band.right(), 640.0);
        assert_eq!(band.top(), 425.0);
        assert_eq!(band.bottom(), 485.0);
    }

    #[test]
    fn there_are_forty_five_white_keys() {
        assert_eq!(WHITE_KEYS, 45);
    }

    #[test]
    fn the_sharp_keys_are_the_black_ones() {
        assert!(is_black(25), "C sharp is a black key");
        assert!(is_black(27), "D sharp is a black key");
        assert!(is_black(30), "F sharp is a black key");
        assert!(is_black(32), "G sharp is a black key");
        assert!(is_black(34), "A sharp is a black key");

        assert!(!is_black(24), "C is a white key");
        assert!(!is_black(26), "D is a white key");
        assert!(!is_black(28), "E is a white key");
        assert!(!is_black(29), "F is a white key");
        assert!(!is_black(31), "G is a white key");
        assert!(!is_black(33), "A is a white key");
        assert!(!is_black(35), "B is a white key");
    }

    #[test]
    fn the_first_white_key_is_the_lowest_note() {
        assert_eq!(white_note(0), LOWEST_NOTE);
    }

    #[test]
    fn the_last_white_key_is_the_highest_note() {
        assert_eq!(white_note(WHITE_KEYS - 1), HIGHEST_NOTE);
    }

    #[test]
    fn a_black_key_sits_on_the_boundary_of_two_white_keys() {
        // The C sharp sits between the C and the D.
        assert_eq!(white_centre(24), 17.0);
        assert_eq!(white_centre(26), 31.0);
        assert_eq!(black_centre(25), 24.0);
    }

    #[test]
    fn the_note_at_a_position_is_the_white_key_that_is_there() {
        let band = test_band();

        assert_eq!(note_at_x(white_centre(24), band), Some(24));
        assert_eq!(note_at_x(white_centre(60), band), Some(60));
        assert_eq!(note_at_x(white_centre(100), band), Some(100));
    }

    #[test]
    fn the_note_at_a_position_is_the_black_key_that_is_there() {
        let band = test_band();

        assert_eq!(note_at_x(black_centre(25), band), Some(25));
        assert_eq!(note_at_x(black_centre(61), band), Some(61));
    }

    #[test]
    fn a_black_key_takes_precedence_over_the_white_key_under_it() {
        let band = test_band();

        // The black key is in front of the white key under it, so the note
        // at the middle of the black key is the black one.
        assert_eq!(note_at_x(black_centre(25), band), Some(25));

        // Inside the black key, but away from its middle, it is still the
        // black key.
        assert_eq!(note_at_x(black_centre(25) - 4.0, band), Some(25));
        assert_eq!(note_at_x(black_centre(25) + 4.0, band), Some(25));

        // Just outside the black key, the white keys are there again.
        assert_eq!(note_at_x(black_centre(25) - 5.0, band), Some(24));
        assert_eq!(note_at_x(black_centre(25) + 5.0, band), Some(26));
    }

    #[test]
    fn there_is_no_note_outside_the_band() {
        let band = test_band();

        assert_eq!(note_at_x(band.left() - 1.0, band), None);
        assert_eq!(note_at_x(band.right(), band), None);
    }

    #[test]
    fn every_note_of_the_keyboard_can_be_played() {
        let band = test_band();

        for note in LOWEST_NOTE..=HIGHEST_NOTE {
            let centre = if is_black(note) {
                black_centre(note)
            } else {
                white_centre(note)
            };

            assert_eq!(
                note_at_x(centre, band),
                Some(note),
                "the note {} cannot be played",
                note
            );
        }
    }
}

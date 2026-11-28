//! The on-screen MIDI keyboard.
//!
//! Port of the `juce::MidiKeyboardComponent` of the JUCE editor, which is
//! bound to the processor's `juce::MidiKeyboardState`. The state is shared
//! with the plugin, so the notes the keyboard plays never leave the plugin.
//!
//! The keyboard is drawn in a band at the bottom of the editor, the way it
//! is in the JUCE editor, and it plays the notes from 24 to 100.

use std::sync::Arc;

use egui::{Color32, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, vec2};

use crate::editor::theme::Theme;
use crate::keyboard::{KeyboardEvent, KeyboardState};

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

/// The colour of a white key.
const WHITE: Color32 = Color32::from_rgb(0xff, 0xff, 0xff);

/// The colour of a black key.
const BLACK: Color32 = Color32::from_rgb(0x00, 0x00, 0x00);

/// The outline of a white key.
const WHITE_OUTLINE: Color32 = Color32::from_rgb(0x00, 0x00, 0x00);

/// The outline of a black key.
const BLACK_OUTLINE: Color32 = Color32::from_rgb(0xff, 0xff, 0xff);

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

/// The on-screen keyboard.
///
/// The keyboard plays the notes the pointer is on and hands them to the
/// plugin through the shared state.
pub(crate) struct Keyboard {
    /// The state the notes are pushed into.
    state: Arc<KeyboardState>,
    /// The notes that are held down.
    held: Vec<u8>,
}

impl Keyboard {
    /// Builds a keyboard.
    pub(crate) fn new(state: Arc<KeyboardState>) -> Self {
        Self {
            state,
            held: Vec::new(),
        }
    }

    /// Draws the keyboard and plays the notes the pointer is on.
    pub(crate) fn draw(&mut self, ui: &mut Ui, area: Rect, theme: &Theme) {
        // The keyboard is a widget of its own, so that a click on it does
        // not reach the host's window.
        let _ = ui.interact(
            area,
            ui.scope_id().with("keyboard"),
            Sense::click_and_drag(),
        );

        // Where the pointer is, and whether a button is down.
        let (down, position) = ui
            .ctx()
            .input(|input| (input.pointer.any_down(), input.pointer.hover_pos()));
        let hovered = position.and_then(|pos| note_at_x(pos.x, area));

        self.play(down, hovered);
        self.paint(ui, area, theme, hovered);
    }

    /// Plays the note the pointer is on.
    ///
    /// The note follows the pointer: when it moves to another key, the
    /// note that was playing is released and the new one is played.
    fn play(&mut self, down: bool, hovered: Option<u8>) {
        if !down {
            // The pointer is up, so every note is released.
            for note in std::mem::take(&mut self.held) {
                self.state.push(KeyboardEvent::NoteOff { note });
            }
            return;
        }

        let sounding = self.held.first().copied();
        if sounding == hovered {
            return;
        }

        if let Some(note) = sounding {
            self.release(note);
        }
        if let Some(note) = hovered {
            self.press(note);
        }
    }

    /// Starts a note.
    fn press(&mut self, note: u8) {
        if self.held.contains(&note) {
            return;
        }
        self.held.push(note);
        self.state.push(KeyboardEvent::NoteOn {
            note,
            velocity: VELOCITY,
        });
    }

    /// Stops a note.
    fn release(&mut self, note: u8) {
        if !self.held.contains(&note) {
            return;
        }
        self.held.retain(|held| *held != note);
        self.state.push(KeyboardEvent::NoteOff { note });
    }

    /// Draws the keys.
    fn paint(&mut self, ui: &mut Ui, area: Rect, theme: &Theme, hovered: Option<u8>) {
        let painter = ui.painter();

        // The white keys.
        for index in 0..WHITE_KEYS {
            let note = white_note(index);
            let rect = white_rect(note, area);
            painter.rect_filled(rect, 0.0, self.colour(note, hovered, theme, WHITE));
            painter.rect_stroke(
                rect,
                0.0,
                Stroke::new(1.0, WHITE_OUTLINE),
                StrokeKind::Inside,
            );
        }

        // The black keys, on top of the white ones.
        for note in LOWEST_NOTE..=HIGHEST_NOTE {
            if !is_black(note) {
                continue;
            }
            let rect = black_rect(note, area);
            painter.rect_filled(rect, 0.0, self.colour(note, hovered, theme, BLACK));
            painter.rect_stroke(
                rect,
                0.0,
                Stroke::new(1.0, BLACK_OUTLINE),
                StrokeKind::Inside,
            );
        }
    }

    /// The colour of a key.
    ///
    /// A key that is pressed is the active colour, and a key the pointer is
    /// on is the active colour at half the alpha. The JUCE build overlays
    /// the same two colours on the keys.
    fn colour(&self, note: u8, hovered: Option<u8>, theme: &Theme, base: Color32) -> Color32 {
        if self.held.contains(&note) {
            return theme.active;
        }
        if hovered == Some(note) {
            return Color32::from_rgba_unmultiplied(
                theme.active.r(),
                theme.active.g(),
                theme.active.b(),
                128,
            );
        }
        base
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        // The notes that are held down are released, so that closing the
        // editor cannot leave a voice sounding.
        for note in std::mem::take(&mut self.held) {
            self.state.push(KeyboardEvent::NoteOff { note });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Context;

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

    /// The notes the keyboard played, as the plugin would see them.
    fn played(state: &crate::keyboard::KeyboardState) -> Vec<crate::process::MidiMsg> {
        let mut queue = Vec::new();
        state.drain_into(&mut queue);
        queue
    }

    /// Draws the keyboard once with the given pointer and returns the notes
    /// it played.
    fn draw_with(events: Vec<egui::Event>) -> Vec<crate::process::MidiMsg> {
        let state = Arc::new(crate::keyboard::KeyboardState::new());
        let mut keyboard = Keyboard::new(state.clone());

        let context = Context::default();
        context.set_fonts(egui::FontDefinitions::empty());
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(editor_rect()),
                events,
                ..Default::default()
            },
            |ui| {
                keyboard.draw(ui, test_band(), &Theme::LIGHT);
            },
        );
        output.drop_without_applying_deltas();

        played(&state)
    }

    /// Draws the keyboard twice, once with the first set of events and once
    /// with the second, and returns the notes it played.
    fn draw_with_two(
        first: Vec<egui::Event>,
        second: Vec<egui::Event>,
    ) -> Vec<crate::process::MidiMsg> {
        let state = Arc::new(crate::keyboard::KeyboardState::new());
        let mut keyboard = Keyboard::new(state.clone());

        let context = Context::default();
        context.set_fonts(egui::FontDefinitions::empty());

        for events in [first, second] {
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(editor_rect()),
                    events,
                    ..Default::default()
                },
                |ui| keyboard.draw(ui, test_band(), &Theme::LIGHT),
            );
            output.drop_without_applying_deltas();
        }

        played(&state)
    }

    /// The event of the pointer going down on a key.
    fn press(pos: egui::Pos2) -> Vec<egui::Event> {
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        }]
    }

    /// The event of the pointer coming up.
    fn release(pos: egui::Pos2) -> Vec<egui::Event> {
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        }]
    }

    #[test]
    fn pressing_a_key_plays_a_note() {
        let band = test_band();
        let notes = draw_with(press(band.center()));

        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].kind, crate::process::MidiMsgType::NoteOn);
    }

    #[test]
    fn letting_the_key_go_stops_the_note() {
        let band = test_band();
        let pos = band.center();

        // The key is pressed and then released.
        let notes = draw_with_two(press(pos), release(pos));

        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].kind, crate::process::MidiMsgType::NoteOn);
        assert_eq!(notes[1].kind, crate::process::MidiMsgType::NoteOff);
        assert_eq!(notes[0].note, notes[1].note);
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

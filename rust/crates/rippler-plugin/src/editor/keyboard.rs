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

/// The colour of a key's label.
const LABEL: Color32 = Color32::from_rgb(0x00, 0x00, 0x00);

/// The width of a black key, as a fraction of a white key's width.
const BLACK_WIDTH: f32 = 0.7;

/// The height of a black key, as a fraction of the band's height.
const BLACK_HEIGHT: f32 = 0.7;

/// Where a note sits within its octave, in white key widths.
///
/// The black keys are not centred on the boundary between the two white
/// keys around them: they sit where a real piano puts them, in the groups
/// of two and of three. This is the table the JUCE build uses.
const NOTE_POSITIONS: [f32; 12] = [
    0.0,             // C
    1.0 - 0.7 * 0.6, // C sharp
    1.0,             // D
    2.0 - 0.7 * 0.4, // D sharp
    2.0,             // E
    3.0,             // F
    4.0 - 0.7 * 0.7, // F sharp
    4.0,             // G
    5.0 - 0.7 * 0.5, // G sharp
    5.0,             // A
    6.0 - 0.7 * 0.3, // A sharp
    6.0,             // B
];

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

/// The left edge of the note, in white key widths from the lowest note.
fn note_position(note: u8) -> f32 {
    let octaves = (note - LOWEST_NOTE) / 12;
    octaves as f32 * 7.0 + NOTE_POSITIONS[(note % 12) as usize]
}

/// The rectangle of a key.
///
/// The black keys are only in the top of the band, and they are not
/// centred on the boundary between the two white keys around them.
fn key_rect(note: u8, area: Rect) -> Rect {
    let width = white_width(area);
    let left = area.left() + note_position(note) * width;

    if is_black(note) {
        Rect::from_min_size(
            Pos2::new(left, area.top()),
            vec2(width * BLACK_WIDTH, area.height() * BLACK_HEIGHT),
        )
    } else {
        Rect::from_min_size(Pos2::new(left, area.top()), vec2(width, area.height()))
    }
}

/// The note at a position, if there is one.
///
/// The black keys are only in the top of the band, so the white key under
/// them is played in the lower part of the band. The JUCE build does the
/// same.
fn note_at(pos: Pos2, area: Rect) -> Option<u8> {
    if !area.contains(pos) {
        return None;
    }

    if pos.y < area.top() + area.height() * BLACK_HEIGHT {
        for note in LOWEST_NOTE..=HIGHEST_NOTE {
            if is_black(note) && key_rect(note, area).contains(pos) {
                return Some(note);
            }
        }
    }

    // The white key the position is on.
    let width = white_width(area);
    let index = ((pos.x - area.left()) / width) as usize;
    if index >= WHITE_KEYS {
        return None;
    }
    Some(white_note(index))
}

/// The label of the key, if it has one.
///
/// The JUCE build writes the note's name on the C keys, so that the octaves
/// can be seen. The middle C is the third octave, the way the JUCE build
/// has it.
fn octave_label(note: u8) -> String {
    if note % 12 != 0 {
        return String::new();
    }

    let octave = (note as i32 - LOWEST_NOTE as i32) / 12;
    format!("C{octave}")
}

/// Draws the label of a key.
///
/// The label is drawn at the bottom of the key, the way the JUCE build
/// draws it.
fn label(painter: &egui::Painter, note: u8, rect: Rect) {
    let text = octave_label(note);
    if text.is_empty() {
        return;
    }

    // The JUCE build's label is at most 12 points high, and at most nine
    // tenths of a key's width.
    let height = 12.0_f32.min(rect.width() * 0.9);

    painter.text(
        Pos2::new(rect.center().x, rect.bottom() - 2.0),
        egui::Align2::CENTER_BOTTOM,
        text,
        egui::FontId::proportional(height),
        LABEL,
    );
}

/// The on-screen keyboard.
///
/// The keyboard plays the notes the pointer is on and hands them to the
/// plugin through the shared state.
pub(crate) struct Keyboard {
    /// The state the notes are pushed into.
    state: Arc<KeyboardState>,
    /// The note that is held down, if there is one.
    ///
    /// There is only ever one: the pointer is on one key at a time.
    held: Option<u8>,
}

impl Keyboard {
    /// Builds a keyboard.
    pub(crate) fn new(state: Arc<KeyboardState>) -> Self {
        Self { state, held: None }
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

        // Where the pointer is, whether the primary button is down, and
        // where the press began.
        let (down, position, origin) = ui.ctx().input(|input| {
            (
                input.pointer.primary_down(),
                input.pointer.hover_pos(),
                input.pointer.press_origin(),
            )
        });

        // A note is only played when the press began on the keyboard, so
        // that dragging a knob across the editor does not play notes.
        let down = down && origin.is_some_and(|origin| area.contains(origin));

        // A note is only played while the pointer is on the keyboard, so
        // that a key can never stay pressed.
        let hovered = position
            .filter(|pos| area.contains(*pos))
            .and_then(|pos| note_at(pos, area));

        self.play(down, hovered);
        self.paint(ui, area, theme, hovered);
    }

    /// Plays the note the pointer is on.
    ///
    /// The note follows the pointer: when it moves to another key, the
    /// note that was playing is released and the new one is played.
    fn play(&mut self, down: bool, hovered: Option<u8>) {
        if !down {
            // The pointer is up, so the note is released.
            self.release();
            return;
        }

        if self.held == hovered {
            return;
        }

        self.release();
        if let Some(note) = hovered {
            self.held = Some(note);
            self.state.push(KeyboardEvent::NoteOn {
                note,
                velocity: VELOCITY,
            });
        }
    }

    /// Stops the note that is held down.
    fn release(&mut self) {
        if let Some(note) = self.held.take() {
            self.state.push(KeyboardEvent::NoteOff { note });
        }
    }

    /// Draws the keys.
    fn paint(&self, ui: &mut Ui, area: Rect, theme: &Theme, hovered: Option<u8>) {
        let painter = ui.painter();

        // The white keys.
        for index in 0..WHITE_KEYS {
            let note = white_note(index);
            let rect = key_rect(note, area);
            painter.rect_filled(rect, 0.0, self.fill(note, theme, WHITE));
            self.hover(painter, rect, note, hovered, theme);
            label(painter, note, rect);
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
            let rect = key_rect(note, area);
            painter.rect_filled(rect, 0.0, self.fill(note, theme, BLACK));
            self.hover(painter, rect, note, hovered, theme);
            painter.rect_stroke(
                rect,
                0.0,
                Stroke::new(1.0, BLACK_OUTLINE),
                StrokeKind::Inside,
            );
        }
    }

    /// The colour a key is filled with.
    ///
    /// A key that is pressed is the active colour.
    fn fill(&self, note: u8, theme: &Theme, base: Color32) -> Color32 {
        if self.held == Some(note) {
            return theme.active;
        }
        base
    }

    /// Draws the mouse-over overlay on a key.
    ///
    /// The overlay is drawn on top of the key, the way the JUCE build draws
    /// it, so that it tints the key and not the editor behind it.
    fn hover(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        note: u8,
        hovered: Option<u8>,
        theme: &Theme,
    ) {
        if hovered != Some(note) || self.held == Some(note) {
            return;
        }

        painter.rect_filled(
            rect,
            0.0,
            Color32::from_rgba_unmultiplied(
                theme.active.r(),
                theme.active.g(),
                theme.active.b(),
                128,
            ),
        );
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        // The note that is held down is released, so that closing the
        // editor cannot leave a voice sounding.
        self.release();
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
        key_rect(note, band).center().x
    }

    /// The middle of a black key.
    fn black_centre(note: u8) -> f32 {
        let band = test_band();
        key_rect(note, band).center().x
    }

    #[test]
    fn the_black_keys_are_the_size_the_juce_build_uses() {
        // The JUCE build's black keys are 70 % of a white key's width and
        // 70 % of the keyboard's height.
        assert_eq!(BLACK_WIDTH, 0.7);
        assert_eq!(BLACK_HEIGHT, 0.7);
    }

    #[test]
    fn a_black_key_is_not_centred_on_the_boundary() {
        let band = test_band();

        // The C sharp starts at 0.58 of a white key's width and is 0.7
        // wide, so it crosses the boundary between the C and the D.
        let rect = key_rect(25, band);
        let width = band.width() / WHITE_KEYS as f32;

        assert!((rect.left() - (band.left() + 0.58 * width)).abs() < 0.001);
        assert!((rect.width() - 0.7 * width).abs() < 0.001);
    }

    #[test]
    fn the_note_in_the_lower_part_of_a_black_key_is_the_white_one() {
        let band = test_band();
        let width = band.width() / WHITE_KEYS as f32;

        // The C sharp, in the top of the band.
        let top = Pos2::new(band.left() + 0.58 * width, band.top() + 5.0);
        assert_eq!(note_at(top, band), Some(25));

        // The same place, in the lower part of the band, where the black
        // key is not. The white key under it is played, the way the JUCE
        // build does it.
        let bottom = Pos2::new(band.left() + 0.58 * width, band.bottom() - 5.0);
        assert_eq!(note_at(bottom, band), Some(24));
    }

    #[test]
    fn the_c_keys_are_labelled_with_their_octave() {
        // The JUCE build counts the middle C as the third octave, so the
        // C keys are labelled C0 to C6.
        assert_eq!(octave_label(24), "C0");
        assert_eq!(octave_label(60), "C3");
        assert_eq!(octave_label(96), "C6");
        assert_eq!(octave_label(61), "", "a key that is not a C has no label");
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
    fn a_black_key_crosses_the_boundary_of_two_white_keys() {
        // The C sharp crosses the boundary between the C and the D, the
        // way it does on a real piano.
        assert_eq!(white_centre(24), 17.0);
        assert_eq!(white_centre(26), 31.0);

        // The black key is 0.7 of a white key wide, and it starts at 0.58
        // of a white key's width, so it is 18.12 to 27.92 in the band.
        let rect = key_rect(25, test_band());
        assert!((rect.left() - 18.12).abs() < 0.001);
        assert!((rect.right() - 27.92).abs() < 0.001);
    }

    #[test]
    fn the_note_at_a_position_is_the_white_key_that_is_there() {
        let band = test_band();

        assert_eq!(
            note_at(Pos2::new(white_centre(24), band.center().y), band),
            Some(24)
        );
        assert_eq!(
            note_at(Pos2::new(white_centre(60), band.center().y), band),
            Some(60)
        );
        assert_eq!(
            note_at(Pos2::new(white_centre(100), band.center().y), band),
            Some(100)
        );
    }

    #[test]
    fn the_note_at_a_position_is_the_black_key_that_is_there() {
        let band = test_band();
        let top = band.top() + 5.0;

        assert_eq!(note_at(Pos2::new(black_centre(25), top), band), Some(25));
        assert_eq!(note_at(Pos2::new(black_centre(61), top), band), Some(61));
    }

    #[test]
    fn a_black_key_takes_precedence_over_the_white_key_under_it() {
        let band = test_band();
        let top = band.top() + 5.0;

        // The black key is in front of the white key under it, so the note
        // at the middle of the black key is the black one.
        assert_eq!(note_at(Pos2::new(black_centre(25), top), band), Some(25));

        // Inside the black key, but away from its middle, it is still the
        // black key.
        assert_eq!(
            note_at(Pos2::new(black_centre(25) - 4.0, top), band),
            Some(25)
        );
        assert_eq!(
            note_at(Pos2::new(black_centre(25) + 4.0, top), band),
            Some(25)
        );

        // Just outside the black key, the white keys are there again.
        assert_eq!(
            note_at(Pos2::new(black_centre(25) - 5.0, top), band),
            Some(24)
        );
        assert_eq!(
            note_at(Pos2::new(black_centre(25) + 5.0, top), band),
            Some(26)
        );
    }

    #[test]
    fn there_is_no_note_outside_the_band() {
        let band = test_band();

        assert_eq!(
            note_at(Pos2::new(band.left() - 1.0, band.center().y), band),
            None
        );
        assert_eq!(
            note_at(Pos2::new(band.center().x, band.bottom() + 1.0), band),
            None
        );
    }

    /// The notes the keyboard played, as the plugin would see them.
    fn played(state: &crate::keyboard::KeyboardState) -> Vec<crate::process::MidiMsg> {
        let mut queue = Vec::new();
        state.drain_into(&mut queue);
        queue
    }

    /// Draws the keyboard once per set of events and returns the notes it
    /// played.
    fn draw_with_frames(frames: Vec<Vec<egui::Event>>) -> Vec<crate::process::MidiMsg> {
        let state = Arc::new(crate::keyboard::KeyboardState::new());
        let mut keyboard = Keyboard::new(state.clone());

        let context = Context::default();
        context.set_fonts(egui::FontDefinitions::empty());

        for events in frames {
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

    /// Draws the keyboard once with the given pointer and returns the notes
    /// it played.
    fn draw_with(events: Vec<egui::Event>) -> Vec<crate::process::MidiMsg> {
        draw_with_frames(vec![events])
    }

    /// Draws the keyboard twice, once with the first set of events and once
    /// with the second, and returns the notes it played.
    fn draw_with_two(
        first: Vec<egui::Event>,
        second: Vec<egui::Event>,
    ) -> Vec<crate::process::MidiMsg> {
        draw_with_frames(vec![first, second])
    }

    /// The event of the pointer moving to a position.
    fn move_to(pos: egui::Pos2) -> Vec<egui::Event> {
        vec![egui::Event::PointerMoved(pos)]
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
        let pos = band.center();
        let notes = draw_with(press(pos));

        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].kind, crate::process::MidiMsgType::NoteOn);

        // The note that is played is the one under the pointer.
        assert_eq!(notes[0].note, note_at(pos, band).unwrap() as i32);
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
    fn dragging_to_another_key_changes_the_note() {
        let band = test_band();
        let first = white_centre(24);
        let second = white_centre(26);

        // The key is pressed, and the pointer is dragged to another key
        // while the button is still down.
        let notes = draw_with_frames(vec![
            press(egui::Pos2::new(first, band.center().y)),
            move_to(egui::Pos2::new(second, band.center().y)),
        ]);

        // The first note is released and the second one is played.
        assert_eq!(notes.len(), 3);
        assert_eq!(notes[0].kind, crate::process::MidiMsgType::NoteOn);
        assert_eq!(notes[0].note, 24);
        assert_eq!(notes[1].kind, crate::process::MidiMsgType::NoteOff);
        assert_eq!(notes[1].note, 24);
        assert_eq!(notes[2].kind, crate::process::MidiMsgType::NoteOn);
        assert_eq!(notes[2].note, 26);
    }

    #[test]
    fn dragging_off_the_keyboard_stops_the_note() {
        let band = test_band();
        let pos = band.center();

        // The key is pressed, and the pointer is dragged up, off the
        // keyboard.
        let notes = draw_with_two(
            press(pos),
            move_to(egui::Pos2::new(pos.x, band.top() - 50.0)),
        );

        // The note is released, so that a key can never stay pressed.
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].kind, crate::process::MidiMsgType::NoteOn);
        assert_eq!(notes[1].kind, crate::process::MidiMsgType::NoteOff);
    }

    #[test]
    fn a_press_that_starts_off_the_keyboard_plays_nothing() {
        let band = test_band();

        // The press starts above the keyboard, the way a drag of a knob
        // does.
        let notes = draw_with(press(egui::Pos2::new(band.center().x, band.top() - 50.0)));

        assert!(
            notes.is_empty(),
            "a press off the keyboard played a note: {:?}",
            notes
        );
    }

    #[test]
    fn a_press_that_starts_off_the_keyboard_plays_nothing_even_when_it_is_dragged_onto_it() {
        let band = test_band();

        // The press starts above the keyboard, the way a drag of a knob
        // does, and the pointer is then dragged across the keyboard.
        let notes = draw_with_frames(vec![
            press(egui::Pos2::new(band.center().x, band.top() - 50.0)),
            move_to(band.center()),
        ]);

        assert!(
            notes.is_empty(),
            "a drag that started off the keyboard played a note: {:?}",
            notes
        );
    }

    #[test]
    fn closing_the_keyboard_releases_its_note() {
        let state = Arc::new(crate::keyboard::KeyboardState::new());
        let mut keyboard = Keyboard::new(state.clone());

        let band = test_band();
        let context = Context::default();
        context.set_fonts(egui::FontDefinitions::empty());
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(editor_rect()),
                events: press(band.center()),
                ..Default::default()
            },
            |ui| keyboard.draw(ui, test_band(), &Theme::LIGHT),
        );
        output.drop_without_applying_deltas();

        // The keyboard is closed, and the note is released.
        drop(keyboard);

        let notes = played(&state);
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].kind, crate::process::MidiMsgType::NoteOn);
        assert_eq!(notes[1].kind, crate::process::MidiMsgType::NoteOff);
    }

    #[test]
    fn every_note_of_the_keyboard_can_be_played() {
        let band = test_band();

        for note in LOWEST_NOTE..=HIGHEST_NOTE {
            let pos = if is_black(note) {
                Pos2::new(black_centre(note), band.top() + 5.0)
            } else {
                Pos2::new(white_centre(note), band.center().y)
            };

            assert_eq!(
                note_at(pos, band),
                Some(note),
                "the note {} cannot be played",
                note
            );
        }
    }
}

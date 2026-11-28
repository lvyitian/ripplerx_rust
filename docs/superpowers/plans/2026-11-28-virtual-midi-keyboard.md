# Virtual MIDI Keyboard Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add the JUCE editor's on-screen piano keyboard to the Rust port's egui editor, with the keyboard's notes staying inside the plugin.

**Architecture:** A new `keyboard` module holds a lock-free single-producer single-consumer ring buffer that carries note events from the editor's GUI thread to the plugin's audio thread. The audio thread drains the buffer into the plugin's existing MIDI queue, so a keyboard note is handled exactly like a note from the host. A new `editor::keyboard` module draws the piano keys with egui's painter and turns pointer input into note events.

**Tech Stack:** Rust 2024 (nightly toolchain, `rust/rust-toolchain.toml`), egui 0.37, nice-plug 0.4, `cargo test` for the unit tests.

**Design:** `docs/superpowers/specs/2026-11-28-virtual-midi-keyboard-design.md`

**Reference implementation:** the JUCE build — `src/PluginEditor.cpp:684-695` (the widget) and `src/PluginProcessor.cpp:689` (the processor's side).

---

## File structure

| File | Responsibility |
|---|---|
| `rust/crates/rippler-plugin/src/keyboard.rs` | **Create.** The state the editor and the plugin share: `KeyboardEvent` and `KeyboardState`, the lock-free ring buffer between the GUI thread and the audio thread. |
| `rust/crates/rippler-plugin/src/editor/keyboard.rs` | **Create.** The widget: the geometry of the keys (pure functions), the painting, and the pointer handling. |
| `rust/crates/rippler-plugin/src/lib.rs` | **Modify.** Own the `KeyboardState`, hand it to the editor, declare the new modules. |
| `rust/crates/rippler-plugin/src/process.rs` | **Modify.** Drain the keyboard's events into the MIDI queue at the start of every block. |
| `rust/crates/rippler-plugin/src/editor/mod.rs` | **Modify.** Own the keyboard's widget, give the panels the area above the keyboard, and rewrite the module documentation. |

---

### Task 1: The keyboard state

The state the editor and the plugin share: a lock-free ring buffer that carries the notes from the GUI thread to the audio thread.

**Files:**
- Create: `rust/crates/rippler-plugin/src/keyboard.rs`
- Modify: `rust/crates/rippler-plugin/src/lib.rs` (add the module declaration)

- [ ] **Step 1: Write the failing test**

Create `rust/crates/rippler-plugin/src/keyboard.rs` with the tests and nothing else:

```rust
//! The state the on-screen keyboard and the plugin share.
//!
//! Port of `juce::MidiKeyboardState`, which the JUCE build keeps in the
//! processor and shares with the editor's `juce::MidiKeyboardComponent`. The
//! processor drains the state into its own MIDI queue every block, so the
//! keyboard's notes never leave the plugin.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::process::{MIDI_QUEUE_CAPACITY, MidiMsg, MidiMsgType};

#[cfg(test)]
mod tests {
    use super::*;

    /// The notes the state played, as the plugin would see them.
    fn played(state: &KeyboardState) -> Vec<MidiMsg> {
        let mut queue = Vec::new();
        state.drain_into(&mut queue);
        queue
    }

    #[test]
    fn the_events_come_out_in_the_order_they_went_in() {
        let state = KeyboardState::new();
        // The notes are interleaved, so that a queue that grouped them by
        // note would not pass.
        state.push(KeyboardEvent::NoteOn { note: 60, velocity: 1.0 });
        state.push(KeyboardEvent::NoteOn { note: 64, velocity: 1.0 });
        state.push(KeyboardEvent::NoteOff { note: 60 });
        state.push(KeyboardEvent::NoteOff { note: 64 });

        let notes = played(&state);

        assert_eq!(notes.len(), 4);
        assert_eq!(notes[0].kind, MidiMsgType::NoteOn);
        assert_eq!(notes[0].note, 60);
        assert_eq!(notes[0].vel, 1.0);
        assert_eq!(notes[1].kind, MidiMsgType::NoteOn);
        assert_eq!(notes[1].note, 64);
        assert_eq!(notes[2].kind, MidiMsgType::NoteOff);
        assert_eq!(notes[2].note, 60);
        assert_eq!(notes[3].kind, MidiMsgType::NoteOff);
        assert_eq!(notes[3].note, 64);
    }

    #[test]
    fn the_notes_are_only_played_once() {
        let state = KeyboardState::new();
        state.push(KeyboardEvent::NoteOn { note: 60, velocity: 1.0 });

        assert_eq!(played(&state).len(), 1);
        assert_eq!(played(&state).len(), 0);
    }

    #[test]
    fn a_full_queue_drops_the_event() {
        let state = KeyboardState::new();
        for note in 0..CAPACITY as u8 {
            state.push(KeyboardEvent::NoteOn { note, velocity: 1.0 });
        }
        state.push(KeyboardEvent::NoteOn { note: 127, velocity: 1.0 });

        assert_eq!(state.take_dropped(), 1);
        assert_eq!(played(&state).len(), CAPACITY);

        // The count is only reported once.
        assert_eq!(state.take_dropped(), 0);
    }

    #[test]
    fn the_ring_wraps_around() {
        let state = KeyboardState::new();

        // The ring is filled and drained, and then filled again, so that
        // the second batch lands in the slots the first batch used.
        for note in 0..CAPACITY as u8 {
            state.push(KeyboardEvent::NoteOn { note, velocity: 1.0 });
        }
        assert_eq!(played(&state).len(), CAPACITY);

        for note in 0..CAPACITY as u8 {
            state.push(KeyboardEvent::NoteOn { note, velocity: 1.0 });
        }
        let notes = played(&state);

        assert_eq!(notes.len(), CAPACITY);
        for (index, note) in notes.iter().enumerate() {
            assert_eq!(
                note.note, index as i32,
                "the events came out in the wrong order"
            );
        }
    }

    #[test]
    fn the_events_wait_for_the_next_block_when_the_queue_is_full() {
        let state = KeyboardState::new();
        state.push(KeyboardEvent::NoteOn { note: 60, velocity: 1.0 });

        // The plugin's queue is full, so the event has to wait.
        let mut queue = vec![
            MidiMsg {
                offset: 0,
                kind: MidiMsgType::NoteOn,
                note: 0,
                vel: 0.0,
            };
            MIDI_QUEUE_CAPACITY
        ];
        state.drain_into(&mut queue);
        assert_eq!(
            queue.len(),
            MIDI_QUEUE_CAPACITY,
            "the event was added to a full queue"
        );

        // The next block has room, so the event is played.
        let mut queue = Vec::new();
        state.drain_into(&mut queue);
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].note, 60);
    }

    #[test]
    fn a_note_on_without_a_velocity_releases_the_note() {
        let state = KeyboardState::new();
        state.push(KeyboardEvent::NoteOn { note: 60, velocity: 0.0 });

        let notes = played(&state);

        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].kind, MidiMsgType::NoteOff);
    }

    #[test]
    fn a_note_and_its_release_are_not_reordered() {
        let state = KeyboardState::new();
        for note in 0..8 {
            state.push(KeyboardEvent::NoteOn { note, velocity: 1.0 });
            state.push(KeyboardEvent::NoteOff { note });
        }

        let notes = played(&state);

        for pair in notes.chunks(2) {
            assert_eq!(pair[0].kind, MidiMsgType::NoteOn);
            assert_eq!(pair[1].kind, MidiMsgType::NoteOff);
            assert_eq!(pair[0].note, pair[1].note);
        }
    }
}
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `cd rust && cargo test -p rippler-plugin --release keyboard`

Expected: FAIL to compile — `cannot find type 'KeyboardState' in this scope`.

- [ ] **Step 3: Write the implementation**

Replace the tests' `use super::*;` preamble in `rust/crates/rippler-plugin/src/keyboard.rs` with the implementation, keeping the tests below it:

```rust
use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::process::{MIDI_QUEUE_CAPACITY, MidiMsg, MidiMsgType};

/// The number of events the queue holds.
///
/// A user cannot play more than a handful of notes between two blocks, so
/// this is generous.
const CAPACITY: usize = 64;

/// The event the ring is filled with before it is used.
///
/// The counters say how much of the ring holds an event, so this value is
/// never read: it is only there to fill the ring.
const EMPTY: KeyboardEvent = KeyboardEvent::NoteOff { note: 0 };

/// A note the on-screen keyboard played.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum KeyboardEvent {
    /// A key was pressed.
    NoteOn {
        /// The note that was pressed.
        note: u8,
        /// How hard the key was pressed, from zero to one.
        ///
        /// The velocity is normalised, the way the host's is. The JUCE
        /// build's velocity runs from zero to 127, but the notes this
        /// crate handles run from zero to one.
        velocity: f32,
    },
    /// A key was released.
    NoteOff {
        /// The note that was released.
        note: u8,
    },
}

/// The state the on-screen keyboard and the plugin share.
///
/// The editor is the only writer and the plugin's audio thread is the only
/// reader, so the queue between them needs no lock.
pub(crate) struct KeyboardState {
    /// The events, in a ring.
    events: UnsafeCell<[KeyboardEvent; CAPACITY]>,
    /// The number of events that have been written.
    written: AtomicUsize,
    /// The number of events that have been read.
    read: AtomicUsize,
    /// The number of events that were dropped because the queue was full.
    dropped: AtomicUsize,
}

// SAFETY: the editor thread writes the events and the audio thread reads
// them, and the two never touch the same slot at the same time. The reader
// only reads a slot that the writer has published, and the writer only
// writes a slot that the reader has released.
//
// There must be exactly one writer: the editor of the one plugin instance
// the state belongs to. A second editor window would write the same slots
// from a second thread, which is a data race.
unsafe impl Sync for KeyboardState {}

impl Default for KeyboardState {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyboardState {
    /// An empty state.
    pub(crate) fn new() -> Self {
        Self {
            events: UnsafeCell::new([EMPTY; CAPACITY]),
            written: AtomicUsize::new(0),
            read: AtomicUsize::new(0),
            dropped: AtomicUsize::new(0),
        }
    }

    /// Adds an event to the queue.
    ///
    /// This is called by the editor, on the GUI thread.
    pub(crate) fn push(&self, event: KeyboardEvent) {
        let written = self.written.load(Ordering::Relaxed);
        let read = self.read.load(Ordering::Acquire);
        debug_assert!(written >= read, "the queue's counters went backwards");

        if written - read >= CAPACITY {
            // The queue is full, so the event is dropped. It cannot
            // overflow in practice: a user cannot play more than a
            // handful of notes between two blocks.
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }

        let index = written % CAPACITY;
        // SAFETY: the editor is the only writer, and the reader cannot have
        // read this slot yet, because the reader is behind the writer.
        unsafe {
            (*self.events.get())[index] = event;
        }
        self.written.store(written + 1, Ordering::Release);
    }

    /// Moves the events into the plugin's MIDI queue.
    ///
    /// This is called by the plugin, on the audio thread. It does not
    /// allocate: the queue was reserved when the plugin was activated.
    pub(crate) fn drain_into(&self, queue: &mut Vec<MidiMsg>) {
        let mut read = self.read.load(Ordering::Relaxed);
        let written = self.written.load(Ordering::Acquire);

        while read != written {
            if queue.len() >= MIDI_QUEUE_CAPACITY {
                // The queue is full, so the rest of the events wait for
                // the next block.
                break;
            }

            let index = read % CAPACITY;
            // SAFETY: the reader is behind the writer, so this slot holds
            // the event the editor wrote.
            let event = unsafe { (*self.events.get())[index] };

            // A note on without a velocity is a note off, the way JUCE
            // reads it: the note is released rather than pressed.
            let (kind, note, velocity) = match event {
                KeyboardEvent::NoteOn { note, velocity } => {
                    if velocity <= 0.0 {
                        (MidiMsgType::NoteOff, note, 0.0)
                    } else {
                        (MidiMsgType::NoteOn, note, velocity)
                    }
                }
                KeyboardEvent::NoteOff { note } => (MidiMsgType::NoteOff, note, 0.0),
            };

            queue.push(MidiMsg {
                offset: 0,
                kind,
                note: note as i32,
                vel: velocity as f64,
            });

            read += 1;
            self.read.store(read, Ordering::Release);
        }
    }

    /// The number of events that were dropped since the last time this was
    /// asked, and forgets them.
    ///
    /// The plugin uses this to clear its voices when a note was dropped: a
    /// dropped note-off would leave its voice sounding.
    pub(crate) fn take_dropped(&self) -> usize {
        self.dropped.swap(0, Ordering::Relaxed)
    }
}
```

Declare the module in `rust/crates/rippler-plugin/src/lib.rs`, next to the other module declarations:

```rust
pub mod background;
pub mod block_params;
pub mod editor;
pub mod identity;
pub mod keyboard;
pub mod params;
pub mod process;
pub mod tuning;
```

- [ ] **Step 4: Run the test to verify it passes**

Run: `cd rust && cargo test -p rippler-plugin --release keyboard`

Expected: PASS — 4 tests.

- [ ] **Step 5: Commit**

```bash
git add rust/crates/rippler-plugin/src/keyboard.rs rust/crates/rippler-plugin/src/lib.rs
git commit -m "feat(plugin): add the state the on-screen keyboard shares"
```

---

### Task 2: The plugin plays the keyboard's notes

The plugin owns the state, hands it to the editor, and drains it into its MIDI queue at the start of every block.

**Files:**
- Modify: `rust/crates/rippler-plugin/src/lib.rs`
- Modify: `rust/crates/rippler-plugin/src/process.rs`
- Modify: `rust/crates/rippler-plugin/src/editor/mod.rs`

- [ ] **Step 1: Write the failing test**

Add these tests to the `tests` module of `rust/crates/rippler-plugin/src/process.rs`:

```rust
    #[test]
    fn a_note_from_the_keyboard_makes_a_sound() {
        let mut plugin = new_plugin();

        // The on-screen keyboard plays a note.
        plugin
            .keyboard
            .push(crate::keyboard::KeyboardEvent::NoteOn { note: 60, velocity: 1.0 });

        let (left, right) = run(&mut plugin, 1024, &[]);

        assert!(peak(&left) > 0.0, "the note did not make a sound");
        assert!(peak(&right) > 0.0, "the note did not make a sound");
    }

    #[test]
    fn the_keyboard_releases_its_note() {
        let mut plugin = short_release_plugin();

        // The on-screen keyboard plays a note and lets it go.
        plugin
            .keyboard
            .push(crate::keyboard::KeyboardEvent::NoteOn { note: 60, velocity: 1.0 });
        let (left, _) = run(&mut plugin, 1024, &[]);
        assert!(peak(&left) > 0.0, "the note did not make a sound");

        plugin
            .keyboard
            .push(crate::keyboard::KeyboardEvent::NoteOff { note: 60 });
        run(&mut plugin, 64, &[]);
        run(&mut plugin, 4096, &[]);
        settle(&mut plugin);
        let (left, _) = run(&mut plugin, 1024, &[]);
        assert!(
            peak(&left) < 1e-6,
            "the voice is still sounding: {}",
            peak(&left)
        );
    }
```

Add this test to the `tests` module of `rust/crates/rippler-plugin/src/lib.rs`, next to the other tests of the plugin's declarations:

```rust
    #[test]
    fn the_plugin_has_no_midi_output_bus() {
        // The keyboard's notes stay inside the plugin, so the plugin does
        // not send anything to the host.
        assert_eq!(<RipplerX as Plugin>::MIDI_OUTPUT, MidiConfig::None);
    }
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `cd rust && cargo test -p rippler-plugin --release the_keyboard`

Expected: FAIL to compile — `no field 'keyboard' on type 'RipplerX'`.

- [ ] **Step 3: Give the plugin the state**

In `rust/crates/rippler-plugin/src/lib.rs`:

Add the import:

```rust
use crate::keyboard::KeyboardState;
```

Add the field to the `RipplerX` struct, after `background`:

```rust
    /// The work the editor hands to the background thread.
    background: Background,
    /// The state the on-screen keyboard and the plugin share.
    ///
    /// The editor is the only writer and the audio thread is the only
    /// reader, so the two do not need a lock.
    keyboard: Arc<KeyboardState>,
```

In `RipplerX::default()`, create it and hand it to the editor:

```rust
        let background = Background::default();
        let keyboard = Arc::new(KeyboardState::new());
```

```rust
        let editor = RipplerEditor::new(EditorState::new(
            params.clone(),
            settings.clone(),
            polyphony.clone(),
            meter.clone(),
            user_sample.clone(),
            background.clone(),
            keyboard.clone(),
        ));
```

And add it to the struct literal:

```rust
            meter,
            user_sample,
            background,
            keyboard,
        }
```

In `rust/crates/rippler-plugin/src/editor/mod.rs`:

Add the import:

```rust
use crate::keyboard::KeyboardState;
```

Add the field to `EditorState`:

```rust
    /// The work the editor hands to the background thread.
    background: Background,
    /// The state the on-screen keyboard and the plugin share.
    keyboard: Arc<KeyboardState>,
```

Add the parameter to `EditorState::new`:

```rust
    pub(crate) fn new(
        params: Arc<RipplerParams>,
        settings: Arc<Mutex<Settings>>,
        polyphony: Arc<AtomicUsize>,
        meter: Arc<AtomicF32>,
        user_sample: Arc<Mutex<Option<UserSample>>>,
        background: Background,
        keyboard: Arc<KeyboardState>,
    ) -> Self {
        Self {
            params,
            settings,
            polyphony,
            velocity_mode: Arc::new(AtomicBool::new(false)),
            meter,
            user_sample,
            background,
            keyboard,
            current_program: Arc::new(AtomicI32::new(NO_PROGRAM)),
            bindings: Arc::new(Mutex::new(Vec::new())),
        }
    }
```

Add the accessor, next to the other accessors:

```rust
    /// The state the on-screen keyboard and the plugin share.
    pub(crate) fn keyboard(&self) -> &Arc<KeyboardState> {
        &self.keyboard
    }
```

Update the test helper `state()` in the `tests` module of `editor/mod.rs`:

```rust
    fn state() -> EditorState {
        let settings = Settings::default();
        EditorState::new(
            Arc::new(RipplerParams::default()),
            Arc::new(Mutex::new(settings)),
            Arc::new(AtomicUsize::new(DEFAULT_POLYPHONY)),
            Arc::new(AtomicF32::new(0.0)),
            Arc::new(Mutex::new(None)),
            Background::default(),
            Arc::new(KeyboardState::new()),
        )
    }
```

- [ ] **Step 4: Drain the keyboard's notes into the queue**

In `rust/crates/rippler-plugin/src/process.rs`, in `RipplerX::process_block`:

Add `keyboard` to the `let Self { ... } = self;` destructuring, and put the drain **after** the `let Some(luts) = luts.as_ref() else { return; };` early return and **after** the `midi.queue.retain(...)` call.

The reason for the placement: the queue is only reserved when the plugin is activated, so a drain that runs before the early return would grow the queue on the audio thread of a plugin that was never activated. And the JUCE build erases the messages it has handled *before* it injects the keyboard's, so the retain comes first.

The result reads:

```rust
        // The parameters are applied to the voices, the way the JUCE build's
        // `onSlider` does. This happens before the MIDI is handled, so a
        // note that starts in this block already uses the new parameters.
        self.apply_parameters(&block);

        // A note that was dropped would leave its voice sounding, so the
        // voices are cleared. It cannot happen in practice: the queue holds
        // far more notes than a user can play between two blocks.
        if self.keyboard.take_dropped() > 0 {
            self.clear_voices();
        }

        let Self {
            voices,
            sampler,
            models,
            luts,
            comb,
            limiter,
            rngs,
            params,
            midi,
            srate,
            polyphony,
            noise_mix_range,
            noise_res_range,
            tuning,
            meter,
            repaint_notifier,
            keyboard,
            ..
        } = self;

        // The lookup tables are built when the plugin is activated. A plugin
        // that was never activated has none, and there is nothing it can do
        // with the block, so it leaves the buffer alone.
        let Some(luts) = luts.as_ref() else {
            return;
        };

        let srate = *srate;
        let polyphony = polyphony
            .load(std::sync::atomic::Ordering::Relaxed)
            .min(voices.len())
            .min(rngs.len());

        // The messages that were handled in an earlier block are dropped.
        midi.queue.retain(|msg| msg.offset >= 0);

        // The notes the on-screen keyboard played are added to the queue,
        // the way the JUCE build merges the keyboard's messages into the
        // host's.
        //
        // This is done after the queue was pruned, so that the keyboard's
        // notes are not held back by the messages of the earlier block.
        keyboard.drain_into(&mut midi.queue);
```

In `rust/crates/rippler-plugin/src/lib.rs`, declare that the plugin sends nothing to the host, next to `MIDI_INPUT`. Without the declaration the test above would only be checking the framework's default:

```rust
    /// The plugin sends nothing to the host.
    ///
    /// The on-screen keyboard's notes stay inside the plugin, so there is
    /// nothing to send. The JUCE build does not send anything either.
    const MIDI_OUTPUT: MidiConfig = MidiConfig::None;
```

Add these two tests to the `tests` module of `rust/crates/rippler-plugin/src/process.rs`:

```rust
    #[test]
    fn a_plugin_that_was_never_activated_does_not_allocate() {
        // The plugin was never activated, so it has no voices and no lookup
        // tables, and the block is left alone.
        let mut plugin = RipplerX::default();
        plugin
            .keyboard
            .push(crate::keyboard::KeyboardEvent::NoteOn {
                note: 60,
                velocity: 1.0,
            });

        let (left, right) = run(&mut plugin, 1024, &[]);

        assert_eq!(peak(&left), 0.0);
        assert_eq!(peak(&right), 0.0);

        // The queue is only reserved when the plugin is activated, so the
        // audio thread must not have grown it.
        assert_eq!(plugin.midi.queue.capacity(), 0);
    }

    #[test]
    fn a_keyboard_note_is_handled_like_a_host_note() {
        // A note from the on-screen keyboard.
        let mut plugin = new_plugin();
        plugin
            .keyboard
            .push(crate::keyboard::KeyboardEvent::NoteOn {
                note: 60,
                velocity: 1.0,
            });
        run(&mut plugin, 64, &[]);

        // The same note from the host.
        let mut host = new_plugin();
        run(&mut host, 64, &[note_on(60, 0.8, 0)]);

        // The two are handled the same way.
        assert_eq!(plugin.midi.press_count, host.midi.press_count);
        assert_eq!(plugin.voices[0].note, host.voices[0].note);
        assert_eq!(plugin.voices[0].is_pressed, host.voices[0].is_pressed);
    }
```

Add a test to the `tests` module of `rust/crates/rippler-plugin/src/process.rs`:

```rust
    #[test]
    fn a_dropped_note_clears_the_voices() {
        let mut plugin = new_plugin();

        // The on-screen keyboard plays a note.
        plugin
            .keyboard
            .push(crate::keyboard::KeyboardEvent::NoteOn { note: 60, velocity: 1.0 });
        let (left, _) = run(&mut plugin, 1024, &[]);
        assert!(peak(&left) > 0.0, "the note did not make a sound");

        // The queue fills up, so the note-off is dropped. The voice of the
        // note would keep sounding, so the voices are cleared.
        //
        // The notes that fill the queue are releases of notes that were
        // never pressed, so that they make no sound of their own.
        for note in 61..61 + crate::keyboard::CAPACITY as u8 {
            plugin
                .keyboard
                .push(crate::keyboard::KeyboardEvent::NoteOff { note });
        }
        plugin
            .keyboard
            .push(crate::keyboard::KeyboardEvent::NoteOff { note: 60 });

        run(&mut plugin, 1024, &[]);
        settle(&mut plugin);
        let (left, _) = run(&mut plugin, 1024, &[]);
        assert!(
            peak(&left) < 1e-6,
            "the voice is still sounding: {}",
            peak(&left)
        );
    }
```

`CAPACITY` is private to the `keyboard` module, so it has to be `pub(crate)` for the test to reach it. Make that change in `rust/crates/rippler-plugin/src/keyboard.rs`:

```rust
/// The number of events the queue holds.
///
/// A user cannot play more than a handful of notes between two blocks, so
/// this is generous.
pub(crate) const CAPACITY: usize = 64;
```

- [ ] **Step 5: Run the test to verify it passes**

Run: `cd rust && cargo test -p rippler-plugin --release keyboard`

Expected: PASS — 6 tests (4 from Task 1 and 2 new ones).

- [ ] **Step 6: Commit**

```bash
git add rust/crates/rippler-plugin/src/lib.rs rust/crates/rippler-plugin/src/process.rs rust/crates/rippler-plugin/src/editor/mod.rs
git commit -m "feat(plugin): play the notes the on-screen keyboard sends"
```

---

### Task 3: The keyboard's geometry

The pure functions that work out where the keys are and which note is under a position. They can be tested without a screen.

**Files:**
- Create: `rust/crates/rippler-plugin/src/editor/keyboard.rs`

- [ ] **Step 1: Write the failing test**

Create `rust/crates/rippler-plugin/src/editor/keyboard.rs`:

```rust
//! The on-screen MIDI keyboard.

use egui::{Pos2, Rect, Vec2};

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
}
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `cd rust && cargo test -p rippler-plugin --release editor::keyboard`

Expected: FAIL to compile — `cannot find function 'band' in this scope`.

- [ ] **Step 3: Write the implementation**

Add the implementation above the tests in `rust/crates/rippler-plugin/src/editor/keyboard.rs`:

```rust
//! The on-screen MIDI keyboard.
//!
//! Port of the `juce::MidiKeyboardComponent` of the JUCE editor, which is
//! bound to the processor's `juce::MidiKeyboardState`. The state is shared
//! with the plugin, so the notes the keyboard plays never leave the plugin.
//!
//! The keyboard is drawn in a band at the bottom of the editor, the way it
//! is in the JUCE editor, and it plays the notes from 24 to 100.

use egui::{Pos2, Rect, Vec2};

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
        Pos2::new(area.left() + white_keys_below(note) as f32 * width, area.top()),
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
```

Add the two constants the black key's rectangle needs, next to the other constants:

```rust
/// The width of a black key, as a fraction of a white key's width.
const BLACK_WIDTH: f32 = 0.6;

/// The height of a black key, as a fraction of the band's height.
const BLACK_HEIGHT: f32 = 0.6;
```

Declare the module in `rust/crates/rippler-plugin/src/editor/mod.rs`:

```rust
pub mod knob;
pub mod keyboard;
pub mod menus;
```

- [ ] **Step 4: Run the test to verify it passes**

Run: `cd rust && cargo test -p rippler-plugin --release editor::keyboard`

Expected: PASS — 11 tests.

- [ ] **Step 5: Commit**

```bash
git add rust/crates/rippler-plugin/src/editor/keyboard.rs rust/crates/rippler-plugin/src/editor/mod.rs
git commit -m "feat(editor): work out where the keyboard's keys are"
```

---

### Task 4: The widget

The keyboard draws itself and turns the pointer into notes.

**Files:**
- Modify: `rust/crates/rippler-plugin/src/editor/keyboard.rs`

- [ ] **Step 1: Write the failing test**

Add these tests to the `tests` module of `rust/crates/rippler-plugin/src/editor/keyboard.rs`:

```rust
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

    /// The event of the pointer moving to a position.
    fn move_to(pos: egui::Pos2) -> Vec<egui::Event> {
        vec![egui::Event::PointerMoved(pos)]
    }

    #[test]
    fn pressing_a_key_plays_a_note() {
        let band = test_band();
        let pos = band.center();
        let notes = draw_with(press(pos));

        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].kind, crate::process::MidiMsgType::NoteOn);

        // The note that is played is the one under the pointer.
        assert_eq!(notes[0].note, note_at_x(pos.x, band).unwrap() as i32);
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
        let notes = draw_with(press(egui::Pos2::new(
            band.center().x,
            band.top() - 50.0,
        )));

        assert!(
            notes.is_empty(),
            "a press off the keyboard played a note: {:?}",
            notes
        );
    }

    #[test]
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
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `cd rust && cargo test -p rippler-plugin --release editor::keyboard`

Expected: FAIL to compile — `cannot find struct 'Keyboard' in this scope`.

- [ ] **Step 3: Write the widget**

Add the imports to the top of `rust/crates/rippler-plugin/src/editor/keyboard.rs`:

```rust
use std::sync::Arc;

use egui::{Color32, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, vec2};

use crate::editor::theme::Theme;
use crate::keyboard::{KeyboardEvent, KeyboardState};
```

Add the colours, next to the other constants:

```rust
/// The colour of a white key.
const WHITE: Color32 = Color32::from_rgb(0xff, 0xff, 0xff);

/// The colour of a black key.
const BLACK: Color32 = Color32::from_rgb(0x00, 0x00, 0x00);

/// The outline of a white key.
const WHITE_OUTLINE: Color32 = Color32::from_rgb(0x00, 0x00, 0x00);

/// The outline of a black key.
const BLACK_OUTLINE: Color32 = Color32::from_rgb(0xff, 0xff, 0xff);
```

Add the widget, below the geometry functions:

```rust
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
        Self {
            state,
            held: None,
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
            .and_then(|pos| note_at_x(pos.x, area));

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
            let rect = white_rect(note, area);
            painter.rect_filled(rect, 0.0, self.fill(note, theme, WHITE));
            self.hover(painter, rect, note, hovered, theme);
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
```

- [ ] **Step 4: Run the test to verify it passes**

Run: `cd rust && cargo test -p rippler-plugin --release editor::keyboard`

Expected: PASS — 13 tests.

If the `pressing_a_key_plays_a_note` test fails with zero notes, the pointer position is the problem: `RawInput.screen_rect` must be set to the editor's rectangle, which the test does. If the note that is played is not the one under the pointer, check `white_centre` and `black_centre` against the geometry.

- [ ] **Step 5: Commit**

```bash
git add rust/crates/rippler-plugin/src/editor/keyboard.rs
git commit -m "feat(editor): draw the keyboard and play the notes it is given"
```

---

### Task 5: The editor's layout

The keyboard goes into a band at the bottom of the editor, and the panels get the area above it.

**Files:**
- Modify: `rust/crates/rippler-plugin/src/editor/mod.rs`

- [ ] **Step 1: Write the failing test**

Add these to the `tests` module of `rust/crates/rippler-plugin/src/editor/mod.rs`:

```rust
    /// A GUI context that does nothing.
    ///
    /// The editor needs a context to write the parameters to the host, and
    /// the real one cannot be built outside the plugin's wrapper.
    struct FakeContext;

    impl nice_plug::prelude::GuiContextInner for FakeContext {
        fn plugin_api(&self) -> nice_plug::prelude::PluginApi {
            nice_plug::prelude::PluginApi::Vst3
        }
        unsafe fn raw_begin_set_parameter(&self, _param: ParamPtr) {}
        unsafe fn raw_set_parameter_normalized(&self, _param: ParamPtr, _normalized: f32) {}
        unsafe fn raw_end_set_parameter(&self, _param: ParamPtr) {}
        fn get_state(&self) -> nice_plug::plugin::PluginState {
            nice_plug::plugin::PluginState {
                version: String::new(),
                params: std::collections::BTreeMap::new(),
                fields: std::collections::BTreeMap::new(),
            }
        }
        fn set_state(&self, _state: nice_plug::plugin::PluginState) {}
        fn request_restart(&self) {}
    }

    /// An editor with its state set up, and the context it draws itself in.
    fn open_editor() -> (RipplerEditor, Context) {
        let context = Context::default();
        context.set_fonts(egui::FontDefinitions::empty());

        let state = state();
        let mut editor = RipplerEditor::new(state);

        let parameters = Parameters::new(editor.state.params());
        let images = panels::Images::load(&context);

        editor.open = Some(OpenState {
            _context: context.clone(),
            gui: nice_plug::context::gui::GuiContext::new(Arc::new(FakeContext)),
            parameters,
            images,
            keyboard: keyboard::Keyboard::new(Arc::new(KeyboardState::new())),
        });

        (editor, context)
    }

    #[test]
    fn the_panels_fit_above_the_keyboard() {
        let (mut editor, context) = open_editor();

        let rect = Rect::from_min_size(Pos2::ZERO, vec2(650.0, 485.0));
        let mut used = Rect::ZERO;

        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ui| {
                used = editor.draw(ui);
            },
        );
        output.drop_without_applying_deltas();

        let band = keyboard::band(rect);
        assert!(
            used.bottom() <= band.top(),
            "the panels reach {:?}, but the keyboard starts at {:?}",
            used.bottom(),
            band.top()
        );
    }
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `cd rust && cargo test -p rippler-plugin --release the_panels_fit_above_the_keyboard`

Expected: FAIL to compile — `no method named 'draw' found for struct 'RipplerEditor'`.

- [ ] **Step 3: Draw the editor with the keyboard in it**

In `rust/crates/rippler-plugin/src/editor/mod.rs`:

Add the import:

```rust
use egui::{Context, Pos2, Rect, Ui};
```

Add the `keyboard` field to `OpenState`:

```rust
/// The state that only exists while the editor window is open.
struct OpenState {
    /// The egui context.
    ///
    /// It is held so that egui can clean up when the editor is closed.
    _context: Context,
    /// The context the plugin hands to the editor.
    gui: GuiContext,
    /// The plugin's parameters, by their identifier.
    parameters: Parameters,
    /// The images of the editor.
    images: panels::Images,
    /// The on-screen keyboard.
    keyboard: keyboard::Keyboard,
}
```

Replace the `NiceEguiApp` implementation with this:

```rust
impl NiceEguiApp for RipplerEditor {
    fn build(
        &mut self,
        egui_ctx: Context,
        nice_gui_ctx: GuiContext,
        _frame: &mut Frame,
    ) -> Result<(), HandlerError> {
        // The font of the JUCE build is the one of the plugin, and the
        // images are decoded once, when the editor opens.
        set_font(&egui_ctx);
        let images = panels::Images::load(&egui_ctx);
        let parameters = Parameters::new(self.state.params());

        self.open = Some(OpenState {
            _context: egui_ctx,
            gui: nice_gui_ctx,
            parameters,
            images,
            keyboard: keyboard::Keyboard::new(self.state.keyboard().clone()),
        });
        Ok(())
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut Frame) {
        let _ = self.draw(ui);
    }

    fn editor_closed(&mut self) {
        self.open = None;
    }
}
```

And add the `draw` method to the `impl RipplerEditor` block:

```rust
impl RipplerEditor {
    /// Builds an editor for a plugin's state.
    pub fn new(state: EditorState) -> Self {
        Self { state, open: None }
    }

    /// Draws the editor and returns the rectangle the panels took.
    ///
    /// The keyboard is drawn in a band at the bottom of the editor, and the
    /// panels are given the area above it, the way the JUCE editor is laid
    /// out.
    pub(crate) fn draw(&mut self, ui: &mut Ui) -> Rect {
        let theme = self.state.theme();
        ui.painter().rect_filled(ui.max_rect(), 0.0, theme.background);

        // The bindings of the last frame are of no use any more.
        if let Ok(mut bindings) = self.state.bindings().lock() {
            bindings.clear();
        }

        let Some(open) = self.open.as_mut() else {
            return Rect::ZERO;
        };

        let setter = open.gui.param_setter();
        let params = Params::new(self.state.params(), &open.parameters, &setter);

        // A sample that was decoded in the background is handed to the
        // audio thread here, and the mallet becomes the user's file.
        if let Some(sample) = self.state.background().take_decoded() {
            if let Ok(mut slot) = self.state.user_sample().lock() {
                *slot = Some(sample);
            }
            params.set_legacy(
                "mallet_type",
                rippler_dsp::mallet::MalletType::UserFile as usize as f64,
            );
        }

        let panels = panels::Panels {
            params: &params,
            theme,
            velocity_mode: self.state.velocity_mode().load(Ordering::Relaxed),
            images: &open.images,
            meter: self.state.meter().load(Ordering::Relaxed),
            settings: self.state.settings(),
            polyphony: self.state.polyphony(),
            velocity: self.state.velocity_mode(),
            background: self.state.background(),
            current_program: self.state.current_program(),
            bindings: self.state.bindings(),
        };

        // The keyboard is at the bottom of the editor, and the panels are
        // above it.
        let editor = ui.max_rect();
        let band = keyboard::band(editor);
        let above = Rect::from_min_max(editor.min, Pos2::new(editor.right(), band.top()));

        let mut used = Rect::ZERO;
        ui.allocate_ui_with_layout(
            above.size(),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                panels::top_bar(ui, &panels);

                // Every section is a column of its own, the way the sections of the
                // JUCE editor are.
                ui.horizontal_top(|ui| {
                    // The sections are next to each other, the way they are in the
                    // JUCE editor.
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.vertical(|ui| panels::noise_section(ui, &panels));
                    ui.vertical(|ui| panels::mallet_section(ui, &panels));
                    ui.vertical(|ui| {
                        panels::resonator_section(ui, &panels, &panels::resonator_a());
                        panels::resonator_section(ui, &panels, &panels::resonator_b());
                    });
                    ui.vertical(|ui| panels::coupling_section(ui, &panels));
                });

                used = ui.min_rect();
            },
        );

        open.keyboard.draw(ui, band, &theme);

        used
    }
}
```

- [ ] **Step 4: Run the test to verify it passes**

Run: `cd rust && cargo test -p rippler-plugin --release editor`

Expected: PASS. **If `the_panels_fit_above_the_keyboard` fails, the panels are taller than the 425 points above the keyboard.** In that case, report the number the assertion prints, and shrink the panels until they fit — do not move the keyboard or change the editor's size. The panels are in `rust/crates/rippler-plugin/src/editor/panels.rs`.

The panel that has to shrink is the resonator's on/off button: it is drawn at the PNG's natural size (31 × 35), which makes each resonator section taller than the JUCE one. The JUCE editor gives the button 16 × 17 (`src/PluginEditor.cpp`: `aOn.setBounds(col+50+5, row+5, 16, 17)`), so the button should be constrained to that:

```rust
        // The button is as big as the JUCE build's button, so that the
        // section does not grow taller than the JUCE editor's section.
        let response = ui.add(
            Image::new(texture)
                .max_size(vec2(16.0, 17.0))
                .sense(Sense::click()),
        );
```

- [ ] **Step 5: Rewrite the module documentation**

In `rust/crates/rippler-plugin/src/editor/mod.rs`, replace the paragraph about the keyboard:

```
//! - **The keyboard** of the JUCE editor is not there. nice-plug's wrappers
//!   do support MIDI output — the plugin would declare
//!   `MIDI_OUTPUT = MidiConfig::Basic` and the editor would hand the notes
//!   to the plugin, which would send them to the host from its process
//!   function — but that is a feature of the plugin rather than a port of
//!   a widget, and it changes the plugin's bus layout, so it is a decision
//!   of its own. The host's own keyboard is used until then.
```

with:

```
//! - **The keyboard** of the JUCE editor is here, and it works the way the
//!   JUCE one does: the keyboard's notes stay inside the plugin. The JUCE
//!   build keeps a `juce::MidiKeyboardState` in the processor and shares it
//!   with the editor's `juce::MidiKeyboardComponent`, and the processor
//!   drains it into its own MIDI queue every block. Here the editor pushes
//!   the notes into a lock-free queue that the plugin's audio thread
//!   drains, so the keyboard's notes are handled exactly like the host's
//!   and the host never sees them. The plugin's bus layout is unchanged.
```

- [ ] **Step 6: Run the whole test suite**

Run: `cd rust && cargo test --workspace --release`

Expected: PASS — every test.

- [ ] **Step 7: Commit**

```bash
git add rust/crates/rippler-plugin/src/editor/mod.rs
git commit -m "feat(editor): put the keyboard at the bottom of the editor"
```

---

### Task 7: The keyboard's fidelity to the JUCE build

The final review compared the port with the JUCE build and found that the black keys are the wrong size and in the wrong place, that the hit test plays the black note where the JUCE build plays the white one, and that the octave labels are missing.

**Files:**
- Modify: `rust/crates/rippler-plugin/src/editor/keyboard.rs`

The JUCE build puts the black keys where a real piano puts them — in the groups of two and of three — and not centred on the boundary between the two white keys around them. `juce_KeyboardComponentBase::getKeyPosition` has the table of offsets, and `juce_KeyboardComponentBase::remappedXYToNote` only looks for a black key while the pointer is in the top of the keyboard (`if (pos.getY() < blackNoteLength)`), so the lower part of a black key's range plays the white key under it.

The JUCE build also writes the note's name on every C key (`juce_MidiKeyboardComponent::getWhiteNoteText`), at the bottom of the key, in black, at a font height of twelve points. With `setOctaveForMiddleC (3)` the labels are "C0" to "C6".

The details are in the task's dispatch.

- [ ] **Step 1: Write the failing tests**

Add tests for the black keys' size and place, for the lower part of a black key playing the white note, and for the C keys' labels.

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cd rust && cargo test -p rippler-plugin --release editor::keyboard`

Expected: FAIL to compile.

- [ ] **Step 3: Put the black keys where the JUCE build puts them**

`BLACK_WIDTH` and `BLACK_HEIGHT` become 0.7. A table of where each note sits within its octave replaces the centred black keys, `key_rect` replaces `white_rect` and `black_rect`, and `note_at` replaces `note_at_x` — it takes a position rather than an x coordinate, and only looks for a black key while the pointer is in the top of the band.

- [ ] **Step 4: Label the C keys**

`octave_label` gives the label of a key and `label` draws it at the bottom of the key, between the overlay and the outline, the way the JUCE build draws it.

- [ ] **Step 5: Update the widget and the tests that used the old functions**

`Keyboard::draw` works with a position rather than an x coordinate, and the tests that used `note_at_x`, `white_rect` and `black_rect` are updated.

- [ ] **Step 6: Run the tests, the formatter and the linter**

Run: `cd rust && cargo test -p rippler-plugin --release editor::keyboard && cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings`

Expected: PASS, and clippy reports nothing.

- [ ] **Step 7: Commit**

```bash
git add rust/crates/rippler-plugin/src/editor/keyboard.rs
git commit -m "fix(editor): put the black keys and the labels where the JUCE build has them"
```

---

### Task 8: The final review's remaining findings

**Files:**
- Modify: `rust/crates/rippler-plugin/src/keyboard.rs`
- Modify: `rust/crates/rippler-plugin/src/editor/mod.rs`
- Modify: `rust/crates/rippler-plugin/src/editor/keyboard.rs`
- Modify: `rust/crates/rippler-plugin/src/process.rs`
- Modify: `docs/superpowers/specs/2026-11-28-virtual-midi-keyboard-design.md`

The JUCE build forgets the keyboard's events after half a second (`juce_MidiKeyboardState::noteOn` clears the events older than `timeNow - 500`). Without that, the notes played while the host was not processing are all played at once when the host starts again. The events therefore carry the time they were played at, and the plugin throws away the ones that have gone stale.

The layout test measures the editor with no fonts, but the editor loads the plugin's own font, so it measures it with the same font.

The design document has three claims that are not true and two that over-promise; they are corrected.

The details are in the task's dispatch.

- [ ] **Step 1: Forget the keyboard's events that have gone stale**

The events carry the milliseconds since the state was made, the state keeps the moment it was made, and `drain_into` throws away the events that are older than half a second.

- [ ] **Step 2: Measure the editor's layout with the font the editor uses**

- [ ] **Step 3: Note why there is only ever one writer**

- [ ] **Step 4: Make the two tests compare the same thing**

- [ ] **Step 5: Correct the design document**

- [ ] **Step 6: Run the tests, the formatter and the linter**

Run: `cd rust && cargo test --workspace --release && cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings`

Expected: PASS, and clippy reports nothing.

- [ ] **Step 7: Commit**

```bash
git add rust/crates/rippler-plugin/src/keyboard.rs rust/crates/rippler-plugin/src/editor/mod.rs rust/crates/rippler-plugin/src/editor/keyboard.rs rust/crates/rippler-plugin/src/process.rs docs/superpowers/specs/2026-11-28-virtual-midi-keyboard-design.md
git commit -m "fix(plugin): forget the keyboard's stale events after review"
```

---

### Task 6: The whole thing

**Files:** none — this task only checks the work.

- [ ] **Step 1: Run the whole test suite**

Run: `cd rust && cargo test --workspace --release`

Expected: PASS — every test, no failures.

- [ ] **Step 2: Run the formatter and the linter**

Run: `cd rust && cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings`

Expected: no output from clippy. If clippy complains about the `unsafe` blocks, add a short comment explaining why they are sound — the comments are already there.

- [ ] **Step 3: Build the plugin**

Run: `cd rust && cargo build --workspace --release`

Expected: it builds.

- [ ] **Step 4: Run the test suite once more**

Run: `cd rust && cargo test --workspace --release`

Expected: PASS — the formatter did not break anything.

- [ ] **Step 5: Commit**

```bash
git add -u
git commit -m "style: format the keyboard"
```

If `git status` shows nothing to commit, skip this step.

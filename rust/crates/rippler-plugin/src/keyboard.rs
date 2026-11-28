//! The state the on-screen keyboard and the plugin share.
//!
//! Port of `juce::MidiKeyboardState`, which the JUCE build keeps in the
//! processor and shares with the editor's `juce::MidiKeyboardComponent`. The
//! processor drains the state into its own MIDI queue every block, so the
//! keyboard's notes never leave the plugin.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::process::{MIDI_QUEUE_CAPACITY, MidiMsg, MidiMsgType};

/// The number of events the queue holds.
///
/// A user cannot play more than a handful of notes between two blocks, so
/// this is generous.
pub(crate) const CAPACITY: usize = 64;

/// How long an event stays in the queue.
///
/// The JUCE build forgets the keyboard's events after half a second, so
/// that a note that was played while the host was not processing is not
/// played when it starts again.
const EVENT_LIFETIME: Duration = Duration::from_millis(500);

/// The event the ring is filled with before it is used.
///
/// The counters say how much of the ring holds an event, so this value is
/// never read: it is only there to fill the ring.
const EMPTY: KeyboardEvent = KeyboardEvent::NoteOff { note: 0, at: 0 };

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
        /// When the key was pressed, in milliseconds since the state was
        /// made.
        at: u32,
    },
    /// A key was released.
    NoteOff {
        /// The note that was released.
        note: u8,
        /// When the key was released, in milliseconds since the state was
        /// made.
        at: u32,
    },
}

impl KeyboardEvent {
    /// When the event happened, in milliseconds since the state was made.
    ///
    /// The two variants carry the time in the same way, so the reader does
    /// not have to know which one it is holding.
    fn at(&self) -> u32 {
        match self {
            KeyboardEvent::NoteOn { at, .. } => *at,
            KeyboardEvent::NoteOff { at, .. } => *at,
        }
    }
}

/// The state the on-screen keyboard and the plugin share.
///
/// The editor is the only writer and the plugin's audio thread is the only
/// reader, so the queue between them needs no lock.
pub(crate) struct KeyboardState {
    /// The moment the state was made.
    ///
    /// The events' times are counted from it.
    epoch: Instant,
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
// from a second thread, which is a data race. The plugin hands its editor
// out only once, so there can only ever be one.
unsafe impl Sync for KeyboardState {}

impl KeyboardState {
    /// An empty state.
    pub(crate) fn new() -> Self {
        Self {
            epoch: Instant::now(),
            events: UnsafeCell::new([EMPTY; CAPACITY]),
            written: AtomicUsize::new(0),
            read: AtomicUsize::new(0),
            dropped: AtomicUsize::new(0),
        }
    }

    /// The milliseconds since the state was made.
    fn elapsed(&self) -> u32 {
        self.epoch.elapsed().as_millis().min(u32::MAX as u128) as u32
    }

    /// Adds a note that was pressed now.
    pub(crate) fn press(&self, note: u8, velocity: f32) {
        self.push(KeyboardEvent::NoteOn {
            note,
            velocity,
            at: self.elapsed(),
        });
    }

    /// Adds a note that was released now.
    pub(crate) fn release(&self, note: u8) {
        self.push(KeyboardEvent::NoteOff {
            note,
            at: self.elapsed(),
        });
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
        let now = self.elapsed();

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

            let age = now.saturating_sub(event.at());
            if age > EVENT_LIFETIME.as_millis() as u32 {
                // The event has gone stale, so it is thrown away. The JUCE
                // build forgets the keyboard's events after half a second.
                read += 1;
                self.read.store(read, Ordering::Release);
                continue;
            }

            // A note on without a velocity is a note off, the way JUCE
            // reads it: the note is released rather than pressed.
            let (kind, note, velocity) = match event {
                KeyboardEvent::NoteOn { note, velocity, .. } => {
                    if velocity <= 0.0 {
                        (MidiMsgType::NoteOff, note, 0.0)
                    } else {
                        (MidiMsgType::NoteOn, note, velocity)
                    }
                }
                KeyboardEvent::NoteOff { note, .. } => (MidiMsgType::NoteOff, note, 0.0),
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

impl Default for KeyboardState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The notes the state played, as the plugin would see them.
    fn played(state: &KeyboardState) -> Vec<MidiMsg> {
        let mut queue = Vec::new();
        state.drain_into(&mut queue);
        queue
    }

    /// A note that was pressed now.
    fn note_on(note: u8) -> KeyboardEvent {
        KeyboardEvent::NoteOn {
            note,
            velocity: 1.0,
            at: 0,
        }
    }

    /// A note that was released now.
    fn note_off(note: u8) -> KeyboardEvent {
        KeyboardEvent::NoteOff { note, at: 0 }
    }

    /// A state that was made a second ago.
    fn old_state() -> KeyboardState {
        KeyboardState {
            epoch: Instant::now() - Duration::from_secs(1),
            ..KeyboardState::new()
        }
    }

    #[test]
    fn a_stale_event_is_thrown_away() {
        let state = old_state();

        // The event was played a second ago, so it is not played now. Its
        // time is counted from the moment the state was made, which was a
        // second ago.
        state.push(KeyboardEvent::NoteOn {
            note: 60,
            velocity: 1.0,
            at: 0,
        });

        let mut queue = Vec::new();
        state.drain_into(&mut queue);
        assert!(queue.is_empty(), "a stale event was played");
    }

    #[test]
    fn the_events_come_out_in_the_order_they_went_in() {
        let state = KeyboardState::new();
        // The notes are interleaved, so that a queue that grouped them by
        // note would not pass.
        state.push(note_on(60));
        state.push(note_on(64));
        state.push(note_off(60));
        state.push(note_off(64));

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
        state.push(note_on(60));

        assert_eq!(played(&state).len(), 1);
        assert_eq!(played(&state).len(), 0);
    }

    #[test]
    fn a_full_queue_drops_the_event() {
        let state = KeyboardState::new();
        for note in 0..CAPACITY as u8 {
            state.push(note_on(note));
        }
        state.push(note_on(127));

        assert_eq!(state.take_dropped(), 1);
        assert_eq!(played(&state).len(), CAPACITY);

        // The count is only reported once.
        assert_eq!(state.take_dropped(), 0);
    }

    #[test]
    fn a_note_and_its_release_are_not_reordered() {
        let state = KeyboardState::new();
        for note in 0..8 {
            state.push(note_on(note));
            state.push(note_off(note));
        }

        let notes = played(&state);

        for pair in notes.chunks(2) {
            assert_eq!(pair[0].kind, MidiMsgType::NoteOn);
            assert_eq!(pair[1].kind, MidiMsgType::NoteOff);
            assert_eq!(pair[0].note, pair[1].note);
        }
    }

    #[test]
    fn the_ring_wraps_around() {
        let state = KeyboardState::new();

        // The ring is filled and drained, and then filled again, so that
        // the second batch lands in the slots the first batch used.
        for note in 0..CAPACITY as u8 {
            state.push(note_on(note));
        }
        assert_eq!(played(&state).len(), CAPACITY);

        for note in 0..CAPACITY as u8 {
            state.push(note_on(note));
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
        state.push(note_on(60));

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
        state.push(KeyboardEvent::NoteOn {
            note: 60,
            velocity: 0.0,
            at: 0,
        });

        let notes = played(&state);

        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].kind, MidiMsgType::NoteOff);
    }
}

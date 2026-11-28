//! The state the on-screen keyboard and the plugin share.
//!
//! Port of `juce::MidiKeyboardState`, which the JUCE build keeps in the
//! processor and shares with the editor's `juce::MidiKeyboardComponent`. The
//! processor drains the state into its own MIDI queue every block, so the
//! keyboard's notes never leave the plugin.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::process::{MIDI_QUEUE_CAPACITY, MidiMsg, MidiMsgType};

/// The number of events the queue holds.
///
/// A user cannot play more than a handful of notes between two blocks, so
/// this is generous.
const CAPACITY: usize = 64;

/// An event that is not a note.
const EMPTY: KeyboardEvent = KeyboardEvent::NoteOff { note: 0 };

/// A note the on-screen keyboard played.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum KeyboardEvent {
    /// A key was pressed.
    NoteOn {
        /// The note that was pressed.
        note: u8,
        /// How hard the key was pressed.
        velocity: f32,
    },
    /// A key was released.
    NoteOff {
        /// The note that was released.
        note: u8,
    },
}

impl KeyboardEvent {
    /// The note the event is about.
    pub(crate) fn note(&self) -> u8 {
        match self {
            KeyboardEvent::NoteOn { note, .. } | KeyboardEvent::NoteOff { note } => *note,
        }
    }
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
unsafe impl Sync for KeyboardState {}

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

            let (kind, velocity) = match event {
                KeyboardEvent::NoteOn { velocity, .. } => (MidiMsgType::NoteOn, velocity),
                KeyboardEvent::NoteOff { .. } => (MidiMsgType::NoteOff, 0.0),
            };

            queue.push(MidiMsg {
                offset: 0,
                kind,
                note: event.note() as i32,
                vel: velocity as f64,
            });

            read += 1;
            self.read.store(read, Ordering::Release);
        }
    }

    /// The number of events that were dropped because the queue was full.
    pub(crate) fn dropped(&self) -> usize {
        self.dropped.load(Ordering::Relaxed)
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

    #[test]
    fn the_events_come_out_in_the_order_they_went_in() {
        let state = KeyboardState::new();
        state.push(KeyboardEvent::NoteOn {
            note: 60,
            velocity: 1.0,
        });
        state.push(KeyboardEvent::NoteOff { note: 60 });

        let notes = played(&state);

        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].kind, MidiMsgType::NoteOn);
        assert_eq!(notes[0].note, 60);
        assert_eq!(notes[0].vel, 1.0);
        assert_eq!(notes[1].kind, MidiMsgType::NoteOff);
        assert_eq!(notes[1].note, 60);
    }

    #[test]
    fn the_notes_are_only_played_once() {
        let state = KeyboardState::new();
        state.push(KeyboardEvent::NoteOn {
            note: 60,
            velocity: 1.0,
        });

        assert_eq!(played(&state).len(), 1);
        assert_eq!(played(&state).len(), 0);
    }

    #[test]
    fn a_full_queue_drops_the_event() {
        let state = KeyboardState::new();
        for note in 0..CAPACITY as u8 {
            state.push(KeyboardEvent::NoteOn {
                note,
                velocity: 1.0,
            });
        }
        state.push(KeyboardEvent::NoteOn {
            note: 127,
            velocity: 1.0,
        });

        assert_eq!(state.dropped(), 1);
        assert_eq!(played(&state).len(), CAPACITY);
    }

    #[test]
    fn a_note_and_its_release_are_not_reordered() {
        let state = KeyboardState::new();
        for note in 0..8 {
            state.push(KeyboardEvent::NoteOn {
                note,
                velocity: 1.0,
            });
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

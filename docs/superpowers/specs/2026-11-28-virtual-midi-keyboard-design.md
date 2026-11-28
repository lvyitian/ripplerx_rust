# RipplerX — Virtual MIDI Keyboard — Design

**Date:** 2026-11-28
**Status:** Approved
**Scope:** `rust/` — the Rust / nice-plug port

## Summary

The JUCE editor has an on-screen piano keyboard at the bottom. The Rust port's editor
does not: the module documentation of `crates/rippler-plugin/src/editor/mod.rs`
explains that it was left out because it "changes the plugin's bus layout", which
would only be true if the keyboard's notes were routed through the host.

They are not. The JUCE build keeps the keyboard entirely inside the plugin:
`juce::MidiKeyboardState` is a member of the **processor**, the editor's
`juce::MidiKeyboardComponent` shares it, and the processor drains it into its own
MIDI queue every block:

```cpp
// src/PluginProcessor.cpp:689
keyboardState.processNextMidiBuffer (midiMessages, 0, buffer.getNumSamples(), true);
```

The keyboard's notes join the host's notes in the same queue and never leave the
plugin. The Rust port reproduces that: the editor writes notes into a shared
object, and the plugin's audio thread reads them and feeds them into the same
internal queue the host's notes use.

No MIDI output bus is added, the plugin's bus layout does not change, and the host
never sees the keyboard's notes.

## Decisions

| Decision | Choice | Rationale |
|---|---|---|
| Routing of the keyboard's notes | Local to the plugin | What the JUCE build does. A round trip through the host would add a MIDI output bus and change how the plugin presents itself, for no gain. |
| Transport between the editor and the plugin | A lock-free SPSC ring buffer | One producer (the GUI thread) and one consumer (the audio thread). The audio thread may not block on a mutex, and a contended lock could split a note-on from its note-off across two blocks, which would make the note inaudible. |
| Placement | A 60-point band across the bottom of the editor | The JUCE editor's layout. The editor is 650 × 485 and the keyboard occupies the bottom band, inset 10 points on the left and the right. |
| Visibility | Always visible | The JUCE build always shows it. A toggle would be a new setting and a deviation from the reference layout. |
| Note range | 24 – 100 (C0 – E6) | `keyboardComponent.setAvailableRange (24, 100)`. |
| Velocity | Always full (1.0, the crate's normalised velocity) | The JUCE editor's keyboard leaves `useMousePositionForVelocity` at its default of true, so it derives the velocity from the mouse's height: clicking near the top of a key is very quiet, and clicking the very top of it is silent, because a note on with a velocity of zero is a note off. This port always plays at full velocity, because clicking the top of a key should still make a sound. The JUCE build's velocity runs from 0 to 127, but this crate normalises it to 0 to 1, the way the host's notes are. |
| Key labels | The C keys are labelled "C0" to "C6" | The JUCE build writes the note's name on every C key, so that the octaves can be seen, and the port does too. The middle C is the third octave, the way the JUCE build has it. |
| Computer-key mappings | None | The JUCE build calls `clearKeyMappings()` in release builds. |
| Key colours | JUCE's fixed white and black, in both themes | The JUCE build does not override the key colours, so the keyboard looks the same in the light and in the dark theme. Only the pressed and hovered overlays use the theme's active colour. |
| Scaling | The keyboard is drawn in the band and scales with the editor | The JUCE build positions the keyboard once in the constructor and never resizes it, so it does not follow the editor's scale factor. That is a JUCE shortcoming, not a behaviour worth reproducing. |

## 1. The state — `crates/rippler-plugin/src/keyboard.rs`

The port of `juce::MidiKeyboardState`. It is owned by the plugin and shared with the
editor through an `Arc`.

```rust
/// A note the on-screen keyboard played.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum KeyboardEvent {
    /// A key was pressed.
    NoteOn { note: u8, velocity: f32, at: u32 },
    /// A key was released.
    NoteOff { note: u8, at: u32 },
}

/// The state the editor and the plugin share.
pub(crate) struct KeyboardState { /* ... */ }
```

`KeyboardState` holds a single-producer single-consumer ring buffer of
`KeyboardEvent`. The editor pushes; the plugin's audio thread pops.

- **Capacity 64.** A user cannot play more than a handful of notes between two
  blocks. If the ring is full the event is dropped, and the number of dropped
  events is counted. The plugin asks for the count at the start of every
  block and **clears its voices** when events were dropped: a dropped note-off
  would leave its voice sounding, so the plugin clears its voices the way a
  MIDI "all notes off" does. It cannot happen in practice.
- **The events go stale after half a second.** Each event carries the time it
  was played at, counted from the moment the state was made. The reader
  throws away the events that are more than half a second old, the way the
  JUCE build's `juce::MidiKeyboardState` does, so that the notes played
  while the host was not processing — the transport was stopped, say — are
  not all played at once when the host starts again.
- **The producer is the editor thread, the consumer is the audio thread.** The
  ring is a plain array behind an `UnsafeCell`, with a `written` and a `read`
  counter, both `AtomicUsize`. The producer publishes with a `Release` store and
  the consumer acquires with an `Acquire` load, which is the standard SPSC
  arrangement.
- **The audio thread does not allocate.** `KeyboardState::drain_into` takes the
  plugin's pre-reserved `Vec<MidiMsg>` and pushes into it, so there is no scratch
  buffer to grow.

### Draining into the plugin's queue

`RipplerX::process_block` drains the keyboard's events into `self.midi.queue` with
an offset of zero, at the same point in the block where the JUCE build merges the
keyboard's messages into the host's:

```rust
// The notes the on-screen keyboard played are added to the queue, the way
// the JUCE build merges the keyboard's messages into the host's.
self.keyboard.drain_into(&mut self.midi.queue);
```

From there the keyboard's notes are indistinguishable from the host's: they go
through the same `handle_message`, the same voice picking and the same
sustain-pedal handling.

### Releasing the notes

The editor tracks the notes it is holding down. When the editor window closes,
the widget releases them, so that closing the editor cannot leave a voice
droning. The plugin's `deactivate` clears the voices, so a deactivated plugin
has no stuck notes either.

## 2. The widget — `crates/rippler-plugin/src/editor/keyboard.rs`

Painted with `egui::Painter`. egui has no piano keyboard, so the keys are drawn
by hand.

### Geometry

The band is the bottom 60 points of the editor, inset 10 points on the left and
the right:

| Property | Value | From |
|---|---|---|
| Band | `x ∈ [10, 640]`, `y ∈ [425, 485]` | `PluginEditor.cpp:688` |
| Lowest note | 24 (C0) | `setAvailableRange (24, 100)` |
| Highest note | 100 (E6) | `setAvailableRange (24, 100)` |
| White keys | 45, each 14 points wide | derived from the range |
| Black keys | 32, each 70 % of a white key's width and 70 % of the band's height | JUCE's `blackNoteWidthRatio` and `blackNoteLengthRatio` |
| Pressed key | `theme.active` | `COLOR_ACTIVE` |
| Hovered key | `theme.active` at half the alpha | `COLOR_ACTIVE.withAlpha (0.5f)` |

The white keys are laid out from left to right across the band. The black keys
are **not** centred on the boundary between the two white keys around them:
they sit where a real piano puts them, in the groups of two and of three, which
is where the JUCE build puts them too. The geometry is computed by pure
functions so that it can be tested without a screen:

- `is_black(note)` — the black keys are the C♯, D♯, F♯, G♯ and A♯.
- `note_position(note)` — where the note's left edge is, in white key widths.
- `note_at(position, band)` — the note under a position. The black keys are only
  in the top of the band, so the white key under one is played in the lower
  part of it, the way the JUCE build plays it.
- `key_rect(note, band)` — the rectangle of a key.

### Interaction

One `ui.interact` over the whole band, and the note under the pointer is worked
out from the pointer's position. This is cheaper than 77 interactions and it
gives the drag behaviour for free.

- The pointer going down on a key sends a note-on. The press must have
  **begun** on the keyboard, so that dragging a knob across the editor does
  not play notes.
- Dragging to another key sends a note-off for the old key and a note-on for the
  new one, the way JUCE's keyboard follows the pointer.
- The pointer coming up sends a note-off.
- The pointer leaving the band while it is down sends a note-off, so a key can
  never stay pressed.

### The state the widget keeps

The widget holds the note it is holding down. The note is released when the
widget is dropped, which happens when the editor window is closed.

## 3. The editor — `crates/rippler-plugin/src/editor/mod.rs`

The panels are given the area above the keyboard and the keyboard is drawn in the
band:

```
650 × 485
┌────────────────────────────────────┐
│ logo  ☀  Vel Map  Voices ▾  ⚙  ▾   │  top bar
├────────────────────────────────────┤
│  noise   mallet   res A   coupling │
│          ▓▓▓      res B           │
├────────────────────────────────────┤
│ ░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░ │  ← 60-point band
└────────────────────────────────────┘
```

The editor's module documentation is rewritten: the paragraph that explains the
keyboard's absence, and the assumption that it would need a MIDI output bus, are
replaced by a description of how it works.

## 4. Testing

The tests are analytic, in line with the rest of the port: they assert against
the model and the geometry, not against a rendered image.

### The state

- The ring buffer is a first-in, first-out queue.
- A full ring drops the event and counts it.
- A note-on and its note-off are never reordered.

### The plugin

- A note that arrived through the keyboard state makes the plugin produce sound.
- The keyboard's note-off releases the voice, the way the host's does.

### The geometry

- The leftmost key is note 24 and the rightmost is note 100.
- There are 45 white keys.
- Every note of the keyboard can be played — the pure `note_at` function is
  tested directly, at every note's own place.
- The black keys take precedence over the white keys where they overlap, and
  the white key under a black one is played in the lower part of the band.

### The widget

egui's test harness (`egui::__run_test_ctx`) runs the widget with a synthetic
`RawInput`, so a mouse press on a key can be simulated and the note it produces
asserted. The same harness covers the drag, the release, the drag off the
keyboard and the closing of the editor.

### The layout

A test measures the height the panels need and checks that they fit in the 425
points above the keyboard, so the keyboard can never grow over them. It
measures them with the editor's own font, the way the editor draws itself.

To make the editor testable, `RipplerEditor`'s drawing is factored out of
`NiceEguiApp::ui` into a method that takes a `&mut Ui` and no `Frame`.
`egui_baseview::Frame` cannot be built outside the windowing library — its
constructor is private and it needs a renderer and a window context — so the
editor cannot be driven through the trait method in a test.

The test needs a `GuiContext`, which `nice_plug_core::context::gui::GuiContext::new`
builds from an `Arc<dyn GuiContextInner>`. That trait has seven methods, so the
test provides a fake that does nothing.

## 5. What does not change

- The plugin's bus layout: still a main input of two channels and a main output
  of two channels, with no MIDI output bus.
- The host's view of the plugin: the keyboard's notes never reach the host.
- The other 77 parameters, their identifiers and their ranges.
- The JUCE tree, which stays the reference implementation.

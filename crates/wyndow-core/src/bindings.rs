//! Precompiled binding tables, one per binding mode. The Input thread owns the
//! active one and only reads it.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::command::Command;
use crate::config::{Commands, Config, Keybinding};
use crate::keys::{Chord, Held, is_wheel, parse_chord};

/// Chords by trigger key. A lookup does not allocate.
#[derive(Clone, Debug, Default)]
pub struct Table {
    by_key: HashMap<u8, Vec<(Chord, Commands)>>,
    /// The modifier whose hold shows the workspace preview, and for how long.
    preview: Option<(u8, Duration)>,
}

impl Table {
    fn build<'a>(bindings: impl IntoIterator<Item = &'a Keybinding>) -> Table {
        let mut table = Table::default();
        for binding in bindings {
            for text in &binding.bindings {
                // The config was validated: every chord parses.
                let Ok(chord) = parse_chord(text) else {
                    continue;
                };
                let entries = table.by_key.entry(chord.key).or_default();
                // The first binding of a chord wins.
                if !entries.iter().any(|(other, _)| *other == chord) {
                    entries.push((chord, binding.commands.clone()));
                }
            }
        }
        table
    }

    /// The commands bound to `key` with these modifiers held.
    pub fn find(&self, key: u8, held: Held) -> Option<(Chord, &Commands)> {
        self.by_key
            .get(&key)?
            .iter()
            .filter(|(chord, _)| chord.matches(held))
            // A chord naming a side beats one that takes either.
            .max_by_key(|(chord, _)| chord.specificity())
            .map(|(chord, commands)| (*chord, commands))
    }

    /// Whether some wheel binding's modifiers are exactly these: only then is
    /// the mouse watched.
    pub fn wants_wheel(&self, held: Held) -> bool {
        self.by_key
            .iter()
            .filter(|(key, _)| is_wheel(**key))
            .flat_map(|(_, chords)| chords)
            .any(|(chord, _)| chord.matches(held))
    }

    pub fn preview(&self) -> Option<(u8, Duration)> {
        self.preview
    }

    pub fn is_empty(&self) -> bool {
        self.by_key.is_empty()
    }

    pub fn len(&self) -> usize {
        self.by_key.values().map(Vec::len).sum()
    }
}

/// The table in force. In a binding mode only that mode's bindings are active;
/// while paused only `wm-toggle-pause` bindings are left.
pub fn active_table(config: &Config, modes: &[String], paused: bool) -> Table {
    let bindings = modes
        .last()
        .and_then(|mode| config.binding_modes.iter().find(|m| m.name == *mode))
        .map_or(&config.keybindings, |mode| &mode.keybindings);
    if !paused {
        let mut table = Table::build(bindings);
        let preview = &config.overlays.workspace_preview;
        table.preview = preview.enabled.then(|| {
            let delay = Duration::from_millis(preview.delay_ms.into());
            (preview.key.virtual_key(), delay)
        });
        return table;
    }
    Table::build(
        bindings
            .iter()
            .chain(&config.keybindings)
            .filter(|binding| binding.commands.contains(&Command::TogglePause)),
    )
}

/// The hold of the preview's modifier, alone, as the Input thread sees it.
#[derive(Debug, Default)]
pub struct Hold {
    /// When the preview is due.
    due: Option<Instant>,
    shown: bool,
    /// The modifier is down, so further presses are its auto-repeat.
    down: bool,
}

impl Hold {
    /// The preview's modifier went down; `alone` if no other modifier is held.
    pub fn pressed(&mut self, alone: bool, delay: Duration, now: Instant) {
        if !std::mem::replace(&mut self.down, true) {
            self.due = (alone && !self.shown).then(|| now + delay);
        }
    }

    /// It went up. True if the preview is to be closed.
    pub fn released(&mut self) -> bool {
        self.down = false;
        self.due = None;
        std::mem::take(&mut self.shown)
    }

    /// Another key or the wheel: no preview for this hold. One already shown
    /// stays.
    pub fn interrupted(&mut self) {
        self.due = None;
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.due
    }

    /// True once, when the preview is to be shown.
    pub fn fire(&mut self, now: Instant) -> bool {
        if self.due.is_none_or(|due| now < due) {
            return false;
        }
        self.due = None;
        self.shown = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DELAY: Duration = Duration::from_millis(300);

    #[test]
    fn holding_alone_shows_it_and_release_closes_it() {
        let start = Instant::now();
        let mut hold = Hold::default();
        hold.pressed(true, DELAY, start);
        assert!(!hold.fire(start));
        // Auto-repeat does not put it off.
        hold.pressed(true, DELAY, start + DELAY / 2);
        assert!(hold.fire(start + DELAY));
        hold.interrupted();
        assert!(hold.released());
        assert!(!hold.released());
    }

    #[test]
    fn another_key_or_modifier_first_cancels_it() {
        let start = Instant::now();
        let mut hold = Hold::default();
        hold.pressed(true, DELAY, start);
        hold.interrupted();
        assert!(!hold.fire(start + DELAY));
        assert!(!hold.released());
        hold.pressed(false, DELAY, start);
        assert!(hold.deadline().is_none());
    }

    #[test]
    fn the_mouse_is_watched_only_for_the_wheel_modifiers() {
        let config = crate::config::load(
            "keybindings: [{commands: ['focus --next-workspace'], bindings: ['lwin+shift+wheel_down']}]",
        )
        .unwrap()
        .config;
        let table = active_table(&config, &[], false);
        assert!(table.wants_wheel(Held::LWIN | Held::LSHIFT));
        assert!(!table.wants_wheel(Held::LWIN));
        assert!(!table.wants_wheel(Held::LSHIFT));
    }
}

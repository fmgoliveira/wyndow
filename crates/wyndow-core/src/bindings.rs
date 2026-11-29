//! Precompiled binding tables, one per binding mode. The Input thread owns the
//! active one and only reads it.

use std::collections::HashMap;

use crate::command::Command;
use crate::config::{Commands, Config, Keybinding};
use crate::keys::{Chord, Held, parse_chord};

/// Chords by trigger key. A lookup does not allocate.
#[derive(Clone, Debug, Default)]
pub struct Table {
    by_key: HashMap<u8, Vec<(Chord, Commands)>>,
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
        return Table::build(bindings);
    }
    Table::build(
        bindings
            .iter()
            .chain(&config.keybindings)
            .filter(|binding| binding.commands.contains(&Command::TogglePause)),
    )
}

//! Precompiled binding tables, one per binding mode. The Input thread owns the
//! active one and only reads it.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::command::Command;
use crate::config::{Commands, Config, Keybinding};
use crate::keys::{Chord, Held, Trigger, is_wheel, parse_trigger};

/// Chords by trigger key. A lookup does not allocate.
#[derive(Clone, Debug, Default)]
pub struct Table {
    by_key: HashMap<u8, Vec<(Chord, Commands)>>,
    /// Modifiers whose being held alone runs commands, and for how long.
    holds: Vec<(Chord, Duration, Commands)>,
}

impl Table {
    fn build<'a>(bindings: impl IntoIterator<Item = &'a Keybinding>, hold_ms: u32) -> Table {
        let mut table = Table::default();
        for binding in bindings {
            for text in &binding.bindings {
                // The config was validated: every chord parses.
                let chord = match parse_trigger(text) {
                    Ok(Trigger::Press(chord)) => chord,
                    Ok(Trigger::Hold(chord, ms)) => {
                        let delay = Duration::from_millis(ms.unwrap_or(hold_ms).into());
                        if !table.holds.iter().any(|(other, ..)| *other == chord) {
                            table.holds.push((chord, delay, binding.commands.clone()));
                        }
                        continue;
                    }
                    Err(_) => continue,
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

    /// The hold bound to exactly these modifiers: how long, and what.
    pub fn hold(&self, held: Held) -> Option<(Duration, &Commands)> {
        self.holds
            .iter()
            .filter(|(chord, ..)| chord.matches(held))
            .max_by_key(|(chord, ..)| chord.specificity())
            .map(|(_, delay, commands)| (*delay, commands))
    }

    pub fn is_empty(&self) -> bool {
        self.by_key.is_empty() && self.holds.is_empty()
    }

    pub fn len(&self) -> usize {
        self.by_key.values().map(Vec::len).sum::<usize>() + self.holds.len()
    }
}

/// The table in force. In a binding mode only that mode's bindings are active;
/// while paused only `wm-toggle-pause` bindings are left.
pub fn active_table(config: &Config, modes: &[String], paused: bool) -> Table {
    let bindings = modes
        .last()
        .and_then(|mode| config.binding_modes.iter().find(|m| m.name == *mode))
        .map_or(&config.keybindings, |mode| &mode.keybindings);
    let hold_ms = config.general.hold_duration_ms;
    if !paused {
        return Table::build(bindings, hold_ms);
    }
    Table::build(
        bindings
            .iter()
            .chain(&config.keybindings)
            .filter(|binding| binding.commands.contains(&Command::TogglePause)),
        hold_ms,
    )
}

/// Whether `Esc`, pressed with `held` down while the overview is shown, closes
/// it (T48). It does with nothing but the Windows key and the modifiers of the
/// hold that opened it, unless a binding with modifiers has the chord.
pub fn overview_takes_escape(held: Held, hold: Option<Held>, bound: Option<&Chord>) -> bool {
    let others = held - (Held::LWIN | Held::RWIN | hold.unwrap_or_default());
    others.is_empty() && !bound.is_some_and(Chord::has_modifiers)
}

/// Modifiers held alone, as the Input thread sees them.
#[derive(Debug, Default)]
pub struct Hold {
    /// When the hold is due, and the modifiers it is of.
    due: Option<(Instant, Held)>,
    /// The modifiers of the hold that ran, until one of them is let go.
    ran: Option<Held>,
}

impl Hold {
    /// A modifier went down, not by auto-repeat. `delay` is that of the hold
    /// bound to `held`, the modifiers now down.
    pub fn pressed(&mut self, held: Held, delay: Option<Duration>, now: Instant) {
        if self.ran.is_none() {
            self.due = delay.map(|delay| (now + delay, held));
        }
    }

    /// A modifier went up, leaving `held`. True if the hold that ran is over.
    pub fn released(&mut self, held: Held) -> bool {
        self.due = None;
        self.ran.take_if(|ran| !held.contains(*ran)).is_some()
    }

    /// Another key or the wheel: not a hold alone. One that ran stays.
    pub fn interrupted(&mut self) {
        self.due = None;
    }

    /// The modifiers of the hold that ran, while they are held.
    pub fn running(&self) -> Option<Held> {
        self.ran
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.due.map(|(due, _)| due)
    }

    /// The held modifiers, once, when their hold is due.
    pub fn fire(&mut self, now: Instant) -> Option<Held> {
        let (_, held) = self.due.take_if(|(due, _)| now >= *due)?;
        self.ran = Some(held);
        Some(held)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DELAY: Duration = Duration::from_millis(300);

    #[test]
    fn a_hold_fires_once_and_ends_on_release() {
        let start = Instant::now();
        let mut hold = Hold::default();
        hold.pressed(Held::LWIN, Some(DELAY), start);
        assert_eq!(hold.fire(start), None);
        assert_eq!(hold.fire(start + DELAY), Some(Held::LWIN));
        assert_eq!(hold.fire(start + DELAY), None);
        // A further modifier and its release leave it running.
        hold.pressed(Held::LWIN | Held::LSHIFT, Some(DELAY), start);
        assert!(hold.deadline().is_none());
        assert!(!hold.released(Held::LWIN));
        assert!(hold.released(Held::empty()));
        assert!(!hold.released(Held::empty()));
    }

    #[test]
    fn escape_is_the_overviews_unless_modifiers_say_otherwise() {
        let chord = |text: &str| crate::keys::parse_chord(text).unwrap();
        let takes = overview_takes_escape;
        assert!(takes(Held::empty(), None, None));
        // Held open by the Windows key, or by another modifier.
        assert!(takes(Held::LWIN, Some(Held::LWIN), None));
        assert!(takes(Held::LALT, Some(Held::LALT), None));
        // Task Manager, and a binding with modifiers, keep it.
        assert!(!takes(Held::LCTRL | Held::LSHIFT, None, None));
        assert!(!takes(Held::LWIN, None, Some(&chord("lwin+escape"))));
        // A bare binding, as one that leaves a binding mode, waits its turn.
        assert!(takes(Held::empty(), None, Some(&chord("escape"))));
    }

    #[test]
    fn another_key_first_cancels_it() {
        let start = Instant::now();
        let mut hold = Hold::default();
        hold.pressed(Held::LWIN, Some(DELAY), start);
        hold.interrupted();
        assert_eq!(hold.fire(start + DELAY), None);
        assert!(!hold.released(Held::empty()));
    }

    #[test]
    fn holds_take_their_own_or_the_configured_duration() {
        let config = crate::config::load(
            "general: {hold_duration_ms: 500}
keybindings:
  - {commands: ['toggle-overview'], bindings: ['lwin..']}
  - {commands: ['wm-redraw'], bindings: ['lwin+lshift..80']}",
        )
        .unwrap()
        .config;
        let table = active_table(&config, &[], false);
        let delay = |held| table.hold(held).map(|(delay, _)| delay.as_millis());
        assert_eq!(delay(Held::LWIN), Some(500));
        assert_eq!(delay(Held::LWIN | Held::LSHIFT), Some(80));
        assert_eq!(delay(Held::LSHIFT), None);
        assert!(crate::keys::parse_trigger("lwin+a..").is_err());
        assert!(crate::keys::parse_trigger("lwin..soon").is_err());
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

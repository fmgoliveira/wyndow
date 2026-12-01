//! Whether a top-level window is one a window manager should touch.
//!
//! The checks on styles and owners follow GlazeWM:
//! <https://github.com/glzr-io/glazewm/blob/5709ad0a3c7c386bbc3e38166a865ffc12937515/packages/wm/src/commands/window/manage_window.rs>

#[derive(Clone, Copy, Debug, Default)]
pub struct Facts {
    pub visible: bool,
    /// `DWMWA_CLOAKED` is not zero.
    pub cloaked: bool,
    pub child: bool,
    pub tool_window: bool,
    /// `WS_EX_NOACTIVATE`: it cannot be focused.
    pub no_activate: bool,
    pub caption: bool,
    pub resizable: bool,
    /// Exactly the size of a monitor and not click-through, and not the
    /// desktop: a game or player in borderless fullscreen.
    pub fills_monitor: bool,
    pub owned: bool,
    pub owner_visible: bool,
    /// Higher integrity than ours: it cannot be moved (P3).
    pub elevated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Manage,
    Leave,
    /// Would be managed if it were not elevated; logged once.
    Elevated,
}

/// In words, what decides [`manageable`]'s verdict: the first thing against.
pub fn reason(facts: Facts) -> &'static str {
    [
        (!facts.visible, "it is not visible"),
        (
            facts.cloaked,
            "it is cloaked, as on another virtual desktop",
        ),
        (facts.child, "it is a child window"),
        (facts.tool_window, "it is a tool window (WS_EX_TOOLWINDOW)"),
        (facts.no_activate, "it cannot be focused (WS_EX_NOACTIVATE)"),
        (
            !facts.caption && !facts.resizable && !facts.fills_monitor,
            "it has neither a title bar nor a resizable border, and does not fill a monitor",
        ),
        (
            facts.owned && facts.owner_visible,
            "it is a dialog of a visible window",
        ),
        (
            facts.owned && !facts.caption,
            "it is owned and has no title bar, as menus and popups are",
        ),
        (facts.elevated, "it is elevated and Wyndow is not (P3)"),
    ]
    .into_iter()
    .find(|(against, _)| *against)
    .map_or("nothing speaks against managing it", |(_, why)| why)
}

pub fn manageable(facts: Facts) -> Verdict {
    let candidate = facts.visible
        && !facts.cloaked
        && !facts.child
        && !facts.tool_window
        && !facts.no_activate
        && (facts.caption || facts.resizable || facts.fills_monitor)
        // An owned window is a dialog of its owner, unless the owner is hidden.
        && !(facts.owned && facts.owner_visible)
        // Owned windows without a title bar are menus and popups.
        && !(facts.owned && !facts.caption);
    match (candidate, facts.elevated) {
        (false, _) => Verdict::Leave,
        (true, true) => Verdict::Elevated,
        (true, false) => Verdict::Manage,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NORMAL: Facts = Facts {
        visible: true,
        cloaked: false,
        child: false,
        tool_window: false,
        no_activate: false,
        caption: true,
        resizable: true,
        fills_monitor: false,
        owned: false,
        owner_visible: false,
        elevated: false,
    };

    #[test]
    fn normal_windows() {
        assert_eq!(manageable(NORMAL), Verdict::Manage);
        let fixed = Facts {
            resizable: false,
            ..NORMAL
        };
        assert_eq!(manageable(fixed), Verdict::Manage);
        let borderless = Facts {
            caption: false,
            ..NORMAL
        };
        assert_eq!(manageable(borderless), Verdict::Manage);
    }

    #[test]
    fn borderless_fullscreen_is_managed() {
        let game = Facts {
            caption: false,
            resizable: false,
            fills_monitor: true,
            ..NORMAL
        };
        assert_eq!(manageable(game), Verdict::Manage);
        let overlay = Facts {
            tool_window: true,
            ..game
        };
        assert_eq!(manageable(overlay), Verdict::Leave);
    }

    #[test]
    fn tool_hidden_and_popup_windows_are_left() {
        for facts in [
            Facts {
                tool_window: true,
                ..NORMAL
            },
            Facts {
                visible: false,
                ..NORMAL
            },
            Facts {
                cloaked: true,
                ..NORMAL
            },
            Facts {
                child: true,
                ..NORMAL
            },
            Facts {
                no_activate: true,
                ..NORMAL
            },
            Facts {
                caption: false,
                resizable: false,
                ..NORMAL
            },
        ] {
            assert_eq!(manageable(facts), Verdict::Leave, "{facts:?}");
        }
    }

    #[test]
    fn owned_dialogs() {
        let dialog = Facts {
            owned: true,
            owner_visible: true,
            ..NORMAL
        };
        assert_eq!(manageable(dialog), Verdict::Leave);
        let orphan = Facts {
            owner_visible: false,
            ..dialog
        };
        assert_eq!(manageable(orphan), Verdict::Manage);
        let menu = Facts {
            caption: false,
            ..orphan
        };
        assert_eq!(manageable(menu), Verdict::Leave);
    }

    #[test]
    fn every_window_left_has_a_reason() {
        assert_eq!(reason(NORMAL), "nothing speaks against managing it");
        let tool = Facts {
            tool_window: true,
            ..NORMAL
        };
        assert!(reason(tool).contains("tool window"));
    }

    #[test]
    fn elevated_windows() {
        let elevated = Facts {
            elevated: true,
            ..NORMAL
        };
        assert_eq!(manageable(elevated), Verdict::Elevated);
        let elevated_tool = Facts {
            tool_window: true,
            ..elevated
        };
        assert_eq!(manageable(elevated_tool), Verdict::Leave);
    }
}

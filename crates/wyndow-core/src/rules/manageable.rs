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

pub fn manageable(facts: Facts) -> Verdict {
    let candidate = facts.visible
        && !facts.cloaked
        && !facts.child
        && !facts.tool_window
        && !facts.no_activate
        && (facts.caption || facts.resizable)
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

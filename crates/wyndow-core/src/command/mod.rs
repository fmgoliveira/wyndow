//! Command AST and the parser for GlazeWM command syntax plus Wyndow's additions
//! (`docs/CONFIG.md#commands`). Shared by the config, keybindings and IPC.

mod exec;

use std::str::FromStr;

pub use exec::{Action, execute};

use crate::geom::{Direction, Length};

/// Which workspace a `focus` or `move` command points at.
#[derive(Clone, Debug, PartialEq)]
pub enum WorkspaceTarget {
    Name(String),
    NextActive,
    PrevActive,
    Next,
    Prev,
    Recent,
}

/// A signed resize step: `+2%`, `-10px`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Delta {
    pub negative: bool,
    pub amount: Length,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    FocusDirection(Direction),
    FocusWorkspace(WorkspaceTarget),
    MoveDirection(Direction),
    MoveToWorkspace(WorkspaceTarget),
    MoveToScratchpad(String),
    MoveWorkspace(Direction),
    Resize {
        width: Option<Delta>,
        height: Option<Delta>,
    },
    ToggleFloating {
        centered: Option<bool>,
    },
    SetFloating {
        centered: Option<bool>,
    },
    ToggleTiling,
    SetTiling,
    ToggleSticky,
    SetSticky {
        on: bool,
    },
    ToggleFullscreen,
    ToggleMinimized,
    Close,
    Ignore,
    ToggleTilingDirection,
    EnableBindingMode(String),
    DisableBindingMode(String),
    TogglePause,
    /// Shows or closes the workspace overview.
    ToggleOverview,
    Exit,
    ReloadConfig,
    Redraw,
    CycleFocus,
    ShellExec(String),
    Presel(Direction),
    PreselCancel,
    Equalize,
    Rotate,
    ToggleLayout(LayoutKind),
    Scroll(ScrollTarget),
    ToggleScratchpad(String),
    Settle(SettleArgs),
    SetAnimation(AnimationMode),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LayoutKind {
    Tree,
    Scroll,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScrollTarget {
    Direction(Direction),
    ToFocused,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SettleArgs {
    pub ms: u32,
    pub max: Option<u32>,
    pub enforce: Option<u32>,
    pub retries: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AnimationMode {
    Proxy,
    Direct,
    None,
}

#[derive(Debug, PartialEq, thiserror::Error)]
pub enum ParseError {
    #[error("empty command")]
    Empty,
    #[error("unknown command `{0}`")]
    Unknown(String),
    #[error("`{command}`: {message}")]
    Invalid { command: String, message: String },
}

/// `--name value` and `--flag` arguments of one command.
struct Args<'a> {
    command: &'a str,
    flags: Vec<(&'a str, Option<&'a str>)>,
    positional: Vec<&'a str>,
}

impl<'a> Args<'a> {
    fn new(command: &'a str, tokens: &[&'a str]) -> Self {
        let mut flags = Vec::new();
        let mut positional = Vec::new();
        let mut rest = tokens.iter().copied().peekable();
        while let Some(token) = rest.next() {
            if let Some(name) = token.strip_prefix("--") {
                // A value is anything that is not another `--flag`; `-2%` is a value.
                let value = rest.next_if(|next| !next.starts_with("--"));
                flags.push((name, value));
            } else {
                positional.push(token);
            }
        }
        Self {
            command,
            flags,
            positional,
        }
    }

    fn error(&self, message: impl Into<String>) -> ParseError {
        ParseError::Invalid {
            command: self.command.to_owned(),
            message: message.into(),
        }
    }

    fn take(&mut self, name: &str) -> Option<Option<&'a str>> {
        let index = self.flags.iter().position(|(flag, _)| *flag == name)?;
        Some(self.flags.remove(index).1)
    }

    fn value(&mut self, name: &str) -> Result<Option<&'a str>, ParseError> {
        match self.take(name) {
            None => Ok(None),
            Some(Some(value)) => Ok(Some(value)),
            Some(None) => Err(self.error(format!("`--{name}` needs a value"))),
        }
    }

    fn required(&mut self, name: &str) -> Result<&'a str, ParseError> {
        self.value(name)?
            .ok_or_else(|| self.error(format!("missing `--{name}`")))
    }

    fn switch(&mut self, name: &str) -> Result<Option<bool>, ParseError> {
        match self.take(name) {
            None => Ok(None),
            Some(None | Some("true")) => Ok(Some(true)),
            Some(Some("false")) => Ok(Some(false)),
            Some(Some(other)) => {
                Err(self.error(format!("`--{name}` takes true or false, not `{other}`")))
            }
        }
    }

    fn direction(&mut self, name: &str) -> Result<Option<Direction>, ParseError> {
        match self.value(name)? {
            None => Ok(None),
            Some(value) => value.parse().map(Some).map_err(|_| {
                self.error(format!(
                    "`{value}` is not a direction (left, right, up, down)"
                ))
            }),
        }
    }

    fn number(&mut self, name: &str) -> Result<Option<u32>, ParseError> {
        match self.value(name)? {
            None => Ok(None),
            Some(value) => value
                .parse()
                .map(Some)
                .map_err(|_| self.error(format!("`{value}` is not a number"))),
        }
    }

    fn delta(&mut self, name: &str) -> Result<Option<Delta>, ParseError> {
        let Some(value) = self.value(name)? else {
            return Ok(None);
        };
        let (negative, magnitude) = match value.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, value.strip_prefix('+').unwrap_or(value)),
        };
        let amount = magnitude
            .parse()
            .map_err(|_| self.error(format!("`{value}` is not a length such as +2% or -10px")))?;
        Ok(Some(Delta { negative, amount }))
    }

    fn positional(&mut self, what: &str) -> Result<&'a str, ParseError> {
        if self.positional.is_empty() {
            return Err(self.error(format!("missing {what}")));
        }
        Ok(self.positional.remove(0))
    }

    fn finish(self, command: Command) -> Result<Command, ParseError> {
        if let Some((flag, _)) = self.flags.first() {
            return Err(self.error(format!("unknown argument `--{flag}`")));
        }
        if let Some(extra) = self.positional.first() {
            return Err(self.error(format!("unexpected `{extra}`")));
        }
        Ok(command)
    }
}

/// Splits a `shell-exec` line into the program and its arguments, as GlazeWM
/// does: a quoted program, else a first word without a path separator, else the
/// shortest run of words naming a file.
/// <https://github.com/glzr-io/glazewm/blob/5709ad0a3c7c386bbc3e38166a865ffc12937515/packages/wm/src/commands/general/shell_exec.rs>
pub fn split_program(line: &str, is_file: impl Fn(&str) -> bool) -> Option<(String, String)> {
    let line = line.trim();
    if let Some(rest) = line.strip_prefix('"') {
        let (program, arguments) = rest.split_once('"')?;
        return Some((program.to_owned(), arguments.trim().to_owned()));
    }
    let words: Vec<&str> = line.split_whitespace().collect();
    let first = words.first()?;
    if !first.contains(['/', '\\']) {
        return Some(((*first).to_owned(), words[1..].join(" ")));
    }
    (1..=words.len()).find_map(|count| {
        let program = words[..count].join(" ");
        is_file(&program).then(|| (program, words[count..].join(" ")))
    })
}

impl FromStr for Command {
    type Err = ParseError;

    fn from_str(input: &str) -> Result<Self, ParseError> {
        let input = input.trim();
        let (name, rest) = input
            .split_once(char::is_whitespace)
            .map_or((input, ""), |(name, rest)| (name, rest.trim_start()));
        if name.is_empty() {
            return Err(ParseError::Empty);
        }
        // `shell-exec` takes the rest of the line verbatim.
        if name == "shell-exec" {
            if rest.is_empty() {
                return Err(ParseError::Invalid {
                    command: input.to_owned(),
                    message: "missing the program to run".into(),
                });
            }
            return Ok(Command::ShellExec(rest.to_owned()));
        }

        let tokens: Vec<&str> = rest.split_whitespace().collect();
        let mut args = Args::new(input, &tokens);
        let command = match name {
            "focus" => {
                if let Some(direction) = args.direction("direction")? {
                    Command::FocusDirection(direction)
                } else {
                    Command::FocusWorkspace(workspace_target(&mut args)?)
                }
            }
            "move" => {
                if let Some(direction) = args.direction("direction")? {
                    Command::MoveDirection(direction)
                } else if let Some(name) = args.value("scratchpad")? {
                    Command::MoveToScratchpad(name.to_owned())
                } else {
                    Command::MoveToWorkspace(workspace_target(&mut args)?)
                }
            }
            "move-workspace" => Command::MoveWorkspace(
                args.direction("direction")?
                    .ok_or_else(|| args.error("missing `--direction`"))?,
            ),
            "resize" => {
                let width = args.delta("width")?;
                let height = args.delta("height")?;
                if width.is_none() && height.is_none() {
                    return Err(args.error("needs `--width` or `--height`"));
                }
                Command::Resize { width, height }
            }
            "toggle-floating" => Command::ToggleFloating {
                centered: args.switch("centered")?,
            },
            "set-floating" => Command::SetFloating {
                centered: args.switch("centered")?,
            },
            "toggle-tiling" => Command::ToggleTiling,
            "set-tiling" => Command::SetTiling,
            "toggle-sticky" => Command::ToggleSticky,
            "set-sticky" => Command::SetSticky {
                on: args.switch("off")? != Some(true),
            },
            "toggle-fullscreen" => Command::ToggleFullscreen,
            "toggle-minimized" => Command::ToggleMinimized,
            "close" => Command::Close,
            "ignore" => Command::Ignore,
            "toggle-tiling-direction" => Command::ToggleTilingDirection,
            "wm-enable-binding-mode" => {
                Command::EnableBindingMode(args.required("name")?.to_owned())
            }
            "wm-disable-binding-mode" => {
                Command::DisableBindingMode(args.required("name")?.to_owned())
            }
            "wm-toggle-pause" => Command::TogglePause,
            "toggle-overview" => Command::ToggleOverview,
            "wm-exit" => Command::Exit,
            "wm-reload-config" => Command::ReloadConfig,
            "wm-redraw" => Command::Redraw,
            "wm-cycle-focus" => Command::CycleFocus,
            "presel" => {
                if args.switch("cancel")? == Some(true) {
                    Command::PreselCancel
                } else {
                    Command::Presel(
                        args.direction("direction")?
                            .ok_or_else(|| args.error("needs `--direction` or `--cancel`"))?,
                    )
                }
            }
            "equalize" => Command::Equalize,
            "rotate" => Command::Rotate,
            "toggle-layout" => match args.positional("`tree` or `scroll`")? {
                "tree" => Command::ToggleLayout(LayoutKind::Tree),
                "scroll" => Command::ToggleLayout(LayoutKind::Scroll),
                other => return Err(args.error(format!("`{other}` is not `tree` or `scroll`"))),
            },
            "scroll" => {
                if args.switch("to-focused")? == Some(true) {
                    Command::Scroll(ScrollTarget::ToFocused)
                } else {
                    match args.direction("direction")? {
                        Some(direction @ (Direction::Left | Direction::Right)) => {
                            Command::Scroll(ScrollTarget::Direction(direction))
                        }
                        _ => {
                            return Err(
                                args.error("needs `--direction left|right` or `--to-focused`")
                            );
                        }
                    }
                }
            }
            "toggle-scratchpad" => Command::ToggleScratchpad(args.required("name")?.to_owned()),
            "settle" => Command::Settle(SettleArgs {
                ms: args
                    .number("ms")?
                    .ok_or_else(|| args.error("missing `--ms`"))?,
                max: args.number("max")?,
                enforce: args.number("enforce")?,
                retries: args.number("retries")?,
            }),
            "set-animation" => match args.positional("`proxy`, `direct` or `none`")? {
                "proxy" => Command::SetAnimation(AnimationMode::Proxy),
                "direct" => Command::SetAnimation(AnimationMode::Direct),
                "none" => Command::SetAnimation(AnimationMode::None),
                other => {
                    return Err(args.error(format!("`{other}` is not proxy, direct or none")));
                }
            },
            other => return Err(ParseError::Unknown(other.to_owned())),
        };
        args.finish(command)
    }
}

fn workspace_target(args: &mut Args<'_>) -> Result<WorkspaceTarget, ParseError> {
    if let Some(name) = args.value("workspace")? {
        return Ok(WorkspaceTarget::Name(name.to_owned()));
    }
    let targets = [
        ("next-active-workspace", WorkspaceTarget::NextActive),
        ("prev-active-workspace", WorkspaceTarget::PrevActive),
        ("next-workspace", WorkspaceTarget::Next),
        ("prev-workspace", WorkspaceTarget::Prev),
        ("recent-workspace", WorkspaceTarget::Recent),
    ];
    for (flag, target) in targets {
        if args.switch(flag)? == Some(true) {
            return Ok(target);
        }
    }
    Err(args.error("needs `--direction` or a workspace argument"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(input: &str) -> Command {
        input.parse().unwrap_or_else(|error| panic!("{error}"))
    }

    #[test]
    fn parses_every_documented_command() {
        for input in [
            "focus --direction left",
            "focus --workspace 3",
            "focus --next-active-workspace",
            "focus --prev-active-workspace",
            "focus --next-workspace",
            "focus --prev-workspace",
            "focus --recent-workspace",
            "move --direction up",
            "move --workspace 9",
            "move --scratchpad term",
            "move-workspace --direction down",
            "resize --width -2%",
            "resize --height +10px --width 5%",
            "toggle-floating",
            "toggle-floating --centered",
            "set-floating --centered false",
            "toggle-tiling",
            "set-tiling",
            "toggle-sticky",
            "set-sticky",
            "set-sticky --off",
            "toggle-fullscreen",
            "toggle-minimized",
            "close",
            "ignore",
            "toggle-tiling-direction",
            "wm-enable-binding-mode --name resize",
            "wm-disable-binding-mode --name resize",
            "wm-toggle-pause",
            "toggle-overview",
            "wm-exit",
            "wm-reload-config",
            "wm-redraw",
            "wm-cycle-focus",
            "presel --direction right",
            "presel --cancel",
            "equalize",
            "rotate",
            "toggle-layout scroll",
            "scroll --direction right",
            "scroll --to-focused",
            "toggle-scratchpad --name term",
            "settle --ms 200 --max 900 --enforce 2000 --retries 3",
            "set-animation none",
        ] {
            parse(input);
        }
    }

    #[test]
    fn negative_values_are_not_flags() {
        let Command::Resize {
            width: Some(delta),
            height: None,
        } = parse("resize --width -2%")
        else {
            panic!("wrong command");
        };
        assert!(delta.negative);
        assert_eq!(delta.amount, Length::Percent(2.0));
    }

    #[test]
    fn shell_exec_keeps_the_line_verbatim() {
        assert_eq!(
            parse("shell-exec taskkill /IM  Raycast.exe /F"),
            Command::ShellExec("taskkill /IM  Raycast.exe /F".into())
        );
    }

    #[test]
    fn splits_the_program_from_its_arguments() {
        let split =
            |line: &str| split_program(line, |path| path == r"C:\Program Files\Git\git-bash.exe");
        let pair = |a: &str, b: &str| Some((a.to_owned(), b.to_owned()));
        assert_eq!(
            split("taskkill /IM Raycast.exe /F"),
            pair("taskkill", "/IM Raycast.exe /F")
        );
        assert_eq!(split(r#""C:\a b\c.exe" -x"#), pair(r"C:\a b\c.exe", "-x"));
        assert_eq!(
            split(r"C:\Program Files\Git\git-bash.exe --cd=x"),
            pair(r"C:\Program Files\Git\git-bash.exe", "--cd=x")
        );
        assert_eq!(split(r"C:\nope\x.exe"), None);
        assert_eq!(split("  "), None);
        assert_eq!(split("\"unterminated"), None);
    }

    #[test]
    fn rejects_bad_commands() {
        assert_eq!(
            "frobnicate".parse::<Command>(),
            Err(ParseError::Unknown("frobnicate".into()))
        );
        for input in [
            "focus --direction north",
            "focus",
            "resize",
            "resize --width big",
            "close --now",
            "shell-exec",
            "wm-enable-binding-mode",
        ] {
            assert!(input.parse::<Command>().is_err(), "{input} should fail");
        }
    }
}

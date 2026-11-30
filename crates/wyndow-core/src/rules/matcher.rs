//! GlazeWM's matchers, compiled once. Matching is case-sensitive.

use crate::command::Command;
use crate::config::Commands;

/// A compiled expression (`regex-lite`: the `regex` syntax without Unicode
/// classes).
#[derive(Clone, Debug)]
pub struct Regex(regex_lite::Regex);

impl Regex {
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl Regex {
    pub fn new(source: &str) -> Result<Regex, String> {
        regex_lite::Regex::new(source)
            .map(Regex)
            .map_err(|error| error.to_string())
    }

    fn is_match(&self, value: &str) -> bool {
        self.0.is_match(value)
    }
}

#[derive(Clone, Debug)]
pub enum Pattern {
    Equals(String),
    Includes(String),
    NotEquals(String),
    Regex(Regex),
    NotRegex(Regex),
    /// An expression that did not compile (D24).
    Never,
}

impl Pattern {
    /// The pattern, and why it never matches if the expression is invalid.
    pub fn regex(source: &str, negated: bool) -> (Pattern, Option<String>) {
        match Regex::new(source) {
            Ok(regex) if negated => (Pattern::NotRegex(regex), None),
            Ok(regex) => (Pattern::Regex(regex), None),
            Err(problem) => (Pattern::Never, Some(problem)),
        }
    }

    pub fn is_match(&self, value: &str) -> bool {
        match self {
            Pattern::Equals(text) => value == text,
            Pattern::Includes(text) => value.contains(text.as_str()),
            Pattern::NotEquals(text) => value != text,
            Pattern::Regex(regex) => regex.is_match(value),
            Pattern::NotRegex(regex) => !regex.is_match(value),
            Pattern::Never => false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct WindowFacts<'a> {
    /// Executable file stem, without `.exe`.
    pub process: &'a str,
    pub class: &'a str,
    pub title: &'a str,
}

/// One `match` entry: every key it sets must match.
#[derive(Clone, Debug, Default)]
pub struct Matcher {
    pub process: Option<Pattern>,
    pub class: Option<Pattern>,
    pub title: Option<Pattern>,
}

impl Matcher {
    pub fn is_empty(&self) -> bool {
        self.process.is_none() && self.class.is_none() && self.title.is_none()
    }

    /// As `process equals "zen", title regex ".*"`.
    pub fn describe(&self) -> String {
        [
            ("process", &self.process),
            ("class", &self.class),
            ("title", &self.title),
        ]
        .into_iter()
        .filter_map(|(key, pattern)| {
            let (how, what) = match pattern.as_ref()? {
                Pattern::Equals(text) => ("equals", text.as_str()),
                Pattern::Includes(text) => ("includes", text.as_str()),
                Pattern::NotEquals(text) => ("not_equals", text.as_str()),
                Pattern::Regex(regex) => ("regex", regex.as_str()),
                Pattern::NotRegex(regex) => ("not_regex", regex.as_str()),
                Pattern::Never => ("invalid regex", ""),
            };
            Some(format!("{key} {how} {what:?}"))
        })
        .collect::<Vec<_>>()
        .join(", ")
    }

    pub fn is_match(&self, window: WindowFacts<'_>) -> bool {
        !self.is_empty()
            && [
                (&self.process, window.process),
                (&self.class, window.class),
                (&self.title, window.title),
            ]
            .into_iter()
            .all(|(pattern, value)| pattern.as_ref().is_none_or(|p| p.is_match(value)))
    }
}

#[derive(Clone, Debug)]
pub struct WindowRule {
    pub commands: Commands,
    /// The rule matches when any of these does.
    pub matchers: Vec<Matcher>,
}

impl WindowRule {
    pub fn is_match(&self, window: WindowFacts<'_>) -> bool {
        self.matchers.iter().any(|matcher| matcher.is_match(window))
    }

    pub fn ignores(&self) -> bool {
        self.commands.contains(&Command::Ignore)
    }
}

/// The commands to run on a window, as `(rule index, command)`. A matching
/// `ignore` rule wins over everything; otherwise every matching rule's commands
/// run in order.
pub fn matching_commands<'a>(
    rules: &'a [WindowRule],
    window: WindowFacts<'_>,
) -> Vec<(usize, &'a Command)> {
    let matching: Vec<(usize, &WindowRule)> = rules
        .iter()
        .enumerate()
        .filter(|(_, rule)| rule.is_match(window))
        .collect();
    if let Some((index, rule)) = matching.iter().find(|(_, rule)| rule.ignores()) {
        return rule
            .commands
            .iter()
            .filter(|command| **command == Command::Ignore)
            .map(|command| (*index, command))
            .collect();
    }
    matching
        .into_iter()
        .flat_map(|(index, rule)| rule.commands.iter().map(move |command| (index, command)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(command: Command, matcher: Matcher) -> WindowRule {
        WindowRule {
            commands: vec![command].into(),
            matchers: vec![matcher],
        }
    }

    fn window<'a>(process: &'a str, title: &'a str) -> WindowFacts<'a> {
        WindowFacts {
            process,
            class: "Class",
            title,
        }
    }

    #[test]
    fn all_keys_of_a_matcher_must_match() {
        let matcher = Matcher {
            process: Some(Pattern::Equals("zebar".into())),
            class: None,
            title: Some(Pattern::Includes("bar".into())),
        };
        assert!(matcher.is_match(window("zebar", "a bar")));
        assert!(!matcher.is_match(window("Zebar", "a bar")));
        assert!(!matcher.is_match(window("zebar", "other")));
        assert!(!Matcher::default().is_match(window("zebar", "a bar")));
    }

    /// The expressions of the reference config, and the two that D24 is about.
    #[test]
    fn reference_expressions() {
        let matches = |source: &str, value: &str| Pattern::regex(source, false).0.is_match(value);
        assert!(matches("[Pp]icture.in.[Pp]icture", "Picture-in-Picture"));
        assert!(matches(
            r"HwndWrapper\[PowerToys\.PowerAccent.*?\]",
            "HwndWrapper[PowerToys.PowerAccent;;1f]"
        ));
        assert!(matches(r".*? - Peek", "photo.png - Peek"));
        assert!(!matches(r".*? - Peek", "Peekaboo"));
        assert!(matches("spacedesk*", "spacedesk viewer"));
        for (source, negated) in [
            ("*Properties", false),
            ("* Remote Desktop Connection", false),
            ("*", true),
        ] {
            let (pattern, problem) = Pattern::regex(source, negated);
            assert!(problem.is_some(), "{source}");
            for value in ["", "x Properties", "pc - Remote Desktop Connection"] {
                assert!(!pattern.is_match(value), "{source} {value}");
            }
        }
        let excel = Pattern::regex("XLMAIN", true).0;
        assert!(excel.is_match("NUIDialog"));
        assert!(!excel.is_match("XLMAIN"));
    }

    #[test]
    fn ignore_wins() {
        let any = Matcher {
            process: Some(Pattern::NotEquals("x".into())),
            ..Matcher::default()
        };
        let rules = [
            rule(Command::ToggleTiling, any.clone()),
            rule(Command::Ignore, any.clone()),
            rule(Command::Close, any),
        ];
        let commands = matching_commands(&rules, window("a", "t"));
        assert_eq!(commands, vec![(1, &Command::Ignore)]);
        let commands = matching_commands(&rules[..1], window("a", "t"));
        assert_eq!(commands, vec![(0, &Command::ToggleTiling)]);
        assert!(matching_commands(&rules, window("x", "t")).is_empty());
    }
}

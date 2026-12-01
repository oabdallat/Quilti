//! Which windows float instead of tiling.
//!
//! Like COSMIC: dialogs (a parent or the modal hint), fixed-size windows
//! (min == max), and user-listed app ids / titles always float.

use regex::RegexSet;

/// What the compositor knows about a toplevel when deciding where it goes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowInfo {
    pub app_id: String,
    pub title: String,
    pub has_parent: bool,
    pub modal: bool,
    pub min_size: Option<(i32, i32)>,
    pub max_size: Option<(i32, i32)>,
}

/// User-configured "never tile" rules (regular expressions).
#[derive(Debug, Clone)]
pub struct FloatRules {
    app_ids: RegexSet,
    titles: RegexSet,
}

impl Default for FloatRules {
    fn default() -> Self {
        FloatRules {
            app_ids: RegexSet::empty(),
            titles: RegexSet::empty(),
        }
    }
}

impl FloatRules {
    pub fn new(app_ids: &[&str], titles: &[&str]) -> Result<FloatRules, regex::Error> {
        Ok(FloatRules {
            app_ids: RegexSet::new(app_ids)?,
            titles: RegexSet::new(titles)?,
        })
    }
}

pub fn should_float(info: &WindowInfo, rules: &FloatRules) -> bool {
    let fixed_size = match (info.min_size, info.max_size) {
        (Some(min), Some(max)) => min == max && min.0 > 0 && min.1 > 0,
        _ => false,
    };
    info.has_parent
        || info.modal
        || fixed_size
        || rules.app_ids.is_match(&info.app_id)
        || rules.titles.is_match(&info.title)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> WindowInfo {
        WindowInfo {
            app_id: "org.kde.konsole".into(),
            title: "Konsole".into(),
            ..Default::default()
        }
    }

    #[test]
    fn dialog_rules() {
        let rules = FloatRules::new(&["^pavucontrol$"], &["^Picture-in-Picture$"]).unwrap();
        assert!(!should_float(&info(), &rules));
        assert!(should_float(
            &WindowInfo {
                has_parent: true,
                ..info()
            },
            &rules
        ));
        assert!(should_float(
            &WindowInfo {
                modal: true,
                ..info()
            },
            &rules
        ));
        assert!(should_float(
            &WindowInfo {
                min_size: Some((300, 200)),
                max_size: Some((300, 200)),
                ..info()
            },
            &rules
        ));
        // A min size alone, or min == max == 0 (unset), doesn't make a dialog.
        assert!(!should_float(
            &WindowInfo {
                min_size: Some((300, 200)),
                ..info()
            },
            &rules
        ));
        assert!(!should_float(
            &WindowInfo {
                min_size: Some((0, 0)),
                max_size: Some((0, 0)),
                ..info()
            },
            &rules
        ));
        assert!(should_float(
            &WindowInfo {
                app_id: "pavucontrol".into(),
                ..info()
            },
            &rules
        ));
        assert!(should_float(
            &WindowInfo {
                title: "Picture-in-Picture".into(),
                ..info()
            },
            &rules
        ));
    }

    #[test]
    fn bad_regex_is_an_error() {
        assert!(FloatRules::new(&["("], &[]).is_err());
    }
}

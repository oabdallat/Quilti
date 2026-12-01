//! `~/.config/quilti/config.toml`.
//!
//! Every field has a default, unknown keys only warn, and a broken file never
//! stops Quilti from starting: it logs the error and uses the defaults.

use std::path::PathBuf;

use serde::Deserialize;

use crate::{
    bindings::Binding,
    input::{Action, default_bindings},
};

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub general: General,
    pub keyboard: Keyboard,
    pub float_rules: FloatRulesConfig,
    /// Extra or replacement bindings: `"Super+B" = "spawn firefox"`, `"none"` removes.
    pub bindings: std::collections::BTreeMap<String, String>,
    /// Commands run once at start-up.
    pub autostart: Vec<String>,
    /// Per-monitor settings, `[[output]]` tables matched by connector name.
    pub output: Vec<OutputConfig>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(default)]
pub struct OutputConfig {
    /// Connector name, e.g. `eDP-1`, `DP-2`, `HDMI-A-1`.
    pub name: String,
    /// `WIDTHxHEIGHT` or `WIDTHxHEIGHT@HZ`; the monitor's preferred mode if unset.
    pub mode: Option<String>,
    /// 1.0, 1.25, 1.5, 2.0, …
    pub scale: Option<f64>,
    /// Top-left corner in the global (logical) space; left-to-right if unset.
    pub position: Option<[i32; 2]>,
    pub enabled: bool,
}

impl Default for OutputConfig {
    fn default() -> Self {
        OutputConfig {
            name: String::new(),
            mode: None,
            scale: None,
            position: None,
            enabled: true,
        }
    }
}

/// `"2560x1440@144"` → (2560, 1440, Some(144000 mHz)); `"1920x1080"` → no refresh.
pub fn parse_mode(s: &str) -> Option<(i32, i32, Option<i32>)> {
    let (size, hz) = match s.split_once('@') {
        Some((size, hz)) => (size, Some(hz)),
        None => (s, None),
    };
    let (w, h) = size.split_once('x')?;
    let (w, h): (i32, i32) = (w.trim().parse().ok()?, h.trim().parse().ok()?);
    if w <= 0 || h <= 0 {
        return None;
    }
    let refresh = match hz {
        Some(hz) => Some((hz.trim().parse::<f64>().ok()? * 1000.0).round() as i32),
        None => None,
    };
    Some((w, h, refresh))
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(default)]
pub struct General {
    pub terminal: Option<String>,
    /// `[outer, inner]` in logical px.
    pub gaps: [i32; 2],
    pub active_hint: bool,
    pub active_hint_color: String,
    /// Draw title bars for apps that support server-side decorations.
    pub title_bars: bool,
}

impl Default for General {
    fn default() -> Self {
        General {
            terminal: None,
            gaps: [0, 8],
            active_hint: true,
            active_hint_color: "#4fc3f7".into(),
            title_bars: true,
        }
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(default)]
pub struct Keyboard {
    pub layout: String,
    pub variant: String,
    pub options: String,
    pub repeat_rate: i32,
    pub repeat_delay: i32,
}

impl Default for Keyboard {
    fn default() -> Self {
        Keyboard {
            layout: String::new(),
            variant: String::new(),
            options: String::new(),
            repeat_rate: 25,
            repeat_delay: 600,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct FloatRulesConfig {
    pub app_ids: Vec<String>,
    pub titles: Vec<String>,
}

const KNOWN: &[(&str, &[&str])] = &[
    (
        "general",
        &[
            "terminal",
            "gaps",
            "active_hint",
            "active_hint_color",
            "title_bars",
        ],
    ),
    (
        "keyboard",
        &["layout", "variant", "options", "repeat_rate", "repeat_delay"],
    ),
    ("float_rules", &["app_ids", "titles"]),
    ("bindings", &[]),
    ("autostart", &[]),
    ("output", &["name", "mode", "scale", "position", "enabled"]),
];

impl Config {
    /// Parses config text. `Err` for invalid TOML (with line number);
    /// `Ok((config, warnings))` otherwise, warnings naming unknown keys.
    pub fn parse(text: &str) -> Result<(Config, Vec<String>), String> {
        let table: toml::Table = text.parse().map_err(|e: toml::de::Error| describe(text, &e))?;
        let mut warnings = Vec::new();
        for (key, value) in &table {
            match KNOWN.iter().find(|(k, _)| k == key) {
                None => warnings.push(format!("unknown key `{key}`")),
                Some((_, fields)) if !fields.is_empty() => {
                    // A table, or an array of tables (`[[output]]`).
                    let tables: Vec<&toml::Table> = match value {
                        toml::Value::Table(t) => vec![t],
                        toml::Value::Array(a) => a.iter().filter_map(toml::Value::as_table).collect(),
                        _ => vec![],
                    };
                    for t in tables {
                        for k in t.keys().filter(|k| !fields.contains(&k.as_str())) {
                            warnings.push(format!("unknown key `{key}.{k}`"));
                        }
                    }
                }
                _ => {}
            }
        }
        let config: Config = toml::Value::Table(table)
            .try_into()
            .map_err(|e: toml::de::Error| describe(text, &e))?;
        Ok((config, warnings))
    }

    #[cfg(test)]
    pub fn output_config(&self, name: &str) -> Option<&OutputConfig> {
        self.output.iter().find(|o| o.name == name)
    }

    pub fn path() -> PathBuf {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("quilti/config.toml")
    }

    /// Reads the config file. A missing file is fine (defaults).
    pub fn load() -> Result<(Config, Vec<String>), String> {
        match std::fs::read_to_string(Self::path()) {
            Ok(text) => Self::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((Config::default(), vec![])),
            Err(e) => Err(format!("{}: {e}", Self::path().display())),
        }
    }

    /// Default bindings with this config's overrides applied.
    pub fn bindings(&self, nested: bool) -> (Vec<(Binding, Action)>, Vec<String>) {
        let mut out = default_bindings(nested);
        let mut warnings = Vec::new();
        for (keys, action) in &self.bindings {
            let keys_main = if nested {
                keys.replace("Super+", "Alt+")
            } else {
                keys.clone()
            };
            let Some(binding) = Binding::parse(&keys_main) else {
                warnings.push(format!("bindings: can't parse key `{keys}`"));
                continue;
            };
            out.retain(|(b, _)| *b != binding);
            if action == "none" {
                continue;
            }
            match Action::parse(action) {
                Some(a) => out.push((binding, a)),
                None => warnings.push(format!("bindings: unknown action `{action}` for `{keys}`")),
            }
        }
        (out, warnings)
    }
}

impl crate::state::Quilti {
    /// Applies a config: bindings, rules, gaps, colours, keyboard. Returns warnings.
    pub fn apply_config(&mut self, config: &Config) -> Vec<String> {
        if self.output_configs != config.output {
            self.output_configs = config.output.clone();
            self.reconfigure_outputs();
        }
        let (bindings, mut warnings) = config.bindings(self.nested);
        self.bindings = bindings;
        let app_ids: Vec<&str> = config.float_rules.app_ids.iter().map(String::as_str).collect();
        let titles: Vec<&str> = config.float_rules.titles.iter().map(String::as_str).collect();
        match quilti_layout::FloatRules::new(&app_ids, &titles) {
            Ok(rules) => self.shell.float_rules = rules,
            Err(e) => warnings.push(format!("float_rules: {e}")),
        }
        let [outer, inner] = config.general.gaps;
        self.shell.screens.set_gaps(quilti_layout::Gaps {
            outer: outer.max(0),
            inner: inner.max(0),
        });
        self.active_hint = config.general.active_hint;
        match parse_color(&config.general.active_hint_color) {
            Some(c) => self.accent = c,
            None => warnings.push(format!("bad colour `{}`", config.general.active_hint_color)),
        }
        self.title_bars = config.general.title_bars;
        self.terminal = config.general.terminal.clone();
        if let Some(keyboard) = self.seat.get_keyboard() {
            let k = &config.keyboard;
            let xkb = smithay::input::keyboard::XkbConfig {
                layout: &k.layout,
                variant: &k.variant,
                options: (!k.options.is_empty()).then(|| k.options.clone()),
                ..Default::default()
            };
            if let Err(e) = keyboard.set_xkb_config(self, xkb) {
                warnings.push(format!("keyboard: {e:?}"));
            }
            keyboard.change_repeat_info(k.repeat_rate, k.repeat_delay);
        }
        for w in &warnings {
            tracing::warn!("{w}");
        }
        self.apply_layout();
        warnings
    }

    /// Re-reads the config file (IPC `reload`).
    pub fn reload_config(&mut self) -> Result<Vec<String>, String> {
        let (config, mut warnings) = Config::load()?;
        warnings.extend(self.apply_config(&config));
        Ok(warnings)
    }
}

fn describe(text: &str, e: &toml::de::Error) -> String {
    match e.span() {
        Some(span) => {
            let line = text[..span.start.min(text.len())].matches('\n').count() + 1;
            format!("config line {line}: {}", e.message())
        }
        None => format!("config: {}", e.message()),
    }
}

/// `#rrggbb` → linear-ish RGBA floats (premultiplied, opaque).
pub fn parse_color(s: &str) -> Option<[f32; 4]> {
    let hex = s.strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(hex, 16).ok()?;
    let c = |shift: u32| ((v >> shift) & 0xff) as f32 / 255.0;
    Some([c(16), c(8), c(0), 1.0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_output_section() {
        let (cfg, warnings) = Config::parse(
            r#"
[[output]]
name = "DP-1"
mode = "2560x1440@144"
scale = 1.5
position = [1920, 0]

[[output]]
name = "eDP-1"
enabled = false
"#,
        )
        .unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(cfg.output.len(), 2);
        let dp = cfg.output_config("DP-1").unwrap();
        assert_eq!(dp.mode.as_deref(), Some("2560x1440@144"));
        assert_eq!(dp.scale, Some(1.5));
        assert_eq!(dp.position, Some([1920, 0]));
        assert!(dp.enabled);
        assert!(!cfg.output_config("eDP-1").unwrap().enabled);
        assert!(cfg.output_config("HDMI-A-1").is_none());
    }

    #[test]
    fn mode_string_parses() {
        assert_eq!(parse_mode("2560x1440@144"), Some((2560, 1440, Some(144_000))));
        assert_eq!(parse_mode("1920x1080@59.94"), Some((1920, 1080, Some(59_940))));
        assert_eq!(parse_mode("1920x1080"), Some((1920, 1080, None)));
        assert_eq!(parse_mode("big"), None);
        assert_eq!(parse_mode("0x0"), None);
    }

    #[test]
    fn unknown_output_key_warns() {
        let (_, warnings) = Config::parse("[[output]]\nname = \"DP-1\"\nrotate = 90\n").unwrap();
        assert!(
            warnings.iter().any(|w| w.contains("output.rotate")),
            "{warnings:?}"
        );
    }

    const FULL: &str = r##"
autostart = ["waybar"]

[general]
terminal = "foot"
gaps = [4, 12]
active_hint = false
active_hint_color = "#ff8800"
title_bars = true

[keyboard]
layout = "us,ara"
options = "grp:alt_shift_toggle"
repeat_rate = 30
repeat_delay = 300

[float_rules]
app_ids = ["^pavucontrol$"]
titles = ["^Picture-in-Picture$"]

[bindings]
"Super+Return" = "terminal"
"Super+B" = "spawn firefox"
"Super+T" = "none"
"##;

    #[test]
    fn defaults_without_file() {
        let (c, warnings) = Config::parse("").unwrap();
        assert!(warnings.is_empty());
        assert_eq!(c.general.gaps, [0, 8]);
        assert!(c.general.active_hint);
        assert_eq!(c.general.active_hint_color, "#4fc3f7");
        assert!(c.autostart.is_empty());
    }

    #[test]
    fn parses_full_example() {
        let (c, warnings) = Config::parse(FULL).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(c.general.gaps, [4, 12]);
        assert!(!c.general.active_hint);
        assert_eq!(c.general.terminal.as_deref(), Some("foot"));
        assert_eq!(c.keyboard.layout, "us,ara");
        assert_eq!(c.keyboard.repeat_rate, 30);
        assert_eq!(c.float_rules.app_ids, vec!["^pavucontrol$"]);
        assert_eq!(c.autostart, vec!["waybar"]);
        assert_eq!(parse_color("#ff8800"), Some([1.0, 0x88 as f32 / 255.0, 0.0, 1.0]));
    }

    #[test]
    fn unknown_keys_warn_but_keep_defaults() {
        let (c, warnings) = Config::parse("[general]\ngapz = [1, 2]\n[colours]\nx = 1\n").unwrap();
        assert_eq!(c.general.gaps, [0, 8]);
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("general.gapz")));
        assert!(warnings.iter().any(|w| w.contains("colours")));
    }

    #[test]
    fn bad_toml_is_an_error_with_line() {
        let err = Config::parse("[general]\ngaps = [\n").unwrap_err();
        assert!(err.contains("line"), "{err}");
    }

    #[test]
    fn binding_overrides() {
        let (c, _) = Config::parse(FULL).unwrap();
        let (bindings, warnings) = c.bindings(false);
        assert!(warnings.is_empty(), "{warnings:?}");
        let find = |k: &str| {
            let b = crate::bindings::Binding::parse(k).unwrap();
            bindings.iter().find(|(x, _)| *x == b).map(|(_, a)| a.clone())
        };
        assert_eq!(find("Super+Return"), Some(Action::Terminal));
        assert_eq!(find("Super+B"), Some(Action::Spawn("firefox".into())));
        assert_eq!(find("Super+T"), None, "\"none\" removes a default");
        assert_eq!(find("Super+Y"), Some(Action::ToggleTiling), "other defaults stay");
    }

    #[test]
    fn bad_binding_warns() {
        let (c, _) =
            Config::parse("[bindings]\n\"Hyper+Q\" = \"close\"\n\"Super+Q\" = \"explode\"\n").unwrap();
        let (_, warnings) = c.bindings(false);
        assert_eq!(warnings.len(), 2, "{warnings:?}");
    }
}

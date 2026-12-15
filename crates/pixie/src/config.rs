//! Settings file: `config.txt` in Pixie's config folder
//! (`%APPDATA%\pixie` on Windows, `~/.config/pixie` on Linux).
//!
//! ```text
//! # Key that summons Pixie
//! hotkey = Alt+Space
//! # Without the indexer service: how many files and folders the
//! # home-folder scan keeps at most
//! scan_limit = 400000
//! # Put files changed in the last weeks first (on or off)
//! recent_files = on
//! # Colours: dark, light, or system (follow Windows' app mode)
//! theme = dark
//! # Installed on Windows: look for new versions daily and download them (on or off)
//! updates = on
//! ```

use std::path::PathBuf;

/// Which colours Pixie uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Dark,
    Light,
    /// Light or dark, as the system's app mode is.
    System,
}

impl Theme {
    pub const ALL: [Theme; 3] = [Theme::Dark, Theme::Light, Theme::System];

    /// The word in `config.txt`.
    pub fn word(self) -> &'static str {
        match self {
            Theme::Dark => "dark",
            Theme::Light => "light",
            Theme::System => "system",
        }
    }

    fn from_word(word: &str) -> Option<Theme> {
        match word.to_ascii_lowercase().as_str() {
            "dark" => Some(Theme::Dark),
            "light" => Some(Theme::Light),
            "system" | "auto" => Some(Theme::System),
            _ => None,
        }
    }
}

pub struct Config {
    pub hotkey: String,
    pub scan_limit: usize,
    /// Ask the indexer to favour files changed lately.
    pub recent_files: bool,
    pub theme: Theme,
    /// Look for new versions and download them in the background.
    pub updates: bool,
}

impl Default for Config {
    fn default() -> Self {
        // Ctrl+Space is taken by code editors and input methods; the design
        // picks Alt+Space as the safer default.
        Config {
            hotkey: "Alt+Space".into(),
            scan_limit: 400_000,
            recent_files: true,
            theme: Theme::Dark,
            updates: true,
        }
    }
}

pub fn dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("pixie")
}

pub fn load() -> Config {
    let text = std::fs::read_to_string(dir().join("config.txt")).unwrap_or_default();
    parse(&text)
}

/// Saves a new hotkey, keeping the rest of the file as it is.
pub fn save_hotkey(hotkey: &str) -> std::io::Result<()> {
    save("hotkey", hotkey)
}

/// Saves whether to look for updates, keeping the rest of the file as it is.
pub fn save_updates(on: bool) -> std::io::Result<()> {
    save("updates", if on { "on" } else { "off" })
}

/// Saves the theme, keeping the rest of the file as it is.
pub fn save_theme(theme: Theme) -> std::io::Result<()> {
    save("theme", theme.word())
}

fn save(key: &str, value: &str) -> std::io::Result<()> {
    let path = dir().join("config.txt");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    std::fs::create_dir_all(dir())?;
    std::fs::write(path, with_setting(&text, key, value))
}

/// The file's text with `key` set to `value`: the first line that sets it is
/// replaced, other lines that set it are dropped, and a missing one is added.
fn with_setting(text: &str, key: &str, value: &str) -> String {
    let mut out = String::new();
    let mut done = false;
    for line in text.lines() {
        let sets_key = !line.trim_start().starts_with('#')
            && line.split_once('=').is_some_and(|(k, _)| k.trim() == key);
        if sets_key {
            if done {
                continue;
            }
            done = true;
            out.push_str(&format!("{key} = {value}"));
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    if !done {
        out.push_str(&format!("{key} = {value}\n"));
    }
    out
}

/// `on` or `off`, and the usual other spellings.
fn switch(v: &str) -> Option<bool> {
    match v.to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" | "1" => Some(true),
        "off" | "false" | "no" | "0" => Some(false),
        _ => None,
    }
}

pub fn parse(text: &str) -> Config {
    let mut c = Config::default();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        match (k.trim(), v.trim()) {
            ("hotkey", v) if !v.is_empty() => c.hotkey = v.to_string(),
            ("scan_limit", v) => {
                if let Ok(n) = v.parse() {
                    c.scan_limit = n;
                }
            }
            ("recent_files", v) => {
                if let Some(on) = switch(v) {
                    c.recent_files = on;
                }
            }
            ("updates", v) => {
                if let Some(on) = switch(v) {
                    c.updates = on;
                }
            }
            ("theme", v) => {
                if let Some(t) = Theme::from_word(v) {
                    c.theme = t;
                }
            }
            _ => {}
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_settings_and_ignores_the_rest() {
        let c = parse("# comment\nhotkey = Ctrl+Space\nscan_limit=1000\nmystery = 1\nbroken");
        assert_eq!(c.hotkey, "Ctrl+Space");
        assert_eq!(c.scan_limit, 1000);
        let d = parse("hotkey =\nscan_limit = lots");
        assert_eq!(d.hotkey, "Alt+Space");
        assert_eq!(d.scan_limit, 400_000);
        assert!(d.recent_files, "on unless turned off");
        assert!(!parse("recent_files = Off").recent_files);
        assert!(parse("recent_files = maybe").recent_files);
        assert_eq!(d.theme, Theme::Dark, "dark unless set");
        assert!(d.updates, "on unless turned off");
        assert!(!parse("updates = off").updates);
        assert_eq!(parse("theme = Light").theme, Theme::Light);
        assert_eq!(parse("theme = system").theme, Theme::System);
        assert_eq!(parse("theme = purple").theme, Theme::Dark);
        for t in Theme::ALL {
            assert_eq!(parse(&with_setting("", "theme", t.word())).theme, t);
        }
    }

    #[test]
    fn saving_a_setting_keeps_the_other_lines() {
        let before = "# Key that summons Pixie\nhotkey = Alt+Space\nscan_limit = 1000\nhotkey=F2\n";
        assert_eq!(
            with_setting(before, "hotkey", "Ctrl+Shift+K"),
            "# Key that summons Pixie\nhotkey = Ctrl+Shift+K\nscan_limit = 1000\n"
        );
        assert_eq!(with_setting("", "hotkey", "F9"), "hotkey = F9\n");
        assert_eq!(
            with_setting("# hotkey = F1", "hotkey", "F9"),
            "# hotkey = F1\nhotkey = F9\n"
        );
        assert_eq!(parse(&with_setting("", "hotkey", "Win+K")).hotkey, "Win+K");
    }
}

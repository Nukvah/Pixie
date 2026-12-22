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
//! # Windows: liquid glass behind the search bar, or the system's blur (on or off)
//! glass = off
//! # Its look: lens, clear, deep-frost, quiet or thin-rim
//! glass_style = lens
//! # Installed on Windows: look for new versions daily and download them (on or off)
//! updates = on
//! # Clipboard history (Windows): record copies, and the key that opens it
//! clips = on
//! clips_hotkey = Alt+V
//! # Where it opens: beam-centre, beam-cursor or drawer
//! clips_style = beam-centre
//! # Forget unpinned clips after this many days, and beyond this many (0 = never)
//! clips_keep_days = 30
//! clips_max = 5000
//! # Also record copied images and copied files (on or off)
//! clips_images = on
//! clips_files = on
//! ```

use std::path::PathBuf;

use pixie_clips::PopupStyle;

/// How the liquid glass behind the search bar looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlassStyle {
    /// A calm frosted core where the text is, and a sharp lens along the rim.
    Lens,
    /// A clearer core, tinted only as much as the text needs.
    Clear,
    /// Heavy frost and a bright rim.
    DeepFrost,
    /// Frost with a faint rim and hardly any bend.
    Quiet,
    /// The first glass: a thin rim bends hard, the middle stays sharp.
    ThinRim,
}

impl GlassStyle {
    pub const ALL: [GlassStyle; 5] = [
        GlassStyle::Lens,
        GlassStyle::Clear,
        GlassStyle::DeepFrost,
        GlassStyle::Quiet,
        GlassStyle::ThinRim,
    ];

    /// The word in `config.txt`.
    pub fn word(self) -> &'static str {
        match self {
            GlassStyle::Lens => "lens",
            GlassStyle::Clear => "clear",
            GlassStyle::DeepFrost => "deep-frost",
            GlassStyle::Quiet => "quiet",
            GlassStyle::ThinRim => "thin-rim",
        }
    }

    /// The name in Settings.
    pub fn label(self) -> &'static str {
        match self {
            GlassStyle::Lens => "Lens rim",
            GlassStyle::Clear => "Clear",
            GlassStyle::DeepFrost => "Deep frost",
            GlassStyle::Quiet => "Quiet",
            GlassStyle::ThinRim => "Thin rim",
        }
    }

    fn from_word(word: &str) -> Option<GlassStyle> {
        GlassStyle::ALL
            .into_iter()
            .find(|s| s.word().eq_ignore_ascii_case(word))
    }
}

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
    /// Liquid glass behind the search bar instead of the system's blur.
    pub glass: bool,
    /// How the glass looks.
    pub glass_style: GlassStyle,
    /// Look for new versions and download them in the background.
    pub updates: bool,
    /// The clipboard history.
    pub clips: Clips,
}

/// The clipboard history's settings: the `clips_` keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clips {
    /// Record copies at all; off also frees the hotkey.
    pub on: bool,
    pub hotkey: String,
    pub style: PopupStyle,
    pub keep_days: u32,
    pub max: u32,
    pub images: bool,
    pub files: bool,
}

impl Default for Clips {
    fn default() -> Self {
        Clips {
            on: true,
            hotkey: "Alt+V".into(),
            style: PopupStyle::BeamCentre,
            keep_days: 30,
            max: 5000,
            images: true,
            files: true,
        }
    }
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
            glass: false,
            glass_style: GlassStyle::Lens,
            updates: true,
            clips: Clips::default(),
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

/// Saves the liquid glass setting, keeping the rest of the file as it is.
pub fn save_glass(on: bool) -> std::io::Result<()> {
    save("glass", on_off(on))
}

/// Saves the glass style, keeping the rest of the file as it is.
pub fn save_glass_style(style: GlassStyle) -> std::io::Result<()> {
    save("glass_style", style.word())
}

/// Saves the theme, keeping the rest of the file as it is.
pub fn save_theme(theme: Theme) -> std::io::Result<()> {
    save("theme", theme.word())
}

/// Saves one `clips_` setting (or `clips` itself), keeping the rest of the
/// file as it is.
pub fn save_clips(key: &str, value: &str) -> std::io::Result<()> {
    save(key, value)
}

/// The word `config.txt` uses for a switch.
pub fn on_off(on: bool) -> &'static str {
    if on {
        "on"
    } else {
        "off"
    }
}

/// Saves several settings at once (used by the import from Wisp).
pub fn save_all(pairs: &[(&str, String)]) -> std::io::Result<()> {
    let path = dir().join("config.txt");
    let mut text = std::fs::read_to_string(&path).unwrap_or_default();
    for (k, v) in pairs {
        text = with_setting(&text, k, v);
    }
    std::fs::create_dir_all(dir())?;
    std::fs::write(path, text)
}

/// Whether `config.txt` sets `key` at all.
pub fn has_setting(key: &str) -> bool {
    let text = std::fs::read_to_string(dir().join("config.txt")).unwrap_or_default();
    sets(&text, key)
}

fn sets(text: &str, key: &str) -> bool {
    text.lines().any(|line| {
        !line.trim_start().starts_with('#')
            && line.split_once('=').is_some_and(|(k, _)| k.trim() == key)
    })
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
            ("glass_style", v) => {
                if let Some(s) = GlassStyle::from_word(v) {
                    c.glass_style = s;
                }
            }
            ("glass", v) => {
                if let Some(on) = switch(v) {
                    c.glass = on;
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
            ("clips", v) => {
                if let Some(on) = switch(v) {
                    c.clips.on = on;
                }
            }
            ("clips_hotkey", v) if !v.is_empty() => c.clips.hotkey = v.to_string(),
            ("clips_style", v) => {
                if let Some(s) = PopupStyle::from_word(v) {
                    c.clips.style = s;
                }
            }
            ("clips_keep_days", v) => {
                if let Ok(n) = v.parse() {
                    c.clips.keep_days = n;
                }
            }
            ("clips_max", v) => {
                if let Ok(n) = v.parse() {
                    c.clips.max = n;
                }
            }
            ("clips_images", v) => {
                if let Some(on) = switch(v) {
                    c.clips.images = on;
                }
            }
            ("clips_files", v) => {
                if let Some(on) = switch(v) {
                    c.clips.files = on;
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
        assert!(!d.glass, "acrylic unless glass is turned on");
        assert!(parse("glass = on").glass);
        assert_eq!(d.glass_style, GlassStyle::Lens);
        for s in GlassStyle::ALL {
            assert_eq!(
                parse(&with_setting("", "glass_style", s.word())).glass_style,
                s
            );
        }
        assert_eq!(
            parse("glass_style = Thin-Rim").glass_style,
            GlassStyle::ThinRim
        );
        assert_eq!(parse("glass_style = shiny").glass_style, GlassStyle::Lens);
        assert!(!parse("updates = off").updates);
        assert_eq!(parse("theme = Light").theme, Theme::Light);
        assert_eq!(parse("theme = system").theme, Theme::System);
        assert_eq!(parse("theme = purple").theme, Theme::Dark);
        for t in Theme::ALL {
            assert_eq!(parse(&with_setting("", "theme", t.word())).theme, t);
        }
    }

    #[test]
    fn reads_clipboard_settings() {
        let d = parse("");
        assert_eq!(d.clips, Clips::default());
        let c = parse(
            "clips = off\nclips_hotkey = Ctrl+Shift+V\nclips_style = drawer\nclips_keep_days = 0\nclips_max = 100\nclips_images = off\nclips_files = no",
        );
        assert!(!c.clips.on);
        assert_eq!(c.clips.hotkey, "Ctrl+Shift+V");
        assert_eq!(c.clips.style, PopupStyle::Drawer);
        assert_eq!(c.clips.keep_days, 0);
        assert_eq!(c.clips.max, 100);
        assert!(!c.clips.images);
        assert!(!c.clips.files);
        let bad = parse("clips_style = sideways\nclips_max = many\nclips_hotkey =");
        assert_eq!(bad.clips, Clips::default());
        assert!(sets("clips_max = 3", "clips_max"));
        assert!(!sets("# clips_max = 3", "clips_max"));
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

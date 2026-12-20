//! Moving over from Wisp: the first time Pixie starts with a clipboard
//! history of Wisp's on this computer, it copies the clips, their images
//! and the clip sets into its own clips folder, and takes Wisp's settings
//! for the clipboard history into `config.txt` (where they aren't set
//! already). Wisp's own folder is left as it was.

use pixie_clips::legacy::{self, WispSettings};

use crate::config;

/// Imports what Wisp left, once. Returns a line to show in the clips popup
/// when something was brought over.
pub fn run() -> Option<String> {
    if !super::SUPPORTED {
        return None;
    }
    let wisp = legacy::wisp_dir();
    let plan = legacy::plan_import(&wisp, &super::dir());
    if plan.is_empty() {
        return None;
    }
    if let Err(e) = legacy::run_import(&plan) {
        eprintln!("pixie: could not bring over Wisp's clips: {e}");
        return Some(format!("Couldn't bring over Wisp's clips: {e}"));
    }
    if let Some(s) = std::fs::read_to_string(wisp.join("settings.json"))
        .ok()
        .and_then(|t| WispSettings::parse(&t))
    {
        let pairs: Vec<(&str, String)> = settings_pairs(&s)
            .into_iter()
            .filter(|(k, _)| !config::has_setting(k))
            .collect();
        if let Err(e) = config::save_all(&pairs) {
            eprintln!("pixie: could not take over Wisp's settings: {e}");
        }
    }
    Some("Your clips from Wisp are here. Wisp itself can be uninstalled.".into())
}

/// Wisp's settings as `config.txt` keys.
fn settings_pairs(s: &WispSettings) -> Vec<(&'static str, String)> {
    vec![
        ("clips_hotkey", s.hotkey.clone()),
        ("clips_style", s.popup_style.word().to_string()),
        ("clips_keep_days", s.keep_days.to_string()),
        ("clips_max", s.max_clips.to_string()),
        ("clips_images", config::on_off(s.capture_images).to_string()),
        ("clips_files", config::on_off(s.capture_files).to_string()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wisp_settings_become_config_lines_pixie_reads_back() {
        let s = WispSettings::parse(
            r#"{"popup-style":"beam-cursor","hotkey":"Ctrl+Shift+V","keep-days":7,"max-clips":0,"capture-files":false}"#,
        )
        .unwrap();
        let text: String = settings_pairs(&s)
            .iter()
            .map(|(k, v)| format!("{k} = {v}\n"))
            .collect();
        let c = config::parse(&text).clips;
        assert_eq!(c.hotkey, "Ctrl+Shift+V");
        assert_eq!(c.style, pixie_clips::PopupStyle::BeamCursor);
        assert_eq!(c.keep_days, 7);
        assert_eq!(c.max, 0);
        assert!(c.images);
        assert!(!c.files);
    }
}

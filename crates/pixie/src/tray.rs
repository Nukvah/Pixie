//! Pixie's icon in the notification area (Windows only for now): a click
//! opens the search bar, and its menu has Open, Clipboard history, Clip
//! sets, Pause recording, Settings and Quit.
//!
//! The icon is drawn here rather than shipped as a file.

/// Something picked from the tray.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Open,
    /// The clipboard history.
    Clips,
    /// The clipboard history's clip sets.
    ClipSets,
    /// Pause recording copies, or go on.
    Pause,
    Settings,
    Quit,
}

/// An RGBA picture of Pixie's mark, `size` pixels square: a sparkle on a
/// rounded violet tile.
pub fn picture(size: u32) -> Vec<u8> {
    const SAMPLES: u32 = 4;
    let s = size as f32;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for py in 0..size {
        for px in 0..size {
            let (mut tile, mut star) = (0.0f32, 0.0f32);
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    // -1..1 across the picture.
                    let x = ((px * SAMPLES + sx) as f32 + 0.5) / (s * SAMPLES as f32) * 2.0 - 1.0;
                    let y = ((py * SAMPLES + sy) as f32 + 0.5) / (s * SAMPLES as f32) * 2.0 - 1.0;
                    // Rounded square.
                    let (r, half) = (0.42, 0.94);
                    let qx = (x.abs() - (half - r)).max(0.0);
                    let qy = (y.abs() - (half - r)).max(0.0);
                    if (qx * qx + qy * qy).sqrt() <= r {
                        tile += 1.0;
                        // Four-pointed sparkle.
                        if x.abs().sqrt() + y.abs().sqrt() <= 0.72f32.sqrt() {
                            star += 1.0;
                        }
                    }
                }
            }
            let n = (SAMPLES * SAMPLES) as f32;
            let (tile, star) = (tile / n, star / n);
            // Violet tile, white sparkle.
            let mix = |bg: f32, fg: f32| {
                if tile > 0.0 {
                    bg + (fg - bg) * (star / tile)
                } else {
                    0.0
                }
            };
            out.push((mix(124.0, 255.0)) as u8);
            out.push((mix(104.0, 255.0)) as u8);
            out.push((mix(240.0, 255.0)) as u8);
            out.push((tile * 255.0) as u8);
        }
    }
    out
}

#[cfg(windows)]
mod imp {
    use super::{picture, Pick};
    use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{
        Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    };

    pub struct Tray {
        icon: TrayIcon,
        open: MenuItem,
        clips: MenuItem,
        sets: MenuItem,
        pause: CheckMenuItem,
    }

    impl Tray {
        /// Puts the icon in the notification area. `on_pick` runs on the UI
        /// thread when something is picked.
        pub fn new(
            hotkey: &str,
            clips_hotkey: &str,
            on_pick: impl Fn(Pick) + Send + Sync + Clone + 'static,
        ) -> Result<Tray, String> {
            use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSMICON};
            // SAFETY: no arguments to get wrong.
            let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 256) as u32;
            let icon = Icon::from_rgba(picture(size), size, size).map_err(|e| e.to_string())?;

            let open = MenuItem::with_id("open", open_label(hotkey), true, None);
            let clips = MenuItem::with_id("clips", clips_label(clips_hotkey), true, None);
            let sets = MenuItem::with_id("sets", "Clip sets…", true, None);
            let pause = CheckMenuItem::with_id("pause", "Pause recording", true, false, None);
            let menu = Menu::new();
            menu.append_items(&[
                &open,
                &clips,
                &sets,
                &pause,
                &PredefinedMenuItem::separator(),
                &MenuItem::with_id("settings", "Settings…", true, None),
                &PredefinedMenuItem::separator(),
                &MenuItem::with_id("quit", "Quit Pixie", true, None),
            ])
            .map_err(|e| e.to_string())?;

            let pick = on_pick.clone();
            MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
                match e.id.0.as_str() {
                    "open" => pick(Pick::Open),
                    "clips" => pick(Pick::Clips),
                    "sets" => pick(Pick::ClipSets),
                    "pause" => pick(Pick::Pause),
                    "settings" => pick(Pick::Settings),
                    "quit" => pick(Pick::Quit),
                    _ => {}
                }
            })));
            TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = e
                {
                    on_pick(Pick::Open);
                }
            }));

            let icon = TrayIconBuilder::new()
                .with_icon(icon)
                .with_tooltip(tooltip(hotkey))
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(false)
                .build()
                .map_err(|e| e.to_string())?;
            Ok(Tray {
                icon,
                open,
                clips,
                sets,
                pause,
            })
        }

        /// Shows a new hotkey in the tooltip and the menu.
        pub fn set_hotkey(&self, hotkey: &str) {
            let _ = self.icon.set_tooltip(Some(tooltip(hotkey)));
            self.open.set_text(open_label(hotkey));
        }

        /// Whether the clipboard history is on, and its hotkey.
        pub fn set_clips(&self, on: bool, hotkey: &str) {
            self.clips.set_enabled(on);
            self.sets.set_enabled(on);
            self.clips.set_text(clips_label(hotkey));
            self.pause.set_enabled(on);
        }

        /// Ticks Pause recording.
        pub fn set_paused(&self, paused: bool) {
            self.pause.set_checked(paused);
        }
    }

    fn clips_label(hotkey: &str) -> String {
        if hotkey.is_empty() {
            "Clipboard history".into()
        } else {
            format!("Clipboard history\t{hotkey}")
        }
    }

    fn tooltip(hotkey: &str) -> String {
        if hotkey.is_empty() {
            "Pixie".into()
        } else {
            format!("Pixie ({hotkey})")
        }
    }

    fn open_label(hotkey: &str) -> String {
        if hotkey.is_empty() {
            "Open Pixie".into()
        } else {
            format!("Open Pixie\t{hotkey}")
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Pick;

    /// No tray icon outside Windows yet.
    pub struct Tray;

    impl Tray {
        pub fn new(
            _hotkey: &str,
            _clips_hotkey: &str,
            _on_pick: impl Fn(Pick) + Send + Sync + Clone + 'static,
        ) -> Result<Tray, String> {
            Ok(Tray)
        }

        pub fn set_hotkey(&self, _hotkey: &str) {}

        pub fn set_clips(&self, _on: bool, _hotkey: &str) {}

        pub fn set_paused(&self, _paused: bool) {}
    }
}

pub use imp::Tray;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picture_is_a_tile_with_clear_corners_and_a_white_centre() {
        let size = 32;
        let p = picture(size);
        assert_eq!(p.len(), (size * size * 4) as usize);
        let px = |x: u32, y: u32| &p[((y * size + x) * 4) as usize..][..4];
        assert_eq!(px(0, 0)[3], 0, "corner is transparent");
        assert_eq!(px(16, 16), &[255, 255, 255, 255], "centre is the sparkle");
        let edge = px(3, 16);
        assert_eq!(edge[3], 255);
        assert!(edge[2] > edge[0], "tile is violet");
    }
}

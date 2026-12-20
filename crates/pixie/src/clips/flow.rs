//! What the clips popup does: opening it where the popup style says,
//! keys, pasting, and the clipboard part of Settings.

use iced::keyboard::{key::Named, Key, Modifiers};
use iced::widget::operation;
use iced::{window, Task};
use pixie_clips::{Filter, PopupStyle};

use super::view;
use crate::{config, settings, App, Message, View};

/// The clips hotkey was pressed, or the tray's Clipboard history picked.
pub fn toggle(app: &mut App) -> Task<Message> {
    if app.visible && app.view == View::Clips {
        crate::hide(app)
    } else {
        show(app)
    }
}

pub fn show(app: &mut App) -> Task<Message> {
    // Where Enter pastes: the window in front now, unless that is one of
    // Pixie's own (the search bar or Settings).
    #[cfg(windows)]
    {
        let fg = super::win::foreground_window();
        if !super::win::is_own_window(fg) {
            app.clips.previous = fg;
        }
    }
    crate::drop_rename(app);
    // The glass is the search bar's; the clips popup keeps the system blur.
    crate::drop_glass(app);
    app.view = View::Clips;
    // The search bar sizes itself again when it is shown next.
    app.height = 0.0;
    app.clips.reset();
    if let Some(note) = app.clips_notice.take() {
        app.clips.status = note;
    }
    app.visible = true;
    app.had_focus = false;
    let retint = crate::theme::refresh(app);
    let id = app.window;
    Task::batch([retint, place(app), scroll_to(0.0)])
        .chain(window::set_mode(id, window::Mode::Windowed))
        // Again: moving between monitors with different scaling can make
        // Windows adjust the size on the way.
        .chain(place(app))
        .chain(window::gain_focus(id))
        .chain(focus_input())
}

/// Puts the window where the popup style says, at its size.
#[cfg(windows)]
fn place(app: &App) -> Task<Message> {
    let (style, previous) = (app.clips.settings.style, app.clips.previous);
    window::run(app.window, move |w| super::win::place(w, style, previous)).discard()
}

/// Elsewhere: a beam, centred a fifth of the way down.
#[cfg(not(windows))]
fn place(app: &App) -> Task<Message> {
    use pixie_clips::placement::{BEAM_HEIGHT, BEAM_WIDTH};
    let id = app.window;
    window::resize(id, iced::Size::new(BEAM_WIDTH, BEAM_HEIGHT)).chain(
        window::monitor_size(id).then(move |size| match size {
            Some(s) => window::move_to(
                id,
                iced::Point::new((s.width - BEAM_WIDTH) / 2.0, s.height / 5.0),
            ),
            None => Task::none(),
        }),
    )
}

fn focus_input() -> Task<Message> {
    Task::batch([
        operation::focus(view::INPUT),
        operation::select_all(view::INPUT),
    ])
}

fn scroll_to(y: f32) -> Task<Message> {
    operation::scroll_to(
        view::LIST,
        operation::AbsoluteOffset {
            x: None,
            y: Some(y),
        },
    )
}

pub fn edited(app: &mut App, text: String) -> Task<Message> {
    let c = &mut app.clips;
    c.query = text;
    c.selected = 0;
    c.scroll = 0.0;
    c.status.clear();
    c.refresh();
    scroll_to(0.0)
}

pub fn pick_filter(app: &mut App, f: Filter) -> Task<Message> {
    let c = &mut app.clips;
    c.filter = f;
    c.selected = 0;
    c.scroll = 0.0;
    c.refresh();
    Task::batch([scroll_to(0.0), focus_input()])
}

/// A new clip was recorded.
pub fn captured(app: &mut App) -> Task<Message> {
    if app.visible && app.view == View::Clips {
        let id = app.clips.selected_id();
        app.clips.refresh();
        if let Some(i) = id.and_then(|id| app.clips.rows.iter().position(|r| r.id == id)) {
            app.clips.selected = i;
        }
    }
    Task::none()
}

pub fn on_key(app: &mut App, key: Key, mods: Modifiers) -> Task<Message> {
    match key.as_ref() {
        Key::Named(Named::ArrowUp) => move_selection(app, -1),
        Key::Named(Named::ArrowDown) => move_selection(app, 1),
        Key::Named(Named::PageUp) => move_selection(app, -7),
        Key::Named(Named::PageDown) => move_selection(app, 7),
        Key::Named(Named::Tab) => {
            app.clips.cycle_filter(mods.shift());
            Task::batch([scroll_to(0.0), focus_input()])
        }
        Key::Named(Named::Escape) => {
            let c = &mut app.clips;
            if !c.query.is_empty() {
                c.query.clear();
                c.selected = 0;
                c.refresh();
                Task::batch([scroll_to(0.0), focus_input()])
            } else if c.filter != Filter::All {
                pick_filter(app, Filter::All)
            } else {
                crate::hide(app)
            }
        }
        Key::Named(Named::Enter) => paste(app, mods.shift()),
        Key::Named(Named::Delete) if mods.control() => {
            app.clips.forget();
            Task::none()
        }
        Key::Character(ch) if mods.control() && !mods.alt() => {
            if ch.eq_ignore_ascii_case("p") {
                app.clips.toggle_pin();
                keep_in_view(app)
            } else if ch.eq_ignore_ascii_case("o") {
                reveal(app)
            } else {
                Task::none()
            }
        }
        _ => Task::none(),
    }
}

pub fn clicked(app: &mut App, row: usize) -> Task<Message> {
    app.clips.selected = row;
    paste(app, false)
}

fn move_selection(app: &mut App, delta: isize) -> Task<Message> {
    let c = &mut app.clips;
    if c.rows.is_empty() {
        return Task::none();
    }
    c.selected = c
        .selected
        .saturating_add_signed(delta)
        .min(c.rows.len() - 1);
    keep_in_view(app)
}

/// Scrolls so the selected row shows.
fn keep_in_view(app: &mut App) -> Task<Message> {
    let visible = view::visible_list_height(app.clips_height, !app.clips.status.is_empty());
    let c = &mut app.clips;
    let top = c.selected as f32 * view::ROW_HEIGHT;
    if top < c.scroll {
        c.scroll = top;
    } else if top + view::ROW_HEIGHT > c.scroll + visible {
        c.scroll = top + view::ROW_HEIGHT - visible;
    } else {
        return Task::none();
    }
    scroll_to(c.scroll)
}

/// Enter: the clip goes on the clipboard, the popup hides, the app that was
/// in front gets focus back and Ctrl+V is pressed there. Shift+Enter
/// pastes text without formatting and files as their paths.
fn paste(app: &mut App, plain: bool) -> Task<Message> {
    let content = match app.clips.take_for_paste() {
        Ok(Some(c)) => c,
        Ok(None) => {
            app.clips.refresh();
            return Task::none();
        }
        Err(e) => {
            app.clips.status = e;
            return Task::none();
        }
    };
    #[cfg(windows)]
    {
        if let Err(e) = super::win::paste::write(&content, plain) {
            app.clips.status = format!("Couldn't put the clip on the clipboard: {e}.");
            return Task::none();
        }
        let previous = app.clips.previous;
        crate::hide(app).chain(
            window::run(app.window, move |_| {
                super::win::restore_focus(previous);
                super::win::paste_soon();
            })
            .discard(),
        )
    }
    #[cfg(not(windows))]
    {
        let _ = (content, plain);
        crate::hide(app)
    }
}

/// Ctrl+O: show a file or image clip in File Explorer.
fn reveal(app: &mut App) -> Task<Message> {
    let Some(path) = app.clips.selected_path() else {
        return Task::none();
    };
    match opener::reveal(&path) {
        Ok(()) => crate::hide(app),
        Err(e) => {
            app.clips.status = format!("Couldn't show it: {e}");
            Task::none()
        }
    }
}

/// Tray: pause recording, or go on.
pub fn toggle_pause(app: &mut App) {
    let paused = !app.clips.paused();
    app.clips.set_paused(paused);
    if let Some(t) = &app.tray {
        t.set_paused(paused);
    }
}

// Settings.

fn saved(r: std::io::Result<()>) -> Option<String> {
    r.err()
        .map(|e| format!("Works now, but couldn't be saved: {e}"))
}

pub fn toggle_on(app: &mut App, on: bool) {
    app.clips.settings.on = on;
    app.clips_error = saved(config::save_clips("clips", config::on_off(on)));
    app.clips.apply_switches();
    if on {
        let tx = app.tx.clone();
        app.clips.listen(move || {
            let _ = tx.unbounded_send(crate::Outside::Captured);
        });
        let label = app.clips.settings.hotkey.clone();
        if app.clips_hotkey.is_none() {
            match crate::register_other(app, &label, View::Clips) {
                Ok(h) => {
                    app.clips_hotkey = Some(h);
                    app.clips_hotkey_label = label;
                }
                Err(e) => {
                    app.clips_hotkey_note = Some(settings::Note::Error(format!(
                        "{}. Pick another one.",
                        crate::capitalise(&e)
                    )))
                }
            }
        }
    } else if let Some(h) = app.clips_hotkey.take() {
        let _ = app.hotkeys.unregister(h);
        app.clips_hotkey_label.clear();
    }
    sync_tray(app);
}

pub fn pick_style(app: &mut App, style: PopupStyle) {
    app.clips.settings.style = style;
    app.clips_error = saved(config::save_clips("clips_style", style.word()));
}

pub fn toggle_images(app: &mut App, on: bool) {
    app.clips.settings.images = on;
    app.clips_error = saved(config::save_clips("clips_images", config::on_off(on)));
    app.clips.apply_switches();
}

pub fn toggle_files(app: &mut App, on: bool) {
    app.clips.settings.files = on;
    app.clips_error = saved(config::save_clips("clips_files", config::on_off(on)));
    app.clips.apply_switches();
}

pub fn pick_keep_days(app: &mut App, days: u32) {
    app.clips.settings.keep_days = days;
    app.clips_error = saved(config::save_clips("clips_keep_days", &days.to_string()));
    app.clips.apply_switches();
    app.clips.apply_retention();
}

pub fn pick_max(app: &mut App, max: u32) {
    app.clips.settings.max = max;
    app.clips_error = saved(config::save_clips("clips_max", &max.to_string()));
    app.clips.apply_switches();
    app.clips.apply_retention();
}

pub fn clear_history(app: &mut App) {
    app.clips_error = None;
    app.clips_info = match app.clips.clear_history() {
        Ok(0) => Some("There was nothing to forget.".into()),
        Ok(1) => Some("Forgot 1 clip. Pinned clips stay.".into()),
        Ok(n) => Some(format!("Forgot {n} clips. Pinned clips stay.")),
        Err(e) => {
            app.clips_error = Some(format!("Couldn't clear the history: {e}"));
            None
        }
    };
}

pub fn open_folder(app: &mut App) {
    let dir = super::dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Err(e) = opener::open(&dir) {
        app.clips_error = Some(format!("Couldn't open the folder: {e}"));
    }
}

/// The tray's menu shows the clips hotkey and whether recording is on.
pub fn sync_tray(app: &App) {
    if let Some(t) = &app.tray {
        t.set_clips(app.clips.settings.on, &app.clips_hotkey_label);
        t.set_paused(app.clips.paused());
    }
}

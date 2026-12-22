//! What the clips popup does: opening it where the popup style says,
//! keys, pasting, and the clipboard part of Settings.

use iced::keyboard::{key::Named, Key, Modifiers};
use iced::widget::operation;
use iced::{window, Task};
use pixie_clips::{ClipContent, Filter, PopupStyle};

use super::{view, Act, Page};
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
    match app.clips.page {
        Page::List => on_list_key(app, key, mods),
        Page::Menu => on_menu_key(app, key),
        Page::Sets => on_sets_key(app, key),
    }
}

fn on_list_key(app: &mut App, key: Key, mods: Modifiers) -> Task<Message> {
    match key.as_ref() {
        Key::Named(Named::ArrowUp) => move_selection(app, -1, mods.shift()),
        Key::Named(Named::ArrowDown) => move_selection(app, 1, mods.shift()),
        Key::Named(Named::PageUp) => move_selection(app, -7, mods.shift()),
        Key::Named(Named::PageDown) => move_selection(app, 7, mods.shift()),
        Key::Named(Named::Tab) => {
            app.clips.cycle_filter(mods.shift());
            Task::batch([scroll_to(0.0), focus_input()])
        }
        Key::Named(Named::Escape) => {
            let c = &mut app.clips;
            if c.marked.len() > 1 {
                c.marked.clear();
                Task::none()
            } else if !c.query.is_empty() {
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
        Key::Named(Named::ContextMenu) => {
            app.clips.open_menu();
            Task::none()
        }
        Key::Named(Named::F10) if mods.shift() => {
            app.clips.open_menu();
            Task::none()
        }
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
            } else if ch.eq_ignore_ascii_case("a") {
                app.clips.select_all();
                Task::none()
            } else if ch.eq_ignore_ascii_case("s") {
                open_sets(app)
            } else {
                Task::none()
            }
        }
        _ => Task::none(),
    }
}

fn on_menu_key(app: &mut App, key: Key) -> Task<Message> {
    let c = &mut app.clips;
    match key.as_ref() {
        Key::Named(Named::ArrowUp) => {
            c.menu_selected = c.menu_selected.saturating_sub(1);
            Task::none()
        }
        Key::Named(Named::ArrowDown) => {
            c.menu_selected = (c.menu_selected + 1).min(c.menu.len().saturating_sub(1));
            Task::none()
        }
        Key::Named(Named::Enter) => run_act(app, app.clips.menu_selected),
        Key::Named(Named::Escape | Named::Tab) => back(app),
        _ => Task::none(),
    }
}

fn on_sets_key(app: &mut App, key: Key) -> Task<Message> {
    // Enter in the name field saves (the field reports it).
    if key == Key::Named(Named::Escape) && app.clips.confirm.take().is_none() {
        return back(app);
    }
    Task::none()
}

/// Back from the menu or the sets page to the list.
pub fn back(app: &mut App) -> Task<Message> {
    let c = &mut app.clips;
    c.page = Page::List;
    c.confirm = None;
    c.sets_outcome = None;
    Task::batch([focus_input(), scroll_to(c.scroll)])
}

/// Ctrl+S or the sets button: the sets page, ready to type a name.
pub fn open_sets(app: &mut App) -> Task<Message> {
    app.clips.open_sets();
    operation::focus(view::SET_NAME)
}

/// A row was clicked: select it (Ctrl adds or removes it, Shift selects
/// the rows up to it).
pub fn pressed(app: &mut App, row: usize) -> Task<Message> {
    let (shift, ctrl) = (app.modifiers.shift(), app.modifiers.control());
    app.clips.row_pressed(row, shift, ctrl);
    focus_input()
}

/// A double-click pastes the row (or the marked rows with it).
pub fn double_pressed(app: &mut App, row: usize) -> Task<Message> {
    if !app
        .clips
        .rows
        .get(row)
        .is_some_and(|r| app.clips.is_marked(r.id))
    {
        app.clips.row_pressed(row, false, false);
    }
    paste(app, false)
}

/// A right-click opens the menu for the row, or for the marked rows when
/// it is one of them.
pub fn right_pressed(app: &mut App, row: usize) -> Task<Message> {
    let Some(id) = app.clips.rows.get(row).map(|r| r.id) else {
        return Task::none();
    };
    if app.clips.is_marked(id) {
        app.clips.selected = row;
    } else {
        app.clips.row_pressed(row, false, false);
    }
    app.clips.open_menu();
    Task::none()
}

/// An entry of the right-click menu, by its place.
pub fn run_act(app: &mut App, i: usize) -> Task<Message> {
    let Some((act, _)) = app.clips.menu.get(i).cloned() else {
        return Task::none();
    };
    app.clips.page = Page::List;
    match act {
        Act::Paste => paste(app, false),
        Act::PastePlain => paste(app, true),
        Act::Compare => super::compare::open(app),
        Act::Pin => {
            app.clips.toggle_pin();
            Task::batch([keep_in_view(app), focus_input()])
        }
        Act::Reveal => reveal(app),
        Act::Forget => {
            app.clips.forget();
            focus_input()
        }
    }
}

fn move_selection(app: &mut App, delta: isize, extend: bool) -> Task<Message> {
    let c = &mut app.clips;
    if c.rows.is_empty() {
        return Task::none();
    }
    let to = c
        .selected
        .saturating_add_signed(delta)
        .min(c.rows.len() - 1);
    c.row_pressed(to, extend, false);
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
    let content = match app.clips.take_for_paste(plain) {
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
    match paste_as(app.clips.previous, &content, plain) {
        Ok(()) => crate::hide(app),
        Err(e) => {
            app.clips.status = e;
            Task::none()
        }
    }
}

/// Puts `content` on the clipboard and presses Ctrl+V in `target`, the
/// window that was in front before Pixie opened. The caller hides Pixie
/// after; on an error it stays open to say what went wrong.
pub fn paste_into(target: isize, content: &ClipContent) -> Result<(), String> {
    paste_as(target, content, false)
}

#[cfg(windows)]
fn paste_as(target: isize, content: &ClipContent, plain: bool) -> Result<(), String> {
    super::win::paste::write(content, plain)
        .map_err(|e| format!("Couldn't put it on the clipboard: {e}."))?;
    if super::win::blocks_paste(target) {
        return Err(
            "That app runs as administrator, so Windows won't let Pixie paste \
            into it. It is on the clipboard: press Esc, then Ctrl+V."
                .into(),
        );
    }
    // Handed over while Pixie is still in front, which Windows allows; once
    // the popup is hidden Windows may have put another window there.
    super::win::restore_focus(target);
    super::win::paste_soon(target);
    Ok(())
}

#[cfg(not(windows))]
fn paste_as(_target: isize, _content: &ClipContent, _plain: bool) -> Result<(), String> {
    Ok(())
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

// Clip sets page.

/// A click or key on the sets page.
#[derive(Clone, Debug)]
pub enum SetsMsg {
    NameEdited(String),
    Save,
    Load(std::path::PathBuf),
    /// Update or Delete was clicked: ask first.
    Ask(super::Confirm),
    /// The question was answered yes.
    Confirmed,
    Cancel,
    Undo,
    OpenFolder,
    Back,
}

pub fn on_sets(app: &mut App, msg: SetsMsg) -> Task<Message> {
    let c = &mut app.clips;
    match msg {
        SetsMsg::NameEdited(name) => c.set_name = name,
        SetsMsg::Save => c.save_set(),
        SetsMsg::Load(path) => c.load_set(&path),
        SetsMsg::Ask(confirm) => c.confirm = Some(confirm),
        SetsMsg::Confirmed => match c.confirm.take() {
            Some(super::Confirm::Delete(path)) => c.delete_set(&path),
            Some(super::Confirm::Update(path)) => c.update_set(&path),
            None => {}
        },
        SetsMsg::Cancel => c.confirm = None,
        SetsMsg::Undo => c.undo_switch(),
        SetsMsg::OpenFolder => {
            let dir = c.sets_dir().to_path_buf();
            let _ = std::fs::create_dir_all(&dir);
            if let Err(e) = opener::open(&dir) {
                c.sets_outcome = Some(Err(format!("Couldn't open the folder: {e}")));
            }
        }
        SetsMsg::Back => return back(app),
    }
    Task::none()
}

/// The tray's Clip sets… or Settings' Manage clip sets: the popup on its
/// sets page.
pub fn show_sets(app: &mut App) -> Task<Message> {
    show(app).chain(open_sets(app))
}

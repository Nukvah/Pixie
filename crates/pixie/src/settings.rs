//! The Settings window: the hotkey, the clipboard history, the theme,
//! starting with Windows and updates.
//! Changes are saved as soon as they are made; there is no Save button.

use iced::widget::{button, checkbox, column, container, row, scrollable, space, text};
use iced::{border, window, Background, Border, Element, Fill, Length};
use pixie_clips::PopupStyle;

use crate::config::Theme;
use crate::ui::{self, pal};
use crate::{App, Message};

const WIDTH: f32 = 500.0;
const HEIGHT: f32 = 720.0;

pub fn window_settings() -> window::Settings {
    window::Settings {
        size: iced::Size::new(WIDTH, HEIGHT),
        resizable: false,
        position: window::Position::Centered,
        exit_on_close_request: false,
        icon: window::icon::from_rgba(crate::tray::picture(64), 64, 64).ok(),
        ..Default::default()
    }
}

/// A line under the hotkey: what just happened.
#[derive(Clone, Debug)]
pub enum Note {
    Info(String),
    Error(String),
}

pub fn view(app: &App) -> Element<'_, Message> {
    let p = pal();
    let (hotkey_row, note) = hotkey_rows(HotkeyField {
        label: &app.hotkey_label,
        recording: app.recording && !app.recording_clips,
        note: &app.hotkey_note,
        default: crate::config::Config::default().hotkey,
        record: Message::RecordHotkey,
        reset: Message::ResetHotkey,
        idle: "Press it in any app to open Pixie.",
    });

    let start = check_box(
        app.autostart,
        if cfg!(windows) {
            "Start Pixie when I sign in to Windows"
        } else {
            "Start Pixie when I sign in"
        },
        Message::ToggleAutostart,
    );
    let start_note: Element<'_, Message> = match &app.autostart_error {
        Some(e) => text(e).size(12).color(p.danger).into(),
        None => text("Pixie starts hidden and waits for the hotkey.")
            .size(12)
            .color(p.dim)
            .into(),
    };

    let themes = row(Theme::ALL.map(|t| theme_button(t, t == app.theme))).spacing(6);
    let theme_note: Element<'_, Message> = match &app.theme_error {
        Some(e) => text(e).size(12).color(p.danger).into(),
        None if app.theme == Theme::System => text(if cfg!(windows) {
            "Light or dark, as Windows' app mode is set."
        } else {
            "Light or dark, as the system is set."
        })
        .size(12)
        .color(p.dim)
        .into(),
        None => text("For the search bar and this window.")
            .size(12)
            .color(p.dim)
            .into(),
    };
    let updates = updates_section(app);
    // Only Windows can copy the screen behind the search bar.
    let glass: Element<'_, Message> = if cfg!(windows) {
        let toggle = check_box(
            app.glass_on,
            "Liquid glass behind the search bar",
            Message::ToggleGlass,
        );
        if app.glass_on {
            let styles = row(crate::config::GlassStyle::ALL
                .map(|s| choice(s.label(), s == app.glass_style, Message::PickGlassStyle(s))))
            .spacing(6);
            column![toggle, styles].spacing(8).into()
        } else {
            toggle
        }
    } else {
        space().height(0).into()
    };

    let body = column![
        text("Settings").size(22).font(ui::BOLD),
        space().height(6),
        section("Hotkey"),
        hotkey_row,
        note,
        space().height(4),
        line(),
        space().height(4),
        section("Clipboard history"),
        clips_section(app),
        space().height(4),
        line(),
        space().height(4),
        section("Theme"),
        themes,
        theme_note,
        glass,
        space().height(4),
        line(),
        space().height(4),
        section("Start-up"),
        start,
        start_note,
        space().height(4),
        line(),
        space().height(4),
        section("Updates"),
        updates,
        space().height(8),
        text("Changes are saved right away.")
            .size(11)
            .color(p.faint),
    ]
    .spacing(10)
    .padding(24);

    container(
        scrollable(body).direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::new()
                .width(4)
                .scroller_width(4)
                .margin(2),
        )),
    )
    .width(Fill)
    .height(Fill)
    .style(move |_| container::Style {
        background: Some(Background::Color(p.window_bg)),
        text_color: Some(p.text),
        ..Default::default()
    })
    .into()
}

fn check_box(on: bool, label: &str, msg: fn(bool) -> Message) -> Element<'_, Message> {
    let p = pal();
    checkbox(on)
        .label(label)
        .on_toggle(msg)
        .text_size(14)
        .size(18)
        .spacing(10)
        .style(move |_, status| {
            let checked = matches!(
                status,
                checkbox::Status::Active { is_checked: true }
                    | checkbox::Status::Hovered { is_checked: true }
            );
            let hovered = matches!(status, checkbox::Status::Hovered { .. });
            checkbox::Style {
                background: Background::Color(if checked {
                    p.primary
                } else if hovered {
                    p.control_hover
                } else {
                    p.field_bg
                }),
                icon_color: p.on_primary,
                border: Border {
                    color: p.control_border,
                    width: if checked { 0.0 } else { 1.0 },
                    radius: 5.0.into(),
                },
                text_color: Some(p.text),
            }
        })
        .into()
}

/// The version, what the updater is doing, its buttons and the daily-check
/// box.
fn updates_section(app: &App) -> Element<'_, Message> {
    use crate::update::{short, State, VERSION};
    let p = pal();
    let this = format!("Pixie {}", short(VERSION));
    let (status, button): (String, Option<Element<'_, Message>>) = match &app.update {
        State::Unsupported => (
            format!("{this}. Updates come with the installed Pixie (the setup program)."),
            None,
        ),
        State::Idle => (
            format!("{this}."),
            Some(push_button("Check now", Message::CheckUpdates, false)),
        ),
        State::Checking => (format!("{this}. Looking for a new version…"), None),
        State::Downloading { version, percent } => (
            format!("Downloading Pixie {}… {percent}%", short(version)),
            None,
        ),
        State::Ready(r) => (
            format!("Pixie {} is ready to install.", short(&r.version)),
            Some(push_button(
                "Restart to update",
                Message::InstallUpdate,
                true,
            )),
        ),
        State::UpToDate => (
            format!("{this} is the newest version."),
            Some(push_button("Check now", Message::CheckUpdates, false)),
        ),
        State::Failed(e) => (
            format!("{this}. Couldn't check for updates: {e}."),
            Some(push_button("Try again", Message::CheckUpdates, false)),
        ),
    };
    let mut top = row![text(status).size(14).color(p.text).width(Fill)]
        .spacing(10)
        .align_y(iced::Center);
    if let Some(b) = button {
        top = top.push(b);
    }
    let mut col = column![top].spacing(10);
    if let State::Ready(r) = &app.update {
        for n in r.notes.iter().take(4) {
            col = col.push(text(format!("• {n}")).size(12).color(p.dim));
        }
    }
    if app.update != State::Unsupported {
        col = col.push(check_box(
            app.updates_on,
            "Look for updates daily and download them in the background",
            Message::ToggleUpdates,
        ));
    }
    let note: Element<'_, Message> = match &app.update_error {
        Some(e) => text(e).size(12).color(p.danger).into(),
        None if app.update == State::Unsupported => text("").size(1).into(),
        None => text("Installing asks Windows for administrator rights once.")
            .size(12)
            .color(p.dim)
            .into(),
    };
    col.push(note).into()
}

/// One hotkey: the keys, Change (or Cancel while listening), Reset, and a
/// line under it.
struct HotkeyField<'a> {
    label: &'a str,
    recording: bool,
    note: &'a Option<Note>,
    default: String,
    record: Message,
    reset: Message,
    idle: &'static str,
}

fn hotkey_rows(f: HotkeyField<'_>) -> (Element<'_, Message>, Element<'_, Message>) {
    let p = pal();
    let recording = f.recording;
    let hotkey_box = container(
        text(if recording {
            "Press the new keys…".to_string()
        } else if f.label.is_empty() {
            "Not set".to_string()
        } else {
            f.label.to_string()
        })
        .size(15)
        .font(if recording { ui::FONT } else { ui::MONO })
        .color(if recording { p.accent } else { p.text }),
    )
    .padding([0, 14])
    .height(36)
    .center_y(36)
    .width(Fill)
    .style(move |_| container::Style {
        background: Some(Background::Color(p.field_bg)),
        border: Border {
            color: if recording {
                p.field_border_active
            } else {
                p.field_border
            },
            width: 1.0,
            radius: 8.0.into(),
        },
        ..Default::default()
    });
    let change = if recording {
        push_button("Cancel", Message::CancelHotkey, false)
    } else {
        push_button("Change", f.record, true)
    };
    let mut hotkey_row = row![hotkey_box, change].spacing(10).align_y(iced::Center);
    if !recording && f.label != f.default {
        hotkey_row = hotkey_row.push(push_button("Reset", f.reset, false));
    }
    let note: Element<'_, Message> = match f.note {
        Some(Note::Info(s)) => text(s.as_str()).size(12).color(p.dim).into(),
        Some(Note::Error(s)) => text(s.as_str()).size(12).color(p.danger).into(),
        None if recording => text("Hold Ctrl, Alt or Win and press a key. Esc cancels.")
            .size(12)
            .color(p.dim)
            .into(),
        None => text(f.idle).size(12).color(p.dim).into(),
    };
    (hotkey_row.into(), note)
}

/// Clipboard history: on or off, its hotkey, where it opens, how much it
/// keeps, what it records, and clearing it.
fn clips_section(app: &App) -> Element<'_, Message> {
    let p = pal();
    let c = &app.clips.settings;
    if !crate::clips::SUPPORTED {
        return text("Pixie remembers what you copy on Windows. Not on this system yet.")
            .size(12)
            .color(p.dim)
            .into();
    }
    let mut col = column![check_box(
        c.on,
        "Remember what I copy",
        Message::ToggleClips
    )]
    .spacing(10);
    if !c.on {
        col = col.push(
            text("Off: nothing is recorded, and its hotkey is free for other apps.")
                .size(12)
                .color(p.dim),
        );
        return col.into();
    }
    let label = if app.clips_hotkey_label.is_empty() && !app.recording_clips {
        &c.hotkey
    } else {
        &app.clips_hotkey_label
    };
    let (hotkey_row, note) = hotkey_rows(HotkeyField {
        label,
        recording: app.recording && app.recording_clips,
        note: &app.clips_hotkey_note,
        default: crate::config::Clips::default().hotkey,
        record: Message::RecordClipsHotkey,
        reset: Message::ResetClipsHotkey,
        idle: "Press it in any app to see what you copied; Enter pastes.",
    });
    let styles =
        row(PopupStyle::ALL.map(|s| choice(s.label(), s == c.style, Message::PickClipsStyle(s))))
            .spacing(6);
    let keep = choices(
        &[
            (1, "1 day"),
            (7, "7 days"),
            (30, "30 days"),
            (90, "90 days"),
            (0, "Always"),
        ],
        c.keep_days,
        |d| format!("{d} days"),
        Message::PickClipsKeepDays,
    );
    let max = choices(
        &[
            (500, "500"),
            (1000, "1,000"),
            (5000, "5,000"),
            (20000, "20,000"),
            (0, "No limit"),
        ],
        c.max,
        |n| n.to_string(),
        Message::PickClipsMax,
    );
    let actions = row![
        push_button("Clip sets…", Message::OpenClipSets, false),
        push_button("Clear history", Message::ClearClips, false),
        push_button("Open folder", Message::OpenClipsFolder, false),
    ]
    .spacing(10);
    let outcome: Element<'_, Message> = match (&app.clips_error, &app.clips_info) {
        (Some(e), _) => text(e.as_str()).size(12).color(p.danger).into(),
        (None, Some(i)) => text(i.as_str()).size(12).color(p.dim).into(),
        (None, None) => text("Clear history forgets every clip but the pinned ones.")
            .size(12)
            .color(p.dim)
            .into(),
    };
    col.push(hotkey_row)
        .push(note)
        .push(small("Opens"))
        .push(styles)
        .push(small("Keeps clips for"))
        .push(keep)
        .push(small("And at most"))
        .push(max)
        .push(check_box(
            c.images,
            "Also remember copied images",
            Message::ToggleClipsImages,
        ))
        .push(check_box(
            c.files,
            "Also remember copied files and folders",
            Message::ToggleClipsFiles,
        ))
        .push(actions)
        .push(outcome)
        .into()
}

fn small(label: &str) -> Element<'_, Message> {
    text(label).size(12).color(pal().dim).into()
}

/// A row of preset values; a value set by hand in `config.txt` shows as
/// one more, chosen, entry.
fn choices<'a>(
    presets: &[(u32, &'static str)],
    current: u32,
    custom: fn(u32) -> String,
    msg: fn(u32) -> Message,
) -> Element<'a, Message> {
    let mut r = row![].spacing(6);
    for &(v, label) in presets {
        r = r.push(choice(label, v == current, msg(v)));
    }
    if !presets.iter().any(|(v, _)| *v == current) {
        r = r.push(choice_owned(custom(current), true, msg(current)));
    }
    r.into()
}

fn choice<'a>(label: &'static str, chosen: bool, msg: Message) -> Element<'a, Message> {
    choice_owned(label.to_string(), chosen, msg)
}

/// A small button that is ringed when chosen, like the theme buttons.
fn choice_owned<'a>(label: String, chosen: bool, msg: Message) -> Element<'a, Message> {
    let p = pal();
    button(
        text(label)
            .size(12)
            .font(if chosen { ui::BOLD } else { ui::FONT })
            .color(if chosen { p.accent } else { p.text })
            .center(),
    )
    .padding([0, 10])
    .height(30)
    .on_press(msg)
    .style(move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if chosen {
                p.selected
            } else if hovered {
                p.control_hover
            } else {
                p.control
            })),
            text_color: p.text,
            border: Border {
                color: p.selected_ring,
                width: if chosen { 1.0 } else { 0.0 },
                radius: 7.0.into(),
            },
            ..Default::default()
        }
    })
    .into()
}

fn section(title: &str) -> Element<'_, Message> {
    text(title).size(13).font(ui::BOLD).color(pal().dim).into()
}

fn line<'a>() -> Element<'a, Message> {
    container(space())
        .width(Fill)
        .height(Length::Fixed(1.0))
        .style(|_| container::Style {
            background: Some(Background::Color(pal().line)),
            ..Default::default()
        })
        .into()
}

/// One choice of the theme row; the chosen one is tinted and ringed like a
/// selected result.
fn theme_button<'a>(theme: Theme, chosen: bool) -> Element<'a, Message> {
    let p = pal();
    let label = match theme {
        Theme::Dark => "Dark",
        Theme::Light => "Light",
        Theme::System => "Follow system",
    };
    button(
        text(label)
            .size(13)
            .font(if chosen { ui::BOLD } else { ui::FONT })
            .color(if chosen { p.accent } else { p.text })
            .center(),
    )
    .padding([0, 16])
    .height(36)
    .on_press(Message::PickTheme(theme))
    .style(move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if chosen {
                p.selected
            } else if hovered {
                p.control_hover
            } else {
                p.control
            })),
            text_color: p.text,
            border: Border {
                color: p.selected_ring,
                width: if chosen { 1.0 } else { 0.0 },
                radius: 8.0.into(),
            },
            ..Default::default()
        }
    })
    .into()
}

fn push_button(label: &str, msg: Message, primary: bool) -> Element<'_, Message> {
    let p = pal();
    button(
        text(label)
            .size(13)
            .color(if primary { p.on_primary } else { p.text })
            .center(),
    )
    .padding([0, 16])
    .height(36)
    .on_press(msg)
    .style(move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = match (primary, hovered) {
            (true, false) => p.primary,
            (true, true) => p.primary_hover,
            (false, false) => p.control,
            (false, true) => p.control_hover,
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if primary { p.on_primary } else { p.text },
            border: border::rounded(8),
            ..Default::default()
        }
    })
    .into()
}

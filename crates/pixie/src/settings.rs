//! The Settings window: the hotkey, the theme and starting with Windows.
//! Changes are saved as soon as they are made; there is no Save button.

use iced::widget::{button, checkbox, column, container, row, space, text};
use iced::{border, window, Background, Border, Element, Fill, Length};

use crate::config::Theme;
use crate::ui::{self, pal};
use crate::{App, Message};

const WIDTH: f32 = 500.0;
const HEIGHT: f32 = 620.0;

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
    let hotkey_box = container(
        text(if app.recording {
            "Press the new keys…".to_string()
        } else if app.hotkey_label.is_empty() {
            "Not set".to_string()
        } else {
            app.hotkey_label.clone()
        })
        .size(15)
        .font(if app.recording { ui::FONT } else { ui::MONO })
        .color(if app.recording { p.accent } else { p.text }),
    )
    .padding([0, 14])
    .height(36)
    .center_y(36)
    .width(Fill)
    .style(move |_| container::Style {
        background: Some(Background::Color(p.field_bg)),
        border: Border {
            color: if app.recording {
                p.field_border_active
            } else {
                p.field_border
            },
            width: 1.0,
            radius: 8.0.into(),
        },
        ..Default::default()
    });

    let change = if app.recording {
        push_button("Cancel", Message::CancelHotkey, false)
    } else {
        push_button("Change", Message::RecordHotkey, true)
    };
    let mut hotkey_row = row![hotkey_box, change].spacing(10).align_y(iced::Center);
    if !app.recording && app.hotkey_label != crate::config::Config::default().hotkey {
        hotkey_row = hotkey_row.push(push_button("Reset", Message::ResetHotkey, false));
    }

    let note: Element<'_, Message> = match &app.hotkey_note {
        Some(Note::Info(s)) => text(s).size(12).color(p.dim).into(),
        Some(Note::Error(s)) => text(s).size(12).color(p.danger).into(),
        None if app.recording => text("Hold Ctrl, Alt or Win and press a key. Esc cancels.")
            .size(12)
            .color(p.dim)
            .into(),
        None => text("Press it in any app to open Pixie.")
            .size(12)
            .color(p.dim)
            .into(),
    };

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

    let body = column![
        text("Settings").size(22).font(ui::BOLD),
        space().height(6),
        section("Hotkey"),
        hotkey_row,
        note,
        space().height(4),
        line(),
        space().height(4),
        section("Theme"),
        themes,
        theme_note,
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
        space::vertical(),
        text("Changes are saved right away.")
            .size(11)
            .color(p.faint),
    ]
    .spacing(10)
    .padding(24);

    container(body)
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

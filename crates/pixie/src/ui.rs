//! Pixie's search bar: a frameless window with the query on top, up to eight
//! result rows, and a footer that lists the keys for the selected row.
//! `main.rs` fills the rows on every keystroke; this file only draws them.
//!
//! The window is drawn in software (iced's tiny-skia renderer). On Windows
//! the system blurs what is behind it (acrylic) and draws the rounded
//! corners and shadow; elsewhere the panel is drawn opaque.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};

use iced::widget::text::Span;
use iced::widget::{
    button, column, container, rich_text, row, scrollable, space, svg, text, text_input, Id,
};
use iced::{border, font, window, Background, Border, Color, Element, Fill, Font, Length};

use crate::{App, Message};

/// Logical width of the window.
pub const WIDTH: f32 = 680.0;
pub const ROW_HEIGHT: f32 = 52.0;
/// Space above and below the rows inside the list.
pub const LIST_PAD: f32 = 6.0;
const HEADER: f32 = 56.0;
const FOOTER: f32 = 40.0;
const ACTION_HEIGHT: f32 = 40.0;
const RADIUS: f32 = 14.0;

pub const INPUT: &str = "query";
pub const LIST: &str = "results";

#[cfg(windows)]
pub const FONT: Font = Font::with_name("Segoe UI");
#[cfg(not(windows))]
pub const FONT: Font = Font::DEFAULT;
#[cfg(windows)]
pub const MONO: Font = Font::with_name("Consolas");
#[cfg(not(windows))]
pub const MONO: Font = Font::MONOSPACE;
pub const BOLD: Font = Font {
    weight: font::Weight::Semibold,
    ..FONT
};

pub const fn rgba(c: u32) -> Color {
    Color::from_rgba(
        ((c >> 24) & 0xff) as f32 / 255.0,
        ((c >> 16) & 0xff) as f32 / 255.0,
        ((c >> 8) & 0xff) as f32 / 255.0,
        (c & 0xff) as f32 / 255.0,
    )
}

/// Every colour Pixie draws with, for one theme. Icon strokes are written
/// as hex because the icons are SVG documents.
pub struct Palette {
    /// The panel when nothing blurs the backdrop.
    pub panel: Color,
    /// The panel over the system's blur: a tint, so the blur shows through.
    pub panel_blurred: Color,
    /// Tint Windows mixes into the acrylic blur (red, green, blue, alpha).
    #[cfg_attr(not(windows), allow(dead_code))]
    pub acrylic: (u8, u8, u8, u8),
    pub border: Color,
    pub text: Color,
    pub dim: Color,
    pub faint: Color,
    pub accent: Color,
    pub accent_svg: &'static str,
    pub selected: Color,
    pub selected_ring: Color,
    pub hover: Color,
    pub selection: Color,
    pub danger: Color,
    pub line: Color,
    pub kbd_text: Color,
    pub kbd_bg: Color,
    pub hint: Color,
    pub badge_text: Color,
    pub badge_bg: Color,
    pub footer_bg: Color,
    /// Icon tile background and stroke: apps, settings, folders, files, and
    /// the rest (commands, sums, web search).
    pub kinds: [(Color, &'static str); 5],
    /// The Settings window.
    pub window_bg: Color,
    pub field_bg: Color,
    pub field_border: Color,
    pub field_border_active: Color,
    pub control: Color,
    pub control_hover: Color,
    pub control_border: Color,
    pub primary: Color,
    pub primary_hover: Color,
    /// Text on a primary button or a ticked box.
    pub on_primary: Color,
}

pub const DARK: Palette = Palette {
    panel: rgba(0x111117f2),
    panel_blurred: rgba(0x111117c4),
    acrylic: (14, 14, 20, 150),
    border: rgba(0xffffff17),
    text: rgba(0xf4f4f8ff),
    dim: rgba(0x9a9aabff),
    faint: rgba(0x8e8ea0ff),
    accent: rgba(0xa99bffff),
    accent_svg: "#a99bff",
    selected: rgba(0xa99bff26),
    selected_ring: rgba(0xa99bff59),
    hover: rgba(0xffffff0a),
    selection: rgba(0xa99bff55),
    danger: rgba(0xff9c8fff),
    line: rgba(0xffffff12),
    kbd_text: rgba(0xdadae4ff),
    kbd_bg: rgba(0xffffff14),
    hint: rgba(0xa4a4b4ff),
    badge_text: rgba(0xc9c9d6ff),
    badge_bg: rgba(0xffffff0f),
    footer_bg: rgba(0xffffff05),
    kinds: [
        (rgba(0xa99bff29), "#a99bff"),
        (rgba(0x6fc3ff24), "#8fd0ff"),
        (rgba(0x7ee0b524), "#8be6bd"),
        (rgba(0xffb86b24), "#ffc285"),
        (rgba(0xffffff12), "#c9c9d6"),
    ],
    window_bg: rgba(0x14141aff),
    field_bg: rgba(0xffffff0d),
    field_border: rgba(0xffffff1a),
    field_border_active: rgba(0xa99bff99),
    control: rgba(0xffffff12),
    control_hover: rgba(0xffffff1f),
    control_border: rgba(0xffffff33),
    primary: rgba(0x7c6cf0ff),
    primary_hover: rgba(0x8b7cf6ff),
    on_primary: rgba(0xf4f4f8ff),
};

pub const LIGHT: Palette = Palette {
    panel: rgba(0xf8f8fbf2),
    panel_blurred: rgba(0xf9f9fcb8),
    acrylic: (243, 243, 248, 120),
    border: rgba(0x0000001f),
    text: rgba(0x1c1c26ff),
    dim: rgba(0x5d5d6eff),
    faint: rgba(0x6c6c7eff),
    accent: rgba(0x6248e0ff),
    accent_svg: "#6248e0",
    selected: rgba(0x6248e01c),
    selected_ring: rgba(0x6248e04d),
    hover: rgba(0x0000000a),
    selection: rgba(0x6248e040),
    danger: rgba(0xc2392aff),
    line: rgba(0x00000014),
    kbd_text: rgba(0x3b3b4aff),
    kbd_bg: rgba(0x0000000f),
    hint: rgba(0x5d5d6eff),
    badge_text: rgba(0x4a4a5aff),
    badge_bg: rgba(0x0000000d),
    footer_bg: rgba(0x00000006),
    kinds: [
        (rgba(0x6248e01f), "#6248e0"),
        (rgba(0x1c7fd01f), "#1a72bd"),
        (rgba(0x1a9a6a1f), "#16805a"),
        (rgba(0xe07a1a24), "#b35c0c"),
        (rgba(0x0000000d), "#5d5d6e"),
    ],
    window_bg: rgba(0xf6f6f9ff),
    field_bg: rgba(0xffffffff),
    field_border: rgba(0x00000024),
    field_border_active: rgba(0x6248e0a6),
    control: rgba(0x0000000d),
    control_hover: rgba(0x00000017),
    control_border: rgba(0x00000040),
    primary: rgba(0x6248e0ff),
    primary_hover: rgba(0x7059e8ff),
    on_primary: rgba(0xffffffff),
};

static LIGHT_ON: AtomicBool = AtomicBool::new(false);

/// Switches every window to the light or the dark colours.
pub fn set_light(light: bool) {
    LIGHT_ON.store(light, Ordering::Relaxed);
}

/// Whether the light colours are in use.
pub fn is_light() -> bool {
    LIGHT_ON.load(Ordering::Relaxed)
}

/// The colours to draw with now.
pub fn pal() -> &'static Palette {
    if LIGHT_ON.load(Ordering::Relaxed) {
        &LIGHT
    } else {
        &DARK
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub text: String,
    pub hit: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    App,
    Setting,
    Command,
    Folder,
    File,
    Calc,
    Web,
}

impl Kind {
    pub fn of(k: pixie_core::ItemKind) -> Kind {
        use pixie_core::ItemKind as K;
        match k {
            K::App => Kind::App,
            K::Setting => Kind::Setting,
            K::Command => Kind::Command,
            K::Folder => Kind::Folder,
            K::File => Kind::File,
        }
    }

    /// Icon background and stroke colours, and the icon's SVG path.
    fn look(self) -> (Color, &'static str, &'static str) {
        let k = &pal().kinds;
        match self {
            Kind::App => (k[0].0, k[0].1, "M4 5h16v14H4z M4 9h16"),
            Kind::Setting => (
                k[1].0,
                k[1].1,
                "M12 9a3 3 0 1 0 0 6a3 3 0 1 0 0-6z M19 12h2 M3 12h2 M12 3v2 M12 19v2",
            ),
            Kind::Folder => (k[2].0, k[2].1, "M3 6h6l2 2h10v11H3z"),
            Kind::File => (k[3].0, k[3].1, "M14 3H6v18h12V7z M14 3v4h4"),
            Kind::Calc => (k[4].0, k[4].1, "M5 9h14 M5 15h14"),
            Kind::Web => (
                k[4].0,
                k[4].1,
                "M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18z M3 12h18 M12 3c3 3.5 3 14.5 0 18 M12 3c-3 3.5-3 14.5 0 18",
            ),
            Kind::Command => (k[4].0, k[4].1, "M4 17l6-5-6-5 M12 19h8"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Row {
    pub name: Vec<Segment>,
    pub location: Vec<Segment>,
    pub badge: String,
    pub kind: Kind,
}

#[derive(Clone, Debug)]
pub struct ActionRow {
    pub label: String,
    pub key: String,
    pub danger: bool,
}

pub fn window_settings() -> window::Settings {
    window::Settings {
        size: iced::Size::new(WIDTH, HEADER),
        visible: false,
        resizable: false,
        decorations: false,
        transparent: true,
        level: window::Level::AlwaysOnTop,
        exit_on_close_request: false,
        #[cfg(windows)]
        platform_specific: window::settings::PlatformSpecific {
            skip_taskbar: true,
            undecorated_shadow: true,
            corner_preference: window::settings::platform::CornerPreference::Round,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Runs once the window exists, and again when the theme changes: asks
/// Windows to blur the backdrop with the theme's tint. Returns whether that
/// worked.
#[cfg(windows)]
pub fn setup_window(w: &dyn window::Window) -> bool {
    window_vibrancy::apply_acrylic(w, Some(pal().acrylic)).is_ok()
}

#[cfg(not(windows))]
pub fn setup_window(_: &dyn window::Window) -> bool {
    false
}

/// Centre the window horizontally, a quarter of the way down, on the
/// monitor with the mouse pointer.
#[cfg(windows)]
pub fn place_on_cursor_monitor(w: &dyn window::Window) {
    use raw_window_handle::RawWindowHandle;
    let Ok(RawWindowHandle::Win32(handle)) = w.window_handle().map(|h| h.as_raw()) else {
        return;
    };
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetWindowRect, SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    };
    let hwnd = handle.hwnd.get() as windows_sys::Win32::Foundation::HWND;
    // SAFETY: plain Win32 calls on our own window with stack-allocated
    // out-parameters.
    unsafe {
        let mut cursor = POINT { x: 0, y: 0 };
        GetCursorPos(&mut cursor);
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTOPRIMARY);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return;
        }
        let mut win: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut win) == 0 {
            return;
        }
        let m = info.rcMonitor;
        let width = win.right - win.left;
        let scale = width as f32 / WIDTH;
        let x = m.left + (m.right - m.left - width) / 2;
        let y = m.top + (m.bottom - m.top) / 4 - (24.0 * scale) as i32;
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Height of the result list for this many rows: eight show, the rest scroll.
pub fn list_height(rows: usize) -> f32 {
    rows.min(8) as f32 * ROW_HEIGHT + 2.0 * LIST_PAD
}

fn status_height(status: &str) -> f32 {
    if status.is_empty() {
        return 0.0;
    }
    // About 95 characters of 13 px text fit on a line.
    let lines = status.chars().count().div_ceil(95).max(1);
    (lines as f32 * 18.0 + 18.0).max(36.0)
}

/// Height of everything the window shows, so it can be sized to fit.
pub fn window_height(app: &App) -> f32 {
    let mut h = HEADER;
    if !app.rows.is_empty() || !app.status.is_empty() {
        h += 1.0;
    }
    h += status_height(&app.status);
    if app.show_actions {
        h += app.actions.len() as f32 * ACTION_HEIGHT + 2.0 * LIST_PAD;
    } else if !app.rows.is_empty() {
        h += list_height(app.rows.len());
    }
    if !app.rows.is_empty() {
        h += FOOTER;
    }
    h
}

pub fn view(app: &App, id: window::Id) -> Element<'_, Message> {
    if app.settings == Some(id) {
        return crate::settings::view(app);
    }
    let mut col = column![header(app)];
    if !app.rows.is_empty() || !app.status.is_empty() {
        col = col.push(line());
    }
    if !app.status.is_empty() {
        col = col.push(
            container(text(&app.status).size(13).color(pal().dim))
                .padding([0, 18])
                .height(status_height(&app.status))
                .center_y(Length::Fixed(status_height(&app.status))),
        );
    }
    if app.show_actions {
        col = col.push(action_panel(app));
    } else if !app.rows.is_empty() {
        col = col.push(results(app));
    }
    if !app.rows.is_empty() {
        col = col.push(footer(app));
    }

    let blurred = app.blurred;
    let p = pal();
    container(col)
        .width(Fill)
        .height(Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(if blurred {
                p.panel_blurred
            } else {
                p.panel
            })),
            // Windows rounds the corners and draws the edge of a blurred
            // window itself.
            border: if blurred {
                Border::default()
            } else {
                Border {
                    color: p.border,
                    width: 1.0,
                    radius: RADIUS.into(),
                }
            },
            ..Default::default()
        })
        .into()
}

fn line<'a>() -> Element<'a, Message> {
    container(space())
        .width(Fill)
        .height(1)
        .style(|_| container::Style {
            background: Some(Background::Color(pal().line)),
            ..Default::default()
        })
        .into()
}

fn header(app: &App) -> Element<'_, Message> {
    let p = pal();
    let input = text_input("", &app.query)
        .id(Id::new(INPUT))
        .on_input(Message::Edited)
        .size(20)
        .padding(0)
        .style(|_, _| text_input::Style {
            background: Background::Color(Color::TRANSPARENT),
            border: Border::default(),
            icon: p.dim,
            placeholder: p.dim,
            value: p.text,
            selection: p.selection,
        });
    row![
        icon(
            p.accent_svg,
            "M11 4a7 7 0 1 0 0 14a7 7 0 1 0 0-14z M20 20l-3.5-3.5",
            20.0,
            2.6
        ),
        input,
        text(&app.summary).size(12).color(p.dim),
    ]
    .spacing(12)
    .padding([0, 18])
    .height(HEADER)
    .align_y(iced::Center)
    .into()
}

/// A small line icon in the 24-unit grid the paths are written for.
fn icon<'a>(stroke: &str, path: &str, size: f32, width: f32) -> Element<'a, Message> {
    svg(svg_handle(stroke, path, width))
        .width(size)
        .height(size)
        .into()
}

/// SVG handles are made once per icon; making one hashes its bytes.
fn svg_handle(stroke: &str, path: &str, width: f32) -> svg::Handle {
    thread_local! {
        static CACHE: RefCell<Vec<(String, svg::Handle)>> = const { RefCell::new(Vec::new()) };
    }
    let key = format!("{stroke}|{path}|{width}");
    CACHE.with(|c| {
        if let Some((_, h)) = c.borrow().iter().find(|(k, _)| *k == key) {
            return h.clone();
        }
        let doc = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="{path}" fill="none" stroke="{stroke}" stroke-width="{width}" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        );
        let h = svg::Handle::from_memory(doc.into_bytes());
        c.borrow_mut().push((key, h.clone()));
        h
    })
}

fn kind_icon<'a>(kind: Kind) -> Element<'a, Message> {
    let (bg, stroke, path) = kind.look();
    container(icon(stroke, path, 18.0, 2.4))
        .width(32)
        .height(32)
        .center(32)
        .style(move |_| container::Style {
            background: Some(Background::Color(bg)),
            border: border::rounded(8),
            ..Default::default()
        })
        .into()
}

/// Name or path with the matched letters in the accent colour.
fn highlighted(segments: &[Segment], size: f32, color: Color) -> Element<'_, Message> {
    let spans: Vec<Span<'_, (), Font>> = segments
        .iter()
        .map(|s| {
            Span::new(s.text.as_str())
                .color(if s.hit { pal().accent } else { color })
                .font(if s.hit { BOLD } else { FONT })
        })
        .collect();
    container(rich_text(spans).size(size).wrapping(text::Wrapping::None))
        .width(Fill)
        .height(size * 1.4)
        .clip(true)
        .into()
}

fn kbd(key: &str) -> Element<'_, Message> {
    container(text(key).size(11).font(MONO).color(pal().kbd_text))
        .padding([0, 6])
        .height(20)
        .center_y(20)
        .style(|_| container::Style {
            background: Some(Background::Color(pal().kbd_bg)),
            border: border::rounded(4),
            ..Default::default()
        })
        .into()
}

fn hint<'a>(key: &'a str, label: &'a str) -> Element<'a, Message> {
    row![kbd(key), text(label).size(12).color(pal().hint)]
        .spacing(6)
        .align_y(iced::Center)
        .into()
}

fn result_row(i: usize, r: &Row, selected: bool) -> Element<'_, Message> {
    let p = pal();
    let mut names = column![highlighted(
        &r.name,
        if r.kind == Kind::Calc { 20.0 } else { 15.0 },
        p.text
    )]
    .spacing(2)
    .width(Fill);
    if !r.location.is_empty() {
        names = names.push(highlighted(&r.location, 12.0, p.dim));
    }
    let badge = container(text(&r.badge).size(11).color(p.badge_text))
        .padding([0, 8])
        .height(22)
        .center_y(22)
        .style(|_| container::Style {
            background: Some(Background::Color(p.badge_bg)),
            border: border::rounded(6),
            ..Default::default()
        });
    let ctrl = text(if i < 9 {
        format!("Ctrl {}", i + 1)
    } else {
        String::new()
    })
    .size(11)
    .font(MONO)
    .color(p.faint)
    .width(44)
    .align_x(iced::Right);
    let content = row![kind_icon(r.kind), names, badge, ctrl]
        .spacing(12)
        .padding([0, 12])
        .height(ROW_HEIGHT)
        .align_y(iced::Center);
    button(content)
        .padding(0)
        .width(Fill)
        .on_press(Message::Clicked(i))
        .style(move |_, status| row_style(selected, status))
        .into()
}

fn row_style(selected: bool, status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let p = pal();
    button::Style {
        background: if selected {
            Some(Background::Color(p.selected))
        } else if hovered {
            Some(Background::Color(p.hover))
        } else {
            None
        },
        border: Border {
            color: p.selected_ring,
            width: if selected { 1.0 } else { 0.0 },
            radius: 9.0.into(),
        },
        text_color: p.text,
        ..Default::default()
    }
}

fn results(app: &App) -> Element<'_, Message> {
    let rows = app
        .rows
        .iter()
        .enumerate()
        .map(|(i, r)| result_row(i, r, i == app.selected));
    scrollable(column(rows).padding([LIST_PAD, 6.0]))
        .id(Id::new(LIST))
        .on_scroll(|v| Message::Scrolled(v.absolute_offset().y))
        .direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::new()
                .width(4)
                .scroller_width(4)
                .margin(2),
        ))
        .height(list_height(app.rows.len()))
        .into()
}

fn action_panel(app: &App) -> Element<'_, Message> {
    let rows = app.actions.iter().enumerate().map(|(i, a)| {
        let selected = i == app.action_selected;
        let p = pal();
        button(
            row![
                text(&a.label)
                    .size(14)
                    .color(if a.danger { p.danger } else { p.text })
                    .width(Fill),
                text(&a.key).size(11).font(MONO).color(p.faint),
            ]
            .padding([0, 12])
            .height(ACTION_HEIGHT)
            .align_y(iced::Center),
        )
        .padding(0)
        .width(Fill)
        .on_press(Message::ClickedAction(i))
        .style(move |_, status| button::Style {
            border: border::rounded(8),
            ..row_style(selected, status)
        })
        .into()
    });
    column(rows).padding(LIST_PAD).into()
}

fn footer(app: &App) -> Element<'_, Message> {
    let kind = app.rows.get(app.selected).map(|r| r.kind);
    let has_path = matches!(kind, Some(Kind::App | Kind::File | Kind::Folder));
    let open_verb = match kind {
        Some(Kind::App) => "Open app",
        Some(Kind::Setting) => "Open setting",
        Some(Kind::Command) => "Run",
        Some(Kind::Calc) => "Copy result",
        Some(Kind::Web) => "Search the web",
        _ => "Open",
    };
    let mut hints = row![].spacing(18).align_y(iced::Center);
    if app.is_renaming() {
        hints = hints
            .push(hint("Enter", "Rename"))
            .push(hint("Esc", "Cancel"));
    } else if app.show_actions {
        hints = hints.push(hint("Esc", "Back"));
    } else {
        hints = hints.push(hint("Enter", open_verb));
        if has_path {
            hints = hints
                .push(hint("Ctrl Enter", crate::actions::REVEAL_LABEL))
                .push(hint("Ctrl C", "Copy path"))
                .push(space::horizontal())
                .push(hint("Tab", "Actions"));
        }
    }
    // The cogwheel sits in the right corner, after Actions when shown.
    if app.show_actions || app.is_renaming() || !has_path {
        hints = hints.push(space::horizontal());
    }
    hints = hints.push(settings_button());
    column![
        line(),
        container(hints)
            .padding([0, 16])
            .width(Fill)
            .height(FOOTER - 1.0)
            .center_y(Length::Fixed(FOOTER - 1.0))
            .style(|_| container::Style {
                background: Some(Background::Color(pal().footer_bg)),
                ..Default::default()
            }),
    ]
    .into()
}

/// A cogwheel: eight teeth around a hub.
const COG: &str = "M19.07 9.81 L21.41 10.09 L21.41 13.91 L19.07 14.19 L18.55 15.45 L20.00 17.30 L17.30 20.00 L15.45 18.55 L14.19 19.07 L13.91 21.41 L10.09 21.41 L9.81 19.07 L8.55 18.55 L6.70 20.00 L4.00 17.30 L5.45 15.45 L4.93 14.19 L2.59 13.91 L2.59 10.09 L4.93 9.81 L5.45 8.55 L4.00 6.70 L6.70 4.00 L8.55 5.45 L9.81 4.93 L10.09 2.59 L13.91 2.59 L14.19 4.93 L15.45 5.45 L17.30 4.00 L20.00 6.70 L18.55 8.55z M12 9a3 3 0 1 0 0 6a3 3 0 1 0 0-6z";

/// The small cogwheel in the footer's right corner: opens Settings.
fn settings_button<'a>() -> Element<'a, Message> {
    let p = pal();
    button(
        container(icon(p.kinds[4].1, COG, 15.0, 1.8))
            .width(24)
            .height(24)
            .center(24),
    )
    .padding(0)
    .on_press(Message::OpenSettings)
    .style(move |_, status| button::Style {
        background: matches!(status, button::Status::Hovered | button::Status::Pressed)
            .then_some(Background::Color(p.kbd_bg)),
        border: border::rounded(6),
        ..Default::default()
    })
    .into()
}

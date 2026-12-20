//! The clips popup: the search field on top, a row of filters, the clip
//! list and a footer with the keys. It fills the window, whose size comes
//! from the popup style (a beam as wide as the search bar, or a tall
//! drawer by the tray).

use iced::widget::{
    button, column, container, image, row, scrollable, space, text, text_input, Id,
};
use iced::{border, Background, Border, Color, Element, Fill, Length};
use pixie_clips::{Filter, Kind, PopupStyle};

use super::ClipRow;
use crate::ui::{self, pal};
use crate::{App, Message};

pub const INPUT: &str = "clips-query";
pub const LIST: &str = "clips";
pub const ROW_HEIGHT: f32 = 52.0;
pub const LIST_PAD: f32 = 6.0;
const HEADER: f32 = 56.0;
const FILTERS: f32 = 36.0;
const FOOTER: f32 = 40.0;

/// The label of a filter, as the filter row shows it.
fn filter_label(f: Filter) -> &'static str {
    match f {
        Filter::All => "All",
        Filter::Text => "Text",
        Filter::Links => "Links",
        Filter::Images => "Images",
        Filter::Files => "Files",
        Filter::Colors => "Colours",
        Filter::Code => "Code",
        Filter::Pinned => "Pinned",
    }
}

pub fn view(app: &App) -> Element<'_, Message> {
    let c = &app.clips;
    let drawer = c.settings.style == PopupStyle::Drawer;
    let mut col = column![header(app), ui::line(), filters(c.filter, drawer)];
    if !c.status.is_empty() {
        col = col.push(
            container(text(&c.status).size(12).color(pal().dim))
                .padding([4, 18])
                .width(Fill),
        );
    }
    col = col.push(if c.rows.is_empty() {
        empty(app)
    } else {
        list(app)
    });
    col = col.push(footer(app, drawer));
    ui::panel(app.blurred, col.into())
}

fn header(app: &App) -> Element<'_, Message> {
    let p = pal();
    let c = &app.clips;
    let input = text_input("Search clips", &c.query)
        .id(Id::new(INPUT))
        .on_input(Message::ClipsEdited)
        .size(18)
        .padding(0)
        .style(move |_, _| text_input::Style {
            background: Background::Color(Color::TRANSPARENT),
            border: Border::default(),
            icon: p.dim,
            placeholder: p.faint,
            value: p.text,
            selection: p.selection,
        });
    let mut r = row![ui::quiet(p.accent_svg, "copy", 20.0), input]
        .spacing(12)
        .padding([0, 18])
        .height(HEADER)
        .align_y(iced::Center);
    if c.paused() {
        r = r.push(badge("Paused"));
    }
    r.push(text(&c.count_label).size(12).color(p.dim)).into()
}

fn badge(label: &str) -> Element<'_, Message> {
    let p = pal();
    container(text(label).size(11).color(p.badge_text))
        .padding([0, 8])
        .height(22)
        .center_y(22)
        .style(move |_| container::Style {
            background: Some(Background::Color(p.badge_bg)),
            border: border::rounded(6),
            ..Default::default()
        })
        .into()
}

/// The kinds of clip to show: every filter in a beam; in the narrow drawer
/// just the current one, which Tab changes.
fn filters<'a>(current: Filter, drawer: bool) -> Element<'a, Message> {
    let p = pal();
    let chip = move |f: Filter| -> Element<'a, Message> {
        let chosen = f == current;
        button(
            text(filter_label(f))
                .size(12)
                .font(if chosen { ui::BOLD } else { ui::FONT })
                .color(if chosen { p.accent } else { p.dim }),
        )
        .padding([3, 10])
        .on_press(Message::ClipsFilter(f))
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: if chosen {
                    Some(Background::Color(p.selected))
                } else if hovered {
                    Some(Background::Color(p.hover))
                } else {
                    None
                },
                border: Border {
                    color: p.selected_ring,
                    width: if chosen { 1.0 } else { 0.0 },
                    radius: 7.0.into(),
                },
                text_color: p.text,
                ..Default::default()
            }
        })
        .into()
    };
    let r = if drawer {
        row![
            chip(current),
            space::horizontal(),
            ui::hint("Tab", "Next kind")
        ]
    } else {
        row(Filter::ALL.map(chip)).spacing(2)
    };
    container(r.align_y(iced::Center))
        .padding([0, 12])
        .height(FILTERS)
        .center_y(Length::Fixed(FILTERS))
        .width(Fill)
        .into()
}

fn list(app: &App) -> Element<'_, Message> {
    let c = &app.clips;
    let rows = c
        .rows
        .iter()
        .enumerate()
        .map(|(i, r)| clip_row(i, r, i == c.selected));
    scrollable(column(rows).padding([LIST_PAD, 6.0]))
        .id(Id::new(LIST))
        .on_scroll(|v| Message::ClipsScrolled(v.absolute_offset().y))
        .direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::new()
                .width(4)
                .scroller_width(4)
                .margin(2),
        ))
        .height(Fill)
        .into()
}

fn clip_row(i: usize, r: &ClipRow, selected: bool) -> Element<'_, Message> {
    let p = pal();
    let title = container(
        text(&r.title)
            .size(14)
            .color(p.text)
            .wrapping(text::Wrapping::None),
    )
    .width(Fill)
    .height(20)
    .clip(true);
    let meta = container(
        text(&r.meta)
            .size(12)
            .color(p.dim)
            .wrapping(text::Wrapping::None),
    )
    .width(Fill)
    .height(17)
    .clip(true);
    let mut content = row![picture(r), column![title, meta].spacing(2).width(Fill)]
        .spacing(12)
        .padding([0, 12])
        .height(ROW_HEIGHT)
        .align_y(iced::Center);
    if r.pinned {
        content = content.push(ui::quiet(p.accent_svg, "star", 14.0));
    }
    button(content)
        .padding(0)
        .width(Fill)
        .on_press(Message::ClipClicked(i))
        .style(move |_, status| ui::row_style(selected, status))
        .into()
}

/// A thumbnail for images, the colour for colours, else the kind's icon.
fn picture(r: &ClipRow) -> Element<'_, Message> {
    if let Some(h) = &r.thumb {
        return container(image(h.clone()).width(32).height(32))
            .width(32)
            .height(32)
            .center(32)
            .clip(true)
            .style(|_| container::Style {
                border: border::rounded(6),
                ..Default::default()
            })
            .into();
    }
    if let Some(colour) = r.swatch {
        let ring = pal().border;
        return container(space())
            .width(32)
            .height(32)
            .style(move |_| container::Style {
                background: Some(Background::Color(colour)),
                border: Border {
                    color: ring,
                    width: 1.0,
                    radius: 8.0.into(),
                },
                ..Default::default()
            })
            .into();
    }
    ui::kind_icon(ui::Kind::Clip, &r.art)
}

/// What the list says when there is nothing to list.
fn empty(app: &App) -> Element<'_, Message> {
    let p = pal();
    let c = &app.clips;
    let line = if !super::SUPPORTED {
        "The clipboard history works on Windows for now.".to_string()
    } else if let Some(e) = &c.store_error {
        e.clone()
    } else if !c.settings.on {
        "The clipboard history is off. Turn it on in Settings.".to_string()
    } else if !c.query.trim().is_empty() || c.filter != Filter::All {
        "No clips match.".to_string()
    } else {
        "Nothing copied yet. Copy something and it shows up here.".to_string()
    };
    container(text(line).size(13).color(p.dim))
        .padding([18, 18])
        .width(Fill)
        .height(Fill)
        .into()
}

fn footer(app: &App, drawer: bool) -> Element<'_, Message> {
    let c = &app.clips;
    let kind = c.rows.get(c.selected).map(|r| r.kind);
    let mut hints = row![].spacing(18).align_y(iced::Center);
    if kind.is_some() {
        hints = hints.push(ui::hint("Enter", "Paste"));
        if !drawer {
            if matches!(kind, Some(Kind::Files | Kind::Image)) {
                hints = hints.push(ui::hint("Ctrl O", "Show in folder"));
            } else {
                hints = hints.push(ui::hint("Shift Enter", "Plain text"));
            }
            hints = hints.push(ui::hint("Ctrl P", "Pin"));
            hints = hints.push(ui::hint("Ctrl Del", "Forget"));
        } else {
            hints = hints.push(ui::hint("Ctrl P", "Pin"));
        }
    }
    hints = hints.push(space::horizontal()).push(ui::settings_button());
    column![
        ui::line(),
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

/// Height of the visible part of the list in a window `height` tall, for
/// keeping the selection in view.
pub fn visible_list_height(height: f32, has_status: bool) -> f32 {
    let status = if has_status { 24.0 } else { 0.0 };
    (height - HEADER - 1.0 - FILTERS - status - FOOTER - 2.0 * LIST_PAD).max(ROW_HEIGHT)
}

//! The clips popup: the search field on top, a row of filters, the clip
//! list and a footer with the keys. Right-click (or the Menu key) swaps the
//! list for the clip's actions; the sets button (or Ctrl+S) for the clip
//! sets page. It fills the window, whose size comes from the popup style (a
//! beam as wide as the search bar, or a tall drawer by the tray).

use iced::widget::{
    button, column, container, image, mouse_area, row, scrollable, space, text, text_input, Id,
};
use iced::{border, Background, Border, Color, Element, Fill, Length};
use pixie_clips::sets::SetRow;
use pixie_clips::{Filter, Kind, PopupStyle};

use super::flow::SetsMsg;
use super::{ClipRow, Confirm, Page};
use crate::ui::{self, pal};
use crate::{App, Message};

pub const INPUT: &str = "clips-query";
pub const SET_NAME: &str = "clips-set-name";
pub const LIST: &str = "clips";
pub const ROW_HEIGHT: f32 = 52.0;
pub const LIST_PAD: f32 = 6.0;
const HEADER: f32 = 56.0;
const FILTERS: f32 = 36.0;
const FOOTER: f32 = 40.0;
const MENU_ROW: f32 = 40.0;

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
    let col = match c.page {
        Page::Sets => column![sets_header(), ui::line(), sets_page(app, drawer)],
        Page::List | Page::Menu => {
            let mut col = column![header(app), ui::line(), filters(c.filter, drawer)];
            if !c.status.is_empty() {
                col = col.push(
                    container(text(&c.status).size(12).color(pal().dim))
                        .padding([4, 18])
                        .width(Fill),
                );
            }
            col = col.push(if c.page == Page::Menu {
                menu(app)
            } else if c.rows.is_empty() {
                empty(app)
            } else {
                list(app)
            });
            col.push(footer(app, drawer))
        }
    };
    ui::panel(app.blurred, col.into())
}

fn header(app: &App) -> Element<'_, Message> {
    let p = pal();
    let c = &app.clips;
    let placeholder = match c.filter {
        Filter::All => "Search clips".to_string(),
        f => format!("Search {}", filter_label(f).to_lowercase()),
    };
    let input = text_input(&placeholder, &c.query)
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
        .padding(iced::Padding {
            top: 0.0,
            right: 12.0,
            bottom: 0.0,
            left: 18.0,
        })
        .height(HEADER)
        .align_y(iced::Center);
    if c.paused() {
        r = r.push(badge("Paused"));
    }
    let count = if c.marked.len() > 1 {
        format!("{} selected", c.marked.len())
    } else {
        c.count_label.clone()
    };
    r.push(text(count).size(12).color(p.dim))
        .push(icon_button("list", Message::OpenClipSets))
        .into()
}

/// A small icon button in the header.
fn icon_button<'a>(name: &'static str, msg: Message) -> Element<'a, Message> {
    let p = pal();
    button(
        container(ui::quiet(p.kinds[4].1, name, 16.0))
            .width(28)
            .height(28)
            .center(28),
    )
    .padding(0)
    .on_press(msg)
    .style(move |_, status| button::Style {
        background: matches!(status, button::Status::Hovered | button::Status::Pressed)
            .then_some(Background::Color(p.kbd_bg)),
        border: border::rounded(6),
        ..Default::default()
    })
    .into()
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
    let one = move |f: Filter| -> Element<'a, Message> {
        chip(filter_label(f), f == current, Message::ClipsFilter(f))
    };
    let r = if drawer {
        row![
            one(current),
            space::horizontal(),
            ui::hint("Tab", "Next kind")
        ]
    } else {
        row(Filter::ALL.map(one)).spacing(2)
    };
    container(r.align_y(iced::Center))
        .padding([0, 12])
        .height(FILTERS)
        .center_y(Length::Fixed(FILTERS))
        .width(Fill)
        .into()
}

/// A small text button, ringed when chosen.
fn chip<'a>(label: &'a str, chosen: bool, msg: Message) -> Element<'a, Message> {
    let p = pal();
    button(
        text(label)
            .size(12)
            .font(if chosen { ui::BOLD } else { ui::FONT })
            .color(if chosen { p.accent } else { p.dim }),
    )
    .padding([3, 10])
    .on_press(msg)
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
}

fn list(app: &App) -> Element<'_, Message> {
    let c = &app.clips;
    let rows = c.rows.iter().enumerate().map(|(i, r)| {
        let look = Look {
            cursor: i == c.selected,
            marked: c.is_marked(r.id),
            hovered: c.hovered == Some(i),
        };
        clip_row(i, r, look)
    });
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

/// How a row is drawn: the keyboard's row is ringed, marked rows tinted.
#[derive(Clone, Copy)]
struct Look {
    cursor: bool,
    marked: bool,
    hovered: bool,
}

fn clip_row(i: usize, r: &ClipRow, look: Look) -> Element<'_, Message> {
    let p = pal();
    let title = container(
        text(&r.title)
            .size(14)
            .font(if r.kind == Kind::Code {
                ui::MONO
            } else {
                ui::FONT
            })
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
    let tile = container(content)
        .width(Fill)
        .style(move |_| container::Style {
            background: if look.cursor || look.marked {
                Some(Background::Color(p.selected))
            } else if look.hovered {
                Some(Background::Color(p.hover))
            } else {
                None
            },
            border: Border {
                color: p.selected_ring,
                width: if look.cursor { 1.0 } else { 0.0 },
                radius: 9.0.into(),
            },
            ..Default::default()
        });
    mouse_area(tile)
        .on_press(Message::ClipPressed(i))
        .on_double_click(Message::ClipDouble(i))
        .on_right_press(Message::ClipMenu(i))
        .on_enter(Message::ClipHover(Some(i)))
        .on_exit(Message::ClipHover(None))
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

/// The right-click menu, in place of the list.
fn menu(app: &App) -> Element<'_, Message> {
    let c = &app.clips;
    let p = pal();
    let mut col = column![].padding(LIST_PAD);
    if let Some(r) = c.rows.get(c.selected) {
        let what = if c.target_count() > 1 {
            format!("{} clips", c.target_count())
        } else {
            r.title.clone()
        };
        col = col.push(
            container(
                text(what)
                    .size(12)
                    .color(p.dim)
                    .wrapping(text::Wrapping::None),
            )
            .padding([6, 12])
            .width(Fill)
            .clip(true),
        );
    }
    for (i, (act, label)) in c.menu.iter().enumerate() {
        let selected = i == c.menu_selected;
        let danger = *act == super::Act::Forget;
        col = col.push(
            button(
                row![text(label.as_str())
                    .size(14)
                    .color(if danger { p.danger } else { p.text })
                    .width(Fill)]
                .padding([0, 12])
                .height(MENU_ROW)
                .align_y(iced::Center),
            )
            .padding(0)
            .width(Fill)
            .on_press(Message::ClipAct(i))
            .style(move |_, status| button::Style {
                border: border::rounded(8),
                ..ui::row_style(selected, status)
            }),
        );
    }
    container(col).height(Fill).into()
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
    } else if !c.query.trim().is_empty() {
        format!(
            "No clips match “{}”. Try fewer letters, or press Esc to clear.",
            c.query.trim()
        )
    } else if c.filter != Filter::All {
        let what = match c.filter {
            Filter::Pinned => "Nothing pinned yet.".to_string(),
            f => format!("No {} yet.", filter_label(f).to_lowercase()),
        };
        format!("{what} Press Tab for another kind, or Esc to show all.")
    } else {
        "Nothing copied yet. Copy some text, a file or an image and it shows up here.".to_string()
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
    let n = c.target_count();
    let mut hints = row![].spacing(18).align_y(iced::Center);
    if c.page == Page::Menu {
        hints = hints
            .push(ui::hint("Enter", "Do it"))
            .push(ui::hint("Esc", "Back"));
    } else if kind.is_some() {
        hints = hints.push(ui::hint("Enter", if n > 1 { "Paste all" } else { "Paste" }));
        if drawer {
            hints = hints.push(ui::hint("Ctrl P", "Pin"));
        } else {
            if n == 1 && matches!(kind, Some(Kind::Files | Kind::Image)) {
                hints = hints.push(ui::hint("Ctrl O", "Show in folder"));
            } else {
                hints = hints.push(ui::hint("Shift Enter", "Plain text"));
            }
            hints = hints
                .push(ui::hint("Ctrl P", "Pin"))
                .push(ui::hint("Ctrl S", "Save as set"));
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

// The clip sets page.

fn sets_header<'a>() -> Element<'a, Message> {
    let p = pal();
    row![
        icon_button("arrow-left-long", Message::ClipSets(SetsMsg::Back)),
        text("Clip sets").size(18).font(ui::BOLD).color(p.text),
        space::horizontal(),
        ui::hint("Esc", "Back"),
    ]
    .spacing(10)
    .padding(iced::Padding {
        top: 0.0,
        right: 18.0,
        bottom: 0.0,
        left: 12.0,
    })
    .height(HEADER)
    .align_y(iced::Center)
    .into()
}

fn sets_page(app: &App, drawer: bool) -> Element<'_, Message> {
    let p = pal();
    let c = &app.clips;
    let small = |s: &'static str| text(s).size(12).color(p.dim);
    let name = text_input("Set name, such as Starfall launch", &c.set_name)
        .id(Id::new(SET_NAME))
        .on_input(|t| Message::ClipSets(SetsMsg::NameEdited(t)))
        .on_submit(Message::ClipSets(SetsMsg::Save))
        .size(14)
        .padding([7, 10])
        .style(move |_, status| text_input::Style {
            background: Background::Color(p.field_bg),
            border: Border {
                color: if matches!(status, text_input::Status::Focused { .. }) {
                    p.field_border_active
                } else {
                    p.field_border
                },
                width: 1.0,
                radius: 8.0.into(),
            },
            icon: p.dim,
            placeholder: p.faint,
            value: p.text,
            selection: p.selection,
        });
    let mut col = column![
        section("Save the clips as a set"),
        small("Every clip, pinned ones and images included. Saving under a name that exists replaces that set."),
        row![name, action("Save", Message::ClipSets(SetsMsg::Save), true)]
            .spacing(8)
            .align_y(iced::Center),
    ]
    .spacing(8)
    .padding([12, 18]);
    match &c.sets_outcome {
        Some(Ok(s)) => col = col.push(text(s.as_str()).size(12).color(p.accent)),
        Some(Err(s)) => col = col.push(text(s.as_str()).size(12).color(p.danger)),
        None => {}
    }
    col = col.push(space().height(4)).push(section("Sets")).push(small(
        "Loading a set replaces the current clips, pinned ones too. The clips from before are kept under Previous clips.",
    ));
    if c.set_rows.is_empty() {
        col = col.push(small("No sets yet."));
    }
    for r in &c.set_rows {
        col = col.push(set_item(r, true, c.confirm.as_ref(), drawer));
    }
    col = col
        .push(space().height(4))
        .push(section("Previous clips"))
        .push(small(
            "The clips as they were before each switch; the newest 5 are kept.",
        ));
    if c.snapshot_rows.is_empty() {
        col = col.push(small("None yet."));
    }
    for r in &c.snapshot_rows {
        col = col.push(set_item(r, false, c.confirm.as_ref(), drawer));
    }
    let mut buttons = row![].spacing(8);
    if c.can_undo_switch() {
        buttons = buttons.push(action(
            "Back to previous clips",
            Message::ClipSets(SetsMsg::Undo),
            false,
        ));
    }
    buttons = buttons.push(action(
        "Open sets folder",
        Message::ClipSets(SetsMsg::OpenFolder),
        false,
    ));
    col = col.push(space().height(4)).push(buttons);
    scrollable(col)
        .direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::new()
                .width(4)
                .scroller_width(4)
                .margin(2),
        ))
        .height(Fill)
        .into()
}

fn section(title: &str) -> Element<'_, Message> {
    text(title).size(13).font(ui::BOLD).color(pal().dim).into()
}

/// One set: its name and details, then Load, Update and Delete, or the
/// question while Update or Delete waits to be confirmed.
fn set_item<'a>(
    r: &'a SetRow,
    can_update: bool,
    confirm: Option<&Confirm>,
    drawer: bool,
) -> Element<'a, Message> {
    let p = pal();
    let asking = match confirm {
        Some(Confirm::Delete(path)) if *path == r.path => Some(true),
        Some(Confirm::Update(path)) if *path == r.path => Some(false),
        _ => None,
    };
    let mut col = column![
        text(&r.name).size(14).font(ui::BOLD).color(p.text),
        text(&r.detail).size(12).color(p.dim),
    ]
    .spacing(4);
    let buttons = match asking {
        Some(delete) => {
            col = col.push(
                text(if delete {
                    "Delete this set? Its file is removed."
                } else {
                    "Replace this set with the current clips?"
                })
                .size(13)
                .color(p.text),
            );
            row![
                action(
                    if delete { "Delete" } else { "Update set" },
                    Message::ClipSets(SetsMsg::Confirmed),
                    true
                ),
                action("Cancel", Message::ClipSets(SetsMsg::Cancel), false),
            ]
        }
        None => {
            let mut b = row![];
            if !r.active {
                b = b.push(action(
                    "Load",
                    Message::ClipSets(SetsMsg::Load(r.path.clone())),
                    false,
                ));
                if can_update {
                    b = b.push(action(
                        "Update",
                        Message::ClipSets(SetsMsg::Ask(Confirm::Update(r.path.clone()))),
                        false,
                    ));
                }
            }
            b.push(action(
                "Delete",
                Message::ClipSets(SetsMsg::Ask(Confirm::Delete(r.path.clone()))),
                false,
            ))
        }
    };
    col = col.push(buttons.spacing(if drawer { 6 } else { 8 }));
    let ringed = r.active || asking.is_some();
    container(col)
        .padding(10)
        .width(Fill)
        .style(move |_| container::Style {
            border: Border {
                color: if ringed { p.selected_ring } else { p.line },
                width: 1.0,
                radius: 8.0.into(),
            },
            ..Default::default()
        })
        .into()
}

fn action(label: &str, msg: Message, primary: bool) -> Element<'_, Message> {
    let p = pal();
    button(
        text(label)
            .size(12)
            .color(if primary { p.on_primary } else { p.text })
            .center(),
    )
    .padding([0, 12])
    .height(30)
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
            border: border::rounded(7),
            ..Default::default()
        }
    })
    .into()
}

/// Height of the visible part of the list in a window `height` tall, for
/// keeping the selection in view.
pub fn visible_list_height(height: f32, has_status: bool) -> f32 {
    let status = if has_status { 24.0 } else { 0.0 };
    (height - HEADER - 1.0 - FILTERS - status - FOOTER - 2.0 * LIST_PAD).max(ROW_HEIGHT)
}

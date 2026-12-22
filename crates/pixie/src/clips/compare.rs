//! The window that compares two copied texts or text files side by side,
//! with the words that differ marked. Of two clips the older one is on the
//! left. Closing the window drops both texts.

use std::f32::consts::FRAC_PI_2;

use iced::keyboard::{key::Named, Key};
use iced::widget::operation::{self, AbsoluteOffset, RelativeOffset};
use iced::widget::text::{Span, Wrapping};
use iced::widget::{column, container, rich_text, row, scrollable, space, stack, text, Id};
use iced::{border, gradient, window, Background, Color, Element, Fill, Font, Radians, Size, Task};
use pixie_clips::compare::{compare, Comparison, Line, Outcome, Row, MAX_ROWS};

use crate::ui::{self, pal};
use crate::{App, Message};

const SCROLL: &str = "compare";
const TEXT: f32 = 14.0;
const PAD: f32 = 10.0;

/// One of the two texts.
pub struct Side {
    pub text: String,
    /// "Older", "Newer" or a file's name.
    pub name: String,
    /// "Notepad · 5 min", or the file's folder.
    pub meta: String,
    pub code: bool,
}

/// What the window shows.
pub struct Compare {
    pub window: window::Id,
    result: Comparison,
    /// "3 lines differ".
    summary: String,
    /// Name and details of each side.
    titles: [(String, String); 2],
    font: Font,
    /// Width of the line numbers; none when both texts are one line.
    numbers: Option<f32>,
    /// How far the texts are scrolled, in logical pixels.
    scroll: f32,
    /// Counts scrolls; see [`nudge`].
    nudge: u8,
}

fn window_settings() -> window::Settings {
    window::Settings {
        size: Size::new(960.0, 640.0),
        min_size: Some(Size::new(480.0, 280.0)),
        position: window::Position::Centered,
        exit_on_close_request: false,
        icon: window::icon::from_rgba(crate::tray::picture(64), 64, 64).ok(),
        ..Default::default()
    }
}

/// Compare in the right-click menu: hides the popup and shows the two
/// selected clips, in the window that is open already if there is one.
pub fn open(app: &mut App) -> Task<Message> {
    let sides = match app.clips.take_for_compare() {
        Ok(Some(sides)) => sides,
        Ok(None) => {
            app.clips.refresh();
            return Task::none();
        }
        Err(e) => {
            app.clips.status = e;
            return Task::none();
        }
    };
    let hide = crate::hide(app);
    show(app, hide, sides)
}

fn show(app: &mut App, before: Task<Message>, sides: [Side; 2]) -> Task<Message> {
    let (id, opened) = match &app.compare {
        Some(c) => (c.window, scroll_to_top()),
        None => {
            let (id, open) = window::open(window_settings());
            (id, open.discard())
        }
    };
    app.compare = Some(Compare::new(id, sides));
    before.chain(opened).chain(window::gain_focus(id))
}

pub fn close(app: &mut App) -> Task<Message> {
    match app.compare.take() {
        Some(c) => window::close(c.window),
        None => Task::none(),
    }
}

/// The texts scrolled, or are about to. The list's height changes by a
/// fraction of a pixel, which makes iced redraw it once as a whole.
/// Otherwise it redraws around each moved row, over and over where those
/// overlap, which took ten times as long. Five heights, because iced may
/// compare with a frame before the last one.
fn nudge(app: &mut App) {
    if let Some(c) = &mut app.compare {
        c.nudge = (c.nudge + 1) % 5;
    }
}

/// The list reports its position, also when only its height changed, which
/// at the end moves it a little: that must not nudge it again, or it would
/// never rest.
pub fn scrolled(app: &mut App, y: f32) {
    if let Some(c) = &mut app.compare {
        if (c.scroll - y).abs() >= 1.0 {
            c.scroll = y;
            nudge(app);
        }
    }
}

pub fn on_key(app: &mut App, key: Key) -> Task<Message> {
    nudge(app);
    let by = |y| operation::scroll_by(SCROLL, AbsoluteOffset { x: 0.0, y });
    match key.as_ref() {
        Key::Named(Named::Escape) => close(app),
        Key::Named(Named::ArrowUp) => by(-60.0),
        Key::Named(Named::ArrowDown) => by(60.0),
        Key::Named(Named::PageUp) => by(-400.0),
        Key::Named(Named::PageDown | Named::Space) => by(400.0),
        Key::Named(Named::Home) => scroll_to_top(),
        Key::Named(Named::End) => operation::snap_to(SCROLL, RelativeOffset::END),
        _ => Task::none(),
    }
}

fn scroll_to_top() -> Task<Message> {
    operation::snap_to(SCROLL, RelativeOffset::START)
}

impl Compare {
    fn new(window: window::Id, [left, right]: [Side; 2]) -> Compare {
        let result = compare(&left.text, &right.text);
        let lines = left.text.lines().count().max(right.text.lines().count());
        Compare {
            window,
            summary: summary(result.outcome),
            font: if left.code || right.code {
                ui::MONO
            } else {
                ui::FONT
            },
            numbers: (lines > 1).then(|| lines.to_string().len() as f32 * 7.0 + 14.0),
            titles: [(left.name, left.meta), (right.name, right.meta)],
            result,
            scroll: 0.0,
            nudge: 0,
        }
    }
}

fn summary(outcome: Outcome) -> String {
    match outcome {
        Outcome::Identical => "No differences".into(),
        Outcome::LineBreaks => "Only line breaks differ".into(),
        Outcome::Differ(1) => "1 line differs".into(),
        Outcome::Differ(n) => format!("{} lines differ", crate::group(n)),
    }
}

pub fn view(c: &Compare) -> Element<'_, Message> {
    let p = pal();
    let header = row![
        text(&c.summary).size(16).font(ui::BOLD),
        space::horizontal(),
        ui::hint("Esc", "Close"),
    ]
    .padding([0, 18])
    .height(48)
    .align_y(iced::Center);

    let body: Element<'_, Message> = match c.result.outcome {
        Outcome::Identical => note("Both have exactly the same text."),
        Outcome::LineBreaks => note(
            "Every line is the same. Only the kind of line breaks (Windows or Unix), or a line break at the end, is different.",
        ),
        Outcome::Differ(_) => {
            let mut rows = column![].padding([6, 0]);
            for r in &c.result.rows {
                rows = rows.push(compared_row(c, r));
            }
            if c.result.cut {
                rows = rows.push(fold(format!(
                    "These texts are very long. Only the first {} rows and the start of very long lines are shown.",
                    crate::group(MAX_ROWS)
                )));
            }
            column![
                row![
                    side_title(&c.titles[0], p.left_words),
                    divider(),
                    side_title(&c.titles[1], p.right_words),
                ]
                .height(34),
                ui::line(),
                stack![
                    container(divider()).center_x(Fill),
                    scrollable(rows)
                    .id(Id::new(SCROLL))
                    .on_scroll(|v| Message::CompareScrolled(v.absolute_offset().y))
                    .direction(scrollable::Direction::Vertical(
                        scrollable::Scrollbar::new()
                            .width(6)
                            .scroller_width(6)
                            .margin(2),
                    ))
                    .width(Fill)
                    .height(Fill),
                ],
                space().height(c.nudge as f32 * 0.125),
            ]
            .into()
        }
    };
    container(column![header, ui::line(), body])
        .width(Fill)
        .height(Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(p.window_bg)),
            text_color: Some(p.text),
            ..Default::default()
        })
        .into()
}

fn note(line: &str) -> Element<'_, Message> {
    container(text(line).size(14).color(pal().dim))
        .padding(18)
        .into()
}

/// "Older", "Newer" or a file name, where it is from, and its colour.
fn side_title((name, meta): &(String, String), colour: Color) -> Element<'_, Message> {
    let p = pal();
    let dot = container(space())
        .width(10)
        .height(10)
        .style(move |_| container::Style {
            background: Some(Background::Color(colour)),
            border: border::rounded(3),
            ..Default::default()
        });
    container(
        row![
            dot,
            text(name).size(13).font(ui::BOLD).wrapping(Wrapping::None),
            text(meta)
                .size(12)
                .color(p.dim)
                .wrapping(Wrapping::None)
                .width(Fill),
        ]
        .spacing(8)
        .align_y(iced::Center),
    )
    .padding([0, 18])
    .width(Fill)
    .center_y(Fill)
    .clip(true)
    .into()
}

fn divider<'a>() -> Element<'a, Message> {
    container(space())
        .width(1)
        .height(Fill)
        .style(|_| container::Style {
            background: Some(Background::Color(pal().line)),
            ..Default::default()
        })
        .into()
}

fn compared_row<'a>(c: &'a Compare, r: &'a Row) -> Element<'a, Message> {
    let p = pal();
    let (left, right, differs) = match r {
        Row::Fold(n) => return fold(format!("{} equal lines", crate::group(*n))),
        Row::Same(l, r) => (Some(l), Some(r), false),
        Row::Differ(l, r) => (l.as_ref(), r.as_ref(), true),
    };
    // A side without the line is grey, so the gap reads as a gap.
    let back = |line: Option<&Line>, colour| match line {
        Some(_) => colour,
        None => p.footer_bg,
    };
    let (l, r) = (back(left, p.left_line), back(right, p.right_line));
    // One background for both halves gives them the same height. (A stack
    // would too, but it makes a layer per row, which scrolls slowly.)
    container(row![
        cell(c, left, p.left_words),
        cell(c, right, p.right_words),
    ])
    .style(move |_| container::Style {
        background: differs.then(|| {
            gradient::Linear::new(Radians(FRAC_PI_2))
                .add_stop(0.0, l)
                .add_stop(0.4999, l)
                .add_stop(0.5001, r)
                .add_stop(1.0, r)
                .into()
        }),
        ..Default::default()
    })
    .into()
}

fn cell<'a>(c: &'a Compare, line: Option<&'a Line>, mark: Color) -> Element<'a, Message> {
    let p = pal();
    let Some(line) = line else {
        return space().width(Fill).into();
    };
    let spans: Vec<Span<'_, (), Font>> = line
        .parts
        .iter()
        .map(|part| {
            Span::new(part.text.as_str())
                .background_maybe(part.changed.then_some(mark))
                .border(border::rounded(3))
        })
        .collect();
    let words = rich_text(spans)
        .size(TEXT)
        .font(c.font)
        .color(p.text)
        .wrapping(Wrapping::WordOrGlyph)
        .width(Fill);
    let mut content = row![].spacing(PAD);
    if let Some(width) = c.numbers {
        content = content.push(
            text(line.number)
                .size(11)
                .line_height(iced::Pixels(TEXT * 1.3))
                .font(ui::MONO)
                .color(p.faint)
                .width(width)
                .align_x(iced::Right),
        );
    }
    container(content.push(words))
        .padding(iced::Padding {
            top: 2.0,
            right: PAD,
            bottom: 2.0,
            left: if c.numbers.is_some() { 0.0 } else { 18.0 },
        })
        .width(Fill)
        .into()
}

fn fold<'a>(label: String) -> Element<'a, Message> {
    let p = pal();
    container(text(label).size(12).color(p.dim))
        .center_x(Fill)
        .padding([5, 18])
        .style(move |_| container::Style {
            background: Some(Background::Color(p.footer_bg)),
            ..Default::default()
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summaries_read_naturally() {
        assert_eq!(summary(Outcome::Identical), "No differences");
        assert_eq!(summary(Outcome::Differ(1)), "1 line differs");
        assert_eq!(summary(Outcome::Differ(1200)), "1,200 lines differ");
    }
}

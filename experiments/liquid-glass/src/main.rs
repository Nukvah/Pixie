//! Standalone test for a "liquid glass" panel drawn in software.
//!
//! Before the window exists, the part of the screen it will cover is copied
//! once. The glass is then computed on the CPU from that copy (bent at the
//! edges, coloured fringes, a bright rim, a soft shadow) and handed to iced's
//! tiny-skia renderer as one image. The window never moves, so the copy stays
//! lined up with what is behind it; outside the glass the window shows the
//! copy unchanged, which looks like a transparent window.
//!
//! `liquid-glass --plain` opens the same window with a flat panel and no
//! screen copy, to compare memory. Esc closes the window. Memory is printed
//! every second and shown in the window.

mod memory;
mod screen;

use std::time::{Duration, Instant};

use liquid_glass::glass;

use iced::widget::{button, column, container, image, stack, text};
use iced::{window, Color, Element, Length, Point, Size, Subscription, Task};

/// Window size in logical pixels. The glass panel sits inside it, with a
/// margin for the shadow.
const WINDOW: (f32, f32) = (720.0, 460.0);
const MARGIN: f32 = 40.0;

struct App {
    background: image::Handle,
    logical: Size,
    mode: &'static str,
    render_ms: f64,
    memory: memory::Stats,
}

#[derive(Debug, Clone)]
enum Message {
    Tick,
    Close,
}

fn main() -> iced::Result {
    let plain = std::env::args().any(|a| a == "--plain");
    let started = Instant::now();

    screen::make_dpi_aware();
    let scale = screen::scale();
    let (screen_w, screen_h) = screen::size();

    let width = (WINDOW.0 * scale).round() as u32;
    let height = (WINDOW.1 * scale).round() as u32;
    // Centred, in the upper third like a launcher.
    let x = (screen_w as i32 - width as i32) / 2;
    let y = (screen_h as i32 - height as i32) / 3;

    let shape = glass::Shape {
        width,
        height,
        inset: MARGIN * scale,
        radius: 30.0 * scale,
        bezel: 28.0 * scale,
        scale,
    };

    let pixels = if plain {
        glass::plain(&shape)
    } else {
        let backdrop = screen::capture(x, y, width, height);
        glass::render(&shape, &backdrop)
        // The screen copy is dropped here; only the finished image is kept.
    };
    let render_ms = started.elapsed().as_secs_f64() * 1000.0;
    println!(
        "{} mode, {}x{} px at {:.2}x, prepared in {:.1} ms",
        if plain { "plain" } else { "glass" },
        width,
        height,
        scale,
        render_ms
    );

    let background = image::Handle::from_rgba(width, height, pixels);
    let logical = Size::new(width as f32 / scale, height as f32 / scale);
    let mode = if plain { "plain panel (no screen copy)" } else { "liquid glass" };

    iced::application(
        move || App {
            background: background.clone(),
            logical,
            mode,
            render_ms,
            memory: memory::Stats::now(),
        },
        update,
        view,
    )
    .title("Liquid glass test")
    .subscription(subscription)
    .window(window::Settings {
        size: logical,
        position: window::Position::Specific(Point::new(x as f32 / scale, y as f32 / scale)),
        resizable: false,
        decorations: false,
        ..window::Settings::default()
    })
    .run()
}

fn update(app: &mut App, message: Message) -> Task<Message> {
    match message {
        Message::Tick => {
            app.memory = memory::Stats::now();
            println!("{}", app.memory);
            Task::none()
        }
        Message::Close => iced::exit(),
    }
}

fn view(app: &App) -> Element<'_, Message> {
    let ink = Color::from_rgba8(255, 255, 255, 0.95);
    let info = column![
        text("Pixie liquid glass test").size(22).color(ink),
        text(app.mode).size(14).color(ink),
        text(format!("prepared in {:.1} ms", app.render_ms)).size(14).color(ink),
        text(app.memory.to_string()).size(14).color(ink),
        button(text("Close (Esc)").size(13)).on_press(Message::Close),
    ]
    .spacing(8);

    let label = container(container(info).padding(16).style(|_| container::Style {
        background: Some(Color::from_rgba8(0, 0, 0, 0.35).into()),
        border: iced::border::rounded(12),
        ..container::Style::default()
    }))
    .center(Length::Fill);

    stack![
        image(app.background.clone())
            .width(app.logical.width)
            .height(app.logical.height)
            .filter_method(image::FilterMethod::Nearest),
        label,
    ]
    .into()
}

fn subscription(_: &App) -> Subscription<Message> {
    let ticks = Subscription::run(ticker).map(|_| Message::Tick);
    let esc = iced::event::listen_with(|event, _, _| match event {
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
            ..
        }) => Some(Message::Close),
        _ => None,
    });
    Subscription::batch([ticks, esc])
}

/// One message a second, from a plain thread (the thread-pool executor has
/// no timer of its own).
fn ticker() -> iced::futures::channel::mpsc::UnboundedReceiver<()> {
    let (sender, receiver) = iced::futures::channel::mpsc::unbounded();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(1));
        if sender.unbounded_send(()).is_err() {
            break;
        }
    });
    receiver
}

//! Standalone test for a "liquid glass" panel drawn in software.
//!
//! Before the window shows, the part of the screen it will cover is copied.
//! The glass is computed on the CPU from that copy (bent edges, coloured
//! fringes, a rim that mirrors nearby colours, a soft shadow) and handed to
//! iced as one image. The window never moves, so the copy stays lined up with
//! what is behind it; outside the glass the window shows the copy unchanged,
//! which looks like a transparent window.
//!
//! Flags:
//!   --plain          flat panel, no screen copy (to compare memory)
//!   --live           copy and redraw ~30 times a second; the window is left
//!                    out of screen captures so it doesn't copy itself
//!   --look=N         start on look N (1-6, see below); default 2
//!   --trim           when hidden, hand unused pages back to Windows
//!   --cycle          open 6 s, hide 10 s, reopen 6 s, then quit, printing
//!                    memory every second with what state it was in
//! Keys: 1-6 switch looks (Snell bezel, thin rim, the kit's exact map, subtle,
//! frosted, clear rim only), - and + (or [ ]) weaken or strengthen the bend, B steps
//! the frost, H hides for 10 s, Esc quits. With the `gpu` feature, ICED_BACKEND=wgpu
//! picks the GPU renderer.

mod memory;
mod screen;

use std::time::{Duration, Instant};

use iced::widget::{button, column, container, image, stack, text};
use iced::{window, Color, Element, Length, Point, Size, Subscription, Task};
use liquid_glass::glass;

/// Window size in logical pixels. The glass panel sits inside it, with a
/// margin for the shadow.
const WINDOW: (f32, f32) = (720.0, 460.0);
const MARGIN: f32 = 40.0;
const HIDDEN_FOR: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy)]
struct Options {
    plain: bool,
    live: bool,
    trim: bool,
    cycle: bool,
}

struct App {
    options: Options,
    prepared: glass::Prepared,
    /// The last screen copy, kept so a new look can be drawn over it.
    backdrop: Vec<u8>,
    /// Physical position of the window on screen.
    origin: (i32, i32),
    background: Option<image::Handle>,
    logical: Size,
    window: Option<window::Id>,
    /// The window is left out of screen captures (needed before live copies).
    excluded: bool,
    hidden: bool,
    phase: &'static str,
    seconds: u32,
    last_ms: f64,
    frames: u32,
    memory: memory::Stats,
}

#[derive(Debug, Clone)]
enum Message {
    Opened(window::Id),
    RawId(u64),
    Second,
    Frame,
    Look(usize),
    Stronger(bool),
    Frost,
    Hide,
    Show,
    Close,
}

fn main() -> iced::Result {
    let args: Vec<String> = std::env::args().collect();
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let options = Options {
        plain: has("--plain"),
        live: has("--live"),
        trim: has("--trim"),
        cycle: has("--cycle"),
    };
    let first_look = args
        .iter()
        .find_map(|a| a.strip_prefix("--look=")?.parse::<usize>().ok())
        .and_then(|n| glass::PRESETS.get(n.wrapping_sub(1)).copied())
        .unwrap_or(glass::PRESETS[1]);

    screen::make_dpi_aware();
    let scale = screen::scale();
    let (screen_w, screen_h) = screen::size();
    let width = (WINDOW.0 * scale).round() as u32;
    let height = (WINDOW.1 * scale).round() as u32;
    // Centred, in the upper third like a launcher.
    let origin = ((screen_w as i32 - width as i32) / 2, (screen_h as i32 - height as i32) / 3);

    let shape = glass::Shape {
        width,
        height,
        inset: MARGIN * scale,
        radius: 30.0 * scale,
        bezel: 28.0 * scale,
        scale,
    };
    let mut app = App {
        options,
        prepared: glass::Prepared::new(shape, first_look),
        backdrop: Vec::new(),
        origin,
        background: None,
        logical: Size::new(width as f32 / scale, height as f32 / scale),
        window: None,
        excluded: false,
        hidden: false,
        phase: "open",
        seconds: 0,
        last_ms: 0.0,
        frames: 0,
        memory: memory::Stats::now(),
    };
    app.redraw();
    println!(
        "mode={} look={} trim={} {}x{} px at {:.2}x, first image in {:.1} ms",
        app.mode(),
        first_look.name,
        options.trim,
        width,
        height,
        scale,
        app.last_ms
    );

    let logical = app.logical;
    let position = Point::new(origin.0 as f32 / scale, origin.1 as f32 / scale);
    let app = std::sync::Mutex::new(Some(app));
    let boot = move || app.lock().expect("not poisoned").take().expect("booted once");
    iced::application(boot, update, view)
        .title("Liquid glass test")
        .subscription(subscription)
        .window(window::Settings {
            size: logical,
            position: window::Position::Specific(position),
            resizable: false,
            decorations: false,
            ..window::Settings::default()
        })
        .run()
}

impl App {
    fn mode(&self) -> &'static str {
        match (self.options.plain, self.options.live) {
            (true, _) => "plain",
            (false, false) => "glass",
            (false, true) => "glass-live",
        }
    }

    /// Copies the screen under the window and draws the glass over it.
    fn redraw(&mut self) {
        let started = Instant::now();
        let shape = *self.prepared.shape();
        if !self.options.plain {
            self.backdrop = screen::capture(self.origin.0, self.origin.1, shape.width, shape.height);
        }
        self.paint(started);
    }

    /// Draws the glass over the last screen copy.
    fn paint(&mut self, started: Instant) {
        let shape = *self.prepared.shape();
        let pixels = if self.options.plain || self.backdrop.is_empty() {
            glass::plain(&shape)
        } else {
            self.prepared.render(&self.backdrop)
        };
        self.background = Some(image::Handle::from_rgba(shape.width, shape.height, pixels));
        self.last_ms = started.elapsed().as_secs_f64() * 1000.0;
    }

    /// Switches to another look and redraws it at once.
    fn restyle(&mut self, look: glass::Look) {
        self.prepared = glass::Prepared::new(*self.prepared.shape(), look);
        println!("look: {} (bend x{:.2}, frost {:.1} px)", look.name, look.strength, look.blur);
        if !self.hidden {
            self.paint(Instant::now());
        }
    }

    fn hide(&mut self) -> Task<Message> {
        let Some(id) = self.window else { return Task::none() };
        if self.hidden {
            return Task::none();
        }
        self.hidden = true;
        self.phase = "hidden";
        // Nothing to draw while hidden: let go of the image and the copy.
        self.background = None;
        self.backdrop = Vec::new();
        let hide = window::set_mode(id, window::Mode::Hidden);
        let back = Task::perform(async { std::thread::sleep(HIDDEN_FOR) }, |_| Message::Show);
        if self.options.cycle {
            hide
        } else {
            Task::batch([hide, back])
        }
    }

    fn show(&mut self) -> Task<Message> {
        let Some(id) = self.window else { return Task::none() };
        self.hidden = false;
        self.phase = "reopened";
        // Copy while still hidden, as Pixie would on its hotkey.
        self.redraw();
        window::set_mode(id, window::Mode::Windowed)
    }
}

fn update(app: &mut App, message: Message) -> Task<Message> {
    match message {
        Message::Opened(id) => {
            app.window = Some(id);
            window::raw_id::<Message>(id).map(Message::RawId)
        }
        Message::RawId(raw) => {
            if app.options.live {
                app.excluded = screen::exclude_from_capture(raw);
                println!("left out of screen captures: {}", app.excluded);
            }
            Task::none()
        }
        Message::Second => {
            app.seconds += 1;
            app.memory = memory::Stats::now();
            let fps = std::mem::take(&mut app.frames);
            println!(
                "[{}] t={}s {} | last image {:.1} ms, {} images/s",
                app.phase, app.seconds, app.memory, app.last_ms, fps
            );
            if app.hidden && app.options.trim && app.phase == "hidden" {
                // A second after hiding, once the last frame is gone.
                screen::trim_working_set();
                app.phase = "hidden+trimmed";
            }
            if app.options.cycle {
                return match app.seconds {
                    6 => app.hide(),
                    16 => app.show(),
                    22 => iced::exit(),
                    _ => Task::none(),
                };
            }
            Task::none()
        }
        Message::Frame => {
            if app.excluded && !app.hidden {
                app.redraw();
                app.frames += 1;
            }
            Task::none()
        }
        Message::Look(n) => {
            app.restyle(glass::PRESETS[n]);
            Task::none()
        }
        Message::Stronger(up) => {
            let mut look = *app.prepared.look();
            look.strength *= if up { 1.25 } else { 0.8 };
            app.restyle(look);
            Task::none()
        }
        Message::Frost => {
            let mut look = *app.prepared.look();
            look.blur = match look.blur {
                b if b < 1.0 => 1.5,
                b if b < 3.0 => 4.0,
                b if b < 8.0 => 12.0,
                _ => 0.0,
            };
            app.restyle(look);
            Task::none()
        }
        Message::Hide => app.hide(),
        Message::Show => app.show(),
        Message::Close => iced::exit(),
    }
}

fn view(app: &App) -> Element<'_, Message> {
    let Some(background) = &app.background else {
        return text("").into();
    };
    let ink = Color::from_rgba8(255, 255, 255, 0.95);
    let info = column![
        text("Pixie liquid glass test").size(22).color(ink),
        text({
            let look = app.prepared.look();
            format!("{} · {} · bend x{:.2} · frost {:.1} px", app.mode(), look.name, look.strength, look.blur)
        })
        .size(14)
        .color(ink),
        text("1-6 looks · - + bend · B frost · H hide · Esc quit").size(13).color(ink),
        text(format!("last image {:.1} ms", app.last_ms)).size(14).color(ink),
        text(app.memory.to_string()).size(14).color(ink),
        button(text("Hide for 10 s (H)").size(13)).on_press(Message::Hide),
    ]
    .spacing(8);

    let label = container(container(info).padding(16).style(|_| container::Style {
        background: Some(Color::from_rgba8(0, 0, 0, 0.35).into()),
        border: iced::border::rounded(12),
        ..container::Style::default()
    }))
    .center(Length::Fill);

    stack![
        image(background.clone())
            .width(app.logical.width)
            .height(app.logical.height)
            .filter_method(image::FilterMethod::Nearest),
        label,
    ]
    .into()
}

fn subscription(app: &App) -> Subscription<Message> {
    let mut all = vec![
        window::open_events().map(Message::Opened),
        Subscription::run(every_second).map(|_| Message::Second),
        iced::event::listen_with(|event, _, _| {
            use iced::keyboard::{key::Named, Event, Key};
            match event {
                iced::Event::Keyboard(Event::KeyPressed { key, .. }) => match key.as_ref() {
                    Key::Named(Named::Escape) => Some(Message::Close),
                    Key::Character("h") => Some(Message::Hide),
                    Key::Character("b") => Some(Message::Frost),
                    Key::Character("[" | "-") => Some(Message::Stronger(false)),
                    Key::Character("]" | "+" | "=") => Some(Message::Stronger(true)),
                    Key::Character(c) => match c.parse::<usize>() {
                        Ok(n @ 1..=6) => Some(Message::Look(n - 1)),
                        _ => None,
                    },
                    _ => None,
                },
                _ => None,
            }
        }),
    ];
    if app.options.live && !app.hidden {
        all.push(Subscription::run(every_frame).map(|_| Message::Frame));
    }
    Subscription::batch(all)
}

fn every_second() -> iced::futures::channel::mpsc::UnboundedReceiver<()> {
    ticker(Duration::from_secs(1))
}

fn every_frame() -> iced::futures::channel::mpsc::UnboundedReceiver<()> {
    ticker(Duration::from_millis(33))
}

/// Messages at a fixed pace from a plain thread (the thread-pool executor
/// has no timer of its own).
fn ticker(pace: Duration) -> iced::futures::channel::mpsc::UnboundedReceiver<()> {
    let (sender, receiver) = iced::futures::channel::mpsc::unbounded();
    std::thread::spawn(move || loop {
        std::thread::sleep(pace);
        if sender.unbounded_send(()).is_err() {
            break;
        }
    });
    receiver
}

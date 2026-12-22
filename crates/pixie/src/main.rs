//! Pixie's UI process: owns the hotkey, the window and launching.

// No console window on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod actions;
mod autostart;
mod clips;
mod config;
mod files;
mod glass;
mod hotkey;
mod icons;
mod instance;
mod settings;
mod sources;
mod theme;
mod tray;
mod ui;
mod update;

use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use iced::futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};
use iced::futures::{Stream, StreamExt};
use iced::keyboard::{key::Named, key::Physical, Key, Modifiers};
use iced::widget::operation;
use iced::{event, window, Event, Size, Subscription, Task};
use pixie_core::rank::Frecency;
use pixie_core::{calc, Hit, Index, Item, ItemKind, Query};
use pixie_index::proto::WireHit;

use ui::{Row, Segment};

/// Rows shown per query; the list shows eight and scrolls.
const LIMIT: usize = 50;
/// A re-summon within this time keeps the last query.
const KEEP_QUERY: Duration = Duration::from_secs(60);

/// One result row: an item from the launcher's own index (apps, settings,
/// commands, recent files) or a file the indexer service found.
struct Found {
    item: Item,
    score: u32,
    name_hits: Vec<usize>,
    location_hits: Vec<usize>,
}

/// What the result rows currently stand for.
enum Shown {
    Hits(Vec<Found>),
    Calc(String),
    Web(String),
    Nothing,
}

/// How a row is activated: Enter, Shift+Enter, Ctrl+Enter, Alt+Enter or
/// Ctrl+C.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Open,
    Admin,
    /// Ctrl+Enter: paste the file (or the calculator's result) into the app
    /// that was in front before Pixie opened.
    Paste,
    Reveal,
    Copy,
}

/// Which part of Pixie the popup shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// The launcher: apps, settings, commands and files.
    Launcher,
    /// The clipboard history.
    Clips,
}

/// F2: the query field holds a new name for this result.
struct Renaming {
    item: Item,
    /// The query to go back to afterwards.
    query: String,
}

#[derive(Clone, Debug)]
pub enum Message {
    /// The query text changed.
    Edited(String),
    Key(window::Id, Key, Physical, Modifiers),
    /// A row was clicked.
    Clicked(usize),
    /// An entry of the action panel was clicked.
    ClickedAction(usize),
    Scrolled(f32),
    Focused(window::Id),
    FocusLost(window::Id),
    CloseRequested(window::Id),
    /// Settings: start listening for a new hotkey.
    RecordHotkey,
    CancelHotkey,
    ResetHotkey,
    ToggleAutostart(bool),
    /// The cogwheel in the search bar was clicked.
    OpenSettings,
    /// Settings: a theme was picked.
    PickTheme(config::Theme),
    /// The system switched between light and dark (reported by iced; on
    /// Windows the registry is read instead).
    #[cfg(not(windows))]
    SystemTheme(iced::theme::Mode),
    /// From other threads: hotkey presses, file answers, scan batches.
    Outside(Outside),
    /// The window was created: whether the system blurs its backdrop.
    Ready(bool),
    /// The screen behind the search bar was copied as it opened.
    GlassBackdrop(Option<glass::Backdrop>),
    /// The glass was drawn for a window this many physical pixels tall, in
    /// this style.
    GlassDrawn(u32, config::GlassStyle, iced::widget::image::Handle),
    /// Search again: a renamed file has reached the indexer by now.
    Refresh,
    /// Settings: look for a new version now.
    CheckUpdates,
    /// Settings or the "Update Pixie to …" command: install the downloaded
    /// update.
    InstallUpdate,
    /// Settings: look for updates daily, on or off.
    ToggleUpdates(bool),
    ToggleGlass(bool),
    PickGlassStyle(config::GlassStyle),
    /// The clips popup's search text changed.
    ClipsEdited(String),
    /// A clip was clicked: select it (Ctrl and Shift add to the selection).
    ClipPressed(usize),
    /// A clip was double-clicked: paste it.
    ClipDouble(usize),
    /// A clip was right-clicked: its menu.
    ClipMenu(usize),
    /// The mouse pointer is over this clip, or over none.
    ClipHover(Option<usize>),
    /// An entry of a clip's menu was clicked.
    ClipAct(usize),
    /// The clip sets button, the tray's Clip sets… or Settings' button.
    OpenClipSets,
    ClipSets(clips::flow::SetsMsg),
    /// The window comparing two clips was scrolled.
    CompareScrolled(f32),
    /// Ctrl, Shift, Alt or Win went down or up (for Ctrl- and Shift-clicks).
    Modifiers(Modifiers),
    /// A filter above the clips was clicked.
    ClipsFilter(pixie_clips::Filter),
    ClipsScrolled(f32),
    /// The window got a new size (the clips popup's depends on the style).
    Resized(window::Id, Size),
    /// Settings, Clipboard history: start listening for its hotkey.
    RecordClipsHotkey,
    ResetClipsHotkey,
    ToggleClips(bool),
    PickClipsStyle(pixie_clips::PopupStyle),
    ToggleClipsImages(bool),
    ToggleClipsFiles(bool),
    PickClipsKeepDays(u32),
    PickClipsMax(u32),
    ClearClips,
    OpenClipsFolder,
}

#[derive(Clone, Debug)]
pub enum Outside {
    Hotkey(u32),
    Files(files::Answer),
    Scanned(Vec<Item>),
    ScanDone,
    Tray(tray::Pick),
    /// `pixie --quit` asked this Pixie to quit (the installer does).
    Quit,
    /// The updater has news.
    Update(update::State),
    /// A system icon has loaded; the window draws it.
    Icon,
    /// A copy was recorded in the clipboard history.
    Captured,
}

pub struct App {
    window: window::Id,
    /// What the popup shows: the launcher or the clipboard history.
    pub view: View,
    /// The clipboard history.
    pub clips: clips::Clips,
    /// The clipboard history's hotkey, registered now.
    clips_hotkey: Option<HotKey>,
    /// As people read it; empty when none is registered.
    pub clips_hotkey_label: String,
    pub clips_hotkey_note: Option<settings::Note>,
    /// Settings is waiting for the clips hotkey (not the launcher's).
    pub recording_clips: bool,
    /// Said once in the clips popup (clips brought over from Wisp).
    clips_notice: Option<String>,
    /// Height of the window while it shows clips, in logical pixels.
    clips_height: f32,
    /// Settings, Clipboard history: what went wrong, or what was done.
    pub clips_error: Option<String>,
    pub clips_info: Option<String>,
    /// For threads started later (recording turned on in Settings).
    tx: UnboundedSender<Outside>,
    /// The modifier keys held now, for Ctrl- and Shift-clicks on clips.
    modifiers: Modifiers,
    index: Index,
    shown: Shown,
    hidden_at: Option<Instant>,
    /// The window in front when the launcher opened, where Ctrl+Enter pastes.
    previous: isize,
    visible: bool,
    /// Set once the window got focus after being shown. Some window managers
    /// send a "focus lost" before granting focus, which must not hide it.
    had_focus: bool,
    scanning: bool,
    /// Registers the global hotkey; lives as long as the app.
    hotkeys: GlobalHotKeyManager,
    /// The hotkey registered now.
    hotkey: Option<HotKey>,
    /// The hotkey as people read it, such as `Alt+Space`; empty when none
    /// is registered.
    pub hotkey_label: String,
    tray: Option<tray::Tray>,
    /// File search through the indexer service.
    files: files::Remote,
    /// Number of the latest query sent to the indexer.
    gen: u32,
    /// Results of the current query from the launcher's own index.
    local: Vec<Hit>,
    /// Results of the latest answered query from the indexer.
    remote: Vec<WireHit>,
    /// A query is out to the indexer and not answered yet.
    remote_pending: bool,
    /// Shown in the footer while the indexer is still reading drives.
    files_note: Option<String>,
    /// Set while a result is being renamed.
    renaming: Option<Renaming>,
    /// Shown above the results until the query changes ("Renamed to …").
    notice: Option<String>,

    // What the window shows.
    pub query: String,
    pub rows: Vec<Row>,
    pub selected: usize,
    pub summary: String,
    pub status: String,
    pub show_actions: bool,
    pub actions: Vec<ui::ActionRow>,
    pub action_selected: usize,
    /// The backdrop is blurred by the system, so the panel is drawn lighter.
    pub blurred: bool,
    /// The `glass` setting: draw liquid glass behind the search bar.
    pub glass_on: bool,
    /// The `glass_style` setting: how it looks.
    pub glass_style: config::GlassStyle,
    /// While the search bar is open with glass: the screen behind it.
    backdrop: Option<glass::Backdrop>,
    /// The glass drawn from it for the window's current height.
    pub glass: Option<glass::Rendered>,
    /// How far the result list is scrolled, in logical pixels.
    scroll: f32,
    /// Last height the window was given.
    height: f32,

    // The Settings window, while it is open.
    pub settings: Option<window::Id>,
    /// The window comparing two clips, while it is open.
    pub compare: Option<clips::compare::Compare>,
    /// Settings is waiting for the keys of a new hotkey.
    pub recording: bool,
    pub hotkey_note: Option<settings::Note>,
    pub autostart: bool,
    pub autostart_error: Option<String>,
    /// The Theme setting.
    pub theme: config::Theme,
    pub theme_error: Option<String>,
    /// The system's apps use light colours.
    system_light: bool,

    /// What the updater is doing.
    pub update: update::State,
    /// The background checker; only in an installed copy on Windows.
    updater: Option<update::Updater>,
    /// The Updates setting: look daily and download in the background.
    pub updates_on: bool,
    /// Installing the update didn't start (shown in Settings).
    pub update_error: Option<String>,
    /// Pixie was updated to this version just before this run.
    updated_to: Option<String>,
}

impl App {
    /// A result is being renamed in the query field.
    pub fn is_renaming(&self) -> bool {
        self.renaming.is_some()
    }

    /// This window compares two clips.
    fn is_compare(&self, id: window::Id) -> bool {
        self.compare.as_ref().is_some_and(|c| c.window == id)
    }
}

/// Messages from other threads reach the window through this channel.
static OUTSIDE: Mutex<Option<UnboundedReceiver<Outside>>> = Mutex::new(None);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // `pixie --quit`: close the running Pixie and wait until it has.
    if std::env::args().any(|a| a == instance::QUIT) {
        if instance::quit_running(15) {
            return Ok(());
        }
        return Err("Pixie is still running".into());
    }
    // Clips and settings a Wisp left on this computer, brought over once.
    let imported = clips::import::run();
    let cfg = config::load();
    let (tx, rx) = unbounded::<Outside>();
    *OUTSIDE.lock().unwrap() = Some(rx);
    {
        let tx = tx.clone();
        instance::listen(move || {
            let _ = tx.unbounded_send(Outside::Quit);
        });
    }

    // Started at sign-in: stay hidden until the hotkey.
    let background = std::env::args().any(|a| a == autostart::BACKGROUND);
    {
        let tx = tx.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |ev: GlobalHotKeyEvent| {
            if ev.state == HotKeyState::Pressed {
                let _ = tx.unbounded_send(Outside::Hotkey(ev.id));
            }
        }));
    }

    let boot = move || boot(&cfg, tx.clone(), background, imported.clone());
    let result = iced::daemon(boot, update, ui::view)
        .title(|app: &App, id| {
            if app.settings == Some(id) {
                "Pixie Settings".to_string()
            } else if app.is_compare(id) {
                "Compare texts".to_string()
            } else {
                "Pixie".to_string()
            }
        })
        // Also sets the Settings window's title bar to light or dark.
        .theme(|_: &App, _| {
            if ui::is_light() {
                iced::Theme::Light
            } else {
                iced::Theme::Dark
            }
        })
        .style(|_: &App, _| iced::theme::Style {
            background_color: iced::Color::TRANSPARENT,
            text_color: ui::pal().text,
        })
        .default_font(ui::FONT)
        .subscription(subscription)
        .run();
    Ok(result?)
}

fn boot(
    cfg: &config::Config,
    tx: UnboundedSender<Outside>,
    background: bool,
    imported: Option<String>,
) -> (App, Task<Message>) {
    // The global hotkey. Registration fails cleanly if another app owns it.
    // Made here, on the thread that runs the window's message loop, which
    // Windows delivers the hotkey to.
    let hotkeys = GlobalHotKeyManager::new().expect("hotkey manager");
    let registered = register(&hotkeys, &cfg.hotkey);
    let hotkey_error = registered.as_ref().err().cloned();
    if let Some(e) = &hotkey_error {
        eprintln!("pixie: hotkey not registered: {e}");
    }
    let hotkey_label = if hotkey_error.is_some() {
        String::new()
    } else {
        cfg.hotkey.clone()
    };
    // The clipboard history's hotkey, when it is on and works here.
    let clips_registered = if !(clips::SUPPORTED && cfg.clips.on) {
        Ok(None)
    } else if same_keys(&cfg.clips.hotkey, &cfg.hotkey) {
        Err(format!("{} already opens the search bar", cfg.clips.hotkey))
    } else {
        register(&hotkeys, &cfg.clips.hotkey).map(Some)
    };
    let clips_hotkey_note = clips_registered.as_ref().err().map(|e| {
        eprintln!("pixie: clips hotkey not registered: {e}");
        settings::Note::Error(format!(
            "“{}” isn't working: {e}. Pick another one.",
            cfg.clips.hotkey
        ))
    });
    let clips_hotkey = clips_registered.ok().flatten();
    let clips_hotkey_label = if clips_hotkey.is_some() {
        cfg.clips.hotkey.clone()
    } else {
        String::new()
    };
    let tray = {
        let tx = tx.clone();
        match tray::Tray::new(&hotkey_label, &clips_hotkey_label, move |pick| {
            let _ = tx.unbounded_send(Outside::Tray(pick));
        }) {
            Ok(t) => Some(t),
            Err(e) => {
                eprintln!("pixie: no tray icon: {e}");
                None
            }
        }
    };

    let mut items = sources::apps();
    items.extend(sources::settings());
    items.extend(sources::commands());
    let frecency = Frecency::load(&frecency_path());
    // With the indexer running, files come from it; without, from a scan
    // of the home folder as before.
    let indexer = files::available();
    if indexer {
        items.extend(sources::recent_files(&frecency, &items));
    }
    let mut index = Index::new(items);
    index.set_frecency(frecency);
    let remote = {
        let tx = tx.clone();
        files::Remote::start(cfg.recent_files, move |answer| {
            let _ = tx.unbounded_send(Outside::Files(answer));
        })
    };
    {
        let tx = tx.clone();
        icons::start(move || {
            let _ = tx.unbounded_send(Outside::Icon);
        });
    }
    let updater = update::supported().then(|| {
        let tx = tx.clone();
        update::Updater::start(cfg.updates, move |state| {
            let _ = tx.unbounded_send(Outside::Update(state));
        })
    });
    if !indexer {
        let (scan_tx, scan_rx) = mpsc::channel();
        sources::scan_home(scan_tx, cfg.scan_limit);
        let tx = tx.clone();
        std::thread::spawn(move || {
            for batch in scan_rx {
                let _ = tx.unbounded_send(Outside::Scanned(batch));
            }
            let _ = tx.unbounded_send(Outside::ScanDone);
        });
    }

    let mut clips = clips::Clips::new(cfg.clips.clone());
    {
        let tx = tx.clone();
        clips.start(move || {
            let _ = tx.unbounded_send(Outside::Captured);
        });
    }

    let (id, open) = window::open(ui::window_settings());
    let mut app = App {
        window: id,
        view: View::Launcher,
        clips,
        clips_hotkey,
        clips_hotkey_label,
        clips_hotkey_note,
        recording_clips: false,
        clips_notice: imported,
        clips_height: pixie_clips::placement::BEAM_HEIGHT,
        clips_error: None,
        clips_info: None,
        tx: tx.clone(),
        modifiers: Modifiers::default(),
        index,
        shown: Shown::Nothing,
        hidden_at: None,
        previous: 0,
        visible: false,
        had_focus: false,
        scanning: !indexer,
        hotkeys,
        hotkey: registered.ok(),
        hotkey_label,
        tray,
        files: remote,
        gen: 0,
        local: Vec::new(),
        remote: Vec::new(),
        remote_pending: false,
        files_note: None,
        renaming: None,
        notice: None,
        query: String::new(),
        rows: Vec::new(),
        selected: 0,
        summary: String::new(),
        status: String::new(),
        show_actions: false,
        actions: Vec::new(),
        action_selected: 0,
        blurred: false,
        glass_on: cfg.glass,
        glass_style: cfg.glass_style,
        backdrop: None,
        glass: None,
        scroll: 0.0,
        height: 0.0,
        settings: None,
        compare: None,
        recording: false,
        hotkey_note: None,
        autostart: autostart::enabled(),
        autostart_error: None,
        theme: cfg.theme,
        theme_error: None,
        system_light: theme::system_light().unwrap_or(false),
        update: if updater.is_some() {
            update::State::Idle
        } else {
            update::State::Unsupported
        },
        updater,
        updates_on: cfg.updates,
        update_error: None,
        updated_to: update::just_updated(),
    };
    clips::flow::sync_tray(&app);
    // Before the window exists, so its blur gets the right tint.
    ui::set_light(theme::is_light(app.theme, app.system_light));

    // Show once at start, so a first run says how to summon Pixie; when
    // started at sign-in, wait for the hotkey instead. Without a working
    // hotkey, open Settings so one can be picked.
    let setup = window::run(id, ui::setup_window).map(Message::Ready);
    let mut task = open.discard().chain(setup);
    if let Some(e) = hotkey_error {
        app.hotkey_note = Some(settings::Note::Error(format!(
            "“{}” isn't working: {e}. Pick another one.",
            cfg.hotkey
        )));
        task = task.chain(open_settings(&mut app));
    } else if app.clips_hotkey_note.is_some() {
        task = task.chain(open_settings(&mut app));
    } else if !background {
        task = task.chain(show(&mut app));
    }
    (app, task)
}

fn subscription(_: &App) -> Subscription<Message> {
    Subscription::batch([
        Subscription::run(outside).map(Message::Outside),
        event::listen_with(|event, _status, id| match event {
            Event::Keyboard(iced::keyboard::Event::KeyPressed {
                key,
                physical_key,
                modifiers,
                ..
            }) => Some(Message::Key(id, key, physical_key, modifiers)),
            Event::Window(window::Event::Focused) => Some(Message::Focused(id)),
            Event::Window(window::Event::Unfocused) => Some(Message::FocusLost(id)),
            Event::Window(window::Event::CloseRequested) => Some(Message::CloseRequested(id)),
            Event::Window(window::Event::Resized(size)) => Some(Message::Resized(id, size)),
            Event::Keyboard(iced::keyboard::Event::ModifiersChanged(m)) => {
                Some(Message::Modifiers(m))
            }
            _ => None,
        }),
        #[cfg(not(windows))]
        iced::system::theme_changes().map(Message::SystemTheme),
    ])
}

/// Registers a hotkey written as text, such as `Alt+Space`.
fn register(hotkeys: &GlobalHotKeyManager, text: &str) -> Result<HotKey, String> {
    let Some(h) = hotkey::parse(text) else {
        return Err(format!("“{text}” is not a key Pixie understands"));
    };
    hotkeys.register(h).map(|_| h).map_err(|e| match e {
        global_hotkey::Error::AlreadyRegistered(_) => {
            format!("another app already uses {text}")
        }
        e => e.to_string(),
    })
}

/// Whether two hotkeys written as text are the same keys.
fn same_keys(a: &str, b: &str) -> bool {
    match (hotkey::parse(a), hotkey::parse(b)) {
        (Some(x), Some(y)) => x.id() == y.id(),
        _ => a.eq_ignore_ascii_case(b),
    }
}

/// Registers a hotkey for `which`, refusing the keys the other part uses.
fn register_other(app: &App, text: &str, which: View) -> Result<HotKey, String> {
    let other = match which {
        View::Launcher => (&app.clips_hotkey_label, "the clipboard history"),
        View::Clips => (&app.hotkey_label, "the search bar"),
    };
    if !other.0.is_empty() && same_keys(text, other.0) {
        return Err(format!("{text} already opens {}", other.1));
    }
    register(&app.hotkeys, text)
}

fn outside() -> impl Stream<Item = Outside> {
    let rx = OUTSIDE.lock().unwrap().take();
    rx.unwrap_or_else(|| unbounded().1).boxed()
}

fn update(app: &mut App, msg: Message) -> Task<Message> {
    match msg {
        Message::Edited(text) if app.renaming.is_some() => {
            app.query = text;
            app.status.clear();
            resize(app)
        }
        Message::Edited(text) => {
            app.query = text;
            app.notice = None;
            app.selected = 0;
            app.show_actions = false;
            app.scroll = 0.0;
            refresh(app);
            Task::batch([resize(app), scroll_to(0.0)])
        }
        Message::Key(id, key, physical, mods) => {
            if id == app.window && app.view == View::Clips {
                clips::flow::on_key(app, key, mods)
            } else if id == app.window {
                on_key(app, key, mods)
            } else if Some(id) == app.settings {
                on_settings_key(app, key, physical, mods)
            } else if app.is_compare(id) {
                clips::compare::on_key(app, key)
            } else {
                Task::none()
            }
        }
        Message::Clicked(_) if app.renaming.is_some() => Task::none(),
        Message::Clicked(row) => {
            app.selected = row;
            activate(app, row, Mode::Open)
        }
        Message::ClickedAction(i) => run_action(app, app.selected, i),
        Message::Scrolled(y) => {
            app.scroll = y;
            Task::none()
        }
        Message::Focused(id) if id == app.window => {
            app.had_focus = true;
            Task::none()
        }
        Message::Focused(id) if Some(id) == app.settings || app.is_compare(id) => {
            theme::refresh(app)
        }
        Message::FocusLost(id) if id == app.window && app.visible && app.had_focus => hide(app),
        Message::Focused(_) | Message::FocusLost(_) => Task::none(),
        Message::CloseRequested(id) if Some(id) == app.settings => close_settings(app),
        Message::CloseRequested(id) if app.is_compare(id) => clips::compare::close(app),
        Message::CloseRequested(_) => Task::none(),
        Message::RecordHotkey => {
            stop_recording(app);
            // Free the current hotkey, so pressing it again can be recorded
            // instead of opening the search bar.
            if let Some(h) = app.hotkey {
                let _ = app.hotkeys.unregister(h);
            }
            app.recording = true;
            app.recording_clips = false;
            app.hotkey_note = None;
            Task::none()
        }
        Message::RecordClipsHotkey => {
            stop_recording(app);
            if let Some(h) = app.clips_hotkey {
                let _ = app.hotkeys.unregister(h);
            }
            app.recording = true;
            app.recording_clips = true;
            app.clips_hotkey_note = None;
            Task::none()
        }
        Message::ResetClipsHotkey => {
            set_clips_hotkey(app, &config::Clips::default().hotkey);
            Task::none()
        }
        Message::ClipsEdited(text) => clips::flow::edited(app, text),
        Message::ClipPressed(row) => clips::flow::pressed(app, row),
        Message::ClipDouble(row) => clips::flow::double_pressed(app, row),
        Message::ClipMenu(row) => clips::flow::right_pressed(app, row),
        Message::ClipHover(row) => {
            app.clips.hovered = row;
            Task::none()
        }
        Message::ClipAct(i) => clips::flow::run_act(app, i),
        Message::OpenClipSets => {
            if app.visible && app.view == View::Clips {
                clips::flow::open_sets(app)
            } else {
                clips::flow::show_sets(app)
            }
        }
        Message::ClipSets(m) => clips::flow::on_sets(app, m),
        Message::CompareScrolled(y) => {
            clips::compare::scrolled(app, y);
            Task::none()
        }
        Message::Modifiers(m) => {
            app.modifiers = m;
            Task::none()
        }
        Message::ClipsFilter(f) => clips::flow::pick_filter(app, f),
        Message::ClipsScrolled(y) => {
            app.clips.scroll = y;
            Task::none()
        }
        Message::Resized(id, size) => {
            if id == app.window && app.view == View::Clips {
                app.clips_height = size.height;
            }
            Task::none()
        }
        Message::ToggleClips(on) => {
            clips::flow::toggle_on(app, on);
            Task::none()
        }
        Message::PickClipsStyle(s) => {
            clips::flow::pick_style(app, s);
            Task::none()
        }
        Message::ToggleClipsImages(on) => {
            clips::flow::toggle_images(app, on);
            Task::none()
        }
        Message::ToggleClipsFiles(on) => {
            clips::flow::toggle_files(app, on);
            Task::none()
        }
        Message::PickClipsKeepDays(d) => {
            clips::flow::pick_keep_days(app, d);
            Task::none()
        }
        Message::PickClipsMax(n) => {
            clips::flow::pick_max(app, n);
            Task::none()
        }
        Message::ClearClips => {
            clips::flow::clear_history(app);
            Task::none()
        }
        Message::OpenClipsFolder => {
            clips::flow::open_folder(app);
            Task::none()
        }
        Message::Outside(Outside::Captured) => clips::flow::captured(app),
        Message::Outside(Outside::Tray(tray::Pick::Clips)) => clips::flow::show(app),
        Message::Outside(Outside::Tray(tray::Pick::ClipSets)) => clips::flow::show_sets(app),
        Message::Outside(Outside::Tray(tray::Pick::Pause)) => {
            clips::flow::toggle_pause(app);
            Task::none()
        }
        Message::CancelHotkey => {
            stop_recording(app);
            Task::none()
        }
        Message::ResetHotkey => {
            set_hotkey(app, &config::Config::default().hotkey);
            Task::none()
        }
        Message::ToggleAutostart(on) => {
            match autostart::set(on) {
                Ok(()) => app.autostart_error = None,
                Err(e) => app.autostart_error = Some(format!("Couldn't change that: {e}")),
            }
            app.autostart = autostart::enabled();
            Task::none()
        }
        Message::OpenSettings => open_settings(app),
        Message::PickTheme(t) => {
            app.theme = t;
            app.theme_error = config::save_theme(t)
                .err()
                .map(|e| format!("Works now, but couldn't be saved: {e}"));
            theme::refresh(app)
        }
        #[cfg(not(windows))]
        Message::SystemTheme(mode) => {
            app.system_light = mode == iced::theme::Mode::Light;
            theme::apply(app)
        }
        Message::Ready(blurred) => {
            app.blurred = blurred;
            Task::none()
        }
        Message::GlassBackdrop(backdrop) => {
            if !app.visible || app.view != View::Launcher {
                return Task::none();
            }
            app.backdrop = backdrop;
            draw_glass(app)
        }
        Message::GlassDrawn(height, style, image) => {
            // Only if it still fits: the window may have grown or hidden, or
            // the style changed, while it was being drawn.
            if let Some(b) = &app.backdrop {
                if app.visible && height == glass_height(app.height, b) && style == app.glass_style
                {
                    app.glass = Some(glass::Rendered {
                        height,
                        logical_height: height as f32 / b.scale,
                        image,
                    });
                }
            }
            Task::none()
        }
        Message::Refresh => {
            if !app.visible || app.renaming.is_some() {
                return Task::none();
            }
            refresh(app);
            resize(app)
        }
        Message::Outside(Outside::Hotkey(id)) => {
            if Some(id) == app.clips_hotkey.map(|h| h.id()) {
                clips::flow::toggle(app)
            } else if Some(id) != app.hotkey.map(|h| h.id()) {
                Task::none()
            } else if app.visible && app.view == View::Launcher {
                hide(app)
            } else {
                show(app)
            }
        }
        Message::Outside(Outside::Files(answer)) => on_files(app, answer),
        Message::Outside(Outside::Scanned(batch)) => {
            app.index.extend(batch);
            if app.visible {
                refresh(app);
                return resize(app);
            }
            Task::none()
        }
        Message::Outside(Outside::Tray(tray::Pick::Open)) => show(app),
        Message::Outside(Outside::Tray(tray::Pick::Settings)) => open_settings(app),
        Message::Outside(Outside::Tray(tray::Pick::Quit)) => iced::exit(),
        Message::Outside(Outside::Quit) => iced::exit(),
        // Nothing to change: the rows read the loaded icon when drawn.
        Message::Outside(Outside::Icon) => Task::none(),
        Message::Outside(Outside::Update(state)) => {
            if let update::State::Ready(r) = &state {
                offer_update(app, &r.version);
            }
            // A failed background check keeps a downloaded update offered.
            if matches!(state, update::State::Failed(_))
                && matches!(app.update, update::State::Ready(_))
            {
                return Task::none();
            }
            app.update = state;
            if app.visible && app.query.trim().is_empty() {
                render(app);
                return resize(app);
            }
            Task::none()
        }
        Message::CheckUpdates => {
            app.update_error = None;
            if let Some(u) = &app.updater {
                u.check_now();
            }
            Task::none()
        }
        Message::InstallUpdate => install_update(app),
        Message::PickGlassStyle(style) => {
            app.glass_style = style;
            app.theme_error = config::save_glass_style(style)
                .err()
                .map(|e| format!("Works now, but couldn't be saved: {e}"));
            // Drawn again in the new style if the search bar is open.
            app.glass = None;
            draw_glass(app)
        }
        Message::ToggleGlass(on) => {
            app.glass_on = on;
            app.theme_error = config::save_glass(on)
                .err()
                .map(|e| format!("Works now, but couldn't be saved: {e}"));
            if !on {
                drop_glass(app);
            }
            Task::none()
        }
        Message::ToggleUpdates(on) => {
            app.updates_on = on;
            app.update_error = config::save_updates(on)
                .err()
                .map(|e| format!("Works now, but couldn't be saved: {e}"));
            if let Some(u) = &app.updater {
                u.set_on(on);
            }
            Task::none()
        }
        Message::Outside(Outside::ScanDone) => {
            app.scanning = false;
            if app.visible {
                refresh(app);
                return resize(app);
            }
            Task::none()
        }
    }
}

fn on_key(app: &mut App, key: Key, mods: Modifiers) -> Task<Message> {
    if app.renaming.is_some() {
        return match key.as_ref() {
            Key::Named(Named::Escape) => cancel_rename(app),
            Key::Named(Named::Enter) => finish_rename(app),
            _ => Task::none(),
        };
    }
    match key.as_ref() {
        Key::Named(Named::F2) if !app.show_actions => start_rename(app, app.selected),
        Key::Named(Named::ArrowUp) => move_selection(app, -1),
        Key::Named(Named::ArrowDown) => move_selection(app, 1),
        Key::Named(Named::Tab) => {
            if !app.rows.is_empty() && !app.show_actions {
                open_actions(app);
            } else {
                app.show_actions = false;
            }
            Task::batch([resize(app), focus_input()])
        }
        Key::Named(Named::Escape) => {
            if app.show_actions {
                app.show_actions = false;
                Task::batch([resize(app), focus_input()])
            } else if !app.query.is_empty() {
                app.query.clear();
                app.notice = None;
                app.selected = 0;
                app.scroll = 0.0;
                refresh(app);
                Task::batch([resize(app), focus_input(), scroll_to(0.0)])
            } else {
                hide(app)
            }
        }
        Key::Named(Named::Enter) => {
            if app.show_actions {
                run_action(app, app.selected, app.action_selected)
            } else if !app.rows.is_empty() {
                let mode = if mods.control() && cfg!(windows) {
                    Mode::Paste
                } else if mods.control() || mods.alt() {
                    Mode::Reveal
                } else if mods.shift() {
                    Mode::Admin
                } else {
                    Mode::Open
                };
                activate(app, app.selected, mode)
            } else {
                Task::none()
            }
        }
        Key::Character(c) if mods.control() && !mods.alt() => {
            if c.eq_ignore_ascii_case("c") && !app.rows.is_empty() && row_has_path(app) {
                return activate(app, app.selected, Mode::Copy);
            }
            match c.parse::<usize>() {
                Ok(n @ 1..=9) if n <= app.rows.len() => activate(app, n - 1, Mode::Open),
                _ => Task::none(),
            }
        }
        _ => Task::none(),
    }
}

/// A key pressed in the Settings window.
fn on_settings_key(app: &mut App, key: Key, physical: Physical, mods: Modifiers) -> Task<Message> {
    if !app.recording {
        return if key == Key::Named(Named::Escape) {
            close_settings(app)
        } else {
            Task::none()
        };
    }
    if key == Key::Named(Named::Escape) && mods.is_empty() {
        stop_recording(app);
        return Task::none();
    }
    match hotkey::from_press(&physical, mods) {
        hotkey::Pressed::Modifier => {}
        hotkey::Pressed::Rejected(why) if app.recording_clips => {
            app.clips_hotkey_note = Some(settings::Note::Error(why.into()));
        }
        hotkey::Pressed::Rejected(why) => {
            app.hotkey_note = Some(settings::Note::Error(why.into()));
        }
        hotkey::Pressed::Hotkey(text) if app.recording_clips => set_clips_hotkey(app, &text),
        hotkey::Pressed::Hotkey(text) => set_hotkey(app, &text),
    }
    Task::none()
}

/// Registers, saves and shows a new hotkey. If it can't be registered, the
/// old one stays and Settings keeps listening.
fn set_hotkey(app: &mut App, text: &str) {
    if let Some(h) = app.hotkey {
        let _ = app.hotkeys.unregister(h);
    }
    match register_other(app, text, View::Launcher) {
        Ok(h) => {
            app.hotkey = Some(h);
            app.hotkey_label = text.to_string();
            app.recording = false;
            app.hotkey_note = Some(match config::save_hotkey(text) {
                Ok(()) => {
                    settings::Note::Info(format!("Saved. Press {text} in any app to open Pixie."))
                }
                Err(e) => settings::Note::Error(format!("Works now, but couldn't be saved: {e}")),
            });
            if let Some(t) = &app.tray {
                t.set_hotkey(text);
            }
        }
        Err(e) => {
            app.hotkey_note = Some(settings::Note::Error(format!(
                "{}. Try another one.",
                capitalise(&e)
            )));
            if app.recording {
                // Keep listening; the old hotkey comes back on Cancel.
                return;
            }
            restore_hotkey(app);
        }
    }
}

/// The clipboard history's hotkey, as [`set_hotkey`] for the launcher's.
fn set_clips_hotkey(app: &mut App, text: &str) {
    if let Some(h) = app.clips_hotkey.take() {
        let _ = app.hotkeys.unregister(h);
    }
    let result = if app.clips.settings.on {
        register_other(app, text, View::Clips).map(Some)
    } else {
        // Off: only saved, registered when it is turned on.
        Ok(None)
    };
    match result {
        Ok(h) => {
            app.clips_hotkey = h;
            app.clips.settings.hotkey = text.to_string();
            app.clips_hotkey_label = if h.is_some() {
                text.to_string()
            } else {
                String::new()
            };
            app.recording = false;
            app.recording_clips = false;
            app.clips_hotkey_note = Some(match config::save_clips("clips_hotkey", text) {
                Ok(()) => settings::Note::Info(format!(
                    "Saved. Press {text} in any app to see what you copied."
                )),
                Err(e) => settings::Note::Error(format!("Works now, but couldn't be saved: {e}")),
            });
            clips::flow::sync_tray(app);
        }
        Err(e) => {
            app.clips_hotkey_note = Some(settings::Note::Error(format!(
                "{}. Try another one.",
                capitalise(&e)
            )));
            if app.recording {
                return;
            }
            restore_clips_hotkey(app);
        }
    }
}

/// Stops listening for a new hotkey and brings the old one back.
fn stop_recording(app: &mut App) {
    if app.recording {
        app.recording = false;
        if std::mem::take(&mut app.recording_clips) {
            restore_clips_hotkey(app);
        } else {
            restore_hotkey(app);
        }
    }
}

fn restore_clips_hotkey(app: &mut App) {
    if !app.clips.settings.on {
        return;
    }
    let label = app.clips.settings.hotkey.clone();
    match register_other(app, &label, View::Clips) {
        Ok(h) => {
            app.clips_hotkey = Some(h);
            app.clips_hotkey_label = label;
        }
        Err(_) => {
            app.clips_hotkey = None;
            app.clips_hotkey_label.clear();
        }
    }
}

fn restore_hotkey(app: &mut App) {
    match register(&app.hotkeys, &app.hotkey_label) {
        Ok(h) => app.hotkey = Some(h),
        Err(_) => {
            app.hotkey = None;
            app.hotkey_label.clear();
        }
    }
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

fn open_settings(app: &mut App) -> Task<Message> {
    let mut task = Task::none();
    if app.visible {
        task = hide(app);
    }
    if let Some(id) = app.settings {
        return task.chain(window::gain_focus(id));
    }
    app.autostart = autostart::enabled();
    app.autostart_error = None;
    app.theme_error = None;
    let (id, open) = window::open(settings::window_settings());
    app.settings = Some(id);
    task.chain(open.discard()).chain(window::gain_focus(id))
}

fn close_settings(app: &mut App) -> Task<Message> {
    stop_recording(app);
    app.hotkey_note = None;
    app.clips_hotkey_note = None;
    app.clips_error = None;
    app.clips_info = None;
    match app.settings.take() {
        Some(id) => window::close(id),
        None => Task::none(),
    }
}

/// A downloaded update becomes a command in the search bar: "Update Pixie
/// to 1.1".
fn offer_update(app: &mut App, version: &str) {
    let name = actions::update_command(version);
    if app.index.items().iter().any(|i| i.name == name) {
        return;
    }
    app.index.extend(vec![Item::new(
        &name,
        "Restart Pixie with the new version",
        "",
        ItemKind::Command,
    )]);
}

/// Runs the downloaded installer and quits, so it can replace Pixie; it
/// starts the new version afterwards.
fn install_update(app: &mut App) -> Task<Message> {
    let update::State::Ready(ready) = &app.update else {
        return Task::none();
    };
    match update::install(ready) {
        Ok(()) => iced::exit(),
        Err(e) => {
            app.status = e.clone();
            app.update_error = Some(e);
            resize(app)
        }
    }
}

/// The line the empty search bar shows about updates, if any.
fn update_line(app: &App) -> Option<String> {
    match &app.update {
        update::State::Ready(r) => Some(format!(
            "Pixie {} is ready. Type “update” and press Enter to restart into it.",
            update::short(&r.version)
        )),
        _ => app
            .updated_to
            .as_ref()
            .map(|v| format!("Pixie was updated to {}.", update::short(v))),
    }
}

fn move_selection(app: &mut App, delta: isize) -> Task<Message> {
    if app.show_actions {
        let last = app.actions.len().saturating_sub(1);
        app.action_selected = app.action_selected.saturating_add_signed(delta).min(last);
        return Task::none();
    }
    if app.rows.is_empty() {
        return Task::none();
    }
    app.selected = app
        .selected
        .saturating_add_signed(delta)
        .min(app.rows.len() - 1);
    // Keep the selection in view.
    let top = app.selected as f32 * ui::ROW_HEIGHT;
    let visible = ui::list_height(app.rows.len()) - 2.0 * ui::LIST_PAD;
    if top < app.scroll {
        app.scroll = top;
    } else if top + ui::ROW_HEIGHT > app.scroll + visible {
        app.scroll = top + ui::ROW_HEIGHT - visible;
    } else {
        return Task::none();
    }
    scroll_to(app.scroll)
}

fn scroll_to(y: f32) -> Task<Message> {
    operation::scroll_to(
        ui::LIST,
        operation::AbsoluteOffset {
            x: None,
            y: Some(y),
        },
    )
}

fn focus_input() -> Task<Message> {
    operation::focus(ui::INPUT)
}

/// Sizes the window to what it shows.
fn resize(app: &mut App) -> Task<Message> {
    // The clips popup's size comes from its style, not from rows.
    if app.view == View::Clips {
        return Task::none();
    }
    let height = ui::window_height(app);
    if height == app.height {
        return Task::none();
    }
    app.height = height;
    Task::batch([
        window::resize(app.window, Size::new(ui::WIDTH, height)),
        draw_glass(app),
    ])
}

/// The window's height in the backdrop's physical pixels.
fn glass_height(logical: f32, backdrop: &glass::Backdrop) -> u32 {
    (logical * backdrop.scale).round().max(1.0) as u32
}

/// Draws the glass for the window's height, off the window's thread.
fn draw_glass(app: &App) -> Task<Message> {
    let Some(backdrop) = app.backdrop.clone() else {
        return Task::none();
    };
    let height = glass_height(app.height, &backdrop);
    if app.glass.as_ref().is_some_and(|g| g.height == height) {
        return Task::none();
    }
    let light = ui::is_light();
    let style = app.glass_style;
    Task::perform(
        async move {
            let pixels = glass::render(&backdrop, height, light, style);
            let image = iced::widget::image::Handle::from_rgba(backdrop.width, height, pixels);
            (height, image)
        },
        move |(height, image)| Message::GlassDrawn(height, style, image),
    )
}

/// Copies the screen behind the search bar before it shows, for the glass.
#[cfg(windows)]
fn capture_backdrop(app: &App) -> Task<Message> {
    if !app.glass_on {
        return Task::none();
    }
    window::run(app.window, glass::place_and_capture).map(Message::GlassBackdrop)
}

#[cfg(not(windows))]
fn capture_backdrop(_: &App) -> Task<Message> {
    Task::none()
}

/// Lets go of the screen copy and the glass (the window hid, or shows
/// something else).
pub(crate) fn drop_glass(app: &mut App) {
    app.backdrop = None;
    app.glass = None;
}

fn show(app: &mut App) -> Task<Message> {
    if app.view != View::Launcher {
        app.view = View::Launcher;
        // Sized again: the clips popup had its own size.
        app.height = 0.0;
    }
    drop_rename(app);
    // Where Ctrl+Enter pastes: the window in front now, unless that is one
    // of Pixie's own.
    #[cfg(windows)]
    {
        let fg = clips::win::foreground_window();
        if !clips::win::is_own_window(fg) {
            app.previous = fg;
        }
    }
    app.notice = None;
    let stale = app.hidden_at.is_none_or(|t| t.elapsed() > KEEP_QUERY);
    if stale {
        app.query.clear();
    }
    app.show_actions = false;
    app.status.clear();
    app.visible = true;
    app.had_focus = false;
    app.scroll = 0.0;
    refresh(app);
    let retint = theme::refresh(app);
    let id = app.window;
    drop_glass(app);
    Task::batch([retint, resize(app), scroll_to(0.0)])
        // Placed and copied while still hidden, so the copy is what lies
        // behind it and not the window itself.
        .chain(capture_backdrop(app))
        .chain(window::set_mode(id, window::Mode::Windowed))
        .chain(place(app))
        .chain(window::gain_focus(id))
        .chain(Task::batch([
            focus_input(),
            operation::select_all(ui::INPUT),
        ]))
}

fn hide(app: &mut App) -> Task<Message> {
    drop_rename(app);
    // "Updated to …" is said once.
    app.updated_to = None;
    app.visible = false;
    app.hidden_at = Some(Instant::now());
    drop_glass(app);
    window::set_mode(app.window, window::Mode::Hidden)
}

/// Centre horizontally, a quarter of the way down, on the monitor with the
/// mouse pointer.
#[cfg(windows)]
fn place(app: &App) -> Task<Message> {
    window::run(app.window, ui::place_on_cursor_monitor).discard()
}

/// Centre horizontally, a quarter of the way down, on the window's monitor.
#[cfg(not(windows))]
fn place(app: &App) -> Task<Message> {
    let id = app.window;
    window::monitor_size(id).then(move |size| match size {
        Some(s) => window::move_to(
            id,
            iced::Point::new((s.width - ui::WIDTH) / 2.0, s.height / 4.0 - 24.0),
        ),
        None => Task::none(),
    })
}

fn remember(app: &mut App, item: &Item) {
    app.index.record_open_item(item);
    if let Err(e) = app.index.frecency().save(&frecency_path()) {
        eprintln!("pixie: could not save history: {e}");
    }
}

fn frecency_path() -> std::path::PathBuf {
    config::dir().join("history.tsv")
}

/// Runs the current query on the launcher's own index, asks the indexer
/// for files, and fills the rows. File results join in when they arrive.
fn refresh(app: &mut App) {
    if app.renaming.is_some() {
        return;
    }
    let query = Query::parse(&app.query);
    app.local = match &query {
        Query::Calc(_) => Vec::new(),
        q => app.index.search(q, LIMIT),
    };
    match &query {
        Query::Search { text, ext } if !text.is_empty() => {
            app.gen = app.gen.wrapping_add(1);
            app.files.search(files::Query {
                gen: app.gen,
                text: text.clone(),
                ext: ext.clone(),
                limit: LIMIT as u16,
            });
            // The previous file results stay until the new ones arrive, a
            // few milliseconds later, so the list does not flicker while
            // typing.
            app.remote_pending = true;
        }
        _ => {
            app.remote.clear();
            app.remote_pending = false;
        }
    }
    render(app);
}

/// An answer from the indexer arrived.
fn on_files(app: &mut App, answer: files::Answer) -> Task<Message> {
    match answer {
        files::Answer::Hits {
            gen,
            hits,
            ready,
            entries,
        } => {
            app.files_note = (!ready)
                .then(|| format!("Reading drives… {} files so far", group(entries as usize)));
            if gen != app.gen || !app.remote_pending {
                return Task::none();
            }
            app.remote = hits;
        }
        files::Answer::Unavailable { gen } => {
            if gen != app.gen {
                return Task::none();
            }
            app.remote.clear();
        }
    }
    app.remote_pending = false;
    if !app.visible {
        return Task::none();
    }
    render(app);
    resize(app)
}

/// Local and indexer results, best first, without duplicates.
fn merged(a: &App) -> Vec<Found> {
    let mut out: Vec<Found> = a
        .local
        .iter()
        .map(|h| Found {
            item: a.index.items()[h.idx].clone(),
            score: h.score,
            name_hits: h.name_hits.clone(),
            location_hits: h.location_hits.clone(),
        })
        .collect();
    let locals = out.len();
    for w in &a.remote {
        let item = files::item(w);
        if out[..locals].iter().any(|f| f.item.target == item.target) {
            continue;
        }
        let to_usize = |v: &[u16]| v.iter().map(|&x| x as usize).collect();
        out.push(Found {
            score: w.score + a.index.boost_for(&item),
            name_hits: to_usize(&w.name_hits),
            location_hits: to_usize(&w.location_hits),
            item,
        });
    }
    // Stable: on equal scores, apps and commands stay first.
    out.sort_by_key(|f| std::cmp::Reverse(f.score));
    out.truncate(LIMIT);
    out
}

/// Fills the rows from what is known now.
fn render(a: &mut App) {
    // The row being renamed stays as it is.
    if a.renaming.is_some() {
        return;
    }
    let query = Query::parse(&a.query);
    let mut rows = Vec::new();
    let mut status = String::new();

    a.shown = match &query {
        Query::Calc(expr) => match calc::eval(expr) {
            Ok(v) => {
                let s = calc::format(v);
                rows.push(Row {
                    name: segments(&s, &[]),
                    location: segments("Enter copies the result", &[]),
                    badge: "Calculator".into(),
                    kind: ui::Kind::Calc,
                    art: icons::calc(),
                });
                Shown::Calc(s)
            }
            Err(calc::CalcError::DivideByZero) => {
                status = "Can't divide by zero.".into();
                Shown::Nothing
            }
            Err(_) => {
                status = "Type a sum, for example = 128 * 1.2 + 15%".into();
                Shown::Nothing
            }
        },
        _ => {
            let found = merged(a);
            for f in &found {
                rows.push(Row {
                    name: segments(&f.item.name, &f.name_hits),
                    location: segments(&f.item.location, &f.location_hits),
                    badge: f.item.kind.label().into(),
                    kind: ui::Kind::of(f.item.kind),
                    art: icons::for_item(&f.item),
                });
            }
            match &query {
                // Files may still be on their way.
                Query::Search { text, .. }
                    if found.is_empty() && a.remote_pending && !text.is_empty() =>
                {
                    Shown::Nothing
                }
                Query::Search { text, .. } if found.is_empty() && !text.is_empty() => {
                    status = "No apps or files match.".into();
                    rows.push(Row {
                        name: segments(&format!("Search the web for “{text}”"), &[]),
                        location: Vec::new(),
                        badge: "Web".into(),
                        kind: ui::Kind::Web,
                        art: icons::web(),
                    });
                    Shown::Web(text.clone())
                }
                Query::Empty if found.is_empty() => {
                    if !a.hotkey_label.is_empty() {
                        status = format!(
                            "Type to search apps and files. Press {} from any app to come back.",
                            a.hotkey_label
                        );
                    }
                    Shown::Nothing
                }
                _ => Shown::Hits(found),
            }
        }
    };

    if a.query.trim().is_empty() {
        if let Some(line) = update_line(a) {
            status = line;
        }
    }
    a.summary = match (&a.shown, a.scanning, &a.files_note) {
        (_, true, _) => format!("Indexing… {} items", group(a.index.len())),
        (_, _, Some(note)) => note.clone(),
        (Shown::Hits(h), false, None) if !a.query.trim().is_empty() => {
            format!("{} results", h.len())
        }
        _ => String::new(),
    };
    if status.is_empty() {
        status = a.notice.clone().unwrap_or_default();
    }
    if a.selected >= rows.len().max(1) {
        a.selected = 0;
    }
    for r in &rows {
        if let icons::Art::Os(key, _) = &r.art {
            icons::request(key);
        }
    }
    a.rows = rows;
    a.status = status;
}

fn row_has_path(app: &App) -> bool {
    app.rows
        .get(app.selected)
        .is_some_and(|r| matches!(r.kind, ui::Kind::App | ui::Kind::File | ui::Kind::Folder))
}

/// Tab: the action panel for the selected row.
fn open_actions(app: &mut App) {
    let Shown::Hits(hits) = &app.shown else {
        return;
    };
    let Some(hit) = hits.get(app.selected) else {
        return;
    };
    app.actions = actions::actions_for(&hit.item)
        .iter()
        .map(|x| ui::ActionRow {
            label: x.label().into(),
            key: x.key().into(),
            danger: *x == actions::Act::Trash,
        })
        .collect();
    app.action_selected = 0;
    app.show_actions = true;
}

fn run_action(app: &mut App, row: usize, act: usize) -> Task<Message> {
    let picked = {
        let Shown::Hits(hits) = &app.shown else {
            return Task::none();
        };
        hits.get(row).map(|h| {
            let item = h.item.clone();
            (actions::actions_for(&item).get(act).copied(), item)
        })
    };
    let Some((Some(act), item)) = picked else {
        return Task::none();
    };
    if act == actions::Act::Rename {
        return start_rename(app, row);
    }
    if act == actions::Act::Paste {
        return paste_result(app, row);
    }
    match actions::run(act, &item) {
        Ok(()) => {
            if matches!(
                act,
                actions::Act::Open
                    | actions::Act::RunAsAdmin
                    | actions::Act::OpenWith
                    | actions::Act::Reveal
            ) {
                remember(app, &item);
            }
            app.show_actions = false;
            if actions::quit_requested() {
                return iced::exit();
            }
            if actions::take_settings_request() {
                return open_settings(app);
            }
            if actions::take_update_request() {
                return install_update(app);
            }
            if act == actions::Act::Trash {
                app.status = format!("Moved {} to the Recycle Bin", item.name);
                Task::batch([resize(app), focus_input()])
            } else {
                hide(app)
            }
        }
        Err(e) => {
            app.status = e;
            resize(app)
        }
    }
}

fn activate(app: &mut App, row: usize, mode: Mode) -> Task<Message> {
    if mode == Mode::Paste {
        return paste_result(app, row);
    }
    let result = match &app.shown {
        Shown::Calc(v) => actions::copy_text(v).map(|_| None),
        Shown::Web(t) => actions::web_search(t).map(|_| None),
        Shown::Nothing => return Task::none(),
        Shown::Hits(hits) => {
            let Some(h) = hits.get(row) else {
                return Task::none();
            };
            let item = &h.item;
            let r = match mode {
                Mode::Reveal if has_path(item.kind) => actions::run(actions::Act::Reveal, item),
                Mode::Admin if actions::can_run_as_admin(item) => {
                    actions::run(actions::Act::RunAsAdmin, item)
                }
                Mode::Copy => actions::run(actions::Act::CopyPath, item),
                _ => actions::open(item),
            };
            // Copying a path is not "using" the item.
            r.map(|_| (mode != Mode::Copy).then(|| item.clone()))
        }
    };
    match result {
        Ok(used) => {
            if let Some(item) = used {
                remember(app, &item);
            }
            if actions::quit_requested() {
                return iced::exit();
            }
            if actions::take_settings_request() {
                return open_settings(app);
            }
            if actions::take_update_request() {
                return install_update(app);
            }
            hide(app)
        }
        Err(e) => {
            app.status = e;
            resize(app)
        }
    }
}

/// Ctrl+Enter: a file, folder or app goes on the clipboard as a file (as if
/// copied in File Explorer), the calculator's result as text, and Pixie
/// hides and pastes it into the app that was in front before it opened.
fn paste_result(app: &mut App, row: usize) -> Task<Message> {
    use pixie_clips::ClipContent;
    let (content, item) = match &app.shown {
        Shown::Calc(v) => (ClipContent::Text(v.clone()), None),
        Shown::Hits(hits) => match hits.get(row) {
            Some(h) if has_path(h.item.kind) => (
                ClipContent::Files(vec![h.item.target.clone()]),
                Some(h.item.clone()),
            ),
            Some(_) => {
                app.status = "Only files, folders, apps and results can be pasted".into();
                return resize(app);
            }
            None => return Task::none(),
        },
        Shown::Web(_) | Shown::Nothing => return Task::none(),
    };
    if let Err(e) = clips::flow::paste_into(app.previous, &content) {
        app.status = e;
        return resize(app);
    }
    app.show_actions = false;
    if let Some(item) = item {
        remember(app, &item);
    }
    hide(app)
}

/// F2 or "Rename" in the action panel: the query field takes the result's
/// name, with the part before the extension selected.
fn start_rename(app: &mut App, row: usize) -> Task<Message> {
    let Shown::Hits(hits) = &app.shown else {
        return Task::none();
    };
    let Some(item) = hits.get(row).map(|h| h.item.clone()) else {
        return Task::none();
    };
    if !actions::can_rename(&item) {
        return Task::none();
    }
    let Some(shown) = app.rows.get(row).cloned() else {
        return Task::none();
    };
    let stem = match item.name.rfind('.') {
        Some(dot) if dot > 0 && item.kind == ItemKind::File => item.name[..dot].chars().count(),
        _ => item.name.chars().count(),
    };
    let query = std::mem::replace(&mut app.query, item.name.clone());
    app.renaming = Some(Renaming { item, query });
    app.show_actions = false;
    app.rows = vec![shown];
    app.selected = 0;
    app.scroll = 0.0;
    app.status.clear();
    app.summary = "New name".into();
    Task::batch([
        resize(app),
        scroll_to(0.0),
        focus_input(),
        operation::select_range(ui::INPUT, 0, stem),
    ])
}

/// Enter while renaming.
fn finish_rename(app: &mut App) -> Task<Message> {
    let Some(r) = &app.renaming else {
        return Task::none();
    };
    if app.query.trim() == r.item.name {
        return cancel_rename(app);
    }
    match actions::rename(&r.item.target, &app.query) {
        Ok(to) => {
            let r = app.renaming.take().expect("renaming");
            app.index.renamed(&r.item.target, &to);
            if let Err(e) = app.index.frecency().save(&frecency_path()) {
                eprintln!("pixie: could not save history: {e}");
            }
            let name = to
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            app.notice = Some(format!("Renamed to “{name}”"));
            app.query = r.query;
            app.selected = 0;
            refresh(app);
            // The indexer sees the change a moment later; search again then.
            let later = Task::perform(
                async { std::thread::sleep(Duration::from_millis(300)) },
                |_| Message::Refresh,
            );
            Task::batch([resize(app), focus_input(), later])
        }
        Err(e) => {
            app.status = e;
            resize(app)
        }
    }
}

/// Esc while renaming: back to the search as it was.
fn cancel_rename(app: &mut App) -> Task<Message> {
    drop_rename(app);
    refresh(app);
    Task::batch([
        resize(app),
        focus_input(),
        operation::move_cursor_to_end(ui::INPUT),
    ])
}

fn drop_rename(app: &mut App) {
    if let Some(r) = app.renaming.take() {
        app.query = r.query;
        app.status.clear();
    }
}

fn has_path(k: ItemKind) -> bool {
    matches!(k, ItemKind::File | ItemKind::Folder | ItemKind::App)
}

/// Splits text into runs of matched and unmatched characters.
fn segments(text: &str, hits: &[usize]) -> Vec<Segment> {
    split_runs(text, hits)
        .into_iter()
        .map(|(text, hit)| Segment { text, hit })
        .collect()
}

fn split_runs(text: &str, hits: &[usize]) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    let mut h = hits.iter().peekable();
    for (i, c) in text.chars().enumerate() {
        while h.peek().is_some_and(|&&x| x < i) {
            h.next();
        }
        let hit = h.peek() == Some(&&i);
        match out.last_mut() {
            Some((s, last)) if *last == hit => s.push(c),
            _ => out.push((c.to_string(), hit)),
        }
    }
    out
}

/// 1284000 → "1,284,000"
fn group(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs() {
        assert_eq!(
            split_runs("Report", &[0, 1, 2]),
            vec![("Rep".to_string(), true), ("ort".to_string(), false)]
        );
        assert_eq!(
            split_runs("ab", &[1, 5]),
            vec![("a".to_string(), false), ("b".to_string(), true)]
        );
        assert_eq!(split_runs("", &[0]), vec![]);
    }

    #[test]
    fn grouping() {
        assert_eq!(group(7), "7");
        assert_eq!(group(1284), "1,284");
        assert_eq!(group(1_100_000), "1,100,000");
    }
}

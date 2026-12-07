//! Pixie's UI process: owns the hotkey, the window and launching.

// No console window on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod actions;
mod config;
mod files;
mod sources;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use pixie_core::rank::Frecency;
use pixie_core::{calc, Hit, Index, Item, ItemKind, Query};
use pixie_index::proto::WireHit;
use slint::winit_030::{winit, WinitWindowAccessor};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

slint::include_modules!();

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

struct App {
    index: Index,
    shown: Shown,
    hidden_at: Option<Instant>,
    visible: bool,
    /// Set once the window got focus after being shown. Some window managers
    /// send a "focus lost" before granting focus, which must not hide it.
    had_focus: bool,
    scanning: bool,
    hotkey_label: String,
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
}

type Shared = Rc<RefCell<App>>;

thread_local! {
    /// Lets answers from the file search thread reach the window.
    static UI: RefCell<Option<(slint::Weak<AppWindow>, Shared)>> = const { RefCell::new(None) };
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = config::load();
    let ui = AppWindow::new()?;
    ui.set_reveal_label(actions::REVEAL_LABEL.into());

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
    let remote = files::Remote::start(|answer| {
        let _ = slint::invoke_from_event_loop(move || {
            UI.with(|u| {
                if let Some((w, a)) = u.borrow().as_ref() {
                    if let Some(ui) = w.upgrade() {
                        on_files(&ui, a, answer);
                    }
                }
            });
        });
    });

    let app: Shared = Rc::new(RefCell::new(App {
        index,
        shown: Shown::Nothing,
        hidden_at: None,
        visible: false,
        had_focus: false,
        scanning: !indexer,
        hotkey_label: cfg.hotkey.clone(),
        files: remote,
        gen: 0,
        local: Vec::new(),
        remote: Vec::new(),
        remote_pending: false,
        files_note: None,
    }));
    UI.with(|u| *u.borrow_mut() = Some((ui.as_weak(), app.clone())));

    let (tx, rx) = mpsc::channel();
    if !indexer {
        sources::scan_home(tx, cfg.scan_limit);
    }

    // Typing.
    {
        let (w, a) = (ui.as_weak(), app.clone());
        ui.on_edited(move |_| {
            if let Some(ui) = w.upgrade() {
                refresh(&ui, &a);
            }
        });
    }
    // Enter, Ctrl+Enter, Ctrl+C and Ctrl+1–9.
    {
        let (w, a) = (ui.as_weak(), app.clone());
        ui.on_activate(move |row, mode| {
            if let Some(ui) = w.upgrade() {
                activate(&ui, &a, row as usize, mode.as_str());
            }
        });
    }
    // Tab: the action panel for the selected row.
    {
        let (w, a) = (ui.as_weak(), app.clone());
        ui.on_open_actions(move |row| {
            let Some(ui) = w.upgrade() else { return };
            let a = a.borrow();
            let Shown::Hits(hits) = &a.shown else { return };
            let Some(hit) = hits.get(row as usize) else {
                return;
            };
            let acts = actions::actions_for(&hit.item);
            let rows: Vec<Action> = acts
                .iter()
                .map(|x| Action {
                    label: x.label().into(),
                    key: x.key().into(),
                    danger: *x == actions::Act::Trash,
                })
                .collect();
            ui.set_actions(ModelRc::new(VecModel::from(rows)));
            ui.set_show_actions(true);
        });
    }
    {
        let (w, a) = (ui.as_weak(), app.clone());
        ui.on_run_action(move |row, act| {
            let Some(ui) = w.upgrade() else { return };
            let picked = {
                let a = a.borrow();
                let Shown::Hits(hits) = &a.shown else { return };
                hits.get(row as usize).map(|h| {
                    let item = h.item.clone();
                    (actions::actions_for(&item).get(act as usize).copied(), item)
                })
            };
            let Some((Some(act), item)) = picked else {
                return;
            };
            match actions::run(act, &item) {
                Ok(()) => {
                    if matches!(
                        act,
                        actions::Act::Open | actions::Act::OpenWith | actions::Act::Reveal
                    ) {
                        remember(&a, &item);
                    }
                    ui.set_show_actions(false);
                    if act == actions::Act::Trash {
                        ui.set_status(format!("Moved {} to the Recycle Bin", item.name).into());
                    } else {
                        hide(&ui, &a);
                    }
                }
                Err(e) => ui.set_status(e.into()),
            }
        });
    }
    {
        let (w, a) = (ui.as_weak(), app.clone());
        ui.on_dismiss(move || {
            if let Some(ui) = w.upgrade() {
                hide(&ui, &a);
            }
        });
    }

    // The global hotkey. Registration fails cleanly if another app owns it.
    let manager = GlobalHotKeyManager::new()?;
    let hotkey: Option<HotKey> = cfg.hotkey.parse().ok();
    let registered = match hotkey {
        Some(h) => manager.register(h).map(|_| h).map_err(|e| e.to_string()),
        None => Err(format!("“{}” is not a key Pixie understands", cfg.hotkey)),
    };
    let hotkey_id = registered.as_ref().ok().map(|h| h.id());
    if let Err(e) = &registered {
        app.borrow_mut().hotkey_label.clear();
        eprintln!("pixie: hotkey not registered: {e}");
    }

    // One timer drains hotkey presses and scan batches. Both arrive from
    // other threads, and the index lives on this one.
    let timer = slint::Timer::default();
    {
        let (w, a) = (ui.as_weak(), app.clone());
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(30),
            move || {
                let Some(ui) = w.upgrade() else { return };
                while let Ok(ev) = GlobalHotKeyEvent::receiver().try_recv() {
                    if Some(ev.id) == hotkey_id && ev.state == HotKeyState::Pressed {
                        let visible = a.borrow().visible;
                        if visible {
                            hide(&ui, &a)
                        } else {
                            show(&ui, &a)
                        }
                    }
                }
                let mut grew = false;
                loop {
                    match rx.try_recv() {
                        Ok(batch) => {
                            a.borrow_mut().index.extend(batch);
                            grew = true;
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            if a.borrow().scanning {
                                a.borrow_mut().scanning = false;
                                grew = true;
                            }
                            break;
                        }
                    }
                }
                if grew && a.borrow().visible {
                    refresh(&ui, &a);
                }
            },
        );
    }

    // Hide when the user clicks elsewhere.
    {
        let (w, a) = (ui.as_weak(), app.clone());
        ui.window().on_winit_window_event(move |_, ev| {
            if let winit::event::WindowEvent::Focused(focused) = ev {
                if *focused {
                    a.borrow_mut().had_focus = true;
                    return slint::winit_030::EventResult::Propagate;
                }
                if !a.borrow().had_focus {
                    return slint::winit_030::EventResult::Propagate;
                }
                let (w, a) = (w.clone(), a.clone());
                // Defer: the window can't be hidden from inside its own event.
                slint::Timer::single_shot(Duration::ZERO, move || {
                    if let Some(ui) = w.upgrade() {
                        if a.borrow().visible {
                            hide(&ui, &a);
                        }
                    }
                });
            }
            slint::winit_030::EventResult::Propagate
        });
    }

    // Show once at start, so a first run says how to summon Pixie.
    show(&ui, &app);
    if let Err(e) = &registered {
        ui.set_status(
            format!(
                "The hotkey isn't working: {e}. Pick another one in {}.",
                config::dir().join("config.txt").display()
            )
            .into(),
        );
    }
    slint::run_event_loop_until_quit()?;
    drop(manager);
    Ok(())
}

fn show(ui: &AppWindow, app: &Shared) {
    let stale = app
        .borrow()
        .hidden_at
        .is_none_or(|t| t.elapsed() > KEEP_QUERY);
    if stale {
        ui.set_query(SharedString::new());
    }
    ui.set_show_actions(false);
    ui.set_status(SharedString::new());
    {
        let mut a = app.borrow_mut();
        a.visible = true;
        a.had_focus = false;
    }
    refresh(ui, app);
    let _ = ui.show();
    place_and_focus(ui);
    ui.invoke_focus_input();
}

fn hide(ui: &AppWindow, app: &Shared) {
    {
        let mut a = app.borrow_mut();
        a.visible = false;
        a.hidden_at = Some(Instant::now());
    }
    let _ = ui.hide();
}

/// Centre horizontally, a quarter of the way down, on the current monitor,
/// and take keyboard focus.
fn place_and_focus(ui: &AppWindow) {
    ui.window().with_winit_window(|w| {
        if let Some(m) = w.current_monitor().or_else(|| w.primary_monitor()) {
            let (pos, size) = (m.position(), m.size());
            let win = w.outer_size();
            let x = pos.x + (size.width as i32 - win.width as i32) / 2;
            let y = pos.y + size.height as i32 / 4 - (24.0 * m.scale_factor()) as i32;
            w.set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
        }
        w.focus_window();
    });
}

fn remember(app: &Shared, item: &Item) {
    let mut a = app.borrow_mut();
    a.index.record_open_item(item);
    if let Err(e) = a.index.frecency().save(&frecency_path()) {
        eprintln!("pixie: could not save history: {e}");
    }
}

fn frecency_path() -> std::path::PathBuf {
    config::dir().join("history.tsv")
}

/// Runs the current query on the launcher's own index, asks the indexer
/// for files, and fills the rows. File results join in when they arrive.
fn refresh(ui: &AppWindow, app: &Shared) {
    let query = Query::parse(&ui.get_query());
    {
        let mut a = app.borrow_mut();
        a.local = match &query {
            Query::Calc(_) => Vec::new(),
            q => a.index.search(q, LIMIT),
        };
        match &query {
            Query::Search { text, ext } if !text.is_empty() => {
                a.gen = a.gen.wrapping_add(1);
                let q = files::Query {
                    gen: a.gen,
                    text: text.clone(),
                    ext: ext.clone(),
                    limit: LIMIT as u16,
                };
                a.files.search(q);
                // The previous file results stay until the new ones
                // arrive, a few milliseconds later, so the list does not
                // flicker while typing.
                a.remote_pending = true;
            }
            _ => {
                a.remote.clear();
                a.remote_pending = false;
            }
        }
    }
    render(ui, app);
}

/// An answer from the indexer arrived on the UI thread.
fn on_files(ui: &AppWindow, app: &Shared, answer: files::Answer) {
    {
        let mut a = app.borrow_mut();
        match answer {
            files::Answer::Hits {
                gen,
                hits,
                ready,
                entries,
            } => {
                a.files_note = (!ready)
                    .then(|| format!("Reading drives… {} files so far", group(entries as usize)));
                if gen != a.gen || !a.remote_pending {
                    return;
                }
                a.remote = hits;
            }
            files::Answer::Unavailable { gen } => {
                if gen != a.gen {
                    return;
                }
                a.remote.clear();
            }
        }
        a.remote_pending = false;
        if !a.visible {
            return;
        }
    }
    render(ui, app);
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
fn render(ui: &AppWindow, app: &Shared) {
    let text = ui.get_query().to_string();
    let query = Query::parse(&text);
    let mut a = app.borrow_mut();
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
                    kind: "calc".into(),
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
            let found = merged(&a);
            for f in &found {
                rows.push(Row {
                    name: segments(&f.item.name, &f.name_hits),
                    location: segments(&f.item.location, &f.location_hits),
                    badge: f.item.kind.label().into(),
                    kind: kind_name(f.item.kind).into(),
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
                        location: ModelRc::default(),
                        badge: "Web".into(),
                        kind: "web".into(),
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

    let summary = match (&a.shown, a.scanning, &a.files_note) {
        (_, true, _) => format!("Indexing… {} items", group(a.index.len())),
        (_, _, Some(note)) => note.clone(),
        (Shown::Hits(h), false, None) if !text.trim().is_empty() => format!("{} results", h.len()),
        _ => String::new(),
    };
    drop(a);

    if ui.get_selected() as usize >= rows.len().max(1) {
        ui.set_selected(0);
    }
    ui.set_results(ModelRc::new(VecModel::from(rows)));
    ui.set_summary(summary.into());
    ui.set_status(status.into());
}

fn activate(ui: &AppWindow, app: &Shared, row: usize, mode: &str) {
    let result = {
        let a = app.borrow();
        match &a.shown {
            Shown::Calc(v) => actions::copy_text(v).map(|_| None),
            Shown::Web(t) => actions::web_search(t).map(|_| None),
            Shown::Nothing => return,
            Shown::Hits(hits) => {
                let Some(h) = hits.get(row) else { return };
                let item = &h.item;
                let r = match mode {
                    "reveal" if has_path(item.kind) => actions::run(actions::Act::Reveal, item),
                    "copy" => actions::run(actions::Act::CopyPath, item),
                    _ => actions::open(item),
                };
                // Copying a path is not "using" the item.
                r.map(|_| (mode != "copy").then(|| item.clone()))
            }
        }
    };
    match result {
        Ok(used) => {
            if let Some(item) = used {
                remember(app, &item);
            }
            hide(ui, app);
        }
        Err(e) => ui.set_status(e.into()),
    }
}

fn has_path(k: ItemKind) -> bool {
    matches!(k, ItemKind::File | ItemKind::Folder | ItemKind::App)
}

fn kind_name(k: ItemKind) -> &'static str {
    match k {
        ItemKind::App => "app",
        ItemKind::Setting => "setting",
        ItemKind::Command => "command",
        ItemKind::Folder => "folder",
        ItemKind::File => "file",
    }
}

/// Splits text into runs of matched and unmatched characters.
fn segments(text: &str, hits: &[usize]) -> ModelRc<Segment> {
    ModelRc::new(VecModel::from(
        split_runs(text, hits)
            .into_iter()
            .map(|(text, hit)| Segment {
                text: text.into(),
                hit,
            })
            .collect::<Vec<_>>(),
    ))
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

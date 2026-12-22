//! The clipboard history: the second part of Pixie, opened with its own
//! hotkey (Alt+V unless changed). It began as Wisp, a separate app.
//!
//! On Windows a listener thread records every copy into a SQLite database
//! in `clips` inside Pixie's config folder (`pixie-clips` does the storing
//! and searching). The popup lists the newest clips; typing searches them,
//! Enter puts the selected one back on the clipboard and pastes it into the
//! app that was in front. Outside Windows nothing is recorded yet, and the
//! popup says so.

pub mod compare;
pub mod flow;
pub mod import;
mod textfile;
pub mod view;
#[cfg(windows)]
pub mod win;
mod wisp;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use iced::widget::image;
use iced::Color;
use pixie_clips::clip::{classify, combine, now_secs, relative_time};
use pixie_clips::sets::{SetRow, Sets};
use pixie_clips::{images, Clip, ClipContent, Filter, Kind, Store};

use crate::config;
use crate::icons::{self, Art};

/// Most clips the popup lists at once.
pub const LIST_LIMIT: usize = 200;

/// Whether this system can record the clipboard.
pub const SUPPORTED: bool = cfg!(windows);

/// Switches the UI flips while the listener thread runs.
#[derive(Default)]
pub struct CaptureOptions {
    /// The Clipboard history setting.
    pub on: AtomicBool,
    /// Pause recording, from the tray menu.
    pub paused: AtomicBool,
    pub images: AtomicBool,
    pub files: AtomicBool,
    pub keep_days: AtomicU32,
    pub max: AtomicU32,
}

/// The folder with the history: `clips.db`, `images` and `Clip sets`.
pub fn dir() -> PathBuf {
    config::dir().join("clips")
}

/// One row of the clip list.
#[derive(Clone, Debug)]
pub struct ClipRow {
    pub id: i64,
    pub kind: Kind,
    pub title: String,
    /// "Pinned · Notepad · 5 min".
    pub meta: String,
    /// When it was copied or last used, in Unix seconds.
    pub created_at: i64,
    pub pinned: bool,
    pub art: Art,
    /// A small picture of an image clip.
    pub thumb: Option<image::Handle>,
    /// The colour a colour clip names.
    pub swatch: Option<Color>,
}

/// What the clips popup shows below its search field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    /// The clip list.
    List,
    /// The right-click menu for the selected clip (or marked clips).
    Menu,
    /// Clip sets: save, load, update, delete, undo a switch.
    Sets,
}

/// An entry of the right-click menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Paste,
    PastePlain,
    /// Two texts or text files: a window with what differs.
    Compare,
    Pin,
    Reveal,
    Forget,
}

/// One of the two texts to compare.
enum Source<'a> {
    Clip(&'a ClipRow),
    File(PathBuf),
}

/// A Delete or Update click on the sets page, waiting to be confirmed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confirm {
    Delete(PathBuf),
    Update(PathBuf),
}

pub struct Clips {
    pub settings: config::Clips,
    /// The UI's own connection; the listener thread has another.
    store: Option<Store>,
    /// Why the history couldn't be opened.
    pub store_error: Option<String>,
    pub switches: Arc<CaptureOptions>,
    listening: bool,

    // What the popup shows.
    pub query: String,
    pub filter: Filter,
    pub rows: Vec<ClipRow>,
    pub selected: usize,
    /// "120 clips", or "3 of 120" while searching or filtering.
    pub count_label: String,
    /// A line above the list: an error, or what an action did.
    pub status: String,
    /// How far the list is scrolled, in logical pixels.
    pub scroll: f32,
    thumbs: HashMap<i64, image::Handle>,
    /// The window that was in front before the popup opened; paste goes there.
    pub previous: isize,

    /// Clips marked for a multiple selection, and the row Shift extends from.
    pub marked: Vec<i64>,
    anchor: usize,
    /// The row under the mouse pointer.
    pub hovered: Option<usize>,
    pub page: Page,
    /// The right-click menu's entries, and the one picked with the arrows.
    pub menu: Vec<(Act, String)>,
    pub menu_selected: usize,

    sets: Sets,
    pub set_rows: Vec<SetRow>,
    pub snapshot_rows: Vec<SetRow>,
    /// The name typed for a new set.
    pub set_name: String,
    /// What the last action on the sets page did: Ok to say, Err to warn.
    pub sets_outcome: Option<Result<String, String>>,
    pub confirm: Option<Confirm>,
}

impl Clips {
    pub fn new(settings: config::Clips) -> Clips {
        let clips = Clips {
            settings,
            store: None,
            store_error: None,
            switches: Arc::new(CaptureOptions::default()),
            listening: false,
            query: String::new(),
            filter: Filter::All,
            rows: Vec::new(),
            selected: 0,
            count_label: String::new(),
            status: String::new(),
            scroll: 0.0,
            thumbs: HashMap::new(),
            previous: 0,
            marked: Vec::new(),
            anchor: 0,
            hovered: None,
            page: Page::List,
            menu: Vec::new(),
            menu_selected: 0,
            sets: Sets::new(dir().join("Clip sets")),
            set_rows: Vec::new(),
            snapshot_rows: Vec::new(),
            set_name: String::new(),
            sets_outcome: None,
            confirm: None,
        };
        clips.apply_switches();
        clips
    }

    /// Opens the history and, when the setting is on, starts recording.
    /// `captured` runs on the listener thread after each new clip.
    pub fn start(&mut self, captured: impl Fn() + Send + Clone + 'static) {
        if !SUPPORTED {
            return;
        }
        match Store::open(&dir()) {
            Ok(s) => {
                let _ = s.apply_retention(self.settings.keep_days, self.settings.max, now_secs());
                self.store = Some(s);
            }
            Err(e) => {
                self.store_error = Some(format!("The clipboard history couldn't be opened: {e}"));
                return;
            }
        }
        self.listen(captured);
    }

    /// Starts the listener thread once, when recording is on.
    pub fn listen(&mut self, captured: impl Fn() + Send + 'static) {
        if self.listening || !self.settings.on || self.store.is_none() {
            return;
        }
        self.listening = true;
        #[cfg(windows)]
        start_capture(self.switches.clone(), captured);
        #[cfg(not(windows))]
        drop(captured);
    }

    /// Passes the settings to the listener thread.
    pub fn apply_switches(&self) {
        let s = &self.switches;
        s.on.store(self.settings.on, Ordering::Relaxed);
        s.images.store(self.settings.images, Ordering::Relaxed);
        s.files.store(self.settings.files, Ordering::Relaxed);
        s.keep_days
            .store(self.settings.keep_days, Ordering::Relaxed);
        s.max.store(self.settings.max, Ordering::Relaxed);
    }

    /// Applies new limits to the history now.
    pub fn apply_retention(&mut self) {
        if let Some(store) = &self.store {
            let _ = store.apply_retention(self.settings.keep_days, self.settings.max, now_secs());
        }
        self.thumbs.clear();
    }

    pub fn paused(&self) -> bool {
        self.switches.paused.load(Ordering::Relaxed)
    }

    pub fn set_paused(&self, paused: bool) {
        self.switches.paused.store(paused, Ordering::Relaxed);
    }

    /// The history opened and recording works on this system.
    pub fn ready(&self) -> bool {
        self.store.is_some()
    }

    /// Back to the newest clips, for a fresh opening of the popup.
    pub fn reset(&mut self) {
        self.query.clear();
        self.filter = Filter::All;
        self.selected = 0;
        self.scroll = 0.0;
        self.status.clear();
        self.marked.clear();
        self.anchor = 0;
        self.hovered = None;
        self.page = Page::List;
        self.confirm = None;
        self.sets_outcome = None;
        self.refresh();
    }

    /// Lists the clips for the current search text and filter.
    pub fn refresh(&mut self) {
        let Some(store) = self.store.as_ref() else {
            self.rows.clear();
            self.count_label.clear();
            return;
        };
        let (clips, matches) = store
            .search(&self.query, self.filter, LIST_LIMIT)
            .unwrap_or_default();
        let total = store.count().unwrap_or(0);
        let now = now_secs();
        if self.thumbs.len() > 4 * LIST_LIMIT {
            self.thumbs.clear();
        }
        let thumbs = &mut self.thumbs;
        self.rows = clips
            .iter()
            .map(|c| clip_row(c, now, store, thumbs))
            .collect();
        if self.selected >= self.rows.len() {
            self.selected = self.rows.len().saturating_sub(1);
        }
        // Marks stay on clips that are still listed.
        let rows = &self.rows;
        self.marked.retain(|id| rows.iter().any(|r| r.id == *id));
        let narrowed = !self.query.trim().is_empty() || self.filter != Filter::All;
        self.count_label = count_label(narrowed, matches, total);
    }

    pub fn selected_id(&self) -> Option<i64> {
        self.rows.get(self.selected).map(|r| r.id)
    }

    /// Whether a row is part of a multiple selection.
    pub fn is_marked(&self, id: i64) -> bool {
        self.marked.len() > 1 && self.marked.contains(&id)
    }

    /// A row was clicked or reached with the arrows: plainly it selects just
    /// that row, with Ctrl it is added or removed, with Shift the rows from
    /// the last plain or Ctrl press to it are selected.
    pub fn row_pressed(&mut self, index: usize, shift: bool, ctrl: bool) {
        let ids: Vec<i64> = self.rows.iter().map(|r| r.id).collect();
        let Some(&id) = ids.get(index) else { return };
        if shift {
            let (a, b) = (self.anchor.min(index), self.anchor.max(index));
            self.marked = ids[a..=b.min(ids.len() - 1)].to_vec();
        } else if ctrl {
            if self.marked.is_empty() {
                if let Some(&cur) = ids.get(self.selected) {
                    self.marked.push(cur);
                }
            }
            if let Some(pos) = self.marked.iter().position(|m| *m == id) {
                self.marked.remove(pos);
            } else {
                self.marked.push(id);
            }
            self.anchor = index;
        } else {
            self.marked.clear();
            self.anchor = index;
        }
        self.selected = index;
    }

    /// Ctrl+A: every listed clip.
    pub fn select_all(&mut self) {
        self.marked = self.rows.iter().map(|r| r.id).collect();
    }

    /// The clips an action applies to: the marked ones when the selected
    /// row is among them, else the selected row. In list order.
    fn targets(&self) -> Vec<i64> {
        let Some(id) = self.selected_id() else {
            return Vec::new();
        };
        if self.is_marked(id) {
            self.rows
                .iter()
                .map(|r| r.id)
                .filter(|i| self.marked.contains(i))
                .collect()
        } else {
            vec![id]
        }
    }

    /// How many clips an action would apply to.
    pub fn target_count(&self) -> usize {
        self.targets().len()
    }

    /// Tab and Shift+Tab: the next or previous kind of clip.
    pub fn cycle_filter(&mut self, back: bool) {
        let n = Filter::ALL.len() as i32;
        let i = self.filter.index() + if back { -1 } else { 1 };
        self.filter = Filter::from_index(i.rem_euclid(n));
        self.selected = 0;
        self.scroll = 0.0;
        self.refresh();
    }

    /// What to paste: the selected clip, or the marked clips together (text
    /// one per line, files as files). They move to the top of the history.
    pub fn take_for_paste(&mut self, plain: bool) -> Result<Option<ClipContent>, String> {
        let ids = self.targets();
        let Some(store) = self.store.as_ref() else {
            return Ok(None);
        };
        let mut contents = Vec::new();
        for &id in &ids {
            if let Some(c) = store
                .content(id)
                .map_err(|e| format!("Couldn't read the clip: {e}"))?
            {
                contents.push(c);
            }
        }
        let Some(content) = combine(contents, plain) else {
            return Ok(None);
        };
        let now = now_secs();
        for &id in ids.iter().rev() {
            let _ = store.touch(id, now);
        }
        Ok(Some(content))
    }

    /// The two texts Compare would show: two selected clips, the older one
    /// first, each a text (links, code and colours too) or one text file;
    /// or two text files that were copied together.
    fn comparable(&self) -> Option<[Source<'_>; 2]> {
        let row = |id| self.rows.iter().find(|r| r.id == id);
        let sources = match *self.targets().as_slice() {
            [id] => {
                let r = row(id).filter(|r| r.kind == Kind::Files)?;
                let [a, b] = <[PathBuf; 2]>::try_from(self.files(r)?).ok()?;
                [Source::File(a), Source::File(b)]
            }
            [a, b] => {
                let (mut a, mut b) = (row(a)?, row(b)?);
                if (a.created_at, a.id) > (b.created_at, b.id) {
                    std::mem::swap(&mut a, &mut b);
                }
                [self.source(a)?, self.source(b)?]
            }
            _ => return None,
        };
        sources
            .iter()
            .all(|s| match s {
                Source::File(path) => textfile::maybe_text(path),
                Source::Clip(_) => true,
            })
            .then_some(sources)
    }

    /// A clip as one of two to compare.
    fn source<'a>(&self, r: &'a ClipRow) -> Option<Source<'a>> {
        match r.kind {
            Kind::Image => None,
            Kind::Files => {
                let [path] = <[PathBuf; 1]>::try_from(self.files(r)?).ok()?;
                Some(Source::File(path))
            }
            _ => Some(Source::Clip(r)),
        }
    }

    /// The paths of a files clip.
    fn files(&self, r: &ClipRow) -> Option<Vec<PathBuf>> {
        match self.store.as_ref()?.content(r.id) {
            Ok(Some(ClipContent::Files(paths))) => Some(paths),
            _ => None,
        }
    }

    /// The two texts to compare in full, files read from disk; an error is
    /// a sentence for the popup.
    pub fn take_for_compare(&self) -> Result<Option<[compare::Side; 2]>, String> {
        let (Some(sources), Some(store)) = (self.comparable(), self.store.as_ref()) else {
            return Ok(None);
        };
        let clips = sources.iter().all(|s| matches!(s, Source::Clip(_)));
        let side = |source: &Source, age: &str| match source {
            Source::File(path) => {
                let text = textfile::read(path)?;
                Ok(Some(compare::Side {
                    name: textfile::name(path),
                    meta: path
                        .parent()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default(),
                    code: classify(&text) == Kind::Code,
                    text,
                }))
            }
            Source::Clip(row) => match store.content(row.id) {
                Ok(Some(ClipContent::Text(text))) => Ok(Some(compare::Side {
                    name: if clips { age } else { "Copied text" }.to_string(),
                    meta: row.meta.clone(),
                    code: row.kind == Kind::Code,
                    text,
                })),
                Ok(_) => Ok(None),
                Err(e) => Err(format!("Couldn't read the clip: {e}")),
            },
        };
        let [a, b] = &sources;
        Ok(side(a, "Older")?
            .zip(side(b, "Newer")?)
            .map(|(a, b)| [a, b]))
    }

    /// Whether Pin would unpin: every target is pinned already.
    pub fn all_pinned(&self) -> bool {
        let ids = self.targets();
        !ids.is_empty()
            && self
                .rows
                .iter()
                .filter(|r| ids.contains(&r.id))
                .all(|r| r.pinned)
    }

    /// Ctrl+P: pin the selected (or marked) clips, or unpin them when all
    /// are pinned. Pinned clips stay on top and are never removed.
    pub fn toggle_pin(&mut self) {
        let ids = self.targets();
        let pin = !self.all_pinned();
        let (Some(store), Some(id)) = (self.store.as_ref(), self.selected_id()) else {
            return;
        };
        for &i in &ids {
            if let Err(e) = store.set_pinned(i, pin) {
                self.status = format!("Couldn't change that: {e}");
                break;
            }
        }
        self.refresh();
        if let Some(i) = self.rows.iter().position(|r| r.id == id) {
            self.selected = i;
        }
    }

    /// Ctrl+Delete: forget the selected (or marked) clips.
    pub fn forget(&mut self) {
        let ids = self.targets();
        let Some(store) = self.store.as_ref() else {
            return;
        };
        for &id in &ids {
            if let Err(e) = store.delete(id) {
                self.status = format!("Couldn't forget the clip: {e}");
                break;
            }
            self.thumbs.remove(&id);
        }
        self.marked.clear();
        self.refresh();
    }

    /// Right-click or the Menu key: the actions for the selected clip, or
    /// for all marked clips when it is one of them.
    pub fn open_menu(&mut self) {
        let Some(row) = self.rows.get(self.selected) else {
            return;
        };
        let n = self.target_count();
        let many = |one: &str, verb: &str| {
            if n > 1 {
                format!("{verb} {n} clips")
            } else {
                one.to_string()
            }
        };
        let mut menu = vec![
            (Act::Paste, many("Paste", "Paste")),
            (Act::PastePlain, "Paste as plain text".to_string()),
        ];
        if self.comparable().is_some() {
            menu.push((Act::Compare, "Compare".to_string()));
        }
        menu.push((
            Act::Pin,
            if self.all_pinned() { "Unpin" } else { "Pin" }.to_string(),
        ));
        if n == 1 && matches!(row.kind, Kind::Files | Kind::Image) {
            menu.push((Act::Reveal, "Show in File Explorer".to_string()));
        }
        menu.push((Act::Forget, many("Forget", "Forget")));
        self.menu = menu;
        self.menu_selected = 0;
        self.page = Page::Menu;
    }

    // Clip sets.

    pub fn sets_dir(&self) -> &std::path::Path {
        self.sets.dir()
    }

    /// Opens the sets page; it lists the sets and previous clips afresh.
    pub fn open_sets(&mut self) {
        self.page = Page::Sets;
        self.confirm = None;
        self.sets_outcome = None;
        self.refresh_sets();
    }

    pub fn refresh_sets(&mut self) {
        let Some(store) = self.store.as_ref() else {
            return;
        };
        (self.set_rows, self.snapshot_rows) = self.sets.rows(store, now_secs());
    }

    pub fn can_undo_switch(&self) -> bool {
        !self.snapshot_rows.is_empty()
    }

    pub fn save_set(&mut self) {
        let Some(store) = self.store.as_ref() else {
            return;
        };
        let outcome = self.sets.save(store, &self.set_name, now_secs());
        if outcome.is_ok() {
            self.set_name.clear();
        }
        self.after_sets(outcome, false);
    }

    pub fn update_set(&mut self, path: &std::path::Path) {
        let Some(store) = self.store.as_ref() else {
            return;
        };
        let outcome = self.sets.update(store, path, now_secs());
        self.after_sets(outcome, false);
    }

    pub fn load_set(&mut self, path: &std::path::Path) {
        let Some(store) = self.store.as_ref() else {
            return;
        };
        let outcome = self.sets.load(store, path, now_secs());
        self.after_sets(outcome, true);
    }

    pub fn undo_switch(&mut self) {
        let Some(store) = self.store.as_ref() else {
            return;
        };
        let outcome = self.sets.undo(store, now_secs());
        self.after_sets(outcome, true);
    }

    pub fn delete_set(&mut self, path: &std::path::Path) {
        let outcome = self.sets.delete(path);
        self.after_sets(outcome, false);
    }

    fn after_sets(&mut self, outcome: Result<String, String>, clips_changed: bool) {
        self.confirm = None;
        self.sets_outcome = Some(outcome);
        if clips_changed {
            self.thumbs.clear();
            self.marked.clear();
            self.selected = 0;
            self.scroll = 0.0;
            self.refresh();
        }
        self.refresh_sets();
    }

    /// Settings: forget every clip but the pinned ones.
    pub fn clear_history(&mut self) -> Result<usize, String> {
        let Some(store) = self.store.as_ref() else {
            return Ok(0);
        };
        let n = store.clear(true).map_err(|e| e.to_string())?;
        self.thumbs.clear();
        self.refresh();
        Ok(n)
    }

    /// Ctrl+O: the file or image to show in File Explorer.
    pub fn selected_path(&self) -> Option<PathBuf> {
        if self.target_count() > 1 {
            return None;
        }
        let (store, id) = (self.store.as_ref()?, self.selected_id()?);
        match store.content(id).ok()?? {
            ClipContent::Files(paths) => paths.into_iter().next(),
            ClipContent::Image { .. } => store.image_path(id).ok().flatten(),
            ClipContent::Text(_) => None,
        }
    }
}

/// "1 clip", "120 clips", or "3 of 120" while narrowed.
fn count_label(narrowed: bool, matches: usize, total: i64) -> String {
    match (narrowed, total) {
        (_, 0) => String::new(),
        (false, 1) => "1 clip".into(),
        (false, n) => format!("{n} clips"),
        (true, n) => format!("{matches} of {n}"),
    }
}

fn clip_row(
    c: &Clip,
    now: i64,
    store: &Store,
    thumbs: &mut HashMap<i64, image::Handle>,
) -> ClipRow {
    let swatch = (c.kind == Kind::Color)
        .then(|| parse_hex_color(&c.text))
        .flatten();
    let thumb = if c.kind == Kind::Image {
        if let std::collections::hash_map::Entry::Vacant(slot) = thumbs.entry(c.id) {
            let picture = store
                .thumb_path(c)
                .and_then(|p| std::fs::read(p).ok())
                .and_then(|b| images::decode_png(&b));
            if let Some(r) = picture {
                slot.insert(image::Handle::from_rgba(r.width, r.height, r.pixels));
            }
        }
        thumbs.get(&c.id).cloned()
    } else {
        None
    };
    let mut meta = String::new();
    if c.pinned {
        meta.push_str("Pinned · ");
    }
    if let Some(app) = &c.source_app {
        meta.push_str(app);
        meta.push_str(" · ");
    }
    meta.push_str(&relative_time(c.created_at, now));
    ClipRow {
        id: c.id,
        kind: c.kind,
        title: c.title(),
        meta,
        created_at: c.created_at,
        pinned: c.pinned,
        art: art(c),
        thumb,
        swatch,
    }
}

/// The picture at the start of a clip's row.
fn art(c: &Clip) -> Art {
    match c.kind {
        Kind::Text => Art::Own(icons::TEXT),
        Kind::Url => Art::Ui("link"),
        Kind::Code => Art::Own(icons::PROMPT),
        Kind::Color => Art::Ui("copy"),
        Kind::Image => Art::File(icons::FileKind::Image),
        Kind::Files => match c.text.lines().next() {
            Some(first) => {
                let path = std::path::Path::new(first);
                if path.is_dir() {
                    Art::File(icons::FileKind::Folder)
                } else {
                    let name = first.rsplit(['\\', '/']).next().unwrap_or(first);
                    icons::for_file(name, path)
                }
            }
            None => Art::File(icons::FileKind::File),
        },
    }
}

/// `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa`.
fn parse_hex_color(text: &str) -> Option<Color> {
    let hex = text.trim().strip_prefix('#')?;
    let digits: Vec<u8> = hex
        .chars()
        .map(|c| c.to_digit(16).map(|d| d as u8))
        .collect::<Option<_>>()?;
    let (r, g, b, a) = match digits.len() {
        3 | 4 => {
            let d = |i: usize| digits.get(i).map(|v| v * 17);
            (d(0)?, d(1)?, d(2)?, d(3).unwrap_or(255))
        }
        6 | 8 => {
            let d = |i: usize| {
                digits
                    .get(i * 2)
                    .zip(digits.get(i * 2 + 1))
                    .map(|(h, l)| h * 16 + l)
            };
            (d(0)?, d(1)?, d(2)?, d(3).unwrap_or(255))
        }
        _ => return None,
    };
    Some(Color::from_rgba8(r, g, b, a as f32 / 255.0))
}

/// Records clipboard changes on a background thread with its own database
/// connection; `captured` runs after each new clip.
#[cfg(windows)]
fn start_capture(switches: Arc<CaptureOptions>, captured: impl Fn() + Send + 'static) {
    use std::cell::{Cell, RefCell};
    let writer: RefCell<Option<Store>> = RefCell::new(None);
    let inserts = Cell::new(0u32);
    let options = switches.clone();
    win::clipboard::start(options, move |cap| {
        if !switches.on.load(Ordering::Relaxed) {
            return;
        }
        let mut w = writer.borrow_mut();
        if w.is_none() {
            *w = Store::open(&dir()).ok();
        }
        let Some(store) = w.as_ref() else { return };
        let now = now_secs();
        if store.insert(&cap, now).is_err() {
            return;
        }
        inserts.set(inserts.get() + 1);
        if inserts.get().is_multiple_of(25) {
            let _ = store.apply_retention(
                switches.keep_days.load(Ordering::Relaxed),
                switches.max.load(Ordering::Relaxed),
                now,
            );
        }
        captured();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_rows(n: i64) -> Clips {
        let mut c = Clips::new(config::Clips::default());
        c.rows = (1..=n)
            .map(|id| ClipRow {
                id,
                kind: Kind::Text,
                title: format!("Clip {id}"),
                meta: String::new(),
                created_at: 100 - id,
                pinned: id == 2,
                art: Art::Ui("copy"),
                thumb: None,
                swatch: None,
            })
            .collect();
        c
    }

    #[test]
    fn clicks_select_one_add_with_ctrl_and_range_with_shift() {
        let mut c = with_rows(5);
        c.row_pressed(1, false, false);
        assert_eq!(c.targets(), [2]);
        c.row_pressed(3, false, true);
        assert_eq!(c.targets(), [2, 4], "Ctrl adds, in list order");
        c.row_pressed(1, false, true);
        assert_eq!(c.selected, 1);
        assert_eq!(c.targets(), [2], "Ctrl on a marked row removes it");
        c.row_pressed(0, false, false);
        c.row_pressed(2, true, false);
        assert_eq!(c.targets(), [1, 2, 3], "Shift selects the range");
        c.row_pressed(4, false, false);
        assert_eq!(c.targets(), [5], "a plain click starts over");
        c.select_all();
        assert_eq!(c.target_count(), 5);
    }

    #[test]
    fn menu_names_how_many_and_offers_unpin_when_all_are_pinned() {
        let mut c = with_rows(3);
        c.row_pressed(1, false, false);
        c.open_menu();
        assert_eq!(c.page, Page::Menu);
        let labels: Vec<&str> = c.menu.iter().map(|(_, l)| l.as_str()).collect();
        assert_eq!(labels, ["Paste", "Paste as plain text", "Unpin", "Forget"]);
        c.row_pressed(0, false, false);
        c.row_pressed(2, true, false);
        c.open_menu();
        let labels: Vec<&str> = c.menu.iter().map(|(_, l)| l.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Paste 3 clips",
                "Paste as plain text",
                "Pin",
                "Forget 3 clips"
            ]
        );
    }

    #[test]
    fn two_texts_can_be_compared_older_first() {
        let offered = |c: &mut Clips| {
            c.open_menu();
            c.menu.iter().any(|(act, _)| *act == Act::Compare)
        };
        let mut c = with_rows(4);
        c.rows[1].kind = Kind::Url;
        c.rows[3].kind = Kind::Image;
        c.row_pressed(0, false, false);
        assert!(!offered(&mut c), "one clip");
        c.row_pressed(1, true, false);
        assert!(offered(&mut c), "a text and a link");
        let Some([Source::Clip(older), Source::Clip(newer)]) = c.comparable() else {
            panic!()
        };
        assert_eq!((older.id, newer.id), (2, 1));
        c.row_pressed(2, true, false);
        assert!(!offered(&mut c), "three clips");
        c.row_pressed(2, false, false);
        c.row_pressed(3, true, false);
        assert!(!offered(&mut c), "an image");
    }

    #[test]
    fn copied_text_files_can_be_compared() {
        let dir = std::env::temp_dir().join(format!("pixie-compare-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str, bytes: &[u8]| {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let (a, b) = (file("a.txt", b"Starfall"), file("b.txt", b"Moonforge"));
        let picture = file("c.png", b"\x89PNG\0\0");
        let store = Store::open(&dir.join("clips")).unwrap();
        let mut time = 100;
        let mut add = |content| {
            let source_app = None;
            time += 1;
            let cap = pixie_clips::Captured {
                content,
                source_app,
            };
            store.insert(&cap, time).unwrap();
        };
        // Listed newest first: row 0 is the last of these.
        add(ClipContent::Text("Mirelle".into()));
        add(ClipContent::Files(vec![a.clone(), picture]));
        add(ClipContent::Files(vec![a.clone()]));
        add(ClipContent::Files(vec![b.clone(), a.clone()]));
        let mut c = Clips::new(config::Clips::default());
        c.store = Some(store);
        c.refresh();
        let shown = |c: &Clips| {
            c.take_for_compare()
                .map(|s| s.map(|s| s.map(|s| (s.name, s.text))))
        };
        let pair = |a: (&str, &str), b: (&str, &str)| {
            Ok(Some([a, b].map(|(n, t)| (n.to_string(), t.to_string()))))
        };

        c.row_pressed(0, false, false);
        c.open_menu();
        assert!(c.menu.iter().any(|(act, _)| *act == Act::Compare));
        assert_eq!(
            shown(&c),
            pair(("b.txt", "Moonforge"), ("a.txt", "Starfall")),
            "copied together"
        );
        c.row_pressed(2, false, false);
        assert_eq!(shown(&c), Ok(None), "a picture");
        c.row_pressed(1, false, false);
        assert_eq!(shown(&c), Ok(None), "one file");
        c.row_pressed(3, false, true);
        assert_eq!(
            shown(&c),
            pair(("Copied text", "Mirelle"), ("a.txt", "Starfall")),
            "a text and a file"
        );
        c.row_pressed(0, false, false);
        std::fs::remove_file(&b).unwrap();
        assert!(shown(&c).unwrap_err().contains("“b.txt”"), "deleted");
        drop(c);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn counts_read_naturally() {
        assert_eq!(count_label(false, 0, 0), "");
        assert_eq!(count_label(false, 1, 1), "1 clip");
        assert_eq!(count_label(false, 5, 5), "5 clips");
        assert_eq!(count_label(true, 2, 5), "2 of 5");
    }

    #[test]
    fn hex_colours() {
        assert_eq!(
            parse_hex_color("#fff"),
            Some(Color::from_rgb8(255, 255, 255))
        );
        assert_eq!(
            parse_hex_color(" #336699 "),
            Some(Color::from_rgb8(0x33, 0x66, 0x99))
        );
        assert_eq!(
            parse_hex_color("#33669980").map(|c| (c.a * 255.0).round()),
            Some(128.0)
        );
        assert_eq!(parse_hex_color("336699"), None);
        assert_eq!(parse_hex_color("#12345"), None);
        assert_eq!(parse_hex_color("#zzz"), None);
    }
}

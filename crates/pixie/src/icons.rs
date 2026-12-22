//! The pictures on result rows and in the search bar.
//!
//! They come from quiet-icons (https://github.com/Nukvah/quiet-icons), copied into
//! `icons/quiet/` by `icons/sync.ps1`: stroke icons for settings, commands and the search bar,
//! and colour file-type icons picked by extension. Where quiet-icons has nothing that fits, the
//! system's own icon is used: an app's icon, and the icon Windows shows for a file type
//! quiet-icons doesn't know. System icons load on a background thread; the row shows the
//! quiet-icons file icon until one arrives, and keeps it where there is none (and outside
//! Windows, for now).
//!
//! A few rows keep a glyph of Pixie's own where neither has one (sums, shut down, sign out,
//! text and code clips).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use pixie_core::{Item, ItemKind};

/// What a row or button shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Art {
    /// A quiet-icons stroke icon by name, drawn in the row kind's colour on its tile.
    Ui(&'static str),
    /// A stroke path of Pixie's own on the 24-unit grid, for what quiet-icons has no icon for.
    Own(&'static str),
    /// A quiet-icons file-type icon.
    File(FileKind),
    /// The system's icon; the file-type icon until it has loaded, or if there is none.
    Os(OsKey, FileKind),
}

/// Which system icon: one file's own (apps, shortcuts), or the one for every file with an
/// extension.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum OsKey {
    Path(PathBuf),
    Ext(String),
}

/// quiet-icons' file kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileKind {
    Folder,
    Video,
    Audio,
    Image,
    Archive,
    Disc,
    Pdf,
    Text,
    Book,
    App,
    Subtitle,
    File,
}

impl FileKind {
    fn parse(s: &str) -> Option<FileKind> {
        use FileKind::*;
        Some(match s {
            "folder" => Folder,
            "video" => Video,
            "audio" => Audio,
            "image" => Image,
            "archive" => Archive,
            "disc" => Disc,
            "pdf" => Pdf,
            "text" => Text,
            "book" => Book,
            "app" => App,
            "subtitle" => Subtitle,
            "file" => File,
            _ => return None,
        })
    }

    /// The kind for a file name, the way quiet-icons' `fileKind` picks it: by the extension
    /// after the last dot, and a plain file when there is none or it is unknown.
    pub fn of_name(name: &str) -> FileKind {
        match extension(name) {
            Some(ext) => extensions()
                .get(ext.as_str())
                .copied()
                .unwrap_or(FileKind::File),
            None => FileKind::File,
        }
    }

    /// The icon as a standalone SVG, in the light or dark palette.
    pub fn svg(self, dark: bool) -> &'static str {
        macro_rules! pick {
            ($($kind:ident => $file:literal),* $(,)?) => {
                match (self, dark) {
                    $(
                        (FileKind::$kind, false) => include_str!(concat!("../icons/quiet/files/", $file, ".svg")),
                        (FileKind::$kind, true) => include_str!(concat!("../icons/quiet/files-dark/", $file, ".svg")),
                    )*
                }
            };
        }
        pick! {
            Folder => "folder", Video => "video", Audio => "audio", Image => "image",
            Archive => "archive", Disc => "disc", Pdf => "pdf", Text => "text", Book => "book",
            App => "app", Subtitle => "subtitle", File => "file",
        }
    }
}

/// Lower-case extension after the last dot; none for names like `.profile`.
fn extension(name: &str) -> Option<String> {
    let dot = name.rfind('.')?;
    let ext = &name[dot + 1..];
    (dot > 0 && !ext.is_empty()).then(|| ext.to_lowercase())
}

/// quiet-icons' extension map, from `icons/quiet/extensions.txt`.
fn extensions() -> &'static HashMap<&'static str, FileKind> {
    static MAP: OnceLock<HashMap<&'static str, FileKind>> = OnceLock::new();
    MAP.get_or_init(|| {
        let mut map = HashMap::new();
        for line in include_str!("../icons/quiet/extensions.txt").lines() {
            let Some((kind, exts)) = line.split_once(':') else {
                continue;
            };
            let Some(kind) = FileKind::parse(kind.trim()) else {
                continue;
            };
            for e in exts.split_whitespace() {
                map.insert(e, kind);
            }
        }
        map
    })
}

/// A quiet-icons stroke icon as an SVG document drawing in `currentColor`.
pub fn ui_svg(name: &str) -> Option<&'static str> {
    macro_rules! table {
        ($($name:literal),* $(,)?) => {
            match name {
                $($name => Some(include_str!(concat!("../icons/quiet/ui/", $name, ".svg"))),)*
                _ => None,
            }
        };
    }
    table!(
        "search",
        "gear",
        "globe",
        "lock",
        "moon",
        "refresh",
        "close",
        "monitor",
        "clock",
        "download",
        "list",
        "link",
        "copy",
        "star",
        "pause",
        "trash",
        "arrow-left-long"
    )
}

/// Pixie's own glyphs, for what quiet-icons has no icon for.
const CALC: &str = "M5 9h14 M5 15h14";
const POWER: &str = "M12 3v8 M7.05 6.05a7 7 0 1 0 9.9 0";
const SIGN_OUT: &str = "M10 4H5v16h5 M14 8l4 4-4 4 M18 12H9";
pub const PROMPT: &str = "M4 17l6-5-6-5 M12 19h8";
/// Lines of text, for text clips.
pub const TEXT: &str = "M5 7h14 M5 12h14 M5 17h9";

/// The picture for a launcher item.
pub fn for_item(item: &Item) -> Art {
    match item.kind {
        ItemKind::App => Art::Os(OsKey::Path(item.target.clone()), FileKind::App),
        ItemKind::Folder => Art::File(FileKind::Folder),
        ItemKind::File => for_file(&item.name, &item.target),
        ItemKind::Setting => Art::Ui(match item.name.as_str() {
            "Display" => "monitor",
            "Date & time" => "clock",
            "Windows Update" => "download",
            "Installed apps" => "list",
            "Power & sleep" => "moon",
            _ => "gear",
        }),
        ItemKind::Command => match item.name.as_str() {
            "Lock" => Art::Ui("lock"),
            "Sleep" => Art::Ui("moon"),
            "Restart" => Art::Ui("refresh"),
            "Pixie Settings" => Art::Ui("gear"),
            "Quit Pixie" => Art::Ui("close"),
            "Shut down" => Art::Own(POWER),
            "Sign out" => Art::Own(SIGN_OUT),
            _ if item.name.starts_with("Update Pixie") => Art::Ui("download"),
            _ => Art::Own(PROMPT),
        },
    }
}

/// A file: quiet-icons' icon for its kind, or the system's icon for types it doesn't know.
/// Shortcuts and icon files get their own icon rather than their type's.
pub fn for_file(name: &str, target: &Path) -> Art {
    let kind = FileKind::of_name(name);
    if kind != FileKind::File {
        return Art::File(kind);
    }
    match extension(name) {
        Some(e) if matches!(e.as_str(), "lnk" | "url" | "ico") => {
            Art::Os(OsKey::Path(target.to_path_buf()), kind)
        }
        Some(e) => Art::Os(OsKey::Ext(e), kind),
        None => Art::File(kind),
    }
}

/// The sum row's glyph.
pub fn calc() -> Art {
    Art::Own(CALC)
}

/// The web search row's icon.
pub fn web() -> Art {
    Art::Ui("globe")
}

pub use os::{request, start, system_icon};

/// System icons, on Windows: `SHGetFileInfoW` on a background thread, cached by key.
#[cfg(windows)]
mod os {
    use std::collections::HashMap;
    use std::sync::mpsc::{channel, Sender};
    use std::sync::{Mutex, OnceLock};

    use iced::widget::image;

    use super::OsKey;

    enum Slot {
        Pending,
        Missing,
        Ready(image::Handle),
    }

    /// Beyond this many entries the cache starts over; rows ask again for what they show.
    const MAX: usize = 1000;

    static CACHE: Mutex<Option<HashMap<OsKey, Slot>>> = Mutex::new(None);
    static WORKER: OnceLock<Mutex<Sender<OsKey>>> = OnceLock::new();

    /// Starts the loader. `loaded` runs on its thread after each icon, so the window redraws.
    pub fn start(loaded: impl Fn() + Send + 'static) {
        let (tx, rx) = channel::<OsKey>();
        if WORKER.set(Mutex::new(tx)).is_err() {
            return;
        }
        std::thread::spawn(move || {
            use windows_sys::Win32::System::Com::{
                CoInitializeEx, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
            };
            // SHGetFileInfoW wants COM on the calling thread (shortcuts are read through it).
            // SAFETY: once, on this thread, before any shell call.
            unsafe {
                CoInitializeEx(
                    std::ptr::null(),
                    (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
                );
            }
            for key in rx {
                let slot = match load(&key) {
                    Some((w, h, rgba)) => Slot::Ready(image::Handle::from_rgba(w, h, rgba)),
                    None => Slot::Missing,
                };
                if let Some(map) = CACHE.lock().unwrap().as_mut() {
                    map.insert(key, slot);
                }
                loaded();
            }
        });
    }

    /// Asks for an icon that isn't cached or on its way. Cheap when it is.
    pub fn request(key: &OsKey) {
        let Some(worker) = WORKER.get() else {
            return;
        };
        let mut cache = CACHE.lock().unwrap();
        let map = cache.get_or_insert_with(HashMap::new);
        if map.contains_key(key) {
            return;
        }
        if map.len() >= MAX {
            map.retain(|_, s| matches!(s, Slot::Pending));
        }
        map.insert(key.clone(), Slot::Pending);
        let _ = worker.lock().unwrap().send(key.clone());
    }

    /// The icon, once it has loaded.
    pub fn system_icon(key: &OsKey) -> Option<image::Handle> {
        match CACHE.lock().unwrap().as_ref()?.get(key)? {
            Slot::Ready(h) => Some(h.clone()),
            _ => None,
        }
    }

    /// The shell's large icon for a file, or for an extension, as RGBA.
    fn load(key: &OsKey) -> Option<(u32, u32, Vec<u8>)> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
        use windows_sys::Win32::UI::Shell::{
            SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_USEFILEATTRIBUTES,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon;

        let (path, flags) = match key {
            OsKey::Path(p) => (p.as_os_str().to_owned(), SHGFI_ICON | SHGFI_LARGEICON),
            // Any name with the extension: the file need not exist.
            OsKey::Ext(e) => (
                format!("file.{e}").into(),
                SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES,
            ),
        };
        let wide: Vec<u16> = path.encode_wide().chain([0]).collect();
        // SAFETY: a zeroed out-struct of the size passed, and a NUL-terminated path.
        let mut info: SHFILEINFOW = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            SHGetFileInfoW(
                wide.as_ptr(),
                FILE_ATTRIBUTE_NORMAL,
                &mut info,
                std::mem::size_of::<SHFILEINFOW>() as u32,
                flags,
            )
        };
        if ok == 0 || info.hIcon.is_null() {
            return None;
        }
        let rgba = icon_rgba(info.hIcon);
        // SAFETY: the shell handed this icon to us to destroy.
        unsafe { DestroyIcon(info.hIcon) };
        rgba
    }

    /// An icon's pixels, top row first, with straight alpha.
    fn icon_rgba(
        icon: windows_sys::Win32::UI::WindowsAndMessaging::HICON,
    ) -> Option<(u32, u32, Vec<u8>)> {
        use windows_sys::Win32::Graphics::Gdi::{
            CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
            BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};

        // SAFETY: plain GDI calls on bitmaps GetIconInfo gives us, which we delete; buffers
        // are sized for the 32-bit top-down DIBs requested.
        unsafe {
            let mut ii: ICONINFO = std::mem::zeroed();
            if GetIconInfo(icon, &mut ii) == 0 {
                return None;
            }
            let free = |ii: &ICONINFO| {
                if !ii.hbmColor.is_null() {
                    DeleteObject(ii.hbmColor);
                }
                if !ii.hbmMask.is_null() {
                    DeleteObject(ii.hbmMask);
                }
            };
            // Monochrome icons have no colour bitmap; leave those to the fallback.
            if ii.hbmColor.is_null() {
                free(&ii);
                return None;
            }
            let mut bm: BITMAP = std::mem::zeroed();
            if GetObjectW(
                ii.hbmColor,
                std::mem::size_of::<BITMAP>() as i32,
                (&mut bm as *mut BITMAP).cast(),
            ) == 0
                || bm.bmWidth <= 0
                || bm.bmHeight <= 0
            {
                free(&ii);
                return None;
            }
            let (w, h) = (bm.bmWidth, bm.bmHeight);
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            let read = |bitmap: HBITMAP| -> Option<Vec<u8>> {
                let mut bi: BITMAPINFO = std::mem::zeroed();
                bi.bmiHeader = BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..std::mem::zeroed()
                };
                let mut px = vec![0u8; (w * h * 4) as usize];
                let rows = GetDIBits(
                    dc,
                    bitmap,
                    0,
                    h as u32,
                    px.as_mut_ptr().cast(),
                    &mut bi,
                    DIB_RGB_COLORS,
                );
                (rows == h).then_some(px)
            };
            let color = read(ii.hbmColor);
            let mask = read(ii.hbmMask);
            DeleteDC(dc);
            free(&ii);
            let mut px = color?;
            // BGRA to RGBA.
            let (pixels, _) = px.as_chunks_mut::<4>();
            for p in pixels.iter_mut() {
                p.swap(0, 2);
            }
            // Old icons carry no alpha: the mask says what is see-through (set = clear).
            if pixels.iter().all(|p| p[3] == 0) {
                let mask = mask?;
                let (mask, _) = mask.as_chunks::<4>();
                for (p, m) in pixels.iter_mut().zip(mask) {
                    p[3] = if m[0] == 0 { 255 } else { 0 };
                }
            }
            Some((w as u32, h as u32, px))
        }
    }
}

/// No system icons outside Windows yet: rows keep their quiet-icons file icon.
#[cfg(not(windows))]
mod os {
    use iced::widget::image;

    use super::OsKey;

    pub fn start(_loaded: impl Fn() + Send + 'static) {}

    pub fn request(_: &OsKey) {}

    pub fn system_icon(_: &OsKey) -> Option<image::Handle> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_by_extension() {
        assert_eq!(FileKind::of_name("Starfall.S01E02.mkv"), FileKind::Video);
        assert_eq!(FileKind::of_name("Moonforge.PDF"), FileKind::Pdf);
        assert_eq!(FileKind::of_name("notes.txt"), FileKind::Text);
        assert_eq!(FileKind::of_name("setup.exe"), FileKind::App);
        assert_eq!(FileKind::of_name("Mirelle.cbz"), FileKind::Archive);
        assert_eq!(FileKind::of_name("README"), FileKind::File);
        assert_eq!(FileKind::of_name(".profile"), FileKind::File);
        assert_eq!(FileKind::of_name("trailing."), FileKind::File);
        assert_eq!(FileKind::of_name("model.blend"), FileKind::File);
    }

    #[test]
    fn every_kind_is_mapped() {
        let kinds: std::collections::HashSet<_> = extensions().values().collect();
        // Every kind but folder and plain file has extensions.
        assert_eq!(kinds.len(), 10);
    }

    #[test]
    fn files_fall_back_to_the_system_for_unknown_types() {
        let file = |name: &str| Item::new(name, "Documents", format!("/x/{name}"), ItemKind::File);
        assert_eq!(for_item(&file("a.mkv")), Art::File(FileKind::Video));
        assert_eq!(
            for_item(&file("scene.blend")),
            Art::Os(OsKey::Ext("blend".into()), FileKind::File)
        );
        assert_eq!(
            for_item(&file("Starfall.lnk")),
            Art::Os(OsKey::Path("/x/Starfall.lnk".into()), FileKind::File)
        );
        assert_eq!(for_item(&file("LICENSE")), Art::File(FileKind::File));
    }

    #[test]
    fn apps_use_their_own_icon() {
        let app = Item::new(
            "Moonforge",
            "Start Menu",
            "/apps/Moonforge.lnk",
            ItemKind::App,
        );
        assert_eq!(
            for_item(&app),
            Art::Os(OsKey::Path("/apps/Moonforge.lnk".into()), FileKind::App)
        );
    }

    #[test]
    fn named_icons_exist() {
        for name in [
            "search", "gear", "globe", "lock", "moon", "refresh", "close", "monitor", "clock",
            "download", "list",
        ] {
            assert!(
                ui_svg(name).is_some_and(|s| s.contains("currentColor")),
                "{name}"
            );
        }
        assert!(FileKind::Video.svg(true).contains("<svg"));
    }
}

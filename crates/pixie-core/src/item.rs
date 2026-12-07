use std::path::PathBuf;

/// What a result is. The order is the type boost order from the design:
/// apps rank above settings and commands, which rank above folders and files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ItemKind {
    App,
    Setting,
    Command,
    Folder,
    File,
}

impl ItemKind {
    /// Badge text shown on each result row.
    pub fn label(self) -> &'static str {
        match self {
            ItemKind::App => "App",
            ItemKind::Setting => "Settings",
            ItemKind::Command => "Command",
            ItemKind::Folder => "Folder",
            ItemKind::File => "File",
        }
    }

    /// Added to the fuzzy score so that, for equally good matches,
    /// apps come before settings, commands, folders and files.
    pub fn boost(self) -> u32 {
        match self {
            ItemKind::App => 40,
            ItemKind::Setting | ItemKind::Command => 25,
            ItemKind::Folder => 10,
            ItemKind::File => 0,
        }
    }
}

/// One searchable entry: an app shortcut, a file, a folder or a built-in command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// The display name, which is also what the fuzzy matcher prefers.
    pub name: String,
    /// Where it lives. For files and folders this is the parent folder; for
    /// apps the shortcut's location; for commands a short description.
    pub location: String,
    /// What to open. Empty for built-in commands.
    pub target: PathBuf,
    pub kind: ItemKind,
}

impl Item {
    pub fn new(
        name: impl Into<String>,
        location: impl Into<String>,
        target: impl Into<PathBuf>,
        kind: ItemKind,
    ) -> Self {
        Item {
            name: name.into(),
            location: location.into(),
            target: target.into(),
            kind,
        }
    }

    /// File extension in lower case, if the name has one.
    pub fn extension(&self) -> Option<String> {
        if matches!(self.kind, ItemKind::File) {
            self.name.rsplit_once('.').map(|(_, e)| e.to_lowercase())
        } else {
            None
        }
    }
}

use crate::{
    Instance,
    accounts::{AccountChange, Roster},
    config::Configuration,
    i18n,
    jvm::JvmSettings,
    places::Place,
    queue::Stop,
    runs::Run,
};
use std::{
    fmt,
    hash::{DefaultHasher, Hash, Hasher},
};

/// Why the library did not open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lost {
    /// Another process has it.
    Busy,
    /// A newer launcher wrote it.
    Newer,
    Damaged,
    Other,
}

impl fmt::Display for Lost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Busy => i18n::LIBRARY_BUSY,
            Self::Newer => i18n::LIBRARY_NEWER,
            Self::Damaged => i18n::LIBRARY_DAMAGED,
            Self::Other => i18n::LIBRARY_FAILED,
        })
    }
}

/// How the library shows its instances.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layout {
    #[default]
    Grid,
    List,
}

impl Layout {
    /// As stored. Never change one.
    pub fn id(self) -> &'static str {
        match self {
            Self::Grid => "grid",
            Self::List => "list",
        }
    }

    /// `None` for one that this build does not know.
    pub fn from_id(id: &str) -> Option<Self> {
        [Self::Grid, Self::List]
            .into_iter()
            .find(|layout| layout.id() == id)
    }
}

/// Computed from the contents, so equal contents share a revision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Revision(u64);

impl Revision {
    pub(crate) fn of(contents: &impl Hash) -> Self {
        let mut hasher = DefaultHasher::new();
        contents.hash(&mut hasher);
        Self(hasher.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub instance: i64,
    pub revision: Revision,
}

/// What is lost with an instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contents {
    /// There is none before the first Play.
    pub folder: bool,
    pub worlds: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub name: String,
    /// `None` follows the default account.
    pub account: Option<i64>,
    /// `None` lets the name pick it for a new instance, and keeps it for the others.
    pub place: Option<Place>,
    pub config: Configuration,
}

impl Draft {
    /// `player` is the nickname of the chosen account.
    pub fn validated(&self, id: i64, player: &str) -> Result<Instance, &'static str> {
        let mut item = Instance::validated(id, &self.name, player)?;
        item.account = self.account;
        item.place = self.place;
        self.config.validate()?;
        item.config = self.config.clone();
        Ok(item)
    }
}

impl Instance {
    pub fn revision(&self) -> Revision {
        Revision::of(&(
            &self.name,
            &self.player,
            self.account,
            self.place,
            &self.config,
        ))
    }

    pub fn target(&self) -> Target {
        Target {
            instance: self.id,
            revision: self.revision(),
        }
    }
}

/// Protected data. The coordinator authorizes every call and makes one at a time, except for
/// `save_run`, which comes from the games.
pub trait Store: Send + Sync {
    /// `None` reads everything, selected instance first. IDs read only those rows.
    fn load(&self, only: Option<&[i64]>) -> Result<Vec<Instance>, Stop>;
    fn create(&self, draft: &Draft, select: bool) -> Result<Instance, String>;
    fn edit(&self, target: Target, draft: &Draft) -> Result<Instance, Stop>;
    fn resolve(&self, target: Target, select: bool) -> Result<Instance, Stop>;
    /// Everything about it goes, and its number never returns.
    fn delete(&self, target: Target) -> Result<(), Stop>;
    fn contents(&self, instance: i64) -> Result<Contents, Stop>;
    /// Shows it to the user, creating it if needed.
    fn open_folder(&self, instance: i64) -> Result<(), Stop>;
    /// The one of the whole library. It works before the library opens.
    fn open_library_folder(&self) -> Result<(), String>;
    fn select(&self, instance: i64) -> Result<(), String>;
    fn accounts(&self) -> Result<Roster, String>;
    /// Returns everything as it is after the change.
    fn change_accounts(&self, change: &AccountChange) -> Result<(Vec<Instance>, Roster), String>;
    fn defaults(&self) -> Result<JvmSettings, String>;
    fn edit_defaults(&self, values: &JvmSettings) -> Result<(), String>;
    fn layout(&self) -> Result<Layout, String>;
    fn keep_layout(&self, layout: Layout) -> Result<(), String>;
    /// Of every instance, in the order they were recorded.
    fn runs(&self) -> Result<Vec<Run>, String>;
    /// Adds a run without a number, or updates it. Returns its number.
    fn save_run(&self, run: &Run) -> Result<i64, String>;
}

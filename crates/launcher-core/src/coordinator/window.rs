use super::{Client, Coordinator, Grants, Instances, Refusal};
use crate::catalog::{Category, Loader, Source};
use crate::library::Layout;
use crate::places::Place;
use crate::queue::{Answer, Reply, reply};
use crate::tasks::TaskId;
use crate::versions::Kind;

/// What a person can do in the window. Its controls and other clients use the same actions.
#[derive(Clone, Debug, PartialEq)]
pub enum WindowAction {
    FilterLibrary(String),
    ArrangeLibrary(Layout),
    /// The folder of a library that did not open, in File Explorer.
    OpenLibraryFolder,
    /// Opens the screen of an instance. `None` starts a new one.
    OpenDraft(Option<i64>),
    SetDraft(Field),
    ReloadDraft,
    DiscardDraft,
    /// The folder of the instance on its screen, in File Explorer.
    OpenFolder(i64),
    /// Asks before deleting the instance on its screen.
    AskDelete(i64),
    AnswerDelete(bool),
    /// Types a nickname: for a new account, or for the one being renamed.
    SetAccountName(String),
    /// Asks before changing an account. A default that nobody follows changes at once.
    AskAccount(AccountQuestion),
    AnswerAccount(bool),
    /// The defaults, on their screen.
    SetSettings(JvmField),
    ReloadSettings,
    DiscardSettings,
    /// For the question about an unsaved change.
    AnswerLeave(LeaveAnswer),
    /// Whether to play with a Java that Minecraft does not ask for.
    AnswerJava(JavaAnswer),
    /// Whether to play although memory may run short.
    AnswerMemory(bool),
    Show(View),
    OpenVersions,
    CloseVersions,
    LoadVersions,
    FilterVersions(VersionFilter),
    PageVersions(Turn),
    ChooseVersion(String),
    SearchCatalog(String),
    RetrySource(Source),
    FilterCatalog(CatalogFilter),
    PageCatalog(Turn),
    /// Names a project on the visible list.
    OpenProject {
        source: Source,
        id: String,
    },
    RetryTask(TaskId),
    ShowTasks(bool),
    /// Shows every waiting task, or only the first ones.
    ExpandTasks(bool),
    /// Takes one ended task off the list of this window, or all of them.
    ClearTasks(Option<TaskId>),
    CloseNotice,
    CloseWindow,
    /// Only for the owner.
    AnswerClose(CloseAnswer),
    Minimize,
    Maximize,
    Restore,
    SetBounds(WindowArea),
    /// The only one that works without a window.
    ShowWindow,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Field {
    Name(String),
    /// `None` follows the default account.
    Account(Option<i64>),
    /// The island of an instance that already exists.
    Place(Place),
    /// The reference pack, or Vanilla.
    Pack(bool),
    /// Own memory, starting from the values in use, or the default.
    OwnMemory(bool),
    /// Own JVM options, starting from the ones in use, or the default.
    OwnOptions(bool),
    /// Only for a group with own values.
    Jvm(JvmField),
    Java(JavaField),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JavaAnswer {
    Back,
    /// Saves `Automatic` in the instance, and then plays.
    Automatic,
    Anyway,
}

/// As typed. It is read when it is saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JavaField {
    /// The one that Minecraft asks for.
    Automatic,
    /// `None` asks for the list again and chooses nothing yet.
    Temurin(Option<String>),
    /// The path of a `java.exe`.
    Local(String),
}

/// As typed. It is read when it is saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JvmField {
    /// Empty lets Java decide.
    Minimum(String),
    Maximum(String),
    Options(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Home,
    Discover,
    Accounts,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountQuestion {
    Rename(i64),
    Remove(i64),
    SetDefault(i64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VersionFilter {
    Text(String),
    Kind(Option<Kind>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Previous,
    Next,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CatalogFilter {
    Source(Option<Source>),
    Version(Option<String>),
    Loader(Option<Loader>),
    Category(Option<Category>),
    Downloads(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseAnswer {
    Keep,
    Cancel,
    Back,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaveAnswer {
    Save,
    Discard,
    Back,
}

/// The whole window, with its frame, in pixels at 100% scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowArea {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl WindowAction {
    pub fn id(&self) -> &'static str {
        match self {
            Self::FilterLibrary(_) => "library.filter",
            Self::ArrangeLibrary(_) => "library.layout",
            Self::OpenLibraryFolder => "library.folder",
            Self::OpenDraft(_) => "draft.open",
            Self::SetDraft(_) => "draft.set",
            Self::ReloadDraft => "draft.reload",
            Self::DiscardDraft => "draft.discard",
            Self::OpenFolder(_) => "instance.folder",
            Self::AskDelete(_) => "instance.delete.ask",
            Self::AnswerDelete(_) => "instance.delete.answer",
            Self::AnswerLeave(_) => "draft.leave.answer",
            Self::AnswerJava(_) => "game.java.answer",
            Self::AnswerMemory(_) => "game.memory.answer",
            Self::Show(_) => "view.show",
            Self::SetAccountName(_) => "accounts.name",
            Self::AskAccount(_) => "accounts.ask",
            Self::AnswerAccount(_) => "accounts.answer",
            Self::SetSettings(_) => "settings.set",
            Self::ReloadSettings => "settings.reload",
            Self::DiscardSettings => "settings.discard",
            Self::OpenVersions => "versions.open",
            Self::CloseVersions => "versions.back",
            Self::LoadVersions => "versions.load",
            Self::FilterVersions(_) => "versions.filter",
            Self::PageVersions(_) => "versions.page",
            Self::ChooseVersion(_) => "versions.choose",
            Self::SearchCatalog(_) | Self::RetrySource(_) => "catalog.search",
            Self::FilterCatalog(_) => "catalog.filter",
            Self::PageCatalog(_) => "catalog.page",
            Self::OpenProject { .. } => "catalog.open_project",
            Self::RetryTask(_) => "task.retry",
            Self::ShowTasks(_) => "tasks.show",
            Self::ExpandTasks(_) => "tasks.expand",
            Self::ClearTasks(_) => "tasks.clear",
            Self::CloseNotice => "notice.close",
            Self::CloseWindow => "window.close",
            Self::AnswerClose(_) => "window.close.answer",
            Self::Minimize => "window.minimize",
            Self::Maximize => "window.maximize",
            Self::Restore => "window.restore",
            Self::SetBounds(_) => "window.bounds",
            Self::ShowWindow => "window.show",
        }
    }

    /// Includes the work it always starts. The window checks work that depends on its state.
    fn allowed(&self, grants: &Grants) -> bool {
        grants.window
            && match self {
                Self::OpenDraft(Some(id)) | Self::OpenFolder(id) => grants.instance(*id),
                Self::OpenLibraryFolder => grants.instances == Instances::All,
                Self::AskDelete(id) => grants.delete && grants.instance(*id),
                Self::AnswerDelete(true) => grants.delete,
                // The question is about an instance or about the defaults.
                Self::AnswerLeave(LeaveAnswer::Save) => grants.edit || grants.edits_settings(),
                Self::AnswerJava(JavaAnswer::Automatic) => {
                    grants.play && grants.edit && grants.java
                }
                Self::AnswerJava(JavaAnswer::Anyway) | Self::AnswerMemory(true) => grants.play,
                Self::AskAccount(_) | Self::AnswerAccount(true) => grants.manages_accounts(),
                Self::SearchCatalog(_) | Self::RetrySource(_) | Self::PageCatalog(_) => {
                    grants.search
                }
                Self::LoadVersions | Self::ChooseVersion(_) => grants.versions,
                _ => true,
            }
    }
}

pub type Done = Result<(), Refusal>;

/// An action on its way to the window. Dropping it answers that there is no window.
pub struct Order {
    by: Client,
    action: WindowAction,
    answer: Option<Answer<Done>>,
}

impl Order {
    /// Checks again, because the permission or the window may have changed on the way.
    pub fn run(mut self, run: impl FnOnce(&Client, WindowAction) -> Done) -> Done {
        let mut done = self.by.check(&self.action);
        if done.is_ok() {
            done = run(&self.by, self.action.clone());
        }
        self.finish(done)
    }

    fn finish(&mut self, mut done: Done) -> Done {
        let rights = self.by.access.rights();
        if !self.by.permits(&rights.grants, &self.action) {
            done = Err(Refusal::Denied);
        }
        if let Some(answer) = self.answer.take() {
            answer.send(done);
        }
        done
    }
}

impl Drop for Order {
    fn drop(&mut self) {
        if self.answer.is_some() {
            let _ = self.finish(Err(Refusal::WindowRequired));
        }
    }
}

pub(super) type Port = Box<dyn Fn(Order) + Send + Sync>;

impl Coordinator {
    /// Sends the actions of other clients to the process that owns the window. Only once.
    pub fn attach(&self, port: impl Fn(Order) + Send + Sync + 'static) {
        let _ = self.0.window.set(Box::new(port));
    }
}

impl Client {
    pub fn owner(&self) -> bool {
        self.access.owner
    }

    fn permits(&self, grants: &Grants, action: &WindowAction) -> bool {
        let owned = self.access.owner || !matches!(action, WindowAction::AnswerClose(_));
        owned && action.allowed(grants)
    }

    fn check(&self, action: &WindowAction) -> Done {
        if !self.permits(&self.access.rights().grants, action) {
            return Err(Refusal::Denied);
        }
        self.inner.open()
    }

    /// For the window itself, which runs it at once.
    pub fn order(&self, action: WindowAction) -> Order {
        Order {
            by: self.clone(),
            action,
            answer: None,
        }
    }

    /// Asks the window to run the action. Refused with `WindowRequired` while it is closed.
    pub fn act(&self, action: WindowAction) -> Reply<Done> {
        let (answer, reply) = reply();
        let mut order = self.order(action);
        order.answer = Some(answer);
        if let Err(refusal) = self.check(&order.action) {
            let _ = order.finish(Err(refusal));
        } else if let Some(port) = self.inner.window.get() {
            port(order);
        }
        reply
    }
}

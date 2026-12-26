use super::*;
use crate::closing::{
    Closing,
    tests::{Shown, act, gone, shown},
};
use launcher_core::{
    accounts::{AccountChange, Accounts, Roster},
    catalog::{Category, Listing, Loader, Page, Query, Source, SourceError},
    config::Java,
    coordinator::{
        AccountQuestion, CatalogFilter, Done, Instances, JavaField, JvmField, Permission,
        Providers, Turn, VersionFilter, WindowArea,
    },
    java::{Mismatch, TEMURIN},
    jvm::{JvmSettings, Memory},
    library::{Contents, Layout, Store, Target},
    play::{Games, Session},
    runs::{End, Run},
};
use launcher_platform::shell::Shell;
use std::sync::{Mutex, atomic::AtomicU32, mpsc::channel};

/// Every server and game of the test. The flags hold a request until they change.
#[derive(Clone, Default)]
pub(super) struct Fake {
    hold_search: Arc<AtomicBool>,
    hold_check: Arc<AtomicBool>,
    pub(super) hold_game: Arc<AtomicBool>,
    /// The preparation stays at this many of 100 files.
    pub(super) hold_setup: Arc<AtomicBool>,
    pub(super) files: Arc<AtomicUsize>,
    /// These stay open, and fail once they leave the list.
    pub(super) keep: Arc<Mutex<Vec<i64>>>,
    /// Zero hides the memory of the PC.
    pc_mib: Arc<AtomicU32>,
    /// Every other read of the Java list fails.
    java_reads: Arc<AtomicUsize>,
    /// The second instance disappears from the library.
    pub(super) hide: Arc<AtomicBool>,
    /// No run and no view can be saved.
    pub(super) lost: Arc<AtomicBool>,
    /// The Recycle Bin takes nothing.
    pub(super) full: Arc<AtomicBool>,
    hold_bin: Arc<AtomicBool>,
    /// What each game received.
    pub(super) played: Arc<Mutex<Vec<(i64, JvmSettings)>>>,
    /// The folders shown in File Explorer.
    pub(super) opened: Arc<AtomicUsize>,
}

/// Not the Java that the fake Minecraft asks for.
pub(super) const NEWER: &str = "25.0.1+8";
pub(super) const ASKED: Mismatch = Mismatch {
    needed: 21,
    found: 25,
};

fn hold(flag: &AtomicBool) {
    while flag.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(5));
    }
}

impl Providers for Fake {
    fn search(&self, source: Source, _: &Query) -> SourceResult {
        hold(&self.hold_search);
        if source == Source::CurseForge {
            return Err(SourceError::Unreachable);
        }
        let item = Listing {
            source,
            id: "a".into(),
            slug: "mod-a".into(),
            title: "A".into(),
            summary: String::new(),
            author: String::new(),
            downloads: 0,
        };
        Ok(Page {
            items: vec![item],
            more: true,
        })
    }
}

impl Versions for Fake {
    fn listed(&self, _: &str) -> bool {
        true
    }
    fn load(&self, _: &Cancel) -> Result<Catalog, String> {
        let version = |n| Version {
            id: format!("1.{n}"),
            kind: Kind::Release,
        };
        Ok(Catalog {
            versions: (10..22).map(version).collect(),
            cached: false,
        })
    }
    fn check(&self, id: &str, _: &Cancel) -> Result<(), String> {
        hold(&self.hold_check);
        match id {
            "bad" => Err("bad version".into()),
            _ => Ok(()),
        }
    }
    fn needed_java(&self, _: &str) -> Option<u8> {
        Some(21)
    }
    fn java(&self, _: &Cancel) -> Result<Vec<String>, String> {
        match self.java_reads.fetch_add(1, Ordering::Relaxed) % 2 {
            0 => Err("no list".into()),
            _ => Ok(vec![NEWER.into(), "21.0.5+11".into()]),
        }
    }
    fn check_java(&self, path: &str) -> Result<(), String> {
        match path.contains("broken") {
            true => Err("not Java".into()),
            false => Ok(()),
        }
    }
}

impl Games for Fake {
    fn play(&self, item: &Instance, jvm: &JvmSettings, session: &Session) -> Result<(), Stop> {
        let own = &item.config.overrides;
        if own.java.is_some() && own.java_accepted != Some(ASKED) {
            return Err(Stop::Java(ASKED));
        }
        self.played.lock().unwrap().push((item.id, jvm.clone()));
        while self.hold_setup.load(Ordering::Relaxed) {
            if session.cancel().stopped() {
                return Err(Stop::Canceled);
            }
            let files = self.files.load(Ordering::Relaxed);
            session.report(Progress::Preparing(i18n::ASSETS, files, 100));
            std::thread::sleep(Duration::from_millis(20));
        }
        let kept = || self.keep.lock().unwrap().contains(&item.id);
        if kept() {
            assert!(session.launch());
            session.report(Progress::Running);
            while kept() {
                std::thread::sleep(Duration::from_millis(5));
            }
            return Err(Stop::Failed("exit 1".into()));
        }
        if self.hold_game.load(Ordering::Relaxed) {
            assert!(session.launch());
            session.report(Progress::Running);
            hold(&self.hold_game);
            return Ok(());
        }
        Err(Stop::Failed("no game".into()))
    }

    fn memory_mib(&self) -> Option<u32> {
        Some(self.pc_mib.load(Ordering::Relaxed)).filter(|pc| *pc > 0)
    }
}

impl Shell for Fake {
    fn open(&self, folder: &std::path::Path) -> anyhow::Result<()> {
        assert!(folder.is_dir());
        self.opened.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
    fn recycle(&self, folder: &std::path::Path) -> anyhow::Result<()> {
        hold(&self.hold_bin);
        if self.full.load(Ordering::Relaxed) {
            anyhow::bail!("full");
        }
        Ok(std::fs::remove_dir_all(folder)?)
    }
}

struct Hiding(LibraryStore, Arc<AtomicBool>, Arc<AtomicBool>);

impl Hiding {
    fn hides(&self, id: i64) -> bool {
        id == 2 && self.1.load(Ordering::Relaxed)
    }
}

impl Store for Hiding {
    fn load(&self, only: Option<&[i64]>) -> Result<Vec<Instance>, Stop> {
        let mut items = self.0.load(only)?;
        items.retain(|item| !self.hides(item.id));
        Ok(items)
    }
    fn create(&self, draft: &Draft, select: bool) -> Result<Instance, String> {
        self.0.create(draft, select)
    }
    fn edit(&self, target: Target, draft: &Draft) -> Result<Instance, Stop> {
        if self.hides(target.instance) {
            return Err(Stop::Failed(i18n::INSTANCE_MISSING.into()));
        }
        self.0.edit(target, draft)
    }
    fn resolve(&self, target: Target, select: bool) -> Result<Instance, Stop> {
        self.0.resolve(target, select)
    }
    fn delete(&self, target: Target) -> Result<(), Stop> {
        self.0.delete(target)
    }
    fn contents(&self, instance: i64) -> Result<Contents, Stop> {
        self.0.contents(instance)
    }
    fn open_folder(&self, instance: i64) -> Result<(), Stop> {
        self.0.open_folder(instance)
    }
    fn open_library_folder(&self) -> Result<(), String> {
        self.0.open_library_folder()
    }
    fn layout(&self) -> Result<Layout, String> {
        self.0.layout()
    }
    fn keep_layout(&self, layout: Layout) -> Result<(), String> {
        match self.2.load(Ordering::Relaxed) {
            true => Err("full".into()),
            false => self.0.keep_layout(layout),
        }
    }
    fn select(&self, instance: i64) -> Result<(), String> {
        self.0.select(instance)
    }
    fn accounts(&self) -> Result<Roster, String> {
        self.0.accounts()
    }
    fn change_accounts(&self, change: &AccountChange) -> Result<(Vec<Instance>, Roster), String> {
        let (mut items, roster) = self.0.change_accounts(change)?;
        items.retain(|item| !self.hides(item.id));
        Ok((items, roster))
    }
    fn defaults(&self) -> Result<JvmSettings, String> {
        self.0.defaults()
    }
    fn edit_defaults(&self, values: &JvmSettings) -> Result<(), String> {
        self.0.edit_defaults(values)
    }
    fn runs(&self) -> Result<Vec<Run>, String> {
        self.0.runs()
    }
    fn save_run(&self, run: &Run) -> Result<i64, String> {
        match self.2.load(Ordering::Relaxed) {
            true => Err("full".into()),
            false => self.0.save_run(run),
        }
    }
}

fn describe(app: &Launcher, cx: &gpui::App) -> String {
    let form = app.form.as_ref().map(|form| {
        let name = form.name.read(cx).value();
        let list = app.accounts.list.as_ref().unwrap();
        let account = form.account.map(|id| list.get(id).unwrap().name.clone());
        let target = form.item.as_ref().map(|item| item.id);
        let label = form.config.label();
        let (saving, stale) = (form.saving, form.stale);
        let (refused, asks) = (&form.refused, app.asks_to_leave());
        let (memory, options, jvm) = (form.own_memory, form.own_options, form.jvm.describe(cx));
        let java = form.java.describe(cx);
        let place = form.place;
        format!(
            "{place:?} {name} {account:?} {label} {target:?} {saving} {stale} {refused:?} {asks} {memory} {options} {jvm} {java}"
        )
    });
    let library = app.search.read(cx).value();
    let (discover, versions) = (app.discover.describe(cx), app.versions.describe(cx));
    let (accounts, settings) = (app.accounts.describe(cx), app.settings.describe(cx));
    let (list, tasks, all) = (app.list_view, app.monitor.open, app.monitor.expanded);
    let (asking, message) = (app.closing.is_some(), app.reason());
    let notice = app.notice.as_ref().map(|(_, text)| text);
    let (java, deletion) = (app.asks(), app.describe_deletion());
    format!(
        "{deletion} {library} {list} {form:?} | {versions} | {discover} | {accounts} | {settings} | {tasks} {all} {asking} {java} {message} {notice:?}"
    )
}

fn seen(shown: &Shown, cx: &mut AsyncApp) -> String {
    shown.1.read_with(cx, describe)
}

enum Step {
    Do(WindowAction, Done),
    /// The last failed task of this kind.
    Retry(fn(&Work) -> bool),
    /// Someone else saves the instance while its form is open here.
    Outdate,
    /// Someone else saves the defaults while a change is unsaved here.
    OutdateSettings,
    Play,
    /// Whoever runs the session plays the first instance.
    PlayHere,
    /// Hides the failures of the instances.
    Dismiss,
}

fn java(field: JavaField) -> WindowAction {
    WindowAction::SetDraft(Field::Java(field))
}

pub(super) fn temurin(version: &str) -> WindowAction {
    java(JavaField::Temurin(Some(version.into())))
}

pub(super) fn maximum(text: &str) -> WindowAction {
    WindowAction::SetSettings(JvmField::Maximum(text.into()))
}

/// One session that reaches every action, with the controls that are hidden or disabled.
fn session() -> Vec<Step> {
    use Refusal::{InvalidArea, MissingAccount, MissingProject, NotListed, Unavailable};
    use Step::*;
    use WindowAction::*;
    let ok = |action| Do(action, Ok(()));
    let no = |action| Do(action, Err(Unavailable));
    let name = |text: &str| SetDraft(Field::Name(text.into()));
    let pack = |on| SetDraft(Field::Pack(on));
    let ask = AskAccount;
    let own_memory = |own| SetDraft(Field::OwnMemory(own));
    let own_options = |own| SetDraft(Field::OwnOptions(own));
    let memory = |text: &str| SetDraft(Field::Jvm(JvmField::Maximum(text.into())));
    let options = |text: &str| SetDraft(Field::Jvm(JvmField::Options(text.into())));
    let typed = |text: &str| SetAccountName(text.into());
    let project = |id: &str| OpenProject {
        source: Source::Modrinth,
        id: id.into(),
    };
    let area = |x, width| {
        SetBounds(WindowArea {
            x,
            y: 0.,
            width,
            height: 600.,
        })
    };
    vec![
        ok(ArrangeLibrary(Layout::List)),
        no(OpenLibraryFolder),
        ok(FilterLibrary("a".into())),
        no(ReloadDraft),
        no(DiscardDraft),
        no(name("B")),
        no(OpenVersions),
        no(AnswerLeave(LeaveAnswer::Back)),
        Do(OpenDraft(Some(9)), Err(MissingProject)),
        no(OpenFolder(1)),
        no(AskDelete(1)),
        no(AnswerDelete(false)),
        ok(OpenDraft(Some(1))),
        no(OpenFolder(2)),
        ok(OpenFolder(1)),
        no(AskDelete(2)),
        ok(AskDelete(1)),
        no(AskDelete(1)),
        no(Show(View::Home)),
        ok(AnswerDelete(false)),
        no(AnswerDelete(true)),
        no(OpenVersions),
        no(pack(true)),
        no(DiscardDraft),
        ok(Show(View::Home)),
        ok(OpenDraft(Some(2))),
        ok(OpenDraft(Some(1))),
        ok(name("B")),
        no(ReloadDraft),
        no(AnswerLeave(LeaveAnswer::Save)),
        Do(OpenDraft(Some(9)), Err(MissingProject)),
        ok(Show(View::Home)),
        no(name("C")),
        no(DiscardDraft),
        no(Show(View::Home)),
        ok(AnswerLeave(LeaveAnswer::Back)),
        ok(OpenDraft(Some(2))),
        ok(AnswerLeave(LeaveAnswer::Discard)),
        ok(OpenDraft(Some(1))),
        ok(name("B")),
        ok(OpenDraft(None)),
        ok(AnswerLeave(LeaveAnswer::Back)),
        ok(Show(View::Home)),
        ok(AnswerLeave(LeaveAnswer::Save)),
        ok(OpenDraft(Some(1))),
        ok(name("Second")),
        ok(Show(View::Home)),
        // The name is taken, so the screen stays.
        ok(AnswerLeave(LeaveAnswer::Save)),
        ok(name("A")),
        ok(Show(View::Home)),
        ok(AnswerLeave(LeaveAnswer::Save)),
        ok(OpenDraft(Some(1))),
        ok(name("B")),
        Outdate,
        no(DiscardDraft),
        ok(Show(View::Home)),
        no(AnswerLeave(LeaveAnswer::Save)),
        ok(AnswerLeave(LeaveAnswer::Back)),
        ok(ReloadDraft),
        no(DiscardDraft),
        ok(name("B")),
        ok(DiscardDraft),
        ok(Show(View::Home)),
        // Each group follows the default until it has its own values.
        ok(OpenDraft(Some(1))),
        no(memory("4096")),
        no(options("-Da=1")),
        ok(own_memory(true)),
        ok(memory("4096")),
        ok(SetDraft(Field::Jvm(JvmField::Minimum("512".into())))),
        ok(own_memory(false)),
        no(DiscardDraft),
        ok(own_options(true)),
        ok(options("-Da=\"b c\"")),
        ok(own_memory(true)),
        ok(Show(View::Home)),
        ok(AnswerLeave(LeaveAnswer::Save)),
        ok(OpenDraft(Some(1))),
        ok(options("loose")),
        ok(Show(View::Home)),
        // It cannot be read, so the screen stays.
        ok(AnswerLeave(LeaveAnswer::Save)),
        ok(own_options(false)),
        ok(own_memory(false)),
        ok(SetDraft(Field::Place(Place::Igloo))),
        ok(Show(View::Home)),
        ok(AnswerLeave(LeaveAnswer::Save)),
        no(AnswerJava(JavaAnswer::Back)),
        no(java(JavaField::Automatic)),
        ok(OpenDraft(Some(1))),
        no(temurin("8")),
        ok(java(JavaField::Temurin(None))),
        Retry(|work| matches!(work, Work::LoadJava)),
        ok(java(JavaField::Temurin(None))),
        ok(Show(View::Home)),
        // No version is chosen, so the screen stays.
        ok(AnswerLeave(LeaveAnswer::Save)),
        ok(temurin(NEWER)),
        ok(java(JavaField::Automatic)),
        no(DiscardDraft),
        ok(java(JavaField::Local("java.exe".into()))),
        ok(Show(View::Home)),
        ok(AnswerLeave(LeaveAnswer::Save)),
        ok(java(JavaField::Local("C:\\broken\\java.exe".into()))),
        ok(Show(View::Home)),
        // It is not Java, so the screen stays.
        ok(AnswerLeave(LeaveAnswer::Save)),
        ok(temurin(NEWER)),
        ok(Show(View::Home)),
        ok(AnswerLeave(LeaveAnswer::Save)),
        PlayHere,
        no(Show(View::Settings)),
        no(OpenDraft(Some(1))),
        ok(AnswerJava(JavaAnswer::Back)),
        no(AnswerJava(JavaAnswer::Anyway)),
        PlayHere,
        ok(AnswerJava(JavaAnswer::Anyway)),
        // The answer was kept.
        PlayHere,
        no(AnswerJava(JavaAnswer::Anyway)),
        no(AnswerJava(JavaAnswer::Automatic)),
        ok(OpenDraft(Some(1))),
        ok(java(JavaField::Local("C:\\new\\java.exe".into()))),
        // As both sessions find it.
        ok(SetDraft(Field::Place(Place::Desert))),
        ok(Show(View::Home)),
        ok(AnswerLeave(LeaveAnswer::Save)),
        PlayHere,
        ok(AnswerJava(JavaAnswer::Automatic)),
        // It plays without a question from now on.
        PlayHere,
        no(AnswerJava(JavaAnswer::Back)),
        no(maximum("4096")),
        no(DiscardSettings),
        no(ReloadSettings),
        ok(Show(View::Settings)),
        no(DiscardSettings),
        ok(maximum("4096")),
        no(ReloadSettings),
        ok(Show(View::Settings)),
        ok(Show(View::Home)),
        no(maximum("1")),
        no(DiscardSettings),
        ok(AnswerLeave(LeaveAnswer::Back)),
        ok(DiscardSettings),
        ok(maximum("100")),
        ok(Show(View::Home)),
        ok(AnswerLeave(LeaveAnswer::Save)),
        ok(maximum("4096")),
        ok(SetSettings(JvmField::Minimum("1024".into()))),
        ok(SetSettings(JvmField::Options("-Da=1".into()))),
        ok(Show(View::Home)),
        ok(AnswerLeave(LeaveAnswer::Save)),
        ok(Show(View::Settings)),
        ok(maximum("5000")),
        OutdateSettings,
        no(DiscardSettings),
        ok(Show(View::Home)),
        no(AnswerLeave(LeaveAnswer::Save)),
        ok(AnswerLeave(LeaveAnswer::Back)),
        ok(ReloadSettings),
        no(DiscardSettings),
        ok(maximum("2048")),
        ok(OpenDraft(Some(1))),
        ok(AnswerLeave(LeaveAnswer::Save)),
        ok(Show(View::Home)),
        // B follows the default, which is the first account.
        no(ask(AccountQuestion::Rename(2))),
        no(typed("X")),
        no(AnswerAccount(false)),
        ok(Show(View::Accounts)),
        ok(typed("New")),
        ok(typed("")),
        no(ask(AccountQuestion::SetDefault(1))),
        no(ask(AccountQuestion::Remove(1))),
        Do(ask(AccountQuestion::Remove(9)), Err(MissingAccount)),
        ok(ask(AccountQuestion::Rename(2))),
        no(AnswerAccount(true)),
        no(Show(View::Home)),
        no(ask(AccountQuestion::Rename(1))),
        ok(typed("a b")),
        ok(AnswerAccount(true)),
        ok(typed("First")),
        ok(AnswerAccount(true)),
        ok(typed("Renamed")),
        ok(AnswerAccount(true)),
        ok(ask(AccountQuestion::Rename(2))),
        ok(typed("Second")),
        ok(AnswerAccount(true)),
        ok(ask(AccountQuestion::Remove(2))),
        no(typed("X")),
        ok(AnswerAccount(false)),
        ok(ask(AccountQuestion::SetDefault(2))),
        ok(AnswerAccount(true)),
        ok(ask(AccountQuestion::SetDefault(1))),
        ok(AnswerAccount(true)),
        ok(Show(View::Home)),
        // Another screen keeps the draft. The library leaves it, with the version list too.
        ok(OpenDraft(None)),
        ok(name("Kept")),
        ok(Show(View::Settings)),
        ok(Show(View::Home)),
        ok(name("Kept too")),
        ok(OpenVersions),
        ok(Show(View::Home)),
        no(CloseVersions),
        no(name("Gone")),
        ok(OpenDraft(None)),
        no(own_memory(true)),
        no(memory("4096")),
        no(SetDraft(Field::Place(Place::Lake))),
        Do(SetDraft(Field::Account(Some(9))), Err(MissingAccount)),
        ok(SetDraft(Field::Account(Some(2)))),
        ok(SetDraft(Field::Account(None))),
        ok(pack(true)),
        no(OpenVersions),
        ok(pack(false)),
        no(FilterVersions(VersionFilter::Kind(None))),
        no(PageVersions(Turn::Next)),
        no(LoadVersions),
        no(CloseVersions),
        no(ChooseVersion("1.20".into())),
        ok(OpenVersions),
        no(PageVersions(Turn::Previous)),
        ok(PageVersions(Turn::Next)),
        no(PageVersions(Turn::Next)),
        ok(PageVersions(Turn::Previous)),
        ok(FilterVersions(VersionFilter::Kind(None))),
        ok(FilterVersions(VersionFilter::Text("1.2".into()))),
        ok(LoadVersions),
        ok(ChooseVersion("bad".into())),
        Retry(|work| matches!(work, Work::CheckVersion(_))),
        ok(CloseVersions),
        ok(OpenVersions),
        ok(ChooseVersion("1.20".into())),
        ok(DiscardDraft),
        no(SearchCatalog("way".into())),
        no(FilterCatalog(CatalogFilter::Downloads(true))),
        no(PageCatalog(Turn::Next)),
        no(project("a")),
        ok(Show(View::Discover)),
        no(RetrySource(Source::Modrinth)),
        ok(RetrySource(Source::CurseForge)),
        no(PageCatalog(Turn::Previous)),
        ok(PageCatalog(Turn::Next)),
        ok(PageCatalog(Turn::Previous)),
        ok(SearchCatalog("way".into())),
        ok(FilterCatalog(CatalogFilter::Source(Some(Source::Modrinth)))),
        ok(FilterCatalog(CatalogFilter::Version(None))),
        no(FilterCatalog(CatalogFilter::Version(Some("9".into())))),
        ok(FilterCatalog(CatalogFilter::Loader(Some(Loader::Fabric)))),
        ok(FilterCatalog(CatalogFilter::Category(Some(
            Category::Magic,
        )))),
        ok(FilterCatalog(CatalogFilter::Downloads(true))),
        ok(project("a")),
        Do(project("b"), Err(NotListed)),
        ok(FilterCatalog(CatalogFilter::Source(None))),
        Retry(|work| matches!(work, Work::Search { .. })),
        ok(ShowTasks(true)),
        ok(ExpandTasks(true)),
        ok(ClearTasks(None)),
        no(ClearTasks(None)),
        ok(ExpandTasks(false)),
        ok(CloseNotice),
        ok(Show(View::Home)),
        ok(ShowTasks(false)),
        Play,
        Retry(|work| matches!(work, Work::Prepare { .. })),
        Dismiss,
        Do(area(0., 100.), Err(InvalidArea)),
        Do(area(f32::NAN, 700.), Err(InvalidArea)),
        Do(area(-1e6, 700.), Err(InvalidArea)),
    ]
}

pub(super) async fn pause(cx: &mut AsyncApp) {
    // The window shows changes up to 100 ms late.
    cx.background_executor()
        .timer(Duration::from_millis(130))
        .await;
}

/// `None` uses the controls of the window.
pub(super) async fn run(
    shown: &Shown,
    client: Option<&Client>,
    action: WindowAction,
    cx: &mut AsyncApp,
) -> Done {
    let plays = action == WindowAction::AnswerJava(JavaAnswer::Anyway);
    let done = match client {
        Some(client) => client.act(action).await,
        None => {
            let mut done = Ok(());
            act(shown, cx, |app, window, cx| {
                let order = app.client.order(action);
                done = order.run(|by, action| app.perform(by, action, window, cx));
            });
            done
        }
    };
    pause(cx).await;
    while shown.1.read_with(cx, saving) {
        pause(cx).await;
    }
    if plays && done.is_ok() {
        ended(shown, cx).await;
    }
    done
}

fn saving(app: &Launcher, _: &gpui::App) -> bool {
    app.accounts.saving
        || app.settings.saving
        || app.deleting.as_ref().is_some_and(|asked| asked.saving)
        || app.form.as_ref().is_some_and(|form| form.saving)
}

async fn play_session(
    shown: &Shown,
    client: Option<&Client>,
    owner: &Client,
    cx: &mut AsyncApp,
) -> Vec<String> {
    // The same start for both clients.
    act(shown, cx, |app, window, cx| {
        *app = Launcher::new(app.coordinator.clone(), app.client.plays(), window, cx);
        // Another window shows the last failures again.
        app.monitor.cleared = app.plays.iter().map(|play| play.task).collect();
        app.browse = |url, cx| cx.set_global(Opened(url.into()));
        cx.set_global(Opened::default());
    });
    pause(cx).await;
    let mut log = vec![];
    for step in session() {
        let entry = match step {
            Step::Do(action, expected) => {
                let entry = action.id().to_string();
                let label = format!("{action:?}");
                let saves = action == WindowAction::AnswerLeave(LeaveAnswer::Save);
                assert_eq!(run(shown, client, action, cx).await, expected, "{label}");
                if saves && expected.is_ok() {
                    let edits = |t: &launcher_core::tasks::Task| {
                        matches!(t.work, Work::EditInstance(1) | Work::EditSettings)
                    };
                    let edit = owner.tasks().into_iter().rfind(edits).unwrap();
                    assert_eq!(edit.caller, client.map_or("window", |_| "test"));
                }
                entry
            }
            Step::Retry(of) => {
                let failed = |t: &launcher_core::tasks::Task| matches!(t.state, State::Failed(_));
                let tasks = owner.tasks();
                let task = tasks.iter().rev().find(|t| failed(t) && of(&t.work));
                let task = task.unwrap().clone();
                let action = WindowAction::RetryTask(task.id);
                let done = run(shown, client, action, cx).await;
                assert_eq!(done, Ok(()), "{:?} {}", task.work, seen(shown, cx));
                let new = owner.tasks().into_iter().rev().find(|t| of(&t.work));
                let new = new.filter(|new| new.id.get() > task.id.get());
                // The work belongs to whoever asked for it.
                let caller = client.map_or("window", |_| "test");
                assert_eq!(new.unwrap().caller, caller, "{:?}", task.work);
                "task.retry".into()
            }
            Step::Dismiss => {
                ended(shown, cx).await;
                let failed = shown.1.read_with(cx, |app, _| {
                    let failed = app.entries().into_iter();
                    let failed = failed.filter(|e| e.lane == monitor::Lane::Failed);
                    failed.map(|entry| entry.id).collect::<Vec<_>>()
                });
                assert!(!failed.is_empty());
                for id in failed {
                    let action = WindowAction::ClearTasks(Some(id));
                    assert_eq!(run(shown, client, action, cx).await, Ok(()));
                }
                "tasks.clear".into()
            }
            Step::Outdate => {
                let item = named(owner, 1);
                let account = if item.account == Some(1) { 3 } else { 1 };
                let draft = Draft {
                    name: item.name.clone(),
                    account: Some(account),
                    place: None,
                    config: item.config.clone(),
                };
                let edit = owner.edit_instance(item.target(), draft).unwrap();
                edit.reply.await.unwrap();
                act(shown, cx, |app, window, cx| app.save(window, cx));
                pause(cx).await;
                shown.1.read_with(cx, |app, _| {
                    assert!(app.form.as_ref().unwrap().stale);
                });
                "outdated".into()
            }
            Step::OutdateSettings => {
                let values = JvmSettings {
                    memory: Memory {
                        min_mib: None,
                        max_mib: 3000,
                    },
                    options: vec![],
                };
                let seen = owner.settings().unwrap().revision;
                let edit = owner.edit_settings(values, seen).unwrap();
                edit.reply.await.unwrap();
                act(shown, cx, |app, window, cx| {
                    let client = app.client.clone();
                    app.save_settings(&client, window, cx).unwrap();
                });
                pause(cx).await;
                assert!(shown.1.read_with(cx, |app, _| app.settings.stale));
                "outdated".into()
            }
            Step::Play => {
                act(shown, cx, |app, _, cx| {
                    let (client, item) = (app.client.clone(), app.items[0].clone());
                    app.start(&client, &item, cx).unwrap();
                });
                pause(cx).await;
                "play".into()
            }
            Step::PlayHere => {
                play_as(shown, client, 1, cx).await;
                "play".into()
            }
        };
        let opened = cx.update(|cx| cx.global::<Opened>().0.clone());
        let state = seen(shown, cx).replace("Other", "First");
        log.push(format!("{entry}: {state} {opened}"));
        // It leaves by the clock, which may fall in another step of the other session.
        act(shown, cx, |app, _, _| app.notice = None);
    }
    log
}

pub(super) async fn play_as(shown: &Shown, client: Option<&Client>, id: i64, cx: &mut AsyncApp) {
    let by = client.cloned();
    act(shown, cx, move |app, _, cx| {
        let by = by.unwrap_or_else(|| app.client.clone());
        let item = app.item(id).unwrap();
        app.start(&by, &item, cx).unwrap();
    });
    ended(shown, cx).await;
}

pub(super) async fn ended(shown: &Shown, cx: &mut AsyncApp) {
    pause(cx).await;
    while shown.1.read_with(cx, |app, _| app.job().is_some()) {
        pause(cx).await;
    }
}

pub(super) fn named(owner: &Client, id: i64) -> Instance {
    let mut items = owner.library().unwrap().into_iter();
    items.find(|item| item.id == id).unwrap()
}

async fn edit(owner: &Client, id: i64, name: &str) {
    let item = named(owner, id);
    let draft = Draft {
        name: name.into(),
        account: item.account,
        place: None,
        config: item.config.clone(),
    };
    let edit = owner.edit_instance(item.target(), draft).unwrap();
    edit.reply.await.unwrap();
}

pub(super) fn click(shown: &Shown, x: f32, y: f32, cx: &mut AsyncApp) {
    let position = gpui::point(px(x), px(y));
    let button = gpui::MouseButton::Left;
    let down = gpui::MouseDownEvent {
        position,
        button,
        click_count: 1,
        ..Default::default()
    };
    let up = gpui::MouseUpEvent {
        position,
        button,
        click_count: 1,
        ..Default::default()
    };
    let send = |_, window: &mut Window, cx: &mut gpui::App| {
        window.dispatch_event(gpui::PlatformInput::MouseDown(down), cx);
        window.dispatch_event(gpui::PlatformInput::MouseUp(up), cx);
    };
    shown.0.update(cx, send).unwrap();
}

/// The mouse and the keyboard on the top panel and the cards of a 1060×700 window.
async fn cards(shown: &Shown, fake: &Fake, cx: &mut AsyncApp) {
    use WindowAction::*;
    for action in [
        Show(View::Home),
        ArrangeLibrary(Layout::Grid),
        FilterLibrary(String::new()),
    ] {
        assert_eq!(run(shown, None, action, cx).await, Ok(()));
    }
    act(shown, cx, |app, _, _| app.shelf.rewind());
    settle(shown.0, cx).await;
    let open = |cx: &mut AsyncApp| {
        shown.1.read_with(cx, |app, _| {
            let form = app.form.as_ref();
            form.map(|form| form.item.as_ref().unwrap().id)
        })
    };
    let ids = shown.1.read_with(cx, |app, _| {
        app.items.iter().map(|item| item.id).collect::<Vec<_>>()
    });
    let play = (140., 317.);
    for (x, y, id) in [(700., 100., ids[0]), (100., 600., ids[1])] {
        click(shown, x, y, cx);
        assert_eq!(open(cx), Some(id));
        assert_eq!(run(shown, None, Show(View::Home), cx).await, Ok(()));
        settle(shown.0, cx).await;
    }
    // Play starts the game and does not open the screen, also while it is off.
    fake.hold_game.store(true, Ordering::Relaxed);
    click(shown, play.0, play.1, cx);
    pause(cx).await;
    assert!(shown.1.read_with(cx, |app, _| app.in_use(ids[0])));
    settle(shown.0, cx).await;
    click(shown, play.0, play.1, cx);
    assert_eq!(open(cx), None);
    fake.hold_game.store(false, Ordering::Relaxed);
    pause(cx).await;

    // Tab reaches the top panel after the header, then its Play and the cards.
    act(shown, cx, |app, window, cx| app.focus.focus(window, cx));
    settle(shown.0, cx).await;
    for _ in 0..7 {
        press(shown.0, "tab", cx).await;
    }
    enter(shown, cx);
    assert_eq!(open(cx), Some(ids[0]));
    assert_eq!(run(shown, None, Show(View::Home), cx).await, Ok(()));
    act(shown, cx, |app, window, cx| app.focus.focus(window, cx));
    settle(shown.0, cx).await;
    for _ in 0..9 {
        press(shown.0, "tab", cx).await;
    }
    enter(shown, cx);
    assert_eq!(open(cx), Some(ids[1]));
    assert_eq!(run(shown, None, Show(View::Home), cx).await, Ok(()));
}

pub(super) fn enter(shown: &Shown, cx: &mut AsyncApp) {
    let send = |_, window: &mut Window, cx: &mut gpui::App| {
        let keystroke = Keystroke::parse("enter").unwrap();
        window.dispatch_keystroke(keystroke.clone(), cx);
        let up = gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke });
        window.dispatch_event(up, cx);
    };
    shown.0.update(cx, send).unwrap();
}

/// The instance screen: who owns a change, the instance in use, changed and missing ones.
async fn screens(shown: &Shown, fake: &Fake, clients: [&Client; 2], cx: &mut AsyncApp) {
    use WindowAction::*;
    let [client, other] = clients;
    let owner = shown.1.read_with(cx, |app, _| app.client.clone());
    let name = |text: &str| SetDraft(Field::Name(text.into()));
    let answer = AnswerLeave;
    let in_use = Err(Refusal::FormInUse);
    let active = |cx: &mut AsyncApp| shown.1.read_with(cx, |app, _| app.items[0].id);
    let typed = |cx: &mut AsyncApp| {
        shown.1.read_with(cx, |app, cx| {
            let form = app.form.as_ref();
            form.map(|form| form.name.read(cx).value().to_string())
        })
    };
    let go = async |by: Option<&Client>, action: WindowAction, cx: &mut AsyncApp| {
        let label = format!("{action:?}");
        assert_eq!(run(shown, by, action, cx).await, Ok(()), "{label}");
    };

    // Opening and saving the second instance keeps the first one active.
    assert_eq!(active(cx), 1);
    go(None, OpenDraft(Some(2)), cx).await;
    go(None, name("Two"), cx).await;
    act(shown, cx, |app, window, cx| {
        let item = app.form.as_ref().unwrap().item.clone().unwrap();
        let client = app.client.clone();
        let played = app.start(&client, &item, cx);
        assert_eq!(played, Err(Refusal::Unavailable));
        app.save(window, cx);
    });
    pause(cx).await;
    assert_eq!((active(cx), named(&owner, 2).name), (1, "Two".into()));
    assert_eq!(typed(cx).unwrap(), "Two");

    // Play reaches the instance on screen, which cannot change meanwhile.
    fake.hold_game.store(true, Ordering::Relaxed);
    act(shown, cx, |app, _, cx| {
        let item = app.form.as_ref().unwrap().item.clone().unwrap();
        app.start(&app.client.clone(), &item, cx).unwrap();
    });
    pause(cx).await;
    assert_eq!(active(cx), 2);
    let running = |cx: &mut AsyncApp| {
        shown.1.read_with(cx, |app, _| {
            assert!(app.running() && app.in_use(2));
            assert_eq!(app.counts(), "1 in game");
        })
    };
    running(cx);
    let two = named(&owner, 2);
    for by in [None, Some(client)] {
        let set = run(shown, by, name("X"), cx).await;
        assert_eq!(set, Err(Refusal::InUse));
        let draft = Draft {
            name: "X".into(),
            account: two.account,
            place: None,
            config: two.config.clone(),
        };
        let direct = by.unwrap_or(&owner).edit_instance(two.target(), draft);
        assert_eq!(direct.err(), Some(Refusal::InUse));
        go(by, OpenDraft(None), cx).await;
        go(by, OpenDraft(Some(1)), cx).await;
        go(by, name("One"), cx).await;
        go(by, OpenDraft(Some(2)), cx).await;
        go(by, answer(LeaveAnswer::Save), cx).await;
        assert_eq!(named(&owner, 1).name, "One");
        assert_eq!(typed(cx).unwrap(), "Two");
        edit(&owner, 1, "A").await;
        running(cx);
    }
    fake.hold_game.store(false, Ordering::Relaxed);
    pause(cx).await;

    // A change made elsewhere shows while nothing is typed.
    go(None, OpenDraft(Some(1)), cx).await;
    edit(&owner, 1, "Theirs").await;
    pause(cx).await;
    assert_eq!(typed(cx).unwrap(), "Theirs");
    edit(&owner, 1, "A").await;

    // An untouched screen belongs to nobody. A change belongs to whoever made it.
    go(Some(client), Show(View::Home), cx).await;
    go(Some(client), OpenDraft(Some(1)), cx).await;
    type_in(shown, "x", cx).await;
    let refused = async |by: &Client, cx: &mut AsyncApp| {
        let before = seen(shown, cx);
        for action in [
            name("Y"),
            DiscardDraft,
            Show(View::Home),
            OpenDraft(Some(2)),
            OpenDraft(None),
            CloseWindow,
        ] {
            let label = format!("{action:?}");
            assert_eq!(run(shown, Some(by), action, cx).await, in_use, "{label}");
            assert_eq!(seen(shown, cx), before, "{label}");
        }
    };
    refused(client, cx).await;
    go(None, Show(View::Home), cx).await;
    for reply in [LeaveAnswer::Save, LeaveAnswer::Discard, LeaveAnswer::Back] {
        let done = run(shown, Some(client), answer(reply), cx).await;
        assert_eq!(done, in_use);
    }
    press(shown.0, "escape", cx).await;
    assert!(!shown.1.read_with(cx, |app, _| app.asks_to_leave()));
    go(None, DiscardDraft, cx).await;
    go(Some(client), name("Mine"), cx).await;
    refused(other, cx).await;
    go(Some(client), CloseWindow, cx).await;
    assert!(shown.1.read_with(cx, |app, _| app.asks_to_leave()));
    go(None, answer(LeaveAnswer::Back), cx).await;
    go(Some(client), DiscardDraft, cx).await;

    // The second instance disappears.
    let hide = async |hidden: bool, cx: &mut AsyncApp| {
        fake.hide.store(hidden, Ordering::Relaxed);
        owner.load_library().unwrap().reply.await.unwrap();
        pause(cx).await;
    };
    let missing = |cx: &mut AsyncApp| {
        shown.1.read_with(cx, |app, _| {
            assert!(app.form.is_none());
            assert_eq!(app.reason(), i18n::INSTANCE_MISSING);
        })
    };
    go(None, OpenDraft(Some(2)), cx).await;
    hide(true, cx).await;
    missing(cx);
    let open = run(shown, None, OpenDraft(Some(2)), cx).await;
    assert_eq!(open, Err(Refusal::MissingProject));
    hide(false, cx).await;
    go(None, OpenDraft(Some(2)), cx).await;
    go(None, name("Kept"), cx).await;
    hide(true, cx).await;
    act(shown, cx, |app, window, cx| app.save(window, cx));
    pause(cx).await;
    shown.1.read_with(cx, |app, _| {
        let refused = app.form.as_ref().unwrap().refused.as_deref();
        assert_eq!(refused, Some(i18n::INSTANCE_MISSING));
    });
    assert_eq!(typed(cx).unwrap(), "Kept");
    go(None, DiscardDraft, cx).await;
    missing(cx);
    hide(false, cx).await;
}

#[derive(Default)]
struct Opened(String);

impl gpui::Global for Opened {}

async fn type_in(shown: &Shown, key: &'static str, cx: &mut AsyncApp) {
    act(shown, cx, |app, window, cx| {
        let name = app.form.as_ref().unwrap().name.clone();
        name.update(cx, |input, cx| input.focus(window, cx));
    });
    settle(shown.0, cx).await;
    press(shown.0, key, cx).await;
}

/// Who owns a question, what is confirmed, and the accounts of the open game.
async fn accounts(shown: &Shown, fake: &Fake, clients: [&Client; 2], cx: &mut AsyncApp) {
    use AccountQuestion::*;
    use WindowAction::*;
    let [client, other] = clients;
    let owner = shown.1.read_with(cx, |app, _| app.client.clone());
    let list = || owner.accounts().unwrap();
    let typed = |text: &str| SetAccountName(text.into());
    let in_use = Err(Refusal::FormInUse);
    let asking = |cx: &mut AsyncApp| shown.1.read_with(cx, |app, _| app.accounts.asking());
    let go = async |by: Option<&Client>, action: WindowAction, cx: &mut AsyncApp| {
        let label = format!("{action:?}");
        assert_eq!(run(shown, by, action, cx).await, Ok(()), "{label}");
    };
    let change = async |change, seen: &Accounts| {
        let pending = client.change_account(change, seen.revision).unwrap();
        pending.reply.await
    };

    // What the user types or asks stays with the user, who can answer for anyone.
    go(None, Show(View::Accounts), cx).await;
    go(None, typed("Mine"), cx).await;
    for action in [typed("Theirs"), typed(""), CloseWindow] {
        assert_eq!(run(shown, Some(client), action, cx).await, in_use);
    }
    go(None, typed(""), cx).await;
    go(None, AskAccount(Rename(3)), cx).await;
    for action in [typed("Theirs"), AnswerAccount(true), AnswerAccount(false)] {
        assert_eq!(run(shown, Some(client), action, cx).await, in_use);
    }
    settle(shown.0, cx).await;
    press(shown.0, "escape", cx).await;
    assert!(!asking(cx));
    go(Some(client), AskAccount(Remove(3)), cx).await;
    let answer = run(shown, Some(other), AnswerAccount(true), cx).await;
    assert_eq!(answer, in_use);
    go(None, AnswerAccount(false), cx).await;

    // The accounts changed behind the question, so it asks again with the new list.
    go(None, AskAccount(Rename(2)), cx).await;
    let old = list();
    change(AccountChange::Rename(3, "Third".into()), &old)
        .await
        .unwrap();
    let stale = change(AccountChange::Rename(2, "X".into()), &old).await;
    assert_eq!(stale, Err(Stop::Failed(i18n::STALE_ACCOUNTS.into())));
    go(None, typed("Changed"), cx).await;
    go(None, AnswerAccount(true), cx).await;
    assert!(asking(cx) && seen(shown, cx).contains(i18n::STALE_ACCOUNTS));
    assert_eq!(list().get(2).unwrap().name, "Second");
    go(None, AnswerAccount(true), cx).await;
    assert!(!asking(cx));
    assert_eq!(list().get(2).unwrap().name, "Changed");

    // The menu of the screen, with the keyboard: the second account comes after the default.
    go(None, Show(View::Home), cx).await;
    go(None, OpenDraft(Some(1)), cx).await;
    let menu = async |skip: usize, cx: &mut AsyncApp| {
        act(shown, cx, |app, window, cx| app.focus.focus(window, cx));
        settle(shown.0, cx).await;
        let mut found = 0;
        for _ in 0..24 {
            press(shown.0, "tab", cx).await;
            found += usize::from(focus_in(shown.0, "Popover", cx));
            if found > skip {
                break;
            }
        }
        press(shown.0, "space", cx).await;
        assert!(focus_in(shown.0, "PopupMenu", cx), "no account menu");
    };
    // The one of the header comes first, and asks the same question as the accounts screen.
    menu(0, cx).await;
    for key in ["down", "down", "enter"] {
        press(shown.0, key, cx).await;
    }
    assert!(asking(cx) && seen(shown, cx).contains("SetDefault(2)"));
    go(None, AnswerAccount(false), cx).await;
    assert!(!asking(cx));
    menu(1, cx).await;
    for _ in 0..3 {
        press(shown.0, "down", cx).await;
    }
    press(shown.0, "enter", cx).await;
    shown.1.read_with(cx, |app, cx| {
        let form = app.form.as_ref().unwrap();
        assert_eq!((form.account, form.changed(cx)), (Some(2), true));
    });
    // An unsaved change is asked about before the accounts open.
    go(None, Show(View::Accounts), cx).await;
    assert!(shown.1.read_with(cx, |app, _| app.asks_to_leave()));
    go(None, AnswerLeave(LeaveAnswer::Discard), cx).await;
    assert!(shown.1.read_with(cx, |app, _| app.accounts.open));

    // Removing the account that A keeps makes it follow the default.
    let item = named(&owner, 1);
    let draft = Draft {
        name: item.name.clone(),
        account: Some(3),
        place: None,
        config: item.config.clone(),
    };
    let edit = owner.edit_instance(item.target(), draft).unwrap();
    edit.reply.await.unwrap();
    pause(cx).await;
    go(None, AskAccount(Remove(3)), cx).await;
    go(None, AnswerAccount(true), cx).await;
    let item = named(&owner, 1);
    assert_eq!((item.account, item.player.as_str()), (None, "First"));
    assert!(list().get(3).is_none());

    // Nothing may change the player of the open game.
    fake.hold_game.store(true, Ordering::Relaxed);
    act(shown, cx, |app, _, cx| {
        app.start(&app.client.clone(), &item, cx).unwrap();
    });
    pause(cx).await;
    for about in [Rename(1), SetDefault(2)] {
        let asked = run(shown, None, AskAccount(about), cx).await;
        assert_eq!(asked, Err(Refusal::AccountInUse));
    }
    let direct = client.change_account(AccountChange::SetDefault(2), list().revision);
    assert_eq!(direct.err(), Some(Refusal::AccountInUse));
    go(None, AskAccount(Rename(2)), cx).await;
    go(None, typed("Second"), cx).await;
    go(None, AnswerAccount(true), cx).await;
    assert_eq!(list().get(2).unwrap().name, "Second");
    fake.hold_game.store(false, Ordering::Relaxed);
    pause(cx).await;
    go(None, Show(View::Home), cx).await;
}

/// The defaults: who owns a change, a change made elsewhere and one during a game.
async fn settings(shown: &Shown, fake: &Fake, clients: [&Client; 2], cx: &mut AsyncApp) {
    use WindowAction::*;
    let [client, other] = clients;
    let owner = shown.1.read_with(cx, |app, _| app.client.clone());
    let in_use = Err(Refusal::FormInUse);
    let fields = |cx: &mut AsyncApp| {
        shown
            .1
            .read_with(cx, |app, cx| app.settings.fields.describe(cx))
    };
    let asks = |cx: &mut AsyncApp| shown.1.read_with(cx, |app, _| app.asks_to_leave());
    let go = async |by: Option<&Client>, action: WindowAction, cx: &mut AsyncApp| {
        let label = format!("{action:?}");
        assert_eq!(run(shown, by, action, cx).await, Ok(()), "{label}");
    };
    let elsewhere = async |max_mib| {
        let mut values = owner.settings().unwrap().values;
        values.memory.max_mib = max_mib;
        let seen = owner.settings().unwrap().revision;
        let pending = client.edit_settings(values, seen).unwrap();
        pending.reply.await.unwrap();
    };
    let refused = async |by: &Client, cx: &mut AsyncApp| {
        let before = seen(shown, cx);
        for action in [
            maximum("1"),
            DiscardSettings,
            Show(View::Home),
            OpenDraft(Some(1)),
            CloseWindow,
        ] {
            let label = format!("{action:?}");
            assert_eq!(run(shown, Some(by), action, cx).await, in_use, "{label}");
            assert_eq!(seen(shown, cx), before, "{label}");
        }
    };

    // A change made elsewhere shows while nothing is typed.
    go(Some(client), Show(View::Settings), cx).await;
    elsewhere(3000).await;
    pause(cx).await;
    assert_eq!(fields(cx), "/3000/");

    // What the user types belongs to the user.
    act(shown, cx, |app, window, cx| {
        app.settings.fields.focus_maximum(window, cx)
    });
    settle(shown.0, cx).await;
    press(shown.0, "end", cx).await;
    press(shown.0, "1", cx).await;
    assert_eq!(fields(cx), "/30001/");
    refused(client, cx).await;
    go(None, Show(View::Home), cx).await;
    for reply in [LeaveAnswer::Save, LeaveAnswer::Discard, LeaveAnswer::Back] {
        let done = run(shown, Some(client), AnswerLeave(reply), cx).await;
        assert_eq!(done, in_use);
    }
    press(shown.0, "escape", cx).await;
    assert!(!asks(cx));
    go(None, DiscardSettings, cx).await;
    go(Some(client), maximum("4000"), cx).await;
    refused(other, cx).await;
    go(Some(client), CloseWindow, cx).await;
    assert!(asks(cx));
    go(None, AnswerLeave(LeaveAnswer::Back), cx).await;
    go(Some(client), DiscardSettings, cx).await;
    go(None, Show(View::Home), cx).await;

    // The version list opens over Settings, so it asks too.
    go(None, OpenDraft(None), cx).await;
    go(None, Show(View::Settings), cx).await;
    go(None, maximum("4000"), cx).await;
    go(None, OpenVersions, cx).await;
    assert!(asks(cx));
    go(None, AnswerLeave(LeaveAnswer::Discard), cx).await;
    let versions = |app: &Launcher, _: &gpui::App| app.versions.open && !app.settings.open;
    assert!(shown.1.read_with(cx, versions));
    go(None, DiscardDraft, cx).await;

    // The defaults may change during a game. The instance in use may not.
    fake.hold_game.store(true, Ordering::Relaxed);
    act(shown, cx, |app, _, cx| {
        let item = app.items[0].clone();
        app.start(&app.client.clone(), &item, cx).unwrap();
    });
    pause(cx).await;
    let playing = shown
        .1
        .read_with(cx, |app, _| app.active().next_back().unwrap().instance);
    go(None, OpenDraft(Some(playing)), cx).await;
    let own = SetDraft(Field::OwnMemory(true));
    let set = run(shown, Some(client), own, cx).await;
    assert_eq!(set, Err(Refusal::InUse));
    go(Some(client), Show(View::Settings), cx).await;
    go(Some(client), maximum("2048"), cx).await;
    go(Some(client), Show(View::Home), cx).await;
    go(Some(client), AnswerLeave(LeaveAnswer::Save), cx).await;
    let values = owner.settings().unwrap().values;
    assert_eq!(values, JvmSettings::default());
    fake.hold_game.store(false, Ordering::Relaxed);
    pause(cx).await;
}

/// The question about another Java: who may answer it, and for how long the answer counts.
async fn questions(shown: &Shown, shared: &Coordinator, clients: [&Client; 2], cx: &mut AsyncApp) {
    use WindowAction::*;
    let [client, other] = clients;
    let owner = shown.1.read_with(cx, |app, _| app.client.clone());
    let choose = async |java| {
        let item = named(&owner, 2);
        let mut draft = Draft {
            name: item.name.clone(),
            account: item.account,
            place: None,
            config: item.config.clone(),
        };
        draft.config.overrides.java = java;
        let edit = owner.edit_instance(item.target(), draft).unwrap();
        edit.reply.await.unwrap();
    };
    let accepted = || named(&owner, 2).config.overrides.java_accepted;
    let asks = |cx: &mut AsyncApp| shown.1.read_with(cx, |app, _| app.asks());
    assert_eq!(run(shown, None, Show(View::Home), cx).await, Ok(()));
    let newer = || {
        Some(Java::Distribution {
            name: TEMURIN.into(),
            version: NEWER.into(),
        })
    };
    choose(newer()).await;
    pause(cx).await;

    // The question of the user belongs to the user. Escape cancels it.
    play_as(shown, None, 2, cx).await;
    assert!(asks(cx));
    for answer in [JavaAnswer::Back, JavaAnswer::Automatic, JavaAnswer::Anyway] {
        let done = run(shown, Some(client), AnswerJava(answer), cx).await;
        assert_eq!(done, Err(Refusal::FormInUse));
    }
    settle(shown.0, cx).await;
    press(shown.0, "escape", cx).await;
    assert!(!asks(cx) && accepted().is_none());

    // The user may answer for a client. Another client may not.
    play_as(shown, Some(client), 2, cx).await;
    let done = run(shown, Some(other), AnswerJava(JavaAnswer::Back), cx).await;
    assert_eq!(done, Err(Refusal::FormInUse));
    assert_eq!(
        run(shown, None, AnswerJava(JavaAnswer::Back), cx).await,
        Ok(())
    );

    // A Play from outside the window only leaves the reason here.
    client.play(named(&owner, 2).target(), |_| {}).unwrap();
    pause(cx).await;
    let message = shown.1.read_with(cx, |app, _| app.reason());
    assert_eq!((asks(cx), message), (false, ASKED.message()));

    // Without the permission for Java, the answer counts for one Play.
    let player = Grants {
        java: false,
        ..Grants::owner()
    };
    let player = shared.client("player", player);
    let failed = |cx: &mut AsyncApp| {
        let message = shown.1.read_with(cx, |app, _| app.reason());
        assert_eq!((asks(cx), message), (false, "no game".into()));
    };
    for _ in 0..2 {
        play_as(shown, Some(&player), 2, cx).await;
        assert_eq!(
            run(shown, Some(&player), AnswerJava(JavaAnswer::Anyway), cx).await,
            Ok(())
        );
        pause(cx).await;
        failed(cx);
        assert_eq!(accepted(), None);
    }

    // Going back to the automatic Java changes the instance, so it needs more than Play.
    let automatic = AnswerJava(JavaAnswer::Automatic);
    let reader = Grants {
        edit: false,
        ..Grants::owner()
    };
    let reader = shared.client("reader", reader);
    for by in [&player, &reader] {
        play_as(shown, Some(by), 2, cx).await;
        let done = run(shown, Some(by), automatic.clone(), cx).await;
        assert_eq!(done, Err(Refusal::Denied));
        // The other answers are still there.
        assert!(asks(cx));
        let back = AnswerJava(JavaAnswer::Back);
        assert_eq!(run(shown, Some(by), back, cx).await, Ok(()));
    }
    let own = || named(&owner, 2).config.overrides.java;
    // The Java changed while the question was open, so nothing plays.
    play_as(shown, Some(client), 2, cx).await;
    let local = Java::Local("C:\\other\\java.exe".into());
    choose(Some(local.clone())).await;
    let plays = owner.plays().len();
    let done = run(shown, Some(client), automatic.clone(), cx).await;
    pause(cx).await;
    let message = shown.1.read_with(cx, |app, _| app.reason());
    assert_eq!((done, message), (Ok(()), i18n::STALE_INSTANCE.into()));
    assert_eq!((own(), owner.plays().len()), (Some(local), plays));
    // It keeps the automatic Java, also when the preparation fails.
    play_as(shown, Some(client), 2, cx).await;
    assert_eq!(run(shown, Some(client), automatic, cx).await, Ok(()));
    pause(cx).await;
    failed(cx);
    assert_eq!(own(), None);
    choose(newer()).await;
    pause(cx).await;

    play_as(shown, None, 2, cx).await;
    assert_eq!(
        run(shown, None, AnswerJava(JavaAnswer::Anyway), cx).await,
        Ok(())
    );
    assert_eq!(accepted(), Some(ASKED));
    play_as(shown, Some(&player), 2, cx).await;
    failed(cx);
    choose(None).await;
    pause(cx).await;
}

/// The form that opens by itself is free until the user changes it.
/// Several instances at once: the bar, the questions and what each one leaves alone.
async fn several(shown: &Shown, fake: &Fake, clients: [&Client; 2], cx: &mut AsyncApp) {
    use WindowAction::*;
    let [client, other] = clients;
    let owner = shown.1.read_with(cx, |app, _| app.client.clone());
    let keep = |ids: &[i64]| *fake.keep.lock().unwrap() = ids.into();
    let begin = async |by: &Client, id: i64, cx: &mut AsyncApp| {
        let mut done = Ok(());
        act(shown, cx, |app, window, cx| {
            let item = app.item(id).unwrap();
            done = app.start(by, &item, cx);
            app.focus_question(window, cx);
        });
        pause(cx).await;
        done
    };
    let active = |cx: &mut AsyncApp| {
        shown.1.read_with(cx, |app, _| {
            app.active().map(|play| play.instance).collect::<Vec<_>>()
        })
    };
    let bar = |cx: &mut AsyncApp| shown.1.read_with(cx, |app, _| (app.counts(), app.reason()));
    assert_eq!(run(shown, None, Show(View::Home), cx).await, Ok(()));

    // The failures of the tests before this one.
    act(shown, cx, |app, _, _| {
        app.monitor.cleared = app.plays.iter().map(|play| play.task).collect();
        app.monitor.missed = false;
    });

    // The same on every screen.
    keep(&[1, 2]);
    assert_eq!(begin(&owner, 1, cx).await, Ok(()));
    let one = ("1 in game".to_string(), String::new());
    assert_eq!(bar(cx), one);
    assert_eq!(begin(client, 2, cx).await, Ok(()));
    assert_eq!(active(cx), [1, 2]);
    let both = ("2 in game".to_string(), String::new());
    assert_eq!(bar(cx), both);
    assert_eq!(run(shown, None, OpenDraft(Some(1)), cx).await, Ok(()));
    assert_eq!(bar(cx), both);
    assert_eq!(begin(&owner, 1, cx).await, Err(Refusal::Unavailable));
    let again = client.play(named(&owner, 1).target(), |_| {});
    assert_eq!(again.err(), Some(Refusal::SamePlay));

    // A failure turns the button red until the list opens, and its row stays.
    keep(&[2]);
    pause(cx).await;
    let failed = ("1 in game, 1 failed".to_string(), "exit 1".to_string());
    assert_eq!(bar(cx), failed);
    assert_eq!(active(cx), [2]);
    let missed = |cx: &mut AsyncApp| shown.1.read_with(cx, |app, _| app.monitor.missed);
    assert!(missed(cx));
    assert_eq!(run(shown, None, Show(View::Home), cx).await, Ok(()));
    assert!(missed(cx) && bar(cx) == failed);
    assert_eq!(run(shown, None, ShowTasks(true), cx).await, Ok(()));
    assert!(!missed(cx) && bar(cx) == failed);
    let task = shown.1.read_with(cx, |app, _| {
        app.plays
            .iter()
            .find(|play| play.instance == 1)
            .unwrap()
            .task
    });
    assert_eq!(
        run(shown, Some(client), ClearTasks(Some(task)), cx).await,
        Ok(())
    );
    assert_eq!(bar(cx), one);
    let again = run(shown, None, ClearTasks(Some(task)), cx).await;
    assert_eq!(again, Err(Refusal::Unavailable));
    // Other clients still see it.
    assert!(other.plays().iter().any(|play| play.task == task));
    assert_eq!(run(shown, None, ShowTasks(false), cx).await, Ok(()));

    // Each one answers about memory for itself, and only once.
    fake.pc_mib.store(4096 + 2 * 2048 - 1, Ordering::Relaxed);
    let asks = |cx: &mut AsyncApp| shown.1.read_with(cx, |app, _| app.asks_memory());
    keep(&[1, 2]);
    for by in [client, &owner] {
        let who = (!by.owner()).then_some(by);
        assert_eq!(begin(by, 1, cx).await, Ok(()));
        assert!(asks(cx));
        for (by, action, refusal) in [
            (Some(other), AnswerMemory(true), Refusal::FormInUse),
            (who, AnswerJava(JavaAnswer::Anyway), Refusal::Unavailable),
            (who, Show(View::Discover), Refusal::Unavailable),
        ] {
            assert_eq!(run(shown, by, action, cx).await, Err(refusal));
        }
        settle(shown.0, cx).await;
        press(shown.0, "escape", cx).await;
        assert!(!asks(cx) && active(cx) == [2]);
        assert_eq!(begin(by, 1, cx).await, Ok(()));
        assert_eq!(run(shown, who, AnswerMemory(true), cx).await, Ok(()));
        for _ in 0..2 {
            assert_eq!((asks(cx), active(cx)), (false, vec![2, 1]));
            keep(&[2]);
            pause(cx).await;
            keep(&[1, 2]);
            assert_eq!(begin(by, 1, cx).await, Ok(()));
        }
        keep(&[2]);
        pause(cx).await;
        keep(&[1, 2]);
    }
    fake.pc_mib.store(0, Ordering::Relaxed);
    keep(&[]);
    ended(shown, cx).await;

    // Two questions about Java come one after the other.
    let choose = async |java: Option<Java>| {
        for id in [1, 2] {
            let item = named(&owner, id);
            let mut draft = Draft {
                name: item.name.clone(),
                account: item.account,
                place: None,
                config: item.config.clone(),
            };
            draft.config.overrides.java = java.clone();
            let edit = owner.edit_instance(item.target(), draft).unwrap();
            edit.reply.await.unwrap();
        }
    };
    let newer = Java::Distribution {
        name: TEMURIN.into(),
        version: NEWER.into(),
    };
    choose(Some(newer)).await;
    pause(cx).await;
    act(shown, cx, |app, _, cx| {
        for id in [1, 2] {
            let item = app.item(id).unwrap();
            // A quick answer to the first one already blocks the second.
            let _ = app.start(&owner, &item, cx);
        }
    });
    pause(cx).await;
    let waiting = shown.1.read_with(cx, |app, _| app.questions.len());
    for left in (0..waiting).rev() {
        settle(shown.0, cx).await;
        press(shown.0, "escape", cx).await;
        let now = shown.1.read_with(cx, |app, _| app.questions.len());
        assert_eq!(now, left);
    }
    assert!(waiting > 0);
    choose(None).await;
    pause(cx).await;
}

async fn deletion(
    shown: &Shown,
    shared: &Coordinator,
    fake: &Fake,
    clients: [&Client; 2],
    cx: &mut AsyncApp,
) {
    use WindowAction::*;
    let [client, other] = clients;
    let owner = shown.1.read_with(cx, |app, _| app.client.clone());
    let mut made = 0;
    let mut make = async |name: &str| {
        // A repeated request would return the one that was deleted.
        made += 1;
        let draft = Draft {
            name: name.into(),
            account: Some(1),
            place: None,
            config: Configuration::reference(false),
        };
        let created = owner.create_instance(&made.to_string(), draft).unwrap();
        created.reply.await.unwrap()
    };
    let listed = |id| owner.library().unwrap().iter().any(|item| item.id == id);
    let asks = |cx: &mut AsyncApp| shown.1.read_with(cx, |app, _| app.deleting.is_some());
    let keeper = make("Keeper").await;
    let mut last = keeper;
    for by in [None, Some(client)] {
        let id = make("Doomed").await;
        assert!(id > last);
        last = id;
        for action in [OpenDraft(Some(id)), OpenFolder(id), AskDelete(id)] {
            assert_eq!(run(shown, by, action, cx).await, Ok(()));
        }
        // Escape and `Cancel`, which has the focus.
        settle(shown.0, cx).await;
        press(shown.0, "escape", cx).await;
        assert!(!asks(cx) && listed(id));
        assert_eq!(run(shown, None, AskDelete(id), cx).await, Ok(()));
        settle(shown.0, cx).await;
        enter(shown, cx);
        pause(cx).await;
        assert!(!asks(cx) && listed(id));

        // An unsaved change does not protect it, but someone else cannot touch it.
        let name = SetDraft(Field::Name("Changed".into()));
        assert_eq!(run(shown, by, name, cx).await, Ok(()));
        let taken = run(shown, Some(other), AskDelete(id), cx).await;
        assert_eq!(taken, Err(Refusal::FormInUse));
        assert_eq!(run(shown, by, AskDelete(id), cx).await, Ok(()));
        let taken = run(shown, Some(other), AnswerDelete(true), cx).await;
        assert_eq!(taken, Err(Refusal::FormInUse));

        // Changed elsewhere after the question: it shows the current one first.
        edit(&owner, id, "Renamed").await;
        let changed = run(shown, by, AnswerDelete(true), cx).await;
        assert_eq!(changed, Err(Refusal::Unavailable));
        fake.full.store(true, Ordering::Relaxed);
        assert_eq!(run(shown, by, AnswerDelete(true), cx).await, Ok(()));
        assert!(asks(cx) && listed(id) && seen(shown, cx).contains("full"));
        fake.full.store(false, Ordering::Relaxed);
        assert_eq!(run(shown, by, AnswerDelete(true), cx).await, Ok(()));
        assert!(!asks(cx) && !listed(id));
        let home = |app: &Launcher, _: &gpui::App| {
            let told = app.notice.as_ref().map(|(_, text)| text.clone());
            told.filter(|_| app.form.is_none() && app.refusal.is_none())
        };
        let told = shown.1.read_with(cx, home);
        assert_eq!(told, Some(i18n::deleted("Renamed")));
    }

    // In use it cannot go, and the others can.
    let (a, b) = (make("Used").await, make("Free").await);
    *fake.keep.lock().unwrap() = vec![a];
    pause(cx).await;
    owner.play(named(&owner, a).target(), |_| {}).unwrap();
    pause(cx).await;
    assert_eq!(run(shown, None, OpenDraft(Some(a)), cx).await, Ok(()));
    for by in [None, Some(client)] {
        let used = run(shown, by, AskDelete(a), cx).await;
        assert_eq!(used, Err(Refusal::InUse));
    }
    assert_eq!(run(shown, None, OpenDraft(Some(b)), cx).await, Ok(()));
    assert_eq!(run(shown, None, AskDelete(b), cx).await, Ok(()));
    // The question ends when someone else deletes it.
    let gone = client.delete_instance(named(&owner, b).target()).unwrap();
    gone.reply.await.unwrap();
    pause(cx).await;
    assert!(!asks(cx) && !listed(b));
    fake.keep.lock().unwrap().clear();
    ended(shown, cx).await;

    let mut grants = Grants::owner();
    grants.delete = false;
    let limited = shared.client("limited", grants);
    assert_eq!(run(shown, None, OpenDraft(Some(a)), cx).await, Ok(()));
    let denied = run(shown, Some(&limited), AskDelete(a), cx).await;
    assert_eq!(denied, Err(Refusal::Denied));
    let gone = owner.delete_instance(named(&owner, a).target()).unwrap();
    gone.reply.await.unwrap();
    pause(cx).await;
    assert_eq!(fake.opened.load(Ordering::Relaxed), 2);

    // Without instances, the panel of the first one returns.
    for action in [
        OpenDraft(Some(keeper)),
        AskDelete(keeper),
        AnswerDelete(true),
    ] {
        assert_eq!(run(shown, None, action, cx).await, Ok(()));
    }
    let first = |app: &Launcher, _: &gpui::App| {
        let told = app.notice.as_ref().map(|(_, text)| text.clone());
        told.filter(|_| app.items.is_empty() && app.form.is_none())
    };
    let told = shown.1.read_with(cx, first);
    assert_eq!(told, Some(i18n::deleted("Keeper")));
}

/// Without an account there is no form. The window leads to the nickname instead.
async fn first_steps(shown: &Shown, client: &Client, cx: &mut AsyncApp) {
    use WindowAction::*;
    let first = Err(Refusal::NoAccount);
    let before = seen(shown, cx);
    assert_eq!(run(shown, Some(client), OpenDraft(None), cx).await, first);
    assert_eq!(seen(shown, cx), before);
    assert_eq!(run(shown, None, Show(View::Settings), cx).await, Ok(()));
    assert_eq!(run(shown, None, OpenDraft(None), cx).await, first);
    settle(shown.0, cx).await;
    press(shown.0, "x", cx).await;
    shown.1.read_with(cx, |app, cx| {
        assert!(app.at_home() && app.form.is_none());
        assert!(app.accounts.describe(cx).starts_with("false x "));
    });
    let typed = |text: &str| SetAccountName(text.into());
    let taken = run(shown, Some(client), typed("Mine"), cx).await;
    assert_eq!(taken, Err(Refusal::FormInUse));
    assert_eq!(run(shown, None, typed(""), cx).await, Ok(()));
    assert_eq!(run(shown, Some(client), typed("Mine"), cx).await, Ok(()));
    assert_eq!(run(shown, None, typed(""), cx).await, Ok(()));
    let discard = run(shown, Some(client), DiscardDraft, cx).await;
    assert_eq!(discard, Err(Refusal::Unavailable));
}

async fn forms(shown: &Shown, fake: &Fake, clients: [&Client; 2], cx: &mut AsyncApp) {
    use WindowAction::*;
    let [client, other] = clients;
    let name = |text: &str| SetDraft(Field::Name(text.into()));
    let in_use = Err(Refusal::FormInUse);

    // Started by the user, with a version being checked.
    for action in [OpenDraft(None), name("Mine"), OpenVersions] {
        assert_eq!(run(shown, None, action, cx).await, Ok(()));
    }
    fake.hold_check.store(true, Ordering::Relaxed);
    let choose = ChooseVersion("1.20".into());
    assert_eq!(run(shown, None, choose.clone(), cx).await, Ok(()));
    let before = seen(shown, cx);
    for action in [
        name("Theirs"),
        OpenDraft(None),
        OpenDraft(Some(1)),
        DiscardDraft,
        Show(View::Home),
        ReloadDraft,
        ChooseVersion("1.21".into()),
        FilterVersions(VersionFilter::Text("1".into())),
        CloseVersions,
        CloseWindow,
    ] {
        let label = format!("{action:?}");
        assert_eq!(
            run(shown, Some(client), action, cx).await,
            in_use,
            "{label}"
        );
        assert_eq!(seen(shown, cx), before, "{label}");
    }
    // Another screen keeps the draft, and the instance can still be edited by its ID.
    for view in [View::Settings, View::Home] {
        assert_eq!(run(shown, Some(client), Show(view), cx).await, Ok(()));
    }
    let item = client.library().unwrap()[0].clone();
    let draft = Draft {
        name: item.name.clone(),
        account: Some(2),
        place: None,
        config: item.config.clone(),
    };
    let edit = client.edit_instance(item.target(), draft).unwrap();
    assert_eq!(edit.reply.await.unwrap().player, "Second");
    fake.hold_check.store(false, Ordering::Relaxed);
    pause(cx).await;
    assert!(seen(shown, cx).contains("Mine"));
    assert_eq!(run(shown, None, DiscardDraft, cx).await, Ok(()));

    // Started by a client: it stays with that client after the user types.
    assert_eq!(run(shown, Some(client), OpenDraft(None), cx).await, Ok(()));
    type_in(shown, "x", cx).await;
    assert_eq!(run(shown, Some(other), name("C"), cx).await, in_use);
    assert_eq!(run(shown, Some(client), name("B"), cx).await, Ok(()));
    assert_eq!(run(shown, None, name("User"), cx).await, Ok(()));

    // Losing the window permission during a check leaves the form as it was.
    assert_eq!(run(shown, Some(client), OpenVersions, cx).await, Ok(()));
    fake.hold_check.store(true, Ordering::Relaxed);
    assert_eq!(run(shown, Some(client), choose, cx).await, Ok(()));
    let owner = shown.1.read_with(cx, |app, _| app.client.clone());
    let config = |cx: &mut AsyncApp| {
        shown.1.read_with(cx, |app, _| {
            app.form.as_ref().unwrap().config.minecraft.clone()
        })
    };
    let before = config(cx);
    owner
        .revoke_access(client.id(), Permission::Window)
        .unwrap();
    fake.hold_check.store(false, Ordering::Relaxed);
    pause(cx).await;
    assert_eq!(config(cx), before);
    let request = client.request_access(Permission::Window).unwrap();
    owner.decide_access(request, true).unwrap();
    assert_eq!(run(shown, None, DiscardDraft, cx).await, Ok(()));
}

/// A refusal for a missing permission changes nothing.
async fn permissions(shown: &Shown, coordinator: &Coordinator, cx: &mut AsyncApp) {
    use WindowAction::*;
    act(shown, cx, |app, window, cx| {
        *app = Launcher::new(app.coordinator.clone(), app.client.plays(), window, cx);
    });
    pause(cx).await;
    let limited = Grants {
        window: true,
        instances: Instances::Only(vec![2]),
        ..Grants::default()
    };
    let limited = coordinator.client("limited", limited);
    let denied = Err(Refusal::Denied);
    let expect = async |action: WindowAction, expected: Done, cx: &mut AsyncApp| {
        let before = seen(shown, cx);
        let label = format!("{action:?}");
        let done = run(shown, Some(&limited), action, cx).await;
        assert_eq!(done, expected, "{label}");
        if expected.is_err() {
            assert_eq!(seen(shown, cx), before, "{label}");
        }
    };
    let discover = || Show(View::Discover);
    expect(discover(), denied, cx).await;
    expect(OpenDraft(Some(1)), denied, cx).await;
    expect(OpenLibraryFolder, denied, cx).await;
    // It may change the text on screen, but not save it.
    expect(OpenDraft(Some(2)), Ok(()), cx).await;
    expect(SetDraft(Field::Name("X".into())), Ok(()), cx).await;
    expect(java(JavaField::Temurin(None)), denied, cx).await;
    expect(discover(), denied, cx).await;
    expect(Show(View::Home), Ok(()), cx).await;
    expect(AnswerLeave(LeaveAnswer::Save), denied, cx).await;
    expect(AnswerLeave(LeaveAnswer::Discard), Ok(()), cx).await;
    expect(OpenDraft(None), Ok(()), cx).await;
    // It cannot read the accounts, so none can be chosen.
    let missing = Err(Refusal::MissingAccount);
    expect(SetDraft(Field::Account(Some(1))), missing, cx).await;
    expect(Show(View::Accounts), Ok(()), cx).await;
    let ask = AskAccount(AccountQuestion::Rename(1));
    expect(ask, denied, cx).await;
    expect(Show(View::Settings), Ok(()), cx).await;
    expect(maximum("4096"), Ok(()), cx).await;
    expect(Show(View::Home), Ok(()), cx).await;
    expect(AnswerLeave(LeaveAnswer::Save), denied, cx).await;
    expect(AnswerLeave(LeaveAnswer::Discard), Ok(()), cx).await;
    expect(OpenVersions, denied, cx).await;
    expect(DiscardDraft, Ok(()), cx).await;
    // With the results already there, no search starts.
    assert_eq!(run(shown, None, discover(), cx).await, Ok(()));
    expect(Show(View::Home), Ok(()), cx).await;
    expect(discover(), Ok(()), cx).await;
    let only = |source| FilterCatalog(CatalogFilter::Source(source));
    expect(only(Some(Source::Modrinth)), Ok(()), cx).await;
    expect(FilterCatalog(CatalogFilter::Downloads(true)), denied, cx).await;
    expect(PageCatalog(Turn::Next), denied, cx).await;
    let tasks = shown.1.read_with(cx, |app, _| app.client.tasks());
    let failed = tasks
        .iter()
        .rev()
        .find(|t| matches!(t.state, State::Failed(_)));
    // It cannot see that task.
    let hidden = Err(Refusal::Unavailable);
    expect(RetryTask(failed.unwrap().id), hidden, cx).await;
    assert!(limited.tasks().is_empty());
    assert_eq!(run(shown, None, Show(View::Home), cx).await, Ok(()));
    // Editing alone does not reach the memory or the options.
    let editor = Grants {
        java: false,
        ..Grants::owner()
    };
    let editor = coordinator.client("editor", editor);
    for (action, expected) in [
        (OpenDraft(Some(2)), Ok(())),
        (SetDraft(Field::OwnMemory(true)), Ok(())),
        (Show(View::Home), Ok(())),
        (AnswerLeave(LeaveAnswer::Save), denied),
        (AnswerLeave(LeaveAnswer::Discard), Ok(())),
        (OpenDraft(Some(2)), Ok(())),
        (temurin(NEWER), Ok(())),
        (Show(View::Home), Ok(())),
        (AnswerLeave(LeaveAnswer::Save), denied),
        (AnswerLeave(LeaveAnswer::Discard), Ok(())),
    ] {
        let label = format!("{action:?}");
        let done = run(shown, Some(&editor), action, cx).await;
        assert_eq!(done, expected, "{label}");
    }
}

async fn closing(first: Shown, fake: &Fake, client: &Client, cx: &mut AsyncApp) {
    use WindowAction::*;
    fake.hold_search.store(true, Ordering::Relaxed);
    let show = Show(View::Discover);
    act(&first, cx, |app, window, cx| {
        *app = Launcher::new(app.coordinator.clone(), app.client.plays(), window, cx);
    });
    assert_eq!(run(&first, None, show, cx).await, Ok(()));
    // An unsaved change is answered before the work.
    let changed = SetDraft(Field::Name("Closed".into()));
    let save = AnswerLeave(LeaveAnswer::Save);
    for action in [
        Show(View::Home),
        OpenDraft(Some(1)),
        changed,
        CloseWindow,
        save,
    ] {
        assert_eq!(run(&first, None, action, cx).await, Ok(()));
    }
    first.1.read_with(cx, |app, cx| {
        assert!(app.closing == Some(Closing::Asking));
        assert!(app.form.as_ref().unwrap().untouched(cx));
    });
    assert_eq!(named(client, 1).name, "Closed");
    let back = AnswerClose(CloseAnswer::Back);
    assert_eq!(run(&first, None, back, cx).await, Ok(()));
    assert_eq!(run(&first, Some(client), CloseWindow, cx).await, Ok(()));
    let asking = |cx: &mut AsyncApp| {
        let asking = Some(Closing::Asking);
        first.1.read_with(cx, |app, _| app.closing == asking)
    };
    assert!(asking(cx));
    for answer in [CloseAnswer::Keep, CloseAnswer::Cancel, CloseAnswer::Back] {
        let done = run(&first, Some(client), AnswerClose(answer), cx).await;
        assert_eq!(done, Err(Refusal::Denied));
    }
    let behind = ArrangeLibrary(Layout::List);
    for who in [None, Some(client)] {
        let done = run(&first, who, behind.clone(), cx).await;
        assert_eq!(done, Err(Refusal::Unavailable));
    }
    assert!(asking(cx));
    let back = AnswerClose(CloseAnswer::Back);
    assert_eq!(run(&first, None, back.clone(), cx).await, Ok(()));
    let again = run(&first, None, back, cx).await;
    assert_eq!(again, Err(Refusal::Unavailable));
    act(&first, cx, |app, window, cx| {
        app.act(CloseWindow, window, cx);
        app.act(AnswerClose(CloseAnswer::Keep), window, cx);
    });
    drop(first);
    gone(cx).await;

    // Without a window.
    let tasks = client.tasks();
    for step in session() {
        if let Step::Do(action, _) = step {
            let label = format!("{action:?}");
            let done = client.act(action).await;
            assert_eq!(done, Err(Refusal::WindowRequired), "{label}");
        }
    }
    for action in [CloseWindow, Minimize, Maximize, Restore] {
        assert_eq!(client.act(action).await, Err(Refusal::WindowRequired));
    }
    assert_eq!(client.tasks(), tasks);
    // The next action waits for the window that was just asked for.
    assert_eq!(client.act(ShowWindow).await, Ok(()));
    assert_eq!(client.act(behind).await, Ok(()));
    let second = shown(cx).await;
    assert!(second.1.read_with(cx, |app, _| app.list_view));
    fake.hold_search.store(false, Ordering::Relaxed);
    pause(cx).await;

    // The window comes back with the failures of two games.
    *fake.keep.lock().unwrap() = vec![1, 2];
    for id in [1, 2] {
        client.play(named(client, id).target(), |_| {}).unwrap();
    }
    pause(cx).await;
    act(&second, cx, |app, window, cx| {
        assert_eq!(app.active().count(), 2);
        app.act(CloseWindow, window, cx);
        app.act(AnswerClose(CloseAnswer::Keep), window, cx);
    });
    drop(second);
    gone(cx).await;
    fake.keep.lock().unwrap().clear();
    let third = shown(cx).await;
    third.1.read_with(cx, |app, _| {
        assert!(app.monitor.open && app.reason() == "exit 1\nexit 1");
        let failed = State::Failed("exit 1".into());
        let mut tasks = app.client.tasks().into_iter().rev().take(2);
        assert!(tasks.all(|task| task.state == failed));
    });
    drop(third);
    // Nothing is active, so this ends the process.
    assert_eq!(client.act(CloseWindow).await, Ok(()));
}

pub(super) fn host(name: &str, test: impl AsyncFnOnce(Coordinator, Fake, &mut AsyncApp) + 'static) {
    let root = std::env::temp_dir().join(format!("launcher-{name}-{}", std::process::id()));
    // An older run may have left one with the same process ID.
    let _ = std::fs::remove_dir_all(&root);
    let data = root.clone();
    let (done, finished) = channel();
    gpui_platform::application().run(move |cx| {
        gpui_component::init(cx);
        tasks::bind_keys(cx);
        let fake = Fake::default();
        let shared = Coordinator::new(
            fake.clone(),
            fake.clone(),
            NoProjectReader,
            Hiding(
                LibraryStore::with_shell(Ok(data), fake.clone()),
                fake.hide.clone(),
                fake.lost.clone(),
            ),
            fake.clone(),
            LIMITS,
            Box::new(|job| drop(std::thread::spawn(job))),
        );
        crate::closing::run(shared.clone(), None, cx);
        cx.spawn(async move |cx| {
            test(shared, fake, cx).await;
            done.send(()).unwrap();
        })
        .detach();
    });
    assert_eq!(finished.try_recv(), Ok(()));
    // The library stays open until the process exits.
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[ignore = "Requires a Windows desktop session"]
fn both_clients_use_the_same_window_actions() {
    host("parity", async |shared, fake, cx| {
        let first = shown(cx).await;
        let client = shared.client("test", Grants::owner());
        let other = shared.client("other", Grants::owner());
        let owner = first.1.read_with(cx, |app, _| app.client.clone());
        until(first.0, &first.1, cx, |app| app.ready()).await;
        first_steps(&first, &client, cx).await;
        for name in ["First", "Second", "Other"] {
            let account = client.create_account(name).unwrap();
            account.reply.await.unwrap();
        }

        let draft = Draft {
            name: "A".into(),
            account: Some(1),
            place: None,
            config: Configuration::reference(false),
        };
        let created = client.create_instance("a", draft).unwrap();
        created.reply.await.unwrap();
        let maker = Grants {
            create: true,
            ..Grants::default()
        };
        let draft = Draft {
            name: "Second".into(),
            account: None,
            place: None,
            config: Configuration::reference(false),
        };
        let maker = shared.client("maker", maker);
        let created = maker.create_instance("b", draft).unwrap();
        created.reply.await.unwrap();
        let user = play_session(&first, None, &owner, cx).await;
        let second = play_session(&first, Some(&client), &owner, cx).await;
        for (user, second) in user.iter().zip(&second) {
            assert_eq!(user, second);
        }
        assert!(
            user.iter()
                .any(|s| s.ends_with("https://modrinth.com/mod/mod-a"))
        );

        cards(&first, &fake, cx).await;
        screens(&first, &fake, [&client, &other], cx).await;
        accounts(&first, &fake, [&client, &other], cx).await;
        settings(&first, &fake, [&client, &other], cx).await;
        questions(&first, &shared, [&client, &other], cx).await;
        several(&first, &fake, [&client, &other], cx).await;
        forms(&first, &fake, [&client, &other], cx).await;
        permissions(&first, &shared, cx).await;
        closing(first, &fake, &client, cx).await;
    });
}

#[test]
#[ignore = "Requires a Windows desktop session"]
fn both_clients_see_when_an_instance_was_played() {
    let kept: Arc<Mutex<Option<Client>>> = Arc::default();
    let keep = kept.clone();
    host("runs", async move |shared, fake, cx| {
        let first = shown(cx).await;
        let client = shared.client("test", Grants::owner());
        until(first.0, &first.1, cx, |app| app.ready()).await;
        let account = client.create_account("First").unwrap();
        account.reply.await.unwrap();
        for name in ["A", "B"] {
            let draft = Draft {
                name: name.into(),
                account: None,
                place: None,
                config: Configuration::reference(false),
            };
            let created = client.create_instance(name, draft).unwrap();
            created.reply.await.unwrap();
        }
        pause(cx).await;
        let open = WindowAction::OpenDraft(Some(1));
        assert_eq!(run(&first, None, open, cx).await, Ok(()));
        let line = |shown: &Shown, cx: &mut AsyncApp| shown.1.read_with(cx, |app, _| app.played(1));
        assert_eq!(line(&first, cx), i18n::NEVER_PLAYED);
        // It ends before the game opens.
        play_as(&first, None, 1, cx).await;
        assert_eq!(line(&first, cx), i18n::NEVER_PLAYED);
        assert_eq!(client.runs(1), Some(Default::default()));

        // Whoever plays, the line and the other client tell the same. A name typed meanwhile
        // can still be saved.
        let target = named(&client, 1).target();
        for (n, by) in [(1, None), (2, Some(&client))] {
            fake.hold_game.store(true, Ordering::Relaxed);
            act(&first, cx, |app, _, cx| {
                let by = by.unwrap_or(&app.client).clone();
                let item = app.item(1).unwrap();
                app.start(&by, &item, cx).unwrap();
            });
            pause(cx).await;
            assert_eq!(line(&first, cx), i18n::IN_GAME);
            assert_eq!(client.runs(1).unwrap().0.len(), n);
            fake.hold_game.store(false, Ordering::Relaxed);
            ended(&first, cx).await;
            assert_eq!(line(&first, cx), i18n::played(0, 0));
            let runs = client.runs(1).unwrap().0;
            assert!(runs.len() == n && runs.iter().all(|run| run.end == Some(End::Closed)));
        }
        assert_eq!(named(&client, 1).target(), target);
        assert_eq!(client.runs(2), Some(Default::default()));

        // The game ends well, and the bar says that its time was lost.
        fake.lost.store(true, Ordering::Relaxed);
        fake.hold_game.store(true, Ordering::Relaxed);
        client.play(target, |_| {}).unwrap();
        pause(cx).await;
        fake.hold_game.store(false, Ordering::Relaxed);
        ended(&first, cx).await;
        first.1.read_with(cx, |app, _| {
            assert!(app.monitor.missed);
            assert_eq!(app.reason(), i18n::unrecorded("full"));
        });
        fake.lost.store(false, Ordering::Relaxed);

        // Without a window, the end is saved before the process ends.
        fake.hold_game.store(true, Ordering::Relaxed);
        client.play(target, |_| {}).unwrap();
        pause(cx).await;
        act(&first, cx, |app, window, cx| {
            app.act(WindowAction::CloseWindow, window, cx);
            let keep = WindowAction::AnswerClose(CloseAnswer::Keep);
            app.act(keep, window, cx);
        });
        drop(first);
        gone(cx).await;
        assert_eq!(client.runs(1).unwrap().0[2].end, None);
        *keep.lock().unwrap() = Some(client);
        // The process ends with it.
        fake.hold_game.store(false, Ordering::Relaxed);
    });
    let client = kept.lock().unwrap().take().unwrap();
    assert_eq!(client.runs(1).unwrap().0[2].end, Some(End::Closed));
}

#[test]
#[ignore = "Requires a Windows desktop session"]
fn both_clients_choose_islands() {
    host("islands", async |shared, fake, cx| {
        let shown = shown(cx).await;
        let client = shared.client("test", Grants::owner());
        until(shown.0, &shown.1, cx, |app| app.ready()).await;
        let account = client.create_account("First").unwrap();
        account.reply.await.unwrap();
        // The island of the form follows a name that nobody typed in the window.
        assert_eq!(client.act(WindowAction::OpenDraft(None)).await, Ok(()));
        let name = |text: &str| Field::Name(text.into());
        for (field, expected) in [
            (name("Winter"), "Winter"),
            (name(""), ""),
            (Field::Pack(true), i18n::PACK_DEFAULT_NAME),
        ] {
            assert_eq!(client.act(WindowAction::SetDraft(field)).await, Ok(()));
            let settled = |app: &Launcher| app.form.as_ref().unwrap().settled == expected;
            until(shown.0, &shown.1, cx, settled).await;
        }
        let draft = |name: &str, place| Draft {
            name: name.into(),
            account: Some(1),
            place,
            config: Configuration::reference(false),
        };
        // Without an island, the name picks one that no other instance has.
        for (name, place) in [("A", Some(Place::Nether)), ("B", None), ("C", None)] {
            let created = client.create_instance(name, draft(name, place)).unwrap();
            created.reply.await.unwrap();
        }
        until(shown.0, &shown.1, cx, |app| app.items.len() == 3).await;
        assert_eq!(client.act(WindowAction::DiscardDraft).await, Ok(()));
        let place = |id| named(&client, id).place.unwrap();
        let (b, c) = (place(2), place(3));
        assert_eq!(place(1), Place::Nether);
        assert!(b != c && b != Place::Nether && c != Place::Nether);

        // An edit that does not name it keeps it, and the window shows what changed.
        let edits = [("A2", None, Place::Nether), ("A2", Some(b), b)];
        for (name, chosen, expected) in edits {
            let target = named(&client, 1).target();
            let edit = client.edit_instance(target, draft(name, chosen)).unwrap();
            assert_eq!(edit.reply.await.unwrap().place, Some(expected));
            pause(cx).await;
            let seen = shown.1.read_with(cx, |app, _| app.style(1).place);
            assert_eq!(seen, Some(expected));
            // The island is part of what an edit reads.
            let late = client.edit_instance(target, draft("Late", None)).unwrap();
            assert_eq!(late.reply.await, Err(Stop::Stale));
        }

        let reader = Grants {
            create: false,
            edit: false,
            ..Grants::owner()
        };
        let reader = shared.client("reader", reader);
        let target = named(&reader, 1).target();
        let edit = reader.edit_instance(target, draft("A2", Some(Place::Lake)));
        assert_eq!(edit.err(), Some(Refusal::Denied));
        let create = reader.create_instance("d", draft("D", Some(Place::Lake)));
        assert_eq!(create.err(), Some(Refusal::Denied));

        fake.hold_game.store(true, Ordering::Relaxed);
        client.play(target, |_| {}).unwrap();
        pause(cx).await;
        let edit = client.edit_instance(target, draft("A2", Some(Place::Lake)));
        assert_eq!(edit.err(), Some(Refusal::InUse));
        fake.hold_game.store(false, Ordering::Relaxed);
        ended(&shown, cx).await;
        assert_eq!((place(1), client.library().unwrap().len()), (b, 3));
        assert_eq!(client.act(WindowAction::CloseWindow).await, Ok(()));
    });
}

#[test]
#[ignore = "Requires a Windows desktop session"]
fn both_clients_delete_instances() {
    host("deletion", async |shared, fake, cx| {
        let shown = shown(cx).await;
        let client = shared.client("test", Grants::owner());
        let other = shared.client("other", Grants::owner());
        until(shown.0, &shown.1, cx, |app| app.ready()).await;
        let account = client.create_account("First").unwrap();
        account.reply.await.unwrap();
        deletion(&shown, &shared, &fake, [&client, &other], cx).await;

        // Closing waits for the deletion.
        let draft = Draft {
            name: "Last".into(),
            account: Some(1),
            place: None,
            config: Configuration::reference(false),
        };
        let created = client.create_instance("last", draft).unwrap();
        let id = created.reply.await.unwrap();
        pause(cx).await;
        for action in [
            WindowAction::OpenDraft(Some(id)),
            WindowAction::OpenFolder(id),
            WindowAction::AskDelete(id),
        ] {
            assert_eq!(run(&shown, Some(&client), action, cx).await, Ok(()));
        }
        fake.hold_bin.store(true, Ordering::Relaxed);
        for action in [WindowAction::AnswerDelete(true), WindowAction::CloseWindow] {
            assert_eq!(client.act(action).await, Ok(()));
        }
        pause(cx).await;
        assert!(
            shown
                .1
                .read_with(cx, |app, _| app.closing.is_some() && app.deleting.is_some())
        );
        assert_eq!(client.library().unwrap().len(), 1);
        // The process ends with it.
        fake.hold_bin.store(false, Ordering::Relaxed);
    });
}

#[test]
#[ignore = "Opens a visible window for a few seconds"]
fn a_second_client_moves_the_window() {
    use WindowAction::*;
    host("placement", async |shared, _, cx| {
        let shown = shown(cx).await;
        let client = shared.client("test", Grants::owner());
        let state = |cx: &mut AsyncApp| {
            let read = |_, window: &mut Window, _: &mut gpui::App| {
                let normal = actions::is_normal(window);
                (normal, window.is_maximized(), window.bounds())
            };
            shown.0.update(cx, read).unwrap()
        };
        let go = async |action: WindowAction, cx: &mut AsyncApp| {
            let done = client.act(action).await;
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            done
        };
        assert_eq!(go(Restore, cx).await, Ok(()));
        let area = |x, y, width, height| {
            SetBounds(WindowArea {
                x,
                y,
                width,
                height,
            })
        };
        assert_eq!(go(area(80., 60., 800., 620.), cx).await, Ok(()));
        let (normal, maximized, placed) = state(cx);
        assert!(normal && !maximized);
        assert!((f32::from(placed.size.width) - 800.).abs() < 20.);
        assert!((f32::from(placed.origin.x) - 80.).abs() < 20.);

        for _ in 0..2 {
            assert_eq!(go(Maximize, cx).await, Ok(()));
            assert!(state(cx).1);
        }
        let refused = go(area(0., 0., 800., 620.), cx).await;
        assert_eq!(refused, Err(Refusal::Unavailable));
        assert_eq!(go(Restore, cx).await, Ok(()));
        assert_eq!(state(cx), (true, false, placed));

        assert_eq!(go(Minimize, cx).await, Ok(()));
        assert!(!state(cx).0);
        assert_eq!(go(Restore, cx).await, Ok(()));
        assert_eq!(state(cx), (true, false, placed));
        assert_eq!(go(Minimize, cx).await, Ok(()));
        assert_eq!(go(ShowWindow, cx).await, Ok(()));
        assert!(state(cx).0);
        assert_eq!(client.act(CloseWindow).await, Ok(()));
    });
}

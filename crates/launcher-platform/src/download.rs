use crate::endpoints;
use anyhow::{Error, Result, bail, ensure};
use launcher_core::Progress;
use launcher_core::i18n;
use launcher_core::play::{Permit, Session};
use launcher_core::queue::Cancel;
use serde::Deserialize;
use sha1_smol::Sha1;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Condvar, LazyLock, Mutex,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    time::Duration,
};

#[derive(Clone, Deserialize)]
pub struct FileSpec {
    pub url: String,
    /// SHA-1, or SHA-256 when it has 64 digits.
    #[serde(rename = "sha1")]
    pub hash: String,
    pub size: u64,
}

enum Hasher {
    Sha1(Sha1),
    Sha256(Sha256),
}

impl Hasher {
    fn new(expected: &str) -> Self {
        match expected.len() {
            64 => Self::Sha256(Sha256::new()),
            _ => Self::Sha1(Sha1::new()),
        }
    }

    fn update(&mut self, bytes: &[u8]) {
        match self {
            Self::Sha1(hash) => hash.update(bytes),
            Self::Sha256(hash) => hash.update(bytes),
        }
    }

    fn finish(self) -> String {
        match self {
            Self::Sha1(hash) => hash.digest().to_string(),
            Self::Sha256(hash) => {
                let bytes = hash.finalize();
                bytes.iter().map(|byte| format!("{byte:02x}")).collect()
            }
        }
    }
}

/// Marks an error caused only by cancellation.
#[derive(Debug)]
pub(crate) struct Canceled;

impl std::fmt::Display for Canceled {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(i18n::SETUP_CANCELED)
    }
}

impl std::error::Error for Canceled {}

static WRITING: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);
static WRITTEN: Condvar = Condvar::new();

pub(crate) struct Writer(PathBuf);

impl Drop for Writer {
    fn drop(&mut self) {
        WRITING.lock().unwrap().remove(&self.0);
        WRITTEN.notify_all();
    }
}

pub struct Installer<'a> {
    client: ureq::Agent,
    pub(crate) offline: bool,
    cancel: &'a Cancel,
    report: &'a (dyn Fn(Progress) + Sync),
    /// Without a session, the caller already holds the only slot in use.
    session: Option<&'a Session>,
    held: Mutex<Option<Permit>>,
}

impl<'a> Installer<'a> {
    pub fn new(cancel: &'a Cancel, report: &'a (dyn Fn(Progress) + Sync)) -> Self {
        let client = ureq::Agent::config_builder()
            // Tests serve files from this computer.
            .https_only(!cfg!(test))
            .max_redirects(0)
            .timeout_resolve(Some(Duration::from_secs(15)))
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .timeout_per_read(Some(Duration::from_secs(30)))
            .build()
            .into();
        Self {
            client,
            offline: false,
            cancel,
            report,
            session: None,
            held: Mutex::default(),
        }
    }

    pub fn for_play(session: &'a Session, report: &'a (dyn Fn(Progress) + Sync)) -> Self {
        let mut install = Self::new(session.cancel(), report);
        install.session = Some(session);
        install
    }

    fn slot(&self, ended: &dyn Fn() -> bool) -> Result<Option<Permit>> {
        self.check()?;
        match self.session {
            Some(session) => Ok(Some(session.enter_unless(ended).ok_or(Canceled)?)),
            None => Ok(None),
        }
    }

    /// Takes the slot for work done outside `batch`.
    pub(crate) fn enter(&self) -> Result<()> {
        let slot = self.slot(&|| false)?;
        *self.held.lock().unwrap() = slot;
        Ok(())
    }

    pub(crate) fn leave(&self) {
        let slot = self.held.lock().unwrap().take();
        drop(slot);
    }

    /// A safe point between steps. Waits here while paused, without the slot.
    pub(crate) fn step(&self) -> Result<()> {
        if self.session.is_some_and(Session::paused) {
            self.leave();
            return self.enter();
        }
        self.check()
    }

    /// Call right before creating the game process.
    pub(crate) fn launch(&self) -> Result<()> {
        self.step()?;
        while self.session.is_some_and(|session| !session.launch()) {
            self.step()?;
        }
        Ok(())
    }

    pub(crate) fn cancel(&self) -> &Cancel {
        self.cancel
    }

    pub fn running(&self) {
        (self.report)(Progress::Running);
    }

    pub(crate) fn exited(&self, status: std::process::ExitStatus) {
        if let (Some(session), Some(code)) = (self.session, status.code()) {
            session.exited(code);
        }
    }

    pub fn check(&self) -> Result<()> {
        if self.cancel.stopped() {
            bail!(Canceled);
        }
        Ok(())
    }

    /// Check the file again after this returns.
    pub(crate) fn writer(&self, path: &Path) -> Result<Writer> {
        let mut writing = WRITING.lock().unwrap();
        loop {
            self.check()?;
            if writing.insert(path.into()) {
                return Ok(Writer(path.into()));
            }
            let wait = Duration::from_millis(100);
            writing = WRITTEN.wait_timeout(writing, wait).unwrap().0;
        }
    }

    /// Like `writer`, for work of several steps that others wait for. Waits without the slot,
    /// which that work may need. Do not pause while holding it.
    pub(crate) fn exclusive(&self, path: &Path) -> Result<Writer> {
        loop {
            self.step()?;
            let mut writing = WRITING.lock().unwrap();
            if writing.insert(path.into()) {
                return Ok(Writer(path.into()));
            }
            drop(writing);
            self.leave();
            writing = WRITING.lock().unwrap();
            while writing.contains(path) {
                self.check()?;
                let wait = Duration::from_millis(100);
                writing = WRITTEN.wait_timeout(writing, wait).unwrap().0;
            }
            drop(writing);
            self.enter()?;
        }
    }

    pub(crate) fn metadata(&self, url: &str) -> Result<Vec<u8>> {
        self.check()?;
        ensure!(!self.offline, i18n::OFFLINE_METADATA);
        let request = self.client.get(url).config();
        let request = request.timeout_global(Some(Duration::from_secs(180)));
        let bytes = self.cancel.waiting(|| {
            let mut response = request.build().call()?;
            let body = response.body_mut().with_config();
            body.limit(8 * 1024 * 1024).read_to_vec()
        })?;
        self.check()?;
        Ok(bytes)
    }

    pub fn verified(&self, path: &Path, spec: &FileSpec) -> Result<bool> {
        self.check()?;
        if let Ok(mut file) = File::open(path)
            && file.metadata()?.len() == spec.size
        {
            let mut hash = Hasher::new(&spec.hash);
            let mut buf = [0; 65536];
            loop {
                self.check()?;
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hash.update(&buf[..n]);
            }
            return Ok(hash.finish() == spec.hash);
        }
        Ok(false)
    }

    fn fetch(&self, path: &Path, spec: &FileSpec) -> Result<()> {
        if self.verified(path, spec)? {
            return Ok(());
        }
        let _writer = self.writer(path)?;
        if self.verified(path, spec)? {
            return Ok(());
        }
        ensure!(!self.offline, i18n::INVALID_CACHE);
        fs::create_dir_all(path.parent().unwrap())?;
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".part");
        let tmp = PathBuf::from(tmp);
        let get = |url: &str| self.cancel.waiting(|| self.client.get(url).call());
        let mut response = get(&spec.url)?;
        let location = response.headers().get("location");
        let location = location.and_then(|to| to.to_str().ok());
        if let Some(to) = location.filter(|to| endpoints::may_redirect(&spec.url, to)) {
            let to = to.to_owned();
            response = get(&to)?;
        }
        let mut reader = response.body_mut().as_reader().take(spec.size + 1);
        let mut out = File::create(&tmp)?;
        let mut hash = Hasher::new(&spec.hash);
        let mut buf = [0; 65536];
        let mut total = 0;
        loop {
            self.check()?;
            let n = self.cancel.waiting(|| reader.read(&mut buf))?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
            out.write_all(&buf[..n])?;
            total += n as u64;
        }
        drop(out);
        ensure!(
            total == spec.size && hash.finish() == spec.hash,
            i18n::INVALID_FILE
        );
        fs::rename(tmp, path)?;
        Ok(())
    }

    fn fetch_with_retry(
        &self,
        path: &Path,
        spec: &FileSpec,
        ended: &dyn Fn() -> bool,
    ) -> Result<()> {
        for left in (0..3).rev() {
            let slot = self.slot(ended)?;
            let Err(err) = self.fetch(path, spec) else {
                return Ok(());
            };
            drop(slot);
            if self.offline || left == 0 || err.is::<Canceled>() {
                return Err(err);
            }
            std::thread::sleep(Duration::from_millis(400));
        }
        unreachable!()
    }

    /// Lends the caller's slot to the workers. The first file to fail gives the reason.
    pub fn batch(&self, label: &'static str, files: &[(PathBuf, FileSpec)]) -> Result<()> {
        self.leave();
        let next = AtomicUsize::new(0);
        let count = AtomicUsize::new(0);
        let failure: Mutex<Option<Error>> = Mutex::default();
        let len = files.len();
        (self.report)(Progress::Preparing(label, 0, len));
        let failed = || failure.lock().unwrap().is_some();
        let work = || {
            while !failed() {
                let Some((path, spec)) = files.get(next.fetch_add(1, Relaxed)) else {
                    break;
                };
                if let Err(err) = self.fetch_with_retry(path, spec, &failed) {
                    let name = path.file_name().unwrap().to_string_lossy();
                    let mut failure = failure.lock().unwrap();
                    if failure.as_ref().is_none_or(|first| first.is::<Canceled>()) {
                        *failure = Some(err.context(format!("{label} • {name}")));
                    }
                    break;
                }
                let done = count.fetch_add(1, Relaxed) + 1;
                if done.is_multiple_of(8) || done == len {
                    (self.report)(Progress::Preparing(label, done, len));
                }
            }
        };
        let workers = len.min(self.session.map_or(1, Session::workers));
        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..workers).map(|_| scope.spawn(work)).collect();
            let ended: Vec<_> = handles.into_iter().map(|h| h.join()).collect();
            ensure!(ended.iter().all(|e| e.is_ok()), i18n::INSTALLER_FAILED);
            Ok(())
        })?;
        if let Some(err) = failure.into_inner().unwrap() {
            return Err(err);
        }
        self.enter()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use launcher_core::coordinator::{Client, Coordinator, Grants, ProjectContext, Projects};
    use launcher_core::library::Draft;
    use launcher_core::queue::{Limits, Stop};
    use launcher_core::tasks::{State, TaskId};
    use std::sync::{Arc, atomic::AtomicBool};

    #[test]
    fn invalid_cache_and_cancellation_preserve_original() -> Result<()> {
        let path = std::env::temp_dir().join(format!(
            "launcher-{}-{}.bin",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        fs::write(&path, b"old")?;
        let cancel = Cancel::default();
        let installer = Installer::new(&cancel, &|_| {});
        let mut spec = FileSpec {
            url: "invalid".into(),
            size: 3,
            hash: Sha1::from(b"new").digest().to_string(),
        };
        assert!(installer.fetch(&path, &spec).is_err());
        assert_eq!(fs::read(&path)?, b"old");
        spec.hash = Sha1::from(b"old").digest().to_string();
        installer.fetch(&path, &spec)?;
        // The SHA-256 of "old".
        spec.hash = "cba06b5736faf67e54b07b561eae94395e774c517a7d910a54369e1263ccfbd4".into();
        installer.fetch(&path, &spec)?;
        spec.hash.replace_range(..1, "0");
        assert!(installer.fetch(&path, &spec).is_err());
        cancel.stop();
        assert!(installer.fetch(&path, &spec).is_err());
        fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn one_writer_per_file_and_waiting_can_be_canceled() -> Result<()> {
        let path = std::env::temp_dir().join(format!("launcher-writer-{}", std::process::id()));
        let cancel = Cancel::default();
        let installer = Installer::new(&cancel, &|_| {});
        let (now, peak) = (AtomicUsize::new(0), AtomicUsize::new(0));
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    for _ in 0..20 {
                        let _writer = installer.writer(&path).unwrap();
                        peak.fetch_max(now.fetch_add(1, Relaxed) + 1, Relaxed);
                        std::thread::yield_now();
                        now.fetch_sub(1, Relaxed);
                    }
                });
            }
        });
        assert_eq!(peak.into_inner(), 1);

        let held = installer.writer(&path)?;
        drop(installer.writer(&path.with_extension("other"))?);
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| installer.writer(&path).is_err());
            cancel.stop();
            assert!(waiting.join().unwrap());
        });
        drop(held);
        Ok(())
    }

    #[test]
    fn a_waiting_consumer_uses_the_published_file() -> Result<()> {
        let path = std::env::temp_dir().join(format!("launcher-fetch-{}", std::process::id()));
        let cancel = Cancel::default();
        let mut installer = Installer::new(&cancel, &|_| {});
        installer.offline = true;
        let spec = FileSpec {
            url: "invalid".into(),
            size: 3,
            hash: Sha1::from(b"new").digest().to_string(),
        };
        let writer = installer.writer(&path)?;
        std::thread::scope(|scope| -> Result<()> {
            let second = scope.spawn(|| installer.fetch(&path, &spec));
            std::thread::sleep(Duration::from_millis(50));
            assert!(!second.is_finished());
            fs::write(&path, b"new")?;
            drop(writer);
            second.join().unwrap()
        })?;
        fs::remove_file(path)?;
        Ok(())
    }

    struct Script<F>(F);

    impl<F: Fn(&Session) -> Result<()> + Send + Sync> launcher_core::play::Games for Script<F> {
        fn play(
            &self,
            _: &launcher_core::Instance,
            _: &launcher_core::jvm::JvmSettings,
            session: &Session,
        ) -> Result<(), Stop> {
            (self.0)(session).map_err(|err| match err.is::<Canceled>() {
                true => Stop::Canceled,
                false => Stop::Failed(format!("{err:#}")),
            })
        }
    }

    /// Runs `script` inside a real Play, with `act` on each report, and returns the last one.
    fn in_play(
        root: &Path,
        act: impl Fn(&Client, TaskId, &Progress),
        script: impl Fn(&Session) -> Result<()> + Send + Sync + 'static,
    ) -> Progress {
        let client = player(root, 1, script);
        let target = client.library().unwrap()[0].target();
        let (tx, rx) = std::sync::mpsc::channel();
        let task = client.play(target, move |p| drop(tx.send(p))).unwrap();
        let mut last = Progress::Running;
        for progress in rx {
            act(&client, task, &progress);
            last = progress;
        }
        last
    }

    /// A client whose library has `count` instances, which all play `script`.
    pub fn player(
        root: &Path,
        count: usize,
        script: impl Fn(&Session) -> Result<()> + Send + Sync + 'static,
    ) -> Client {
        let client = Coordinator::new(
            crate::catalog::PublicCatalogs::default(),
            crate::versions::MojangVersions { root: root.into() },
            NoProjects,
            crate::LibraryStore::new(Ok(root.into())),
            Script(script),
            Limits {
                running: 4,
                waiting: 16,
                passes: 4,
                play: 3,
            },
            Box::new(|job| drop(std::thread::spawn(job))),
        )
        .client("test", Grants::owner());
        client.load_library().unwrap().reply.wait().unwrap();
        let account = client.create_account("Player").unwrap();
        account.reply.wait().unwrap();
        for name in (0..count).map(|n| format!("A{n}")) {
            let draft = Draft {
                name: name.clone(),
                account: None,
                place: None,
                config: launcher_core::config::Configuration::reference(false),
            };
            let new = client.create_instance(&name, draft).unwrap();
            new.reply.wait().unwrap();
        }
        client
    }

    struct NoProjects;

    impl Projects for NoProjects {
        fn search_context(&self, _: i64) -> Option<ProjectContext> {
            None
        }
    }

    /// Answers each request with the next body, always announcing `size` bytes.
    fn serve(size: usize, bodies: Vec<&'static [u8]>) -> (String, std::thread::JoinHandle<()>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for body in bodies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut head = vec![];
                while !head.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    stream.read_exact(&mut byte).unwrap();
                    head.push(byte[0]);
                }
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n"
                );
                stream.write_all(reply.as_bytes()).unwrap();
                stream.write_all(body).unwrap();
            }
        });
        (url, server)
    }

    pub fn folder(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("launcher-{name}-{}", std::process::id()))
    }

    fn spec(url: &str, bytes: &[u8]) -> FileSpec {
        FileSpec {
            url: url.into(),
            size: bytes.len() as u64,
            hash: Sha1::from(bytes).digest().to_string(),
        }
    }

    #[test]
    fn an_interrupted_or_wrong_download_is_retried() {
        let root = folder("retry");
        let (url, server) = serve(8, vec![b"comp", b"tampered", b"complete"]);
        let path = root.join("files/a.bin");
        let files = vec![(path.clone(), spec(&url, b"complete"))];
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"old").unwrap();
        let last = in_play(
            &root,
            |_, _, _| {},
            move |session| {
                let install = Installer::for_play(session, &|_| {});
                install.enter()?;
                install.batch("Files", &files)
            },
        );
        assert!(matches!(last, Progress::Finished), "{last:?}");
        server.join().unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"complete");
        assert_eq!(fs::read_dir(root.join("files")).unwrap().count(), 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_first_failure_survives_a_later_cancel() {
        let root = folder("failure");
        let (url, server) = serve(3, vec![b"bad", b"bad", b"bad"]);
        let store = root.join("files");
        fs::create_dir_all(&store).unwrap();
        fs::write(store.join("good.bin"), b"new").unwrap();
        let mut files = vec![(store.join("broken.bin"), spec(&url, b"new"))];
        files.push((store.join("good.bin"), spec("unused", b"new")));
        let cancel = |client: &Client, task, progress: &Progress| {
            if matches!(progress, Progress::Preparing("Failed", ..)) {
                assert!(client.cancel(task));
            }
        };
        let last = in_play(&root, cancel, move |session| {
            let install = Installer::for_play(session, &|_| {});
            let failed = install.batch("Files", &files).unwrap_err();
            session.report(Progress::Preparing("Failed", 0, 1));
            while !session.cancel().stopped() {
                std::thread::yield_now();
            }
            Err(failed)
        });
        server.join().unwrap();
        let reason = format!("Files • broken.bin: {}", i18n::INVALID_FILE);
        assert!(
            matches!(&last, Progress::Failed(e) if *e == reason),
            "{last:?}"
        );
        assert!(!root.join("files/broken.bin").exists());
        assert_eq!(fs::read(root.join("files/good.bin")).unwrap(), b"new");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn batch_workers_stay_within_their_slots() {
        let root = folder("workers");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        let peak = std::sync::Arc::new(AtomicUsize::new(0));
        let seen = peak.clone();
        let server = std::thread::spawn(move || {
            let now = AtomicUsize::new(0);
            std::thread::scope(|scope| {
                for _ in 0..12 {
                    let (mut stream, _) = listener.accept().unwrap();
                    seen.fetch_max(now.fetch_add(1, Relaxed) + 1, Relaxed);
                    let now = &now;
                    scope.spawn(move || {
                        let _ = stream.read(&mut [0; 4096]).unwrap();
                        std::thread::sleep(Duration::from_millis(30));
                        now.fetch_sub(1, Relaxed);
                        let reply =
                            b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nnew";
                        stream.write_all(reply).unwrap();
                    });
                }
            });
        });
        let file = |n| (root.join(format!("files/{n}.bin")), spec(&url, b"new"));
        let files: Vec<_> = (0..12).map(file).collect();
        let last = in_play(
            &root,
            |_, _, _| {},
            move |session| {
                let install = Installer::for_play(session, &|_| {});
                install.enter()?;
                install.batch("Files", &files)
            },
        );
        assert!(matches!(last, Progress::Finished), "{last:?}");
        server.join().unwrap();
        assert_eq!(peak.load(Relaxed), 3);
        fs::remove_dir_all(root).unwrap();
    }

    /// Answers `/name` with `reply(name, request number)`, each request on its own thread.
    fn serve_each(
        reply: impl Fn(&str, usize) -> &'static [u8] + Send + Sync + 'static,
    ) -> (String, Arc<AtomicUsize>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(AtomicUsize::new(0));
        let (count, reply) = (asked.clone(), Arc::new(reply));
        std::thread::spawn(move || {
            let seen: Arc<Mutex<Vec<String>>> = Arc::default();
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let (seen, count, reply) = (seen.clone(), count.clone(), reply.clone());
                std::thread::spawn(move || {
                    let mut head = [0; 4096];
                    let n = stream.read(&mut head).unwrap();
                    let head = String::from_utf8_lossy(&head[..n]).into_owned();
                    let name = head.split(' ').nth(1).unwrap()[1..].to_string();
                    let number = {
                        let mut seen = seen.lock().unwrap();
                        seen.push(name.clone());
                        seen.iter().filter(|s| **s == name).count()
                    };
                    count.fetch_add(1, Relaxed);
                    let body = reply(&name, number);
                    let head = "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\n";
                    stream.write_all(head.as_bytes()).unwrap();
                    stream.write_all(body).unwrap();
                });
            }
        });
        (url, asked)
    }

    pub fn until(done: impl Fn() -> bool) {
        for _ in 0..1000 {
            if done() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("never happened");
    }

    pub fn state(client: &Client, task: TaskId) -> State {
        let tasks = client.tasks();
        tasks.into_iter().find(|t| t.id == task).unwrap().state
    }

    #[test]
    fn a_pause_during_a_retry_wait_asks_nothing_until_resumed() {
        let root = folder("pause");
        let open = Arc::new(AtomicBool::new(false));
        let gate = open.clone();
        let (url, asked) = serve_each(move |_, number| {
            until(|| gate.load(Relaxed));
            if number == 1 { b"bad" } else { b"new" }
        });
        let path = root.join("files/a.bin");
        let files = vec![(path.clone(), spec(&format!("{url}/a"), b"new"))];
        let act = |client: &Client, task, progress: &Progress| {
            if !matches!(progress, Progress::Preparing("Files", 0, _)) {
                return;
            }
            until(|| asked.load(Relaxed) == 1);
            assert!(client.pause(task));
            assert_eq!(state(client, task), State::Pausing);
            open.store(true, Relaxed);
            until(|| state(client, task) == State::Paused);
            std::thread::sleep(Duration::from_millis(600));
            assert_eq!(state(client, task), State::Paused);
            assert!(asked.load(Relaxed) == 1 && !path.exists());
            assert!(client.resume(task));
        };
        let last = in_play(&root, act, move |session| {
            let report = |progress| session.report(progress);
            let install = Installer::for_play(session, &report);
            install.enter()?;
            install.batch("Files", &files)?;
            install.launch()
        });
        assert_eq!(last, Progress::Finished);
        assert_eq!(asked.load(Relaxed), 2);
        assert_eq!(fs::read(&path).unwrap(), b"new");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_failure_ends_a_paused_batch() {
        let root = folder("pause-failure");
        let open = Arc::new(AtomicBool::new(false));
        let gate = open.clone();
        let (url, asked) = serve_each(move |name, number| {
            if name == "slow" || number == 3 {
                until(|| gate.load(Relaxed));
            }
            b"bad"
        });
        let file = |name: &str| {
            let spec = spec(&format!("{url}/{name}"), b"new");
            (root.join("files").join(name), spec)
        };
        let files = vec![file("broken"), file("slow")];
        let act = |client: &Client, task, progress: &Progress| {
            if matches!(progress, Progress::Preparing("Files", 0, _)) {
                until(|| asked.load(Relaxed) == 4);
                assert!(client.pause(task));
                open.store(true, Relaxed);
            }
        };
        let last = in_play(&root, act, move |session| {
            let report = |progress| session.report(progress);
            let install = Installer::for_play(session, &report);
            install.enter()?;
            install.batch("Files", &files)
        });
        let reason = format!("Files • broken: {}", i18n::INVALID_FILE);
        assert_eq!(last, Progress::Failed(reason));
        assert_eq!(asked.load(Relaxed), 4);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_pause_during_a_long_step_takes_effect_after_it() {
        let root = folder("pause-step");
        let done = Arc::new(AtomicBool::new(false));
        let (end, launched) = (done.clone(), Arc::new(AtomicBool::new(false)));
        let opened = launched.clone();
        let act = |client: &Client, task, progress: &Progress| {
            if matches!(progress, Progress::Preparing("Installer", ..)) {
                assert!(client.pause(task));
                std::thread::sleep(Duration::from_millis(100));
                assert_eq!(state(client, task), State::Pausing);
                done.store(true, Relaxed);
                until(|| state(client, task) == State::Paused);
                assert!(!launched.load(Relaxed));
                assert!(client.resume(task));
            }
        };
        let last = in_play(&root, act, move |session| {
            let install = Installer::for_play(session, &|_| {});
            install.enter()?;
            session.report(Progress::Preparing("Installer", 0, 0));
            until(|| end.load(Relaxed));
            install.step()?;
            install.launch()?;
            opened.store(true, Relaxed);
            Ok(())
        });
        assert_eq!(last, Progress::Finished);
        fs::remove_dir_all(root).unwrap();
    }
}

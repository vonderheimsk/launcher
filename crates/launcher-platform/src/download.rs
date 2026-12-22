use anyhow::{Context, Result, ensure};
use launcher_core::Progress;
use launcher_core::i18n;
use serde::Deserialize;
use sha1_smol::Sha1;
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Condvar, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    time::Duration,
};

#[derive(Clone, Deserialize)]
pub struct FileSpec {
    pub url: String,
    pub sha1: String,
    pub size: u64,
}

/// Files being written by this process. The library lock keeps other launchers out.
static WRITING: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);
static WRITTEN: Condvar = Condvar::new();

/// The only right to write one file. Dropping it lets the next writer in.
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
    cancel: &'a AtomicBool,
    report: &'a (dyn Fn(Progress) + Sync),
}

impl<'a> Installer<'a> {
    pub fn new(cancel: &'a AtomicBool, report: &'a (dyn Fn(Progress) + Sync)) -> Self {
        let client = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(180)))
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_body(Some(Duration::from_secs(30)))
            .build()
            .into();
        Self {
            client,
            offline: false,
            cancel,
            report,
        }
    }

    pub fn running(&self) {
        (self.report)(Progress::Running);
    }

    pub fn check(&self) -> Result<()> {
        ensure!(!self.cancel.load(Relaxed), i18n::SETUP_CANCELED);
        Ok(())
    }

    /// Waits while another task writes this file. Check the file again after
    /// this returns, since that task may have left the wanted content.
    pub(crate) fn writer(&self, path: &Path) -> Result<Writer> {
        let mut writing = WRITING.lock().unwrap();
        loop {
            self.check()?;
            if writing.insert(path.into()) {
                return Ok(Writer(path.into()));
            }
            // The timeout only bounds how long a cancellation goes unnoticed.
            let wait = Duration::from_millis(100);
            writing = WRITTEN.wait_timeout(writing, wait).unwrap().0;
        }
    }

    pub(crate) fn metadata(&self, url: &str) -> Result<Vec<u8>> {
        self.check()?;
        ensure!(!self.offline, i18n::OFFLINE_METADATA);
        let bytes = self
            .client
            .get(url)
            .call()?
            .body_mut()
            .with_config()
            .limit(8 * 1024 * 1024)
            .read_to_vec()?;
        self.check()?;
        Ok(bytes)
    }

    pub fn verified(&self, path: &Path, spec: &FileSpec) -> Result<bool> {
        self.check()?;
        if let Ok(mut file) = File::open(path)
            && file.metadata()?.len() == spec.size
        {
            let mut hash = Sha1::new();
            let mut buf = [0; 65536];
            loop {
                self.check()?;
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hash.update(&buf[..n]);
            }
            return Ok(hash.digest().to_string() == spec.sha1);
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
        let mut response = self.client.get(&spec.url).call()?;
        let mut reader = response.body_mut().as_reader().take(spec.size + 1);
        let mut out = File::create(&tmp)?;
        let mut hash = Sha1::new();
        let mut buf = [0; 65536];
        let mut total = 0;
        loop {
            self.check()?;
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
            out.write_all(&buf[..n])?;
            total += n as u64;
        }
        drop(out);
        ensure!(
            total == spec.size && hash.digest().to_string() == spec.sha1,
            i18n::INVALID_FILE
        );
        fs::rename(tmp, path)?;
        Ok(())
    }

    pub fn batch(&self, label: &'static str, files: &[(PathBuf, FileSpec)]) -> Result<()> {
        let count = AtomicUsize::new(0);
        let stopped = AtomicBool::new(false);
        let len = files.len();
        (self.report)(Progress::Preparing(label, 0, len));
        std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for start in 0..len.min(8) {
                let count = &count;
                let stopped = &stopped;
                handles.push(scope.spawn(move || -> Result<()> {
                    for (path, spec) in files.iter().skip(start).step_by(8) {
                        if stopped.load(Relaxed) {
                            break;
                        }
                        for attempt in 0..3 {
                            if let Err(err) = self.fetch(path, spec) {
                                if self.offline || attempt == 2 || self.cancel.load(Relaxed) {
                                    stopped.store(true, Relaxed);
                                    return Err(err).with_context(|| {
                                        format!(
                                            "{} • {}",
                                            label,
                                            path.file_name().unwrap().to_string_lossy()
                                        )
                                    });
                                }
                                std::thread::sleep(Duration::from_millis(400));
                            } else {
                                break;
                            }
                        }
                        let done = count.fetch_add(1, Relaxed) + 1;
                        if done.is_multiple_of(8) || done == len {
                            (self.report)(Progress::Preparing(label, done, len));
                        }
                    }
                    Ok(())
                }));
            }
            for handle in handles {
                handle
                    .join()
                    .map_err(|_| anyhow::anyhow!(i18n::INSTALLER_FAILED))??;
            }
            self.check()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let cancel = AtomicBool::new(false);
        let installer = Installer::new(&cancel, &|_| {});
        let mut spec = FileSpec {
            url: "invalid".into(),
            size: 3,
            sha1: Sha1::from(b"new").digest().to_string(),
        };
        assert!(installer.fetch(&path, &spec).is_err());
        assert_eq!(fs::read(&path)?, b"old");
        spec.sha1 = Sha1::from(b"old").digest().to_string();
        installer.fetch(&path, &spec)?;
        cancel.store(true, Relaxed);
        assert!(installer.fetch(&path, &spec).is_err());
        fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn one_writer_per_file_and_waiting_can_be_canceled() -> Result<()> {
        let path = std::env::temp_dir().join(format!("launcher-writer-{}", std::process::id()));
        let cancel = AtomicBool::new(false);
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
        // Another file does not wait.
        drop(installer.writer(&path.with_extension("other"))?);
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| installer.writer(&path).is_err());
            cancel.store(true, Relaxed);
            assert!(waiting.join().unwrap());
        });
        drop(held);
        Ok(())
    }

    #[test]
    fn a_waiting_consumer_uses_the_published_file() -> Result<()> {
        let path = std::env::temp_dir().join(format!("launcher-fetch-{}", std::process::id()));
        let cancel = AtomicBool::new(false);
        // Offline proves that the second consumer never downloads.
        let mut installer = Installer::new(&cancel, &|_| {});
        installer.offline = true;
        let spec = FileSpec {
            url: "invalid".into(),
            size: 3,
            sha1: Sha1::from(b"new").digest().to_string(),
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
}

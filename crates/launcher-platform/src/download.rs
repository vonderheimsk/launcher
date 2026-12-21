use anyhow::{Context, Result, ensure};
use launcher_core::Progress;
use serde::Deserialize;
use sha1_smol::Sha1;
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    time::Duration,
};

#[derive(Clone, Deserialize)]
pub struct FileSpec {
    pub url: String,
    pub sha1: String,
    pub size: u64,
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
        ensure!(!self.cancel.load(Relaxed), "Setup canceled.");
        Ok(())
    }

    pub(crate) fn metadata(&self, url: &str) -> Result<Vec<u8>> {
        self.check()?;
        ensure!(!self.offline, "Metadata unavailable offline.");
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
        ensure!(!self.offline, "Missing or invalid cached file.");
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
            "The file is incomplete or invalid."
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
                    .map_err(|_| anyhow::anyhow!("The installer failed."))??;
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
}

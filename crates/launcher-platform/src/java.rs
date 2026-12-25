//! Finds or installs the Java of an instance.
use crate::download::{Canceled, FileSpec, Installer};
use crate::endpoints;
use anyhow::{Context, Result, bail, ensure};
use launcher_core::{
    config::{Java, Overrides},
    i18n,
    java::{MAJORS, Mismatch, temurin_major},
    queue::Cancel,
};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::channel,
    time::{Duration, Instant},
};

/// They would add options that no screen shows. `_JAVA_OPTIONS` even wins over the command line.
pub(crate) const VARIABLES: [&str; 3] = ["_JAVA_OPTIONS", "JAVA_TOOL_OPTIONS", "JDK_JAVA_OPTIONS"];
/// More than any published runtime takes on the disk.
const LARGEST: u64 = 1 << 30;
const PAGE: usize = 20;

/// Marks a Java that the user has to accept first.
#[derive(Debug)]
pub(crate) struct Ask(pub Mismatch);

impl std::fmt::Display for Ask {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0.message())
    }
}

impl std::error::Error for Ask {}

#[derive(Deserialize)]
struct Runtime {
    files: BTreeMap<String, Entry>,
}
#[derive(Deserialize)]
struct Entry {
    downloads: Option<RuntimeDownload>,
}
#[derive(Deserialize)]
struct RuntimeDownload {
    raw: FileSpec,
}
#[derive(Deserialize)]
struct Names {
    releases: Vec<String>,
}
#[derive(Deserialize)]
struct Release {
    binaries: Vec<Binary>,
}
#[derive(Deserialize)]
struct Binary {
    package: Package,
}
#[derive(Deserialize)]
struct Package {
    link: String,
    checksum: String,
    size: u64,
}

/// Asks before it downloads anything. `needed` is the major that Minecraft asks for.
pub(crate) fn resolve(
    root: &Path,
    own: &Overrides,
    needed: u8,
    install: &Installer,
) -> Result<PathBuf> {
    let accept = |found| match Mismatch::between(needed, found) {
        Some(mismatch) if own.java_accepted != Some(mismatch) => bail!(Ask(mismatch)),
        _ => Ok(()),
    };
    let Some(java) = own.own_java() else {
        return managed(root, needed, install);
    };
    java.check().map_err(anyhow::Error::msg)?;
    match java {
        Java::Automatic => managed(root, needed, install),
        Java::Distribution { version, .. } => {
            accept(temurin_major(version).context(i18n::INVALID_JAVA)?)?;
            temurin(root, version, install)
        }
        Java::Local(path) => {
            let path = PathBuf::from(path);
            accept(probe(&path, install.cancel())?)?;
            Ok(path)
        }
    }
}

/// Mojang's own build, checked file by file every time.
pub(crate) fn managed(root: &Path, major: u8, install: &Installer) -> Result<PathBuf> {
    let list = root.join(format!("metadata/java{major}.json"));
    let spec = endpoints::java_manifest(major).context(i18n::INVALID_JAVA)?;
    install.batch(i18n::JAVA_METADATA, &[(list.clone(), spec)])?;
    let runtime: Runtime = serde_json::from_slice(&fs::read(list)?)?;
    let dir = root.join(format!("java{major}"));
    let mut files = Vec::new();
    for (name, entry) in runtime.files {
        let path = dir.join(name);
        match entry.downloads {
            Some(downloads) => files.push((path, downloads.raw)),
            None => fs::create_dir_all(path)?,
        }
    }
    install.batch(i18n::java_label(major), &files)?;
    Ok(dir.join("bin/java.exe"))
}

fn missing(err: &anyhow::Error) -> bool {
    matches!(err.downcast_ref(), Some(ureq::Error::StatusCode(404)))
}

/// Newest first within each major, with the newest major first.
pub(crate) fn versions(install: &Installer) -> Result<Vec<String>> {
    let mut versions = vec![];
    for major in MAJORS.into_iter().rev() {
        for page in 0.. {
            let bytes = install.metadata(&endpoints::temurin_names(major, page));
            // The page after a full last one does not exist.
            let bytes = match bytes {
                Err(err) if page > 0 && missing(&err) => break,
                bytes => bytes.context(i18n::JAVA_LIST_FAILED)?,
            };
            let names: Names = serde_json::from_slice(&bytes).context(i18n::JAVA_LIST_FAILED)?;
            let count = names.releases.len();
            let found = names.releases.iter().filter_map(|name| {
                let version = name.strip_prefix("jdk-")?;
                (temurin_major(version) == Some(major)).then(|| version.to_owned())
            });
            versions.extend(found);
            if count < PAGE {
                break;
            }
        }
    }
    ensure!(!versions.is_empty(), i18n::JAVA_LIST_FAILED);
    Ok(versions)
}

/// One complete folder per version, shared by every instance.
fn temurin(root: &Path, version: &str, install: &Installer) -> Result<PathBuf> {
    let dir = root.join("java").join(format!("temurin-{version}"));
    let java = dir.join("bin/java.exe");
    if java.is_file() {
        return Ok(java);
    }
    let bytes = install.metadata(&endpoints::temurin_release(version));
    let bytes = bytes.map_err(|err| match err.is::<Canceled>() {
        true => err,
        false => err.context(i18n::JAVA_UNAVAILABLE),
    })?;
    let release: Release = serde_json::from_slice(&bytes).context(i18n::JAVA_UNAVAILABLE)?;
    let [Binary { package }] = &release.binaries[..] else {
        bail!(i18n::JAVA_UNAVAILABLE);
    };
    let digest = package.checksum.len() == 64
        && package.checksum.bytes().all(|b| b.is_ascii_hexdigit())
        && package.link.starts_with(endpoints::TEMURIN_FILES);
    ensure!(
        digest && (1..LARGEST).contains(&package.size),
        i18n::JAVA_ARCHIVE
    );
    let spec = FileSpec {
        url: package.link.clone(),
        hash: package.checksum.to_ascii_lowercase(),
        size: package.size,
    };
    let zip = root.join("java").join(format!("temurin-{version}.zip"));
    let major = temurin_major(version).context(i18n::INVALID_JAVA)?;
    install.batch(i18n::java_label(major), &[(zip.clone(), spec)])?;
    let _writer = install.exclusive(&dir)?;
    if !java.is_file() {
        unpack(&zip, &dir, major, install)?;
    }
    // The folder is complete, so a leftover only takes space.
    let _ = fs::remove_file(zip);
    Ok(java)
}

/// Publishes the folder with one rename, only after its Java answered.
fn unpack(zip: &Path, dir: &Path, major: u8, install: &Installer) -> Result<()> {
    let mut stage = dir.as_os_str().to_owned();
    stage.push(".part");
    let stage = PathBuf::from(stage);
    let clear = || match fs::remove_dir_all(&stage) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    };
    clear()?;
    let done = extract(zip, &stage, install).and_then(|()| {
        let found = probe(&stage.join("bin/java.exe"), install.cancel())?;
        ensure!(found == major, i18n::JAVA_ARCHIVE);
        Ok(fs::rename(&stage, dir)?)
    });
    if done.is_err() {
        let _ = clear();
    }
    done
}

/// The archive has one folder at its root, which is left out.
fn extract(zip: &Path, stage: &Path, install: &Installer) -> Result<()> {
    let mut archive = zip::ZipArchive::new(File::open(zip)?).context(i18n::JAVA_ARCHIVE)?;
    let mut left = LARGEST;
    let mut top = None;
    for index in 0..archive.len() {
        // Others may wait for this Java, so a pause waits until it is ready.
        install.check()?;
        let mut entry = archive.by_index(index).context(i18n::JAVA_ARCHIVE)?;
        let name = entry.enclosed_name().context(i18n::JAVA_ARCHIVE)?;
        ensure!(!entry.is_symlink(), i18n::JAVA_ARCHIVE);
        let mut parts = name.components();
        let first = parts.next().map(|part| part.as_os_str().to_owned());
        ensure!(
            first.is_some() && *top.get_or_insert(first.clone()) == first,
            i18n::JAVA_ARCHIVE
        );
        let path = stage.join(parts.as_path());
        if entry.is_dir() {
            fs::create_dir_all(path)?;
            continue;
        }
        ensure!(path != stage, i18n::JAVA_ARCHIVE);
        fs::create_dir_all(path.parent().unwrap())?;
        let mut file = File::create_new(path)?;
        let size = io::copy(&mut (&mut entry).take(left + 1), &mut file);
        let size = size.context(i18n::JAVA_ARCHIVE)?;
        left = left.checked_sub(size).context(i18n::JAVA_ARCHIVE)?;
    }
    Ok(())
}

/// Runs the executable and returns its major. The reasons never include the path.
pub(crate) fn probe(java: &Path, cancel: &Cancel) -> Result<u8> {
    probe_within(java, cancel, Duration::from_secs(10))
}

fn probe_within(java: &Path, cancel: &Cancel, limit: Duration) -> Result<u8> {
    ensure!(java.is_file(), i18n::JAVA_MISSING);
    let mut cmd = Command::new(java);
    cmd.args(["-XshowSettings:properties", "-version"])
        .env_remove(crate::catalog::KEY)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    for name in VARIABLES {
        cmd.env_remove(name);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd.spawn().context(i18n::JAVA_NOT_JAVA)?;
    let output = child.stderr.take().unwrap();
    let (send, answer) = channel();
    // A full pipe would stop the process.
    std::thread::spawn(move || {
        let mut text = vec![];
        let _ = output.take(256 * 1024).read_to_end(&mut text);
        let _ = send.send(text);
    });
    let until = Instant::now() + limit;
    let mut stop = |reason: anyhow::Error| {
        let _ = child.kill();
        let _ = child.wait();
        Err(reason)
    };
    let text = loop {
        // The answer ends when the process closes its output.
        match answer.recv_timeout(Duration::from_millis(50)) {
            Ok(text) => break text,
            Err(_) if cancel.stopped() => return stop(Canceled.into()),
            Err(_) if Instant::now() >= until => {
                return stop(anyhow::Error::msg(i18n::JAVA_SILENT));
            }
            Err(_) => {}
        }
    };
    while child.try_wait()?.is_none() {
        if Instant::now() >= until {
            let _ = child.kill();
            let _ = child.wait();
            bail!(i18n::JAVA_SILENT);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    read_major(&String::from_utf8_lossy(&text))
}

fn read_major(text: &str) -> Result<u8> {
    let value = |key: &str| {
        let mut pairs = text.lines().filter_map(|line| line.split_once('='));
        let pair = pairs.find(|(name, _)| name.trim() == key);
        pair.map(|(_, value)| value.trim())
    };
    let version = value("java.specification.version").context(i18n::JAVA_NOT_JAVA)?;
    let major = version.strip_prefix("1.").unwrap_or(version).parse();
    let major = major.context(i18n::JAVA_NOT_JAVA)?;
    ensure!(value("os.arch") == Some("amd64"), i18n::JAVA_NOT_64);
    Ok(major)
}

#[cfg(test)]
mod tests {
    use super::*;
    use launcher_core::java::TEMURIN;
    use std::io::Write;

    fn folder(name: &str) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("launcher-java-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn own(java: Java, java_accepted: Option<Mismatch>) -> Overrides {
        Overrides {
            java: Some(java),
            java_accepted,
            ..Default::default()
        }
    }

    fn version(version: &str) -> Java {
        Java::Distribution {
            name: TEMURIN.into(),
            version: version.into(),
        }
    }

    #[test]
    fn the_answer_of_java_is_read_or_refused() {
        let text = |version: &str, arch: &str| {
            format!(
                "Property settings:\r\n    java.specification.version = {version}\r\n    os.arch = {arch}\r\n    x = a=b\r\n"
            )
        };
        for (text, expected) in [
            (text("21", "amd64"), Ok(21)),
            (text("1.8", "amd64"), Ok(8)),
            (text("21", "x86"), Err(i18n::JAVA_NOT_64)),
            (text("21", "aarch64"), Err(i18n::JAVA_NOT_64)),
            (text("next", "amd64"), Err(i18n::JAVA_NOT_JAVA)),
            (String::new(), Err(i18n::JAVA_NOT_JAVA)),
        ] {
            let major = read_major(&text).map_err(|err| err.to_string());
            assert_eq!(major, expected.map_err(String::from), "{text}");
        }
    }

    #[test]
    fn another_major_asks_before_any_download() -> Result<()> {
        let root = folder("ask");
        let cancel = Cancel::default();
        let mut install = Installer::new(&cancel, &|_| {});
        install.offline = true;
        let pair = |needed, found| Mismatch::between(needed, found);
        for (chosen, accepted, asks) in [
            ("17.0.13+11", None, pair(21, 17)),
            ("25+36", None, pair(21, 25)),
            // Accepted for another pair.
            ("25+36", pair(21, 17), pair(21, 25)),
            ("17.0.13+11", pair(25, 17), pair(21, 17)),
            ("17.0.13+11", pair(21, 17), None),
            ("21.0.5+11", None, None),
        ] {
            let err = resolve(&root, &own(version(chosen), accepted), 21, &install).unwrap_err();
            let asked = err.downcast_ref().map(|Ask(mismatch)| *mismatch);
            assert_eq!(asked, asks, "{chosen} {accepted:?} {err:#}");
            assert_eq!(fs::read_dir(&root)?.count(), 0);
        }
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn a_file_that_is_not_java_is_refused() -> Result<()> {
        let root = folder("false");
        let java = root.join("java.exe");
        let cancel = Cancel::default();
        let refused = || probe(&java, &cancel).unwrap_err().to_string();
        assert_eq!(refused(), i18n::JAVA_MISSING);
        fs::create_dir(&java)?;
        assert_eq!(refused(), i18n::JAVA_MISSING);
        fs::remove_dir(&java)?;
        fs::write(&java, "text")?;
        assert_eq!(refused(), i18n::JAVA_NOT_JAVA);
        // A real program that knows nothing about Java.
        fs::copy(std::env::current_exe()?, &java)?;
        assert_eq!(refused(), i18n::JAVA_NOT_JAVA);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn a_bad_archive_publishes_nothing() -> Result<()> {
        let root = folder("zip");
        let (zip, dir) = (root.join("a.zip"), root.join("temurin"));
        let cancel = Cancel::default();
        let install = Installer::new(&cancel, &|_| {});
        let write = |names: &[&str]| -> Result<()> {
            let mut archive = zip::ZipWriter::new(File::create(&zip)?);
            for name in names {
                archive.start_file(*name, zip::write::SimpleFileOptions::default())?;
                archive.write_all(b"text")?;
            }
            archive.finish()?;
            Ok(())
        };
        for names in [
            &["jdk/bin/java.exe", "../outside.txt"][..],
            &["jdk/bin/java.exe", "/outside.txt"],
            &["jdk/bin/java.exe", "C:/outside.txt"],
            &["jdk/bin/java.exe", "other/a.txt"],
            &["jdk/a.txt"],
            &["java.exe"],
            // It extracts, and then does not answer as Java.
            &["jdk/bin/java.exe"],
        ] {
            write(names)?;
            assert!(unpack(&zip, &dir, 21, &install).is_err(), "{names:?}");
            assert_eq!(fs::read_dir(&root)?.count(), 1, "{names:?}");
        }
        fs::write(&zip, "damaged")?;
        assert!(unpack(&zip, &dir, 21, &install).is_err());

        // What an interrupted run left behind is replaced.
        write(&["jdk/bin/java.exe", "jdk/release"])?;
        let stage = root.join("stage");
        extract(&zip, &stage, &install)?;
        assert_eq!(fs::read(stage.join("bin/java.exe"))?, b"text");
        assert!(stage.join("release").is_file());
        fs::rename(&stage, root.join("temurin.part"))?;
        assert!(unpack(&zip, &dir, 21, &install).is_err());
        cancel.stop();
        let err = unpack(&zip, &dir, 21, &install).unwrap_err();
        assert!(err.is::<Canceled>());
        assert_eq!(fs::read_dir(&root)?.count(), 1);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    #[ignore = "Requires a program that never ends in B03_SILENT, named java.exe"]
    fn a_silent_program_is_closed() -> Result<()> {
        let java = PathBuf::from(std::env::var("B03_SILENT")?);
        let cancel = Cancel::default();
        let begun = Instant::now();
        let limit = Duration::from_millis(500);
        let err = probe_within(&java, &cancel, limit).unwrap_err();
        assert_eq!(err.to_string(), i18n::JAVA_SILENT);
        assert!(begun.elapsed() < Duration::from_secs(5));
        cancel.stop();
        assert!(probe(&java, &cancel).unwrap_err().is::<Canceled>());
        // It is really closed, so the file can be replaced.
        let moved = java.with_extension("moved");
        fs::rename(&java, &moved)?;
        fs::rename(&moved, &java)?;
        Ok(())
    }

    #[test]
    #[ignore = "Downloads two Temurin versions to a disposable B03_TEST_ROOT"]
    fn a_temurin_version_is_installed_once() -> Result<()> {
        let root = PathBuf::from(std::env::var("B03_TEST_ROOT")?);
        let cancel = Cancel::default();
        let mut install = Installer::new(&cancel, &|_| {});
        let list = versions(&install)?;
        println!("{} versions: {list:?}", list.len());
        for (chosen, needed) in [("21.0.5+11", 21), ("17.0.13+11", 17)] {
            assert!(list.iter().any(|version| version == chosen));
            let own = own(version(chosen), None);
            install.offline = false;
            let first = resolve(&root, &own, needed, &install)?;
            assert_eq!(probe(&first, &cancel)?, needed);
            // The second instance does not need a connection.
            install.offline = true;
            assert_eq!(resolve(&root, &own, needed, &install)?, first);
            let local = Java::Local(first.to_string_lossy().into());
            let own = Overrides {
                java: Some(local),
                ..Default::default()
            };
            assert_eq!(resolve(&root, &own, needed, &install)?, first);
        }
        let names: Vec<_> = fs::read_dir(root.join("java"))?
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
        Ok(())
    }
}

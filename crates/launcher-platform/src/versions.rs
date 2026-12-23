use crate::download::Installer;
use crate::java;
use anyhow::{Context, Result, ensure};
use launcher_core::metadata::{GAME_VERSION, JAVA_MAJOR};
use launcher_core::queue::Cancel;
use launcher_core::versions::{Kind, Version};
use launcher_core::{coordinator, i18n};
use serde::Deserialize;
use sha1_smol::Sha1;
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

pub use launcher_core::versions::Catalog;

const MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const CACHE: &str = "metadata/version_manifest_v2.json";

#[derive(Deserialize)]
struct Manifest {
    versions: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    #[serde(rename = "type")]
    channel: String,
    sha1: String,
    url: String,
}

pub(super) fn digest(value: &str) -> bool {
    value.len() == 40 && value.bytes().all(|c| c.is_ascii_hexdigit())
}

fn parse(bytes: &[u8]) -> Result<Vec<Entry>> {
    let manifest: Manifest = serde_json::from_slice(bytes)?;
    ensure!(!manifest.versions.is_empty(), i18n::EMPTY_CATALOG);
    let mut seen = HashSet::new();
    for entry in &manifest.versions {
        ensure!(
            !entry.id.is_empty()
                && !entry.id.chars().any(char::is_control)
                && seen.insert(&entry.id)
                && digest(&entry.sha1)
                && entry.url.starts_with(&format!(
                    "https://piston-meta.mojang.com/v1/packages/{}/",
                    entry.sha1
                )),
            i18n::INVALID_ENTRY
        );
    }
    Ok(manifest.versions)
}

/// The caller must hold the `Writer` for `path`.
fn publish(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension("part");
    fs::write(&tmp, bytes)?;
    fs::rename(tmp, path)?;
    Ok(())
}

fn refresh(root: &Path, install: &Installer) -> Result<Vec<Entry>> {
    let _writer = install.writer(&root.join(CACHE))?;
    download(root, install)
}

fn download(root: &Path, install: &Installer) -> Result<Vec<Entry>> {
    accept(root, &install.metadata(MANIFEST)?)
}

fn accept(root: &Path, bytes: &[u8]) -> Result<Vec<Entry>> {
    let entries = parse(bytes)?;
    publish(&root.join(CACHE), bytes)?;
    Ok(entries)
}

fn cached(root: &Path) -> Result<Vec<Entry>> {
    parse(&fs::read(root.join(CACHE))?)
}

pub struct MojangVersions {
    pub root: PathBuf,
}

impl coordinator::Versions for MojangVersions {
    fn listed(&self, id: &str) -> bool {
        id == launcher_core::GAME || self.root.join(CACHE).is_file()
    }

    fn load(&self, cancel: &Cancel) -> Result<Catalog, String> {
        load(&self.root, &Installer::new(cancel, &|_| {})).map_err(|e| e.to_string())
    }

    fn check(&self, id: &str, cancel: &Cancel) -> Result<(), String> {
        let install = Installer::new(cancel, &|_| {});
        crate::vanilla::check_version(&self.root, id, &install).map_err(|e| e.to_string())
    }

    fn needed_java(&self, id: &str) -> Option<u8> {
        if id == GAME_VERSION {
            return Some(JAVA_MAJOR);
        }
        let entries = cached(&self.root).ok()?;
        let entry = entries.into_iter().find(|e| e.id == id)?;
        crate::vanilla::needed_java(&saved(&self.root, &entry)?)
    }

    fn java(&self, cancel: &Cancel) -> Result<Vec<String>, String> {
        java::versions(&Installer::new(cancel, &|_| {})).map_err(|e| e.to_string())
    }

    fn check_java(&self, path: &str) -> Result<(), String> {
        let found = java::probe(Path::new(path), &Cancel::default());
        found.map(drop).map_err(|e| e.to_string())
    }
}

fn load(root: &Path, install: &Installer) -> Result<Catalog> {
    let (entries, from_cache) = match refresh(root, install) {
        Ok(entries) => (entries, false),
        Err(err) => (
            cached(root).map_err(|_| err.context(i18n::CATALOG_FAILED))?,
            true,
        ),
    };
    let versions = entries
        .into_iter()
        .map(|e| Version {
            kind: Kind::classify(&e.id, &e.channel),
            id: e.id,
        })
        .collect();
    Ok(Catalog {
        versions,
        cached: from_cache,
    })
}

// Never build paths from version IDs. Use the validated digest.
fn place(root: &Path, entry: &Entry) -> PathBuf {
    let name = format!("{}.json", entry.sha1);
    root.join("metadata/versions").join(name)
}

fn valid(bytes: &[u8], entry: &Entry) -> bool {
    Sha1::from(bytes).digest().to_string() == entry.sha1
}

fn saved(root: &Path, entry: &Entry) -> Option<Vec<u8>> {
    let bytes = fs::read(place(root, entry)).ok()?;
    valid(&bytes, entry).then_some(bytes)
}

pub(super) fn game(root: &Path, id: &str, install: &Installer) -> Result<Vec<u8>> {
    let entries = cached(root).or_else(|_| {
        let _writer = install.writer(&root.join(CACHE))?;
        cached(root).or_else(|_| download(root, install))
    })?;
    let entry = entries
        .into_iter()
        .find(|e| e.id == id)
        .with_context(|| i18n::absent_version(id))?;
    if let Some(bytes) = saved(root, &entry) {
        return Ok(bytes);
    }
    let path = place(root, &entry);
    let _writer = install.writer(&path)?;
    if let Some(bytes) = saved(root, &entry) {
        return Ok(bytes);
    }
    let bytes = install
        .metadata(&entry.url)
        .with_context(|| i18n::metadata_unavailable(id))?;
    ensure!(valid(&bytes, &entry), i18n::invalid_metadata(id));
    publish(&path, &bytes)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_bad_manifest() {
        for bytes in [
            r#"{"versions":[]}"#,
            r#"{"versions":[{"id":"1","type":"snapshot","sha1":"../","url":"https://example.com"}]}"#,
        ] {
            assert!(parse(bytes.as_bytes()).is_err());
        }
    }

    fn folder(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("launcher-{name}-{}", std::process::id()))
    }

    fn manifest(id: &str, sha1: &str) -> Vec<u8> {
        format!(
            r#"{{"versions":[{{"id":"{id}","type":"release","sha1":"{sha1}","url":"https://piston-meta.mojang.com/v1/packages/{sha1}/{id}.json"}}]}}"#
        )
        .into_bytes()
    }

    #[test]
    fn failures_keep_the_saved_list() -> Result<()> {
        let root = folder("list");
        let cancel = Cancel::default();
        let mut offline = Installer::new(&cancel, &|_| {});
        offline.offline = true;
        assert!(load(&root, &offline).is_err());
        let versions = MojangVersions { root: root.clone() };
        let listed = |id| coordinator::Versions::listed(&versions, id);
        assert!(!listed("1.20.6") && listed(launcher_core::GAME));

        let good = manifest("1.20.6", &"a".repeat(40));
        accept(&root, &good)?;
        assert!(listed("1.20.6"));
        assert!(accept(&root, br#"{"versions":[]}"#).is_err());
        assert_eq!(fs::read(root.join(CACHE))?, good);
        let copy = load(&root, &offline)?;
        assert!(copy.cached && copy.versions[0].id == "1.20.6");
        assert_eq!(fs::read_dir(root.join("metadata"))?.count(), 1);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn a_reader_never_sees_a_partial_list() -> Result<()> {
        let root = folder("readers");
        let lists = ["1.20.6", "1.21"].map(|id| manifest(id, &"b".repeat(40)));
        accept(&root, &lists[0])?;
        let cancel = Cancel::default();
        let install = Installer::new(&cancel, &|_| {});
        std::thread::scope(|scope| {
            for list in &lists {
                scope.spawn(|| {
                    for _ in 0..50 {
                        let _writer = install.writer(&root.join(CACHE)).unwrap();
                        accept(&root, list).unwrap();
                    }
                });
            }
            for _ in 0..200 {
                assert_eq!(cached(&root).unwrap().len(), 1);
            }
        });
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn a_check_and_play_share_one_download() -> Result<()> {
        let root = folder("shared");
        let sha1 = Sha1::from(b"game").digest().to_string();
        accept(&root, &manifest("1.20.6", &sha1))?;
        let cancel = Cancel::default();
        let mut install = Installer::new(&cancel, &|_| {});
        install.offline = true;
        let path = root.join(format!("metadata/versions/{sha1}.json"));
        let writer = install.writer(&path)?;
        std::thread::scope(|scope| -> Result<()> {
            let second = scope.spawn(|| game(&root, "1.20.6", &install));
            std::thread::sleep(std::time::Duration::from_millis(50));
            assert!(!second.is_finished());
            publish(&path, b"game")?;
            drop(writer);
            assert_eq!(second.join().unwrap()?, b"game");
            Ok(())
        })?;
        let versions = MojangVersions { root: root.clone() };
        let needed = |id| coordinator::Versions::needed_java(&versions, id);
        assert_eq!((needed(GAME_VERSION), needed("1.20.6")), (Some(21), None));
        let text = br#"{"javaVersion":{"component":"x","majorVersion":25}}"#;
        let sha1 = Sha1::from(text).digest().to_string();
        accept(&root, &manifest("26.1", &sha1))?;
        assert_eq!(needed("26.1"), None);
        let path = root.join(format!("metadata/versions/{sha1}.json"));
        publish(&path, text)?;
        assert_eq!((needed("26.1"), needed("26.2")), (Some(25), None));
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    #[ignore = "Reads the live Minecraft manifest into a disposable M322_TEST_ROOT"]
    fn compare_catalog() -> Result<()> {
        let root = std::path::PathBuf::from(std::env::var("M322_TEST_ROOT")?);
        let cancel = Cancel::default();
        let live = load(&root, &Installer::new(&cancel, &|_| {}))?;
        assert!(!live.cached);
        let mut offline = Installer::new(&cancel, &|_| {});
        offline.offline = true;
        let copy = load(&root, &offline)?;
        assert!(copy.cached);
        let raw: serde_json::Value = serde_json::from_slice(&fs::read(root.join(CACHE))?)?;
        for data in [&live, &copy] {
            assert!(
                data.versions
                    .iter()
                    .map(|v| v.id.as_str())
                    .eq(raw["versions"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|v| v["id"].as_str().unwrap()))
            );
        }
        for k in [
            Kind::Release,
            Kind::Snapshot,
            Kind::PreRelease,
            Kind::Candidate,
            Kind::Alpha,
            Kind::Beta,
            Kind::Other,
        ] {
            println!(
                "{k:?} {}",
                live.versions.iter().filter(|v| v.kind == k).count()
            );
        }
        Ok(())
    }
}

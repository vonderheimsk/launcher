use crate::download::Installer;
use anyhow::{Context, Result, ensure};
use launcher_core::versions::{Kind, Version};
use serde::Deserialize;
use sha1_smol::Sha1;
use std::{collections::HashSet, fs, path::Path, sync::atomic::AtomicBool};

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
    ensure!(!manifest.versions.is_empty(), "Empty Minecraft catalog.");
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
            "Invalid Minecraft catalog entry."
        );
    }
    Ok(manifest.versions)
}

fn publish(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension("part");
    fs::write(&tmp, bytes)?;
    fs::rename(tmp, path)?;
    Ok(())
}

fn refresh(root: &Path, install: &Installer) -> Result<Vec<Entry>> {
    let bytes = install.metadata(MANIFEST)?;
    let entries = parse(&bytes)?;
    publish(&root.join(CACHE), &bytes)?;
    Ok(entries)
}

fn cached(root: &Path) -> Result<Vec<Entry>> {
    parse(&fs::read(root.join(CACHE))?)
}

pub struct Catalog {
    pub versions: Vec<Version>,
    pub cached: bool,
}

pub fn catalog(root: &Path) -> Result<Catalog> {
    let cancel = AtomicBool::new(false);
    load(root, &Installer::new(&cancel, &|_| {}))
}

fn load(root: &Path, install: &Installer) -> Result<Catalog> {
    let (entries, from_cache) = match refresh(root, install) {
        Ok(entries) => (entries, false),
        Err(err) => (
            cached(root).map_err(|_| {
                err.context(
                    "Could not load the Minecraft catalog. Check your connection and retry.",
                )
            })?,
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

// Only the validated digest is used as a cache key. Version IDs can contain spaces.
pub(super) fn game(root: &Path, id: &str, install: &Installer) -> Result<Vec<u8>> {
    let entries = cached(root).or_else(|_| refresh(root, install))?;
    let entry = entries.into_iter().find(|e| e.id == id).with_context(|| {
        format!("Minecraft {id} is absent from this catalog. Refresh Versions.")
    })?;
    let path = root
        .join("metadata/versions")
        .join(format!("{}.json", entry.sha1));
    let valid = |bytes: &[u8]| Sha1::from(bytes).digest().to_string() == entry.sha1;
    if let Ok(bytes) = fs::read(&path)
        && valid(&bytes)
    {
        return Ok(bytes);
    }
    let bytes = install
        .metadata(&entry.url)
        .with_context(|| format!("Minecraft {id} metadata is unavailable."))?;
    ensure!(valid(&bytes), "Invalid metadata for Minecraft {id}.");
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

    #[test]
    #[ignore = "Reads the live Minecraft manifest into a disposable M322_TEST_ROOT"]
    fn compare_catalog() -> Result<()> {
        let root = std::path::PathBuf::from(std::env::var("M322_TEST_ROOT")?);
        let live = catalog(&root)?;
        assert!(!live.cached);
        let cancel = AtomicBool::new(false);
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

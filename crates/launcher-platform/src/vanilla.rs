//! Pinned Vanilla metadata for Windows x64. No arbitrary launch arguments.
use crate::download::{FileSpec, Installer};
use crate::endpoints;
use anyhow::{Context, Result, ensure};
use launcher_core::{
    Instance, Progress,
    metadata::{ASSET_INDEX, GAME_VERSION, JAVA_MAJOR, MAX_HEAP_GIB, NAME, VERSION},
};
use md5::{Digest, Md5};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{LazyLock, atomic::AtomicBool},
};

static JAVA_LABEL: LazyLock<String> = LazyLock::new(|| format!("Java {JAVA_MAJOR}"));

fn java_dir(root: &Path) -> PathBuf {
    root.join(format!("java{JAVA_MAJOR}"))
}

fn java_executable(root: &Path) -> PathBuf {
    java_dir(root).join("bin/java.exe")
}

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
#[serde(rename_all = "camelCase")]
struct Game {
    id: String,
    java_version: JavaVersion,
    downloads: Client,
    asset_index: AssetIndex,
    libraries: Vec<Library>,
}
#[derive(Deserialize)]
struct JavaVersion {
    #[serde(rename = "majorVersion")]
    major: u8,
}
#[derive(Deserialize)]
struct AssetIndex {
    id: String,
    #[serde(flatten)]
    file: FileSpec,
}
#[derive(Deserialize)]
struct Client {
    client: FileSpec,
}
#[derive(Deserialize)]
struct Library {
    name: String,
    downloads: LibraryDownload,
    #[serde(default)]
    rules: Vec<Rule>,
}
#[derive(Deserialize)]
struct LibraryDownload {
    artifact: FileSpec,
}
#[derive(Deserialize)]
struct Rule {
    action: String,
    os: Os,
}
#[derive(Deserialize)]
struct Os {
    name: String,
}
#[derive(Deserialize)]
struct Assets {
    objects: BTreeMap<String, Asset>,
}
#[derive(Deserialize)]
struct Asset {
    hash: String,
    size: u64,
}

fn prepare(root: &Path, install: &Installer) -> Result<Vec<PathBuf>> {
    ensure!(
        cfg!(all(windows, target_arch = "x86_64")),
        "This version requires 64-bit Windows on x86-64."
    );
    let game = root.join(format!("metadata/{GAME_VERSION}.json"));
    let runtime = root.join(format!("metadata/java{JAVA_MAJOR}.json"));
    install.batch(
        "Manifests",
        &[
            (game.clone(), endpoints::vanilla_manifest()),
            (runtime.clone(), endpoints::java_manifest()),
        ],
    )?;
    let game: Game = serde_json::from_slice(&fs::read(game)?)?;
    ensure!(
        game.id == GAME_VERSION
            && game.java_version.major == JAVA_MAJOR
            && game.asset_index.id == ASSET_INDEX,
        "The pinned manifest does not match Minecraft {GAME_VERSION}, Java {JAVA_MAJOR} and asset index {ASSET_INDEX}."
    );
    let runtime: Runtime = serde_json::from_slice(&fs::read(runtime)?)?;
    let mut java = Vec::new();
    let java_root = java_dir(root);
    for (name, entry) in runtime.files {
        let path = java_root.join(name);
        if let Some(downloads) = entry.downloads {
            java.push((path, downloads.raw))
        } else {
            fs::create_dir_all(path)?;
        }
    }
    install.batch(&JAVA_LABEL, &java)?;
    let mut jars = Vec::new();
    for lib in game.libraries {
        if !lib.rules.is_empty()
            && !lib
                .rules
                .iter()
                .any(|r| r.action == "allow" && r.os.name == "windows")
        {
            continue;
        }
        if lib.name.contains(":natives-") && !lib.name.ends_with(":natives-windows") {
            continue;
        }
        let artifact = lib.downloads.artifact;
        let name = artifact.url.rsplit('/').next().unwrap();
        jars.push((root.join("libraries").join(name), artifact));
    }
    jars.push((
        root.join(format!("client/{GAME_VERSION}.jar")),
        game.downloads.client,
    ));
    install.batch("Minecraft and libraries", &jars)?;
    let index = root.join(format!("assets/indexes/{ASSET_INDEX}.json"));
    install.batch("Asset index", &[(index.clone(), game.asset_index.file)])?;
    let assets: Assets = serde_json::from_slice(&fs::read(index)?)?;
    let mut seen = BTreeSet::new();
    let mut files = Vec::new();
    for asset in assets.objects.into_values() {
        if seen.insert(asset.hash.clone()) {
            let key = format!("{}/{}", &asset.hash[..2], asset.hash);
            files.push((
                root.join("assets/objects").join(&key),
                FileSpec {
                    url: endpoints::asset_url(&key),
                    sha1: asset.hash,
                    size: asset.size,
                },
            ));
        }
    }
    install.batch("Assets", &files)?;
    Ok(jars.into_iter().map(|(path, _)| path).collect())
}

pub fn play(
    root: &Path,
    item: &Instance,
    cancel: &AtomicBool,
    report: impl Fn(Progress) + Sync,
) -> Result<()> {
    let install = Installer::new(cancel, &report);
    let mut jars = prepare(root, &install)?;
    let dir = root.join("instances").join(item.id.to_string());
    let natives = dir.join("natives");
    fs::create_dir_all(&natives)?;
    let mut cmd = Command::new(java_executable(root));
    cmd.env_remove(crate::catalog::KEY);
    let profile = if item.waystones {
        Some(crate::pack::prepare(
            root,
            &dir,
            &install,
            &java_executable(root),
            &mut jars,
            &mut cmd,
        )?)
    } else {
        None
    };
    let log = fs::File::create(dir.join("launcher.log"))?;
    let hash = Md5::digest(format!("OfflinePlayer:{}", item.player));
    let uuid = uuid::Builder::from_md5_bytes(hash.into()).into_uuid();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.current_dir(&dir)
        .stdout(log.try_clone()?)
        .stderr(log)
        .stdin(Stdio::null())
        .arg(format!("-Xmx{MAX_HEAP_GIB}G"))
        .arg(format!(
            "-Dminecraft.launcher.brand={}",
            NAME.to_ascii_lowercase()
        ))
        .arg(format!("-Dminecraft.launcher.version={VERSION}"));
    for key in [
        "java.library.path",
        "jna.tmpdir",
        "org.lwjgl.system.SharedLibraryExtractPath",
        "io.netty.native.workdir",
    ] {
        cmd.arg(format!("-D{key}={}", natives.display()));
    }
    cmd.arg("-cp")
        .arg(std::env::join_paths(jars)?)
        .args([
            profile
                .as_ref()
                .map_or("net.minecraft.client.main.Main", |p| p.main_class.as_str()),
            "--username",
            &item.player,
            "--version",
            GAME_VERSION,
            "--gameDir",
        ])
        .arg(&dir)
        .arg("--assetsDir")
        .arg(root.join("assets"))
        .args([
            "--assetIndex",
            ASSET_INDEX,
            "--uuid",
            &uuid.simple().to_string(),
            "--accessToken",
            "0",
            "--userType",
            "legacy",
            "--versionType",
            "release",
        ]);
    if let Some(profile) = profile {
        cmd.args(profile.arguments.game);
    }
    install.check()?;
    let mut child = cmd
        .spawn()
        .with_context(|| format!("Could not start Java {JAVA_MAJOR}."))?;
    report(Progress::Running);
    let status = child.wait()?;
    ensure!(
        status.success(),
        "Minecraft exited with {status}. See instances/{}/launcher.log",
        item.id
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Downloads the reference installation to a disposable directory"]
    fn prepare_reference() -> Result<()> {
        let root = std::env::current_dir()?.join("../../target/m1-check");
        let cancel = AtomicBool::new(false);
        let progress = |p| {
            if let Progress::Preparing(label, n, total) = p
                && (n % 128 == 0 || n == total)
            {
                println!("{label} {n}/{total}")
            }
        };
        let jars = prepare(&root, &Installer::new(&cancel, &progress))?;
        assert!(jars.len() > 1);
        assert!(
            Command::new(java_executable(&root))
                .env_remove(crate::catalog::KEY)
                .arg("-version")
                .status()?
                .success()
        );
        Ok(())
    }
}

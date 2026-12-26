mod arguments;
use crate::download::{Canceled, FileSpec, Installer};
use crate::endpoints;
use crate::java::{self, Ask, VARIABLES};
use crate::versions::{self, digest};
use anyhow::{Context, Result, ensure};
use arguments::{Arguments, Layout, Rule, allowed};
use launcher_core::i18n;
use launcher_core::{
    Instance,
    java::MAJORS,
    jvm::{BRAND_PROPERTY, JvmSettings, NATIVES_PROPERTIES, VERSION_PROPERTY},
    metadata::{ASSET_INDEX, GAME_VERSION, JAVA_MAJOR, NAME, VERSION},
    play::{Games, Session},
    queue::Stop,
};
use md5::{Digest, Md5};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Game {
    id: String,
    main_class: String,
    #[serde(rename = "type")]
    channel: String,
    arguments: Option<Arguments>,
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
    artifact: Option<FileSpec>,
    #[serde(default)]
    classifiers: BTreeMap<String, FileSpec>,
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

struct Prepared {
    jars: Vec<PathBuf>,
    index: String,
    channel: String,
    layout: Layout,
}

fn checked_spec(file: &FileSpec, origin: &str) -> Result<()> {
    ensure!(
        digest(&file.hash)
            && file.size > 0
            && file.size < 2_147_483_648
            && file.url.starts_with(origin),
        i18n::INVALID_DOWNLOAD
    );
    Ok(())
}

pub(crate) fn check_version(root: &Path, id: &str, install: &Installer) -> Result<()> {
    metadata(root, id, install).map(|_| ())
}

/// From metadata that was already read once.
pub(crate) fn needed_java(bytes: &[u8]) -> Option<u8> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Asks {
        java_version: JavaVersion,
    }
    let asks: Asks = serde_json::from_slice(bytes).ok()?;
    Some(asks.java_version.major)
}

fn metadata(root: &Path, id: &str, install: &Installer) -> Result<(Game, Layout)> {
    ensure!(
        cfg!(all(windows, target_arch = "x86_64")),
        i18n::REQUIRES_WINDOWS
    );
    install.check()?;
    let pinned = id == GAME_VERSION;
    let bytes = if pinned {
        let path = root.join(format!("metadata/{GAME_VERSION}.json"));
        install.batch(
            i18n::MINECRAFT_METADATA,
            &[(path.clone(), endpoints::vanilla_manifest())],
        )?;
        fs::read(path)?
    } else {
        versions::game(root, id, install)?
    };
    parse_game(id, &bytes)
}

fn parse_game(id: &str, bytes: &[u8]) -> Result<(Game, Layout)> {
    let mut game: Game =
        serde_json::from_slice(bytes).with_context(|| i18n::unsupported_metadata(id))?;
    ensure!(game.id == id, i18n::metadata_mismatch(id));
    ensure!(
        game.arguments.is_some(),
        i18n::legacy_java(id, game.java_version.major)
    );
    ensure!(
        MAJORS.contains(&game.java_version.major),
        i18n::requires_java(id, game.java_version.major)
    );
    ensure!(
        game.main_class == "net.minecraft.client.main.Main"
            && matches!(game.channel.as_str(), "release" | "snapshot"),
        i18n::UNSUPPORTED_ENTRY
    );
    let layout = game
        .arguments
        .take()
        .context(i18n::LEGACY_ARGUMENTS)?
        .resolve()?;
    let index_id = &game.asset_index.id;
    ensure!(
        !index_id.is_empty()
            && index_id.bytes().all(|b| b.is_ascii_digit())
            && (id != GAME_VERSION || index_id == ASSET_INDEX),
        i18n::UNSUPPORTED_INDEX
    );
    checked_spec(
        &game.asset_index.file,
        "https://piston-meta.mojang.com/v1/packages/",
    )?;
    checked_spec(
        &game.downloads.client,
        "https://piston-data.mojang.com/v1/objects/",
    )?;
    for lib in &game.libraries {
        if allowed(&lib.rules)? {
            ensure!(
                lib.downloads.classifiers.is_empty(),
                i18n::legacy_natives(id, &lib.name)
            );
            ensure!(
                lib.downloads.artifact.is_some(),
                i18n::missing_artifact(&lib.name)
            );
        }
    }
    Ok((game, layout))
}

fn prepare(root: &Path, game: Game, layout: Layout, install: &Installer) -> Result<Prepared> {
    let pinned = game.id == GAME_VERSION;
    let index_id = game.asset_index.id;
    let mut jars = Vec::new();
    for lib in game.libraries {
        if !allowed(&lib.rules)?
            || (lib.name.contains(":natives-") && !lib.name.ends_with(":natives-windows"))
        {
            continue;
        }
        let artifact = lib.downloads.artifact.context(i18n::MISSING_LIBRARY)?;
        checked_spec(&artifact, "https://libraries.minecraft.net/")?;
        let name = artifact.url.rsplit('/').next().unwrap();
        ensure!(
            name.ends_with(".jar")
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-+".contains(&b)),
            i18n::INVALID_FILENAME
        );
        let existing = root.join("libraries").join(name);
        let path = if pinned || install.verified(&existing, &artifact)? {
            existing
        } else {
            root.join("libraries/by-hash")
                .join(&artifact.hash)
                .join(name)
        };
        jars.push((path, artifact));
    }
    let client = if pinned {
        root.join(format!("client/{GAME_VERSION}.jar"))
    } else {
        root.join(format!("client/{}.jar", game.downloads.client.hash))
    };
    jars.push((client, game.downloads.client));
    install.batch(i18n::MINECRAFT_LIBRARIES, &jars)?;
    let index = if pinned {
        index_id
    } else {
        format!("{index_id}-{}", game.asset_index.file.hash)
    };
    let path = root.join(format!("assets/indexes/{index}.json"));
    install.batch(i18n::ASSET_INDEX, &[(path.clone(), game.asset_index.file)])?;
    let assets: Assets = serde_json::from_slice(&fs::read(path)?)?;
    let mut seen = BTreeSet::new();
    let mut files = Vec::new();
    for asset in assets.objects.into_values() {
        ensure!(
            digest(&asset.hash) && asset.size < 2_147_483_648,
            i18n::INVALID_ASSET
        );
        if seen.insert(asset.hash.clone()) {
            let key = format!("{}/{}", &asset.hash[..2], asset.hash);
            files.push((
                root.join("assets/objects").join(&key),
                FileSpec {
                    url: endpoints::asset_url(&key),
                    hash: asset.hash,
                    size: asset.size,
                },
            ));
        }
    }
    install.batch(i18n::ASSETS, &files)?;
    Ok(Prepared {
        jars: jars.into_iter().map(|(path, _)| path).collect(),
        index,
        channel: game.channel,
        layout,
    })
}

pub struct MinecraftGames {
    pub root: PathBuf,
}

impl Games for MinecraftGames {
    fn play(&self, item: &Instance, jvm: &JvmSettings, session: &Session) -> Result<(), Stop> {
        let report = |progress| session.report(progress);
        launch(
            &self.root,
            item,
            jvm,
            &Installer::for_play(session, &report),
        )
        .map_err(|err| {
            if err.is::<Canceled>() {
                Stop::Canceled
            } else if let Some(Ask(mismatch)) = err.downcast_ref() {
                Stop::Java(*mismatch)
            } else {
                Stop::Failed(format!("{err:#}"))
            }
        })
    }

    fn memory_mib(&self) -> Option<u32> {
        crate::memory::total_mib()
    }

    fn awake(&self) -> std::time::Duration {
        crate::clock::awake()
    }
}

fn launch(root: &Path, item: &Instance, jvm: &JvmSettings, install: &Installer) -> Result<()> {
    let mut cmd = command(root, item, jvm, install)?;
    install.launch()?;
    let mut child = cmd.spawn().context(i18n::JAVA_FAILED)?;
    install.leave();
    install.running();
    let status = child.wait()?;
    install.exited(status);
    ensure!(status.success(), i18n::game_exit(status, item.id));
    Ok(())
}

/// Prepares every file and returns the command that opens the game.
fn command(
    root: &Path,
    item: &Instance,
    jvm: &JvmSettings,
    install: &Installer,
) -> Result<Command> {
    ensure!(item.config.playable(), i18n::UNSUPPORTED_CONFIG);
    install.enter()?;
    let id = &item.config.minecraft;
    let ready = || {
        let (game, layout) = metadata(root, id, install)?;
        let needed = game.java_version.major;
        let java = java::resolve(root, &item.config.overrides, needed, install)?;
        Ok::<_, anyhow::Error>((java, prepare(root, game, layout, install)?))
    };
    let (java, prepared) = ready().with_context(|| i18n::prepare_failed(id))?;
    let Prepared {
        mut jars,
        index,
        channel,
        layout,
    } = prepared;
    let dir = crate::folders::of(root, item.id);
    let natives = dir.join("natives");
    let folders = layout.natives.map(|name| natives.join(name));
    for folder in &folders {
        fs::create_dir_all(folder)?;
    }
    let mut cmd = Command::new(java);
    cmd.env_remove(crate::catalog::KEY);
    for name in VARIABLES {
        cmd.env_remove(name);
    }
    #[cfg(test)]
    cmd.arg("--dry-run");
    let profile = if item.config.preset.is_some() {
        Some(crate::pack::prepare(
            root,
            &dir,
            install,
            // Its installer was reviewed with this one.
            &|| java::managed(root, JAVA_MAJOR, install),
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
        .arg(format!("-Xmx{}M", jvm.memory.max_mib))
        .args(jvm.memory.min_mib.map(|min| format!("-Xms{min}M")))
        .args(&layout.options)
        .arg(format!("-D{BRAND_PROPERTY}={}", NAME.to_ascii_lowercase()))
        .arg(format!("-D{VERSION_PROPERTY}={VERSION}"));
    for (key, folder) in NATIVES_PROPERTIES.iter().zip(&folders) {
        cmd.arg(format!("-D{key}={}", folder.display()));
    }
    cmd.arg("-cp")
        .arg(std::env::join_paths(jars)?)
        // Last, so that they win.
        .args(&jvm.options)
        .args([
            profile
                .as_ref()
                .map_or("net.minecraft.client.main.Main", |p| p.main_class.as_str()),
            "--username",
            &item.player,
            "--version",
            id,
            "--gameDir",
        ])
        .arg(&dir)
        .arg("--assetsDir")
        .arg(root.join("assets"))
        .args([
            "--assetIndex",
            &index,
            "--uuid",
            &uuid.simple().to_string(),
            "--accessToken",
            "0",
        ]);
    if layout.client_ids {
        cmd.args(["--clientId", "", "--xuid", ""]);
    }
    if layout.user_type {
        cmd.args(["--userType", "legacy"]);
    }
    cmd.args(["--versionType", &channel]);
    if let Some(profile) = profile {
        cmd.args(profile.arguments.game);
    }
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;
    use launcher_core::Progress;
    use launcher_core::accounts::AccountChange;
    use launcher_core::queue::Cancel;

    #[test]
    #[ignore = "Requires the official 1.0 manifest in M322_LEGACY"]
    fn legacy_manifest() -> Result<()> {
        let bytes = fs::read(std::env::var("M322_LEGACY")?)?;
        let game: Game = serde_json::from_slice(&bytes)?;
        assert!(
            game.libraries
                .iter()
                .any(|lib| lib.downloads.artifact.is_none()
                    && lib.downloads.classifiers.contains_key("natives-windows"))
        );
        let err = parse_game("1.0", &bytes)
            .err()
            .context("Expected a legacy version")?;
        assert!(err.to_string().contains("Java 8 and legacy launch support"));
        println!("{err}");
        Ok(())
    }
    #[test]
    #[ignore = "Requires a disposable reference cache and catalog in M322_TEST_ROOT"]
    fn two_releases() -> Result<()> {
        let root = PathBuf::from(std::env::var("M322_TEST_ROOT")?);
        let cancel = Cancel::default();
        let mut install = Installer::new(&cancel, &|_| {});
        let mut db = crate::Library::open(&root)?;
        if db.accounts()?.default.is_none() {
            db.change_accounts(&AccountChange::Create("Player".into()))?;
        }
        for (id, version) in [(321, "1.20.6"), (322, "1.21.1")] {
            let mut item = Instance::validated(id, version, "Player").unwrap();
            item.config.minecraft = version.into();
            if !db.list()?.iter().any(|saved| saved.name == version) {
                let draft = launcher_core::library::Draft {
                    name: version.into(),
                    account: None,
                    place: None,
                    config: item.config.clone(),
                };
                db.create(&draft, true)?;
            }
            let saved = db.list()?.into_iter().find(|i| i.name == version).unwrap();
            assert_eq!(saved.config, item.config);
            launch(&root, &saved, &JvmSettings::default(), &install)?;
            println!("{version} prepared and Java dry run passed");
        }
        drop(db);
        install.offline = true;
        let reopened = crate::Library::open(&root)?;
        let items = reopened.list()?;
        for version in ["1.21.1", "1.20.6"] {
            let item = items.iter().find(|i| i.name == version).unwrap();
            launch(&root, item, &JvmSettings::default(), &install)?;
            println!("{version} verified offline");
        }
        let client = root.join("client/05b6f1c6b46a29d6ea82b4e0d42190e42402030f.jar");
        let hold = client.with_extension("hold");
        ensure!(!hold.exists(), "Prior test file still present.");
        fs::rename(&client, &hold)?;
        let (game, layout) = metadata(&root, "1.20.6", &install)?;
        let result = prepare(&root, game, layout, &install);
        fs::rename(&hold, &client)?;
        let error = result.err().context("Unexpected version substitution")?;
        println!("{error:#}");
        assert!(format!("{error:#}").contains("05b6f1c6b46a29d6ea82b4e0d42190e42402030f.jar"));
        Ok(())
    }

    #[test]
    #[ignore = "Requires an isolated populated cache in M321_TEST_ROOT"]
    fn migrated_profiles() -> Result<()> {
        let root = PathBuf::from(std::env::var("M321_TEST_ROOT")?);
        let path = root.join("library.sqlite3");
        fs::File::create_new(&path)?;
        rusqlite::Connection::open(path)?.execute_batch("
            CREATE TABLE instances(id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE COLLATE NOCASE, player TEXT NOT NULL, waystones INTEGER NOT NULL DEFAULT 0 CHECK(waystones IN (0,1)));
            CREATE TABLE selection(slot INTEGER PRIMARY KEY CHECK(slot=1), instance INTEGER NOT NULL REFERENCES instances(id));
            INSERT INTO instances VALUES(1,'Forest','Alex',0),(2,'Sky','Steve',1);
            INSERT INTO selection VALUES(1,1);
            PRAGMA user_version=2;")?;
        let library = crate::Library::open(&root)?;
        let items = library.list()?;
        assert_eq!(items.len(), 2);
        for item in items {
            let cancel = Cancel::default();
            launch(
                &root,
                &item,
                &JvmSettings::default(),
                &Installer::new(&cancel, &|_| {}),
            )?;
        }
        Ok(())
    }

    /// One version per run, so that several can run at once on different roots.
    #[test]
    #[ignore = "Requires B03_VERSION and a disposable copy of the reference cache in B03_TEST_ROOT"]
    fn each_version_gets_its_java() -> Result<()> {
        use launcher_core::{
            config::{Configuration, Java},
            coordinator::Versions,
            java::Mismatch,
        };
        let root = PathBuf::from(std::env::var("B03_TEST_ROOT")?);
        let version = std::env::var("B03_VERSION")?;
        let cancel = Cancel::default();
        let mut install = Installer::new(&cancel, &|_| {});
        let mut item = Instance::validated(9101, "First", "Player").unwrap();
        item.config = Configuration::reference(version == "pack");
        if version != "pack" {
            item.config.minecraft = version;
        }
        let jvm = JvmSettings::default();
        let mut cmd = command(&root, &item, &jvm, &install)?;
        let versions = crate::versions::MojangVersions { root: root.clone() };
        let needed = versions.needed_java(&item.config.minecraft).unwrap();
        let managed = root.join(format!("java{needed}/bin/java.exe"));
        assert_eq!(Path::new(cmd.get_program()), managed);
        assert_eq!(java::probe(&managed, &cancel)?, needed);
        let status = cmd.status()?;
        let log = fs::read_to_string(root.join("instances/9101/launcher.log"))?;
        ensure!(status.success(), "{log}");

        // Another instance of the same version downloads nothing.
        install.offline = true;
        item.id = 9102;
        ensure!(command(&root, &item, &jvm, &install)?.status()?.success());

        // Another major asks first, and then exactly that executable runs.
        let other = if needed == 21 { 25 } else { 21 };
        install.offline = false;
        let path = java::managed(&root, other, &install)?;
        item.config.overrides.java = Some(Java::Local(path.to_string_lossy().into()));
        let mismatch = Mismatch::between(needed, other);
        let err = command(&root, &item, &jvm, &install).unwrap_err();
        assert_eq!(err.downcast_ref().map(|Ask(asked)| *asked), mismatch);
        item.config.overrides.java_accepted = mismatch;
        let mut cmd = command(&root, &item, &jvm, &install)?;
        assert_eq!(Path::new(cmd.get_program()), path);
        println!(
            "{} needs {needed}, dry run with {other}: {}",
            item.config.label(),
            cmd.status()?
        );
        Ok(())
    }

    #[test]
    #[ignore = "Requires a disposable copy of the reference cache in B02_TEST_ROOT"]
    fn a_vanilla_dry_run_gets_the_resolved_values() -> Result<()> {
        check_values(9001, false, "net.minecraft.client.main.Main")
    }

    #[test]
    #[ignore = "Requires a disposable copy of the reference cache in B02_TEST_ROOT"]
    fn a_pack_dry_run_gets_the_resolved_values() -> Result<()> {
        check_values(9002, true, "cpw.mods.bootstraplauncher.BootstrapLauncher")
    }

    fn check_values(id: i64, pack: bool, main: &str) -> Result<()> {
        use launcher_core::{
            config::{Configuration, Overrides},
            jvm,
        };
        let root = PathBuf::from(std::env::var("B02_TEST_ROOT")?);
        let cancel = Cancel::default();
        let mut install = Installer::new(&cancel, &|_| {});
        install.offline = true;
        let text = |cmd: &Command| -> Vec<String> {
            let args = cmd.get_args();
            args.map(|arg| arg.to_string_lossy().into()).collect()
        };
        let mut item = Instance::validated(id, "Dry run", "Player").unwrap();
        item.config = Configuration::reference(pack);
        let defaults = JvmSettings::default();
        let base = text(&command(&root, &item, &defaults, &install)?);
        let start = base.iter().position(|arg| arg == main).unwrap();
        assert_eq!(base[start - 2], "-cp");
        assert!(!base.iter().any(|arg| arg.starts_with("-Xms")));

        let options = r#"-XX:+PrintFlagsFinal "-Djava.library.path=C:\my files" -Xmx1536M"#;
        item.config.overrides = Overrides {
            java: None,
            min_mib: Some(1024),
            max_mib: Some(3072),
            jvm_args: Some(jvm::parse(options).unwrap()),
            java_accepted: None,
        };
        let own = defaults.with(&item.config.overrides);
        let mut cmd = command(&root, &item, &own, &install)?;
        let mut expected = base.clone();
        expected.splice(start..start, own.options.clone());
        let heap = base.iter().position(|arg| arg == "-Xmx2048M").unwrap();
        expected.splice(heap..=heap, ["-Xmx3072M".into(), "-Xms1024M".into()]);
        assert_eq!(text(&cmd), expected);
        for name in VARIABLES {
            assert!(
                cmd.get_envs()
                    .any(|(key, value)| key == name && value.is_none())
            );
        }

        let log = root.join(format!("instances/{id}/launcher.log"));
        let read = |flag: &str| -> Result<u64> {
            let log = fs::read_to_string(&log)?;
            ensure!(!log.contains("Picked up"), "A Java variable reached Java.");
            let line = log
                .lines()
                .find(|line| line.split_whitespace().nth(1) == Some(flag));
            let value = line.and_then(|line| line.split_whitespace().nth(3));
            Ok(value.context("No such flag")?.parse::<u64>()? >> 20)
        };
        ensure!(cmd.status()?.success(), "The dry run failed.");
        let limits = (read("MaxHeapSize")?, read("InitialHeapSize")?);
        assert_eq!(limits, (1536, 1024));

        // The same command without the option that wins over the memory.
        fs::remove_file(&log)?;
        let mut plain = Command::new(cmd.get_program());
        plain
            .args(expected.iter().filter(|arg| *arg != "-Xmx1536M"))
            .current_dir(cmd.get_current_dir().unwrap())
            .stdout(fs::File::create(&log)?);
        for name in VARIABLES {
            plain.env_remove(name);
        }
        ensure!(plain.status()?.success(), "The plain dry run failed.");
        let limits = (read("MaxHeapSize")?, read("InitialHeapSize")?);
        assert_eq!(limits, (3072, 1024));
        Ok(())
    }

    #[test]
    #[ignore = "Downloads the reference installation to a disposable directory"]
    fn prepare_reference() -> Result<()> {
        let root = std::env::current_dir()?.join("../../target/m1-check");
        let cancel = Cancel::default();
        let progress = |p| {
            if let Progress::Preparing(label, n, total) = p
                && (n % 128 == 0 || n == total)
            {
                println!("{label} {n}/{total}")
            }
        };
        let install = Installer::new(&cancel, &progress);
        let (game, layout) = metadata(&root, GAME_VERSION, &install)?;
        let java = java::managed(&root, JAVA_MAJOR, &install)?;
        let jars = prepare(&root, game, layout, &install)?.jars;
        assert!(jars.len() > 1);
        assert!(
            Command::new(java)
                .env_remove(crate::catalog::KEY)
                .arg("-version")
                .status()?
                .success()
        );
        Ok(())
    }

    /// A client over the real games of `root`, with an instance per preset.
    fn client(root: PathBuf, presets: &[bool]) -> launcher_core::coordinator::Client {
        use launcher_core::coordinator::{Coordinator, Grants, ProjectContext, Projects};
        use launcher_core::queue::Limits;
        struct NoProjects;
        impl Projects for NoProjects {
            fn search_context(&self, _: i64) -> Option<ProjectContext> {
                None
            }
        }
        let window = Coordinator::new(
            crate::catalog::PublicCatalogs::default(),
            crate::versions::MojangVersions { root: root.clone() },
            NoProjects,
            crate::LibraryStore::new(Ok(root.clone())),
            MinecraftGames { root },
            Limits {
                running: 4,
                waiting: 16,
                passes: 4,
                play: 3,
            },
            Box::new(|job| drop(std::thread::spawn(job))),
        )
        .client("window", Grants::owner());
        window.load_library().unwrap().reply.wait().unwrap();
        let account = window.create_account("Player").unwrap();
        account.reply.wait().unwrap();
        for (n, preset) in presets.iter().enumerate() {
            let draft = launcher_core::library::Draft {
                name: format!("Preset {preset} {n}"),
                account: None,
                place: None,
                config: launcher_core::config::Configuration::reference(*preset),
            };
            let created = window.create_instance(&draft.name, draft.clone()).unwrap();
            created.reply.wait().unwrap();
        }
        window
    }

    #[test]
    #[ignore = "Requires a disposable copy of the reference cache without NeoForge in B04_TEST_ROOT and downloads NeoForge"]
    fn two_packs_install_the_loader_together() -> Result<()> {
        let root = PathBuf::from(std::env::var("B04_TEST_ROOT")?);
        ensure!(!root.join("neoforge-21.1.172").exists(), "Remove NeoForge.");
        let window = client(root.clone(), &[true, true, false]);
        let begun = std::time::Instant::now();
        std::thread::scope(|scope| {
            for item in window.library().unwrap() {
                let (tx, rx) = std::sync::mpsc::channel();
                let send = move |progress| drop(tx.send(progress));
                window.play(item.target(), send).unwrap();
                scope.spawn(move || {
                    let last = rx.into_iter().last();
                    println!("{:?} {} {last:?}", begun.elapsed(), item.name);
                    assert_eq!(last, Some(Progress::Finished));
                });
            }
        });
        assert!(root.join("neoforge-21.1.172/ready").is_file());
        Ok(())
    }

    #[test]
    #[ignore = "Requires a disposable copy of the reference cache in A05_TEST_ROOT and a connection"]
    fn play_beside_searches() -> Result<()> {
        use launcher_core::coordinator::{Refusal, Scope, Search, Sources};
        use launcher_core::queue::Priority;
        let window = client(
            PathBuf::from(std::env::var("A05_TEST_ROOT")?),
            &[false, true],
        );
        for item in window.library().unwrap() {
            let begun = std::time::Instant::now();
            let (tx, rx) = std::sync::mpsc::channel();
            let send = move |progress| drop(tx.send(progress));
            let mut searches = vec![];
            window.play(item.target(), send).unwrap();
            let again = window.play(item.target(), |_| {}).err();
            assert_eq!(again, Some(Refusal::SamePlay));
            for progress in rx {
                match progress {
                    Progress::Preparing(label, 0, total) => {
                        println!("{:?} {label} {total}", begun.elapsed());
                        let search = Search {
                            sources: Sources::One(launcher_core::catalog::Source::Modrinth),
                            query: Default::default(),
                            scope: Scope::Global,
                        };
                        let asked = std::time::Instant::now();
                        let (_, mut parts) = window.submit(search, Priority::Explicit).unwrap();
                        parts.pop().unwrap().1.wait().unwrap();
                        searches.push(asked.elapsed().as_millis());
                    }
                    Progress::Failed(reason) => panic!("{reason}"),
                    Progress::Finished => println!("{:?} {}", begun.elapsed(), item.name),
                    _ => {}
                }
            }
            println!("searches in ms: {searches:?}");
        }
        Ok(())
    }
}

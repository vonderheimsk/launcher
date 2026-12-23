//! Every executable input is pinned to the reviewed plan.
use crate::download::{FileSpec, Installer};
use anyhow::{Context, Result, ensure};
use launcher_core::i18n;
use serde::Deserialize;
use sha1_smol::Sha1;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Profile {
    pub main_class: String,
    pub arguments: Arguments,
    libraries: Vec<Library>,
}
#[derive(Deserialize)]
pub(super) struct Arguments {
    pub game: Vec<String>,
    jvm: Vec<String>,
}
#[derive(Deserialize)]
struct Library {
    downloads: Downloads,
}
#[derive(Deserialize)]
struct Downloads {
    artifact: Artifact,
}
#[derive(Deserialize)]
struct Artifact {
    path: String,
    sha1: String,
}

fn mods() -> [(&'static str, FileSpec); 2] {
    [
        ("waystones-neoforge-1.21.1-21.1.15.jar",FileSpec{
            url:"https://www.cursemaven.com/curse/maven/waystones-245755/6414178/waystones-245755-6414178.jar".into(),
            size:842855,hash:"c526d32d6ac0e1ccc9409b7e24216306cc789dec".into()
        }),
        ("balm-neoforge-1.21.1-21.0.44.jar",FileSpec{
            url:"https://www.cursemaven.com/curse/maven/balm-531761/6520602/balm-531761-6520602.jar".into(),
            size:580531,hash:"38ffb63702e662910580c0bf33587290551da08c".into()
        })
    ]
}

fn checked(path: &Path, sha1: &str) -> Result<Vec<u8>> {
    let bytes = fs::read(path).with_context(|| i18n::missing(path.display()))?;
    ensure!(
        Sha1::from(&bytes).digest().to_string() == sha1,
        i18n::unexpected_content(path.display())
    );
    Ok(bytes)
}

fn publish(dir: &Path, files: &[(PathBuf, FileSpec)]) -> Result<()> {
    let dest = dir.join("mods");
    if !dest.try_exists()? {
        let stage = dir.join(format!(
            ".mods-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        fs::create_dir(&stage)?;
        let staged = files.iter().try_for_each(|(src, spec)| {
            let path = stage.join(src.file_name().unwrap());
            fs::copy(src, &path)?;
            checked(&path, &spec.hash).map(drop)
        });
        if let Err(err) = staged.and_then(|()| Ok(fs::rename(&stage, &dest)?)) {
            let _ = fs::remove_dir_all(&stage);
            return Err(err);
        }
    }
    ensure!(
        fs::symlink_metadata(&dest)?.is_dir() && fs::read_dir(&dest)?.count() == files.len(),
        i18n::UNEXPECTED_MODS
    );
    for (src, spec) in files {
        let path = dest.join(src.file_name().unwrap());
        ensure!(fs::symlink_metadata(&path)?.is_file(), i18n::PRIVATE_FILE);
        checked(&path, &spec.hash)?;
    }
    Ok(())
}

fn install_loader(root: &Path, base: &Path, java: &Path, install: &Installer) -> Result<()> {
    let jar = root.join("installers/neoforge-21.1.172-installer.jar");
    install.batch(i18n::NEOFORGE_INSTALLER,&[(jar.clone(),FileSpec{
        url:"https://maven.neoforged.net/releases/net/neoforged/neoforge/21.1.172/neoforge-21.1.172-installer.jar".into(),
        hash:"73e00b7131d35fd3e3352884a64527b156cdaad1".into(),size:6922832
    })])?;
    let version = base.join("versions/1.21.1");
    fs::create_dir_all(&version)?;
    fs::copy(
        root.join("metadata/1.21.1.json"),
        version.join("1.21.1.json"),
    )?;
    fs::copy(root.join("client/1.21.1.jar"), version.join("1.21.1.jar"))?;
    fs::write(base.join("launcher_profiles.json"), br#"{"profiles":{}}"#)?;
    let log = fs::File::create(base.join("installer.log"))?;
    let mut cmd = Command::new(java);
    cmd.env_remove(crate::catalog::KEY);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .current_dir(base)
        .arg("-jar")
        .arg(jar)
        .args(["--installClient", "."])
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .spawn()?;
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), i18n::NEOFORGE_FAILED);
            break;
        }
        if let Err(e) = install.check() {
            let _ = child.kill();
            child.wait()?;
            return Err(e);
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    Ok(())
}
/// `java` gives the Java that runs the installer, only when it has to run.
pub(super) fn prepare(
    root: &Path,
    dir: &Path,
    install: &Installer,
    java: &dyn Fn() -> Result<PathBuf>,
    jars: &mut Vec<PathBuf>,
    cmd: &mut Command,
) -> Result<Profile> {
    let files = mods().map(|(name, spec)| (root.join("store").join(&spec.hash).join(name), spec));
    install.batch(i18n::PACK_FILES, &files)?;
    let base = root.join("neoforge-21.1.172");
    let ready = base.join("ready");
    if !ready.is_file() {
        install_loader(root, &base, &java()?, install)?;
    }
    let result = configure(&base, jars, cmd);
    if result.is_err() && ready.is_file() {
        fs::remove_file(&ready)?;
    }
    let profile = result?;
    fs::write(ready, b"21.1.172")?;
    install.step()?;
    publish(dir, &files)?;
    Ok(profile)
}

fn configure(base: &Path, jars: &mut Vec<PathBuf>, cmd: &mut Command) -> Result<Profile> {
    let bytes = checked(
        &base.join("versions/neoforge-21.1.172/neoforge-21.1.172.json"),
        "bdc48cc3cda700f2acd6b623e0777d731d49d3ab",
    )?;
    let profile: Profile = serde_json::from_slice(&bytes)?;
    let libs = base.join("libraries");
    for suffix in ["client", "universal"] {
        ensure!(
            libs.join(format!(
                "net/neoforged/neoforge/21.1.172/neoforge-21.1.172-{suffix}.jar"
            ))
            .is_file(),
            i18n::NEOFORGE_INCOMPLETE
        );
    }
    for lib in &profile.libraries {
        let a = &lib.downloads.artifact;
        let path = libs.join(&a.path);
        checked(&path, &a.sha1)?;
        jars.retain(|p| p.file_name() != path.file_name());
        jars.push(path);
    }
    for arg in &profile.arguments.jvm {
        cmd.arg(
            arg.replace("${version_name}", "1.21.1")
                .replace("${classpath_separator}", ";")
                .replace("${library_directory}", &libs.to_string_lossy()),
        );
    }
    Ok(profile)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Requires a disposable M1 cache in M3_TEST_ROOT and downloads NeoForge and mods"]
    fn reference_pack() -> Result<()> {
        let root = PathBuf::from(std::env::var("M3_TEST_ROOT")?);
        let dir = root.join("m3-test");
        fs::create_dir_all(&dir)?;
        let java = root.join("java21/bin/java.exe");
        let mut cmd = Command::new(&java);
        cmd.env_remove(crate::catalog::KEY);
        let mut jars = Vec::new();
        let cancel = launcher_core::queue::Cancel::default();
        let profile = prepare(
            &root,
            &dir,
            &Installer::new(&cancel, &|_| {}),
            &|| Ok(java.clone()),
            &mut jars,
            &mut cmd,
        )?;
        assert_eq!(jars.len(), 47);
        let status = cmd
            .arg("--dry-run")
            .arg("-cp")
            .arg(std::env::join_paths(jars)?)
            .arg(profile.main_class)
            .args(profile.arguments.game)
            .status()?;
        assert!(status.success());
        Ok(())
    }

    #[test]
    fn private_copies_and_failed_stage() -> Result<()> {
        let root = std::env::temp_dir().join(format!(
            "m3-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        let a = root.join("a");
        let b = root.join("b");
        fs::create_dir_all(&a)?;
        fs::create_dir(&b)?;
        let files = mods().map(|(name, mut spec)| {
            spec.hash = Sha1::from("original").digest().to_string();
            (root.join(name), spec)
        });
        fs::write(&files[0].0, "original")?;
        assert!(publish(&a, &files).is_err());
        assert_eq!(fs::read_dir(&a)?.count(), 0);
        fs::write(&files[1].0, "original")?;
        publish(&a, &files)?;
        publish(&b, &files)?;
        let path = a.join("mods").join(files[0].0.file_name().unwrap());
        fs::write(&path, "changed")?;
        assert!(publish(&a, &files).is_err());
        assert_eq!(fs::read(path)?, b"changed");
        assert_eq!(fs::read(&files[0].0)?, b"original");
        publish(&b, &files)?;
        fs::write(b.join("mods/extra.jar"), "extra")?;
        assert!(publish(&b, &files).is_err());
        fs::remove_dir_all(root)?;
        Ok(())
    }
}

//! The folder of each instance, and how it is deleted without losing half of it.
use crate::shell::Shell;
use anyhow::{Context, Result};
use launcher_core::{Instance, i18n, library::Contents};
use rusqlite::Connection;
use std::{
    fs::{self, File},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

const NOTE: &str = "deleting";

pub(crate) fn of(root: &Path, id: i64) -> PathBuf {
    root.join("instances").join(id.to_string())
}

/// Whether any instance left files here.
pub(crate) fn any(root: &Path) -> bool {
    fs::read_dir(root.join("instances")).is_ok_and(|mut files| files.next().is_some())
}

/// A folder that cannot be read is still there.
fn exists(path: &Path) -> bool {
    let found = path.symlink_metadata();
    !found.is_err_and(|err| err.kind() == ErrorKind::NotFound)
}

pub(crate) fn contents(root: &Path, id: i64) -> Result<Contents> {
    let dir = of(root, id);
    let mut worlds = 0;
    if let Ok(saves) = fs::read_dir(dir.join("saves")) {
        for save in saves {
            worlds += usize::from(save?.path().join("level.dat").is_file());
        }
    }
    let folder = exists(&dir);
    Ok(Contents { folder, worlds })
}

/// How the Recycle Bin shows it. The number keeps it apart from every other one.
fn label(item: &Instance) -> String {
    let safe = |c: char| match c {
        '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
        c => c,
    };
    let name: String = item.name.chars().map(safe).collect();
    let stem = name.split('.').next().unwrap_or_default().trim();
    let stem = stem.to_ascii_uppercase();
    let port = |kind| {
        let number = stem.strip_prefix(kind);
        number.is_some_and(|n: &str| n.chars().count() == 1)
    };
    let device = matches!(&*stem, "CON" | "PRN" | "AUX" | "NUL") || port("COM") || port("LPT");
    let mark = if device { "_" } else { "" };
    format!("{mark}{name} ({})", item.id)
}

/// Says that a deletion started, and the name that the folder got.
struct Note {
    path: PathBuf,
    dir: PathBuf,
    renamed: PathBuf,
}

impl Note {
    fn write(root: &Path, item: &Instance) -> Result<Self> {
        let label = label(item);
        let path = of(root, item.id).with_extension(NOTE);
        let mut file = File::create(&path)?;
        file.write_all(label.as_bytes())?;
        file.sync_all()?;
        Ok(Self::new(root, item.id, &label))
    }

    fn new(root: &Path, id: i64, label: &str) -> Self {
        let dir = of(root, id);
        Self {
            path: dir.with_extension(NOTE),
            renamed: dir.with_file_name(label),
            dir,
        }
    }

    fn read(root: &Path, id: i64) -> Result<Option<Self>> {
        let path = of(root, id).with_extension(NOTE);
        if !exists(&path) {
            return Ok(None);
        }
        let label = fs::read_to_string(&path)?;
        // A note cut short comes from before the folder was touched.
        let whole = label.ends_with(&format!(" ({id})")) && !label.contains(['/', '\\']);
        if !whole {
            fs::remove_file(&path)?;
            return Ok(None);
        }
        Ok(Some(Self::new(root, id, &label)))
    }

    fn remove(self) -> Result<()> {
        Ok(fs::remove_file(self.path)?)
    }

    fn undo(self) -> Result<()> {
        if exists(&self.renamed) && !exists(&self.dir) {
            fs::rename(&self.renamed, &self.dir).context(i18n::FOLDER_IN_USE)?;
        }
        self.remove()
    }
}

/// Finishes or undoes a deletion that was interrupted.
pub(crate) fn settle(root: &Path, db: &mut Connection, id: i64) -> Result<()> {
    let Some(note) = Note::read(root, id)? else {
        return Ok(());
    };
    let listed: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM instances WHERE id=?)",
        [id],
        |row| row.get(0),
    )?;
    if !listed {
        return note.remove();
    }
    if exists(&note.dir) || exists(&note.renamed) {
        return note.undo();
    }
    forget(db, id)?;
    note.remove()
}

pub(crate) fn settle_all(root: &Path, db: &mut Connection) {
    let Ok(files) = fs::read_dir(root.join("instances")) else {
        return;
    };
    for path in files.flatten().map(|file| file.path()) {
        let id = path
            .file_stem()
            .and_then(|name| name.to_str()?.parse().ok());
        if let Some(id) = id
            && path.extension().is_some_and(|kind| kind == NOTE)
        {
            // A folder in use now is tried again before it is needed.
            let _ = settle(root, db, id);
        }
    }
}

pub(crate) fn delete(
    root: &Path,
    db: &mut Connection,
    item: &Instance,
    shell: &dyn Shell,
) -> Result<()> {
    if !exists(&of(root, item.id)) {
        return forget(db, item.id);
    }
    let note = Note::write(root, item)?;
    if let Err(err) = fs::rename(&note.dir, &note.renamed) {
        note.remove()?;
        return Err(err).context(i18n::FOLDER_IN_USE);
    }
    let recycled = shell.recycle(&note.renamed);
    if exists(&note.renamed) {
        note.undo()?;
        return Err(recycled
            .err()
            .unwrap_or(anyhow::anyhow!(i18n::NOT_RECYCLED)));
    }
    forget(db, item.id).context(i18n::DELETE_UNFINISHED)?;
    // Without its instance, the next start removes it.
    let _ = note.remove();
    Ok(())
}

/// Removes the instance from the library. Its number never returns.
fn forget(db: &mut Connection, id: i64) -> Result<()> {
    let tx = db.transaction()?;
    let selected = tx.execute("DELETE FROM selection WHERE instance=?", [id])? == 1;
    tx.execute("DELETE FROM runs WHERE instance=?", [id])?;
    tx.execute("DELETE FROM instances WHERE id=?", [id])?;
    if selected {
        tx.execute(
            "INSERT INTO selection SELECT 1,id FROM instances ORDER BY id DESC LIMIT 1",
            [],
        )?;
    }
    let kept = tx.execute(
        "UPDATE sqlite_sequence SET seq=max(seq,?) WHERE name='instances'",
        [id],
    )?;
    if kept == 0 {
        tx.execute("INSERT INTO sqlite_sequence VALUES('instances',?)", [id])?;
    }
    tx.commit()?;
    Ok(())
}

/// The table came without a counter, so the launcher keeps it where SQLite has the others.
pub(crate) fn next_id(db: &Connection) -> Result<i64> {
    Ok(db.query_row(
        "SELECT 1+max(
            COALESCE((SELECT max(id) FROM instances),0),
            COALESCE((SELECT seq FROM sqlite_sequence WHERE name='instances'),0)
        )",
        [],
        |row| row.get(0),
    )?)
}

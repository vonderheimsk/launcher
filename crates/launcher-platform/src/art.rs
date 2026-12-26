//! Textures of the game, read from the clients already downloaded.
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};
use zip::ZipArchive;

/// More than any block texture of the game needs.
const LIMIT: u64 = 256 * 1024;

/// The newest file first.
pub fn clients(root: &Path) -> Vec<PathBuf> {
    let files = root
        .join("client")
        .read_dir()
        .into_iter()
        .flatten()
        .flatten();
    let jars = files.filter(|file| file.path().extension().is_some_and(|end| end == "jar"));
    let mut jars: Vec<_> = jars
        .map(|file| {
            (
                file.metadata().and_then(|data| data.modified()).ok(),
                file.path(),
            )
        })
        .collect();
    jars.sort();
    jars.into_iter().rev().map(|(_, path)| path).collect()
}

/// The PNG of each texture, or `None` if one is missing or damaged. Each has the paths where the
/// versions of the game keep it, and the first that exists counts.
pub fn textures(client: &Path, wanted: &[Vec<String>]) -> Option<Vec<Vec<u8>>> {
    let mut zip = ZipArchive::new(File::open(client).ok()?).ok()?;
    let read = |paths: &Vec<String>| {
        let mut paths = paths.iter();
        let found = paths
            .find_map(|path| zip.index_for_name(&format!("assets/minecraft/textures/{path}.png")));
        let file = zip.by_index(found?).ok()?;
        let mut bytes = vec![];
        file.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
        (bytes.len() as u64 <= LIMIT).then_some(bytes)
    };
    wanted.iter().map(read).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};

    #[test]
    fn a_client_without_every_texture_gives_none() {
        let root = std::env::temp_dir().join(format!("launcher-art-{}", std::process::id()));
        let client = root.join("client");
        assert!(clients(&root).is_empty());
        fs::create_dir_all(&client).unwrap();
        fs::write(client.join("broken.jar"), b"not a zip").unwrap();
        fs::write(client.join("notes.txt"), b"").unwrap();
        let good = client.join("good.jar");
        let mut zip = zip::ZipWriter::new(File::create(&good).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("assets/minecraft/textures/block/sand.png", options)
            .unwrap();
        zip.write_all(b"sand").unwrap();
        zip.finish().unwrap();
        assert_eq!(clients(&root).len(), 2);
        let one = |paths: &[&str]| paths.iter().map(ToString::to_string).collect::<Vec<_>>();
        let sand = one(&["block/sand"]);
        let found = Some(vec![b"sand".to_vec()]);
        assert_eq!(textures(&good, std::slice::from_ref(&sand)), found);
        assert_eq!(textures(&good, &[one(&["block/new", "block/sand"])]), found);
        assert_eq!(
            textures(&good, &[sand.clone(), one(&["block/magma"])]),
            None
        );
        assert_eq!(
            textures(&client.join("broken.jar"), std::slice::from_ref(&sand)),
            None
        );
        assert_eq!(textures(&client.join("absent.jar"), &[sand]), None);
        fs::remove_dir_all(root).unwrap();
    }
}

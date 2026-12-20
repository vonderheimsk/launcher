//! Download locations owned by the launcher. Other URLs come from verified manifests.
use crate::download::FileSpec;
use launcher_core::metadata::GAME_VERSION;

const PACKAGES: &str = "https://piston-meta.mojang.com/v1/packages";
const ASSETS: &str = "https://resources.download.minecraft.net";

fn manifest(hash: &str, file: &str, size: u64) -> FileSpec {
    FileSpec {
        url: format!("{PACKAGES}/{hash}/{file}"),
        sha1: hash.to_owned(),
        size,
    }
}

pub fn vanilla_manifest() -> FileSpec {
    manifest(
        "467f556e32880aa59b8eb2d209e83d96202cf94a",
        &format!("{GAME_VERSION}.json"),
        38472,
    )
}

pub fn java_manifest() -> FileSpec {
    manifest(
        "24da0f69072f1c2a97918923d89e78ff75e0d6d6",
        "manifest.json",
        148566,
    )
}

pub fn asset_url(key: &str) -> String {
    format!("{ASSETS}/{key}")
}

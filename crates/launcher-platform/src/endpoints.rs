use crate::download::FileSpec;
use launcher_core::metadata::GAME_VERSION;

const PACKAGES: &str = "https://piston-meta.mojang.com/v1/packages";
const TEMURIN: &str = "https://api.adoptium.net/v3";
const TEMURIN_BUILD: &str =
    "architecture=x64&os=windows&image_type=jre&heap_size=normal&jvm_impl=hotspot&project=jdk";
pub const TEMURIN_FILES: &str = "https://github.com/adoptium/";
const TEMURIN_HOST: &str = "https://release-assets.githubusercontent.com/";
const ASSETS: &str = "https://resources.download.minecraft.net";

fn manifest(hash: &str, file: &str, size: u64) -> FileSpec {
    FileSpec {
        url: format!("{PACKAGES}/{hash}/{file}"),
        hash: hash.to_owned(),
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

pub fn java_manifest(major: u8) -> Option<FileSpec> {
    let (hash, size) = match major {
        17 => ("5d9c7ff216ad4caeb0da99fb306bc0195d594b6a", 148608),
        21 => ("24da0f69072f1c2a97918923d89e78ff75e0d6d6", 148566),
        25 => ("d441e0e6d05f3cb87d3c522fa257734ea3c4260c", 152710),
        _ => return None,
    };
    Some(manifest(hash, "manifest.json", size))
}

/// The list has 20 names per page.
pub fn temurin_names(major: u8, page: usize) -> String {
    let next = major + 1;
    format!(
        "{TEMURIN}/info/release_names?{TEMURIN_BUILD}&vendor=eclipse&release_type=ga&sort_order=DESC&page_size=20&page={page}&version=%5B{major},{next})"
    )
}

/// `version` is already checked to have only digits, dots and one plus sign.
pub fn temurin_release(version: &str) -> String {
    let version = version.replace('+', "%2B");
    format!("{TEMURIN}/assets/release_name/eclipse/jdk-{version}?{TEMURIN_BUILD}")
}

/// GitHub serves the files of a release from another host. Nothing else may redirect.
pub fn may_redirect(from: &str, to: &str) -> bool {
    from.starts_with(TEMURIN_FILES) && to.starts_with(TEMURIN_HOST)
}

pub fn asset_url(key: &str) -> String {
    format!("{ASSETS}/{key}")
}

#[test]
fn only_a_release_file_may_redirect() {
    let (file, host) = (
        "https://github.com/adoptium/temurin21-binaries/releases/download/x/y.zip",
        "https://release-assets.githubusercontent.com/z",
    );
    assert!(may_redirect(file, host));
    for (from, to) in [
        (file, "https://example.com/z"),
        (file, "http://release-assets.githubusercontent.com/z"),
        (
            file,
            "https://release-assets.githubusercontent.com.example.com/z",
        ),
        ("https://github.com/other/x.zip", host),
        ("https://piston-data.mojang.com/v1/objects/x", host),
    ] {
        assert!(!may_redirect(from, to), "{from} {to}");
    }
}

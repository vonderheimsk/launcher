//! Which Java an instance uses, and when it is not the one that Minecraft asks for.
use crate::i18n;

/// Majors with a runtime that the launcher can install.
pub const MAJORS: [u8; 3] = [17, 21, 25];
pub const TEMURIN: &str = "Temurin";

/// The Java found is not the one that Minecraft asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mismatch {
    pub needed: u8,
    pub found: u8,
}

impl Mismatch {
    pub fn between(needed: u8, found: u8) -> Option<Self> {
        (needed != found).then_some(Self { needed, found })
    }

    pub fn message(self) -> String {
        i18n::java_mismatch(self.needed, self.found)
    }
}

/// The major of a Temurin version such as `21.0.13.1+2`. Nothing else can become a path or a URL.
pub fn temurin_major(version: &str) -> Option<u8> {
    let numbers = |text: &str| {
        let number = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        text.split('.').all(number)
    };
    let (release, build) = version.split_once('+')?;
    if version.len() > 32 || !numbers(release) || !numbers(build) {
        return None;
    }
    let major = release.split('.').next()?.parse().ok()?;
    MAJORS.contains(&major).then_some(major)
}

/// The path as typed or as copied from Explorer, which adds quotes.
pub fn local_path(text: &str) -> Result<String, &'static str> {
    let text = text.trim();
    let quoted = text.strip_prefix('"').and_then(|t| t.strip_suffix('"'));
    let text = quoted.unwrap_or(text).trim();
    check_path(text)?;
    Ok(text.into())
}

/// The reason never repeats the path, which is private.
pub fn check_path(path: &str) -> Result<(), &'static str> {
    let path = std::path::Path::new(path);
    let name = path.file_name().and_then(|name| name.to_str());
    let java = |name: &str| ["java.exe", "javaw.exe"].contains(&&*name.to_ascii_lowercase());
    match path.is_absolute() && name.is_some_and(java) {
        true => Ok(()),
        false => Err(i18n::JAVA_PATH),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_temurin_version_has_a_major() {
        for (version, major) in [
            ("21.0.13.1+2", Some(21)),
            ("17.0.9+9.1", Some(17)),
            ("25+36", Some(25)),
            ("22.0.1+8", None),
            ("21", None),
            ("21.0.1+", None),
            ("21..1+2", None),
            ("21.0.1+2-LTS", None),
            ("21.0.1+2/../../x", None),
            ("..\\21+1", None),
            ("", None),
        ] {
            assert_eq!(temurin_major(version), major, "{version}");
        }
        assert_eq!(temurin_major(&format!("21+{}", "1".repeat(40))), None);
    }

    #[test]
    #[cfg(windows)]
    fn a_path_must_name_java() {
        let ok = |path: &str| Ok(path.to_string());
        for (text, expected) in [
            (r"C:\Java\bin\java.exe", ok(r"C:\Java\bin\java.exe")),
            (r#" "C:\My Java\JavaW.exe" "#, ok(r"C:\My Java\JavaW.exe")),
            (r"C:\Java\bin", Err(i18n::JAVA_PATH)),
            (r"C:\Windows\notepad.exe", Err(i18n::JAVA_PATH)),
            (r"bin\java.exe", Err(i18n::JAVA_PATH)),
            ("java.exe", Err(i18n::JAVA_PATH)),
            ("", Err(i18n::JAVA_PATH)),
        ] {
            assert_eq!(local_path(text), expected, "{text}");
        }
    }

    #[test]
    fn only_another_major_warns() {
        assert_eq!(Mismatch::between(21, 21), None);
        for found in [17, 25] {
            let mismatch = Mismatch::between(21, found).unwrap();
            assert_eq!((mismatch.needed, mismatch.found), (21, found));
        }
    }
}

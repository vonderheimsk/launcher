//! Memory and JVM options: the defaults, the values of an instance and what only warns.
use crate::{Instance, config::Overrides, i18n, library::Revision, metadata::MAX_HEAP_MIB};

pub const LOWEST_MAX_MIB: u32 = 512;
pub const HIGHEST_MAX_MIB: u32 = 1_048_576;

pub const BRAND_PROPERTY: &str = "minecraft.launcher.brand";
pub const VERSION_PROPERTY: &str = "minecraft.launcher.version";
/// All of them point to the folder of native files.
pub const NATIVES_PROPERTIES: [&str; 4] = [
    "java.library.path",
    "jna.tmpdir",
    "org.lwjgl.system.SharedLibraryExtractPath",
    "io.netty.native.workdir",
];
/// Set by the pinned loader of the reference pack.
pub const PACK_PROPERTIES: [&str; 3] = [
    "java.net.preferIPv6Addresses",
    "ignoreList",
    "libraryDirectory",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Memory {
    /// `None` lets Java decide.
    pub min_mib: Option<u32>,
    pub max_mib: u32,
}

impl Default for Memory {
    fn default() -> Self {
        Self {
            min_mib: None,
            max_mib: MAX_HEAP_MIB,
        }
    }
}

impl Memory {
    /// The minimum can be empty.
    pub fn read(min: &str, max: &str) -> Result<Self, &'static str> {
        let number = |text: &str| match text.trim() {
            text if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) => {
                Err(i18n::MEMORY_NUMBER)
            }
            // Too long to fit is also above every limit.
            text => Ok(text.parse().unwrap_or(u32::MAX)),
        };
        let min_mib = match min.trim() {
            "" => None,
            min => Some(number(min)?),
        };
        let memory = Self {
            min_mib,
            max_mib: number(max)?,
        };
        memory.validate()?;
        Ok(memory)
    }

    pub fn validate(self) -> Result<(), &'static str> {
        if !(LOWEST_MAX_MIB..=HIGHEST_MAX_MIB).contains(&self.max_mib) {
            return Err(i18n::MEMORY_MAXIMUM);
        }
        if self.min_mib.is_some_and(|m| m == 0 || m > self.max_mib) {
            return Err(i18n::MEMORY_MINIMUM);
        }
        Ok(())
    }
}

/// What stays free for Windows beside the games.
const RESERVED_MIB: u32 = 4096;

/// The maximums of the active instances and a new one do not fit well in this PC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crowd {
    /// Already being prepared or played.
    pub active: usize,
    pub new_mib: u32,
    pub all_mib: u32,
    pub pc_mib: u32,
}

impl Crowd {
    /// `None` when it fits, when nothing else is active or when the PC does not tell its memory.
    pub fn check(active: &[u32], new_mib: u32, pc_mib: Option<u32>) -> Option<Self> {
        let pc_mib = pc_mib?;
        let all_mib = active.iter().fold(new_mib, |sum, m| sum.saturating_add(*m));
        let fits = u64::from(all_mib) + u64::from(RESERVED_MIB) <= u64::from(pc_mib);
        (!fits && !active.is_empty()).then_some(Self {
            active: active.len(),
            new_mib,
            all_mib,
            pc_mib,
        })
    }
}

/// Values with nothing left to follow.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct JvmSettings {
    pub memory: Memory,
    pub options: Vec<String>,
}

/// The defaults, with the visible instances that use each group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub values: JvmSettings,
    pub memory_users: Vec<i64>,
    pub options_users: Vec<i64>,
    pub revision: Revision,
}

impl JvmSettings {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.memory.validate()?;
        check(&self.options)
    }

    /// Each group is the instance's own or the one here.
    pub fn with(&self, own: &Overrides) -> Self {
        Self {
            memory: own.memory().unwrap_or(self.memory),
            options: own.jvm_args.clone().unwrap_or_else(|| self.options.clone()),
        }
    }

    pub fn view<'a>(&self, items: impl Iterator<Item = &'a Instance>) -> Settings {
        let (mut memory_users, mut options_users) = (vec![], vec![]);
        for item in items {
            let own = &item.config.overrides;
            if own.memory().is_none() {
                memory_users.push(item.id);
            }
            if own.jvm_args.is_none() {
                options_users.push(item.id);
            }
        }
        memory_users.sort_unstable();
        options_users.sort_unstable();
        Settings {
            values: self.clone(),
            memory_users,
            options_users,
            revision: Revision::of(self),
        }
    }
}

/// Spaces separate options and double quotes keep them. A backslash is an ordinary character.
pub fn parse(text: &str) -> Result<Vec<String>, &'static str> {
    let mut options = vec![];
    let mut current: Option<String> = None;
    let mut quoted = false;
    for c in text.chars() {
        match c {
            _ if c.is_control() => return Err(i18n::OPTION_CONTROL),
            '"' => {
                quoted = !quoted;
                current.get_or_insert_default();
            }
            _ if c.is_whitespace() && !quoted => options.extend(current.take()),
            _ => current.get_or_insert_default().push(c),
        }
    }
    if quoted {
        return Err(i18n::OPTION_QUOTE);
    }
    options.extend(current);
    check(&options)?;
    Ok(options)
}

/// The text that `parse` reads back as the same options.
pub fn render(options: &[String]) -> String {
    let quote = |option: &String| match option.contains(char::is_whitespace) {
        true => format!("\"{option}\""),
        false => option.clone(),
    };
    options.iter().map(quote).collect::<Vec<_>>().join(" ")
}

/// The reasons never repeat the options, which can hold private paths.
pub fn check(options: &[String]) -> Result<(), &'static str> {
    for option in options {
        if option.chars().any(char::is_control) {
            return Err(i18n::OPTION_CONTROL);
        }
        if option.contains('"') {
            return Err(i18n::OPTION_QUOTE);
        }
        if option.trim() != option {
            return Err(i18n::OPTION_SPACE);
        }
    }
    let loose = |(_, part): &(&str, Part)| *part == Part::Loose;
    match read(options).iter().any(loose) {
        true => Err(i18n::OPTION_LOOSE),
        false => Ok(()),
    }
}

/// Options that Java reads together with the next word.
const WITH_VALUE: [&str; 18] = [
    "-cp",
    "-classpath",
    "--class-path",
    "-p",
    "--module-path",
    "--upgrade-module-path",
    "--add-modules",
    "--limit-modules",
    "--add-exports",
    "--add-opens",
    "--add-reads",
    "--patch-module",
    "--enable-native-access",
    "-m",
    "--module",
    "-d",
    "--describe-module",
    "--source",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Option,
    Value,
    /// Java replaces it with the contents of the file.
    File,
    /// Java would run it as the main class.
    Loose,
}

/// Reads the options as the `java` command does, up to the program they start.
fn read(options: &[String]) -> Vec<(&str, Part)> {
    let mut parts = vec![];
    let (mut previous, mut literal, mut jar) = ("", false, false);
    for option in options {
        let file = !literal && option.len() > 1 && option.starts_with('@');
        let value = WITH_VALUE.contains(&previous);
        let part = match option {
            _ if file && !option.starts_with("@@") => Part::File,
            _ if value => Part::Value,
            _ if option.starts_with('-') => Part::Option,
            _ if jar => Part::Value,
            _ => Part::Loose,
        };
        parts.push((option.as_str(), part));
        // The rest goes to the program.
        let module = matches!(previous, "-m" | "--module") || option.starts_with("--module=");
        if part == Part::Loose || part == Part::Value && !value || module {
            break;
        }
        previous = if part == Part::Option { option } else { "" };
        jar |= previous == "-jar";
        literal |= previous == "--disable-@files";
    }
    parts
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conflict {
    Memory,
    /// The files or the class that start Minecraft.
    Start,
    Property,
    File,
    Exit,
}

/// An option that is allowed, although it replaces something or stops the game.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Warning {
    pub option: String,
    pub conflict: Conflict,
}

impl Warning {
    pub fn message(&self) -> String {
        let option = &self.option;
        match self.conflict {
            Conflict::Memory => i18n::option_memory(option),
            Conflict::Start => i18n::option_start(option),
            Conflict::Property => i18n::option_property(option),
            Conflict::File => i18n::option_file(option),
            Conflict::Exit => i18n::option_exit(option),
        }
    }
}

/// `pack` includes what only the reference pack sets.
pub fn warnings(options: &[String], pack: bool) -> Vec<Warning> {
    let found = |(option, part): (&str, Part)| {
        let name = option.split_once('=').map_or(option, |(name, _)| name);
        let (shown, conflict) = match part {
            Part::File => (option, Conflict::File),
            Part::Option => (name, conflict(name, option, pack)?),
            Part::Value | Part::Loose => return None,
        };
        Some(Warning {
            option: shown.into(),
            conflict,
        })
    };
    read(options).into_iter().filter_map(found).collect()
}

fn conflict(name: &str, option: &str, pack: bool) -> Option<Conflict> {
    let memory = ["-Xmx", "-Xms", "-mx", "-ms"];
    if memory.iter().any(|start| name.starts_with(start)) {
        return Some(Conflict::Memory);
    }
    if let Some(key) = name.strip_prefix("-D") {
        let launcher = [BRAND_PROPERTY, VERSION_PROPERTY].contains(&key)
            || NATIVES_PROPERTIES.contains(&key)
            || pack && PACK_PROPERTIES.contains(&key);
        return launcher.then_some(Conflict::Property);
    }
    match name {
        "-XX:MaxHeapSize" | "-XX:InitialHeapSize" => Some(Conflict::Memory),
        "-cp" | "-classpath" | "--class-path" | "-p" | "--module-path" | "-jar" | "-m"
        | "--module" => Some(Conflict::Start),
        "-XX:VMOptionsFile" | "-XX:Flags" => Some(Conflict::File),
        _ => match option {
            "-version" | "--version" | "-help" | "--help" | "-?" | "-h" | "--dry-run" | "-X"
            | "--list-modules" => Some(Conflict::Exit),
            _ => None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(options: &[&str]) -> Vec<String> {
        options.iter().map(|option| option.to_string()).collect()
    }

    #[test]
    fn memory_is_read_or_refused() {
        let ok = |min_mib, max_mib| Ok(Memory { min_mib, max_mib });
        for (min, max, expected) in [
            ("", "2048", ok(None, 2048)),
            (" 1 ", " 512 ", ok(Some(1), 512)),
            ("1048576", "1048576", ok(Some(1_048_576), 1_048_576)),
            ("", "", Err(i18n::MEMORY_NUMBER)),
            ("", "2 GB", Err(i18n::MEMORY_NUMBER)),
            ("", "+2048", Err(i18n::MEMORY_NUMBER)),
            ("", "2048.5", Err(i18n::MEMORY_NUMBER)),
            ("-1", "2048", Err(i18n::MEMORY_NUMBER)),
            ("", "511", Err(i18n::MEMORY_MAXIMUM)),
            ("", "1048577", Err(i18n::MEMORY_MAXIMUM)),
            ("", "99999999999999999999", Err(i18n::MEMORY_MAXIMUM)),
            ("0", "2048", Err(i18n::MEMORY_MINIMUM)),
            ("2049", "2048", Err(i18n::MEMORY_MINIMUM)),
        ] {
            assert_eq!(Memory::read(min, max), expected, "{min:?} {max:?}");
        }
    }

    #[test]
    fn each_group_follows_or_replaces_the_default() {
        let defaults = JvmSettings {
            memory: Memory {
                min_mib: Some(1024),
                max_mib: 4096,
            },
            options: list(&["-Da=1"]),
        };
        let own = |min_mib, max_mib, options: Option<&[&str]>| Overrides {
            java: None,
            java_accepted: None,
            min_mib,
            max_mib,
            jvm_args: options.map(list),
        };
        for (own, memory, options) in [
            (own(None, None, None), (Some(1024), 4096), &["-Da=1"][..]),
            // The minimum of the default is not mixed with an own maximum.
            (own(None, Some(8192), None), (None, 8192), &["-Da=1"]),
            (own(None, None, Some(&[])), (Some(1024), 4096), &[]),
            (
                own(Some(1), Some(512), Some(&["-Db=2"])),
                (Some(1), 512),
                &["-Db=2"],
            ),
        ] {
            let resolved = defaults.with(&own);
            let found = (resolved.memory.min_mib, resolved.memory.max_mib);
            assert_eq!(
                (found, resolved.options),
                (memory, list(options)),
                "{own:?}"
            );
        }
        let builtin = JvmSettings::default();
        assert_eq!(builtin.memory.max_mib, 2048);
        assert_eq!((builtin.memory.min_mib, builtin.options.len()), (None, 0));
    }

    #[test]
    fn options_are_read_and_written_back() {
        for (text, expected) in [
            ("", &[][..]),
            ("   ", &[]),
            ("-Xss2M  -XX:+UseZGC ", &["-Xss2M", "-XX:+UseZGC"]),
            (r"-Da=C:\new\", &[r"-Da=C:\new\"]),
            (r#"-Da="C:\my files\" -Db"#, &[r"-Da=C:\my files\", "-Db"]),
            (r#""-Da=1 2""#, &["-Da=1 2"]),
            (
                "--add-opens java.base/java.util=ALL-UNNAMED",
                &["--add-opens", "java.base/java.util=ALL-UNNAMED"],
            ),
            (
                "-javaagent:a.jar=x @options.txt",
                &["-javaagent:a.jar=x", "@options.txt"],
            ),
            ("-Unknown -", &["-Unknown", "-"]),
            (
                "-jar -Da=1 game.jar run",
                &["-jar", "-Da=1", "game.jar", "run"],
            ),
            ("-m a/b run", &["-m", "a/b", "run"]),
            ("--module=a/b run", &["--module=a/b", "run"]),
        ] {
            let options = parse(text);
            assert_eq!(options, Ok(list(expected)), "{text}");
            assert_eq!(parse(&render(&list(expected))), options, "{text}");
        }
        for (text, reason) in [
            (r#"-Da="1"#, i18n::OPTION_QUOTE),
            ("-Da=1\n-Db=2", i18n::OPTION_CONTROL),
            ("-Da=1\t", i18n::OPTION_CONTROL),
            (r#"-Da="1 ""#, i18n::OPTION_SPACE),
            ("Xmx4G", i18n::OPTION_LOOSE),
            ("-Da=1 net.example.Main -Db", i18n::OPTION_LOOSE),
            ("-cp a.jar b.jar", i18n::OPTION_LOOSE),
            ("--class-path=a.jar b.jar", i18n::OPTION_LOOSE),
            (r#""""#, i18n::OPTION_LOOSE),
            ("@", i18n::OPTION_LOOSE),
            ("@@options.txt", i18n::OPTION_LOOSE),
            ("--disable-@files @options.txt", i18n::OPTION_LOOSE),
        ] {
            assert_eq!(parse(text), Err(reason), "{text}");
        }
        assert_eq!(check(&list(&[r#"-Da="1"#])), Err(i18n::OPTION_QUOTE));
    }

    #[test]
    fn conflicts_only_warn() {
        let found = |text: &str, pack| {
            let found = warnings(&parse(text).unwrap(), pack);
            found
                .into_iter()
                .map(|w| (w.option, w.conflict))
                .collect::<Vec<_>>()
        };
        for (text, option, conflict) in [
            ("-Xmx4G", "-Xmx4G", Conflict::Memory),
            ("-Xms1G", "-Xms1G", Conflict::Memory),
            ("-mx4G", "-mx4G", Conflict::Memory),
            ("-ms1G", "-ms1G", Conflict::Memory),
            ("-XX:MaxHeapSize=4G", "-XX:MaxHeapSize", Conflict::Memory),
            (
                "-XX:InitialHeapSize=1G",
                "-XX:InitialHeapSize",
                Conflict::Memory,
            ),
            ("-cp a.jar", "-cp", Conflict::Start),
            ("-classpath a.jar", "-classpath", Conflict::Start),
            ("--class-path a.jar", "--class-path", Conflict::Start),
            ("--class-path=a.jar", "--class-path", Conflict::Start),
            ("-p mods", "-p", Conflict::Start),
            ("--module-path=mods", "--module-path", Conflict::Start),
            ("-jar a.jar", "-jar", Conflict::Start),
            ("-m a/b", "-m", Conflict::Start),
            ("--module=a/b", "--module", Conflict::Start),
            (
                "-Djava.library.path=x",
                "-Djava.library.path",
                Conflict::Property,
            ),
            ("-Djna.tmpdir=x", "-Djna.tmpdir", Conflict::Property),
            (
                "-Dminecraft.launcher.brand=x",
                "-Dminecraft.launcher.brand",
                Conflict::Property,
            ),
            ("@options.txt", "@options.txt", Conflict::File),
            ("-cp @options.txt", "@options.txt", Conflict::File),
            ("-XX:VMOptionsFile=a", "-XX:VMOptionsFile", Conflict::File),
            ("-XX:Flags=a", "-XX:Flags", Conflict::File),
            ("-version", "-version", Conflict::Exit),
            ("--version", "--version", Conflict::Exit),
            ("-help", "-help", Conflict::Exit),
            ("--help", "--help", Conflict::Exit),
            ("-?", "-?", Conflict::Exit),
            ("-h", "-h", Conflict::Exit),
            ("--dry-run", "--dry-run", Conflict::Exit),
            ("-X", "-X", Conflict::Exit),
            ("--list-modules", "--list-modules", Conflict::Exit),
        ] {
            let expected = (option.to_string(), conflict);
            assert!(found(text, false).contains(&expected), "{text}");
        }
        for text in [
            "",
            "-XX:+UseZGC -Xmn256M -Xss2M -XX:MaxRAMPercentage=50",
            "-Dmy.java.library.path=x -Dignorelist=x",
            "--add-opens java.base/java.util=ALL-UNNAMED",
            "-showversion -Xint",
        ] {
            assert_eq!(found(text, true), [], "{text}");
        }
        assert_eq!(found("-DignoreList=x", false), []);
        let property = ("-DignoreList".to_string(), Conflict::Property);
        assert_eq!(found("-DignoreList=x", true), [property]);
        // What follows the program belongs to it.
        assert_eq!(found("-jar a.jar -Xmx4G", false).len(), 1);
    }

    #[test]
    fn games_leave_memory_for_windows() {
        for (active, new, pc, asks) in [
            (&[][..], 65536, Some(16384), false),
            (&[4096], 4096, Some(12288), false),
            (&[4096], 4097, Some(12288), true),
            (&[4096, 4096], 4096, Some(16384), false),
            (&[4096, 4096, 1], 4096, Some(16384), true),
            (&[4096], 4096, None, false),
            (&[u32::MAX], u32::MAX, Some(u32::MAX), true),
        ] {
            let crowd = Crowd::check(active, new, pc);
            assert_eq!(crowd.is_some(), asks, "{active:?} {new} {pc:?}");
        }
    }
}

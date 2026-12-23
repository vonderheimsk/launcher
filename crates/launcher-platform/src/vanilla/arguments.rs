use anyhow::{Context, Result, ensure};
use launcher_core::{i18n, jvm::NATIVES_PROPERTIES};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Rule {
    action: String,
    os: Option<Os>,
    #[serde(default)]
    features: BTreeMap<String, bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Os {
    name: Option<String>,
    arch: Option<String>,
    version: Option<String>,
}

pub(super) fn allowed(rules: &[Rule]) -> Result<bool> {
    let mut include = rules.is_empty();
    for rule in rules {
        if let Some(os) = &rule.os {
            if os.name.as_deref().is_some_and(|n| n != "windows")
                || os
                    .arch
                    .as_deref()
                    .is_some_and(|a| !matches!(a, "amd64" | "x86_64"))
            {
                continue;
            }
            ensure!(os.version.is_none(), i18n::WINDOWS_RULE);
        }
        if rule.features.values().any(|enabled| *enabled) {
            continue;
        }
        ensure!(
            matches!(rule.action.as_str(), "allow" | "disallow"),
            i18n::UNKNOWN_RULE
        );
        include = rule.action == "allow";
    }
    Ok(include)
}

#[derive(Deserialize)]
pub(super) struct Arguments {
    game: Vec<Argument>,
    jvm: Vec<Argument>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Argument {
    Plain(String),
    Conditional { rules: Vec<Rule>, value: Values },
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Values {
    One(String),
    Many(Vec<String>),
}

fn flatten(args: Vec<Argument>) -> Result<Vec<String>> {
    let mut result = Vec::new();
    for arg in args {
        match arg {
            Argument::Plain(s) => result.push(s),
            Argument::Conditional { rules, value } if allowed(&rules)? => match value {
                Values::One(s) => result.push(s),
                Values::Many(v) => result.extend(v),
            },
            _ => {}
        }
    }
    Ok(result)
}

pub(super) struct Layout {
    /// What Minecraft asks Java for, in its order.
    pub options: Vec<&'static str>,
    /// The folder of each of `NATIVES_PROPERTIES`, inside the one for native files.
    pub natives: [&'static str; 4],
    pub user_type: bool,
    pub client_ids: bool,
}

const HEAP_DUMP: &str =
    "-XX:HeapDumpPath=MojangTricksIntelDriversForPerformance_javaw.exe_minecraft.exe.heapdump";

/// The reviewed options. Some take the next word too.
const KNOWN: [&[&str]; 5] = [
    &[HEAP_DUMP],
    &["-XX:StackShadowPages=32"],
    &["--sun-misc-unsafe-memory-access=allow"],
    &["--enable-native-access=ALL-UNNAMED"],
    &["--add-exports", "java.base/jdk.internal.misc=ALL-UNNAMED"],
];
const TOGETHER: [&str; 4] = [""; 4];
const APART: [&str; 4] = ["java", "jna", "lwjgl", "netty"];

fn rest(natives: [&str; 4]) -> Vec<String> {
    let folders = NATIVES_PROPERTIES.iter().zip(natives).map(|(key, name)| {
        let slash = if name.is_empty() { "" } else { "/" };
        format!("-D{key}=${{natives_directory}}{slash}{name}")
    });
    let fixed = [
        "-Dminecraft.launcher.brand=${launcher_name}",
        "-Dminecraft.launcher.version=${launcher_version}",
        "-cp",
        "${classpath}",
    ];
    folders.chain(fixed.map(String::from)).collect()
}

impl Arguments {
    // Never pass arbitrary catalog strings to Java.
    pub fn resolve(self) -> Result<Layout> {
        let jvm = flatten(self.jvm)?;
        let mut options = vec![];
        let mut left = &jvm[..];
        while let Some(known) = KNOWN.iter().find(|known| {
            let words = left.iter().take(known.len());
            words.eq(known.iter())
        }) {
            options.extend_from_slice(known);
            left = &left[known.len()..];
        }
        let natives = [TOGETHER, APART].into_iter().find(|n| rest(*n) == left);
        let natives = natives.context(i18n::JVM_LAYOUT)?;
        let game = flatten(self.game)?;
        let client_ids = game.iter().any(|s| s == "--clientId");
        let user_type = game.iter().any(|s| s == "--userType");
        let mut expected = vec![
            "--username",
            "${auth_player_name}",
            "--version",
            "${version_name}",
            "--gameDir",
            "${game_directory}",
            "--assetsDir",
            "${assets_root}",
            "--assetIndex",
            "${assets_index_name}",
            "--uuid",
            "${auth_uuid}",
            "--accessToken",
            "${auth_access_token}",
        ];
        if client_ids {
            expected.extend(["--clientId", "${clientid}", "--xuid", "${auth_xuid}"]);
        }
        if user_type {
            expected.extend(["--userType", "${user_type}"]);
        }
        expected.extend(["--versionType", "${version_type}"]);
        ensure!(game == expected, i18n::GAME_LAYOUT);
        Ok(Layout {
            options,
            natives,
            user_type,
            client_ids,
        })
    }
}

#[test]
fn windows_rules() {
    let rules: Vec<Rule> = serde_json::from_str(r#"[{"action":"allow"},{"action":"disallow","os":{"name":"windows"}},{"action":"allow","os":{"arch":"x86"}}]"#).unwrap();
    assert!(!allowed(&rules).unwrap());
    assert!(allowed(&rules[..1]).unwrap());
}

#[test]
fn only_reviewed_layouts_are_accepted() {
    let game = r#""--username","${auth_player_name}","--version","${version_name}","--gameDir","${game_directory}","--assetsDir","${assets_root}","--assetIndex","${assets_index_name}","--uuid","${auth_uuid}","--accessToken","${auth_access_token}","--versionType","${version_type}""#;
    let resolve = |options: &[&str], natives, extra: &[&str]| {
        let mut jvm: Vec<_> = options.iter().map(|option| option.to_string()).collect();
        jvm.extend(rest(natives));
        jvm.extend(extra.iter().map(|option| option.to_string()));
        let jvm = serde_json::to_string(&jvm).unwrap();
        let text = format!(r#"{{"game":[{game}],"jvm":{jvm}}}"#);
        let layout = serde_json::from_str::<Arguments>(&text).unwrap().resolve();
        layout.map(|layout| (layout.options, layout.natives))
    };
    let unsafe_memory = "--sun-misc-unsafe-memory-access=allow";
    let native = "--enable-native-access=ALL-UNNAMED";
    let exports = ["--add-exports", "java.base/jdk.internal.misc=ALL-UNNAMED"];
    for (options, natives) in [
        (vec![], TOGETHER),
        (vec![HEAP_DUMP], TOGETHER),
        // 26.1 and 26.4.1.
        (vec![HEAP_DUMP, unsafe_memory, native], TOGETHER),
        (
            vec![
                HEAP_DUMP,
                "-XX:StackShadowPages=32",
                native,
                exports[0],
                exports[1],
            ],
            APART,
        ),
    ] {
        let found = resolve(&options, natives, &[]).unwrap();
        assert_eq!(found, (options, natives));
    }
    for (options, natives, extra) in [
        (&["-javaagent:x.jar"][..], TOGETHER, &[][..]),
        (
            &["--add-exports", "java.base/java.lang=ALL-UNNAMED"],
            APART,
            &[],
        ),
        (&["--add-exports"], APART, &[]),
        (&[], ["java", "", "", ""], &[]),
        (&[], TOGETHER, &["-Dx=1"]),
    ] {
        assert!(resolve(options, natives, extra).is_err(), "{options:?}");
    }
}

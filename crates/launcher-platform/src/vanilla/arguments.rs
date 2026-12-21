use anyhow::{Result, ensure};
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

// The last matching rule wins. Local profiles enable no optional launch features.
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
            ensure!(os.version.is_none(), "Unsupported Windows version rule.");
        }
        if rule.features.values().any(|enabled| *enabled) {
            continue;
        }
        ensure!(
            matches!(rule.action.as_str(), "allow" | "disallow"),
            "Unknown manifest rule."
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
    pub heap_dump: bool,
    pub user_type: bool,
    pub client_ids: bool,
}

const HEAP_DUMP: &str =
    "-XX:HeapDumpPath=MojangTricksIntelDriversForPerformance_javaw.exe_minecraft.exe.heapdump";

impl Layout {
    pub fn heap_option(&self) -> Option<&'static str> {
        self.heap_dump.then_some(HEAP_DUMP)
    }
}

impl Arguments {
    // Only expand reviewed templates. Never pass arbitrary catalog strings to Java.
    pub fn resolve(self) -> Result<Layout> {
        let jvm = flatten(self.jvm)?;
        let heap_dump = jvm.first().is_some_and(|v| v == HEAP_DUMP);
        ensure!(
            jvm[usize::from(heap_dump)..]
                == [
                    "-Djava.library.path=${natives_directory}",
                    "-Djna.tmpdir=${natives_directory}",
                    "-Dorg.lwjgl.system.SharedLibraryExtractPath=${natives_directory}",
                    "-Dio.netty.native.workdir=${natives_directory}",
                    "-Dminecraft.launcher.brand=${launcher_name}",
                    "-Dminecraft.launcher.version=${launcher_version}",
                    "-cp",
                    "${classpath}"
                ],
            "Unsupported JVM argument layout."
        );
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
        ensure!(game == expected, "Unsupported Minecraft argument layout.");
        Ok(Layout {
            heap_dump,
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

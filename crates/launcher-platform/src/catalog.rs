use launcher_core::catalog::{Category, Listing, Loader, Page, Query, Source, SourceError};
use launcher_core::coordinator::{Providers, SourceResult};
use serde::Deserialize;
use std::time::Duration;

pub(crate) const KEY: &str = "CURSEFORGE_API_KEY";
const LIMIT: usize = 10;
const INVALID: SourceError = SourceError::InvalidResponse;
const MISSING: SourceError = SourceError::MissingKey;

/// The public Modrinth and CurseForge catalogs.
/// Keeps one agent, so nearby searches reuse the connection.
pub struct PublicCatalogs(ureq::Agent);

impl Default for PublicCatalogs {
    fn default() -> Self {
        Self(
            ureq::Agent::config_builder()
                .https_only(true)
                .max_redirects(0)
                .timeout_global(Some(Duration::from_secs(12)))
                .build()
                .into(),
        )
    }
}

impl Providers for PublicCatalogs {
    fn search(&self, source: Source, query: &Query) -> SourceResult {
        search(&self.0, source, query)
    }
}

fn params(source: Source, q: &Query) -> Vec<(&'static str, String)> {
    let offset = (q.page * LIMIT).to_string();
    match source {
        Source::Modrinth => {
            let mut facets = vec![vec!["project_type:mod".to_string()]];
            if let Some(version) = &q.version {
                facets.push(vec![format!("versions:{version}")]);
            }
            if let Some(loader) = q.loader {
                let tag = match loader {
                    Loader::NeoForge => "neoforge",
                    Loader::Forge => "forge",
                    Loader::Fabric => "fabric",
                };
                facets.push(vec![format!("categories:{tag}")]);
            }
            if let Some(category) = q.category {
                let tag = match category {
                    Category::Magic => "magic",
                    Category::Storage => "storage",
                    Category::Technology => "technology",
                    Category::Adventure => "adventure",
                };
                facets.push(vec![format!("categories:{tag}")]);
            }
            vec![
                ("query", q.text.clone()),
                ("offset", offset),
                ("limit", LIMIT.to_string()),
                (
                    "index",
                    if q.downloads {
                        "downloads"
                    } else {
                        "relevance"
                    }
                    .into(),
                ),
                ("facets", serde_json::json!(facets).to_string()),
            ]
        }
        Source::CurseForge => {
            let mut p = vec![
                ("gameId", "432".into()),
                ("classId", "6".into()),
                ("index", offset),
                ("pageSize", LIMIT.to_string()),
            ];
            if !q.text.is_empty() {
                p.push(("searchFilter", q.text.clone()));
            }
            if q.downloads {
                p.extend([("sortField", "6".into()), ("sortOrder", "desc".into())]);
            }
            if let Some(version) = &q.version {
                p.push(("gameVersion", version.clone()));
            }
            if let Some(loader) = q.loader {
                p.push((
                    "modLoaderType",
                    match loader {
                        Loader::NeoForge => "6",
                        Loader::Forge => "1",
                        Loader::Fabric => "4",
                    }
                    .into(),
                ));
            }
            if let Some(category) = q.category {
                p.push((
                    "categoryId",
                    match category {
                        Category::Magic => "419",
                        Category::Storage => "420",
                        Category::Technology => "412",
                        Category::Adventure => "422",
                    }
                    .into(),
                ));
            }
            p
        }
    }
}

#[derive(Deserialize)]
struct Modrinth {
    hits: Vec<Hit>,
    total_hits: usize,
}
#[derive(Deserialize)]
struct Hit {
    slug: Option<String>,
    project_id: String,
    title: String,
    description: String,
    author: String,
    downloads: u64,
}
#[derive(Deserialize)]
struct CurseForge {
    data: Vec<Mod>,
    pagination: Pagination,
}
#[derive(Deserialize)]
struct Pagination {
    #[serde(rename = "totalCount")]
    total: usize,
}
#[derive(Deserialize)]
struct Mod {
    slug: String,
    id: u64,
    name: String,
    summary: String,
    authors: Vec<Author>,
    #[serde(rename = "downloadCount")]
    downloads: f64,
}
#[derive(Deserialize)]
struct Author {
    name: String,
}

fn valid_slug(slug: &str) -> bool {
    !matches!(slug, "" | "." | "..")
        && slug
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
}

fn parse(source: Source, page: usize, bytes: &[u8]) -> SourceResult {
    let (items, total): (Vec<Listing>, usize) = match source {
        Source::Modrinth => {
            let data: Modrinth = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
            (
                data.hits
                    .into_iter()
                    .map(|hit| Listing {
                        source,
                        slug: hit
                            .slug
                            .filter(|s| valid_slug(s))
                            .unwrap_or_else(|| hit.project_id.clone()),
                        id: hit.project_id,
                        title: hit.title,
                        summary: hit.description,
                        author: hit.author,
                        downloads: hit.downloads,
                    })
                    .collect(),
                data.total_hits,
            )
        }
        Source::CurseForge => {
            let data: CurseForge = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
            (
                data.data
                    .into_iter()
                    .map(|m| Listing {
                        source,
                        id: m.id.to_string(),
                        slug: m.slug,
                        title: m.name,
                        summary: m.summary,
                        author: m
                            .authors
                            .into_iter()
                            .next()
                            .map(|a| a.name)
                            .unwrap_or_default(),
                        downloads: m.downloads as u64,
                    })
                    .collect(),
                data.pagination.total.min(10000),
            )
        }
    };
    if items.len() > LIMIT
        || items.iter().any(|m| {
            !valid_slug(&m.slug)
                || m.id.is_empty()
                || !m.id.bytes().all(|c| c.is_ascii_alphanumeric())
        })
    {
        return Err(INVALID);
    }
    Ok(Page {
        more: !items.is_empty() && (page + 1) * LIMIT < total,
        items,
    })
}

fn search(client: &ureq::Agent, source: Source, q: &Query) -> SourceResult {
    let url = match source {
        Source::Modrinth => "https://api.modrinth.com/v2/search",
        Source::CurseForge => "https://api.curseforge.com/v1/mods/search",
    };
    if source == Source::CurseForge && q.page >= 10000 / LIMIT {
        return Ok(Page {
            items: vec![],
            more: false,
        });
    }
    let mut request = client
        .get(url)
        .header(
            "User-Agent",
            concat!(
                "Launcher/",
                env!("CARGO_PKG_VERSION"),
                " (github.com/vonderheimsk/launcher)"
            ),
        )
        .header("Accept", "application/json")
        .query_pairs(params(source, q));
    if source == Source::CurseForge {
        let key = std::env::var(KEY).map_err(|_| MISSING)?;
        if key.trim().is_empty() {
            return Err(MISSING);
        }
        request = request.header("x-api-key", key.trim());
    }
    let mut response = request.call().map_err(|err| match err {
        ureq::Error::StatusCode(401 | 403) if source == Source::CurseForge => SourceError::Denied,
        ureq::Error::StatusCode(429) => SourceError::RateLimited,
        _ => SourceError::Unreachable,
    })?;
    let bytes = response
        .body_mut()
        .with_config()
        .limit(4 * 1024 * 1024)
        .read_to_vec()
        .map_err(|_| INVALID)?;
    parse(source, q.page, &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use launcher_core::catalog::projects;
    use launcher_core::coordinator::{
        Coordinator, Grants, Outcome, ProjectContext, Projects, Scope, Search, Sources,
    };
    use launcher_core::queue::{Limits, Priority};

    fn coordinator(providers: impl Providers + 'static) -> Coordinator {
        let limits = Limits {
            running: 2,
            waiting: 0,
            passes: 1,
        };
        let versions = crate::versions::MojangVersions {
            root: "unused".into(),
        };
        // Each job runs on the calling thread.
        Coordinator::new(providers, versions, NoRead, limits, Box::new(|job| job()))
    }

    #[test]
    #[ignore = "live public catalog"]
    fn catalog_live_pagination() {
        let catalogs = PublicCatalogs::default();
        for (text, loader) in [("Sodium", None), ("", Some(Loader::NeoForge))] {
            let mut query = Query {
                text: text.into(),
                version: Some("1.21.1".into()),
                loader,
                ..Query::default()
            };
            let first = catalogs.search(Source::Modrinth, &query).unwrap();
            assert!(first.more);
            query.page = 1;
            let second = catalogs.search(Source::Modrinth, &query).unwrap();
            assert_eq!(second.items.len(), LIMIT);
            assert_ne!(first.items[0].id, second.items[0].id);
        }
    }
    #[test]
    fn catalog_sodium_second_page_keeps_dotted_slugs_and_falls_back_to_id() {
        let page = parse(Source::Modrinth, 1, br#"{"hits":[
          {"project_id":"5vV6tCDu","slug":"mc1.16.5-sodium-chinese-localization-pack","title":"Translation","description":"","author":"LoongLy","downloads":1},
          {"project_id":"test2","slug":"../unsafe","title":"Other","description":"","author":"A","downloads":1}
        ],"total_hits":22}"#).unwrap();
        assert_eq!(page.items.len(), 2);
        assert!(page.more);
        assert_eq!(
            page.items[0].url(),
            "https://modrinth.com/mod/mc1.16.5-sodium-chinese-localization-pack"
        );
        assert_eq!(page.items[1].url(), "https://modrinth.com/mod/test2");
        for slug in [".", "..", "a/b", "a?b", "a#b", "%2F"] {
            assert!(!valid_slug(slug));
        }
    }
    #[test]
    fn catalog_search_contracts() {
        let q = Query {
            text: "a & b".into(),
            version: Some("1.21.1".into()),
            loader: Some(Loader::NeoForge),
            category: Some(Category::Magic),
            page: 1,
            downloads: true,
        };
        let p = params(Source::CurseForge, &q);
        for (k, v) in [
            ("index", "10"),
            ("searchFilter", "a & b"),
            ("modLoaderType", "6"),
            ("categoryId", "419"),
            ("gameVersion", "1.21.1"),
            ("sortField", "6"),
        ] {
            assert!(p.contains(&(k, v.into())));
        }
        let p = params(Source::Modrinth, &q);
        assert!(p.contains(&("facets",r#"[["project_type:mod"],["versions:1.21.1"],["categories:neoforge"],["categories:magic"]]"#.into())));
        let cf=parse(Source::CurseForge,0,br#"{"data":[{"slug":"waystones","id":245755,"name":"Waystones","summary":"Warp","authors":[{"name":"Blay"}],"downloadCount":15.0}],"pagination":{"totalCount":1}}"#).unwrap();
        assert_eq!(cf.items[0].author, "Blay");
        assert!(!cf.more);
        assert_eq!(
            cf.items[0].url(),
            "https://www.curseforge.com/minecraft/mc-mods/waystones"
        );
        let mr=parse(Source::Modrinth,0,br#"{"hits":[{"slug":"waystones","project_id":"LOpKHB2A","title":"Waystones","description":"Warp","author":"Blay","downloads":11}],"total_hits":20}"#).unwrap();
        assert!(mr.more);
        assert!(parse(Source::Modrinth, 0, b"{}").is_err());
    }
    struct Recorded;

    impl Providers for Recorded {
        fn search(&self, source: Source, q: &Query) -> SourceResult {
            let bytes: &[u8] = match (source, q.page) {
                (Source::Modrinth, 0) => br#"{"hits":[
                  {"slug":"waystones-clone","project_id":"other","title":"Waystones","description":"","author":"A","downloads":2},
                  {"slug":"waystones","project_id":"LOpKHB2A","title":"Waystones","description":"","author":"Blay","downloads":11}
                ],"total_hits":12}"#,
                (Source::Modrinth, _) => br#"{"hits":[
                  {"slug":"sodium","project_id":"AANobbMI","title":"Sodium","description":"","author":"J","downloads":1}
                ],"total_hits":12}"#,
                (Source::CurseForge, 0) => br#"{"data":[{"slug":"waystones","id":245755,"name":"Waystones","summary":"","authors":[],"downloadCount":15.0}],"pagination":{"totalCount":1}}"#,
                (Source::CurseForge, _) => return Err(SourceError::Unreachable),
            };
            parse(source, q.page, bytes)
        }
    }

    struct NoRead;

    impl Projects for NoRead {
        fn search_context(&self, _: i64) -> Option<ProjectContext> {
            panic!("a global search read an instance")
        }
    }

    #[test]
    fn catalog_action_matches_between_clients() {
        let coordinator = coordinator(Recorded);
        let run = |caller: &str, grants: Grants, page| {
            let (attempt, parts) = coordinator
                .client(caller, grants)
                .submit(
                    Search {
                        sources: Sources::All,
                        scope: Scope::Global,
                        query: Query {
                            page,
                            ..Query::default()
                        },
                    },
                    Priority::Explicit,
                )
                .unwrap();
            let shown: Vec<_> = parts.into_iter().map(|(_, reply)| reply.wait()).collect();
            let report = attempt.report().unwrap();
            // What the window receives per source is what the report holds.
            assert!(shown.iter().eq(report.results.iter().map(|(_, r)| r)));
            (report.results.clone(), report.outcome)
        };
        let delegated = Grants {
            search: true,
            ..Grants::default()
        };
        for page in [0, 1] {
            assert_eq!(
                run("window", Grants::owner(), page),
                run("test", delegated.clone(), page)
            );
        }
        let (first, outcome) = run("test", delegated.clone(), 0);
        assert_eq!(outcome, Outcome::Succeeded);
        let (mr, cf) = (first[0].1.as_ref().unwrap(), first[1].1.as_ref().unwrap());
        assert!(mr.more && !cf.more);
        let rows = projects(&mr.items, &cf.items);
        let ids: Vec<Vec<&str>> = rows
            .iter()
            .map(|row| row.iter().map(|l| l.id.as_str()).collect())
            .collect();
        assert_eq!(ids, [vec!["other"], vec!["245755", "LOpKHB2A"]]);
        let (second, outcome) = run("test", delegated, 1);
        assert_eq!(outcome, Outcome::Partial);
        assert_eq!(second[0].1.as_ref().unwrap().items[0].id, "AANobbMI");
        assert_eq!(second[1].1, Err(SourceError::Unreachable));
    }

    /// Prints what the action returns, to compare with the window.
    #[test]
    #[ignore = "live public catalog"]
    fn catalog_live_action() {
        let coordinator = coordinator(PublicCatalogs::default());
        let (attempt, _) = coordinator
            .client("test", Grants::owner())
            .submit(
                Search {
                    sources: Sources::All,
                    scope: Scope::Global,
                    query: Query {
                        text: std::env::var("CATALOG_QUERY").unwrap_or_default(),
                        version: Some("1.21.1".into()),
                        ..Query::default()
                    },
                },
                Priority::Explicit,
            )
            .unwrap();
        let report = attempt.report().unwrap();
        println!("outcome {:?}", report.outcome);
        for (source, result) in &report.results {
            match result {
                Ok(page) => {
                    for item in &page.items {
                        println!(
                            "{} {} {} | {}",
                            source.name(),
                            item.id,
                            item.title,
                            item.author
                        );
                    }
                    println!("{} more={}", source.name(), page.more);
                }
                Err(e) => println!("{} {e:?}", source.name()),
            }
        }
    }

    #[test]
    #[ignore = "live public catalog"]
    fn catalog_live_waystones() {
        let catalogs = PublicCatalogs::default();
        let query = Query {
            text: "Waystones".into(),
            version: Some("1.21.1".into()),
            loader: Some(Loader::NeoForge),
            ..Query::default()
        };
        let page = catalogs.search(Source::Modrinth, &query).unwrap();
        assert!(page.items.iter().any(|item| item.id == "LOpKHB2A"));
        if std::env::var_os(KEY).is_some() {
            assert!(
                catalogs
                    .search(Source::CurseForge, &query)
                    .unwrap()
                    .items
                    .iter()
                    .any(|m| m.id == "245755")
            );
        } else {
            assert_eq!(
                catalogs.search(Source::CurseForge, &query).unwrap_err(),
                MISSING
            );
        }
    }
}

use crate::{domain_matches, normalize_retrieval_domain};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WebSourceClass {
    Official,
    Documentation,
    Code,
    Academic,
    News,
    Community,
    Other,
}

pub fn classify_web_source(host: &str) -> WebSourceClass {
    use WebSourceClass::*;
    const SOURCES: &[(WebSourceClass, &[&str])] = &[
        (
            Official,
            &[
                "gov",
                "gov.cn",
                "gov.uk",
                "gov.au",
                "gc.ca",
                "gouv.fr",
                "go.jp",
                "europa.eu",
            ],
        ),
        (
            Documentation,
            &[
                "docs.rs",
                "readthedocs.io",
                "docs.python.org",
                "developer.mozilla.org",
            ],
        ),
        (
            Code,
            &["github.com", "gitlab.com", "codeberg.org", "bitbucket.org"],
        ),
        (
            Academic,
            &["edu", "edu.cn", "ac.uk", "arxiv.org", "plos.org", "doi.org"],
        ),
        (
            News,
            &[
                "reuters.com",
                "apnews.com",
                "bbc.com",
                "bbc.co.uk",
                "theguardian.com",
            ],
        ),
        (
            Community,
            &[
                "stackoverflow.com",
                "stackexchange.com",
                "reddit.com",
                "news.ycombinator.com",
            ],
        ),
    ];

    let Ok(host) = normalize_retrieval_domain(host) else {
        return Other;
    };
    for &(class, domains) in SOURCES {
        if domains.iter().any(|domain| domain_matches(&host, domain)) {
            return class;
        }
    }
    match host.split('.').next() {
        Some("docs" | "documentation" | "developer" | "developers") => Documentation,
        _ => Other,
    }
}

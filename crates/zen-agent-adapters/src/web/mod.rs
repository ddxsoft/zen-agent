#[cfg(feature = "web-test-fixture")]
mod brave;
pub(crate) mod config;
mod research_evidence;
mod tavily;
#[cfg(feature = "web-test-fixture")]
pub mod test_support;
mod transport;
#[cfg(feature = "web-test-fixture")]
pub use brave::{BraveSearchFixture, BraveSearchLanguage};
pub use config::{normalize_web_url, normalize_workbench_web_search_endpoint, ValidatedWebConfig};
pub use research_evidence::{research_evidence_id, research_page_reference};
pub use tavily::TavilyWebRetrieval;

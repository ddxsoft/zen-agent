//! Knowledge command facade over the existing shared helper implementation.

#[allow(unused_imports)]
pub(crate) use super::{
    run_knowledge_check_command, run_knowledge_inspect_command, run_knowledge_list_command,
    run_knowledge_search_command,
};

pub(crate) fn format_usage(r: &crate::client::KnowledgeUsageSnapshot) -> String {
    let mut text=format!("window: {} .. {} ({} days)\nsample_count: {}\nsearches: {}\nno_results: {}\nsearch_failed: {}\nfetched: {}\nfetch_failed: {}\nconsumed: {}\ncited: {}\nagent_observations: {}\nuser_useful: {}\nuser_not_useful: {}\nuser_incorrect: {}\nuser_outdated: {}\ndropped_count: {}\ndropped_count_complete: {}\nsources_truncated: {}\n",r.window_start,r.window_end,r.days,r.sample_count,r.searches,r.no_results,r.search_failed,r.fetched,r.fetch_failed,r.consumed,r.cited,r.agent_observations,r.user_useful,r.user_not_useful,r.user_incorrect,r.user_outdated,r.dropped_count,r.dropped_count_complete,r.sources_truncated);
    for s in &r.sources {
        text.push_str(&format!("source: {} version={} sample={} fetched={} consumed={} cited={} agent_observations={} user_incorrect={} user_outdated={}\n",s.source_id,s.content_version.as_deref().unwrap_or("unknown"),s.sample_count,s.fetched,s.consumed,s.cited,s.agent_observations,s.user_incorrect,s.user_outdated));
    }
    text
}

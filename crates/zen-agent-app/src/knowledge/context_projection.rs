use zen_agent_domain::{KnowledgeBackendId, KnowledgeCitation, KnowledgeHit};

/// Match only fragments that survived projection, even with citations disabled.
/// These short-lived fragments are never part of the serialized receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PromptSourceBinding {
    pub receipt: String,
    pub fragments: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct KnowledgeContextProjection {
    pub rendered: String,
    pub required_bytes: usize,
    pub selected_hit_count: usize,
    pub replay_sources: Vec<PromptSourceBinding>,
    pub citation_count: usize,
    pub rendered_bytes: usize,
    pub guard_blocked_count: usize,
    pub truncated: bool,
}

#[cfg(test)]
pub(crate) fn project_guarded_knowledge_hits(
    hits: &[KnowledgeHit],
    maximum_rendered_bytes: usize,
) -> KnowledgeContextProjection {
    project_guarded_knowledge_hits_with_options(
        hits,
        maximum_rendered_bytes,
        true,
        |_| false,
        |_| Some(String::new()),
    )
    .expect("optional hits may be dropped to fit")
}

pub(crate) fn project_guarded_knowledge_hits_with_options(
    hits: &[KnowledgeHit],
    maximum_rendered_bytes: usize,
    include_citations: bool,
    is_required: impl Fn(&KnowledgeHit) -> bool,
    source_receipt: impl Fn(&KnowledgeHit) -> Option<String>,
) -> Result<KnowledgeContextProjection, KnowledgeBackendId> {
    // Keep ranking within each group. An earlier optional hit must not consume
    // space needed for a required quote or its citation.
    let (required, optional): (Vec<_>, Vec<_>) = hits.iter().partition(|hit| is_required(hit));
    let required_count = required.len();
    let mut required_bytes = 0;
    let mut rendered = String::from("\n\n[Retrieved Knowledge]\n");
    let mut selected_hit_count = 0;
    let mut replay_sources = Vec::new();
    let mut truncated = false;
    for hit in required.into_iter().chain(optional) {
        let prefix = format!("- {}\n", hit.citation.title.as_str());
        let suffix = if include_citations {
            let citation = render_citation(&hit.citation);
            format!("  [source: {citation}]\n")
        } else {
            String::new()
        };
        let remaining = maximum_rendered_bytes.saturating_sub(rendered.len());
        let excerpt_budget = remaining.saturating_sub(prefix.len() + suffix.len());
        let full_quote = quote_excerpt(hit.excerpt.as_str(), usize::MAX);
        let quoted = if full_quote.len() > excerpt_budget || full_quote.is_empty() {
            if selected_hit_count < required_count {
                return Err(hit.citation.reference.backend_id.clone());
            }
            truncated = true;
            quote_excerpt(hit.excerpt.as_str(), excerpt_budget)
        } else {
            full_quote
        };
        if quoted.is_empty() {
            break;
        }
        let mut fragments = vec![hit.citation.title.as_str().to_owned()];
        fragments.extend(
            quoted
                .lines()
                .map(|line| line.trim_start_matches("  > ").trim_end_matches('…').trim())
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
        );
        if include_citations {
            let reference = &hit.citation.reference;
            fragments.push(render_citation(&hit.citation));
            // A fallback URI exposes these fields independently. An explicit
            // external URI does not make hidden record identifiers visible.
            if reference.uri.is_none() {
                fragments.push(reference.source_id.as_str().to_owned());
                fragments.push(reference.document_id.as_str().to_owned());
                if let Some(chunk) = &reference.chunk_id {
                    fragments.push(chunk.as_str().to_owned());
                }
            }
        }
        replay_sources.push(PromptSourceBinding {
            receipt: source_receipt(hit)
                .ok_or_else(|| hit.citation.reference.backend_id.clone())?,
            fragments,
        });
        rendered.push_str(&prefix);
        rendered.push_str(&quoted);
        rendered.push_str(&suffix);
        selected_hit_count += 1;
        if selected_hit_count <= required_count {
            required_bytes = rendered.len();
        }
    }
    if selected_hit_count == 0 {
        return Ok(KnowledgeContextProjection {
            truncated,
            ..KnowledgeContextProjection::default()
        });
    }
    Ok(KnowledgeContextProjection {
        rendered_bytes: rendered.len(),
        rendered,
        required_bytes,
        selected_hit_count,
        replay_sources,
        citation_count: if include_citations {
            selected_hit_count
        } else {
            0
        },
        guard_blocked_count: 0,
        truncated,
    })
}

fn render_citation(citation: &KnowledgeCitation) -> String {
    let reference = &citation.reference;
    if let Some(uri) = reference.uri.as_ref() {
        return uri.as_str().to_owned();
    }
    let mut value = format!(
        "knowledge://{}/{}/{}",
        reference.backend_id, reference.source_id, reference.document_id
    );
    if let Some(chunk_id) = reference.chunk_id.as_ref() {
        value.push('#');
        value.push_str(chunk_id.as_str());
    }
    value
}

fn quote_excerpt(excerpt: &str, maximum_bytes: usize) -> String {
    if maximum_bytes < "  > \n".len() {
        return String::new();
    }
    let full = excerpt
        .lines()
        .map(|line| format!("  > {line}\n"))
        .collect::<String>();
    if full.len() <= maximum_bytes {
        return full;
    }
    let prefix = "  > ";
    let suffix = "…\n";
    if maximum_bytes <= prefix.len() + suffix.len() {
        return String::new();
    }
    let limit = maximum_bytes - prefix.len() - suffix.len();
    let mut end = limit.min(excerpt.len());
    while !excerpt.is_char_boundary(end) {
        end -= 1;
    }
    format!("{prefix}{}{suffix}", excerpt[..end].trim_end())
}

#[cfg(test)]
mod tests {
    use time::OffsetDateTime;
    use zen_agent_domain::{
        KnowledgeBackendId, KnowledgeCitation, KnowledgeDocumentId, KnowledgeExcerpt,
        KnowledgeFreshness, KnowledgeHit, KnowledgeMetadata, KnowledgeReference,
        KnowledgeRelevance, KnowledgeSourceId, KnowledgeTitle, KnowledgeUri,
    };

    use super::project_guarded_knowledge_hits;

    #[test]
    fn replay_binds_only_rendered_identifiers() {
        for (uri, show) in [
            (None, true),
            (None, false),
            (Some("https://kb.example/intro"), true),
        ] {
            let mut item = hit("body", uri);
            item.citation.reference.chunk_id =
                Some(zen_agent_domain::KnowledgeChunkId::new("section_1").unwrap());
            let projection = super::project_guarded_knowledge_hits_with_options(
                &[item],
                4096,
                show,
                |_| false,
                |_| Some("receipt".to_owned()),
            )
            .unwrap();
            let fragments = &projection.replay_sources[0].fragments;
            for id in ["guide", "setup", "section_1"] {
                assert_eq!(
                    fragments.iter().any(|part| part == id),
                    show && uri.is_none()
                );
            }
        }
    }

    fn hit(excerpt: &str, uri: Option<&str>) -> KnowledgeHit {
        KnowledgeHit {
            citation: KnowledgeCitation {
                reference: KnowledgeReference {
                    backend_id: KnowledgeBackendId::new("docs").unwrap(),
                    source_id: KnowledgeSourceId::new("guide").unwrap(),
                    document_id: KnowledgeDocumentId::new("setup").unwrap(),
                    chunk_id: None,
                    uri: uri.map(|value| KnowledgeUri::new(value).unwrap()),
                    content_digest: None,
                },
                title: KnowledgeTitle::new("Guide").unwrap(),
            },
            excerpt: KnowledgeExcerpt::new(excerpt).unwrap(),
            relevance: KnowledgeRelevance::new(1, Some(900)).unwrap(),
            freshness: KnowledgeFreshness {
                updated_at: Some(OffsetDateTime::UNIX_EPOCH),
            },
            metadata: KnowledgeMetadata::empty(),
        }
    }

    #[test]
    fn projection_quotes_text_and_preserves_uri_citation() {
        let projection = project_guarded_knowledge_hits(
            &[hit(
                "external evidence",
                Some("knowledge://docs/guide/setup"),
            )],
            4096,
        );
        assert!(projection.rendered.contains("  > external evidence"));
        assert!(projection
            .rendered
            .contains("[source: knowledge://docs/guide/setup]"));
        assert_eq!(projection.citation_count, 1);
    }

    #[test]
    fn projection_uses_identity_fallback_and_utf8_safe_truncation() {
        let projection = project_guarded_knowledge_hits(&[hit("知识知识知识知识", None)], 92);
        assert!(projection
            .rendered
            .contains("[source: knowledge://docs/guide/setup]"));
        assert!(projection
            .rendered
            .is_char_boundary(projection.rendered.len()));
        assert!(projection.truncated);
    }

    #[test]
    fn projection_omits_whole_hit_when_citation_cannot_fit() {
        let projection = project_guarded_knowledge_hits(&[hit("evidence", None)], 24);
        assert!(projection.rendered.is_empty());
        assert_eq!(projection.selected_hit_count, 0);
        assert!(projection.truncated);
    }
}

#![allow(dead_code)]
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
pub const INSTANCE: &str = "11111111-1111-4111-8111-111111111111";
pub const COLLECTION: &str = "22222222-2222-4222-8222-222222222222";
pub const DOCUMENT: &str = "33333333-3333-4333-8333-333333333333";
pub const REVISION: &str = "44444444-4444-4444-8444-444444444444";
pub const CHUNK_SET: &str = "55555555-5555-4555-8555-555555555555";
pub const CHUNK: &str = "66666666-6666-4666-8666-666666666666";
pub const TEXT: &str = "质保维修 ZK-2048\n有效期两年。";
pub fn locator() -> Value {
    json!({"start_char":0,"end_char":TEXT.chars().count(),"start_line":1,"end_line":2,"page_start":null,"page_end":null})
}
pub fn citation() -> Value {
    json!({"reference":format!("fixture-native.{}", "x".repeat(1024)),"key_id":"fixture-key","schema_version":1,"instance_id":INSTANCE,"collection_id":COLLECTION,"document_id":DOCUMENT,"revision_id":REVISION,"chunk_id":CHUNK,"text_hash":format!("{:x}",Sha256::digest(TEXT.as_bytes())),"locator":locator(),"version_uri":format!("zenkb://{INSTANCE}/documents/{DOCUMENT}/revisions/{REVISION}#chunk={CHUNK}")})
}
pub fn search_fixture() -> Value {
    let c = citation();
    json!({"request_id":"fixture-search","index_generation":CHUNK_SET,"status":"ok","duration_ms":1.0,"warnings":[],"truncated":false,"hits":[{"collection_id":COLLECTION,"document_id":DOCUMENT,"revision_id":REVISION,"chunk_set_id":CHUNK_SET,"chunk_id":CHUNK,"title":"质保说明","text":TEXT,"text_hash":c["text_hash"],"locator":locator(),"citation":c,"rank":1,"ranking_method":"rrf","semantic_score":0.8,"lexical_score":0.5,"fusion_score":0.03,"truncated":false}]})
}
pub fn resolve_fixture() -> Value {
    let c = citation();
    json!({"request_id":"fixture-resolve","collection_id":COLLECTION,"document_id":DOCUMENT,"revision_id":REVISION,"chunk_set_id":CHUNK_SET,"chunk_id":CHUNK,"text":TEXT,"text_hash":c["text_hash"],"locator":locator(),"citation":c,"neighbors":[],"superseded":false,"current_revision_id":REVISION,"truncated":false})
}
pub fn capabilities_fixture() -> Value {
    let ready = json!({"implemented":true,"ready":true,"reason":null});
    json!({"request_id":"fixture-capabilities","service_name":"ZenKB","service_version":"0.1.0.dev0","contract_version":"1.0","instance_id":INSTANCE,"features":{"search":ready,"citations":ready,"collections":ready,"client_authentication":ready},"limits":{"query_bytes":4096,"max_top_k":30,"search_text_bytes":262144,"search_response_bytes":524288,"max_fetch_bytes":65536,"max_deadline_ms":30000},"index_generation":CHUNK_SET,"embedding_profile_id":REVISION,"readiness":{"retrieval":ready,"management":ready},"diagnostics":{}})
}

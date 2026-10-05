use anyhow::{anyhow, ensure, Result};
use serde_json::Value;
use std::collections::BTreeSet;
#[derive(Default)]
pub(crate) struct CatalogPageBudget {
    pages: usize,
    items: usize,
    bytes: usize,
    cursors: BTreeSet<String>,
}
impl CatalogPageBudget {
    pub fn observe(&mut self, result: &Value, items: usize) -> Result<Option<String>> {
        self.pages += 1;
        self.items = self
            .items
            .checked_add(items)
            .ok_or_else(|| anyhow!("mcp.catalog.limit_exceeded"))?;
        self.bytes = self
            .bytes
            .checked_add(serde_json::to_vec(result)?.len())
            .ok_or_else(|| anyhow!("mcp.catalog.limit_exceeded"))?;
        ensure!(
            self.pages <= 100 && self.items <= 10_000 && self.bytes <= 8 * 1024 * 1024,
            "mcp.catalog.limit_exceeded"
        );
        let cursor = match result.get("nextCursor") {
            None | Some(Value::Null) => None,
            Some(Value::String(value)) if !value.is_empty() => Some(value.clone()),
            _ => return Err(anyhow!("mcp.operator.transport.protocol_invalid")),
        };
        if let Some(cursor) = &cursor {
            ensure!(
                self.cursors.insert(cursor.clone()),
                "mcp.catalog.cursor_repeated"
            );
            ensure!(self.pages < 100, "mcp.catalog.limit_exceeded");
        }
        Ok(cursor)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounds_pages_items_bytes_and_repeated_cursors() {
        let mut pages = CatalogPageBudget::default();
        assert!(pages
            .observe(&serde_json::json!({"nextCursor":"a"}), 1)
            .unwrap()
            .is_some());
        assert!(pages
            .observe(&serde_json::json!({"nextCursor":"a"}), 1)
            .is_err());
        assert!(CatalogPageBudget::default()
            .observe(&serde_json::json!({}), 10_001)
            .is_err());
        assert!(CatalogPageBudget::default()
            .observe(&serde_json::json!({"large":"x".repeat(8*1024*1024)}), 0)
            .is_err());
        let mut pages = CatalogPageBudget::default();
        for index in 0..99 {
            pages
                .observe(&serde_json::json!({"nextCursor":index.to_string()}), 0)
                .unwrap();
        }
        assert!(pages
            .observe(&serde_json::json!({"nextCursor":"last"}), 0)
            .is_err());
    }
}

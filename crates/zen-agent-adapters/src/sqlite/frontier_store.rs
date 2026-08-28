use anyhow::Result;
use zen_agent_domain::{CompactionCheckpointRecord, SessionContextProjectionId};

use super::context_projection_store::map_compaction_checkpoint_row;
use super::SqliteRuntimeStateStore;

impl SqliteRuntimeStateStore {
    pub(crate) async fn load_frontier_checkpoint_by_projection_id(
        &self,
        projection_id: &SessionContextProjectionId,
    ) -> Result<Option<CompactionCheckpointRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT checkpoint_id, session_id, layer, trigger_reason,
                   source_sequence_start, source_sequence_end,
                   input_bytes, output_bytes, input_units, output_units,
                   retention_policy, dropped_policy, source_projection_id,
                   retry_attempt_id, created_at
            FROM compaction_checkpoints
            WHERE source_projection_id = ?1
              AND layer = 'prompt_replay'
              AND trigger_reason = 'deterministic_frontier_v1'
            LIMIT 2
            "#,
        )
        .bind(projection_id.0.to_string())
        .fetch_all(&self.pool)
        .await?;
        match rows.len() {
            0 => Ok(None),
            1 => Ok(Some(map_compaction_checkpoint_row(
                rows.into_iter().next().expect("one checkpoint row"),
            )?)),
            _ => anyhow::bail!("multiple deterministic frontier checkpoints for projection"),
        }
    }
}

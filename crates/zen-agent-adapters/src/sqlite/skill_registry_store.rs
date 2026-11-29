use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    SkillCandidateId, SkillContextBlock, SkillFilesystemProvenance, SkillFilesystemProvenanceKind,
    SkillRegistryEntry, SkillRegistryEntryId, SkillRegistryEntryState, SkillVersion,
    SkillVersionEffectiveness, SkillVersionId, SkillVersionRolloutState,
};
use zen_agent_ports::SkillRegistryStorePort;

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl SkillRegistryStorePort for SqliteRuntimeStateStore {
    async fn upsert_skill_registry_entry(
        &self,
        entry: SkillRegistryEntry,
    ) -> Result<SkillRegistryEntry> {
        entry.validate()?;

        sqlx::query(
            r#"
            INSERT INTO skill_registry_entries (
                skill_registry_entry_id,
                stable_name,
                display_name,
                description,
                state,
                active_version_id,
                source_candidate_id,
                created_at,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            ON CONFLICT(stable_name) DO UPDATE SET
                display_name = excluded.display_name,
                description = excluded.description,
                state = excluded.state,
                active_version_id = excluded.active_version_id,
                source_candidate_id = excluded.source_candidate_id,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(entry.skill_registry_entry_id.0.to_string())
        .bind(entry.stable_name.clone())
        .bind(entry.display_name.clone())
        .bind(entry.description.clone())
        .bind(entry.state.as_str())
        .bind(entry.active_version_id.as_ref().map(|id| id.0.to_string()))
        .bind(
            entry
                .source_candidate_id
                .as_ref()
                .map(|id| id.0.to_string()),
        )
        .bind(format_timestamp(entry.created_at)?)
        .bind(format_timestamp(entry.updated_at)?)
        .execute(&self.pool)
        .await?;

        self.get_skill_registry_entry_by_stable_name(&entry.stable_name)
            .await?
            .ok_or_else(|| anyhow!("skill registry entry missing after upsert"))
    }

    async fn create_skill_version(&self, version: SkillVersion) -> Result<SkillVersion> {
        version.validate()?;
        let filesystem_provenance = version.filesystem_provenance.as_ref();
        let filesystem_package_path = filesystem_provenance.and_then(|provenance| {
            provenance
                .source_package_path
                .as_ref()
                .or(provenance.exported_package_path.as_ref())
        });

        sqlx::query(
            r#"
            INSERT INTO skill_versions (
                skill_version_id,
                skill_registry_entry_id,
                version,
                source_candidate_id,
                content_hash,
                context_blocks_json,
                rollout_state,
                rollback_target_version_id,
                operator_note,
                filesystem_provenance_kind,
                filesystem_package_name,
                filesystem_package_version,
                filesystem_package_path,
                filesystem_operator_note,
                filesystem_recorded_at,
                usage_count,
                successful_usage_count,
                failed_usage_count,
                operator_correction_count,
                latest_outcome,
                created_at,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22)
            "#,
        )
        .bind(version.skill_version_id.0.to_string())
        .bind(version.skill_registry_entry_id.0.to_string())
        .bind(i64::from(version.version))
        .bind(
            version
                .source_candidate_id
                .as_ref()
                .map(|id| id.0.to_string()),
        )
        .bind(version.content_hash.clone())
        .bind(serde_json::to_string(&version.context_blocks)?)
        .bind(version.rollout_state.as_str())
        .bind(
            version
                .rollback_target_version_id
                .as_ref()
                .map(|id| id.0.to_string()),
        )
        .bind(version.operator_note.clone())
        .bind(filesystem_provenance.map(|provenance| provenance.kind.as_str()))
        .bind(filesystem_provenance.map(|provenance| provenance.package_name.clone()))
        .bind(filesystem_provenance.map(|provenance| provenance.package_version.clone()))
        .bind(filesystem_package_path.cloned())
        .bind(filesystem_provenance.map(|provenance| provenance.operator_note.clone()))
        .bind(
            filesystem_provenance
                .map(|provenance| format_timestamp(provenance.recorded_at))
                .transpose()?,
        )
        .bind(version.effectiveness.usage_count as i64)
        .bind(version.effectiveness.successful_usage_count as i64)
        .bind(version.effectiveness.failed_usage_count as i64)
        .bind(version.effectiveness.operator_correction_count as i64)
        .bind(version.effectiveness.latest_outcome.clone())
        .bind(format_timestamp(version.created_at)?)
        .bind(format_timestamp(version.updated_at)?)
        .execute(&self.pool)
        .await?;

        self.get_skill_version(&version.skill_version_id)
            .await?
            .ok_or_else(|| anyhow!("skill version missing after insert"))
    }

    async fn get_skill_registry_entry(
        &self,
        id: &SkillRegistryEntryId,
    ) -> Result<Option<SkillRegistryEntry>> {
        let row = sqlx::query(
            r#"
            SELECT skill_registry_entry_id, stable_name, display_name, description, state,
                   active_version_id, source_candidate_id, created_at, updated_at
            FROM skill_registry_entries
            WHERE skill_registry_entry_id = ?1
            "#,
        )
        .bind(id.0.to_string())
        .fetch_optional(&self.read_pool)
        .await?;

        row.map(map_skill_registry_entry_row).transpose()
    }

    async fn get_skill_registry_entry_by_stable_name(
        &self,
        stable_name: &str,
    ) -> Result<Option<SkillRegistryEntry>> {
        let row = sqlx::query(
            r#"
            SELECT skill_registry_entry_id, stable_name, display_name, description, state,
                   active_version_id, source_candidate_id, created_at, updated_at
            FROM skill_registry_entries
            WHERE stable_name = ?1
            "#,
        )
        .bind(stable_name)
        .fetch_optional(&self.read_pool)
        .await?;

        row.map(map_skill_registry_entry_row).transpose()
    }

    async fn get_skill_version(&self, id: &SkillVersionId) -> Result<Option<SkillVersion>> {
        let row = sqlx::query(
            r#"
            SELECT skill_version_id, skill_registry_entry_id, version, source_candidate_id,
                   content_hash, context_blocks_json, rollout_state, rollback_target_version_id,
                   operator_note, filesystem_provenance_kind, filesystem_package_name,
                   filesystem_package_version, filesystem_package_path, filesystem_operator_note,
                   filesystem_recorded_at, usage_count, successful_usage_count, failed_usage_count,
                   operator_correction_count, latest_outcome, created_at, updated_at
            FROM skill_versions
            WHERE skill_version_id = ?1
            "#,
        )
        .bind(id.0.to_string())
        .fetch_optional(&self.read_pool)
        .await?;

        row.map(map_skill_version_row).transpose()
    }

    async fn list_skill_registry_entries(
        &self,
        state: Option<SkillRegistryEntryState>,
        limit: usize,
    ) -> Result<Vec<SkillRegistryEntry>> {
        let bounded_limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let rows = if let Some(state) = state {
            sqlx::query(
                r#"
                SELECT skill_registry_entry_id, stable_name, display_name, description, state,
                       active_version_id, source_candidate_id, created_at, updated_at
                FROM skill_registry_entries
                WHERE state = ?1
                ORDER BY updated_at DESC, skill_registry_entry_id DESC
                LIMIT ?2
                "#,
            )
            .bind(state.as_str())
            .bind(bounded_limit)
            .fetch_all(&self.read_pool)
            .await?
        } else {
            sqlx::query(
                r#"
                SELECT skill_registry_entry_id, stable_name, display_name, description, state,
                       active_version_id, source_candidate_id, created_at, updated_at
                FROM skill_registry_entries
                ORDER BY updated_at DESC, skill_registry_entry_id DESC
                LIMIT ?1
                "#,
            )
            .bind(bounded_limit)
            .fetch_all(&self.read_pool)
            .await?
        };

        rows.into_iter().map(map_skill_registry_entry_row).collect()
    }

    async fn list_skill_versions(
        &self,
        entry_id: &SkillRegistryEntryId,
    ) -> Result<Vec<SkillVersion>> {
        let rows = sqlx::query(
            r#"
            SELECT skill_version_id, skill_registry_entry_id, version, source_candidate_id,
                   content_hash, context_blocks_json, rollout_state, rollback_target_version_id,
                   operator_note, filesystem_provenance_kind, filesystem_package_name,
                   filesystem_package_version, filesystem_package_path, filesystem_operator_note,
                   filesystem_recorded_at, usage_count, successful_usage_count, failed_usage_count,
                   operator_correction_count, latest_outcome, created_at, updated_at
            FROM skill_versions
            WHERE skill_registry_entry_id = ?1
            ORDER BY version ASC, created_at ASC, skill_version_id ASC
            "#,
        )
        .bind(entry_id.0.to_string())
        .fetch_all(&self.read_pool)
        .await?;

        rows.into_iter().map(map_skill_version_row).collect()
    }

    async fn list_active_skill_versions(&self) -> Result<Vec<SkillVersion>> {
        let rows = sqlx::query(
            r#"
            SELECT v.skill_version_id, v.skill_registry_entry_id, v.version, v.source_candidate_id,
                   v.content_hash, v.context_blocks_json, v.rollout_state, v.rollback_target_version_id,
                   v.operator_note, v.filesystem_provenance_kind, v.filesystem_package_name,
                   v.filesystem_package_version, v.filesystem_package_path, v.filesystem_operator_note,
                   v.filesystem_recorded_at, v.usage_count, v.successful_usage_count, v.failed_usage_count,
                   v.operator_correction_count, v.latest_outcome, v.created_at, v.updated_at
            FROM skill_versions v
            INNER JOIN skill_registry_entries e
                ON e.skill_registry_entry_id = v.skill_registry_entry_id
            WHERE e.state = 'ACTIVE' AND v.rollout_state = 'ACTIVE'
            ORDER BY e.updated_at DESC, v.version DESC, v.skill_version_id DESC
            "#,
        )
        .fetch_all(&self.read_pool)
        .await?;

        rows.into_iter().map(map_skill_version_row).collect()
    }

    async fn set_active_skill_version(
        &self,
        entry_id: &SkillRegistryEntryId,
        version_id: &SkillVersionId,
    ) -> Result<Option<SkillVersion>> {
        let Some(version) = self.get_skill_version(version_id).await? else {
            return Ok(None);
        };
        if &version.skill_registry_entry_id != entry_id {
            return Err(anyhow!("skill version does not belong to registry entry"));
        }

        let now = OffsetDateTime::now_utc();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;

        sqlx::query(
            r#"
            UPDATE skill_versions
            SET rollout_state = 'INACTIVE',
                updated_at = ?2
            WHERE skill_registry_entry_id = ?1
              AND skill_version_id <> ?3
              AND rollout_state = 'ACTIVE'
            "#,
        )
        .bind(entry_id.0.to_string())
        .bind(format_timestamp(now)?)
        .bind(version_id.0.to_string())
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            r#"
            UPDATE skill_versions
            SET rollout_state = 'ACTIVE',
                rollback_target_version_id = NULL,
                updated_at = ?2
            WHERE skill_version_id = ?1
            "#,
        )
        .bind(version_id.0.to_string())
        .bind(format_timestamp(now)?)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            r#"
            UPDATE skill_registry_entries
            SET active_version_id = ?2,
                updated_at = ?3
            WHERE skill_registry_entry_id = ?1
            "#,
        )
        .bind(entry_id.0.to_string())
        .bind(version_id.0.to_string())
        .bind(format_timestamp(now)?)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        self.get_skill_version(version_id).await
    }

    async fn set_skill_registry_entry_state(
        &self,
        entry_id: &SkillRegistryEntryId,
        state: SkillRegistryEntryState,
    ) -> Result<Option<SkillRegistryEntry>> {
        let now = OffsetDateTime::now_utc();
        sqlx::query(
            r#"
            UPDATE skill_registry_entries
            SET state = ?2,
                updated_at = ?3
            WHERE skill_registry_entry_id = ?1
            "#,
        )
        .bind(entry_id.0.to_string())
        .bind(state.as_str())
        .bind(format_timestamp(now)?)
        .execute(&self.pool)
        .await?;

        self.get_skill_registry_entry(entry_id).await
    }

    async fn mark_skill_version_rolled_back(
        &self,
        from_version_id: &SkillVersionId,
        to_version_id: &SkillVersionId,
    ) -> Result<Option<SkillVersion>> {
        let Some(from_version) = self.get_skill_version(from_version_id).await? else {
            return Ok(None);
        };
        let Some(to_version) = self.get_skill_version(to_version_id).await? else {
            return Err(anyhow!("rollback target skill version not found"));
        };
        if from_version.skill_registry_entry_id != to_version.skill_registry_entry_id {
            return Err(anyhow!(
                "rollback target version must belong to same registry entry"
            ));
        }

        let now = OffsetDateTime::now_utc();
        sqlx::query(
            r#"
            UPDATE skill_versions
            SET rollout_state = 'ROLLED_BACK',
                rollback_target_version_id = ?2,
                updated_at = ?3
            WHERE skill_version_id = ?1
            "#,
        )
        .bind(from_version_id.0.to_string())
        .bind(to_version_id.0.to_string())
        .bind(format_timestamp(now)?)
        .execute(&self.pool)
        .await?;

        self.get_skill_version(from_version_id).await
    }

    async fn update_skill_version_effectiveness(
        &self,
        version: SkillVersion,
    ) -> Result<SkillVersion> {
        version.validate()?;

        sqlx::query(
            r#"
            UPDATE skill_versions
            SET usage_count = ?2,
                successful_usage_count = ?3,
                failed_usage_count = ?4,
                operator_correction_count = ?5,
                latest_outcome = ?6,
                updated_at = ?7
            WHERE skill_version_id = ?1
            "#,
        )
        .bind(version.skill_version_id.0.to_string())
        .bind(version.effectiveness.usage_count as i64)
        .bind(version.effectiveness.successful_usage_count as i64)
        .bind(version.effectiveness.failed_usage_count as i64)
        .bind(version.effectiveness.operator_correction_count as i64)
        .bind(version.effectiveness.latest_outcome.clone())
        .bind(format_timestamp(version.updated_at)?)
        .execute(&self.pool)
        .await?;

        self.get_skill_version(&version.skill_version_id)
            .await?
            .ok_or_else(|| anyhow!("skill version missing after metrics update"))
    }
}

fn map_skill_registry_entry_row(row: sqlx::sqlite::SqliteRow) -> Result<SkillRegistryEntry> {
    Ok(SkillRegistryEntry {
        skill_registry_entry_id: SkillRegistryEntryId(Uuid::parse_str(
            row.get::<&str, _>("skill_registry_entry_id"),
        )?),
        stable_name: row.get("stable_name"),
        display_name: row.get("display_name"),
        description: row.get("description"),
        state: parse_skill_registry_entry_state(row.get::<&str, _>("state"))?,
        active_version_id: row
            .get::<Option<String>, _>("active_version_id")
            .map(|value| Uuid::parse_str(&value).map(SkillVersionId))
            .transpose()?,
        source_candidate_id: row
            .get::<Option<String>, _>("source_candidate_id")
            .map(|value| Uuid::parse_str(&value).map(SkillCandidateId))
            .transpose()?,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn map_skill_version_row(row: sqlx::sqlite::SqliteRow) -> Result<SkillVersion> {
    let content_hash: String = row.get("content_hash");
    let filesystem_provenance = map_skill_filesystem_provenance(&row, content_hash.clone())?;
    Ok(SkillVersion {
        skill_version_id: SkillVersionId(Uuid::parse_str(row.get::<&str, _>("skill_version_id"))?),
        skill_registry_entry_id: SkillRegistryEntryId(Uuid::parse_str(
            row.get::<&str, _>("skill_registry_entry_id"),
        )?),
        version: row.get::<i64, _>("version") as u32,
        source_candidate_id: row
            .get::<Option<String>, _>("source_candidate_id")
            .map(|value| Uuid::parse_str(&value).map(SkillCandidateId))
            .transpose()?,
        content_hash,
        context_blocks: serde_json::from_str::<Vec<SkillContextBlock>>(
            row.get::<&str, _>("context_blocks_json"),
        )?,
        rollout_state: parse_skill_version_rollout_state(row.get::<&str, _>("rollout_state"))?,
        rollback_target_version_id: row
            .get::<Option<String>, _>("rollback_target_version_id")
            .map(|value| Uuid::parse_str(&value).map(SkillVersionId))
            .transpose()?,
        operator_note: row.get("operator_note"),
        filesystem_provenance,
        effectiveness: SkillVersionEffectiveness {
            usage_count: row.get::<i64, _>("usage_count") as u64,
            successful_usage_count: row.get::<i64, _>("successful_usage_count") as u64,
            failed_usage_count: row.get::<i64, _>("failed_usage_count") as u64,
            operator_correction_count: row.get::<i64, _>("operator_correction_count") as u64,
            latest_outcome: row.get("latest_outcome"),
        },
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn map_skill_filesystem_provenance(
    row: &sqlx::sqlite::SqliteRow,
    content_hash: String,
) -> Result<Option<SkillFilesystemProvenance>> {
    let Some(kind) = row.get::<Option<String>, _>("filesystem_provenance_kind") else {
        return Ok(None);
    };
    let kind = parse_skill_filesystem_provenance_kind(&kind)?;
    let package_path: Option<String> = row.get("filesystem_package_path");
    let (source_package_path, exported_package_path) = match kind {
        SkillFilesystemProvenanceKind::ImportedPackage => (package_path, None),
        SkillFilesystemProvenanceKind::ExportedPackage => (None, package_path),
    };
    let recorded_at = row
        .get::<Option<String>, _>("filesystem_recorded_at")
        .ok_or_else(|| anyhow!("filesystem_recorded_at missing for skill provenance"))
        .and_then(|value| parse_timestamp(&value))?;

    Ok(Some(SkillFilesystemProvenance {
        kind,
        package_name: row
            .get::<Option<String>, _>("filesystem_package_name")
            .unwrap_or_default(),
        package_version: row
            .get::<Option<String>, _>("filesystem_package_version")
            .unwrap_or_default(),
        source_package_path,
        exported_package_path,
        content_hash,
        operator_note: row
            .get::<Option<String>, _>("filesystem_operator_note")
            .unwrap_or_default(),
        recorded_at,
    }))
}

fn parse_skill_registry_entry_state(value: &str) -> Result<SkillRegistryEntryState> {
    match value {
        "ACTIVE" => Ok(SkillRegistryEntryState::Active),
        "DISABLED" => Ok(SkillRegistryEntryState::Disabled),
        "RETIRED" => Ok(SkillRegistryEntryState::Retired),
        _ => Err(anyhow!("unknown skill registry entry state: {value}")),
    }
}

fn parse_skill_filesystem_provenance_kind(value: &str) -> Result<SkillFilesystemProvenanceKind> {
    match value {
        "IMPORTED_PACKAGE" => Ok(SkillFilesystemProvenanceKind::ImportedPackage),
        "EXPORTED_PACKAGE" => Ok(SkillFilesystemProvenanceKind::ExportedPackage),
        _ => Err(anyhow!("unknown filesystem_provenance_kind: {value}")),
    }
}

fn parse_skill_version_rollout_state(value: &str) -> Result<SkillVersionRolloutState> {
    match value {
        "INACTIVE" => Ok(SkillVersionRolloutState::Inactive),
        "ACTIVE" => Ok(SkillVersionRolloutState::Active),
        "ROLLED_BACK" => Ok(SkillVersionRolloutState::RolledBack),
        _ => Err(anyhow!("unknown skill version rollout state: {value}")),
    }
}

use std::{collections::HashMap, path::PathBuf, sync::Arc};

use tokio::sync::RwLock;

use crate::error::{BridgeError, BridgeErrorKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionHealth {
    Ready,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionHealth {
    Healthy,
    Quarantined,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpSessionState {
    pub acp_session_id: String,
    pub zen_session_id: String,
    pub authorization_root: PathBuf,
    pub working_directory: PathBuf,
    pub cursor: u64,
    pub health: SessionHealth,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrphanedZenSession {
    pub zen_session_id: String,
    pub reason_code: &'static str,
}

#[derive(Debug)]
struct RegistryState {
    by_acp: HashMap<String, AcpSessionState>,
    acp_by_zen: HashMap<String, String>,
    health: ConnectionHealth,
    orphan: Option<OrphanedZenSession>,
}

#[derive(Debug, Clone)]
pub struct AcpSessionRegistry {
    max_sessions: usize,
    state: Arc<RwLock<RegistryState>>,
}

impl AcpSessionRegistry {
    pub fn new(max_sessions: usize) -> Self {
        Self {
            max_sessions,
            state: Arc::new(RwLock::new(RegistryState {
                by_acp: HashMap::new(),
                acp_by_zen: HashMap::new(),
                health: ConnectionHealth::Healthy,
                orphan: None,
            })),
        }
    }

    pub async fn ensure_accepting(&self) -> Result<(), BridgeError> {
        let state = self.state.read().await;
        if state.health == ConnectionHealth::Quarantined {
            return Err(BridgeError::new(
                BridgeErrorKind::Quarantined,
                "acp.connection.quarantined",
            ));
        }
        if state.by_acp.len() >= self.max_sessions {
            return Err(BridgeError::new(
                BridgeErrorKind::SessionCapacity,
                "acp.session.capacity",
            ));
        }
        Ok(())
    }

    pub async fn insert(&self, session: AcpSessionState) -> Result<(), BridgeError> {
        let mut state = self.state.write().await;
        if state.health == ConnectionHealth::Quarantined {
            return Err(BridgeError::new(
                BridgeErrorKind::Quarantined,
                "acp.connection.quarantined",
            ));
        }
        if state.by_acp.len() >= self.max_sessions {
            return Err(BridgeError::new(
                BridgeErrorKind::SessionCapacity,
                "acp.session.capacity",
            ));
        }
        if state.by_acp.contains_key(&session.acp_session_id)
            || state.acp_by_zen.contains_key(&session.zen_session_id)
        {
            return Err(BridgeError::new(
                BridgeErrorKind::SessionConflict,
                "acp.session.mapping_conflict",
            ));
        }

        state.acp_by_zen.insert(
            session.zen_session_id.clone(),
            session.acp_session_id.clone(),
        );
        state.by_acp.insert(session.acp_session_id.clone(), session);
        Ok(())
    }

    pub async fn get_by_acp(&self, acp_session_id: &str) -> Option<AcpSessionState> {
        self.state.read().await.by_acp.get(acp_session_id).cloned()
    }

    pub async fn get_acp_id_by_zen(&self, zen_session_id: &str) -> Option<String> {
        self.state
            .read()
            .await
            .acp_by_zen
            .get(zen_session_id)
            .cloned()
    }

    pub async fn len(&self) -> usize {
        self.state.read().await.by_acp.len()
    }

    pub async fn is_empty(&self) -> bool {
        self.state.read().await.by_acp.is_empty()
    }

    pub async fn connection_health(&self) -> ConnectionHealth {
        self.state.read().await.health
    }

    pub async fn orphan(&self) -> Option<OrphanedZenSession> {
        self.state.read().await.orphan.clone()
    }

    pub async fn record_orphan_and_quarantine(
        &self,
        zen_session_id: impl Into<String>,
        reason_code: &'static str,
    ) {
        let mut state = self.state.write().await;
        state.health = ConnectionHealth::Quarantined;
        state.orphan = Some(OrphanedZenSession {
            zen_session_id: zen_session_id.into(),
            reason_code,
        });
    }
}

use std::marker::PhantomData;

use anyhow::Result;

use crate::{
    app::services::autonomy::AutonomyService,
    autonomy::{
        api::{AutonomyDecisionRequest, GrantDelegationScopeRequest},
        snapshot::{
            AutonomyAuditEventSnapshot, AutonomyDecisionSnapshot, AutonomyLevelSnapshot,
            DelegationScopeSnapshot,
        },
    },
};

#[derive(Clone, Copy)]
pub struct AutonomyAppService<
    'a,
    S,
    E,
    T,
    TE,
    TC,
    AR,
    BJ,
    N,
    P,
    R,
    X,
    M,
    Y,
    Z,
    Q,
    K,
    H,
    I,
    J,
    L,
    G,
    U,
> {
    service: &'a AutonomyService,
    _marker: PhantomData<(
        S,
        E,
        T,
        TE,
        TC,
        AR,
        BJ,
        N,
        P,
        R,
        X,
        M,
        Y,
        Z,
        Q,
        K,
        H,
        I,
        J,
        L,
        G,
        U,
    )>,
}

impl<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    AutonomyAppService<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
{
    pub(crate) fn new(service: &'a AutonomyService) -> Self {
        Self {
            service,
            _marker: PhantomData,
        }
    }

    pub async fn set_workspace_autonomy_level(
        &self,
        workspace_id: &str,
        level: &str,
    ) -> Result<AutonomyLevelSnapshot> {
        self.service
            .set_workspace_autonomy_level(workspace_id, level)
            .await
    }

    pub async fn get_workspace_autonomy_level(
        &self,
        workspace_id: &str,
    ) -> Result<AutonomyLevelSnapshot> {
        self.service
            .get_workspace_autonomy_level(workspace_id)
            .await
    }

    pub async fn grant_delegation_scope(
        &self,
        request: GrantDelegationScopeRequest,
    ) -> Result<DelegationScopeSnapshot> {
        self.service.grant_delegation_scope(request).await
    }

    pub async fn revoke_delegation_scope(
        &self,
        delegation_scope_id: &str,
        revoke_reason: String,
    ) -> Result<Option<DelegationScopeSnapshot>> {
        self.service
            .revoke_delegation_scope(delegation_scope_id, revoke_reason)
            .await
    }

    pub async fn list_delegation_scopes(
        &self,
        workspace_id: &str,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<DelegationScopeSnapshot>> {
        self.service
            .list_delegation_scopes(workspace_id, state, limit)
            .await
    }

    pub async fn decide_autonomy(
        &self,
        request: AutonomyDecisionRequest,
    ) -> Result<AutonomyDecisionSnapshot> {
        self.service.decide_autonomy(request).await
    }

    pub async fn list_autonomy_audit_events(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<Vec<AutonomyAuditEventSnapshot>> {
        self.service
            .list_autonomy_audit_events(workspace_id, limit)
            .await
    }
}

#[allow(unused_imports)]
use super::*;
use zen_agent_ports::ChannelStorePort;

impl ControlPlaneGrpc {
    fn require_channel_bridge<T>(&self, request: &tonic::Request<T>) -> Result<(), tonic::Status> {
        let reference = self
            .channel_bridge_secret_ref
            .as_deref()
            .ok_or_else(|| tonic::Status::unauthenticated("channel bridge credential required"))?;
        let secret = crate::config::resolve_feishu_secret(reference)
            .map_err(|_| tonic::Status::unauthenticated("channel bridge credential unavailable"))?;
        crate::feishu_callback_bridge::authorize_channel_bridge(request.metadata(), &secret)
    }

    async fn require_bridge_adapter(
        &self,
        adapter: &str,
        feishu: bool,
    ) -> Result<(), tonic::Status> {
        if adapter.starts_with("gateway.") || adapter.trim() != adapter {
            return Err(tonic::Status::permission_denied(
                "channel.bridge.adapter_not_permitted",
            ));
        }
        let channel = self
            .provider_profiles
            .get_channel_by_adapter_id(adapter)
            .await
            .map_err(|_| tonic::Status::unavailable("channel bridge configuration unavailable"))?
            .ok_or_else(|| {
                tonic::Status::permission_denied("channel.bridge.adapter_not_permitted")
            })?;
        if feishu && channel.kind != zen_agent_domain::ChannelKind::Feishu {
            return Err(tonic::Status::permission_denied(
                "channel.bridge.adapter_not_permitted",
            ));
        }
        Ok(())
    }

    fn require_verified_team_channel(&self) -> Result<(), tonic::Status> {
        // A bridge credential proves transport, not the payload's external user.
        // Team identity resolution stays behind the verified provider callback.
        if self.team_ingress.team_enforced() {
            return Err(tonic::Status::permission_denied(
                "team.channel.verified_callback_required",
            ));
        }
        Ok(())
    }
}

#[tonic::async_trait]
impl ChannelControl for ControlPlaneGrpc {
    async fn list_channels(
        &self,
        _request: tonic::Request<ListChannelsRequest>,
    ) -> Result<tonic::Response<ListChannelsReply>, tonic::Status> {
        let channels = self
            .app
            .channel()
            .ensure_builtin_channel_seeds()
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ListChannelsReply {
            channels: channels.into_iter().map(map_channel_snapshot).collect(),
        }))
    }

    async fn set_channel_enabled(
        &self,
        request: tonic::Request<SetChannelEnabledRequest>,
    ) -> Result<tonic::Response<SetChannelEnabledReply>, tonic::Status> {
        let actor = self.resource_actor(&request)?;
        if let Some(actor) = &actor {
            self.team_resources()
                .require_admin(actor)
                .await
                .map_err(team_resource_error)?;
        }
        self.app
            .channel()
            .ensure_builtin_channel_seeds()
            .await
            .map_err(map_app_service_error)?;
        let request = request.into_inner();
        let channel = if let Some(actor) = actor {
            self.app
                .channel()
                .set_channel_enabled_for_actor(&actor, &request.adapter_id, request.enabled)
                .await
        } else if request.enabled {
            self.app
                .channel()
                .enable_channel_by_adapter_id(&request.adapter_id)
                .await
        } else {
            self.app
                .channel()
                .disable_channel_by_adapter_id(&request.adapter_id)
                .await
        }
        .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(SetChannelEnabledReply {
            channel: Some(map_channel_snapshot(channel)),
        }))
    }

    async fn test_channel(
        &self,
        request: tonic::Request<TestChannelRequest>,
    ) -> Result<tonic::Response<TestChannelReply>, tonic::Status> {
        let adapter_id = request.into_inner().adapter_id;
        self.app
            .channel()
            .ensure_builtin_channel_seeds()
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(TestChannelReply {
            adapter_id,
            status: "CONTRACT_READY".to_owned(),
            details: "no-network channel adapter contract ready".to_owned(),
        }))
    }

    async fn test_channel_transport(
        &self,
        request: tonic::Request<TestChannelTransportRequest>,
    ) -> Result<tonic::Response<TestChannelTransportReply>, tonic::Status> {
        let adapter_id = request.into_inner().adapter_id;
        self.app
            .channel()
            .ensure_builtin_channel_seeds()
            .await
            .map_err(map_app_service_error)?;
        let snapshot = self
            .app
            .channel()
            .test_channel_transport(&adapter_id)
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(TestChannelTransportReply {
            adapter_id: snapshot.adapter_id,
            status: snapshot.status,
            details: snapshot.details,
            checked_at: snapshot.checked_at,
        }))
    }

    async fn submit_channel_ingress(
        &self,
        request: tonic::Request<SubmitChannelIngressRequest>,
    ) -> Result<tonic::Response<SubmitChannelIngressReply>, tonic::Status> {
        self.require_channel_bridge(&request)?;
        self.require_verified_team_channel()?;
        self.require_bridge_adapter(&request.get_ref().adapter_id, false)
            .await?;
        let request = request.into_inner();
        let result = self
            .app
            .channel()
            .submit_channel_ingress(ChannelIngressRequest {
                adapter_id: request.adapter_id,
                external_message_id: request.external_message_id,
                external_thread_id: request.external_thread_id,
                external_user_id: request.external_user_id,
                text: request.text,
                attachments_json: request.attachments_json,
                cursor: None,
                received_at: None,
                skill_names: request.skill_names,
            })
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(map_channel_ingress_reply(result)))
    }

    async fn submit_ingress(
        &self,
        request: tonic::Request<zen_agent_proto::control::SubmitIngressRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::SubmitIngressReply>, tonic::Status> {
        use zen_agent_proto::control::submit_ingress_reply;

        // Preserve the existing explicit local user/gateway path. A request
        // carrying any bridge header is always subject to bridge restrictions.
        let local_gateway = !self.team_ingress.team_enforced()
            && request.get_ref().ingress_kind == "gateway"
            && request
                .metadata()
                .get_all("x-zen-channel-bridge")
                .iter()
                .count()
                == 0;
        if !local_gateway {
            self.require_channel_bridge(&request)?;
            if request.get_ref().ingress_kind != "channel" {
                return Err(tonic::Status::permission_denied(
                    "channel.bridge.channel_only",
                ));
            }
            self.require_verified_team_channel()?;
            self.require_bridge_adapter(&request.get_ref().adapter_id, false)
                .await?;
        }
        let request = request.into_inner();
        let adapter_id = request.adapter_id.clone();
        let result = self
            .app
            .channel()
            .submit_ingress(zen_agent_app::SubmitIngressRequest {
                ingress_kind: request.ingress_kind,
                adapter_id: request.adapter_id,
                external_message_id: request.external_message_id,
                external_thread_id: request.external_thread_id,
                external_user_id: request.external_user_id,
                text: request.text,
                attachments_json: request.attachments_json,
                skill_names: request.skill_names,
            })
            .await
            .map_err(map_submit_ingress_error)?;

        let (ingress_kind, result) = match result {
            zen_agent_app::SubmitIngressResult::Gateway(result) => (
                "gateway",
                submit_ingress_reply::Result::GatewayResult(map_gateway_submit_reply(result)),
            ),
            zen_agent_app::SubmitIngressResult::Channel(result) => (
                "channel",
                submit_ingress_reply::Result::ChannelResult(map_channel_ingress_reply(result)),
            ),
        };
        Ok(tonic::Response::new(
            zen_agent_proto::control::SubmitIngressReply {
                ingress_kind: ingress_kind.to_owned(),
                adapter_id,
                result: Some(result),
            },
        ))
    }
    async fn submit_pairing_code(
        &self,
        request: tonic::Request<SubmitPairingCodeRequest>,
    ) -> Result<tonic::Response<SubmitPairingCodeReply>, tonic::Status> {
        let request = request.into_inner();
        let code = zen_agent_domain::ChannelPairingCode::parse(&request.code)
            .map_err(|error| tonic::Status::invalid_argument(error.to_string()))?;
        let action = match request.action.trim().to_ascii_uppercase().as_str() {
            "REJECT" => ChannelPairingAction::Reject,
            _ => ChannelPairingAction::Approve,
        };
        let snapshot = self
            .app
            .channel()
            .submit_channel_pairing(SubmitChannelPairingRequest {
                adapter_id: request.adapter_id,
                external_user_id: request.external_user_id,
                external_thread_id: request.external_thread_id,
                code,
                action,
            })
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(SubmitPairingCodeReply {
            snapshot: Some(map_channel_pairing_snapshot(snapshot)),
        }))
    }

    async fn list_channel_pairing_challenges(
        &self,
        request: tonic::Request<ListChannelPairingChallengesRequest>,
    ) -> Result<tonic::Response<ListChannelPairingChallengesReply>, tonic::Status> {
        let request = request.into_inner();
        let challenges = self
            .app
            .channel()
            .list_channel_pairing_challenges(
                (!request.adapter_id.is_empty()).then_some(request.adapter_id.as_str()),
                if request.limit == 0 {
                    20
                } else {
                    request.limit as usize
                },
            )
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ListChannelPairingChallengesReply {
            challenges: challenges
                .into_iter()
                .map(map_channel_pairing_snapshot)
                .collect(),
        }))
    }

    async fn get_channel_binding_status(
        &self,
        request: tonic::Request<GetChannelBindingStatusRequest>,
    ) -> Result<tonic::Response<GetChannelBindingStatusReply>, tonic::Status> {
        let request = request.into_inner();
        let identities = self
            .app
            .channel()
            .list_channel_identity_bindings(
                (!request.adapter_id.is_empty()).then_some(request.adapter_id.as_str()),
            )
            .await
            .map_err(map_app_service_error)?;
        let threads = self
            .app
            .channel()
            .list_channel_thread_bindings(
                (!request.adapter_id.is_empty()).then_some(request.adapter_id.as_str()),
            )
            .await
            .map_err(map_app_service_error)?;
        let decisions = self
            .app
            .channel()
            .list_channel_binding_decisions(
                (!request.adapter_id.is_empty()).then_some(request.adapter_id.as_str()),
                20,
            )
            .await
            .map_err(map_app_service_error)?;
        let identity = identities
            .into_iter()
            .find(|value| value.external_user_id == request.external_user_id);
        let thread = threads
            .into_iter()
            .find(|value| value.external_thread_id == request.external_thread_id);
        let decision = decisions.into_iter().find(|value| {
            value.external_user_id == request.external_user_id
                && value.external_thread_id == request.external_thread_id
        });
        Ok(tonic::Response::new(GetChannelBindingStatusReply {
            identity_binding: identity.map(map_channel_identity_binding_snapshot),
            thread_binding: thread.map(map_channel_thread_binding_snapshot),
            latest_decision: decision.map(map_channel_binding_decision_snapshot),
        }))
    }

    async fn inspect_channel_trace(
        &self,
        request: tonic::Request<InspectChannelTraceRequest>,
    ) -> Result<tonic::Response<InspectChannelTraceReply>, tonic::Status> {
        let id = request.into_inner().channel_trace_id;
        let snapshot = self
            .app
            .channel()
            .inspect_channel_trace(&id)
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(InspectChannelTraceReply {
            snapshot: Some(map_channel_trace_snapshot(snapshot)),
        }))
    }

    async fn list_channel_traces(
        &self,
        request: tonic::Request<ListChannelTracesRequest>,
    ) -> Result<tonic::Response<ListChannelTracesReply>, tonic::Status> {
        let limit = request.into_inner().limit;
        let traces = self
            .app
            .channel()
            .list_channel_traces(None, if limit == 0 { 20 } else { limit as usize })
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ListChannelTracesReply {
            traces: traces
                .into_iter()
                .map(map_channel_trace_list_item_snapshot)
                .collect(),
        }))
    }
    async fn forward_feishu_callback(
        &self,
        request: tonic::Request<ForwardFeishuCallbackRequest>,
    ) -> Result<tonic::Response<ForwardFeishuCallbackReply>, tonic::Status> {
        self.require_channel_bridge(&request)?;
        if self.team_ingress.team_enforced() && !self.team_channel_callback_configured {
            return Err(tonic::Status::permission_denied(
                "team.channel.not_configured",
            ));
        }
        self.require_bridge_adapter(&request.get_ref().adapter_id, true)
            .await?;
        let verifier =
            FeishuCallbackVerifier::new(zen_agent_adapters::EnvFeishuOutboundSecretResolver);
        let reply = crate::feishu_callback_bridge::forward_feishu_callback_with_verifier(
            &self.app,
            request.into_inner(),
            &verifier,
        )
        .await
        .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(reply))
    }

    async fn list_channel_bindings(
        &self,
        request: tonic::Request<ListChannelBindingsRequest>,
    ) -> Result<tonic::Response<ListChannelBindingsReply>, tonic::Status> {
        let adapter_id = request.into_inner().adapter_id;
        let identity_bindings = self
            .app
            .channel()
            .list_channel_identity_bindings((!adapter_id.is_empty()).then_some(adapter_id.as_str()))
            .await
            .map_err(map_app_service_error)?;
        let thread_bindings = self
            .app
            .channel()
            .list_channel_thread_bindings((!adapter_id.is_empty()).then_some(adapter_id.as_str()))
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ListChannelBindingsReply {
            identity_bindings: identity_bindings
                .into_iter()
                .map(
                    |binding| zen_agent_proto::control::ChannelIdentityBindingSnapshot {
                        identity_binding_id: binding.identity_binding_id,
                        adapter_id: binding.adapter_id,
                        external_user_id: binding.external_user_id,
                        state: binding.state,
                        workspace_id: binding.workspace_id,
                    },
                )
                .collect(),
            thread_bindings: thread_bindings
                .into_iter()
                .map(
                    |binding| zen_agent_proto::control::ChannelThreadBindingSnapshot {
                        thread_binding_id: binding.thread_binding_id,
                        adapter_id: binding.adapter_id,
                        external_thread_id: binding.external_thread_id,
                        session_id: binding.session_id,
                        state: binding.state,
                    },
                )
                .collect(),
        }))
    }

    async fn approve_channel_binding(
        &self,
        request: tonic::Request<ApproveChannelBindingRequest>,
    ) -> Result<tonic::Response<ApproveChannelBindingReply>, tonic::Status> {
        let request = request.into_inner();
        let decision = self
            .app
            .channel()
            .approve_channel_binding(ChannelBindingReviewRequest {
                adapter_id: request.adapter_id,
                external_user_id: request.external_user_id,
                external_thread_id: request.external_thread_id,
                workspace_id: request.workspace_id,
                session_id: (!request.session_id.is_empty()).then_some(request.session_id),
                reason: request.reason,
                operator_id: request.operator_id,
            })
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ApproveChannelBindingReply {
            decision: Some(map_channel_binding_decision_snapshot(decision)),
        }))
    }

    async fn reject_channel_binding(
        &self,
        request: tonic::Request<RejectChannelBindingRequest>,
    ) -> Result<tonic::Response<RejectChannelBindingReply>, tonic::Status> {
        let request = request.into_inner();
        let decision = self
            .app
            .channel()
            .reject_channel_binding(ChannelBindingReviewRequest {
                adapter_id: request.adapter_id,
                external_user_id: request.external_user_id,
                external_thread_id: request.external_thread_id,
                workspace_id: request.workspace_id,
                session_id: None,
                reason: request.reason,
                operator_id: request.operator_id,
            })
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(RejectChannelBindingReply {
            decision: Some(map_channel_binding_decision_snapshot(decision)),
        }))
    }

    async fn reset_channel_binding(
        &self,
        request: tonic::Request<ResetChannelBindingRequest>,
    ) -> Result<tonic::Response<ResetChannelBindingReply>, tonic::Status> {
        let request = request.into_inner();
        let (identity_binding, thread_binding) = match request.binding_kind.as_str() {
            "IDENTITY" => (
                self.app
                    .channel()
                    .reset_channel_identity_binding(
                        &request.binding_id,
                        request.reason,
                        request.operator_id,
                    )
                    .await
                    .map_err(map_app_service_error)?,
                None,
            ),
            "THREAD" => (
                None,
                self.app
                    .channel()
                    .reset_channel_thread_binding(
                        &request.binding_id,
                        request.reason,
                        request.operator_id,
                    )
                    .await
                    .map_err(map_app_service_error)?,
            ),
            _ => return Err(tonic::Status::invalid_argument("unsupported binding_kind")),
        };
        Ok(tonic::Response::new(ResetChannelBindingReply {
            identity_binding: identity_binding.map(|binding| {
                zen_agent_proto::control::ChannelIdentityBindingSnapshot {
                    identity_binding_id: binding.identity_binding_id,
                    adapter_id: binding.adapter_id,
                    external_user_id: binding.external_user_id,
                    state: binding.state,
                    workspace_id: binding.workspace_id,
                }
            }),
            thread_binding: thread_binding.map(|binding| {
                zen_agent_proto::control::ChannelThreadBindingSnapshot {
                    thread_binding_id: binding.thread_binding_id,
                    adapter_id: binding.adapter_id,
                    external_thread_id: binding.external_thread_id,
                    session_id: binding.session_id,
                    state: binding.state,
                }
            }),
        }))
    }

    async fn rebind_channel_thread(
        &self,
        request: tonic::Request<RebindChannelThreadRequest>,
    ) -> Result<tonic::Response<RebindChannelThreadReply>, tonic::Status> {
        let request = request.into_inner();
        let thread_binding = self
            .app
            .channel()
            .rebind_channel_thread(
                &request.thread_binding_id,
                &request.session_id,
                request.workspace_id,
                request.reason,
                request.operator_id,
            )
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(RebindChannelThreadReply {
            thread_binding: thread_binding.map(|binding| {
                zen_agent_proto::control::ChannelThreadBindingSnapshot {
                    thread_binding_id: binding.thread_binding_id,
                    adapter_id: binding.adapter_id,
                    external_thread_id: binding.external_thread_id,
                    session_id: binding.session_id,
                    state: binding.state,
                }
            }),
        }))
    }

    async fn list_channel_binding_decisions(
        &self,
        request: tonic::Request<ListChannelBindingDecisionsRequest>,
    ) -> Result<tonic::Response<ListChannelBindingDecisionsReply>, tonic::Status> {
        let request = request.into_inner();
        let decisions = self
            .app
            .channel()
            .list_channel_binding_decisions(
                (!request.adapter_id.is_empty()).then_some(request.adapter_id.as_str()),
                limit_or_default(request.limit, 20),
            )
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ListChannelBindingDecisionsReply {
            decisions: decisions
                .into_iter()
                .map(map_channel_binding_decision_snapshot)
                .collect(),
        }))
    }

    async fn list_channel_ingress_diagnostics(
        &self,
        request: tonic::Request<ListChannelIngressDiagnosticsRequest>,
    ) -> Result<tonic::Response<ListChannelIngressDiagnosticsReply>, tonic::Status> {
        let request = request.into_inner();
        let diagnostics = self
            .app
            .channel()
            .list_channel_ingress_diagnostics(
                (!request.adapter_id.is_empty()).then_some(request.adapter_id.as_str()),
                limit_or_default(request.limit, 20),
            )
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ListChannelIngressDiagnosticsReply {
            diagnostics: diagnostics
                .into_iter()
                .map(map_channel_ingress_diagnostic_snapshot)
                .collect(),
        }))
    }

    async fn list_channel_thread_bindings(
        &self,
        request: tonic::Request<ListChannelThreadBindingsRequest>,
    ) -> Result<tonic::Response<ListChannelThreadBindingsReply>, tonic::Status> {
        let adapter_id = request.into_inner().adapter_id;
        let bindings = self
            .app
            .channel()
            .list_channel_thread_bindings((!adapter_id.is_empty()).then_some(adapter_id.as_str()))
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ListChannelThreadBindingsReply {
            bindings: bindings
                .into_iter()
                .map(
                    |binding| zen_agent_proto::control::ChannelThreadBindingSnapshot {
                        thread_binding_id: binding.thread_binding_id,
                        adapter_id: binding.adapter_id,
                        external_thread_id: binding.external_thread_id,
                        session_id: binding.session_id,
                        state: binding.state,
                    },
                )
                .collect(),
        }))
    }

    async fn list_channel_delivery_attempts(
        &self,
        request: tonic::Request<ListChannelDeliveryAttemptsRequest>,
    ) -> Result<tonic::Response<ListChannelDeliveryAttemptsReply>, tonic::Status> {
        let limit = request.into_inner().limit;
        let attempts = self
            .app
            .channel()
            .list_channel_delivery_attempts(if limit == 0 { 20 } else { limit as usize })
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ListChannelDeliveryAttemptsReply {
            attempts: attempts
                .into_iter()
                .map(|attempt| DeliveryAttemptSnapshot {
                    delivery_attempt_id: attempt.delivery_attempt_id,
                    egress_event_id: attempt.egress_event_id,
                    state: attempt.state,
                    details: attempt.details,
                    retry_count: attempt.retry_count,
                    max_attempts: attempt.max_attempts,
                    next_attempt_at: attempt.next_attempt_at,
                    last_error: attempt.last_error,
                    terminal_reason: attempt.terminal_reason,
                    adapter_payload_hash: attempt.adapter_payload_hash,
                    channel_trace_id: attempt.channel_trace_id,
                    governance_decision: attempt.governance_decision,
                    governance_reason_code: attempt.governance_reason_code,
                    next_eligible_at: attempt.next_eligible_at,
                })
                .collect(),
        }))
    }

    async fn get_channel_delivery_worker_status(
        &self,
        _request: tonic::Request<GetChannelDeliveryWorkerStatusRequest>,
    ) -> Result<tonic::Response<GetChannelDeliveryWorkerStatusReply>, tonic::Status> {
        let snapshot = self
            .app
            .channel()
            .inspect_channel_delivery_worker_status(
                self.channel_delivery_ticker_enabled,
                &self.channel_delivery_worker_holder_id,
            )
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(GetChannelDeliveryWorkerStatusReply {
            status: Some(
                zen_agent_proto::control::ChannelDeliveryWorkerStatusSnapshot {
                    enabled: snapshot.enabled,
                    lease_name: snapshot.lease_name,
                    lease_acquired: snapshot.lease_acquired,
                    holder_summary: snapshot.holder_summary.unwrap_or_default(),
                    held_by_current_process: snapshot.held_by_current_process,
                    heartbeat_at: snapshot.heartbeat_at.unwrap_or_default(),
                    expires_at: snapshot.expires_at.unwrap_or_default(),
                    last_tick_started_at: snapshot.last_tick_started_at.unwrap_or_default(),
                    last_tick_finished_at: snapshot.last_tick_finished_at.unwrap_or_default(),
                    last_tick_result_summary: snapshot.last_tick_result_summary.unwrap_or_default(),
                    contention_state: snapshot.contention_state,
                    backoff_reason: snapshot.backoff_reason.unwrap_or_default(),
                },
            ),
        }))
    }

    async fn tick_channel_delivery(
        &self,
        request: tonic::Request<TickChannelDeliveryRequest>,
    ) -> Result<tonic::Response<TickChannelDeliveryReply>, tonic::Status> {
        let limit = request.into_inner().limit;
        let result = self
            .app
            .channel()
            .tick_channel_delivery(if limit == 0 { 20 } else { limit as usize })
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(TickChannelDeliveryReply {
            processed_attempts: result.processed_attempts as u32,
            sent: result.sent as u32,
            retry_scheduled: result.retry_scheduled as u32,
            degraded: result.degraded as u32,
            failed: result.failed as u32,
        }))
    }

    async fn poll_channel_transport(
        &self,
        request: tonic::Request<PollChannelTransportRequest>,
    ) -> Result<tonic::Response<PollChannelTransportReply>, tonic::Status> {
        let request = request.into_inner();
        let snapshot = self
            .app
            .channel()
            .poll_channel_transport(
                &request.adapter_id,
                (!request.cursor.is_empty()).then_some(request.cursor),
                if request.limit == 0 {
                    20
                } else {
                    request.limit as usize
                },
            )
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(PollChannelTransportReply {
            adapter_id: snapshot.adapter_id,
            cursor: snapshot.cursor.unwrap_or_default(),
            next_cursor: snapshot.next_cursor.unwrap_or_default(),
            polled_messages: snapshot.polled_messages as u32,
            accepted_messages: snapshot.accepted_messages as u32,
            review_needed: snapshot.review_needed as u32,
            duplicate_messages: snapshot.duplicate_messages as u32,
            degraded_reason: snapshot.degraded_reason.unwrap_or_default(),
        }))
    }

    async fn tick_channel_transport_delivery(
        &self,
        request: tonic::Request<TickChannelTransportDeliveryRequest>,
    ) -> Result<tonic::Response<TickChannelTransportDeliveryReply>, tonic::Status> {
        let request = request.into_inner();
        let result = self
            .app
            .channel()
            .tick_channel_transport_delivery(
                &request.adapter_id,
                if request.limit == 0 {
                    20
                } else {
                    request.limit as usize
                },
            )
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(TickChannelTransportDeliveryReply {
            processed_attempts: result.processed_attempts as u32,
            sent: result.sent as u32,
            retry_scheduled: result.retry_scheduled as u32,
            degraded: result.degraded as u32,
            failed: result.failed as u32,
        }))
    }

    async fn run_feishu_transport_check(
        &self,
        request: tonic::Request<zen_agent_proto::control::RunFeishuTransportCheckRequest>,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::RunFeishuTransportCheckReply>,
        tonic::Status,
    > {
        let request = request.into_inner();
        let snapshot = self
            .app
            .channel()
            .run_feishu_transport_check(zen_agent_app::FeishuTransportCheckRequest {
                adapter_id: request.adapter_id,
                operator_id: request.operator_id,
            })
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::RunFeishuTransportCheckReply {
                check: Some(map_feishu_check_snapshot(snapshot)),
            },
        ))
    }
}

#[tonic::async_trait]
impl CompatibilityControl for ControlPlaneGrpc {
    async fn list_compatibility(
        &self,
        _request: tonic::Request<ListCompatibilityRequest>,
    ) -> Result<tonic::Response<ListCompatibilityReply>, tonic::Status> {
        let snapshot = self
            .compatibility
            .list_compatibility()
            .await
            .map_err(internal_error)?;

        Ok(tonic::Response::new(ListCompatibilityReply {
            entries: snapshot
                .entries
                .into_iter()
                .map(|entry| zen_agent_proto::control::CompatibilityEntry {
                    entry_id: entry.entry_id,
                    legacy_surface: entry.legacy_surface,
                    replacement_surface: entry.replacement_surface,
                    status: entry.status,
                    operator_action: entry.operator_action,
                    evidence_ref: entry.evidence_ref,
                })
                .collect(),
        }))
    }
}

#[tonic::async_trait]
impl StewardshipControl for ControlPlaneGrpc {
    async fn create_stewardship_goal(
        &self,
        request: tonic::Request<CreateStewardshipGoalRequest>,
    ) -> Result<tonic::Response<CreateStewardshipGoalReply>, tonic::Status> {
        let request = request.into_inner();
        let goal = self
            .app
            .stewardship()
            .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
                title: request.title,
                success_criteria: request.success_criteria,
                stewardship_scope: request.stewardship_scope,
            })
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(CreateStewardshipGoalReply {
            goal: Some(map_stewardship_goal_snapshot(goal)),
        }))
    }

    async fn list_stewardship_goals(
        &self,
        request: tonic::Request<ListStewardshipGoalsRequest>,
    ) -> Result<tonic::Response<ListStewardshipGoalsReply>, tonic::Status> {
        let request = request.into_inner();
        let goals = self
            .app
            .stewardship()
            .list_stewardship_goals(
                (!request.state.is_empty()).then_some(request.state),
                limit_or_default(request.limit, 20),
            )
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(ListStewardshipGoalsReply {
            goals: goals
                .into_iter()
                .map(map_stewardship_goal_snapshot)
                .collect(),
        }))
    }

    async fn get_stewardship_goal(
        &self,
        request: tonic::Request<GetStewardshipGoalRequest>,
    ) -> Result<tonic::Response<GetStewardshipGoalReply>, tonic::Status> {
        let goal = self
            .app
            .stewardship()
            .get_stewardship_goal(&request.into_inner().goal_id)
            .await
            .map_err(map_stewardship_error)?
            .map(map_stewardship_goal_snapshot);
        Ok(tonic::Response::new(GetStewardshipGoalReply { goal }))
    }

    async fn close_stewardship_goal(
        &self,
        request: tonic::Request<CloseStewardshipGoalRequest>,
    ) -> Result<tonic::Response<CloseStewardshipGoalReply>, tonic::Status> {
        let request = request.into_inner();
        let goal = self
            .app
            .stewardship()
            .close_stewardship_goal(&request.goal_id, request.reason)
            .await
            .map_err(map_stewardship_error)?
            .map(map_stewardship_goal_snapshot);
        Ok(tonic::Response::new(CloseStewardshipGoalReply { goal }))
    }

    async fn create_follow_up(
        &self,
        request: tonic::Request<CreateFollowUpRequest>,
    ) -> Result<tonic::Response<CreateFollowUpReply>, tonic::Status> {
        let request = request.into_inner();
        let follow_up = self
            .app
            .stewardship()
            .create_follow_up(zen_agent_app::CreateFollowUpRequest {
                goal_id: request.goal_id,
                session_id: request.session_id,
                action_summary: request.action_summary,
            })
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(CreateFollowUpReply {
            follow_up: Some(map_follow_up_snapshot(follow_up)),
        }))
    }

    async fn list_follow_ups(
        &self,
        request: tonic::Request<ListFollowUpsRequest>,
    ) -> Result<tonic::Response<ListFollowUpsReply>, tonic::Status> {
        let request = request.into_inner();
        let follow_ups = self
            .app
            .stewardship()
            .list_follow_ups_for_goal(&request.goal_id, limit_or_default(request.limit, 20))
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(ListFollowUpsReply {
            follow_ups: follow_ups.into_iter().map(map_follow_up_snapshot).collect(),
        }))
    }

    async fn get_follow_up(
        &self,
        request: tonic::Request<GetFollowUpRequest>,
    ) -> Result<tonic::Response<GetFollowUpReply>, tonic::Status> {
        let follow_up = self
            .app
            .stewardship()
            .get_follow_up(&request.into_inner().follow_up_task_id)
            .await
            .map_err(map_stewardship_error)?
            .map(map_follow_up_snapshot);
        Ok(tonic::Response::new(GetFollowUpReply { follow_up }))
    }

    async fn cancel_follow_up(
        &self,
        request: tonic::Request<CancelFollowUpRequest>,
    ) -> Result<tonic::Response<CancelFollowUpReply>, tonic::Status> {
        let request = request.into_inner();
        let follow_up = self
            .app
            .stewardship()
            .cancel_follow_up(&request.follow_up_task_id, request.reason)
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(CancelFollowUpReply {
            follow_up: follow_up.map(map_follow_up_snapshot),
        }))
    }

    async fn explain_follow_up(
        &self,
        request: tonic::Request<ExplainFollowUpRequest>,
    ) -> Result<tonic::Response<ExplainFollowUpReply>, tonic::Status> {
        let follow_up_task_id = request.into_inner().follow_up_task_id;
        let explanation = self
            .app
            .stewardship()
            .explain_follow_up(&follow_up_task_id)
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(ExplainFollowUpReply {
            follow_up_task_id,
            explanation,
        }))
    }

    async fn create_watch_trigger(
        &self,
        request: tonic::Request<CreateWatchTriggerRequest>,
    ) -> Result<tonic::Response<CreateWatchTriggerReply>, tonic::Status> {
        let request = request.into_inner();
        let due_at = if request.due_at.trim().is_empty() {
            None
        } else {
            Some(parse_rfc3339(&request.due_at).map_err(map_stewardship_error)?)
        };
        let trigger = self
            .app
            .stewardship()
            .create_watch_trigger(zen_agent_app::CreateWatchTriggerRequest {
                goal_id: request.goal_id,
                follow_up_task_id: request.follow_up_task_id,
                kind: request.kind,
                due_at,
                channel_adapter_id: (!request.channel_adapter_id.is_empty())
                    .then_some(request.channel_adapter_id),
                external_thread_id: (!request.external_thread_id.is_empty())
                    .then_some(request.external_thread_id),
                task_id: (!request.task_id.is_empty()).then_some(request.task_id),
            })
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(CreateWatchTriggerReply {
            trigger: Some(map_watch_trigger_snapshot(trigger)),
        }))
    }

    async fn list_watch_triggers(
        &self,
        request: tonic::Request<ListWatchTriggersRequest>,
    ) -> Result<tonic::Response<ListWatchTriggersReply>, tonic::Status> {
        let request = request.into_inner();
        let triggers = self
            .app
            .stewardship()
            .list_watch_triggers_for_goal(&request.goal_id, limit_or_default(request.limit, 20))
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(ListWatchTriggersReply {
            triggers: triggers
                .into_iter()
                .map(map_watch_trigger_snapshot)
                .collect(),
        }))
    }

    async fn create_schedule_intent(
        &self,
        request: tonic::Request<CreateScheduleIntentRequest>,
    ) -> Result<tonic::Response<CreateScheduleIntentReply>, tonic::Status> {
        let request = request.into_inner();
        let intent = self
            .app
            .stewardship()
            .create_schedule_intent(zen_agent_app::CreateScheduleIntentRequest {
                workspace_id: request.workspace_id,
                goal_id: (!request.goal_id.is_empty()).then_some(request.goal_id),
                natural_language: request.natural_language,
                target_channel_id: (!request.target_channel_id.is_empty())
                    .then_some(request.target_channel_id),
                allowed_tools: request.allowed_tools,
                required_autonomy_level: request.required_autonomy_level,
            })
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(CreateScheduleIntentReply {
            intent: Some(map_schedule_intent_snapshot(intent)),
        }))
    }

    async fn list_schedule_intents(
        &self,
        request: tonic::Request<ListScheduleIntentsRequest>,
    ) -> Result<tonic::Response<ListScheduleIntentsReply>, tonic::Status> {
        let request = request.into_inner();
        let intents = self
            .app
            .stewardship()
            .list_schedule_intents(
                &request.workspace_id,
                (!request.state.is_empty()).then_some(request.state),
                limit_or_default(request.limit, 20),
            )
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(ListScheduleIntentsReply {
            intents: intents
                .into_iter()
                .map(map_schedule_intent_snapshot)
                .collect(),
        }))
    }

    async fn get_schedule_intent(
        &self,
        request: tonic::Request<GetScheduleIntentRequest>,
    ) -> Result<tonic::Response<GetScheduleIntentReply>, tonic::Status> {
        let intent = self
            .app
            .stewardship()
            .get_schedule_intent(&request.into_inner().schedule_intent_id)
            .await
            .map_err(map_stewardship_error)?
            .map(map_schedule_intent_snapshot);
        Ok(tonic::Response::new(GetScheduleIntentReply { intent }))
    }

    async fn preview_schedule(
        &self,
        request: tonic::Request<PreviewScheduleRequest>,
    ) -> Result<tonic::Response<PreviewScheduleReply>, tonic::Status> {
        let request = request.into_inner();
        let preview = self
            .app
            .stewardship()
            .preview_schedule(zen_agent_app::PreviewScheduleRequest {
                schedule_intent_id: request.schedule_intent_id,
                now: parse_rfc3339(&request.now).map_err(map_stewardship_error)?,
            })
            .await
            .map_err(map_stewardship_error)?
            .map(map_schedule_run_preview_snapshot);
        Ok(tonic::Response::new(PreviewScheduleReply { preview }))
    }

    async fn approve_schedule_intent(
        &self,
        request: tonic::Request<ApproveScheduleIntentRequest>,
    ) -> Result<tonic::Response<ApproveScheduleIntentReply>, tonic::Status> {
        let request = request.into_inner();
        let intent = self
            .app
            .stewardship()
            .approve_schedule_intent(&request.schedule_intent_id, request.review_note)
            .await
            .map_err(map_stewardship_error)?
            .map(map_schedule_intent_snapshot);
        Ok(tonic::Response::new(ApproveScheduleIntentReply { intent }))
    }

    async fn cancel_schedule_intent(
        &self,
        request: tonic::Request<CancelScheduleIntentRequest>,
    ) -> Result<tonic::Response<CancelScheduleIntentReply>, tonic::Status> {
        let request = request.into_inner();
        let intent = self
            .app
            .stewardship()
            .cancel_schedule_intent(&request.schedule_intent_id, request.reason)
            .await
            .map_err(map_stewardship_error)?
            .map(map_schedule_intent_snapshot);
        Ok(tonic::Response::new(CancelScheduleIntentReply { intent }))
    }

    async fn reject_schedule_intent(
        &self,
        request: tonic::Request<RejectScheduleIntentRequest>,
    ) -> Result<tonic::Response<RejectScheduleIntentReply>, tonic::Status> {
        let request = request.into_inner();
        let intent = self
            .app
            .stewardship()
            .reject_schedule_intent(zen_agent_app::RejectScheduleIntentRequest {
                schedule_intent_id: request.schedule_intent_id,
                review_note: request.review_note,
            })
            .await
            .map_err(map_stewardship_error)?
            .map(map_schedule_intent_snapshot);
        Ok(tonic::Response::new(RejectScheduleIntentReply { intent }))
    }

    async fn activate_schedule_intent(
        &self,
        request: tonic::Request<ActivateScheduleIntentRequest>,
    ) -> Result<tonic::Response<ActivateScheduleIntentReply>, tonic::Status> {
        let request = request.into_inner();
        let result = self
            .app
            .stewardship()
            .activate_schedule_intent(zen_agent_app::ActivateScheduleIntentRequest {
                schedule_intent_id: request.schedule_intent_id,
                operator_note: request.operator_note,
            })
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(ActivateScheduleIntentReply {
            intent: Some(map_schedule_intent_snapshot(result.schedule_intent)),
            follow_up_task_id: result.follow_up_task_id,
            watch_trigger_id: result.watch_trigger_id,
            created: result.created,
        }))
    }

    async fn pause_recurring_trigger(
        &self,
        request: tonic::Request<PauseRecurringTriggerRequest>,
    ) -> Result<tonic::Response<PauseRecurringTriggerReply>, tonic::Status> {
        let request = request.into_inner();
        let trigger = self
            .app
            .stewardship()
            .pause_recurring_trigger(zen_agent_app::PauseRecurringTriggerRequest {
                watch_trigger_id: request.watch_trigger_id,
                reason: request.reason,
            })
            .await
            .map_err(map_stewardship_error)?
            .map(map_watch_trigger_snapshot);
        Ok(tonic::Response::new(PauseRecurringTriggerReply { trigger }))
    }

    async fn resume_recurring_trigger(
        &self,
        request: tonic::Request<ResumeRecurringTriggerRequest>,
    ) -> Result<tonic::Response<ResumeRecurringTriggerReply>, tonic::Status> {
        let request = request.into_inner();
        let trigger = self
            .app
            .stewardship()
            .resume_recurring_trigger(zen_agent_app::ResumeRecurringTriggerRequest {
                watch_trigger_id: request.watch_trigger_id,
                reason: request.reason,
            })
            .await
            .map_err(map_stewardship_error)?
            .map(map_watch_trigger_snapshot);
        Ok(tonic::Response::new(ResumeRecurringTriggerReply {
            trigger,
        }))
    }

    async fn cancel_recurring_trigger(
        &self,
        request: tonic::Request<CancelRecurringTriggerRequest>,
    ) -> Result<tonic::Response<CancelRecurringTriggerReply>, tonic::Status> {
        let request = request.into_inner();
        let trigger = self
            .app
            .stewardship()
            .cancel_recurring_trigger(zen_agent_app::CancelRecurringTriggerRequest {
                watch_trigger_id: request.watch_trigger_id,
                reason: request.reason,
            })
            .await
            .map_err(map_stewardship_error)?
            .map(map_watch_trigger_snapshot);
        Ok(tonic::Response::new(CancelRecurringTriggerReply {
            trigger,
        }))
    }

    async fn list_upcoming_schedules(
        &self,
        request: tonic::Request<ListUpcomingSchedulesRequest>,
    ) -> Result<tonic::Response<ListUpcomingSchedulesReply>, tonic::Status> {
        let request = request.into_inner();
        let previews = self
            .app
            .stewardship()
            .list_upcoming_schedules(zen_agent_app::ListUpcomingSchedulesRequest {
                workspace_id: if request.workspace_id.is_empty() {
                    "default".to_owned()
                } else {
                    request.workspace_id
                },
                now: parse_rfc3339(&request.now).map_err(map_stewardship_error)?,
                limit: limit_or_default(request.limit, 20),
            })
            .await
            .map_err(map_stewardship_error)?
            .into_iter()
            .map(map_schedule_run_preview_snapshot)
            .collect();
        Ok(tonic::Response::new(ListUpcomingSchedulesReply {
            previews,
        }))
    }

    async fn evaluate_follow_up_triggers(
        &self,
        request: tonic::Request<EvaluateFollowUpTriggersRequest>,
    ) -> Result<tonic::Response<EvaluateFollowUpTriggersReply>, tonic::Status> {
        let result = self
            .app
            .stewardship()
            .evaluate_follow_up_triggers(
                OffsetDateTime::now_utc(),
                limit_or_default(request.into_inner().limit, 20),
            )
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(EvaluateFollowUpTriggersReply {
            fired_trigger_count: result.fired_trigger_count as u64,
            ready_follow_up_count: result.ready_follow_up_count as u64,
            rescheduled_trigger_count: result.rescheduled_trigger_count as u64,
            skipped_trigger_count: result.skipped_trigger_count as u64,
            gated_trigger_count: result.gated_trigger_count as u64,
            degraded_trigger_count: result.degraded_trigger_count as u64,
        }))
    }

    async fn execute_scheduled_automation_runs(
        &self,
        request: tonic::Request<ExecuteScheduledAutomationRunsRequest>,
    ) -> Result<tonic::Response<ExecuteScheduledAutomationRunsReply>, tonic::Status> {
        let request = request.into_inner();
        let result = self
            .app
            .stewardship()
            .execute_scheduled_automation_runs(
                zen_agent_app::ExecuteScheduledAutomationRunsRequest {
                    workspace_id: if request.workspace_id.is_empty() {
                        "default".to_owned()
                    } else {
                        request.workspace_id
                    },
                    now: OffsetDateTime::now_utc(),
                    limit: limit_or_default(request.limit, 20),
                },
            )
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(ExecuteScheduledAutomationRunsReply {
            inspected_count: result.inspected_count as u64,
            observed_count: result.observed_count as u64,
            draft_created_count: result.draft_created_count as u64,
            approval_created_count: result.approval_created_count as u64,
            delivery_queued_count: result.delivery_queued_count as u64,
            tool_executed_count: result.tool_executed_count as u64,
            blocked_count: result.blocked_count as u64,
            degraded_count: result.degraded_count as u64,
            deduped_count: result.deduped_count as u64,
            missed_count: result.missed_count as u64,
            retry_scheduled_count: result.retry_scheduled_count as u64,
        }))
    }

    async fn list_scheduled_automation_runs(
        &self,
        request: tonic::Request<ListScheduledAutomationRunsRequest>,
    ) -> Result<tonic::Response<ListScheduledAutomationRunsReply>, tonic::Status> {
        let request = request.into_inner();
        let runs = self
            .app
            .stewardship()
            .list_scheduled_automation_runs_for_goal(
                &request.goal_id,
                limit_or_default(request.limit, 20),
            )
            .await
            .map_err(map_stewardship_error)?
            .into_iter()
            .map(map_scheduled_automation_run_snapshot)
            .collect();
        Ok(tonic::Response::new(ListScheduledAutomationRunsReply {
            runs,
        }))
    }

    async fn manual_resume_follow_up(
        &self,
        request: tonic::Request<ManualResumeFollowUpRequest>,
    ) -> Result<tonic::Response<ManualResumeFollowUpReply>, tonic::Status> {
        let request = request.into_inner();
        let follow_up = self
            .app
            .stewardship()
            .manual_resume_follow_up(&request.follow_up_task_id, request.reason)
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(ManualResumeFollowUpReply {
            follow_up: Some(map_follow_up_snapshot(follow_up)),
        }))
    }

    async fn draft_resume_follow_up(
        &self,
        request: tonic::Request<DraftResumeFollowUpRequest>,
    ) -> Result<tonic::Response<DraftResumeFollowUpReply>, tonic::Status> {
        let request = request.into_inner();
        let draft = self
            .app
            .stewardship()
            .draft_resume_follow_up(zen_agent_app::DraftFollowUpResumeRequest {
                follow_up_task_id: request.follow_up_task_id,
                operator_reason: request.operator_reason,
            })
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(DraftResumeFollowUpReply {
            draft: Some(map_draft_follow_up_resume_snapshot(draft)),
        }))
    }

    async fn list_goal_memory_links(
        &self,
        request: tonic::Request<ListGoalMemoryLinksRequest>,
    ) -> Result<tonic::Response<ListGoalMemoryLinksReply>, tonic::Status> {
        let request = request.into_inner();
        let links = self
            .app
            .stewardship()
            .list_goal_memory_links(&request.goal_id, limit_or_default(request.limit, 20))
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(ListGoalMemoryLinksReply {
            links: links
                .into_iter()
                .map(map_goal_memory_link_snapshot)
                .collect(),
        }))
    }
}

#[tonic::async_trait]
impl AutonomyControl for ControlPlaneGrpc {
    async fn set_autonomy_level(
        &self,
        request: tonic::Request<SetAutonomyLevelRequest>,
    ) -> Result<tonic::Response<SetAutonomyLevelReply>, tonic::Status> {
        let request = request.into_inner();
        let level = self
            .app
            .autonomy()
            .set_workspace_autonomy_level(&request.workspace_id, &request.level)
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(SetAutonomyLevelReply {
            level: Some(map_autonomy_level_snapshot(level)),
        }))
    }

    async fn get_autonomy_level(
        &self,
        request: tonic::Request<GetAutonomyLevelRequest>,
    ) -> Result<tonic::Response<GetAutonomyLevelReply>, tonic::Status> {
        let level = self
            .app
            .autonomy()
            .get_workspace_autonomy_level(&request.into_inner().workspace_id)
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(GetAutonomyLevelReply {
            level: Some(map_autonomy_level_snapshot(level)),
        }))
    }

    async fn grant_delegation_scope(
        &self,
        request: tonic::Request<GrantDelegationScopeRequest>,
    ) -> Result<tonic::Response<GrantDelegationScopeReply>, tonic::Status> {
        let request = request.into_inner();
        let now = OffsetDateTime::now_utc();
        let starts_at = if request.starts_at.trim().is_empty() {
            now
        } else {
            parse_rfc3339(&request.starts_at).map_err(map_app_service_error)?
        };
        let expires_at = if request.expires_at.trim().is_empty() {
            now + time::Duration::hours(1)
        } else {
            parse_rfc3339(&request.expires_at).map_err(map_app_service_error)?
        };
        let scope = self
            .app
            .autonomy()
            .grant_delegation_scope(zen_agent_app::GrantDelegationScopeRequest {
                workspace_id: request.workspace_id,
                goal_id: request.goal_id,
                autonomy_level: request.autonomy_level,
                allowed_actions: request.allowed_actions,
                allowed_tools: request.allowed_tools,
                allowed_channels: request.allowed_channels,
                starts_at,
                expires_at,
                grant_reason: request.grant_reason,
            })
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(GrantDelegationScopeReply {
            scope: Some(map_delegation_scope_snapshot(scope)),
        }))
    }

    async fn list_delegation_scopes(
        &self,
        request: tonic::Request<ListDelegationScopesRequest>,
    ) -> Result<tonic::Response<ListDelegationScopesReply>, tonic::Status> {
        let request = request.into_inner();
        let scopes = self
            .app
            .autonomy()
            .list_delegation_scopes(
                &request.workspace_id,
                (!request.state.is_empty()).then_some(request.state),
                limit_or_default(request.limit, 20),
            )
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ListDelegationScopesReply {
            scopes: scopes
                .into_iter()
                .map(map_delegation_scope_snapshot)
                .collect(),
        }))
    }

    async fn revoke_delegation_scope(
        &self,
        request: tonic::Request<RevokeDelegationScopeRequest>,
    ) -> Result<tonic::Response<RevokeDelegationScopeReply>, tonic::Status> {
        let request = request.into_inner();
        let scope = self
            .app
            .autonomy()
            .revoke_delegation_scope(&request.delegation_scope_id, request.reason)
            .await
            .map_err(map_app_service_error)?
            .map(map_delegation_scope_snapshot);
        Ok(tonic::Response::new(RevokeDelegationScopeReply { scope }))
    }

    async fn decide_autonomy(
        &self,
        request: tonic::Request<DecideAutonomyRequest>,
    ) -> Result<tonic::Response<DecideAutonomyReply>, tonic::Status> {
        let request = request.into_inner();
        let decision = self
            .app
            .autonomy()
            .decide_autonomy(AppAutonomyDecisionRequest {
                workspace_id: request.workspace_id,
                goal_id: (!request.goal_id.is_empty()).then_some(request.goal_id),
                session_id: (!request.session_id.is_empty()).then_some(request.session_id),
                action_kind: request.action_kind,
                channel_adapter_id: (!request.channel_adapter_id.is_empty())
                    .then_some(request.channel_adapter_id),
                tool_name: (!request.tool_name.is_empty()).then_some(request.tool_name),
                reason: request.reason,
            })
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(DecideAutonomyReply {
            decision: Some(map_autonomy_decision_snapshot(decision)),
        }))
    }

    async fn list_autonomy_audit_events(
        &self,
        request: tonic::Request<ListAutonomyAuditEventsRequest>,
    ) -> Result<tonic::Response<ListAutonomyAuditEventsReply>, tonic::Status> {
        let request = request.into_inner();
        let events = self
            .app
            .autonomy()
            .list_autonomy_audit_events(&request.workspace_id, limit_or_default(request.limit, 20))
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ListAutonomyAuditEventsReply {
            events: events
                .into_iter()
                .map(map_autonomy_audit_event_snapshot)
                .collect(),
        }))
    }
}

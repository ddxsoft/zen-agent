#!/usr/bin/env python3
"""One-off helper: migrate ControlPlaneGrpc call sites from session_runtime to app accessors."""

from __future__ import annotations

import re
from pathlib import Path

GRPC = Path("bins/zen-agent-service/src/grpc.rs")

CHANNEL_METHODS = [
    "ensure_builtin_channel_seeds",
    "enable_channel_by_adapter_id",
    "disable_channel_by_adapter_id",
    "test_channel_transport",
    "submit_channel_ingress",
    "list_channel_identity_bindings",
    "list_channel_thread_bindings",
    "approve_channel_binding",
    "reject_channel_binding",
    "reset_channel_identity_binding",
    "reset_channel_thread_binding",
    "rebind_channel_thread",
    "list_channel_binding_decisions",
    "list_channel_ingress_diagnostics",
    "list_channel_delivery_attempts",
    "tick_channel_delivery",
    "poll_channel_transport",
    "tick_channel_transport_delivery",
]

STEWARDSHIP_METHODS = [
    "create_stewardship_goal",
    "list_stewardship_goals",
    "get_stewardship_goal",
    "close_stewardship_goal",
    "create_follow_up",
    "list_follow_ups_for_goal",
    "get_follow_up",
    "cancel_follow_up",
    "explain_follow_up",
    "create_watch_trigger",
    "list_watch_triggers_for_goal",
    "create_schedule_intent",
    "list_schedule_intents",
    "get_schedule_intent",
    "preview_schedule",
    "approve_schedule_intent",
    "cancel_schedule_intent",
    "reject_schedule_intent",
    "activate_schedule_intent",
    "pause_recurring_trigger",
    "resume_recurring_trigger",
    "cancel_recurring_trigger",
    "list_upcoming_schedules",
    "evaluate_follow_up_triggers",
    "execute_scheduled_automation_runs",
    "list_scheduled_automation_runs_for_goal",
    "manual_resume_follow_up",
    "draft_resume_follow_up",
    "list_goal_memory_links",
]

AUTONOMY_METHODS = [
    "set_workspace_autonomy_level",
    "get_workspace_autonomy_level",
    "grant_delegation_scope",
    "list_delegation_scopes",
    "revoke_delegation_scope",
    "decide_autonomy",
    "list_autonomy_audit_events",
]

LEARNING_METHODS = [
    "list_profile_facts",
    "get_profile_fact",
    "disable_profile_fact",
    "reset_profile_facts",
    "import_skill_candidate",
    "list_skill_registry_entries",
    "activate_skill_version",
    "disable_skill_registry_entry",
    "retire_skill_registry_entry",
    "rollback_skill_registry_entry",
    "list_skill_candidates",
    "get_skill_candidate",
    "accept_skill_candidate",
    "reject_skill_candidate",
    "archive_skill_candidate",
    "list_learning_intents",
    "review_learning_intent",
    "route_learning_intent",
]

SESSION_METHODS = [
    "get_session",
    "submit_prompt_with_skills",
    "interrupt_session",
    "resume_session",
    "get_session_transcript",
    "inspect_session",
]

TASK_METHODS = [
    "list_tasks",
    "get_task",
    "cancel_task",
    "respond_approval_with_options",
    "list_remembered_approvals",
    "revoke_remembered_approval",
    "inspect_task",
    "list_task_events_after",
]

MEMORY_METHODS = [
    "list_memory_evidence_for_goal",
    "list_memory_evidence_for_session",
    "list_memory_evidence_for_workspace",
]


def replace_method_group(source: str, methods: list[str], accessor: str) -> str:
    for method in methods:
        pattern = rf"\.session_runtime\(\)\s*\n(\s+)\.{re.escape(method)}\("
        replacement = rf".app\n\1.{accessor}()\n\1.{method}("
        source = re.sub(pattern, replacement, source)
    return source


def revert_method_group(source: str, methods: list[str]) -> str:
    for method in methods:
        pattern = rf"\.app\s*\n(\s+)\.session\(\)\s*\n\1\.{re.escape(method)}\("
        replacement = rf".session_runtime()\n\1.{method}("
        source = re.sub(pattern, replacement, source)

        pattern = rf"\.app\s*\n(\s+)\.memory\(\)\s*\n\1\.{re.escape(method)}\("
        replacement = rf".session_runtime()\n\1.{method}("
        source = re.sub(pattern, replacement, source)

        pattern = rf"\.app\s*\n(\s+)\.stewardship\(\)\s*\n\1\.{re.escape(method)}\("
        replacement = rf".session_runtime()\n\1.{method}("
        source = re.sub(pattern, replacement, source)

        pattern = rf"\.app\s*\n(\s+)\.channel\(\)\s*\n\1\.{re.escape(method)}\("
        replacement = rf".session_runtime()\n\1.{method}("
        source = re.sub(pattern, replacement, source)

        pattern = rf"\.app\s*\n(\s+)\.task\(\)\s*\n\1\.{re.escape(method)}\("
        replacement = rf".session_runtime()\n\1.{method}("
        source = re.sub(pattern, replacement, source)
    return source


def main() -> None:
    text = GRPC.read_text(encoding="utf-8")

    text = text.replace(
        ".session_runtime()\n            .extensions()",
        ".app.extensions()",
    )
    text = text.replace(
        "self.session_runtime()\n                    .extensions()",
        "self.app.extensions()",
    )
    text = text.replace(
        "self.session_runtime()\n                .extensions()",
        "self.app.extensions()",
    )
    text = text.replace(
        "let extensions = self.session_runtime().extensions();",
        "let extensions = self.app.extensions();",
    )

    text = text.replace(
        ".session_runtime()\n            .channel()",
        ".app.channel()",
    )

    text = text.replace(
        ".session_runtime()\n            .learning()",
        ".app.learning()",
    )

    text = text.replace(
        ".session_runtime()\n            .task()",
        ".app.task()",
    )
    text = text.replace(
        "self.session_runtime()\n                    .task()",
        "self.app.task()",
    )
    text = text.replace(
        "self.session_runtime()\n                .task()",
        "self.app.task()",
    )

    text = text.replace(
        ".session_runtime()\n            .list_extensions()",
        ".app.extensions().list_extensions()",
    )

    text = text.replace(
        ".session_runtime()\n            .get_readiness(",
        ".app.get_readiness(",
    )

    text = replace_method_group(text, CHANNEL_METHODS, "channel")
    text = replace_method_group(text, STEWARDSHIP_METHODS, "stewardship")
    text = replace_method_group(text, AUTONOMY_METHODS, "autonomy")
    text = replace_method_group(text, LEARNING_METHODS, "learning")
    text = replace_method_group(text, SESSION_METHODS, "session")
    text = replace_method_group(text, TASK_METHODS, "task")
    text = replace_method_group(text, MEMORY_METHODS, "memory")

    # Facade-only or !Send bounded accessors remain on session_runtime for now.
    text = revert_method_group(text, SESSION_METHODS)
    text = revert_method_group(text, MEMORY_METHODS)
    text = revert_method_group(
        text,
        [
            "list_channel_binding_decisions",
            "list_channel_ingress_diagnostics",
            "list_scheduled_automation_runs_for_goal",
        ],
    )
    text = revert_method_group(
        text,
        [
            "list_task_graph_diagnostics",
            "inspect_task_graph_diagnostics",
            "create_delegated_task_plan_for_test",
            "approve_delegated_task_plan_for_test",
            "reject_delegated_task_plan_for_test",
            "cancel_child_task_for_test",
            "cancel_task_graph_for_test",
            "resume_parent_from_task_graph_for_test",
        ],
    )
    text = re.sub(
        r"\.app\.task\(\)\s*\n(\s+)\.(\w+)\(",
        r".session_runtime()\n\1.task()\n\1.\2(",
        text,
    )
    text = re.sub(
        r"self\.app\.task\(\)\s*\n(\s+)\.(\w+)\(",
        r"self.session_runtime().task()\n\1.\2(",
        text,
    )

    GRPC.write_text(text, encoding="utf-8")
    count = text.count("session_runtime()")
    print(f"remaining session_runtime() calls: {count}")


if __name__ == "__main__":
    main()

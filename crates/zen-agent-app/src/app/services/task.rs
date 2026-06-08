use std::sync::Arc;

use zen_agent_ports::{
    ApprovalRequestStorePort, BackgroundJobStorePort, TaskEventStorePort, TaskStorePort,
};

#[derive(Clone)]
pub(crate) struct TaskServiceDeps {
    pub tasks: Arc<dyn TaskStorePort>,
    pub task_events: Arc<dyn TaskEventStorePort>,
    pub approvals: Arc<dyn ApprovalRequestStorePort>,
    pub background_jobs: Arc<dyn BackgroundJobStorePort>,
}

#[derive(Clone)]
pub(crate) struct TaskService {
    deps: TaskServiceDeps,
}

impl TaskService {
    pub(crate) fn new(deps: TaskServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "task"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (
            &self.deps.tasks,
            &self.deps.task_events,
            &self.deps.approvals,
            &self.deps.background_jobs,
        );
        4
    }
}

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{TaskGraphEdge, TaskId};

#[async_trait]
pub trait TaskGraphStorePort: Send + Sync {
    async fn upsert_task_graph_edge(&self, edge: TaskGraphEdge) -> Result<TaskGraphEdge>;

    async fn get_task_graph_edge_by_child(
        &self,
        child_task_id: &TaskId,
    ) -> Result<Option<TaskGraphEdge>>;

    async fn list_child_task_graph_edges(
        &self,
        parent_task_id: &TaskId,
    ) -> Result<Vec<TaskGraphEdge>>;
}

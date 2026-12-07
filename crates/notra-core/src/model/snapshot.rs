use crate::model::block::Block;
use crate::model::page::Page;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Immutable point-in-time snapshot of a page and all its blocks for version history & restore.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageSnapshot {
    pub id: String,
    pub workspace_id: String,
    pub page_id: String,
    pub label: String,
    pub author: String,
    pub page_data: Page,
    pub blocks: Vec<Block>,
    pub created_at: DateTime<Utc>,
}

use crate::hlc::Hlc;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comment {
    pub id: String,
    pub workspace_id: String,
    pub page_id: String,
    /// Optional block ID if commenting inline on a specific block.
    pub block_id: Option<String>,
    /// Optional parent comment ID for threaded replies.
    pub parent_comment_id: Option<String>,
    pub author: String,
    pub body: String,
    #[serde(default)]
    pub resolved: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub updated_hlc: Hlc,
    #[serde(default)]
    pub field_hlcs: BTreeMap<String, Hlc>,
}

impl Comment {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: String,
        workspace_id: String,
        page_id: String,
        block_id: Option<String>,
        parent_comment_id: Option<String>,
        author: String,
        body: String,
        hlc: Hlc,
    ) -> Self {
        let now = Utc::now();
        let mut field_hlcs = BTreeMap::new();
        for f in ["body", "resolved", "deleted_at"] {
            field_hlcs.insert(f.to_string(), hlc.clone());
        }
        Self {
            id,
            workspace_id,
            page_id,
            block_id,
            parent_comment_id,
            author,
            body,
            resolved: false,
            created_at: now,
            updated_at: now,
            deleted_at: None,
            updated_hlc: hlc,
            field_hlcs,
        }
    }
}

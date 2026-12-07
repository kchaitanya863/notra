use crate::hlc::Hlc;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    pub description: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub updated_hlc: Hlc,
    #[serde(default)]
    pub field_hlcs: BTreeMap<String, Hlc>,
}

impl Workspace {
    pub fn new(id: String, name: String, icon: Option<String>, hlc: Hlc) -> Self {
        let now = Utc::now();
        let mut field_hlcs = BTreeMap::new();
        field_hlcs.insert("name".into(), hlc.clone());
        field_hlcs.insert("icon".into(), hlc.clone());
        field_hlcs.insert("description".into(), hlc.clone());
        Self {
            id,
            name,
            icon,
            description: None,
            created_at: now,
            updated_at: now,
            deleted_at: None,
            updated_hlc: hlc,
            field_hlcs,
        }
    }
}

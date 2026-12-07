use crate::model::block::BlockContent;
use crate::model::page::{PageCover, PageIcon, PageStyle};
use serde::{Deserialize, Serialize};

/// Reusable page template definition (built-in or user-saved).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TemplateSpec {
    pub id: String,
    pub name: String,
    pub category: String,
    pub description: String,
    pub icon: Option<PageIcon>,
    pub cover: Option<PageCover>,
    #[serde(default)]
    pub style: PageStyle,
    pub blocks: Vec<TemplateBlockSpec>,
    #[serde(default)]
    pub is_builtin: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TemplateBlockSpec {
    pub content: BlockContent,
    #[serde(default)]
    pub children: Vec<TemplateBlockSpec>,
}

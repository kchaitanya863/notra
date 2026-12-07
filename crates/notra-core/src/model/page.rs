use crate::hlc::Hlc;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PageIcon {
    Emoji { emoji: String },
    External { url: String },
    Blob { blob_id: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PageCover {
    Gradient {
        css: String,
    },
    External {
        url: String,
        #[serde(default = "default_cover_position")]
        position_y: f32,
    },
    Blob {
        blob_id: String,
        #[serde(default = "default_cover_position")]
        position_y: f32,
    },
}

fn default_cover_position() -> f32 {
    0.5
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PageFont {
    #[default]
    Sans,
    Serif,
    Mono,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageStyle {
    #[serde(default)]
    pub font: PageFont,
    #[serde(default)]
    pub full_width: bool,
    #[serde(default)]
    pub small_text: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default = "default_true")]
    pub show_backlinks: bool,
    #[serde(default)]
    pub show_toc: bool,
}

fn default_true() -> bool {
    true
}

impl Default for PageStyle {
    fn default() -> Self {
        Self {
            font: PageFont::Sans,
            full_width: false,
            small_text: false,
            locked: false,
            show_backlinks: true,
            show_toc: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub id: String,
    pub workspace_id: String,
    /// Parent page ID if nested under another page; None if root page.
    pub parent_id: Option<String>,
    /// If this page backs a row inside a Database, links back to the database ID.
    pub database_id: Option<String>,
    pub title: String,
    pub icon: Option<PageIcon>,
    pub cover: Option<PageCover>,
    #[serde(default)]
    pub style: PageStyle,
    /// Fractional index among sibling pages.
    pub position: String,
    #[serde(default)]
    pub is_favorite: bool,
    #[serde(default)]
    pub is_template: bool,
    #[serde(default)]
    pub is_archived: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Soft-delete timestamp (Trash). When Some, page is in Trash.
    pub deleted_at: Option<DateTime<Utc>>,
    pub updated_hlc: Hlc,
    #[serde(default)]
    pub field_hlcs: BTreeMap<String, Hlc>,
}

impl Page {
    pub fn new(
        id: String,
        workspace_id: String,
        parent_id: Option<String>,
        title: String,
        position: String,
        hlc: Hlc,
    ) -> Self {
        let now = Utc::now();
        let mut field_hlcs = BTreeMap::new();
        for f in [
            "parent_id",
            "title",
            "icon",
            "cover",
            "style",
            "position",
            "is_favorite",
            "is_template",
            "is_archived",
            "deleted_at",
        ] {
            field_hlcs.insert(f.to_string(), hlc.clone());
        }
        Self {
            id,
            workspace_id,
            parent_id,
            database_id: None,
            title,
            icon: None,
            cover: None,
            style: PageStyle::default(),
            position,
            is_favorite: false,
            is_template: false,
            is_archived: false,
            created_at: now,
            updated_at: now,
            deleted_at: None,
            updated_hlc: hlc,
            field_hlcs,
        }
    }
}

/// Tree node representation returned for sidebar navigation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageTreeNode {
    pub page: Page,
    pub children: Vec<PageTreeNode>,
}

/// Backlink summary showing a page referencing the current page.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BacklinkInfo {
    pub source_page_id: String,
    pub source_page_title: String,
    pub source_page_icon: Option<PageIcon>,
    pub source_block_id: Option<String>,
    pub snippet: String,
}

/// Partial update patch for Page mutations.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PagePatch {
    pub parent_id: Option<Option<String>>,
    pub title: Option<String>,
    pub icon: Option<Option<PageIcon>>,
    pub cover: Option<Option<PageCover>>,
    pub style: Option<PageStyle>,
    pub position: Option<String>,
    pub is_favorite: Option<bool>,
    pub is_template: Option<bool>,
    pub is_archived: Option<bool>,
}

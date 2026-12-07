use crate::hlc::Hlc;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Notion's curated semantic text and background color palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NotionColor {
    #[default]
    Default,
    Gray,
    Brown,
    Orange,
    Yellow,
    Green,
    Blue,
    Purple,
    Pink,
    Red,
    GrayBg,
    BrownBg,
    OrangeBg,
    YellowBg,
    GreenBg,
    BlueBg,
    PurpleBg,
    PinkBg,
    RedBg,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TextAnnotations {
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub strikethrough: bool,
    #[serde(default)]
    pub underline: bool,
    #[serde(default)]
    pub code: bool,
    #[serde(default)]
    pub color: NotionColor,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MentionTarget {
    Page { page_id: String },
    Database { database_id: String },
    Date { start: String, end: Option<String> },
    User { name: String },
}

/// An inline rich-text segment inside any text-bearing block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RichTextSpan {
    pub text: String,
    #[serde(default)]
    pub annotations: TextAnnotations,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mention: Option<MentionTarget>,
    #[serde(default)]
    pub is_equation: bool,
}

impl RichTextSpan {
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            annotations: TextAnnotations::default(),
            href: None,
            mention: None,
            is_equation: false,
        }
    }

    pub fn bold(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            annotations: TextAnnotations {
                bold: true,
                ..Default::default()
            },
            href: None,
            mention: None,
            is_equation: false,
        }
    }

    pub fn code(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            annotations: TextAnnotations {
                code: true,
                ..Default::default()
            },
            href: None,
            mention: None,
            is_equation: false,
        }
    }

    pub fn link(text: impl Into<String>, href: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            annotations: TextAnnotations::default(),
            href: Some(href.into()),
            mention: None,
            is_equation: false,
        }
    }

    pub fn page_mention(title: impl Into<String>, page_id: impl Into<String>) -> Self {
        Self {
            text: title.into(),
            annotations: TextAnnotations::default(),
            href: None,
            mention: Some(MentionTarget::Page {
                page_id: page_id.into(),
            }),
            is_equation: false,
        }
    }
}

pub fn rich_text_to_plain(spans: &[RichTextSpan]) -> String {
    let mut out = String::new();
    for s in spans {
        out.push_str(&s.text);
    }
    out
}

/// Extract all mentioned page IDs from rich text spans (including [[Title]] patterns and explicit mentions).
pub fn extract_mentioned_page_ids(spans: &[RichTextSpan]) -> Vec<String> {
    let mut ids = Vec::new();
    for s in spans {
        if let Some(MentionTarget::Page { page_id }) = &s.mention {
            if !ids.contains(page_id) {
                ids.push(page_id.clone());
            }
        }
    }
    ids
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableData {
    #[serde(default = "default_true")]
    pub has_column_header: bool,
    #[serde(default)]
    pub has_row_header: bool,
    pub rows: Vec<Vec<Vec<RichTextSpan>>>,
}

fn default_true() -> bool {
    true
}

impl Default for TableData {
    fn default() -> Self {
        Self {
            has_column_header: true,
            has_row_header: false,
            rows: vec![
                vec![
                    vec![RichTextSpan::plain("Column 1")],
                    vec![RichTextSpan::plain("Column 2")],
                    vec![RichTextSpan::plain("Column 3")],
                ],
                vec![
                    vec![RichTextSpan::plain("")],
                    vec![RichTextSpan::plain("")],
                    vec![RichTextSpan::plain("")],
                ],
            ],
        }
    }
}

/// Complete set of Notion-compatible block types and their typed payloads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BlockContent {
    Paragraph {
        #[serde(default)]
        rich_text: Vec<RichTextSpan>,
        #[serde(default)]
        color: NotionColor,
    },
    #[serde(rename = "heading_1")]
    Heading1 {
        #[serde(default)]
        rich_text: Vec<RichTextSpan>,
        #[serde(default)]
        color: NotionColor,
        #[serde(default)]
        is_toggleable: bool,
        #[serde(default)]
        collapsed: bool,
    },
    #[serde(rename = "heading_2")]
    Heading2 {
        #[serde(default)]
        rich_text: Vec<RichTextSpan>,
        #[serde(default)]
        color: NotionColor,
        #[serde(default)]
        is_toggleable: bool,
        #[serde(default)]
        collapsed: bool,
    },
    #[serde(rename = "heading_3")]
    Heading3 {
        #[serde(default)]
        rich_text: Vec<RichTextSpan>,
        #[serde(default)]
        color: NotionColor,
        #[serde(default)]
        is_toggleable: bool,
        #[serde(default)]
        collapsed: bool,
    },
    BulletedList {
        #[serde(default)]
        rich_text: Vec<RichTextSpan>,
        #[serde(default)]
        color: NotionColor,
    },
    NumberedList {
        #[serde(default)]
        rich_text: Vec<RichTextSpan>,
        #[serde(default)]
        color: NotionColor,
    },
    Todo {
        #[serde(default)]
        rich_text: Vec<RichTextSpan>,
        #[serde(default)]
        checked: bool,
        #[serde(default)]
        color: NotionColor,
    },
    Toggle {
        #[serde(default)]
        rich_text: Vec<RichTextSpan>,
        #[serde(default)]
        collapsed: bool,
        #[serde(default)]
        color: NotionColor,
    },
    Quote {
        #[serde(default)]
        rich_text: Vec<RichTextSpan>,
        #[serde(default)]
        color: NotionColor,
    },
    Callout {
        #[serde(default)]
        rich_text: Vec<RichTextSpan>,
        #[serde(default = "default_callout_icon")]
        icon: String,
        #[serde(default = "default_callout_color")]
        color: NotionColor,
    },
    Code {
        #[serde(default)]
        rich_text: Vec<RichTextSpan>,
        #[serde(default = "default_language")]
        language: String,
        #[serde(default)]
        caption: Vec<RichTextSpan>,
    },
    Divider {},
    Image {
        url: String,
        #[serde(default)]
        blob_id: Option<String>,
        #[serde(default)]
        caption: Vec<RichTextSpan>,
        #[serde(default)]
        width_percent: Option<u8>,
    },
    Bookmark {
        url: String,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        description: Option<String>,
        #[serde(default)]
        caption: Vec<RichTextSpan>,
    },
    Equation {
        expression: String,
    },
    Table {
        data: TableData,
    },
    ColumnList {},
    Column {
        #[serde(default = "default_column_ratio")]
        width_ratio: f32,
    },
    TableOfContents {
        #[serde(default)]
        color: NotionColor,
    },
    ChildPage {
        page_id: String,
        title: String,
    },
    ChildDatabase {
        database_id: String,
        title: String,
    },
    /// Notion Synced Block: if `source_block_id` is None, this block is the original synced container;
    /// if `source_block_id` is Some(id), it mirrors the children of the original block live!
    SyncedBlock {
        #[serde(default)]
        source_block_id: Option<String>,
    },
    File {
        name: String,
        url: String,
        #[serde(default)]
        blob_id: Option<String>,
        #[serde(default)]
        mime_type: Option<String>,
        #[serde(default)]
        size_bytes: Option<u64>,
    },
    Embed {
        url: String,
        #[serde(default)]
        caption: Vec<RichTextSpan>,
    },
}

fn default_callout_icon() -> String {
    "💡".to_string()
}

fn default_callout_color() -> NotionColor {
    NotionColor::GrayBg
}

fn default_language() -> String {
    "rust".to_string()
}

fn default_column_ratio() -> f32 {
    0.5
}

impl BlockContent {
    pub fn block_type_name(&self) -> &'static str {
        match self {
            BlockContent::Paragraph { .. } => "paragraph",
            BlockContent::Heading1 { .. } => "heading_1",
            BlockContent::Heading2 { .. } => "heading_2",
            BlockContent::Heading3 { .. } => "heading_3",
            BlockContent::BulletedList { .. } => "bulleted_list",
            BlockContent::NumberedList { .. } => "numbered_list",
            BlockContent::Todo { .. } => "todo",
            BlockContent::Toggle { .. } => "toggle",
            BlockContent::Quote { .. } => "quote",
            BlockContent::Callout { .. } => "callout",
            BlockContent::Code { .. } => "code",
            BlockContent::Divider {} => "divider",
            BlockContent::Image { .. } => "image",
            BlockContent::Bookmark { .. } => "bookmark",
            BlockContent::Equation { .. } => "equation",
            BlockContent::Table { .. } => "table",
            BlockContent::ColumnList {} => "column_list",
            BlockContent::Column { .. } => "column",
            BlockContent::TableOfContents { .. } => "table_of_contents",
            BlockContent::ChildPage { .. } => "child_page",
            BlockContent::ChildDatabase { .. } => "child_database",
            BlockContent::SyncedBlock { .. } => "synced_block",
            BlockContent::File { .. } => "file",
            BlockContent::Embed { .. } => "embed",
        }
    }

    /// Extracts plain searchable text for SQLite FTS5 indexing and snippets.
    pub fn plain_text(&self) -> String {
        match self {
            BlockContent::Paragraph { rich_text, .. }
            | BlockContent::Heading1 { rich_text, .. }
            | BlockContent::Heading2 { rich_text, .. }
            | BlockContent::Heading3 { rich_text, .. }
            | BlockContent::BulletedList { rich_text, .. }
            | BlockContent::NumberedList { rich_text, .. }
            | BlockContent::Todo { rich_text, .. }
            | BlockContent::Toggle { rich_text, .. }
            | BlockContent::Quote { rich_text, .. }
            | BlockContent::Callout { rich_text, .. } => rich_text_to_plain(rich_text),
            BlockContent::Code {
                rich_text, caption, ..
            } => {
                let mut s = rich_text_to_plain(rich_text);
                if !caption.is_empty() {
                    s.push(' ');
                    s.push_str(&rich_text_to_plain(caption));
                }
                s
            }
            BlockContent::Image { caption, url, .. } => {
                let c = rich_text_to_plain(caption);
                if c.is_empty() { url.clone() } else { c }
            }
            BlockContent::Bookmark {
                url,
                title,
                description,
                ..
            } => {
                let mut parts = Vec::new();
                if let Some(t) = title {
                    parts.push(t.as_str());
                }
                if let Some(d) = description {
                    parts.push(d.as_str());
                }
                parts.push(url.as_str());
                parts.join(" ")
            }
            BlockContent::Equation { expression } => expression.clone(),
            BlockContent::Table { data } => data
                .rows
                .iter()
                .flat_map(|row| row.iter().map(|cell| rich_text_to_plain(cell)))
                .collect::<Vec<_>>()
                .join(" "),
            BlockContent::ChildPage { title, .. }
            | BlockContent::ChildDatabase { title, .. } => title.clone(),
            BlockContent::File { name, .. } => name.clone(),
            BlockContent::Embed { url, caption } => {
                let c = rich_text_to_plain(caption);
                if c.is_empty() { url.clone() } else { format!("{c} {url}") }
            }
            BlockContent::Divider {}
            | BlockContent::ColumnList {}
            | BlockContent::Column { .. }
            | BlockContent::TableOfContents { .. }
            | BlockContent::SyncedBlock { .. } => String::new(),
        }
    }

    pub fn mentioned_page_ids(&self) -> Vec<String> {
        match self {
            BlockContent::Paragraph { rich_text, .. }
            | BlockContent::Heading1 { rich_text, .. }
            | BlockContent::Heading2 { rich_text, .. }
            | BlockContent::Heading3 { rich_text, .. }
            | BlockContent::BulletedList { rich_text, .. }
            | BlockContent::NumberedList { rich_text, .. }
            | BlockContent::Todo { rich_text, .. }
            | BlockContent::Toggle { rich_text, .. }
            | BlockContent::Quote { rich_text, .. }
            | BlockContent::Callout { rich_text, .. } => extract_mentioned_page_ids(rich_text),
            BlockContent::ChildPage { page_id, .. } => vec![page_id.clone()],
            BlockContent::Table { data } => {
                let mut out = Vec::new();
                for row in &data.rows {
                    for cell in row {
                        for id in extract_mentioned_page_ids(cell) {
                            if !out.contains(&id) {
                                out.push(id);
                            }
                        }
                    }
                }
                out
            }
            _ => Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub id: String,
    pub workspace_id: String,
    pub page_id: String,
    /// Optional parent block ID (for nested lists, toggles, callouts, columns, synced blocks).
    pub parent_block_id: Option<String>,
    /// Fractional index ordering among siblings with the same `(page_id, parent_block_id)`.
    pub position: String,
    pub content: BlockContent,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub updated_hlc: Hlc,
    #[serde(default)]
    pub field_hlcs: BTreeMap<String, Hlc>,
}

impl Block {
    pub fn new(
        id: String,
        workspace_id: String,
        page_id: String,
        parent_block_id: Option<String>,
        position: String,
        content: BlockContent,
        hlc: Hlc,
    ) -> Self {
        let now = Utc::now();
        let mut field_hlcs = BTreeMap::new();
        for f in ["page_id", "parent_block_id", "position", "content", "deleted_at"] {
            field_hlcs.insert(f.to_string(), hlc.clone());
        }
        Self {
            id,
            workspace_id,
            page_id,
            parent_block_id,
            position,
            content,
            created_at: now,
            updated_at: now,
            deleted_at: None,
            updated_hlc: hlc,
            field_hlcs,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BlockPatch {
    pub page_id: Option<String>,
    pub parent_block_id: Option<Option<String>>,
    pub position: Option<String>,
    pub content: Option<BlockContent>,
}

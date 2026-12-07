use crate::hlc::Hlc;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectOption {
    pub id: String,
    pub name: String,
    #[serde(default = "default_option_color")]
    pub color: String,
}

fn default_option_color() -> String {
    "gray".to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatusCategory {
    Todo,
    InProgress,
    Complete,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusOption {
    pub id: String,
    pub name: String,
    pub color: String,
    pub category: StatusCategory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NumberFormat {
    #[default]
    Plain,
    CurrencyUsd,
    CurrencyEur,
    Percent,
    ProgressBar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RollupFunction {
    CountAll,
    CountValues,
    Sum,
    Average,
    Min,
    Max,
    PercentChecked,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PropertyType {
    Title,
    Text,
    Number {
        #[serde(default)]
        format: NumberFormat,
    },
    Select {
        #[serde(default)]
        options: Vec<SelectOption>,
    },
    MultiSelect {
        #[serde(default)]
        options: Vec<SelectOption>,
    },
    Status {
        #[serde(default)]
        options: Vec<StatusOption>,
    },
    Date,
    Checkbox,
    Url,
    Email,
    Phone,
    Person,
    Relation {
        target_database_id: String,
    },
    Rollup {
        relation_property_id: String,
        target_property_id: String,
        function: RollupFunction,
    },
    Formula {
        expression: String,
    },
    CreatedTime,
    UpdatedTime,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PropertySchema {
    pub id: String,
    pub name: String,
    pub property_type: PropertyType,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default = "default_true")]
    pub visible: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum PropertyValue {
    Title(String),
    Text(String),
    Number(f64),
    Select(Option<String>),
    MultiSelect(Vec<String>),
    Status(Option<String>),
    Date {
        start: String,
        #[serde(default)]
        end: Option<String>,
    },
    Checkbox(bool),
    Url(String),
    Email(String),
    Phone(String),
    Person(Vec<String>),
    Relation(Vec<String>),
    Empty,
}

impl PropertyValue {
    pub fn as_text(&self) -> String {
        match self {
            PropertyValue::Title(s)
            | PropertyValue::Text(s)
            | PropertyValue::Url(s)
            | PropertyValue::Email(s)
            | PropertyValue::Phone(s) => s.clone(),
            PropertyValue::Number(n) => {
                if n.fract() == 0.0 {
                    format!("{}", *n as i64)
                } else {
                    format!("{:.2}", n)
                }
            }
            PropertyValue::Select(opt) | PropertyValue::Status(opt) => {
                opt.clone().unwrap_or_default()
            }
            PropertyValue::MultiSelect(v)
            | PropertyValue::Person(v)
            | PropertyValue::Relation(v) => v.join(", "),
            PropertyValue::Date { start, end } => match end {
                Some(e) => format!("{start} -> {e}"),
                None => start.clone(),
            },
            PropertyValue::Checkbox(b) => if *b { "true" } else { "false" }.to_string(),
            PropertyValue::Empty => String::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            PropertyValue::Empty => true,
            PropertyValue::Title(s)
            | PropertyValue::Text(s)
            | PropertyValue::Url(s)
            | PropertyValue::Email(s)
            | PropertyValue::Phone(s) => s.trim().is_empty(),
            PropertyValue::Select(opt) | PropertyValue::Status(opt) => opt.is_none(),
            PropertyValue::MultiSelect(v)
            | PropertyValue::Person(v)
            | PropertyValue::Relation(v) => v.is_empty(),
            PropertyValue::Date { start, .. } => start.trim().is_empty(),
            PropertyValue::Number(_) | PropertyValue::Checkbox(_) => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewType {
    Table,
    Board,
    Calendar,
    Gallery,
    List,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterCombinator {
    And,
    Or,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterOp {
    Equals,
    NotEquals,
    Contains,
    NotContains,
    GreaterThan,
    GreaterOrEqual,
    LessThan,
    LessOrEqual,
    IsEmpty,
    IsNotEmpty,
    Before,
    After,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FilterCondition {
    pub property_id: String,
    pub op: FilterOp,
    #[serde(default)]
    pub value: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FilterGroup {
    #[serde(default = "default_and")]
    pub combinator: FilterCombinator,
    #[serde(default)]
    pub conditions: Vec<FilterCondition>,
}

fn default_and() -> FilterCombinator {
    FilterCombinator::And
}

impl Default for FilterGroup {
    fn default() -> Self {
        Self {
            combinator: FilterCombinator::And,
            conditions: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortDirection {
    Asc,
    Desc,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SortRule {
    pub property_id: String,
    pub direction: SortDirection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AggregationType {
    None,
    CountAll,
    CountValues,
    CountEmpty,
    CountNotEmpty,
    PercentEmpty,
    PercentNotEmpty,
    Sum,
    Average,
    Min,
    Max,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DatabaseView {
    pub id: String,
    pub name: String,
    pub view_type: ViewType,
    #[serde(default)]
    pub filter: FilterGroup,
    #[serde(default)]
    pub sorts: Vec<SortRule>,
    /// Property ID used to group Kanban Board columns (typically Status or Select).
    #[serde(default)]
    pub group_by: Option<String>,
    /// Property ID used for Calendar view placement (typically Date).
    #[serde(default)]
    pub date_property: Option<String>,
    /// Ordered list of visible property IDs for this view.
    #[serde(default)]
    pub visible_properties: Vec<String>,
    /// Column footer aggregations in Table view: property_id -> AggregationType.
    #[serde(default)]
    pub aggregations: BTreeMap<String, AggregationType>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Database {
    pub id: String,
    pub workspace_id: String,
    /// Optional host page ID if this is an inline database; None if top-level.
    pub page_id: Option<String>,
    pub title: String,
    pub icon: Option<String>,
    pub description: Option<String>,
    pub properties: Vec<PropertySchema>,
    pub views: Vec<DatabaseView>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub updated_hlc: Hlc,
    #[serde(default)]
    pub field_hlcs: BTreeMap<String, Hlc>,
}

impl Database {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: String,
        workspace_id: String,
        page_id: Option<String>,
        title: String,
        icon: Option<String>,
        properties: Vec<PropertySchema>,
        views: Vec<DatabaseView>,
        hlc: Hlc,
    ) -> Self {
        let now = Utc::now();
        let mut field_hlcs = BTreeMap::new();
        for f in [
            "title",
            "icon",
            "description",
            "properties",
            "views",
            "deleted_at",
        ] {
            field_hlcs.insert(f.to_string(), hlc.clone());
        }
        Self {
            id,
            workspace_id,
            page_id,
            title,
            icon,
            description: None,
            properties,
            views,
            created_at: now,
            updated_at: now,
            deleted_at: None,
            updated_hlc: hlc,
            field_hlcs,
        }
    }
}

/// Every row in a Notion Database has typed property cells AND backs a full Notion Page
/// (accessible via `page_id` so users can open any card/row in Side Peek and write blocks inside!).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DatabaseRow {
    pub id: String,
    pub workspace_id: String,
    pub database_id: String,
    pub page_id: String,
    pub position: String,
    pub properties: BTreeMap<String, PropertyValue>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub updated_hlc: Hlc,
    #[serde(default)]
    pub field_hlcs: BTreeMap<String, Hlc>,
}

impl DatabaseRow {
    pub fn new(
        id: String,
        workspace_id: String,
        database_id: String,
        page_id: String,
        position: String,
        properties: BTreeMap<String, PropertyValue>,
        hlc: Hlc,
    ) -> Self {
        let now = Utc::now();
        let mut field_hlcs = BTreeMap::new();
        field_hlcs.insert("position".into(), hlc.clone());
        field_hlcs.insert("deleted_at".into(), hlc.clone());
        for k in properties.keys() {
            field_hlcs.insert(format!("prop:{k}"), hlc.clone());
        }
        Self {
            id,
            workspace_id,
            database_id,
            page_id,
            position,
            properties,
            created_at: now,
            updated_at: now,
            deleted_at: None,
            updated_hlc: hlc,
            field_hlcs,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComputedRow {
    pub row: DatabaseRow,
    /// Computed values for Formula, Rollup, CreatedTime, UpdatedTime properties.
    pub computed: BTreeMap<String, PropertyValue>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueryResult {
    pub database: Database,
    pub view: Option<DatabaseView>,
    pub rows: Vec<ComputedRow>,
    pub total_count: usize,
    /// Property ID -> computed aggregation label/value.
    pub aggregations: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DatabasePatch {
    pub title: Option<String>,
    pub icon: Option<Option<String>>,
    pub description: Option<Option<String>>,
    pub properties: Option<Vec<PropertySchema>>,
    pub views: Option<Vec<DatabaseView>>,
}

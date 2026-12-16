use notra_core::markdown::{parse_inline_markdown, parse_markdown_to_blocks};
use notra_core::{
    dispatch_command, Block, BlockContent, CreateBlockInput, Database, NotionColor, NotraCommand,
    NotraEngine, NotraResponse, Page, PageBreadcrumb, PagePatch, PropertyType, PropertyValue,
    RichTextSpan, Workspace,
};
use notra_storage_sqlite::SqliteStore;
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub const DEFAULT_DESKTOP_LIVE_URL: &str = "http://127.0.0.1:47291";

pub fn resolve_default_db_path() -> anyhow::Result<PathBuf> {
    let local = PathBuf::from("./data/notra.db");
    if local.exists() {
        return Ok(local);
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        let desktop_db = notra_storage_sqlite::desktop_db_path()?;
        if desktop_db.exists() || !std::path::Path::new("./Cargo.toml").exists() {
            return Ok(desktop_db);
        }
    }
    Ok(local)
}

#[derive(Clone)]
pub enum NotraBackend {
    Local(Arc<NotraEngine>),
    Remote {
        base_url: String,
        http: reqwest::Client,
    },
}

impl NotraBackend {
    pub async fn connect(
        db: Option<PathBuf>,
        server: Option<String>,
        live: bool,
    ) -> anyhow::Result<Self> {
        if let Some(url) = server {
            return Self::remote(url);
        }
        if live {
            return Self::remote(DEFAULT_DESKTOP_LIVE_URL.to_string());
        }

        let db_path = match db {
            Some(path) => path,
            None => resolve_default_db_path()?,
        };
        let store = Arc::new(SqliteStore::open(&db_path)?);
        let engine = NotraEngine::new(store, None, None).await?;
        Ok(Self::Local(Arc::new(engine)))
    }

    pub fn remote(url: String) -> anyhow::Result<Self> {
        let trimmed = url.trim().trim_end_matches('/').to_string();
        if trimmed.is_empty() {
            anyhow::bail!("--server URL cannot be empty.");
        }
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()?;
        Ok(Self::Remote {
            base_url: trimmed,
            http,
        })
    }

    pub async fn export_backup(&self) -> anyhow::Result<Vec<u8>> {
        match self {
            Self::Local(engine) => Ok(engine.export_backup().await?),
            Self::Remote { base_url, http } => Ok(http
                .get(format!("{base_url}/api/v1/backup"))
                .send()
                .await?
                .error_for_status()?
                .bytes()
                .await?
                .to_vec()),
        }
    }

    pub async fn restore_backup(&self, bytes: Vec<u8>) -> anyhow::Result<String> {
        match self {
            Self::Local(engine) => Ok(engine.restore_backup(&bytes).await?),
            Self::Remote { base_url, http } => {
                let response: NotraResponse = http
                    .post(format!("{base_url}/api/v1/backup"))
                    .header("Content-Type", "application/octet-stream")
                    .body(bytes)
                    .send()
                    .await?
                    .error_for_status()?
                    .json()
                    .await?;
                if !response.ok {
                    anyhow::bail!(
                        "{}",
                        response.error.unwrap_or_else(|| "Restore failed".into())
                    );
                }
                Ok(response
                    .data
                    .and_then(|v| v["recovery_file"].as_str().map(str::to_string))
                    .ok_or_else(|| anyhow::anyhow!("Restore response omitted the recovery file"))?)
            }
        }
    }

    pub async fn dispatch_raw(&self, cmd: NotraCommand) -> anyhow::Result<serde_json::Value> {
        match self {
            Self::Local(engine) => {
                let resp = dispatch_command(engine, cmd).await;
                if resp.ok {
                    Ok(resp.data.unwrap_or(serde_json::Value::Null))
                } else {
                    anyhow::bail!(
                        "{}",
                        resp.error
                            .unwrap_or_else(|| "Notra command failed".to_string())
                    )
                }
            }
            Self::Remote { base_url, http } => {
                let endpoint = format!("{base_url}/api/v1/dispatch");
                let res = http.post(&endpoint).header("X-Notra-Client", "1").json(&cmd).send().await.map_err(|e| {
                    anyhow::anyhow!(
                        "Could not reach Notra HTTP server at {base_url}: {e}. Ensure `notra-server` or `Notra.app` is running, or omit --live/--server to use local SQLite."
                    )
                })?;
                let status = res.status();
                let text = res.text().await?;
                if !status.is_success() {
                    anyhow::bail!("Notra HTTP server returned {status}: {text}");
                }
                let resp: NotraResponse = serde_json::from_str(&text)?;
                if resp.ok {
                    Ok(resp.data.unwrap_or(serde_json::Value::Null))
                } else {
                    anyhow::bail!(
                        "{}",
                        resp.error
                            .unwrap_or_else(|| "Remote command failed".to_string())
                    )
                }
            }
        }
    }

    pub async fn dispatch_typed<T: DeserializeOwned>(
        &self,
        cmd: NotraCommand,
    ) -> anyhow::Result<T> {
        let val = self.dispatch_raw(cmd).await?;
        Ok(serde_json::from_value(val)?)
    }

    pub async fn dispatch_json_value(
        &self,
        cmd_value: serde_json::Value,
    ) -> anyhow::Result<serde_json::Value> {
        let cmd: NotraCommand = serde_json::from_value(cmd_value).map_err(|e| {
            anyhow::anyhow!(
                "Invalid NotraCommand payload: {e}. Run `notra api ls` to inspect valid commands and argument schemas."
            )
        })?;
        self.dispatch_raw(cmd).await
    }

    pub async fn resolve_workspace_id(&self, explicit: Option<&str>) -> anyhow::Result<String> {
        let mut workspaces: Vec<Workspace> =
            self.dispatch_typed(NotraCommand::ListWorkspaces).await?;
        if workspaces.is_empty() {
            let ws: Workspace = self.dispatch_typed(NotraCommand::EnsureSeeded).await?;
            workspaces.push(ws);
        }

        let Some(query) = explicit.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(workspaces[0].id.clone());
        };

        if let Some(ws) = workspaces.iter().find(|w| w.id == query) {
            return Ok(ws.id.clone());
        }
        let name_matches: Vec<&Workspace> = workspaces
            .iter()
            .filter(|w| w.name.eq_ignore_ascii_case(query))
            .collect();
        if name_matches.len() == 1 {
            return Ok(name_matches[0].id.clone());
        }
        if name_matches.len() > 1 {
            anyhow::bail!(
                "Multiple workspaces match '{query}'. Pass an explicit workspace ID from `notra workspace ls`."
            );
        }

        let prefix_matches: Vec<&Workspace> = workspaces
            .iter()
            .filter(|w| w.id.starts_with(query))
            .collect();
        if prefix_matches.len() == 1 {
            return Ok(prefix_matches[0].id.clone());
        }

        anyhow::bail!(
            "Workspace '{query}' not found. Run `notra workspace ls` to see available workspaces."
        )
    }

    pub async fn resolve_page_id(
        &self,
        workspace_id: &str,
        id_or_title: &str,
        allow_deleted: bool,
    ) -> anyhow::Result<String> {
        let needle = id_or_title.trim();
        if needle.is_empty() {
            anyhow::bail!("Page identifier or title cannot be empty.");
        }

        let all_pages: Vec<Page> = self
            .dispatch_typed(NotraCommand::ListPages {
                workspace_id: workspace_id.to_string(),
                include_deleted: true,
            })
            .await?;

        let active: Vec<&Page> = all_pages
            .iter()
            .filter(|p| p.deleted_at.is_none())
            .collect();
        let pool: Vec<&Page> = if allow_deleted {
            all_pages.iter().collect()
        } else {
            active.clone()
        };

        if let Some(p) = all_pages.iter().find(|p| p.id == needle) {
            if allow_deleted || p.deleted_at.is_none() {
                return Ok(p.id.clone());
            }
        }

        let prefix_matches: Vec<&Page> = pool
            .iter()
            .copied()
            .filter(|p| p.id.starts_with(needle))
            .collect();
        if prefix_matches.len() == 1 {
            return Ok(prefix_matches[0].id.clone());
        }
        if prefix_matches.len() > 1 {
            anyhow::bail!(
                "Page ID prefix '{needle}' is ambiguous ({} matches). Provide a longer ID.",
                prefix_matches.len()
            );
        }

        let exact_title: Vec<&Page> = pool
            .iter()
            .copied()
            .filter(|p| p.title.eq_ignore_ascii_case(needle))
            .collect();
        if exact_title.len() == 1 {
            return Ok(exact_title[0].id.clone());
        }
        if exact_title.len() > 1 {
            let ids: Vec<String> = exact_title
                .iter()
                .map(|p| format!("{} ({})", p.title, p.id))
                .collect();
            anyhow::bail!(
                "Multiple pages share the title '{needle}': {}. Pass an explicit page ID.",
                ids.join(", ")
            );
        }

        let lower = needle.to_lowercase();
        let partial: Vec<&Page> = pool
            .iter()
            .copied()
            .filter(|p| p.title.to_lowercase().contains(&lower))
            .collect();
        if partial.len() == 1 {
            return Ok(partial[0].id.clone());
        }
        if partial.len() > 1 {
            let names: Vec<String> = partial
                .iter()
                .take(5)
                .map(|p| format!("'{}' ({})", p.title, p.id))
                .collect();
            anyhow::bail!(
                "Ambiguous page query '{needle}' matched {} pages: {}. Pass an exact title or UUID.",
                partial.len(),
                names.join(", ")
            );
        }

        anyhow::bail!(
            "Page '{needle}' not found in workspace. Run `notra page ls` to list available pages."
        )
    }

    pub async fn resolve_database_id(
        &self,
        workspace_id: &str,
        id_or_title: &str,
    ) -> anyhow::Result<String> {
        let needle = id_or_title.trim();
        if needle.is_empty() {
            anyhow::bail!("Database identifier or title cannot be empty.");
        }

        let dbs: Vec<Database> = self
            .dispatch_typed(NotraCommand::ListDatabases {
                workspace_id: workspace_id.to_string(),
            })
            .await?;

        if let Some(db) = dbs.iter().find(|d| d.id == needle) {
            return Ok(db.id.clone());
        }

        let prefix_matches: Vec<&Database> =
            dbs.iter().filter(|d| d.id.starts_with(needle)).collect();
        if prefix_matches.len() == 1 {
            return Ok(prefix_matches[0].id.clone());
        }

        let exact: Vec<&Database> = dbs
            .iter()
            .filter(|d| d.title.eq_ignore_ascii_case(needle))
            .collect();
        if exact.len() == 1 {
            return Ok(exact[0].id.clone());
        }
        if exact.len() > 1 {
            let ids: Vec<String> = exact
                .iter()
                .map(|d| format!("{} ({})", d.title, d.id))
                .collect();
            anyhow::bail!(
                "Multiple databases match '{needle}': {}. Pass an explicit database ID.",
                ids.join(", ")
            );
        }

        let lower = needle.to_lowercase();
        let partial: Vec<&Database> = dbs
            .iter()
            .filter(|d| d.title.to_lowercase().contains(&lower))
            .collect();
        if partial.len() == 1 {
            return Ok(partial[0].id.clone());
        }
        if partial.len() > 1 {
            let names: Vec<String> = partial
                .iter()
                .map(|d| format!("'{}' ({})", d.title, d.id))
                .collect();
            anyhow::bail!(
                "Database query '{needle}' is ambiguous: {}. Pass an explicit ID.",
                names.join(", ")
            );
        }

        // Fall back to resolving a host page that owns a single inline database
        if let Ok(host_page_id) = self.resolve_page_id(workspace_id, needle, false).await {
            let hosted: Vec<&Database> = dbs
                .iter()
                .filter(|d| d.page_id.as_deref() == Some(host_page_id.as_str()))
                .collect();
            if hosted.len() == 1 {
                return Ok(hosted[0].id.clone());
            }
        }

        anyhow::bail!(
            "Database '{needle}' not found. Run `notra db ls` to inspect available databases."
        )
    }

    pub async fn coerce_properties(
        &self,
        database_id: &str,
        entries: &[(String, serde_json::Value)],
    ) -> anyhow::Result<BTreeMap<String, PropertyValue>> {
        let db: Database = self
            .dispatch_typed(NotraCommand::GetDatabase {
                database_id: database_id.to_string(),
            })
            .await?;

        let mut out = BTreeMap::new();
        for (raw_key, raw_val) in entries {
            let prop = db
                .properties
                .iter()
                .find(|p| p.id == *raw_key || p.name.eq_ignore_ascii_case(raw_key))
                .ok_or_else(|| {
                    let available: Vec<String> = db
                        .properties
                        .iter()
                        .map(|p| format!("{} ({})", p.name, p.id))
                        .collect();
                    anyhow::anyhow!(
                        "Unknown property '{}' on database '{}'. Available properties: {}",
                        raw_key,
                        db.title,
                        available.join(", ")
                    )
                })?;

            let coerced = coerce_property_value(&prop.name, &prop.property_type, raw_val)?;
            out.insert(prop.id.clone(), coerced);
        }
        Ok(out)
    }

    pub async fn replace_page_markdown(
        &self,
        page_id: &str,
        markdown: &str,
        keep_title: bool,
    ) -> anyhow::Result<PageBundleSummary> {
        let (extracted_title, mut new_blocks) = parse_markdown_to_blocks(markdown);
        if keep_title {
            if let Some(h1) = extracted_title {
                new_blocks.insert(
                    0,
                    BlockContent::Heading1 {
                        rich_text: parse_inline_markdown(&h1),
                        color: NotionColor::Default,
                        is_toggleable: false,
                        collapsed: false,
                    },
                );
            }
        } else if let Some(next_title) = extracted_title {
            let _: Page = self
                .dispatch_typed(NotraCommand::UpdatePage {
                    page_id: page_id.to_string(),
                    patch: PagePatch {
                        title: Some(next_title),
                        ..Default::default()
                    },
                })
                .await?;
        }

        let existing: Vec<Block> = self
            .dispatch_typed(NotraCommand::ListBlocks {
                page_id: page_id.to_string(),
            })
            .await?;
        for b in existing.iter().rev() {
            if b.deleted_at.is_none() {
                let _: serde_json::Value = self
                    .dispatch_raw(NotraCommand::DeleteBlock {
                        block_id: b.id.clone(),
                    })
                    .await?;
            }
        }

        let mut after_id: Option<String> = None;
        let mut created = Vec::with_capacity(new_blocks.len());
        for content in new_blocks {
            let blk: Block = self
                .dispatch_typed(NotraCommand::CreateBlock(CreateBlockInput {
                    page_id: page_id.to_string(),
                    parent_block_id: None,
                    after_block_id: after_id.take(),
                    before_block_id: None,
                    content,
                }))
                .await?;
            after_id = Some(blk.id.clone());
            created.push(blk);
        }

        let bundle = self.fetch_page_bundle(page_id).await?;
        Ok(PageBundleSummary {
            page: bundle.page,
            blocks_count: created.len(),
        })
    }

    pub async fn append_page_markdown(
        &self,
        page_id: &str,
        markdown: &str,
    ) -> anyhow::Result<Vec<Block>> {
        let (extracted_title, mut new_blocks) = parse_markdown_to_blocks(markdown);
        if let Some(h1) = extracted_title {
            new_blocks.insert(
                0,
                BlockContent::Heading1 {
                    rich_text: parse_inline_markdown(&h1),
                    color: NotionColor::Default,
                    is_toggleable: false,
                    collapsed: false,
                },
            );
        }

        let existing: Vec<Block> = self
            .dispatch_typed(NotraCommand::ListBlocks {
                page_id: page_id.to_string(),
            })
            .await?;
        let mut after_id = existing
            .iter()
            .rev()
            .find(|b| b.deleted_at.is_none() && b.parent_block_id.is_none())
            .map(|b| b.id.clone());

        let mut created = Vec::with_capacity(new_blocks.len());
        for content in new_blocks {
            let blk: Block = self
                .dispatch_typed(NotraCommand::CreateBlock(CreateBlockInput {
                    page_id: page_id.to_string(),
                    parent_block_id: None,
                    after_block_id: after_id.take(),
                    before_block_id: None,
                    content,
                }))
                .await?;
            after_id = Some(blk.id.clone());
            created.push(blk);
        }
        Ok(created)
    }

    pub async fn edit_page_markdown(
        &self,
        page_id: &str,
        old_text: &str,
        new_text: &str,
        replace_all: bool,
    ) -> anyhow::Result<PageBundleSummary> {
        if old_text.is_empty() {
            anyhow::bail!("--replace-old cannot be empty.");
        }
        let exported = self
            .dispatch_raw(NotraCommand::ExportPageMarkdown {
                page_id: page_id.to_string(),
            })
            .await?;
        let current_md = exported["markdown"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Unexpected ExportPageMarkdown response"))?;

        let matches = current_md.matches(old_text).count();
        if matches == 0 {
            anyhow::bail!(
                "Could not find target text in page Markdown. Run `notra page get {page_id}` to inspect current Markdown before editing."
            );
        }
        if matches > 1 && !replace_all {
            anyhow::bail!(
                "Target text matched {matches} times in page Markdown. Provide more surrounding context or pass --replace-all."
            );
        }

        let updated_md = if replace_all {
            current_md.replace(old_text, new_text)
        } else {
            current_md.replacen(old_text, new_text, 1)
        };
        self.replace_page_markdown(page_id, &updated_md, false)
            .await
    }

    pub async fn fetch_page_bundle(&self, page_id: &str) -> anyhow::Result<PageBundleView> {
        self.dispatch_typed(NotraCommand::GetPageBundle {
            page_id: page_id.to_string(),
        })
        .await
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PageBundleView {
    pub page: Page,
    pub blocks: Vec<Block>,
    pub breadcrumbs: Vec<PageBreadcrumb>,
    pub backlinks: Vec<notra_core::BacklinkInfo>,
    pub comments: Vec<notra_core::Comment>,
    pub inline_databases: Vec<Database>,
    pub word_count: usize,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct PageBundleSummary {
    pub page: Page,
    pub blocks_count: usize,
}

pub fn parse_kv_arg(raw: &str) -> anyhow::Result<(String, serde_json::Value)> {
    let Some((k, v)) = raw.split_once('=') else {
        anyhow::bail!(
            "Invalid property assignment '{raw}'. Expected `Key=Value` (e.g., `-p Status=\"In progress\"`)."
        );
    };
    let key = k.trim();
    if key.is_empty() {
        anyhow::bail!("Property key cannot be empty in '{raw}'.");
    }
    let val_trimmed = v.trim();
    let val = if val_trimmed.is_empty() {
        serde_json::Value::String(String::new())
    } else if val_trimmed.starts_with('{')
        || val_trimmed.starts_with('[')
        || val_trimmed == "true"
        || val_trimmed == "false"
        || val_trimmed == "null"
    {
        serde_json::from_str(val_trimmed)
            .unwrap_or_else(|_| serde_json::Value::String(val_trimmed.to_string()))
    } else if val_trimmed.parse::<f64>().is_ok() {
        serde_json::from_str(val_trimmed)
            .unwrap_or_else(|_| serde_json::Value::String(val_trimmed.to_string()))
    } else {
        serde_json::Value::String(v.to_string())
    };
    Ok((key.to_string(), val))
}

fn value_as_string(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn value_as_string_list(v: &serde_json::Value) -> Vec<String> {
    match v {
        serde_json::Value::Array(arr) => arr
            .iter()
            .map(value_as_string)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        serde_json::Value::Null => Vec::new(),
        other => value_as_string(other)
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect(),
    }
}

fn coerce_property_value(
    prop_name: &str,
    prop_type: &PropertyType,
    raw_val: &serde_json::Value,
) -> anyhow::Result<PropertyValue> {
    if raw_val.is_object() && raw_val.get("type").is_some() {
        if let Ok(pv) = serde_json::from_value::<PropertyValue>(raw_val.clone()) {
            return Ok(pv);
        }
    }
    if raw_val.is_null() {
        return Ok(PropertyValue::Empty);
    }

    match prop_type {
        PropertyType::Title => Ok(PropertyValue::Title(value_as_string(raw_val))),
        PropertyType::Text => Ok(PropertyValue::Text(value_as_string(raw_val))),
        PropertyType::Url => Ok(PropertyValue::Url(value_as_string(raw_val))),
        PropertyType::Email => Ok(PropertyValue::Email(value_as_string(raw_val))),
        PropertyType::Phone => Ok(PropertyValue::Phone(value_as_string(raw_val))),
        PropertyType::Number { .. } => match raw_val {
            serde_json::Value::Number(n) => n
                .as_f64()
                .map(PropertyValue::Number)
                .ok_or_else(|| anyhow::anyhow!("Invalid number for property '{prop_name}'.")),
            serde_json::Value::String(s) if s.trim().is_empty() => Ok(PropertyValue::Empty),
            serde_json::Value::String(s) => {
                let parsed: f64 = s.trim().parse().map_err(|_| {
                    anyhow::anyhow!("Property '{prop_name}' expects a number, got '{s}'.")
                })?;
                Ok(PropertyValue::Number(parsed))
            }
            _ => anyhow::bail!("Property '{prop_name}' expects a number."),
        },
        PropertyType::Checkbox => match raw_val {
            serde_json::Value::Bool(b) => Ok(PropertyValue::Checkbox(*b)),
            serde_json::Value::Number(n) => Ok(PropertyValue::Checkbox(n.as_f64() != Some(0.0))),
            serde_json::Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" | "y" | "on" => Ok(PropertyValue::Checkbox(true)),
                "false" | "0" | "no" | "n" | "off" => Ok(PropertyValue::Checkbox(false)),
                _ => anyhow::bail!(
                    "Property '{prop_name}' expects a boolean (`true`/`false`), got '{s}'."
                ),
            },
            _ => anyhow::bail!("Property '{prop_name}' expects a boolean."),
        },
        PropertyType::Select { options } => {
            let s = value_as_string(raw_val).trim().to_string();
            if s.is_empty() {
                return Ok(PropertyValue::Select(None));
            }
            if options.is_empty() {
                return Ok(PropertyValue::Select(Some(s)));
            }
            if let Some(opt) = options
                .iter()
                .find(|o| o.name.eq_ignore_ascii_case(&s) || o.id.eq_ignore_ascii_case(&s))
            {
                return Ok(PropertyValue::Select(Some(opt.name.clone())));
            }
            let valid: Vec<&str> = options.iter().map(|o| o.name.as_str()).collect();
            anyhow::bail!(
                "Invalid select option '{s}' for '{prop_name}'. Valid options: {}",
                valid.join(", ")
            )
        }
        PropertyType::Status { options } => {
            let s = value_as_string(raw_val).trim().to_string();
            if s.is_empty() {
                return Ok(PropertyValue::Status(None));
            }
            if options.is_empty() {
                return Ok(PropertyValue::Status(Some(s)));
            }
            if let Some(opt) = options
                .iter()
                .find(|o| o.name.eq_ignore_ascii_case(&s) || o.id.eq_ignore_ascii_case(&s))
            {
                return Ok(PropertyValue::Status(Some(opt.name.clone())));
            }
            let valid: Vec<&str> = options.iter().map(|o| o.name.as_str()).collect();
            anyhow::bail!(
                "Invalid status '{s}' for '{prop_name}'. Valid statuses: {}",
                valid.join(", ")
            )
        }
        PropertyType::MultiSelect { .. } => {
            Ok(PropertyValue::MultiSelect(value_as_string_list(raw_val)))
        }
        PropertyType::Person => Ok(PropertyValue::Person(value_as_string_list(raw_val))),
        PropertyType::Relation { .. } => Ok(PropertyValue::Relation(value_as_string_list(raw_val))),
        PropertyType::Date => {
            if let Some(obj) = raw_val.as_object() {
                let start = obj
                    .get("start")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow::anyhow!("Date object for '{prop_name}' needs `start`."))?
                    .to_string();
                let end = obj
                    .get("end")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string);
                return Ok(PropertyValue::Date { start, end });
            }
            let s = value_as_string(raw_val).trim().to_string();
            if s.is_empty() {
                return Ok(PropertyValue::Empty);
            }
            if let Some((a, b)) = s.split_once("->").or_else(|| s.split_once("..")) {
                return Ok(PropertyValue::Date {
                    start: a.trim().to_string(),
                    end: Some(b.trim().to_string()),
                });
            }
            Ok(PropertyValue::Date {
                start: s,
                end: None,
            })
        }
        PropertyType::Formula { .. }
        | PropertyType::Rollup { .. }
        | PropertyType::CreatedTime
        | PropertyType::UpdatedTime => {
            anyhow::bail!(
                "Property '{prop_name}' is computed/read-only and cannot be set directly."
            )
        }
    }
}

pub fn build_block_content(
    block_type: &str,
    text: Option<String>,
    language: Option<String>,
    icon: Option<String>,
    checked: bool,
) -> anyhow::Result<BlockContent> {
    let raw = text.unwrap_or_default();
    let rich_text = if raw.is_empty() {
        Vec::new()
    } else {
        parse_inline_markdown(&raw)
    };

    match block_type.trim().to_ascii_lowercase().as_str() {
        "paragraph" | "p" | "text" => Ok(BlockContent::Paragraph {
            rich_text,
            color: NotionColor::Default,
        }),
        "heading_1" | "heading1" | "h1" => Ok(BlockContent::Heading1 {
            rich_text,
            color: NotionColor::Default,
            is_toggleable: false,
            collapsed: false,
        }),
        "heading_2" | "heading2" | "h2" => Ok(BlockContent::Heading2 {
            rich_text,
            color: NotionColor::Default,
            is_toggleable: false,
            collapsed: false,
        }),
        "heading_3" | "heading3" | "h3" => Ok(BlockContent::Heading3 {
            rich_text,
            color: NotionColor::Default,
            is_toggleable: false,
            collapsed: false,
        }),
        "bulleted_list" | "bullet" | "ul" => Ok(BlockContent::BulletedList {
            rich_text,
            color: NotionColor::Default,
        }),
        "numbered_list" | "numbered" | "ol" => Ok(BlockContent::NumberedList {
            rich_text,
            color: NotionColor::Default,
        }),
        "todo" | "checkbox" | "task" => Ok(BlockContent::Todo {
            rich_text,
            checked,
            color: NotionColor::Default,
        }),
        "toggle" => Ok(BlockContent::Toggle {
            rich_text,
            collapsed: false,
            color: NotionColor::Default,
        }),
        "quote" | "blockquote" => Ok(BlockContent::Quote {
            rich_text,
            color: NotionColor::Default,
        }),
        "callout" => Ok(BlockContent::Callout {
            rich_text,
            icon: icon.unwrap_or_else(|| "💡".to_string()),
            color: NotionColor::GrayBg,
        }),
        "code" => Ok(BlockContent::Code {
            rich_text: if raw.is_empty() {
                Vec::new()
            } else {
                vec![RichTextSpan::plain(raw)]
            },
            language: language.unwrap_or_else(|| "plain".to_string()),
            caption: Vec::new(),
        }),
        "divider" | "hr" => Ok(BlockContent::Divider {}),
        other => anyhow::bail!(
            "Unsupported block type '{other}'. Supported: paragraph, heading_1, heading_2, heading_3, bulleted_list, numbered_list, todo, toggle, quote, callout, code, divider."
        ),
    }
}

pub fn property_type_name(pt: &PropertyType) -> &'static str {
    match pt {
        PropertyType::Title => "title",
        PropertyType::Text => "text",
        PropertyType::Number { .. } => "number",
        PropertyType::Select { .. } => "select",
        PropertyType::MultiSelect { .. } => "multi_select",
        PropertyType::Status { .. } => "status",
        PropertyType::Date => "date",
        PropertyType::Checkbox => "checkbox",
        PropertyType::Url => "url",
        PropertyType::Email => "email",
        PropertyType::Phone => "phone",
        PropertyType::Person => "person",
        PropertyType::Relation { .. } => "relation",
        PropertyType::Rollup { .. } => "rollup",
        PropertyType::Formula { .. } => "formula",
        PropertyType::CreatedTime => "created_time",
        PropertyType::UpdatedTime => "updated_time",
    }
}

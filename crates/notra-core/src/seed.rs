//! Curated Built-in Notion Templates and Rich Demo Starter Workspace Seeder.

use crate::engine::{CreateBlockInput, CreateDatabaseInput, CreatePageInput, NotraEngine};
use crate::error::Result;
use crate::model::*;
use std::collections::BTreeMap;

pub fn builtin_templates() -> Vec<TemplateSpec> {
    vec![
        TemplateSpec {
            id: "tmpl_meeting_notes".into(),
            name: "Meeting Notes".into(),
            category: "Work".into(),
            description: "Structured agenda, attendees, discussion notes, and tracked action items.".into(),
            icon: Some(PageIcon::Emoji { emoji: "🗓️".into() }),
            cover: Some(PageCover::Gradient {
                css: "linear-gradient(120deg, #e0c3fc 0%, #8ec5fc 100%)".into(),
            }),
            style: PageStyle::default(),
            is_builtin: true,
            blocks: vec![
                TemplateBlockSpec {
                    content: BlockContent::Callout {
                        rich_text: vec![
                            RichTextSpan::bold("Meeting Context: "),
                            RichTextSpan::plain("Date, Facilitator, Attendees, and Goal."),
                        ],
                        icon: "📌".into(),
                        color: NotionColor::GrayBg,
                    },
                    children: vec![],
                },
                TemplateBlockSpec {
                    content: BlockContent::Heading2 {
                        rich_text: vec![RichTextSpan::plain("Agenda")],
                        color: NotionColor::Default,
                        is_toggleable: false,
                        collapsed: false,
                    },
                    children: vec![],
                },
                TemplateBlockSpec {
                    content: BlockContent::NumberedList {
                        rich_text: vec![RichTextSpan::plain("Review key metrics & milestones")],
                        color: NotionColor::Default,
                    },
                    children: vec![],
                },
                TemplateBlockSpec {
                    content: BlockContent::NumberedList {
                        rich_text: vec![RichTextSpan::plain("Unblock engineering & design dependencies")],
                        color: NotionColor::Default,
                    },
                    children: vec![],
                },
                TemplateBlockSpec {
                    content: BlockContent::Heading2 {
                        rich_text: vec![RichTextSpan::plain("Action Items")],
                        color: NotionColor::Default,
                        is_toggleable: false,
                        collapsed: false,
                    },
                    children: vec![],
                },
                TemplateBlockSpec {
                    content: BlockContent::Todo {
                        rich_text: vec![RichTextSpan::plain("Send follow-up summary to team")],
                        checked: false,
                        color: NotionColor::Default,
                    },
                    children: vec![],
                },
                TemplateBlockSpec {
                    content: BlockContent::Todo {
                        rich_text: vec![RichTextSpan::plain("Schedule next sprint review")],
                        checked: false,
                        color: NotionColor::Default,
                    },
                    children: vec![],
                },
            ],
        },
        TemplateSpec {
            id: "tmpl_engineering_rfc".into(),
            name: "Engineering RFC / Design Doc".into(),
            category: "Engineering".into(),
            description: "Technical architecture proposal with problem statement, trade-offs, and rollout plan.".into(),
            icon: Some(PageIcon::Emoji { emoji: "📐".into() }),
            cover: Some(PageCover::Gradient {
                css: "linear-gradient(120deg, #d4fc79 0%, #96e6a1 100%)".into(),
            }),
            style: PageStyle::default(),
            is_builtin: true,
            blocks: vec![
                TemplateBlockSpec {
                    content: BlockContent::TableOfContents {
                        color: NotionColor::Default,
                    },
                    children: vec![],
                },
                TemplateBlockSpec {
                    content: BlockContent::Heading2 {
                        rich_text: vec![RichTextSpan::plain("1. Problem Statement")],
                        color: NotionColor::Default,
                        is_toggleable: false,
                        collapsed: false,
                    },
                    children: vec![],
                },
                TemplateBlockSpec {
                    content: BlockContent::Paragraph {
                        rich_text: vec![RichTextSpan::plain(
                            "Describe the technical problem, constraints, and why solving it matters now.",
                        )],
                        color: NotionColor::Default,
                    },
                    children: vec![],
                },
                TemplateBlockSpec {
                    content: BlockContent::Heading2 {
                        rich_text: vec![RichTextSpan::plain("2. Proposed Architecture")],
                        color: NotionColor::Default,
                        is_toggleable: false,
                        collapsed: false,
                    },
                    children: vec![],
                },
                TemplateBlockSpec {
                    content: BlockContent::Code {
                        rich_text: vec![RichTextSpan::plain(
                            "pub trait StorageBackend: Send + Sync {\n    async fn commit(&self, op: SyncOp) -> Result<()>;\n}",
                        )],
                        language: "rust".into(),
                        caption: vec![RichTextSpan::plain("Core interface contract")],
                    },
                    children: vec![],
                },
                TemplateBlockSpec {
                    content: BlockContent::Heading2 {
                        rich_text: vec![RichTextSpan::plain("3. Trade-offs & Alternatives")],
                        color: NotionColor::Default,
                        is_toggleable: false,
                        collapsed: false,
                    },
                    children: vec![],
                },
                TemplateBlockSpec {
                    content: BlockContent::Table {
                        data: TableData {
                            has_column_header: true,
                            has_row_header: false,
                            rows: vec![
                                vec![
                                    vec![RichTextSpan::bold("Option")],
                                    vec![RichTextSpan::bold("Pros")],
                                    vec![RichTextSpan::bold("Cons")],
                                ],
                                vec![
                                    vec![RichTextSpan::plain("Local SQLite + Neon HLC Sync")],
                                    vec![RichTextSpan::plain("Instant offline edits, SQL-queryable cloud")],
                                    vec![RichTextSpan::plain("Requires conflict merge semantics")],
                                ],
                            ],
                        },
                    },
                    children: vec![],
                },
            ],
        },
        TemplateSpec {
            id: "tmpl_weekly_planner".into(),
            name: "Weekly Planner".into(),
            category: "Personal".into(),
            description: "Plan weekly goals, daily priorities, and end-of-week reflections.".into(),
            icon: Some(PageIcon::Emoji { emoji: "☀️".into() }),
            cover: Some(PageCover::Gradient {
                css: "linear-gradient(120deg, #f6d365 0%, #fda085 100%)".into(),
            }),
            style: PageStyle::default(),
            is_builtin: true,
            blocks: vec![
                TemplateBlockSpec {
                    content: BlockContent::Callout {
                        rich_text: vec![RichTextSpan::plain(
                            "Top 3 outcomes that would make this week a huge win.",
                        )],
                        icon: "🎯".into(),
                        color: NotionColor::YellowBg,
                    },
                    children: vec![],
                },
                TemplateBlockSpec {
                    content: BlockContent::Heading2 {
                        rich_text: vec![RichTextSpan::plain("Weekly Focus")],
                        color: NotionColor::Default,
                        is_toggleable: false,
                        collapsed: false,
                    },
                    children: vec![],
                },
                TemplateBlockSpec {
                    content: BlockContent::Todo {
                        rich_text: vec![RichTextSpan::plain("Deep work block #1")],
                        checked: false,
                        color: NotionColor::Default,
                    },
                    children: vec![],
                },
                TemplateBlockSpec {
                    content: BlockContent::Todo {
                        rich_text: vec![RichTextSpan::plain("Deep work block #2")],
                        checked: false,
                        color: NotionColor::Default,
                    },
                    children: vec![],
                },
                TemplateBlockSpec {
                    content: BlockContent::Toggle {
                        rich_text: vec![RichTextSpan::bold("Friday Reflection")],
                        collapsed: false,
                        color: NotionColor::Default,
                    },
                    children: vec![TemplateBlockSpec {
                        content: BlockContent::Paragraph {
                            rich_text: vec![RichTextSpan::plain(
                                "What went well? What will I improve next week?",
                            )],
                            color: NotionColor::Default,
                        },
                        children: vec![],
                    }],
                },
            ],
        },
        TemplateSpec {
            id: "tmpl_reading_notes".into(),
            name: "Book & Paper Notes".into(),
            category: "Knowledge".into(),
            description: "Capture quotes, key takeaways, and evergreen concepts with backlinks.".into(),
            icon: Some(PageIcon::Emoji { emoji: "📚".into() }),
            cover: Some(PageCover::Gradient {
                css: "linear-gradient(120deg, #fdfbfb 0%, #ebedee 100%)".into(),
            }),
            style: PageStyle {
                font: PageFont::Serif,
                ..Default::default()
            },
            is_builtin: true,
            blocks: vec![
                TemplateBlockSpec {
                    content: BlockContent::Quote {
                        rich_text: vec![RichTextSpan::plain(
                            "Add your favorite memorable passage or thesis quote here.",
                        )],
                        color: NotionColor::Default,
                    },
                    children: vec![],
                },
                TemplateBlockSpec {
                    content: BlockContent::Heading2 {
                        rich_text: vec![RichTextSpan::plain("Key Ideas")],
                        color: NotionColor::Default,
                        is_toggleable: false,
                        collapsed: false,
                    },
                    children: vec![],
                },
                TemplateBlockSpec {
                    content: BlockContent::BulletedList {
                        rich_text: vec![RichTextSpan::plain("Core insight #1")],
                        color: NotionColor::Default,
                    },
                    children: vec![],
                },
                TemplateBlockSpec {
                    content: BlockContent::BulletedList {
                        rich_text: vec![RichTextSpan::plain("Core insight #2")],
                        color: NotionColor::Default,
                    },
                    children: vec![],
                },
            ],
        },
    ]
}

/// Seeds a welcoming, rich Notion workspace demonstrating blocks, nested pages,
/// synced blocks, multi-view databases with formulas, backlinks, and offline+Neon sync.
pub async fn seed_demo_workspace(engine: &NotraEngine) -> Result<Workspace> {
    let ws = engine
        .create_workspace(
            "Notra Workspace".into(),
            Some("🧭".into()),
            Some("Offline-first Notion-style workspace in Rust with Neon DB cloud sync".into()),
        )
        .await?;

    // 1. Architecture & Native SDK Page (referenced via backlink!)
    let arch_page = engine
        .create_page(CreatePageInput {
            workspace_id: ws.id.clone(),
            parent_id: None,
            title: "Architecture & Native Apps".into(),
            icon: Some(PageIcon::Emoji { emoji: "🦀".into() }),
            cover: Some(PageCover::Gradient {
                css: "linear-gradient(125deg, #f3e7e9 0%, #e3eeff 100%)".into(),
            }),
            initial_blocks: Some(vec![
                BlockContent::Callout {
                    rich_text: vec![
                        RichTextSpan::bold("One Rust Core, Every Platform: "),
                        RichTextSpan::plain(
                            "notra-core exposes a generic LocalStore + CloudSyncTransport engine plus C-FFI bindings (Swift, Kotlin, Tauri, Web, CLI).",
                        ),
                    ],
                    icon: "⚡".into(),
                    color: NotionColor::BlueBg,
                },
                BlockContent::Heading2 {
                    rich_text: vec![RichTextSpan::plain("Offline-First + Neon DB Sync")],
                    color: NotionColor::Default,
                    is_toggleable: false,
                    collapsed: false,
                },
                BlockContent::Paragraph {
                    rich_text: vec![
                        RichTextSpan::plain("Every edit writes atomically to local "),
                        RichTextSpan::code("SQLite + FTS5"),
                        RichTextSpan::plain(" and appends an HLC-stamped operation to "),
                        RichTextSpan::code("sync_oplog"),
                        RichTextSpan::plain(
                            ". When online, operations push to Neon DB via either TLS PostgreSQL wire protocol or Neon's Serverless HTTP /sql driver.",
                        ),
                    ],
                    color: NotionColor::Default,
                },
                BlockContent::Code {
                    rich_text: vec![RichTextSpan::plain(
                        "// Connect to Neon DB from any native Rust / Swift / Kotlin app\nlet transport = NeonPostgresTransport::connect(&neon_url).await?;\nengine.set_transport(Some(Arc::new(transport)));\nlet report = engine.sync_now().await?;\nprintln!(\"Pushed {} ops, pulled {} ops\", report.pushed_ops, report.pulled_ops);",
                    )],
                    language: "rust".into(),
                    caption: vec![RichTextSpan::plain("Generic sync invocation shared across platforms")],
                },
                BlockContent::Equation {
                    expression: r"\text{HLC}_{next} = \max(\text{wall\_ms}, \text{hlc}_{local}, \text{hlc}_{remote})".into(),
                },
            ]),
        })
        .await?;

    // 2. Welcome Home Page (Starred Favorite!)
    let welcome = engine
        .create_page(CreatePageInput {
            workspace_id: ws.id.clone(),
            parent_id: None,
            title: "Getting Started with Notra".into(),
            icon: Some(PageIcon::Emoji { emoji: "✨".into() }),
            cover: Some(PageCover::Gradient {
                css: "linear-gradient(120deg, #f6ece3 0%, #e7eef7 52%, #e6f2ec 100%)".into(),
            }),
            initial_blocks: None,
        })
        .await?;

    engine
        .update_page(
            &welcome.id,
            PagePatch {
                is_favorite: Some(true),
                ..Default::default()
            },
        )
        .await?;

    let _ = engine
        .create_block(CreateBlockInput {
            page_id: welcome.id.clone(),
            parent_block_id: None,
            after_block_id: None,
            before_block_id: None,
            content: BlockContent::Callout {
                rich_text: vec![
                    RichTextSpan::bold("Welcome to Notra! "),
                    RichTextSpan::plain(
                        "Type '/' on any line to insert blocks, select text for formatting, press Cmd+K to search offline, or open Sync Settings to connect your Neon DB.",
                    ),
                ],
                icon: "👋".into(),
                color: NotionColor::YellowBg,
            },
        })
        .await?;

    let _ = engine
        .create_block(CreateBlockInput {
            page_id: welcome.id.clone(),
            parent_block_id: None,
            after_block_id: None,
            before_block_id: None,
            content: BlockContent::TableOfContents {
                color: NotionColor::Default,
            },
        })
        .await?;

    let _ = engine
        .create_block(CreateBlockInput {
            page_id: welcome.id.clone(),
            parent_block_id: None,
            after_block_id: None,
            before_block_id: None,
            content: BlockContent::Heading2 {
                rich_text: vec![RichTextSpan::plain("Everything Notion Does — Built in Rust")],
                color: NotionColor::Default,
                is_toggleable: false,
                collapsed: false,
            },
        })
        .await?;

    let _ = engine
        .create_block(CreateBlockInput {
            page_id: welcome.id.clone(),
            parent_block_id: None,
            after_block_id: None,
            before_block_id: None,
            content: BlockContent::Todo {
                rich_text: vec![RichTextSpan::plain(
                    "Try typing '/' to open the Slash Command menu (Headings, Callouts, Code, Tables, Databases)",
                )],
                checked: true,
                color: NotionColor::Default,
            },
        })
        .await?;

    let _ = engine
        .create_block(CreateBlockInput {
            page_id: welcome.id.clone(),
            parent_block_id: None,
            after_block_id: None,
            before_block_id: None,
            content: BlockContent::Todo {
                rich_text: vec![RichTextSpan::plain(
                    "Toggle Offline Mode in the top bar, make edits, then reconnect & sync to Neon DB",
                )],
                checked: false,
                color: NotionColor::Default,
            },
        })
        .await?;

    let _ = engine
        .create_block(CreateBlockInput {
            page_id: welcome.id.clone(),
            parent_block_id: None,
            after_block_id: None,
            before_block_id: None,
            content: BlockContent::Todo {
                rich_text: vec![
                    RichTextSpan::plain("Explore the linked guide on "),
                    RichTextSpan::page_mention("Architecture & Native Apps", &arch_page.id),
                    RichTextSpan::plain(" (automatically builds Backlinks!)"),
                ],
                checked: false,
                color: NotionColor::Default,
            },
        })
        .await?;

    // Toggle block with nested children
    let toggle_block = engine
        .create_block(CreateBlockInput {
            page_id: welcome.id.clone(),
            parent_block_id: None,
            after_block_id: None,
            before_block_id: None,
            content: BlockContent::Toggle {
                rich_text: vec![RichTextSpan::bold("Keyboard Shortcuts & Markdown Triggers")],
                collapsed: false,
                color: NotionColor::Default,
            },
        })
        .await?;

    for tip in [
        "Type '# ', '## ', '### ' at the start of a line for Headings",
        "Type '- ' for bullets, '1. ' for numbered lists, '[] ' for checklists, '> ' for quotes",
        "Press Cmd+K (or Ctrl+K) anywhere for instant SQLite FTS5 Quick Find",
        "Drag the ⋮⋮ handle on any block to reorder with fractional indexing",
    ] {
        let _ = engine
            .create_block(CreateBlockInput {
                page_id: welcome.id.clone(),
                parent_block_id: Some(toggle_block.id.clone()),
                after_block_id: None,
                before_block_id: None,
                content: BlockContent::BulletedList {
                    rich_text: vec![RichTextSpan::plain(tip)],
                    color: NotionColor::Default,
                },
            })
            .await?;
    }

    // Synced Block original on Welcome page
    let synced_orig = engine
        .create_block(CreateBlockInput {
            page_id: welcome.id.clone(),
            parent_block_id: None,
            after_block_id: None,
            before_block_id: None,
            content: BlockContent::SyncedBlock {
                source_block_id: None,
            },
        })
        .await?;

    let _ = engine
        .create_block(CreateBlockInput {
            page_id: welcome.id.clone(),
            parent_block_id: Some(synced_orig.id.clone()),
            after_block_id: None,
            before_block_id: None,
            content: BlockContent::Callout {
                rich_text: vec![
                    RichTextSpan::bold("Synced Block: "),
                    RichTextSpan::plain(
                        "Edit this content in one place and every mirrored page updates instantaneously.",
                    ),
                ],
                icon: "🔄".into(),
                color: NotionColor::GreenBg,
            },
        })
        .await?;

    // 3. Nested Sub-page under Welcome: Product Roadmap with Multi-View Inline Database!
    let roadmap_page = engine
        .create_page(CreatePageInput {
            workspace_id: ws.id.clone(),
            parent_id: Some(welcome.id.clone()),
            title: "Product Roadmap".into(),
            icon: Some(PageIcon::Emoji { emoji: "🗺️".into() }),
            cover: Some(PageCover::Gradient {
                css: "linear-gradient(120deg, #e0f2fe 0%, #fef3c7 100%)".into(),
            }),
            initial_blocks: None,
        })
        .await?;

    engine
        .update_page(
            &roadmap_page.id,
            PagePatch {
                is_favorite: Some(true),
                style: Some(PageStyle {
                    full_width: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await?;

    let mut db_props = crate::engine::default_database_properties();
    db_props.push(PropertySchema {
        id: "points".into(),
        name: "Points".into(),
        property_type: PropertyType::Number {
            format: NumberFormat::Plain,
        },
        width: Some(90),
        visible: true,
    });
    db_props.push(PropertySchema {
        id: "owner".into(),
        name: "Owner".into(),
        property_type: PropertyType::Person,
        width: Some(130),
        visible: true,
    });
    db_props.push(PropertySchema {
        id: "effort_label".into(),
        name: "Effort (Formula)".into(),
        property_type: PropertyType::Formula {
            expression: r#"if(prop("Points") >= 8, "Large", if(prop("Points") >= 5, "Medium", "Quick Win"))"#.into(),
        },
        width: Some(140),
        visible: true,
    });

    let mut db_views = crate::engine::default_database_views(&db_props);
    if let Some(table_view) = db_views.first_mut() {
        table_view
            .aggregations
            .insert("points".into(), AggregationType::Sum);
    }

    let roadmap_db = engine
        .create_database(CreateDatabaseInput {
            workspace_id: ws.id.clone(),
            page_id: Some(roadmap_page.id.clone()),
            title: "Q4 Launch Milestones".into(),
            icon: Some("🚀".into()),
            properties: Some(db_props),
            views: Some(db_views),
        })
        .await?;

    let _ = engine
        .create_block(CreateBlockInput {
            page_id: roadmap_page.id.clone(),
            parent_block_id: None,
            after_block_id: None,
            before_block_id: None,
            content: BlockContent::Paragraph {
                rich_text: vec![RichTextSpan::plain(
                    "Switch between Table, Kanban Board, Calendar, Gallery, and List views below. Click any row to open its full Notion page in Side Peek.",
                )],
                color: NotionColor::Default,
            },
        })
        .await?;

    let _ = engine
        .create_block(CreateBlockInput {
            page_id: roadmap_page.id.clone(),
            parent_block_id: None,
            after_block_id: None,
            before_block_id: None,
            content: BlockContent::ChildDatabase {
                database_id: roadmap_db.id.clone(),
                title: roadmap_db.title.clone(),
            },
        })
        .await?;

    // Seed rich database rows
    let sample_rows = [
        (
            "Offline SQLite + FTS5 Core Engine",
            "Done",
            "High",
            vec!["Rust", "Sync"],
            "2026-12-04",
            8.0,
            vec!["Alex"],
            "⚡",
        ),
        (
            "Neon DB Multi-Device HLC Sync",
            "Done",
            "High",
            vec!["Rust", "Sync"],
            "2026-12-07",
            13.0,
            vec!["Maya"],
            "☁️",
        ),
        (
            "C-FFI & Swift/Kotlin Native SDK",
            "In progress",
            "High",
            vec!["Rust", "Native"],
            "2026-12-12",
            8.0,
            vec!["Alex"],
            "📱",
        ),
        (
            "Kanban Board & Formula Engine",
            "In progress",
            "Medium",
            vec!["Design", "Rust"],
            "2026-12-15",
            5.0,
            vec!["Sam"],
            "📊",
        ),
        (
            "macOS SwiftUI Native App Shell",
            "Not started",
            "Medium",
            vec!["Native", "Design"],
            "2026-12-21",
            8.0,
            vec!["Maya"],
            "💻",
        ),
        (
            "iOS & Android Offline Widgets",
            "Not started",
            "Low",
            vec!["Native"],
            "2026-12-28",
            3.0,
            vec!["Sam"],
            "🧩",
        ),
    ];

    for (title, status, prio, tags, date, pts, owner, emoji) in sample_rows {
        let mut props = BTreeMap::new();
        props.insert("title".into(), PropertyValue::Title(title.into()));
        props.insert("status".into(), PropertyValue::Status(Some(status.into())));
        props.insert("priority".into(), PropertyValue::Select(Some(prio.into())));
        props.insert(
            "tags".into(),
            PropertyValue::MultiSelect(tags.into_iter().map(|s| s.to_string()).collect()),
        );
        props.insert(
            "due_date".into(),
            PropertyValue::Date {
                start: date.into(),
                end: None,
            },
        );
        props.insert("points".into(), PropertyValue::Number(pts));
        props.insert(
            "owner".into(),
            PropertyValue::Person(owner.into_iter().map(|s| s.to_string()).collect()),
        );

        let row = engine
            .create_database_row(
                &roadmap_db.id,
                props,
                Some(PageIcon::Emoji {
                    emoji: emoji.into(),
                }),
            )
            .await?;

        // Give each database row page starter notes inside!
        let _ = engine
            .create_block(CreateBlockInput {
                page_id: row.page_id.clone(),
                parent_block_id: None,
                after_block_id: None,
                before_block_id: None,
                content: BlockContent::Paragraph {
                    rich_text: vec![RichTextSpan::plain(format!(
                        "Detailed notes, specs, and sub-tasks for {title}."
                    ))],
                    color: NotionColor::Default,
                },
            })
            .await?;
    }

    // Add a mirrored Synced Block inside Architecture page pointing to Welcome's synced block!
    let _ = engine
        .create_block(CreateBlockInput {
            page_id: arch_page.id.clone(),
            parent_block_id: None,
            after_block_id: None,
            before_block_id: None,
            content: BlockContent::SyncedBlock {
                source_block_id: Some(synced_orig.id.clone()),
            },
        })
        .await?;

    // Add a starter Meeting Notes sub-page
    let _ = engine
        .apply_template(&ws.id, Some(welcome.id.clone()), "tmpl_meeting_notes")
        .await?;

    // Add an initial version snapshot & comment on Welcome page
    let _ = engine
        .create_snapshot(&welcome.id, Some("Initial workspace setup".into()), Some("Notra".into()))
        .await?;
    let _ = engine
        .add_comment(
            &welcome.id,
            None,
            None,
            "Notra".into(),
            "Tip: Try opening History or Sync Settings in the top-right bar!".into(),
        )
        .await?;

    Ok(ws)
}

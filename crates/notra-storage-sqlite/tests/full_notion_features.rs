use notra_core::*;
use notra_storage_sqlite::SqliteStore;
use std::collections::BTreeMap;
use std::sync::Arc;

async fn new_engine() -> NotraEngine {
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    NotraEngine::new(store, None, Some("test-device".into()))
        .await
        .unwrap()
}

#[tokio::test]
async fn full_notion_workspace_pages_blocks_synced_blocks_and_history() {
    let engine = new_engine().await;
    let ws = engine.ensure_seeded().await.unwrap();

    // Tree & breadcrumbs
    let tree = engine.get_page_tree(&ws.id).await.unwrap();
    assert!(!tree.is_empty());

    // Find Welcome & Product Roadmap
    let pages = engine.list_pages(&ws.id, false).await.unwrap();
    let welcome = pages
        .iter()
        .find(|p| p.title.contains("Getting Started"))
        .expect("seeded welcome page");
    let roadmap = pages
        .iter()
        .find(|p| p.title == "Product Roadmap")
        .expect("seeded roadmap page");
    let arch = pages
        .iter()
        .find(|p| p.title.contains("Architecture"))
        .expect("seeded arch page");

    let bc = engine.get_breadcrumbs(&roadmap.id).await.unwrap();
    assert_eq!(bc.len(), 2);
    assert_eq!(bc[0].id, welcome.id);
    assert_eq!(bc[1].id, roadmap.id);

    // Backlinks: Welcome links to Architecture
    let backlinks = engine.get_backlinks(&arch.id).await.unwrap();
    assert!(!backlinks.is_empty());
    assert!(backlinks.iter().any(|b| b.source_page_id == welcome.id));

    // Synced blocks: Architecture mirrors Welcome's synced block!
    let arch_bundle = engine.get_page_bundle(&arch.id).await.unwrap();
    assert!(
        !arch_bundle.synced_sources.is_empty(),
        "expected synced block reference to resolve mirrored children"
    );

    // Block fractional index reordering
    let b1 = engine
        .create_block(CreateBlockInput {
            page_id: welcome.id.clone(),
            parent_block_id: None,
            after_block_id: None,
            before_block_id: None,
            content: BlockContent::Paragraph {
                rich_text: vec![RichTextSpan::plain("First new block")],
                color: NotionColor::Default,
            },
        })
        .await
        .unwrap();
    let b2 = engine
        .create_block(CreateBlockInput {
            page_id: welcome.id.clone(),
            parent_block_id: None,
            after_block_id: Some(b1.id.clone()),
            before_block_id: None,
            content: BlockContent::Paragraph {
                rich_text: vec![RichTextSpan::plain("Second new block")],
                color: NotionColor::Default,
            },
        })
        .await
        .unwrap();
    assert!(b1.position < b2.position);

    // Move b2 BEFORE b1
    let moved_b2 = engine
        .move_block(&b2.id, None, None, None, Some(b1.id.clone()))
        .await
        .unwrap();
    assert!(moved_b2.position < b1.position);

    // Version history snapshot + edit + restore
    let snap = engine
        .create_snapshot(&welcome.id, Some("Before rename".into()), Some("Tester".into()))
        .await
        .unwrap();
    engine
        .update_page(
            &welcome.id,
            PagePatch {
                title: Some("Temporary Changed Title".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        engine.get_page(&welcome.id).await.unwrap().title,
        "Temporary Changed Title"
    );
    let restored = engine.restore_snapshot(&snap.id).await.unwrap();
    assert_eq!(restored.page.title, "Getting Started with Notra");

    // Page Lock enforcement
    engine
        .update_page(
            &welcome.id,
            PagePatch {
                style: Some(PageStyle {
                    locked: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let locked_err = engine
        .update_page(
            &welcome.id,
            PagePatch {
                title: Some("Should fail".into()),
                ..Default::default()
            },
        )
        .await;
    assert!(matches!(locked_err, Err(NotraError::PageLocked(_))));

    // Unlock, soft-delete to Trash, restore
    engine
        .update_page(
            &welcome.id,
            PagePatch {
                style: Some(PageStyle {
                    locked: false,
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    engine.soft_delete_page(&arch.id).await.unwrap();
    assert_eq!(engine.list_trash(&ws.id).await.unwrap().len(), 1);
    engine.restore_page(&arch.id).await.unwrap();
    assert_eq!(engine.list_trash(&ws.id).await.unwrap().len(), 0);

    // Knowledge graph
    let graph = engine.get_knowledge_graph(&ws.id).await.unwrap();
    assert!(graph.nodes.len() >= 4);
    assert!(graph.edges.iter().any(|e| e.kind == "mention"));
    assert!(graph.edges.iter().any(|e| e.kind == "hierarchy"));

    // Markdown & HTML export + Markdown import roundtrip
    let md = engine.export_page_markdown(&welcome.id).await.unwrap();
    assert!(md.contains("# Getting Started with Notra"));
    let html = engine.export_page_html(&welcome.id).await.unwrap();
    assert!(html.contains("<h1>Getting Started with Notra</h1>"));
    let imported = engine
        .import_markdown(&ws.id, None, "Fallback".into(), &md)
        .await
        .unwrap();
    assert_eq!(imported.title, "Getting Started with Notra");
    assert!(!engine.list_blocks(&imported.id).await.unwrap().is_empty());

    // Templates
    let templates = engine.list_templates(&ws.id).await.unwrap();
    assert!(templates.len() >= 4);
    let rfc = engine
        .apply_template(&ws.id, None, "tmpl_engineering_rfc")
        .await
        .unwrap();
    assert_eq!(rfc.title, "Engineering RFC / Design Doc");

    // Comments
    let c = engine
        .add_comment(&rfc.id, None, None, "Alice".into(), "Great architecture!".into())
        .await
        .unwrap();
    assert!(!c.resolved);
    let resolved = engine.resolve_comment(&c.id, true).await.unwrap();
    assert!(resolved.resolved);

    // Blob storage with SHA-256
    let blob = engine
        .put_blob(&ws.id, "diagram.png".into(), "image/png".into(), vec![1, 2, 3, 4])
        .await
        .unwrap();
    let (meta, bytes) = engine.get_blob(&blob.id).await.unwrap();
    assert_eq!(meta.filename, "diagram.png");
    assert_eq!(bytes, vec![1, 2, 3, 4]);
}

#[tokio::test]
async fn relational_databases_relations_rollups_formulas_filters_sorts_and_aggregations() {
    let engine = new_engine().await;
    let ws = engine
        .create_workspace("DB Test".into(), None, None)
        .await
        .unwrap();

    // Target DB: Subtasks
    let tasks_db = engine
        .create_database(CreateDatabaseInput {
            workspace_id: ws.id.clone(),
            page_id: None,
            title: "Subtasks".into(),
            icon: None,
            properties: Some(vec![
                PropertySchema {
                    id: "title".into(),
                    name: "Task".into(),
                    property_type: PropertyType::Title,
                    width: None,
                    visible: true,
                },
                PropertySchema {
                    id: "hours".into(),
                    name: "Hours".into(),
                    property_type: PropertyType::Number {
                        format: NumberFormat::Plain,
                    },
                    width: None,
                    visible: true,
                },
                PropertySchema {
                    id: "done".into(),
                    name: "Done".into(),
                    property_type: PropertyType::Checkbox,
                    width: None,
                    visible: true,
                },
            ]),
            views: None,
        })
        .await
        .unwrap();

    let mut t1_p = BTreeMap::new();
    t1_p.insert("title".into(), PropertyValue::Title("Build SQLite".into()));
    t1_p.insert("hours".into(), PropertyValue::Number(4.0));
    t1_p.insert("done".into(), PropertyValue::Checkbox(true));
    let t1 = engine.create_database_row(&tasks_db.id, t1_p, None).await.unwrap();

    let mut t2_p = BTreeMap::new();
    t2_p.insert("title".into(), PropertyValue::Title("Build Neon Sync".into()));
    t2_p.insert("hours".into(), PropertyValue::Number(6.0));
    t2_p.insert("done".into(), PropertyValue::Checkbox(false));
    let t2 = engine.create_database_row(&tasks_db.id, t2_p, None).await.unwrap();

    // Parent DB: Projects with Relation -> Subtasks, Rollup Sum(hours), Rollup % Done, and Formula!
    let mut aggs = BTreeMap::new();
    aggs.insert("total_hours".into(), AggregationType::Sum);
    let projects_db = engine
        .create_database(CreateDatabaseInput {
            workspace_id: ws.id.clone(),
            page_id: None,
            title: "Projects".into(),
            icon: None,
            properties: Some(vec![
                PropertySchema {
                    id: "title".into(),
                    name: "Project".into(),
                    property_type: PropertyType::Title,
                    width: None,
                    visible: true,
                },
                PropertySchema {
                    id: "subtasks".into(),
                    name: "Subtasks".into(),
                    property_type: PropertyType::Relation {
                        target_database_id: tasks_db.id.clone(),
                    },
                    width: None,
                    visible: true,
                },
                PropertySchema {
                    id: "total_hours".into(),
                    name: "Total Hours".into(),
                    property_type: PropertyType::Rollup {
                        relation_property_id: "subtasks".into(),
                        target_property_id: "hours".into(),
                        function: RollupFunction::Sum,
                    },
                    width: None,
                    visible: true,
                },
                PropertySchema {
                    id: "pct_done".into(),
                    name: "Pct Done".into(),
                    property_type: PropertyType::Rollup {
                        relation_property_id: "subtasks".into(),
                        target_property_id: "done".into(),
                        function: RollupFunction::PercentChecked,
                    },
                    width: None,
                    visible: true,
                },
                PropertySchema {
                    id: "summary".into(),
                    name: "Summary".into(),
                    property_type: PropertyType::Formula {
                        expression: r#"concat(prop("Project"), ": ", format(prop("Total Hours")), "h (", format(prop("Pct Done")), "%)")"#.into(),
                    },
                    width: None,
                    visible: true,
                },
            ]),
            views: Some(vec![DatabaseView {
                id: "v1".into(),
                name: "Table".into(),
                view_type: ViewType::Table,
                filter: FilterGroup::default(),
                sorts: vec![],
                group_by: None,
                date_property: None,
                visible_properties: vec![],
                aggregations: aggs,
            }]),
        })
        .await
        .unwrap();

    let mut p1 = BTreeMap::new();
    p1.insert("title".into(), PropertyValue::Title("Notra Core".into()));
    p1.insert(
        "subtasks".into(),
        PropertyValue::Relation(vec![t1.id.clone(), t2.id.clone()]),
    );
    engine.create_database_row(&projects_db.id, p1, None).await.unwrap();

    let res = engine
        .query_database(&projects_db.id, Some("v1"), None, None)
        .await
        .unwrap();
    assert_eq!(res.total_count, 1);
    let computed = &res.rows[0].computed;
    assert_eq!(computed.get("total_hours"), Some(&PropertyValue::Number(10.0)));
    assert_eq!(computed.get("pct_done"), Some(&PropertyValue::Number(50.0)));
    assert_eq!(
        computed.get("summary"),
        Some(&PropertyValue::Text("Notra Core: 10h (50%)".into()))
    );
    assert_eq!(res.aggregations.get("total_hours"), Some(&serde_json::json!(10.0)));

    // Filter + Sort on Subtasks DB
    let filtered = engine
        .query_database(
            &tasks_db.id,
            None,
            Some(&FilterGroup {
                combinator: FilterCombinator::And,
                conditions: vec![FilterCondition {
                    property_id: "hours".into(),
                    op: FilterOp::GreaterThan,
                    value: Some(serde_json::json!(5)),
                }],
            }),
            Some(&[SortRule {
                property_id: "hours".into(),
                direction: SortDirection::Desc,
            }]),
        )
        .await
        .unwrap();
    assert_eq!(filtered.total_count, 1);
    assert_eq!(
        filtered.rows[0].row.properties.get("title"),
        Some(&PropertyValue::Title("Build Neon Sync".into()))
    );
}

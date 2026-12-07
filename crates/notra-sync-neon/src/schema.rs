//! Idempotent Neon PostgreSQL cloud schema DDL.
//!
//! Stores BOTH:
//! 1. `notra_ops`: Monotonically ordered replication op-log (`BIGSERIAL server_seq`)
//!    for gap-free multi-device incremental delta sync.
//! 2. Materialized relational tables (`notra_workspaces`, `notra_pages`, `notra_blocks`,
//!    `notra_databases`, `notra_database_rows`, `notra_comments`, `notra_snapshots`,
//!    `notra_blobs`) so users can query their synced notes directly in the Neon SQL Editor!

pub const NEON_SCHEMA_STATEMENTS: &[&str] = &[
    r#"
    CREATE TABLE IF NOT EXISTS notra_ops (
        server_seq BIGSERIAL PRIMARY KEY,
        op_id TEXT NOT NULL UNIQUE,
        workspace_id TEXT NOT NULL,
        device_id TEXT NOT NULL,
        entity_type TEXT NOT NULL,
        entity_id TEXT NOT NULL,
        op_kind TEXT NOT NULL,
        hlc_sortable TEXT NOT NULL,
        payload JSONB NOT NULL,
        created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
    )
    "#,
    r#"
    CREATE INDEX IF NOT EXISTS idx_notra_ops_ws_seq
        ON notra_ops (workspace_id, server_seq)
    "#,
    r#"
    CREATE TABLE IF NOT EXISTS notra_workspaces (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        deleted_at TIMESTAMPTZ,
        updated_hlc TEXT NOT NULL,
        data JSONB NOT NULL,
        updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
    )
    "#,
    r#"
    CREATE TABLE IF NOT EXISTS notra_pages (
        id TEXT PRIMARY KEY,
        workspace_id TEXT NOT NULL,
        parent_id TEXT,
        database_id TEXT,
        title TEXT NOT NULL,
        position TEXT NOT NULL,
        is_favorite BOOLEAN NOT NULL DEFAULT FALSE,
        deleted_at TIMESTAMPTZ,
        updated_hlc TEXT NOT NULL,
        data JSONB NOT NULL,
        updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
    )
    "#,
    r#"
    CREATE INDEX IF NOT EXISTS idx_notra_pages_ws
        ON notra_pages (workspace_id, deleted_at)
    "#,
    r#"
    CREATE TABLE IF NOT EXISTS notra_blocks (
        id TEXT PRIMARY KEY,
        workspace_id TEXT NOT NULL,
        page_id TEXT NOT NULL,
        parent_block_id TEXT,
        block_type TEXT NOT NULL,
        position TEXT NOT NULL,
        deleted_at TIMESTAMPTZ,
        updated_hlc TEXT NOT NULL,
        data JSONB NOT NULL,
        updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
    )
    "#,
    r#"
    CREATE INDEX IF NOT EXISTS idx_notra_blocks_page
        ON notra_blocks (page_id, deleted_at, position)
    "#,
    r#"
    CREATE TABLE IF NOT EXISTS notra_databases (
        id TEXT PRIMARY KEY,
        workspace_id TEXT NOT NULL,
        page_id TEXT,
        title TEXT NOT NULL,
        deleted_at TIMESTAMPTZ,
        updated_hlc TEXT NOT NULL,
        data JSONB NOT NULL,
        updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
    )
    "#,
    r#"
    CREATE TABLE IF NOT EXISTS notra_database_rows (
        id TEXT PRIMARY KEY,
        workspace_id TEXT NOT NULL,
        database_id TEXT NOT NULL,
        page_id TEXT NOT NULL,
        position TEXT NOT NULL,
        deleted_at TIMESTAMPTZ,
        updated_hlc TEXT NOT NULL,
        data JSONB NOT NULL,
        updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
    )
    "#,
    r#"
    CREATE TABLE IF NOT EXISTS notra_comments (
        id TEXT PRIMARY KEY,
        workspace_id TEXT NOT NULL,
        page_id TEXT NOT NULL,
        block_id TEXT,
        deleted_at TIMESTAMPTZ,
        updated_hlc TEXT NOT NULL,
        data JSONB NOT NULL,
        updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
    )
    "#,
    r#"
    CREATE TABLE IF NOT EXISTS notra_snapshots (
        id TEXT PRIMARY KEY,
        workspace_id TEXT NOT NULL,
        page_id TEXT NOT NULL,
        created_at TIMESTAMPTZ NOT NULL,
        data JSONB NOT NULL
    )
    "#,
    r#"
    CREATE TABLE IF NOT EXISTS notra_blobs (
        id TEXT PRIMARY KEY,
        workspace_id TEXT NOT NULL,
        filename TEXT NOT NULL,
        mime_type TEXT NOT NULL,
        size_bytes BIGINT NOT NULL,
        sha256 TEXT NOT NULL,
        meta JSONB NOT NULL,
        data_base64 TEXT NOT NULL,
        created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
    )
    "#,
];

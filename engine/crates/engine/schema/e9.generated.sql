-- The generated migrations of epoch 9: the simple
-- changes of the schema after the release of e9.txt (a new table, a column at the end, an index),
-- each under `-- migration <id>`, written once by
-- `SCHEMA_UPDATE=1 cargo test -p edition-community --test product -- schema::` from the difference
-- of the declarations from the schema before it (`store::schema::changes`). Not edited by hand.
-- migration engine_e9_002
CREATE TABLE sys_core_events (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    at TEXT NOT NULL,
    kind TEXT NOT NULL,
    data TEXT NOT NULL,
    user_id TEXT NOT NULL
);
CREATE TABLE sys_core_event_consumers (
    code TEXT NOT NULL PRIMARY KEY,
    user_id TEXT,
    state TEXT NOT NULL,
    generation TEXT NOT NULL,
    seq BIGINT,
    failures BIGINT NOT NULL DEFAULT 0,
    retry_at TEXT,
    last_error TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
-- migration engine_e9_003
CREATE TABLE sys_core_services (
    code TEXT NOT NULL PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES pri_core_users(id),
    contract TEXT NOT NULL,
    webhook_url TEXT,
    webhook_secret TEXT,
    webhook_failing_since TEXT,
    webhook_stopped_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX sys_core_services__ix_user ON sys_core_services(user_id);
CREATE TABLE sys_core_ext_defs (
    service TEXT NOT NULL REFERENCES sys_core_services(code),
    target_kind TEXT NOT NULL,
    target TEXT NOT NULL,
    version INTEGER NOT NULL,
    format INTEGER NOT NULL,
    body TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (service, target_kind, target)
);
CREATE INDEX sys_core_ext_defs__ix_target ON sys_core_ext_defs(target_kind, target);
-- migration engine_e9_004
CREATE TABLE pri_core_document_requisites (
    doc_id TEXT NOT NULL REFERENCES pri_core_documents(id),
    op_id INTEGER NOT NULL,
    user_id TEXT NOT NULL,
    changed_at TEXT NOT NULL,
    PRIMARY KEY (doc_id, op_id)
);
-- migration closing_e9_002
CREATE TABLE pri_closing_other_tax_differences (
    org_id TEXT NOT NULL REFERENCES pri_core_catalog_items(id),
    year INTEGER NOT NULL,
    asset BIGINT NOT NULL,
    liability BIGINT NOT NULL,
    note TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (org_id, year)
);

CREATE TABLE scope (
    slot INTEGER PRIMARY KEY CHECK (slot = 1),
    workspace_id TEXT NOT NULL,
    app_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    route TEXT,
    checkpoint TEXT
) STRICT;

CREATE TABLE local_index (
    path TEXT PRIMARY KEY,
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    modified_at_ns INTEGER NOT NULL,
    content_hash TEXT NOT NULL
) STRICT;

CREATE TABLE common_base (
    path TEXT PRIMARY KEY,
    content_hash TEXT NOT NULL,
    revision TEXT NOT NULL
) STRICT;

CREATE TABLE pending_operation (
    id TEXT PRIMARY KEY,
    record TEXT NOT NULL
) STRICT;

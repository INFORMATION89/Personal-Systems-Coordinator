CREATE TABLE conflict_copy (
    id INTEGER PRIMARY KEY,
    path TEXT NOT NULL,
    first_path TEXT NOT NULL,
    copy_path TEXT NOT NULL,
    suffix INTEGER NOT NULL CHECK (suffix >= 1),
    content_hash TEXT NOT NULL,
    outgoing INTEGER NOT NULL CHECK (outgoing IN (0, 1)),
    staged BLOB,
    copy_revision TEXT CHECK (copy_revision IS NULL OR (outgoing = 1 AND staged IS NULL))
) STRICT;

CREATE INDEX conflict_copy_uncommitted_base ON conflict_copy (copy_path)
WHERE copy_revision IS NOT NULL;

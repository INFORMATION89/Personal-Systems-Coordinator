CREATE TABLE conflict_copy (
    id INTEGER PRIMARY KEY,
    path TEXT NOT NULL,
    first_path TEXT NOT NULL,
    copy_path TEXT NOT NULL,
    suffix INTEGER NOT NULL CHECK (suffix >= 1),
    content_hash TEXT NOT NULL,
    outgoing INTEGER NOT NULL CHECK (outgoing IN (0, 1)),
    staged BLOB
) STRICT;

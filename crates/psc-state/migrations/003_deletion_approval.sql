ALTER TABLE scope ADD COLUMN last_sync_at TEXT;
ALTER TABLE scope ADD COLUMN deletion_batch TEXT;
ALTER TABLE scope ADD COLUMN deletion_confirmed INTEGER NOT NULL DEFAULT 0 CHECK (deletion_confirmed IN (0, 1));

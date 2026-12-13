-- The route the retained local index and common base belong to after a disconnect.
-- NULL while connected or when nothing is retained.
ALTER TABLE scope ADD COLUMN base_route TEXT;

-- The route the retained local index and common base belong to after a disconnect.
-- NULL while connected or when nothing is retained.
ALTER TABLE scope ADD COLUMN base_route TEXT;

-- Where the connected route points (for example repository and branch), and where the retained
-- base was made. A retained base is reused only for the same place, so a copy or fork that carries
-- the same workspace marker starts from scratch.
ALTER TABLE scope ADD COLUMN site TEXT;
ALTER TABLE scope ADD COLUMN base_site TEXT;

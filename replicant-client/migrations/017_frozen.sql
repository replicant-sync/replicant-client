-- 1 for a following publication the author stopped sharing: it no longer receives updates.
ALTER TABLE documents ADD COLUMN frozen INTEGER NOT NULL DEFAULT 0;

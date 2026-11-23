-- S12 stage B: tracking categories and their values. Each is an identity row
-- plus insert-only version rows; the version with the highest number is the
-- category or value as it is now. A category or a value is archived, never
-- deleted (a new version with active = 0).

CREATE TABLE l1_tracking_category (
    category_id INTEGER PRIMARY KEY,
    book_id INTEGER NOT NULL REFERENCES l1_book (book_id)
) STRICT;

CREATE TABLE l1_tracking_category_version (
    category_id INTEGER NOT NULL REFERENCES l1_tracking_category (category_id),
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT NOT NULL CHECK (name <> ''),
    active INTEGER NOT NULL CHECK (active IN (0, 1)),
    PRIMARY KEY (category_id, version)
) STRICT;

CREATE TABLE l1_tracking_value (
    value_id INTEGER PRIMARY KEY,
    category_id INTEGER NOT NULL REFERENCES l1_tracking_category (category_id)
) STRICT;

CREATE TABLE l1_tracking_value_version (
    value_id INTEGER NOT NULL REFERENCES l1_tracking_value (value_id),
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT NOT NULL CHECK (name <> ''),
    active INTEGER NOT NULL CHECK (active IN (0, 1)),
    PRIMARY KEY (value_id, version)
) STRICT;

CREATE TRIGGER l1_tracking_category_no_update BEFORE UPDATE ON l1_tracking_category
BEGIN SELECT RAISE(ABORT, 'l1_tracking_category is insert-only'); END;
CREATE TRIGGER l1_tracking_category_no_delete BEFORE DELETE ON l1_tracking_category
BEGIN SELECT RAISE(ABORT, 'l1_tracking_category is insert-only'); END;
CREATE TRIGGER l1_tracking_category_version_no_update BEFORE UPDATE ON l1_tracking_category_version
BEGIN SELECT RAISE(ABORT, 'l1_tracking_category_version is insert-only'); END;
CREATE TRIGGER l1_tracking_category_version_no_delete BEFORE DELETE ON l1_tracking_category_version
BEGIN SELECT RAISE(ABORT, 'l1_tracking_category_version is insert-only'); END;
CREATE TRIGGER l1_tracking_value_no_update BEFORE UPDATE ON l1_tracking_value
BEGIN SELECT RAISE(ABORT, 'l1_tracking_value is insert-only'); END;
CREATE TRIGGER l1_tracking_value_no_delete BEFORE DELETE ON l1_tracking_value
BEGIN SELECT RAISE(ABORT, 'l1_tracking_value is insert-only'); END;
CREATE TRIGGER l1_tracking_value_version_no_update BEFORE UPDATE ON l1_tracking_value_version
BEGIN SELECT RAISE(ABORT, 'l1_tracking_value_version is insert-only'); END;
CREATE TRIGGER l1_tracking_value_version_no_delete BEFORE DELETE ON l1_tracking_value_version
BEGIN SELECT RAISE(ABORT, 'l1_tracking_value_version is insert-only'); END;

CREATE TRIGGER l1_tracking_category_no_replace BEFORE INSERT ON l1_tracking_category
WHEN EXISTS (SELECT 1 FROM l1_tracking_category WHERE category_id = NEW.category_id)
BEGIN SELECT RAISE(ABORT, 'l1_tracking_category is insert-only'); END;
CREATE TRIGGER l1_tracking_category_version_no_replace BEFORE INSERT ON l1_tracking_category_version
WHEN EXISTS (SELECT 1 FROM l1_tracking_category_version
             WHERE category_id = NEW.category_id AND version = NEW.version)
BEGIN SELECT RAISE(ABORT, 'l1_tracking_category_version is insert-only'); END;
CREATE TRIGGER l1_tracking_value_no_replace BEFORE INSERT ON l1_tracking_value
WHEN EXISTS (SELECT 1 FROM l1_tracking_value WHERE value_id = NEW.value_id)
BEGIN SELECT RAISE(ABORT, 'l1_tracking_value is insert-only'); END;
CREATE TRIGGER l1_tracking_value_version_no_replace BEFORE INSERT ON l1_tracking_value_version
WHEN EXISTS (SELECT 1 FROM l1_tracking_value_version
             WHERE value_id = NEW.value_id AND version = NEW.version)
BEGIN SELECT RAISE(ABORT, 'l1_tracking_value_version is insert-only'); END;

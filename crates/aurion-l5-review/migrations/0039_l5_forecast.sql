-- Migration 0039: drivers and rolling forecasts. Insert-only; a save adds a version.
CREATE TABLE l5_driver_version (
    driver_id INTEGER NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    definition TEXT NOT NULL,
    saved_by TEXT NOT NULL,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (driver_id, version)
) STRICT;
CREATE TRIGGER l5_driver_version_no_update BEFORE UPDATE ON l5_driver_version
BEGIN SELECT RAISE(ABORT, 'l5_driver_version is insert-only'); END;
CREATE TRIGGER l5_driver_version_no_delete BEFORE DELETE ON l5_driver_version
BEGIN SELECT RAISE(ABORT, 'l5_driver_version is insert-only'); END;
CREATE TABLE l5_forecast_version (
    forecast_id INTEGER NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    definition TEXT NOT NULL,
    saved_by TEXT NOT NULL,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (forecast_id, version)
) STRICT;
CREATE TRIGGER l5_forecast_version_no_update BEFORE UPDATE ON l5_forecast_version
BEGIN SELECT RAISE(ABORT, 'l5_forecast_version is insert-only'); END;
CREATE TRIGGER l5_forecast_version_no_delete BEFORE DELETE ON l5_forecast_version
BEGIN SELECT RAISE(ABORT, 'l5_forecast_version is insert-only'); END;

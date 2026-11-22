-- Migration 0015: party facts and the cartridge tax code (S10).
--
-- A contact version now carries the neutral party facts that only a cartridge
-- interprets: the country, the tax identifier, the state of that identifier and
-- whether the contact is a business or a consumer. A tax code version may carry
-- the key of a cartridge's own tax code. Both tables stay insert-only: the new
-- columns are written with the version row and never updated (INV-L16).

ALTER TABLE l2_contact_version ADD COLUMN country TEXT;
ALTER TABLE l2_contact_version ADD COLUMN tax_identifier TEXT;
ALTER TABLE l2_contact_version ADD COLUMN tax_identifier_state TEXT NOT NULL DEFAULT 'unchecked';
ALTER TABLE l2_contact_version ADD COLUMN party_kind TEXT NOT NULL DEFAULT 'business'
    CHECK (party_kind IN ('business', 'consumer'));
ALTER TABLE l2_tax_code_version ADD COLUMN cartridge_code TEXT;

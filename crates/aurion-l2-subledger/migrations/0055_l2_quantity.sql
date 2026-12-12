-- Migration 0055: quantity of a posted sales line; information only, insert-only.
CREATE TABLE l2_line_quantity (
    document_id INTEGER NOT NULL,
    line_index INTEGER NOT NULL,
    quantity_ten_thousandths INTEGER NOT NULL CHECK (quantity_ten_thousandths > 0),
    PRIMARY KEY (document_id, line_index),
    FOREIGN KEY (document_id, line_index) REFERENCES l1_line (document_id, line_index)
) STRICT;
CREATE TRIGGER l2_line_quantity_no_update BEFORE UPDATE ON l2_line_quantity
BEGIN SELECT RAISE(ABORT, 'l2_line_quantity is insert-only'); END;
CREATE TRIGGER l2_line_quantity_no_delete BEFORE DELETE ON l2_line_quantity
BEGIN SELECT RAISE(ABORT, 'l2_line_quantity is insert-only'); END;

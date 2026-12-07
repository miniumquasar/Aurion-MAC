//! L1 `audit` trail export (S14): the whole chain as JSON Lines, and the offline check of it.
//!
//! The file's first line is a header (format, vault id, schema version, export time, chain head
//! hash, row count); every later line is one `AuditEvent` in chain order. A detached text file
//! holds the SHA-256 of the whole export. Reading a vault is all the export does: it writes no
//! row. The writing of the file and of `AUDIT_EXPORTED` belongs to L4. The check needs no vault:
//! it recomputes the chain from the lines alone.

use serde::{Deserialize, Serialize};

use super::{AuditEvent, AuditFilter, ChainVerification, ZERO_HASH, event_hash, is_digest};
use crate::canonical::sha256_hex;
use crate::{LedgerConnection, LedgerError, UtcTimestamp};

/// The value of the header's `format` field.
pub const TRAIL_FORMAT: &str = "aurion-audit-trail/1";

/// The first line of an export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditTrailHeader {
    /// Always [`TRAIL_FORMAT`].
    pub format: String,
    /// The vault the trail belongs to.
    pub vault_id: String,
    /// The vault's schema version when the trail was exported.
    pub schema_version: u32,
    /// When the export was made.
    pub exported_at: UtcTimestamp,
    /// The hash of the last row; 64 zeros for an empty chain.
    pub head_hash: String,
    /// How many event lines follow.
    pub row_count: i64,
}

/// An export: the header and every audit row in chain order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditTrailExport {
    /// The first line.
    pub header: AuditTrailHeader,
    /// The rows.
    pub events: Vec<AuditEvent>,
}

/// What is wrong with a trail file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "problem", rename_all = "snake_case")]
pub enum TrailProblem {
    /// The first line is missing or is not a header of this format.
    HeaderInvalid,
    /// A line after the header is not an audit event (1-based line number of the file).
    LineInvalid {
        /// The line.
        line: usize,
    },
    /// The header's row count is not the number of event lines.
    RowCountMismatch {
        /// What the header says.
        header: i64,
        /// What the file holds.
        found: i64,
    },
    /// The rows do not chain: the first sequence number that is out of place or does not verify.
    ChainBroken {
        /// That sequence number.
        first_bad_seq: i64,
    },
    /// The header's head hash is not the hash of the last row.
    HeadHashMismatch,
}

/// The result of checking a trail file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrailVerification {
    /// Whether the file's SHA-256 is the one the detached file names.
    pub digest_ok: bool,
    /// Every problem found in the lines; empty when the file is sound.
    pub problems: Vec<TrailProblem>,
}

impl TrailVerification {
    /// Whether the digest matches and no line has a problem.
    #[must_use]
    pub fn ok(&self) -> bool {
        self.digest_ok && self.problems.is_empty()
    }
}

/// `l1.audit.verify_events`: recomputes a whole chain from its rows alone. A row fails when its
/// sequence number is not the one after the row before it (the first is 1), when its
/// `prev_hash` is not that row's hash (64 zeros for the first), or when its own hash is not the
/// hash of its fields.
#[must_use]
pub fn verify_events(events: &[AuditEvent]) -> ChainVerification {
    let mut expected_seq: i64 = 1;
    let mut prev = ZERO_HASH.to_owned();
    for event in events {
        let sound = event.seq == expected_seq
            && event.prev_hash == prev
            && event.hash
                == event_hash(
                    event.seq,
                    event.utc,
                    &event.actor,
                    event.action.as_str(),
                    &event.object_ref,
                    &event.payload_digest,
                    &event.prev_hash,
                );
        if !sound {
            let first_bad = if event.seq == expected_seq {
                event.seq
            } else {
                expected_seq
            };
            return ChainVerification {
                ok: false,
                first_bad_seq: Some(first_bad),
                tail_hash: prev,
            };
        }
        prev = event.hash.clone();
        expected_seq = match event.seq.checked_add(1) {
            Some(next) => next,
            None => break,
        };
    }
    ChainVerification {
        ok: true,
        first_bad_seq: None,
        tail_hash: prev,
    }
}

/// `l1.audit.export_trail` (read-only): the whole chain with its header.
///
/// Errors: `ChainBroken` when a stored row cannot be read back or the chain does not verify;
/// nothing is exported from a broken chain.
pub fn export_trail(
    ledger: &LedgerConnection,
    vault_id: &str,
    schema_version: u32,
    exported_at: UtcTimestamp,
) -> Result<AuditTrailExport, LedgerError> {
    let events = super::list_events(ledger, &AuditFilter::default())?;
    let checked = verify_events(&events);
    if !checked.ok {
        return Err(LedgerError::ChainBroken);
    }
    let row_count = i64::try_from(events.len()).map_err(|_| LedgerError::ChainBroken)?;
    Ok(AuditTrailExport {
        header: AuditTrailHeader {
            format: TRAIL_FORMAT.to_owned(),
            vault_id: vault_id.to_owned(),
            schema_version,
            exported_at,
            head_hash: checked.tail_hash,
            row_count,
        },
        events,
    })
}

impl AuditTrailExport {
    /// The export as JSON Lines: the header, then one event per line, each line ending in `\n`.
    ///
    /// Errors: `ShapeInvalid` when a line cannot be written as JSON.
    pub fn to_jsonl(&self) -> Result<String, LedgerError> {
        let mut text =
            serde_json::to_string(&self.header).map_err(|_| LedgerError::ShapeInvalid)?;
        text.push('\n');
        for event in &self.events {
            text.push_str(&serde_json::to_string(event).map_err(|_| LedgerError::ShapeInvalid)?);
            text.push('\n');
        }
        Ok(text)
    }
}

/// The text of the detached file for `trail`: the SHA-256 of its bytes in lower-case hex, two
/// spaces, the file name, a newline.
#[must_use]
pub fn detached_sha256(trail: &str, file_name: &str) -> String {
    format!("{}  {file_name}\n", sha256_hex(trail.as_bytes()))
}

/// `l1.audit.verify_trail_text`: checks a trail file against its detached SHA-256 text, with no
/// vault. It reports every problem it finds rather than the first.
#[must_use]
pub fn verify_trail_text(trail: &str, detached: &str) -> TrailVerification {
    let named = detached.split_whitespace().next().unwrap_or("");
    let digest_ok = is_digest(named) && named == sha256_hex(trail.as_bytes());
    let mut problems = Vec::new();
    let mut lines = trail.lines();
    let header = lines
        .next()
        .and_then(|line| serde_json::from_str::<AuditTrailHeader>(line).ok())
        .filter(|header| header.format == TRAIL_FORMAT && is_digest(&header.head_hash));
    let Some(header) = header else {
        problems.push(TrailProblem::HeaderInvalid);
        return TrailVerification {
            digest_ok,
            problems,
        };
    };
    let mut events = Vec::new();
    let mut event_lines: i64 = 0;
    for (index, line) in lines.enumerate() {
        event_lines += 1;
        match serde_json::from_str::<AuditEvent>(line) {
            Ok(event) => events.push(event),
            Err(_) => problems.push(TrailProblem::LineInvalid { line: index + 2 }),
        }
    }
    if header.row_count != event_lines {
        problems.push(TrailProblem::RowCountMismatch {
            header: header.row_count,
            found: event_lines,
        });
    }
    let chain = verify_events(&events);
    if let Some(first_bad_seq) = chain.first_bad_seq {
        problems.push(TrailProblem::ChainBroken { first_bad_seq });
    } else if chain.tail_hash != header.head_hash {
        problems.push(TrailProblem::HeadHashMismatch);
    }
    TrailVerification {
        digest_ok,
        problems,
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::test_actor;
    use super::super::{AuditAction, AuditEventDraft, append};
    use super::*;
    use crate::connection::testing::empty_ledger;

    const DIGEST: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn utc(text: &str) -> UtcTimestamp {
        text.parse().expect("a UTC time")
    }

    fn ledger_with(rows: u32) -> crate::connection::testing::TestLedger {
        let mut test = empty_ledger();
        let actor = test_actor().actor_ref();
        for n in 1..=rows {
            let draft = AuditEventDraft {
                action: AuditAction::new("DOCUMENT_POSTED").expect("an action"),
                object_ref: format!("document:{n}"),
                payload_digest: DIGEST.to_owned(),
                utc: utc("2030-01-05T09:00:00Z"),
            };
            append(&mut test.ledger, &draft, &actor).expect("appends");
        }
        test
    }

    fn exported(rows: u32) -> (String, String) {
        let test = ledger_with(rows);
        let export = export_trail(&test.ledger, "vault-1", 25, utc("2030-02-01T10:00:00Z"))
            .expect("exports");
        let text = export.to_jsonl().expect("writes");
        let detached = detached_sha256(&text, "trail.jsonl");
        (text, detached)
    }

    /// The same text with a new digest file, so only the lines are judged.
    fn rehash(text: &str) -> String {
        detached_sha256(text, "trail.jsonl")
    }

    #[test]
    fn an_export_has_a_header_then_one_line_per_row_and_verifies() {
        let (text, detached) = exported(3);
        assert_eq!(text.lines().count(), 4);
        assert!(text.ends_with('\n'));
        let header: AuditTrailHeader =
            serde_json::from_str(text.lines().next().unwrap()).expect("a header");
        assert_eq!(header.row_count, 3);
        assert_eq!(header.vault_id, "vault-1");
        assert_eq!(header.schema_version, 25);
        let verified = verify_trail_text(&text, &detached);
        assert!(verified.ok(), "{verified:?}");
    }

    #[test]
    fn the_header_head_hash_is_the_hash_of_the_last_row() {
        let test = ledger_with(2);
        let export = export_trail(&test.ledger, "v", 1, utc("2030-02-01T10:00:00Z")).unwrap();
        assert_eq!(export.header.head_hash, export.events.last().unwrap().hash);
    }

    #[test]
    fn an_empty_chain_exports_a_header_with_zero_rows() {
        let test = empty_ledger();
        let export = export_trail(&test.ledger, "v", 1, utc("2030-02-01T10:00:00Z")).unwrap();
        assert_eq!(export.header.row_count, 0);
        assert_eq!(export.header.head_hash, ZERO_HASH);
        let text = export.to_jsonl().unwrap();
        assert!(verify_trail_text(&text, &rehash(&text)).ok());
    }

    #[test]
    fn export_writes_no_row() {
        let test = ledger_with(2);
        let before = test
            .ledger
            .connection
            .query_row("SELECT COUNT(*) FROM l1_audit_event", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap();
        export_trail(&test.ledger, "v", 1, utc("2030-02-01T10:00:00Z")).unwrap();
        let after = test
            .ledger
            .connection
            .query_row("SELECT COUNT(*) FROM l1_audit_event", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn one_altered_byte_in_any_line_fails() {
        let (text, detached) = exported(3);
        for line_index in 0..text.lines().count() {
            let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
            let line = &mut lines[line_index];
            let at = line.len() / 2;
            let flipped = if &line[at..=at] == "a" { "b" } else { "a" };
            line.replace_range(at..=at, flipped);
            let altered = format!("{}\n", lines.join("\n"));
            let verified = verify_trail_text(&altered, &detached);
            assert!(!verified.digest_ok, "line {line_index}");
            assert!(!verified.ok(), "line {line_index}");
        }
    }

    #[test]
    fn an_altered_line_fails_the_lines_even_when_the_digest_file_is_remade() {
        let (text, _) = exported(3);
        let altered = text.replacen("document:2", "document:9", 1);
        let verified = verify_trail_text(&altered, &rehash(&altered));
        assert!(verified.digest_ok);
        assert_eq!(
            verified.problems,
            vec![TrailProblem::ChainBroken { first_bad_seq: 2 }]
        );
    }

    #[test]
    fn a_removed_middle_line_fails_the_row_count_and_the_chain() {
        let (text, _) = exported(3);
        let kept: Vec<&str> = text
            .lines()
            .enumerate()
            .filter(|(index, _)| *index != 2)
            .map(|(_, line)| line)
            .collect();
        let shortened = format!("{}\n", kept.join("\n"));
        let verified = verify_trail_text(&shortened, &rehash(&shortened));
        assert!(verified.problems.contains(&TrailProblem::RowCountMismatch {
            header: 3,
            found: 2
        }));
        assert!(
            verified
                .problems
                .contains(&TrailProblem::ChainBroken { first_bad_seq: 2 })
        );
    }

    #[test]
    fn a_removed_last_line_fails_the_row_count_and_the_head_hash() {
        let (text, _) = exported(3);
        let kept: Vec<&str> = text.lines().take(3).collect();
        let shortened = format!("{}\n", kept.join("\n"));
        let verified = verify_trail_text(&shortened, &rehash(&shortened));
        assert!(verified.problems.contains(&TrailProblem::RowCountMismatch {
            header: 3,
            found: 2
        }));
        assert!(verified.problems.contains(&TrailProblem::HeadHashMismatch));
    }

    #[test]
    fn a_wrong_detached_digest_or_a_missing_header_fails() {
        let (text, detached) = exported(1);
        let wrong = detached.replacen(&detached[..1], "0", 1);
        let wrong = if wrong == detached {
            detached.replacen(&detached[..1], "1", 1)
        } else {
            wrong
        };
        assert!(!verify_trail_text(&text, &wrong).digest_ok);
        let headless: String = text.lines().skip(1).map(|l| format!("{l}\n")).collect();
        let verified = verify_trail_text(&headless, &rehash(&headless));
        assert_eq!(verified.problems, vec![TrailProblem::HeaderInvalid]);
    }

    #[test]
    fn a_line_that_is_not_an_event_is_named_by_its_line_number() {
        let (text, _) = exported(2);
        let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
        lines[2] = "not json".to_owned();
        let broken = format!("{}\n", lines.join("\n"));
        let verified = verify_trail_text(&broken, &rehash(&broken));
        assert!(
            verified
                .problems
                .contains(&TrailProblem::LineInvalid { line: 3 })
        );
    }

    #[test]
    fn verify_events_names_a_row_whose_hash_is_not_the_hash_of_its_fields() {
        let test = ledger_with(2);
        let mut events = super::super::list_events(&test.ledger, &AuditFilter::default()).unwrap();
        assert!(verify_events(&events).ok);
        events[1].object_ref = "document:77".to_owned();
        let checked = verify_events(&events);
        assert!(!checked.ok);
        assert_eq!(checked.first_bad_seq, Some(2));
    }
}

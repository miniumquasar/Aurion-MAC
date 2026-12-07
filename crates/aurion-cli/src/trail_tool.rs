//! `aurion-cli verify-trail <file>` (S14): checks an exported audit trail on a machine with no vault.
//!
//! It reads the trail and its detached SHA-256 file (`<file>.sha256`), checks the digest and the
//! row count, and recomputes the whole hash chain from the lines alone. It opens no vault and
//! needs no key.

use std::fs;
use std::path::Path;

use aurion_l1_ledger::audit::{TrailProblem, verify_trail_text};

/// What a check of a trail file found.
#[derive(Debug, PartialEq, Eq)]
pub enum TrailOutcome {
    /// The file is sound: its row count and the hash of its last row.
    Sound { rows: i64, head_hash: String },
    /// The file is read but does not verify: one line of text per problem.
    Unsound(Vec<String>),
    /// A file could not be read.
    Unreadable(String),
}

fn describe(problem: &TrailProblem) -> String {
    match problem {
        TrailProblem::HeaderInvalid => "the first line is not a trail header".to_owned(),
        TrailProblem::LineInvalid { line } => format!("line {line} is not an audit event"),
        TrailProblem::RowCountMismatch { header, found } => {
            format!("the header says {header} rows and the file holds {found}")
        }
        TrailProblem::ChainBroken { first_bad_seq } => {
            format!("the hash chain breaks at sequence number {first_bad_seq}")
        }
        TrailProblem::HeadHashMismatch => {
            "the header's head hash is not the hash of the last row".to_owned()
        }
    }
}

/// Checks the trail at `file` against `<file>.sha256`.
pub fn verify_file(file: &Path) -> TrailOutcome {
    let Ok(trail) = fs::read_to_string(file) else {
        return TrailOutcome::Unreadable(format!("{}: cannot be read", file.display()));
    };
    let mut detached_name = file.as_os_str().to_owned();
    detached_name.push(".sha256");
    let detached_file = Path::new(&detached_name);
    let Ok(detached) = fs::read_to_string(detached_file) else {
        return TrailOutcome::Unreadable(format!("{}: cannot be read", detached_file.display()));
    };
    let verified = verify_trail_text(&trail, &detached);
    let mut causes = Vec::new();
    if !verified.digest_ok {
        causes.push("the SHA-256 of the file is not the one its detached file names".to_owned());
    }
    causes.extend(verified.problems.iter().map(describe));
    if !causes.is_empty() {
        return TrailOutcome::Unsound(causes);
    }
    let header: serde_json::Value = trail
        .lines()
        .next()
        .and_then(|line| serde_json::from_str(line).ok())
        .unwrap_or(serde_json::Value::Null);
    TrailOutcome::Sound {
        rows: header["row_count"].as_i64().unwrap_or(0),
        head_hash: header["head_hash"].as_str().unwrap_or_default().to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurion_l1_ledger::audit::testing::test_actor;
    use aurion_l1_ledger::audit::{
        AuditAction, AuditEventDraft, append, detached_sha256, export_trail,
    };
    use aurion_l1_ledger::{LedgerConnection, MIGRATIONS};
    use rusqlite::Connection;

    fn trail_of(rows: u32) -> String {
        let connection = Connection::open_in_memory().unwrap();
        for migration in MIGRATIONS {
            connection.execute_batch(migration.sql).unwrap();
        }
        let mut ledger = LedgerConnection::new(connection).unwrap();
        let actor = test_actor().actor_ref();
        for n in 1..=rows {
            let draft = AuditEventDraft {
                action: AuditAction::new("DOCUMENT_POSTED").unwrap(),
                object_ref: format!("document:{n}"),
                payload_digest: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
                    .to_owned(),
                utc: "2030-01-05T09:00:00Z".parse().unwrap(),
            };
            append(&mut ledger, &draft, &actor).unwrap();
        }
        export_trail(&ledger, "v", 1, "2030-02-01T10:00:00Z".parse().unwrap())
            .unwrap()
            .to_jsonl()
            .unwrap()
    }

    fn write(dir: &Path, text: &str, detached_for: &str) -> std::path::PathBuf {
        let file = dir.join("trail.jsonl");
        fs::write(&file, text).unwrap();
        fs::write(
            dir.join("trail.jsonl.sha256"),
            detached_sha256(detached_for, "trail.jsonl"),
        )
        .unwrap();
        file
    }

    #[test]
    fn a_sound_trail_verifies_and_reports_its_rows_and_head() {
        let dir = tempfile::tempdir().unwrap();
        let text = trail_of(3);
        let file = write(dir.path(), &text, &text);
        match verify_file(&file) {
            TrailOutcome::Sound { rows, head_hash } => {
                assert_eq!(rows, 3);
                assert_eq!(head_hash.len(), 64);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn one_altered_byte_fails_the_digest() {
        let dir = tempfile::tempdir().unwrap();
        let text = trail_of(2);
        let altered = text.replacen("document:2", "document:9", 1);
        let file = write(dir.path(), &altered, &text);
        let TrailOutcome::Unsound(causes) = verify_file(&file) else {
            panic!("expected unsound");
        };
        assert!(causes.iter().any(|c| c.contains("SHA-256")), "{causes:?}");
    }

    #[test]
    fn a_removed_line_fails_the_row_count_and_the_chain_even_with_a_remade_digest() {
        let dir = tempfile::tempdir().unwrap();
        let text = trail_of(3);
        let kept: Vec<&str> = text
            .lines()
            .enumerate()
            .filter(|(i, _)| *i != 2)
            .map(|(_, l)| l)
            .collect();
        let shortened = format!("{}\n", kept.join("\n"));
        let file = write(dir.path(), &shortened, &shortened);
        let TrailOutcome::Unsound(causes) = verify_file(&file) else {
            panic!("expected unsound");
        };
        assert!(
            causes.iter().any(|c| c.contains("header says 3 rows")),
            "{causes:?}"
        );
        assert!(
            causes
                .iter()
                .any(|c| c.contains("breaks at sequence number 2")),
            "{causes:?}"
        );
    }

    #[test]
    fn a_missing_file_or_detached_file_is_unreadable() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            verify_file(&dir.path().join("nothing")),
            TrailOutcome::Unreadable(_)
        ));
        let file = dir.path().join("trail.jsonl");
        fs::write(&file, trail_of(1)).unwrap();
        assert!(
            matches!(verify_file(&file), TrailOutcome::Unreadable(why) if why.contains(".sha256"))
        );
    }
}

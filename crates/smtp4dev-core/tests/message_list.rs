//! Message list indexes (migration shared with 3.x) and the list queries.
use chrono::{Duration, TimeZone, Utc};
use rusqlite::{params, Connection};
use smtp4dev_core::db::{Database, MessageDb, MessageQuery, NewMessage};
use std::path::{Path, PathBuf};
use uuid::Uuid;

const MIGRATION: &str = "20261210072101_AddMessageListIndexes";
const INDEXES: [&str; 3] = [
    "IX_Messages_MailboxFolderId_ReceivedDate",
    "IX_Messages_MailboxId_ReceivedDate",
    "IX_Messages_SessionId",
];

fn temp_db(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("smtp4dev-{name}-{}.db", Uuid::new_v4()))
}

fn remove(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let mut file = path.as_os_str().to_os_string();
        file.push(suffix);
        let _ = std::fs::remove_file(file);
    }
}

fn old_database(name: &str) -> PathBuf {
    let path = temp_db(name);
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/parity/fixtures/smtp4dev-3.20.1-upgrade.db");
    std::fs::copy(fixture, &path).unwrap();
    path
}

/// Index names with their root pages; a dropped and recreated index moves.
fn message_indexes(path: &Path) -> Vec<(String, i64)> {
    let conn = Connection::open(path).unwrap();
    let mut stmt = conn
        .prepare("SELECT name, rootpage FROM sqlite_master WHERE type = 'index' AND tbl_name = 'Messages' AND name LIKE 'IX_%' ORDER BY name")
        .unwrap();
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    rows.map(Result::unwrap).collect()
}

fn assert_migrated(path: &Path) {
    let names: Vec<String> = message_indexes(path).into_iter().map(|i| i.0).collect();
    assert_eq!(names, INDEXES);
    let conn = Connection::open(path).unwrap();
    let recorded: i64 = conn
        .query_row("SELECT COUNT(*) FROM __EFMigrationsHistory WHERE MigrationId = ?1", params![MIGRATION], |r| r.get(0))
        .unwrap();
    assert_eq!(recorded, 1);
}

/// Opens twice and checks the second start leaves the indexes alone.
fn open_twice(path: &Path) {
    drop(Database::open(Some(path), false).unwrap());
    assert_migrated(path);
    let first = message_indexes(path);
    drop(Database::open(Some(path), false).unwrap());
    assert_migrated(path);
    assert_eq!(message_indexes(path), first);
}

#[test]
fn new_database_has_message_list_indexes() {
    let path = temp_db("new");
    open_twice(&path);
    remove(&path);
}

#[test]
fn old_database_without_the_migration_is_upgraded() {
    let path = old_database("upgrade");
    assert!(message_indexes(&path).iter().any(|i| i.0 == "IX_Messages_MailboxId"));
    open_twice(&path);
    remove(&path);
}

#[test]
fn old_database_with_the_migration_already_applied_is_left_alone() {
    let path = old_database("applied");
    // What the 3.x migration does.
    Connection::open(&path)
        .unwrap()
        .execute_batch(&format!(
            "DROP INDEX IX_Messages_MailboxFolderId;
             DROP INDEX IX_Messages_MailboxId;
             CREATE INDEX IX_Messages_MailboxFolderId_ReceivedDate ON Messages (MailboxFolderId, ReceivedDate);
             CREATE INDEX IX_Messages_MailboxId_ReceivedDate ON Messages (MailboxId, ReceivedDate);
             INSERT INTO __EFMigrationsHistory (MigrationId, ProductVersion) VALUES ('{MIGRATION}', '10.0.0');"
        ))
        .unwrap();
    let before = message_indexes(&path);
    open_twice(&path);
    assert_eq!(message_indexes(&path), before);
    remove(&path);
}

fn ids(messages: &[MessageDb]) -> Vec<String> {
    messages.iter().map(|m| m.id.to_string().to_uppercase()).collect()
}

/// The list query as it was before filtering by folder ID, used as the oracle.
fn joined_ids(conn: &Connection, mailbox: &str, folder: &str, search: &str, column: &str, dir: &str) -> Vec<String> {
    let sql = format!(
        "SELECT upper(m.Id) FROM Messages m JOIN Mailboxes mb ON mb.Id = m.MailboxId \
         JOIN MailboxFolders mf ON mf.Id = m.MailboxFolderId \
         WHERE mb.Name = ?1 AND mf.Name = ?2 AND instr(lower(coalesce(m.Subject,'')), ?3) >= iif(?3 = '', 0, 1) \
         ORDER BY m.\"{column}\" {dir}, m.ImapUid {dir}"
    );
    let mut stmt = conn.prepare(&sql).unwrap();
    let rows = stmt.query_map(params![mailbox, folder, search], |r| r.get(0)).unwrap();
    rows.map(Result::unwrap).collect()
}

#[test]
fn list_paging_ordering_search_and_counts_match_the_joined_query() {
    let path = temp_db("lists");
    let db = Database::open(Some(&path), false).unwrap();
    let start = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
    let mut folders = Vec::new();
    for mailbox in ["Default", "Other"] {
        for folder in ["INBOX", "Sent"] {
            folders.push(db.ensure_folder(mailbox, folder).unwrap());
        }
    }
    for i in 0..60 {
        let folder = &folders[i % folders.len()];
        db.insert_message(
            NewMessage {
                mailbox_id: folder.mailbox_id,
                mailbox_folder_id: Some(folder.id),
                // Ties in both sort keys, and dates out of insertion order.
                received_date: start + Duration::minutes(((i * 7) % 11) as i64),
                subject: Some(format!("{} {}", if i % 3 == 0 { "report" } else { "hello" }, i % 5)),
                to: "user@example.com".into(),
                ..Default::default()
            },
            0,
        )
        .unwrap();
    }
    let conn = Connection::open(&path).unwrap();

    let check = || {
        for mailbox in ["Default", "Other", "Missing"] {
            for folder in ["INBOX", "Sent", "inbox"] {
                for search in ["", "report"] {
                    for (sort, column, descending) in [("receivedDate", "ReceivedDate", true), ("receivedDate", "ReceivedDate", false), ("subject", "Subject", false)] {
                        let expected = joined_ids(&conn, mailbox, folder, search, column, if descending { "DESC" } else { "ASC" });
                        for (page, page_size) in [(1, 4), (2, 4), (4, 4), (1, 100)] {
                            let (messages, count) = db
                                .query_messages(&MessageQuery {
                                    mailbox_name: mailbox.into(),
                                    folder_name: folder.into(),
                                    search_terms: Some(search.into()),
                                    sort_column: sort.into(),
                                    sort_descending: descending,
                                    page,
                                    page_size,
                                })
                                .unwrap();
                            let skip = ((page - 1) * page_size) as usize;
                            let wanted: Vec<String> = expected.iter().skip(skip).take(page_size as usize).cloned().collect();
                            assert_eq!(count as usize, expected.len());
                            assert_eq!(ids(&messages), wanted, "{mailbox}/{folder} {search} {sort} {descending} page {page}");
                        }
                    }
                }
            }
            let inbox = joined_ids(&conn, mailbox, "INBOX", "", "ReceivedDate", "DESC");
            assert_eq!(ids(&db.new_messages(mailbox, None, 5).unwrap()), inbox.iter().take(5).cloned().collect::<Vec<_>>());
            for (position, id) in inbox.iter().enumerate() {
                let newer = db.new_messages(mailbox, Some(Uuid::parse_str(id).unwrap()), 100).unwrap();
                assert_eq!(ids(&newer), inbox[..position].to_vec());
            }
        }
    };
    check();

    // Mailbox names are not unique in the schema, so two folders can match.
    let other = folders[2].mailbox_id;
    conn.execute("UPDATE Mailboxes SET Name = 'Default' WHERE upper(Id) = upper(?1)", params![other.to_string()]).unwrap();
    check();

    drop(conn);
    drop(db);
    remove(&path);
}

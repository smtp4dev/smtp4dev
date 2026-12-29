use chrono::{Duration as ChronoDuration, TimeZone, Utc};
use smtp4dev_core::db::{Database, MessageQuery, NewMessage, SessionDb};
use smtp4dev_core::mime;
use smtp4dev_core::model::ServerDto;
use smtp4dev_core::relay::{
    build_outgoing_eml, parse_outgoing_address, parse_outgoing_addresses, sanitize_header_value,
    validate_envelope_address, OutgoingAttachment, OutgoingMessage,
};
use uuid::Uuid;

#[test]
fn addresses_with_commas_are_preserved_and_injection_is_rejected() {
    let parsed = parse_outgoing_addresses("\"Doe, Jane\" <jane@example.com>, bob@example.com").unwrap();
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].address, "jane@example.com");
    assert_eq!(parsed[0].formatted, "\"Doe, Jane\" <jane@example.com>");
    assert_eq!(parsed[1].address, "bob@example.com");
    assert_eq!(parsed[1].formatted, "bob@example.com");

    assert!(parse_outgoing_address("a@example.com\r\nBcc: evil@example.com").is_err());
    assert!(parse_outgoing_addresses("a@example.com\n, b@example.com").is_err());
    assert!(parse_outgoing_address("two@example.com, three@example.com").is_err());
    assert!(validate_envelope_address("a@example.com\r\nRCPT TO:<x@example.com>").is_err());
    assert!(validate_envelope_address("not an address").is_err());
    assert!(validate_envelope_address("").is_err());
}

#[test]
fn outgoing_message_sanitizes_headers_and_attachment_metadata() {
    let msg = OutgoingMessage {
        from: "Me\r\nX-Evil: injected <me@example.com>".into(),
        to: vec!["You\r\nBcc: victim@example.com <you@example.com>".into()],
        cc: vec!["cc@example.com".into()],
        subject: "Hello\r\nBcc: hidden@example.com".into(),
        body_html: "<p>body</p>".into(),
        attachments: vec![OutgoingAttachment {
            file_name: "evil\"\r\nX-Injected: yes.txt".into(),
            content_type: "text/plain\r\nX-Injected: yes".into(),
            data: b"payload".to_vec(),
        }],
        headers: vec![
            ("X-Good".into(), "value\r\nX-Injected: yes".into()),
            ("Bad\r\nName".into(), "value".into()),
            (":".into(), "ignored".into()),
        ],
    };
    let raw = String::from_utf8(build_outgoing_eml(&msg, "host\r\nX-Evil: yes")).unwrap();
    assert!(!raw.contains("\r\nBcc:"));
    assert!(!raw.contains("\r\nX-Injected:"));
    assert!(!raw.contains("\r\nX-Evil:"));
    assert!(raw.contains("Subject: Hello  Bcc: hidden@example.com\r\n"));
    assert!(raw.contains("From: Me  X-Evil: injected <me@example.com>\r\n"));
    assert!(raw.contains("To: You  Bcc: victim@example.com <you@example.com>\r\n"));
    assert!(raw.contains("X-Good: value  X-Injected: yes\r\n"));
    assert!(!raw.contains("\r\nBad Name:"));
    assert!(raw.contains("filename=\"evil\\\"  X-Injected: yes.txt\""));
    assert!(raw.contains("Content-Type: text/plain  X-Injected: yes; name="));
    assert_eq!(sanitize_header_value(" a\r\nb\0c "), "a  b c");
}

#[test]
fn absent_content_disposition_with_filename_is_treated_as_attachment() {
    let raw = concat!(
        "From: sender@example.com\r\n",
        "To: \"Doe, John\" <john@example.com>, \"Smith, Jane\" <jane@example.com>\r\n",
        "Subject: Attachment without disposition\r\n",
        "MIME-Version: 1.0\r\n",
        "Content-Type: multipart/mixed; boundary=\"b\"\r\n",
        "\r\n",
        "--b\r\n",
        "Content-Type: text/plain\r\n",
        "\r\n",
        "hello\r\n",
        "--b\r\n",
        "Content-Type: application/pdf; name=\"report.pdf\"\r\n",
        "Content-Transfer-Encoding: base64\r\n",
        "\r\n",
        "JVBERi0=\r\n",
        "--b--\r\n"
    );
    let db = smtp4dev_core::db::MessageDb {
        id: Uuid::new_v4(),
        to: Some("john@example.com, jane@example.com".into()),
        data: raw.as_bytes().to_vec(),
        ..Default::default()
    };
    let dto = mime::build_message_dto(&db);
    assert_eq!(
        dto.to,
        vec![
            "\"Doe, John\" <john@example.com>".to_string(),
            "\"Smith, Jane\" <jane@example.com>".to_string()
        ]
    );
    let root = &dto.parts[0];
    let attachment = root
        .child_parts
        .iter()
        .find(|p| p.name.contains("report.pdf"))
        .expect("attachment part present");
    assert!(attachment.is_attachment);
    assert!(root
        .attachments
        .iter()
        .any(|a| a.file_name.as_deref() == Some("report.pdf")));
    assert!(root
        .warnings
        .iter()
        .any(|w| w.details.contains("should have \"Content-Disposition: attachment\"")));
    let text = root
        .child_parts
        .iter()
        .find(|p| p.name.contains("text/plain"))
        .expect("text part present");
    assert!(!text.is_attachment);

    let converted = mime::convert_message(
        raw.as_bytes(),
        Some("sender@example.com"),
        &["john@example.com".into(), "jane@example.com".into()],
        &["john@example.com".into(), "jane@example.com".into()],
        false,
        false,
        false,
        Utc::now(),
    )
    .unwrap();
    assert_eq!(converted.attachment_count, 1);
}

fn insert_message(
    db: &Database,
    mailbox: &str,
    folder: &str,
    subject: &str,
    received: chrono::DateTime<Utc>,
    unread: bool,
) -> Uuid {
    let mb = db.ensure_mailbox_and_folders(mailbox).unwrap();
    let folder_id = mb
        .folders
        .iter()
        .find(|f| f.name.as_deref() == Some(folder))
        .unwrap()
        .id;
    db.insert_message(
        NewMessage {
            id: Uuid::new_v4(),
            from: Some("from@example.com".into()),
            to: "to@example.com".into(),
            delivered_to: "to@example.com".into(),
            received_date: received,
            subject: Some(subject.into()),
            data: format!("From: from@example.com\r\nTo: to@example.com\r\nSubject: {subject}\r\n\r\nbody").into_bytes(),
            mailbox_id: mb.id,
            mailbox_folder_id: Some(folder_id),
            is_unread: unread,
            analysis_status: Some("complete".into()),
            ..Default::default()
        },
        0,
    )
    .unwrap()
    .id
}

#[test]
fn summary_and_new_message_queries_omit_raw_eml_data() {
    let db = Database::open(None, true).unwrap();
    let base = Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap();
    let m1 = insert_message(&db, "Default", "INBOX", "one", base, true);
    let m2 = insert_message(&db, "Default", "INBOX", "two", base + ChronoDuration::seconds(1), true);
    let m3 = insert_message(&db, "Default", "INBOX", "three", base + ChronoDuration::seconds(2), false);
    let m4 = insert_message(&db, "Default", "Sent", "sent", base + ChronoDuration::seconds(3), true);

    let (rows, count) = db
        .query_messages(&MessageQuery {
            mailbox_name: "Default".into(),
            folder_name: "INBOX".into(),
            search_terms: None,
            sort_column: "receivedDate".into(),
            sort_descending: true,
            page: 1,
            page_size: 10,
        })
        .unwrap();
    assert_eq!(count, 3);
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|m| m.data.is_empty()), "summary query must not load EML blobs");
    assert_eq!(rows[0].id, m3);

    let newer = db.new_messages("Default", Some(m2), 10).unwrap();
    assert_eq!(newer.iter().map(|m| m.id).collect::<Vec<_>>(), vec![m3]);
    assert!(newer[0].data.is_empty());

    let after_first = db.new_messages("Default", Some(m1), 10).unwrap();
    assert_eq!(after_first.iter().map(|m| m.id).collect::<Vec<_>>(), vec![m3, m2]);
    assert!(after_first.iter().all(|m| m.data.is_empty()));

    let latest_two = db.new_messages("Default", None, 2).unwrap();
    assert_eq!(latest_two.len(), 2);
    assert_eq!(latest_two[0].id, m3);
    assert_eq!(latest_two[1].id, m2);
    assert!(!latest_two.iter().any(|m| m.id == m4));
    assert!(db.new_messages("Default", Some(m2), 0).unwrap().is_empty());
}

#[test]
fn mailbox_cleanup_removes_stale_mailboxes_and_their_messages() {
    let db = Database::open(None, true).unwrap();
    let base = Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap();
    insert_message(&db, "Default", "INBOX", "keep", base, true);
    insert_message(&db, "Extra", "INBOX", "remove", base, true);
    assert_eq!(db.mailboxes().unwrap().len(), 2);

    let deleted = db.delete_mailboxes_not_named(&["Default".into()]).unwrap();
    assert_eq!(deleted, vec!["Extra".to_string()]);
    let names: Vec<String> = db.mailboxes().unwrap().into_iter().map(|m| m.name).collect();
    assert_eq!(names, vec!["Default".to_string()]);
    let (extra_rows, extra_count) = db
        .query_messages(&MessageQuery {
            mailbox_name: "Extra".into(),
            folder_name: "INBOX".into(),
            search_terms: None,
            sort_column: "receivedDate".into(),
            sort_descending: true,
            page: 1,
            page_size: 10,
        })
        .unwrap();
    assert_eq!(extra_count, 0);
    assert!(extra_rows.is_empty());
}

#[test]
fn trimming_sessions_keeps_active_sessions_and_newest_ended() {
    let db = Database::open(None, true).unwrap();
    let base = Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap();
    let active = SessionDb {
        id: Uuid::new_v4(),
        start_date: base,
        end_date: None,
        number_of_messages: 0,
        ..Default::default()
    };
    for i in 0..4 {
        let ended = SessionDb {
            id: Uuid::new_v4(),
            start_date: base + ChronoDuration::minutes(i),
            end_date: Some(base + ChronoDuration::minutes(i) + ChronoDuration::seconds(30)),
            number_of_messages: 1,
            ..Default::default()
        };
        db.insert_session(&ended, 0).unwrap();
    }
    db.insert_session(&active, 0).unwrap();
    db.trim_sessions(2).unwrap();
    let (sessions, count) = db.sessions(1, 100).unwrap();
    assert_eq!(count, 3);
    assert!(sessions.iter().any(|s| s.id == active.id));
    let ended_ids: Vec<Uuid> = sessions.iter().filter(|s| s.end_date.is_some()).map(|s| s.id).collect();
    assert_eq!(ended_ids.len(), 2);
    for session in &sessions {
        if session.id != active.id {
            assert!(session.end_date.is_some());
            assert!(session.start_date >= base + ChronoDuration::minutes(2));
        }
    }
}

#[test]
fn existing_mailbox_keeps_its_folder_set_on_upgrade() {
    let db = Database::open(None, true).unwrap();
    let fresh: Vec<String> = db
        .ensure_mailbox_and_folders("Legacy")
        .unwrap()
        .folders
        .into_iter()
        .filter_map(|f| f.name)
        .collect();
    assert_eq!(fresh, vec!["Archive", "Drafts", "INBOX", "Junk", "Sent", "Trash"]);

    // Simulate a 3.x mailbox that only has INBOX and Sent.
    for folder in ["Drafts", "Trash", "Junk", "Archive"] {
        db.delete_folder("Legacy", folder).unwrap();
    }
    let upgraded: Vec<String> = db
        .ensure_mailbox_and_folders("Legacy")
        .unwrap()
        .folders
        .into_iter()
        .filter_map(|f| f.name)
        .collect();
    assert_eq!(upgraded, vec!["INBOX", "Sent"]);
}

#[test]
fn self_signed_pfx_round_trips_certificate_and_key() {
    let certified = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let cert_der = certified.cert.der().as_ref();
    let key_der = certified.signing_key.serialize_der();
    let pfx = smtp4dev_core::certstore::write_pfx(cert_der, &key_der).unwrap();
    assert!(!pfx.is_empty());
    let loaded = smtp4dev_core::certstore::load_pfx(&pfx, "").unwrap();
    assert_eq!(loaded.certs.len(), 1);
    assert_eq!(loaded.certs[0].as_ref(), cert_der);
    assert!(!loaded.key.secret_der().is_empty());
}

#[test]
fn partial_server_dto_deserializes_with_defaults() {
    let dto: ServerDto = serde_json::from_str(r#"{"hostName":"partial-host"}"#).unwrap();
    assert_eq!(dto.host_name, "partial-host");
    assert_eq!(dto.port, 0);
    assert!(!dto.is_running);
    assert!(dto.locked_settings.is_empty());
    let empty: ServerDto = serde_json::from_str("{}").unwrap();
    assert_eq!(empty.imap_tls_mode, "None");
    assert_eq!(empty.pop3_tls_mode, "None");
    assert_eq!(empty.tls_mode, "None");
}

#[test]
fn v3_shaped_server_dto_without_extension_tls_modes_deserializes() {
    // 3.21.0 clients GET /api/Server then POST the same DTO; that DTO has no
    // imapTlsMode/pop3TlsMode extension fields. Missing values must default to
    // valid TLS modes instead of failing TlsMode::parse("").
    let dto: ServerDto = serde_json::from_str(
        r#"{"port":0,"hostName":"v3-host","tlsMode":"None","imapPort":143,"pop3Port":110}"#,
    )
    .unwrap();
    assert_eq!(dto.imap_tls_mode, "None");
    assert_eq!(dto.pop3_tls_mode, "None");
    assert_eq!(dto.tls_mode, "None");
}

#[test]
fn sessions_sorting_is_global_across_pages_and_keeps_active_last() {
    let db = Database::open(None, true).unwrap();
    let base = Utc.with_ymd_and_hms(2026, 2, 1, 9, 0, 0).unwrap();
    let mut ids = Vec::new();
    for i in 0..60 {
        let session = SessionDb {
            id: Uuid::new_v4(),
            start_date: base + ChronoDuration::minutes(i),
            end_date: if i == 59 { None } else { Some(base + ChronoDuration::minutes(i) + ChronoDuration::seconds(5)) },
            number_of_messages: 100 - i as i32,
            ..Default::default()
        };
        ids.push(session.id);
        db.insert_session(&session, 0).unwrap();
    }
    let (page1, count) = db.sessions_sorted(1, 50, Some("messages"), true).unwrap();
    let (page2, _) = db.sessions_sorted(2, 50, Some("messages"), true).unwrap();
    assert_eq!(count, 60);
    assert_eq!(page1.len(), 50);
    assert_eq!(page1[0].number_of_messages, 100);
    assert_eq!(page1[49].number_of_messages, 51);
    assert_eq!(page2[0].number_of_messages, 50);
    assert_eq!(page2[9].number_of_messages, 41);

    // Ascending Ended: earliest ended first, active session remains last.
    let (ended_asc, _) = db.sessions_sorted(1, 60, Some("ended"), false).unwrap();
    assert!(ended_asc[0].end_date.is_some());
    assert!(ended_asc[59].end_date.is_none());
    assert_eq!(ended_asc[59].id, ids[59]);
    // Descending Ended: latest ended first, active still last.
    let (ended_desc, _) = db.sessions_sorted(1, 60, Some("ended"), true).unwrap();
    assert!(ended_desc[0].end_date.is_some());
    assert!(ended_desc[59].end_date.is_none());
}

#[test]
fn imap_flags_reconcile_with_is_unread_after_other_implementation_writes() {
    let flags = smtp4dev_core::db::parse_db_flags(Some("Flagged,Seen"), true);
    assert!(flags.iter().any(|f| f.eq_ignore_ascii_case("Flagged")));
    assert!(!flags.iter().any(|f| f.eq_ignore_ascii_case("Seen")));
    let flags = smtp4dev_core::db::parse_db_flags(Some("Flagged"), false);
    assert!(flags.iter().any(|f| f.eq_ignore_ascii_case("Flagged")));
    assert!(flags.iter().any(|f| f.eq_ignore_ascii_case("Seen")));
}


#[test]
fn pagination_inputs_are_clamped_and_overflow_safe() {
    let db = Database::open(None, true).unwrap();
    let base = Utc.with_ymd_and_hms(2026, 2, 1, 9, 0, 0).unwrap();
    for i in 0..5 {
        let session = SessionDb {
            id: Uuid::new_v4(),
            start_date: base + ChronoDuration::minutes(i),
            end_date: Some(base + ChronoDuration::minutes(i) + ChronoDuration::seconds(1)),
            ..Default::default()
        };
        db.insert_session(&session, 0).unwrap();
    }
    let (rows, count) = db
        .sessions_sorted(i32::MAX, i32::MAX, Some("started"), true)
        .unwrap();
    assert_eq!(count, 5);
    assert!(rows.is_empty(), "huge page offset must not wrap or return rows");
    let (rows, count) = db.sessions_sorted(1, 100_000, Some("started"), true).unwrap();
    assert_eq!(count, 5);
    assert_eq!(rows.len(), 5);
}

#[test]
fn file_database_supports_concurrent_reads_and_recreate_removes_sidecars() {
    let dir = std::env::temp_dir().join(format!("smtp4dev-db-test-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("smtp4dev.db");
    let db = std::sync::Arc::new(Database::open(Some(&path), true).unwrap());
    let session_id = Uuid::new_v4();
    db.ensure_mailbox_and_folders("Concurrent").unwrap();
    db.insert_session(&SessionDb { id: session_id, start_date: Utc::now(), ..Default::default() }, 0).unwrap();

    let mut readers = Vec::new();
    for _ in 0..8 {
        let db = db.clone();
        readers.push(std::thread::spawn(move || {
            for _ in 0..50 {
                assert!(!db.mailboxes().unwrap().is_empty());
                assert!(db.session(session_id).unwrap().is_some());
            }
        }));
    }
    for _ in 0..20 {
        db.ensure_mailbox_and_folders("Concurrent").unwrap();
    }
    for reader in readers { reader.join().unwrap(); }
    drop(db);

    // A fresh database must not replay stale WAL/SHM contents.
    let wal = dir.join("smtp4dev.db-wal");
    let shm = dir.join("smtp4dev.db-shm");
    std::fs::write(&wal, b"stale-wal").unwrap();
    std::fs::write(&shm, b"stale-shm").unwrap();
    let recreated = Database::open(Some(&path), true).unwrap();
    // Reopening may create fresh WAL/SHM files, but stale contents must never
    // survive the recreate or be replayed into the new database.
    assert!(std::fs::read(&wal).ok().as_deref() != Some(b"stale-wal".as_slice()), "stale -wal sidecar survived recreate");
    assert!(std::fs::read(&shm).ok().as_deref() != Some(b"stale-shm".as_slice()), "stale -shm sidecar survived recreate");
    assert!(recreated.session(session_id).unwrap().is_none());
    drop(recreated);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn analysis_queue_is_bounded_and_recovers_after_completion() {
    let (queue, _rx) = smtp4dev_core::analysis::AnalysisQueue::new();
    let first = Uuid::new_v4();
    assert!(queue.enqueue(first, false));
    for _ in 1..10_000 {
        assert!(queue.enqueue(Uuid::new_v4(), false));
    }
    assert!(!queue.enqueue(Uuid::new_v4(), false), "queue must reject beyond its depth cap");
    assert!(!queue.mark_completed(first));
    assert!(queue.enqueue(Uuid::new_v4(), false), "completion frees queue capacity");
}


#[tokio::test]
async fn native_harper_grammar_checker_finds_known_lints_without_wasm_assets() {
    let log = smtp4dev_core::serverlog::ServerLog::new(4);
    let harper = smtp4dev_core::analysis::HarperService::new(&log).expect("harper-core integration must be available");
    assert!(harper.is_available);
    let result = harper.check("I could of gone to the store.", "american").await.unwrap();
    assert_eq!(result.status, "complete");
    assert!(result.lints.iter().any(|l| l.problem_text.eq_ignore_ascii_case("could of")
        && l.suggestions.iter().any(|s| s.eq_ignore_ascii_case("could have"))), "{:?}", result.lints);
    let empty = harper.check("   ", "american").await.unwrap();
    assert_eq!(empty.count, 0);
    assert_eq!(empty.status, "complete");
}


#[tokio::test]
async fn wasi_languagetool_scanner_checks_bundled_english_and_lists_all_languages() {
    let dir = std::env::temp_dir().join(format!("smtp4dev-lt-test-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    let service = smtp4dev_core::languagetool::LanguageToolService::new(&dir, &Default::default())
        .expect("bundled LanguageTool WASI scanner, manifest and English pack must be available");
    assert_eq!(service.languages.len(), 33);
    for lang in smtp4dev_core::languagetool::SUPPORTED_LANGUAGES {
        assert!(service.supports_language(lang), "missing LanguageTool support for {lang}");
    }
    assert!(service.supports_language("de-DE-x-simple-language"));
    assert!(service.supports_language("fr"));
    assert!(service.supports_language("de-DE"));
    assert!(!service.supports_language("xx"));
    assert!(!service.is_loaded(), "creating the service must not compile the scanner");
    let english = service.check("She was not been here since Monday.", "en").await.unwrap();
    assert_eq!(english.status, "complete");
    assert!(service.is_loaded(), "the first check compiles the scanner");
    assert!(!english.lints.is_empty(), "expected an English grammar diagnostic: {english:?}");
    let unsupported = service.check("Bonjour", "xx").await;
    assert!(unsupported.is_err(), "unsupported language should return an error");
    let _ = std::fs::remove_dir_all(&dir);
}


#[test]
fn grammar_checker_defaults_to_languagetool_and_accepts_off() {
    use smtp4dev_core::config::normalize_grammar_checker;
    assert_eq!(normalize_grammar_checker(None).unwrap(), "LanguageTool");
    assert_eq!(normalize_grammar_checker(Some("")).unwrap(), "LanguageTool");
    assert_eq!(normalize_grammar_checker(Some("lt")).unwrap(), "LanguageTool");
    assert_eq!(normalize_grammar_checker(Some("Harper")).unwrap(), "Harper");
    assert_eq!(normalize_grammar_checker(Some("off")).unwrap(), "Off");
    assert_eq!(normalize_grammar_checker(Some("disabled")).unwrap(), "Off");
    assert!(normalize_grammar_checker(Some("bogus")).is_err());
    assert!(smtp4dev_core::analysis::is_grammar_off("Off"));
    assert!(!smtp4dev_core::analysis::is_grammar_off("LanguageTool"));
    assert!(!smtp4dev_core::analysis::is_grammar_off("Harper"));
}

/// Compiling the bundled WASI scanners takes tens of seconds (minutes in debug
/// builds), so it must not happen before the protocol and web listeners start.
#[tokio::test]
async fn startup_does_not_compile_the_wasi_scanners() {
    let dir = std::env::temp_dir().join(format!("smtp4dev-startup-test-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    let args = vec!["--nousersettings".to_string(), format!("--baseappdatapath={}", dir.display()), "--db=".to_string()];
    let cli = smtp4dev_core::config::parse_cli(&args, false);
    let settings = smtp4dev_core::config::load_settings(&cli, None, false).unwrap();
    let state = smtp4dev_core::runtime::AppState::new(settings, false, Default::default(), false, false).await.unwrap();

    let rspamd = state.rspamd.clone().expect("bundled Rspamd WASI runtime must be available");
    let languagetool = state.languagetool.clone().expect("bundled LanguageTool WASI scanner must be available");
    assert!(!rspamd.is_loaded(), "startup compiled the Rspamd scanner");
    assert!(!languagetool.is_loaded(), "startup compiled the LanguageTool scanner");

    let message = b"From: a@example.test\r\nTo: b@example.test\r\nSubject: Hello\r\n\r\nHello there.\r\n";
    assert!(rspamd.check(message).await.unwrap().is_some());
    assert!(rspamd.is_loaded(), "the first scan compiles the scanner");
    let _ = std::fs::remove_dir_all(&dir);
}

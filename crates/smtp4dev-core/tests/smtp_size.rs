//! MAIL FROM SIZE parameter validation (RFC 1870).
use smtp4dev_core::config::{ClientOptions, DesktopOptions, RelayOptions, ServerOptions, Settings};
use smtp4dev_core::runtime::AppState;
use smtp4dev_core::smtp::SmtpServer;
use std::collections::BTreeMap;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

async fn reply(stream: &mut BufReader<TcpStream>) -> String {
    let mut line = String::new();
    stream.read_line(&mut line).await.unwrap();
    line.trim_end().to_string()
}

async fn command(stream: &mut BufReader<TcpStream>, line: &str) -> String {
    stream.get_mut().write_all(format!("{line}\r\n").as_bytes()).await.unwrap();
    reply(stream).await
}

#[tokio::test]
async fn mail_from_size_parameter_is_validated() {
    let server = ServerOptions {
        port: 0,
        bind_address: Some("127.0.0.1".into()),
        database: String::new(),
        max_message_size: Some(1000),
        ..ServerOptions::default()
    };
    let data_dir = std::env::temp_dir().join(format!("smtp4dev-size-{}", std::process::id()));
    let settings = Settings {
        server: server.clone(),
        relay: RelayOptions::default(),
        desktop: DesktopOptions::default(),
        client: ClientOptions::default(),
        raw: Default::default(),
        base_raw: Default::default(),
        data_dir: data_dir.clone(),
        content_root: data_dir,
        editable_settings_path: None,
        no_user_settings: true,
        debug_settings: false,
        install_path: None,
        tui: false,
        is_desktop: false,
    };
    let state = AppState::new(settings, false, BTreeMap::new(), false, false).await.unwrap();
    let smtp = SmtpServer::bind(&server, None).await.unwrap();
    let port = smtp.port;
    let (_shutdown, shutdown_rx) = tokio::sync::watch::channel(false);
    tokio::spawn(smtp.run(state, shutdown_rx));

    let mut stream = BufReader::new(TcpStream::connect(("127.0.0.1", port)).await.unwrap());
    reply(&mut stream).await;
    command(&mut stream, "HELO test").await;

    let bad = "501 5.5.2 Bad message size specified";
    for parameters in [
        "SIZE",
        "SIZE=",
        "SIZE=abc",
        "SIZE=-1",
        "SIZE=1.5",
        "SIZE=99999999999999999999",
        "BODY=8BITMIME   SIZE=abc",
        "  SIZE=abc   BODY=8BITMIME",
    ] {
        let line = format!("MAIL FROM:<a@example.com> {parameters}");
        assert_eq!(command(&mut stream, &line).await, bad, "{line}");
    }

    let too_big = command(&mut stream, "MAIL FROM:<a@example.com>   SIZE=1001").await;
    assert!(too_big.starts_with("552 "), "{too_big}");

    for parameters in ["SIZE=0", "size=1000", "  BODY=8BITMIME    SIZE=10  "] {
        let line = format!("MAIL FROM:<a@example.com> {parameters}");
        let accepted = command(&mut stream, &line).await;
        assert!(accepted.starts_with("250 "), "{line}: {accepted}");
        command(&mut stream, "RSET").await;
    }
}

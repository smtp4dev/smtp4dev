//! The native HTTPS listener must serve every protocol it advertises through
//! ALPN. Browsers pick HTTP/2 when offered, including for the notification
//! WebSocket (extended CONNECT, RFC 8441).
use axum::http::{Method, Request, StatusCode, Version};
use bytes::Bytes;
use smtp4dev_cli::{start_app, stop_app, StartArgs};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::{ClientConfig, RootCertStore};
use tokio_rustls::TlsConnector;

async fn connect(authority: &str, roots: &RootCertStore, alpn: &[u8]) -> TlsStream<TcpStream> {
    let mut config = ClientConfig::builder().with_root_certificates(roots.clone()).with_no_client_auth();
    config.alpn_protocols = vec![alpn.to_vec()];
    let tcp = TcpStream::connect(authority).await.unwrap();
    let tls = TlsConnector::from(Arc::new(config))
        .connect(ServerName::try_from("127.0.0.1").unwrap(), tcp)
        .await
        .unwrap();
    assert_eq!(tls.get_ref().1.alpn_protocol(), Some(alpn));
    tls
}

#[tokio::test]
async fn https_listener_serves_http2_and_http1() {
    let _ = tokio_rustls::rustls::crypto::ring::default_provider().install_default();
    let dir = std::env::temp_dir().join(format!("smtp4dev-https-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_string()]).unwrap();
    std::fs::write(dir.join("cert.pem"), cert.cert.pem()).unwrap();
    std::fs::write(dir.join("key.pem"), cert.signing_key.serialize_pem()).unwrap();
    let settings = serde_json::json!({
        "Kestrel": {"Certificates": {"Default": {"Path": dir.join("cert.pem"), "KeyPath": dir.join("key.pem")}}}
    });
    std::fs::write(dir.join("appsettings.json"), settings.to_string()).unwrap();
    let mut roots = RootCertStore::empty();
    roots.add(cert.cert.der().clone()).unwrap();

    let args = [
        format!("--baseappdatapath={}", dir.display()),
        "--db=".into(),
        "--smtpport=0".into(),
        "--imapport=0".into(),
        "--pop3port=0".into(),
    ];
    let app = start_app(StartArgs { is_desktop: false, fixed_urls: Some("https://127.0.0.1:0".into()), args: args.to_vec() })
        .await
        .unwrap();
    let authority = app.base_url.strip_prefix("https://").unwrap().trim_end_matches('/').to_string();

    tokio::time::timeout(Duration::from_secs(60), async {
        // HTTP/1.1 clients are unaffected.
        let mut http1 = connect(&authority, &roots, b"http/1.1").await;
        let request = format!("GET /api/Version HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n");
        http1.write_all(request.as_bytes()).await.unwrap();
        let mut response = vec![0; 15];
        http1.read_exact(&mut response).await.unwrap();
        assert_eq!(response, b"HTTP/1.1 200 OK");

        let (client, connection) = h2::client::handshake(connect(&authority, &roots, b"h2").await).await.unwrap();
        tokio::spawn(connection);
        let url = |path: &str| format!("https://{authority}{path}");

        let mut client = client.ready().await.unwrap();
        let request = Request::get(url("/api/Version")).body(()).unwrap();
        let response = client.send_request(request, true).unwrap().0.await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.version(), Version::HTTP_2);

        // HTTP/2 has no Host header; the cross-site check must still apply.
        let same_origin = format!("https://{authority}");
        for (origin, forbidden) in [("https://attacker.example", true), (same_origin.as_str(), false)] {
            client = client.ready().await.unwrap();
            let request = Request::delete(url("/api/Messages/*")).header("origin", origin).body(()).unwrap();
            let response = client.send_request(request, true).unwrap().0.await.unwrap();
            assert_eq!(response.status() == StatusCode::FORBIDDEN, forbidden, "{origin}: {}", response.status());
        }

        // Notification hub over an HTTP/2 WebSocket, as browsers open it.
        assert!(client.is_extended_connect_protocol_enabled(), "server must offer RFC 8441");
        client = client.ready().await.unwrap();
        let mut request = Request::builder()
            .method(Method::CONNECT)
            .uri(url("/hubs/notifications"))
            .header("origin", &same_origin)
            .header("sec-websocket-version", "13")
            .body(())
            .unwrap();
        request.extensions_mut().insert(h2::ext::Protocol::from_static("websocket"));
        let (response, mut send) = client.send_request(request, false).unwrap();
        let response = response.await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);

        // A masked (all-zero key) text frame carrying the SignalR handshake.
        let handshake = b"{\"protocol\":\"json\",\"version\":1}\x1e";
        let mut frame = vec![0x81, 0x80 | handshake.len() as u8, 0, 0, 0, 0];
        frame.extend_from_slice(handshake);
        send.send_data(Bytes::from(frame), false).unwrap();
        let mut body = response.into_body();
        let reply = body.data().await.unwrap().unwrap();
        assert_eq!(&reply[..], b"\x81\x03{}\x1e");
    })
    .await
    .expect("HTTPS requests timed out");

    stop_app(app).await;
    let _ = std::fs::remove_dir_all(&dir);
}

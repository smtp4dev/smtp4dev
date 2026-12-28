//! Regression test for #2161: with remote connections off, the SMTP, IMAP and
//! POP3 listeners are not reachable on the machine's network address.

use smtp4dev_core::config::ServerOptions;
use smtp4dev_core::imap::ImapServer;
use smtp4dev_core::pop3::Pop3Server;
use smtp4dev_core::smtp::SmtpServer;
use std::net::{IpAddr, SocketAddr, TcpStream, UdpSocket};
use std::time::Duration;

/// This machine's non-loopback IPv4 address. No packet is sent.
fn network_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

fn connects(ip: IpAddr, port: u16) -> bool {
    TcpStream::connect_timeout(&SocketAddr::new(ip, port), Duration::from_secs(2)).is_ok()
}

#[tokio::test]
async fn mail_listeners_follow_allow_remote_connections() {
    let remote = network_address();
    if remote.is_none() {
        eprintln!("no network address on this machine; only checking loopback");
    }
    for disable_ipv6 in [false, true] {
        for allow in [false, true] {
            let opts = ServerOptions {
                port: 0,
                allow_remote_connections: allow,
                disable_ipv6,
                ..Default::default()
            };
            // Listeners accept at the TCP level from the moment they are bound.
            let smtp = SmtpServer::bind(&opts, None).await.unwrap();
            let imap = ImapServer::bind(&opts, 0, None).await.unwrap();
            let pop3 = Pop3Server::bind(&opts, 0, None).await.unwrap();
            for (protocol, port) in [("SMTP", smtp.port), ("IMAP", imap.port), ("POP3", pop3.port)] {
                let context = format!("{protocol} allow={allow} disable_ipv6={disable_ipv6}");
                assert!(connects(IpAddr::from([127, 0, 0, 1]), port), "{context}: loopback must work");
                if let Some(ip) = remote {
                    assert_eq!(connects(ip, port), allow, "{context}: connect via {ip}");
                }
            }
        }
    }
}

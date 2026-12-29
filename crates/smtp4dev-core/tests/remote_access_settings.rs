//! Regression tests for #2161: remote access is off by default natively, on in
//! containers, and explicit settings keep their meaning.
//!
//! This file deliberately holds a single test because it changes process
//! environment variables.

use smtp4dev_core::config::{self, Settings};
use smtp4dev_core::model::ServerDto;
use std::path::{Path, PathBuf};

const ALLOW_ENV: &str = "ServerOptions__AllowRemoteConnections";
const BIND_ENV: &str = "ServerOptions__BindAddress";
const CONTAINER_ENV: &str = "DOTNET_RUNNING_IN_CONTAINER";

fn set_env(name: &str, value: Option<&str>) {
    // SAFETY: this test binary has one test and starts no other threads.
    unsafe {
        match value {
            Some(value) => std::env::set_var(name, value),
            None => std::env::remove_var(name),
        }
    }
}

struct Fixture {
    data_dir: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let data_dir = std::env::temp_dir().join(format!("smtp4dev-remote-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data_dir).unwrap();
        Self { data_dir }
    }

    fn write_user_settings(&self, json: Option<&str>) {
        let file = self.data_dir.join("appsettings.json");
        match json {
            Some(json) => std::fs::write(file, json).unwrap(),
            None => {
                let _ = std::fs::remove_file(file);
            }
        }
    }

    /// Loads with the shipped appsettings.json as the application defaults.
    fn load(&self, args: &[&str]) -> Settings {
        let mut all = vec!["--baseappdatapath".to_string(), self.data_dir.display().to_string()];
        all.extend(args.iter().map(|a| a.to_string()));
        let cli = config::parse_cli(&all, false);
        assert!(cli.error.is_none() && cli.bad_args.is_empty(), "{args:?}");
        let content_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        config::load_settings(&cli, Some(&content_root), false).unwrap()
    }

    fn save(&self, settings: &Settings, allow_remote_connections: bool) -> serde_json::Value {
        let dto = ServerDto {
            allow_remote_connections,
            port: settings.server.port,
            relay_smtp_port: settings.relay.smtp_port,
            ..Default::default()
        };
        config::persist_settings(settings, &dto, &Default::default()).unwrap();
        let text = std::fs::read_to_string(self.data_dir.join("appsettings.json")).unwrap();
        serde_json::from_str(&text).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.data_dir);
    }
}

#[test]
fn remote_access_defaults_and_explicit_settings() {
    for name in [ALLOW_ENV, BIND_ENV, CONTAINER_ENV, "KUBERNETES_SERVICE_HOST"] {
        set_env(name, None);
    }
    let fixture = Fixture::new();
    let allow = |settings: &Settings| settings.server.allow_remote_connections;

    // Defaults. The test host itself may be a container, so compare with detection.
    let native_default = config::running_in_container();
    assert_eq!(allow(&fixture.load(&[])), native_default);
    set_env(CONTAINER_ENV, Some("true"));
    assert!(allow(&fixture.load(&[])), "published container ports need a non-loopback listener");

    // An explicit value keeps its meaning from each source, natively and in a container.
    for container in [None, Some("true")] {
        set_env(CONTAINER_ENV, container);
        for value in [true, false] {
            let json = format!(r#"{{"ServerOptions":{{"AllowRemoteConnections":{value}}}}}"#);
            fixture.write_user_settings(Some(&json));
            assert_eq!(allow(&fixture.load(&[])), value, "file {value} {container:?}");

            fixture.write_user_settings(None);
            set_env(ALLOW_ENV, Some(&value.to_string()));
            assert_eq!(allow(&fixture.load(&[])), value, "environment {value} {container:?}");
            set_env(ALLOW_ENV, None);

            let flag = if value { "--allowremoteconnections+" } else { "--allowremoteconnections-" };
            assert_eq!(allow(&fixture.load(&[flag])), value, "command line {value} {container:?}");
        }

        fixture.write_user_settings(Some(r#"{"ServerOptions":{"BindAddress":"192.0.2.10"}}"#));
        assert_eq!(fixture.load(&[]).server.bind_address.as_deref(), Some("192.0.2.10"));
        set_env(BIND_ENV, Some("192.0.2.11"));
        assert_eq!(fixture.load(&[]).server.bind_address.as_deref(), Some("192.0.2.11"));
        let from_cli = fixture.load(&["--bindaddress=192.0.2.12"]);
        assert_eq!(from_cli.server.bind_address.as_deref(), Some("192.0.2.12"));
        assert!(from_cli.server.mail_reachable_remotely());
        set_env(BIND_ENV, None);
        fixture.write_user_settings(None);
    }

    // A settings file as written by 3.x (indented, only non-default values).
    set_env(CONTAINER_ENV, None);
    let v3_file = r#"{
  "ServerOptions": {
    "Port": 2525,
    "HostName": "build-server",
    "ImapPort": 1143,
    "TlsMode": "StartTls",
    "Users": [ { "Username": "alice", "Password": "secret", "DefaultMailbox": "Default" } ]
  },
  "RelayOptions": { "SmtpServer": "relay.example", "TlsMode": "StartTls" },
  "DesktopOptions": { "MinimiseToTrayIcon": false }
}"#;
    fixture.write_user_settings(Some(v3_file));
    let upgraded = fixture.load(&[]);
    assert_eq!(upgraded.server.port, 2525);
    assert_eq!(upgraded.server.host_name, "build-server");
    assert_eq!(upgraded.server.imap_port, Some(1143));
    assert_eq!(upgraded.server.users[0].username, "alice");
    assert_eq!(upgraded.relay.smtp_server, "relay.example");
    assert!(!upgraded.desktop.minimise_to_tray_icon);
    assert_eq!(allow(&upgraded), native_default, "3.x never wrote its default of true");

    // 3.x treats a missing key as true, so saving must keep an explicit false.
    let saved = fixture.save(&upgraded, false);
    assert_eq!(saved["ServerOptions"]["AllowRemoteConnections"], false);
    let saved = fixture.save(&fixture.load(&[]), false);
    assert_eq!(saved["ServerOptions"]["AllowRemoteConnections"], false);
    // Opting in from the UI survives a restart.
    let saved = fixture.save(&fixture.load(&[]), true);
    if !native_default {
        assert_eq!(saved["ServerOptions"]["AllowRemoteConnections"], true);
    }
    assert!(allow(&fixture.load(&[])));

    // Saving inside a container does not pin its default into the volume.
    set_env(CONTAINER_ENV, Some("true"));
    fixture.write_user_settings(None);
    let saved = fixture.save(&fixture.load(&[]), true);
    assert!(saved["ServerOptions"]["AllowRemoteConnections"].is_null(), "{saved}");
    set_env(CONTAINER_ENV, None);
}

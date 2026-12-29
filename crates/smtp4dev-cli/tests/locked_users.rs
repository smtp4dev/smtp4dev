//! When the users setting is locked, nobody may read the passwords, but other settings can still be saved.
use serde_json::{Value, json};
use smtp4dev_cli::{StartArgs, start_app, stop_app};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const ENV_USERNAME: &str = "ServerOptions__Users__1__Username";
const ENV_PASSWORD: &str = "ServerOptions__Users__1__Password";

#[derive(Debug, Clone, Copy, PartialEq)]
enum LockedBy {
    CommandLine,
    EnvironmentVariable,
    AllSettingsLocked,
}

async fn request(base_url: &str, method: &str, body: &str) -> (u16, String) {
    let authority = base_url.trim_start_matches("http://").trim_end_matches('/');
    let mut stream = TcpStream::connect(authority).await.unwrap();
    let request = format!(
        "{method} /api/Server HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    let status = response.split_whitespace().nth(1).unwrap().parse().unwrap();
    let body = response.split_once("\r\n\r\n").map(|(_, body)| body.to_string()).unwrap_or_default();
    (status, body)
}

async fn post(base_url: &str, server: &Value) -> (u16, String) {
    request(base_url, "POST", &server.to_string()).await
}

async fn check(locked_by: LockedBy) {
    let data_dir = std::env::temp_dir().join(format!("smtp4dev-locked-users-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&data_dir).unwrap();
    let settings_path = data_dir.join("appsettings.json");
    let saved_users = json!([{ "Username": "saved", "Password": "secret-saved" }]);
    std::fs::write(&settings_path, json!({ "ServerOptions": { "Users": saved_users, "SpamScoringEnabled": false, "GrammarChecker": "Off" } }).to_string()).unwrap();

    let mut args: Vec<String> = ["--urls=http://127.0.0.1:0", "--smtpport=0", "--imapport=0", "--pop3port=0", "--db="]
        .map(String::from)
        .to_vec();
    args.push(format!("--baseappdatapath={}", data_dir.display()));
    if locked_by == LockedBy::CommandLine {
        args.push("--user=boss=secret-boss".into());
    } else {
        // SAFETY: this binary has a single test, and no server is running at this point.
        unsafe {
            std::env::set_var(ENV_USERNAME, "boss");
            std::env::set_var(ENV_PASSWORD, "secret-boss");
        }
    }
    if locked_by == LockedBy::AllSettingsLocked {
        args.push("--locksettings".into());
    }

    let app = start_app(StartArgs { is_desktop: false, fixed_urls: None, args }).await.unwrap();
    unsafe {
        std::env::remove_var(ENV_USERNAME);
        std::env::remove_var(ENV_PASSWORD);
    }
    let url = app.base_url.clone();

    let (status, body) = request(&url, "GET", "").await;
    assert_eq!(status, 200, "{locked_by:?} {body}");
    assert!(!body.contains("secret-"), "{locked_by:?} returned a password: {body}");
    let mut server: Value = serde_json::from_str(&body).unwrap();
    assert!(server["lockedSettings"]["users"].is_string(), "{locked_by:?} {body}");
    assert_eq!(server["users"][0]["username"], "saved");
    assert_eq!(server["users"][1]["username"], "boss");

    if locked_by == LockedBy::AllSettingsLocked {
        assert_eq!(post(&url, &server).await.0, 401);
    } else {
        // What the web UI does: post back what it was given, with another setting changed
        server["numberOfMessagesToKeep"] = json!(42);
        let (status, body) = post(&url, &server).await;
        assert_eq!(status, 200, "{locked_by:?} {body}");

        // API clients may leave the password out, or send the one they already know
        let mut omitted = server.clone();
        omitted["users"][1].as_object_mut().unwrap().remove("password");
        assert_eq!(post(&url, &omitted).await.0, 200, "{locked_by:?} password omitted");
        let mut current = server.clone();
        current["users"][1]["password"] = json!("secret-boss");
        assert_eq!(post(&url, &current).await.0, 200, "{locked_by:?} password unchanged");

        for (property, value) in [("username", "other"), ("password", "other"), ("defaultMailbox", "other")] {
            let mut changed = server.clone();
            changed["users"][1][property] = json!(value);
            assert_eq!(post(&url, &changed).await.0, 401, "{locked_by:?} changed {property}");
        }
        let mut removed = server.clone();
        removed["users"].as_array_mut().unwrap().pop();
        assert_eq!(post(&url, &removed).await.0, 401, "{locked_by:?} removed a user");

        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&settings_path).unwrap()).unwrap();
        assert_eq!(saved["ServerOptions"]["NumberOfMessagesToKeep"], 42);
        assert_eq!(saved["ServerOptions"]["Users"], saved_users);
    }

    let passwords: Vec<String> = app.state.settings.read().await.server.users.iter().map(|u| u.password.clone()).collect();
    assert_eq!(passwords, ["secret-saved", "secret-boss"], "{locked_by:?}");
    stop_app(app).await;
    let _ = std::fs::remove_dir_all(&data_dir);
}

#[tokio::test]
async fn locked_users_passwords_are_not_returned() {
    for locked_by in [LockedBy::CommandLine, LockedBy::EnvironmentVariable, LockedBy::AllSettingsLocked] {
        check(locked_by).await;
    }
}

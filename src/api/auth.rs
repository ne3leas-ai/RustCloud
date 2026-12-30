use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use reqwest::Client;
use serde::Deserialize;

use crate::platform::open_in_system;

#[allow(dead_code)]
pub const SC_SIGNIN_URL: &str = "https://soundcloud.com/signin";
#[allow(dead_code)]
pub const SC_SIGNUP_URL: &str = "https://soundcloud.com/signin?signup=true";
#[allow(dead_code)]
pub const OAUTH_REDIRECT_URI: &str = "http://127.0.0.1:48271/callback";

#[allow(dead_code)]
pub fn open_official_signin() {
    open_in_system(SC_SIGNIN_URL);
}

#[allow(dead_code)]
pub fn open_official_signup() {
    open_in_system(SC_SIGNUP_URL);
}

/// Spawns our own `rustcloud.exe --login-webview` (or `--signup-webview`) child process.
/// When the user completes login inside the embedded SoundCloud window, it returns the
/// `oauth_token` captured from RustCloud's isolated WebView cookie store.
pub fn run_embedded_login(signup: bool) -> Result<String> {
    if !cfg!(feature = "webview-login") {
        return Err(anyhow!(
            "Встроенное окно входа отключено в этой сборке. Используй вход по токену."
        ));
    }

    let exe = std::env::current_exe().context("Не удалось определить путь к rustcloud")?;
    let flag = if signup {
        "--signup-webview"
    } else {
        "--login-webview"
    };

    let mut child = Command::new(exe)
        .arg(flag)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("Не удалось открыть встроенное окно входа")?;

    let mut found_token: Option<String> = None;
    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            if let Some(tok) = line.strip_prefix("RUSTCLOUD_OAUTH:") {
                let trimmed = tok.trim();
                if !trimmed.is_empty() {
                    found_token = Some(trimmed.to_string());
                    break;
                }
            }
        }
    }

    let _ = child.wait();
    found_token.ok_or_else(|| anyhow!("Окно входа закрыто до завершения авторизации"))
}

/// Clears RustCloud's isolated WebView login cookies on sign-out so users can switch accounts.
pub fn clear_webview_session(data_dir: &Path) {
    let dir = data_dir.join("webview");
    if dir.exists() {
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[allow(dead_code)]
#[derive(Deserialize)]
struct OAuthTokenResponse {
    access_token: String,
}

/// Runs the official SoundCloud OAuth 2.1 browser flow using a local loopback callback
/// (`http://127.0.0.1:48271/callback`). Requires an official SoundCloud App client_id & secret.
#[allow(dead_code)]
pub fn start_official_oauth_browser_flow(
    http: Client,
    app_client_id: String,
    app_client_secret: String,
) -> Result<String> {
    let listener = TcpListener::bind("127.0.0.1:48271")
        .context("Порт 48271 занят — закрой предыдущую попытку входа")?;
    listener.set_nonblocking(false)?;

    let auth_url = format!(
        "https://secure.soundcloud.com/authorize?client_id={}&redirect_uri={}&response_type=code",
        urlencoding::encode(&app_client_id),
        urlencoding::encode(OAUTH_REDIRECT_URI),
    );
    open_in_system(&auth_url);

    let (mut stream, _) = listener
        .accept()
        .context("Не дождался ответа от браузера")?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));

    let mut buf = [0u8; 4096];
    let n = stream.read(&mut buf)?;
    let req = String::from_utf8_lossy(&buf[..n]);
    let first_line = req.lines().next().unwrap_or("");
    let path = first_line.split_whitespace().nth(1).unwrap_or("");

    let code = extract_query_param(path, "code");
    let (status_line, body) = if code.is_some() {
        (
            "HTTP/1.1 200 OK",
            "<html><body style='background:#121212;color:#fff;font-family:sans-serif;text-align:center;padding:60px'>\
             <h2 style='color:#ff5500'>Вход выполнен!</h2>\
             <p>Можно закрыть эту вкладку и вернуться в RustCloud.</p></body></html>",
        )
    } else {
        (
            "HTTP/1.1 400 Bad Request",
            "<html><body style='background:#121212;color:#fff;font-family:sans-serif;text-align:center;padding:60px'>\
             <h2>Ошибка авторизации</h2><p>SoundCloud не вернул код входа.</p></body></html>",
        )
    };

    let response = format!(
        "{status_line}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();

    let code = code.ok_or_else(|| anyhow!("В ответе от SoundCloud нет параметра code"))?;

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let token: OAuthTokenResponse = rt.block_on(async {
        http.post("https://secure.soundcloud.com/oauth/token")
            .form(&[
                ("grant_type", "authorization_code"),
                ("client_id", app_client_id.as_str()),
                ("client_secret", app_client_secret.as_str()),
                ("redirect_uri", OAUTH_REDIRECT_URI),
                ("code", code.as_str()),
            ])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await
    })?;

    Ok(token.access_token)
}

#[allow(dead_code)]
fn extract_query_param(path: &str, key: &str) -> Option<String> {
    let query = path.split_once('?')?.1;
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=')?;
        if k == key {
            return Some(urlencoding::decode(v).ok()?.into_owned());
        }
    }
    None
}

//! End-to-end tests for the local web server and its JSON API.
//!
//! The real binary is started on an ephemeral port against a mock Vela API, then
//! driven over a plain TCP socket. Nothing here touches the real store: every
//! test points `ODQUOTA_HOME` at a temporary directory.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_odquota")
}

fn temp_home(tag: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("odquota-web-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).expect("create temp home");
    base
}

/// A mock Vela API that answers by path, so request order does not matter and
/// repeated report fetches keep working.
fn serve_mock_api() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock");
    let addr = listener.local_addr().expect("addr");

    let workspaces = r#"{"items":[{"memberCount":1,"isDefault":true,"workspaceId":"ws-mock","workspaceName":"Mock WS","workspaceIconKey":"person","workspaceType":"personal","workspaceMemberId":"wm-mock","role":"owner","memberStatus":"active","lifecycleState":"active"}]}"#;
    let me = r#"{"id":"user-mock","authUserId":"auth-mock","email":"mock@example.test","name":"Mock User","status":"active","plan":"free","balanceUsd":"1.5000"}"#;
    let snapshot = r#"{"schemaVersion":1,"billingScopeVersion":2,"billingMode":"shared","workspaceId":"ws-mock","workspaceMemberId":"wm-mock","billing":{"billingState":"active","planId":"go"},"plan":{"tier":"go","interval":"month","status":"active","cancelAtPeriodEnd":false},"memberCount":1,"wallet":{"balanceUsd":"1.5000","expiresAt":"2026-11-09T13:04:25.639Z"},"walletBreakdown":[{"kind":"signup_gift","amountUsd":"0.5000","expiresAt":"2026-11-09T13:04:25.639Z","restriction":{"allowedModels":["public_model_deepseek_v4_1_flash"]}}],"designPlanWindows":[{"kind":"5h","windowStart":"2026-11-08T06:51:55.310Z","resetsAt":"2026-11-08T11:51:55.310Z","remainingCredits":"47320","limitCredits":"50000"},{"kind":"7d","windowStart":"2026-11-07T10:51:55.310Z","resetsAt":"2026-11-14T10:51:55.310Z","remainingCredits":"116039","limitCredits":"150000"}],"permissions":{"canUpgrade":true,"canRecharge":true,"canConfigureAutoRecharge":true,"canManageSubscription":true}}"#;
    let summary = r#"{"balanceUsd":"1.5000","creditsPerUsd":10000,"balances":{"subscriptionCredits":"10000","rechargeCredits":"5000","totalAvailableCredits":"15000"},"subscriptionCreditsUsd":"1.0000","rechargeCreditsUsd":"0.5000","totalAvailableCreditsUsd":"1.5000","membershipTier":"go","billingInterval":"monthly","subscriptionStatus":"active","totalRechargedUsd":"0.5000","totalConsumedUsd":"0.0000","todayConsumedUsd":"0.0000","rechargeCount":1,"usageCount":9818,"updatedAt":"2026-11-08T09:02:28.899Z"}"#;
    let auto_recharge = r#"{"enabled":false,"lowerThresholdUsd":"10.00","topupAmountUsd":"50.00","monthlyLimitUsd":"200.00","monthlyLimitUnlimited":false,"paymentMethod":{"status":"ok"},"month":{"succeededUsd":"0.0000","inFlightUsd":"0.0000","periodStart":"2026-11-01T00:00:00.000Z","periodEnd":"2026-12-01T00:00:00.000Z"},"lastFailure":null,"inFlight":null}"#;

    thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut stream) = conn else { break };
            let mut raw = Vec::new();
            let mut buf = [0u8; 1024];
            // Read just the request line plus headers; we only need the path.
            while raw.len() < 4096 {
                match stream.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        raw.extend_from_slice(&buf[..n]);
                        if raw.windows(4).any(|w| w == b"\r\n\r\n") {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            let text = String::from_utf8_lossy(&raw);
            let path = text
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("");

            let (status, body) = if path.starts_with("/api/v1/workspaces/")
                && path.contains("/billing/snapshot")
            {
                (200, snapshot.to_string())
            } else if path.starts_with("/api/v1/workspaces/") && path.contains("/auto-recharge") {
                (200, auto_recharge.to_string())
            } else if path.starts_with("/api/v1/workspaces/") {
                (200, workspaces.to_string())
            } else if path.starts_with("/api/v1/me") {
                (200, me.to_string())
            } else if path.starts_with("/api/v1/billing/summary") {
                (200, summary.to_string())
            } else {
                (404, r#"{"error":"not_found"}"#.to_string())
            };

            let resp = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        }
    });

    format!("http://{}", addr)
}

/// A started web server: the child process plus the base URL it reports.
struct WebServer {
    child: Child,
    base: String,
    stderr_path: PathBuf,
}

impl Drop for WebServer {
    fn drop(&mut self) {
        // A server that died on its own is a finding, not something to sweep up
        // silently: print its stderr before reaping it.
        if let Ok(Some(status)) = self.child.try_wait() {
            let text = fs::read_to_string(&self.stderr_path).unwrap_or_default();
            eprintln!("odquota web exited early ({status}); stderr:\n{text}");
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Start `odquota web --port 0` and wait for the address line on stderr.
fn start_web(home: &Path, api_base: &str, extra: &[&str]) -> WebServer {
    start_web_with_extra(home, api_base, extra, None)
}

fn start_web_with_extra(
    home: &Path,
    api_base: &str,
    extra: &[&str],
    extra_home: Option<&Path>,
) -> WebServer {
    let stderr_path = home.join("web-stderr.log");
    let stderr_file = fs::File::create(&stderr_path).expect("create stderr file");

    let mut cmd = Command::new(bin());
    cmd.args([
        "web",
        "--port",
        "0",
        "--no-catalog",
        "--no-surfaces",
        "--no-entitled",
    ]);
    cmd.args(extra);
    cmd.env("ODQUOTA_HOME", home)
        .env("ODQUOTA_PASSPHRASE", "odquota-web-test");
    // Extra stores are declared through the same variable the CLI and the
    // server both honour, so the tests exercise that path rather than a
    // test-only hook.
    if let Some(v) = extra_home {
        cmd.env("ODQUOTA_EXTRA_HOME", v);
    }
    cmd.stdout(Stdio::null()).stderr(Stdio::from(stderr_file));

    // The account is registered before the server starts, pointing at the mock.
    let add = Command::new(bin())
        .args([
            "account",
            "add",
            "--label",
            "mock",
            "--control-key-env",
            "ODQUOTA_TEST_KEY",
            "--api-url",
            api_base,
            "--link-url",
            api_base,
            "--workspace",
            "ws-mock",
        ])
        .env("ODQUOTA_HOME", home)
        .env("ODQUOTA_PASSPHRASE", "odquota-web-test")
        .env("ODQUOTA_TEST_KEY", "tp_test_key_value")
        .output()
        .expect("account add");
    assert!(
        add.status.success(),
        "account add failed: {}",
        String::from_utf8_lossy(&add.stderr)
    );

    let mut child = cmd.spawn().expect("spawn web");

    // Wait for the address by reading the stderr FILE rather than an owned pipe.
    // Holding a pipe open across the whole test keeps the server able to write;
    // a pipe whose reader is dropped makes the next write fail, and a panic in
    // the server thread then tears the process down mid-request. A file has no
    // such coupling, so the server behaves here exactly as it does for a user
    // who runs it from a terminal or redirects to a log.
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut base = None;
    while Instant::now() < deadline {
        if let Ok(text) = fs::read_to_string(&stderr_path) {
            if let Some(rest) = text
                .lines()
                .find_map(|l| l.trim().strip_prefix("odquota web: http://"))
            {
                base = Some(format!("http://{}", rest.trim_end_matches('/')));
                break;
            }
        }
        if let Ok(Some(status)) = child.try_wait() {
            let text = fs::read_to_string(&stderr_path).unwrap_or_default();
            panic!("web server exited before reporting an address ({status}); stderr: {text}");
        }
        thread::sleep(Duration::from_millis(20));
    }
    let base = base.unwrap_or_else(|| {
        let text = fs::read_to_string(&stderr_path).unwrap_or_default();
        panic!("web server never reported an address; stderr: {text}")
    });

    WebServer {
        child,
        base,
        stderr_path,
    }
}

/// Add a second account to a second store, then point the server at both.
///
/// `start_web` only creates one store; this one reproduces the real situation
/// where the personal store and a project store each hold an account.
fn add_second_store(home: &Path, api_base: &str, label: &str) -> PathBuf {
    let second = home.join("second");
    fs::create_dir_all(&second).expect("create second store dir");
    let add = Command::new(bin())
        .args([
            "account",
            "add",
            "--label",
            label,
            "--control-key-env",
            "ODQUOTA_TEST_KEY_2",
            "--api-url",
            api_base,
            "--link-url",
            api_base,
            "--workspace",
            "ws-mock",
        ])
        .env("ODQUOTA_HOME", &second)
        .env("ODQUOTA_PASSPHRASE", "odquota-web-test")
        .env("ODQUOTA_TEST_KEY_2", "tp_test_key_value_second")
        .output()
        .expect("account add second");
    assert!(
        add.status.success(),
        "second account add failed: {}",
        String::from_utf8_lossy(&add.stderr)
    );
    second
}

/// Minimal HTTP/1.1 GET over a raw socket. Returns (status, body).
fn get(base: &str, path: &str, headers: &[(&str, &str)]) -> (u16, String) {
    let addr = base.trim_start_matches("http://");
    let mut stream = std::net::TcpStream::connect(addr).expect("connect");
    let mut req = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nAccept: application/json\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("Connection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).expect("write");
    stream.flush().expect("flush");

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("read");
    let text = String::from_utf8_lossy(&raw);
    let status: u16 = text
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let body = match text.find("\r\n\r\n") {
        Some(i) => text[i + 4..].to_string(),
        None => String::new(),
    };
    (status, body)
}

#[test]
fn health_and_index_answer() {
    let home = temp_home("health");
    let api = serve_mock_api();
    let server = start_web(&home, &api, &[]);

    let (code, body) = get(&server.base, "/api/health", &[]);
    assert_eq!(code, 200);
    assert_eq!(body.trim(), r#"{"ok":true}"#);

    let (code, body) = get(&server.base, "/api", &[]);
    assert_eq!(code, 200);
    let json: Value = serde_json::from_str(&body).expect("index is JSON");
    assert_eq!(json["schemaVersion"], 1);
    let paths: Vec<String> = json["endpoints"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["path"].as_str().unwrap().to_string())
        .collect();
    assert!(paths.contains(&"/api/report".to_string()));
    // The section lists the index advertises must match what the API accepts.
    let account: Vec<String> = json["sections"]["account"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert!(account.contains(&"identity".to_string()));
    assert!(account.contains(&"quota".to_string()));

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn accounts_listing_never_contains_the_key() {
    let home = temp_home("accounts");
    let api = serve_mock_api();
    let server = start_web(&home, &api, &[]);

    let (code, body) = get(&server.base, "/api/accounts", &[]);
    assert_eq!(code, 200);
    assert!(
        !body.contains("tp_test_key_value"),
        "control key leaked into the accounts payload"
    );
    let json: Value = serde_json::from_str(&body).expect("JSON");
    assert_eq!(json["accounts"].as_array().unwrap().len(), 1);
    assert_eq!(json["accounts"][0]["label"], "mock");
    assert_eq!(json["accounts"][0]["hasRuntimeKey"], false);
    assert_eq!(json["accounts"][0]["workspaceId"], "ws-mock");

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn report_is_full_by_default() {
    let home = temp_home("report");
    let api = serve_mock_api();
    let server = start_web(&home, &api, &[]);

    let (code, body) = get(&server.base, "/api/report", &[]);
    assert_eq!(code, 200, "body: {body}");
    let json: Value = serde_json::from_str(&body).expect("JSON");
    let acc = &json["accounts"][0];

    // Everything the CLI can produce is present by default.
    for key in ["identity", "workspace", "quota", "errors"] {
        assert!(acc.get(key).is_some(), "missing section {key}");
    }
    assert_eq!(acc["identity"]["email"], "mock@example.test");
    assert_eq!(acc["identity"]["authUserId"], "auth-mock");
    assert_eq!(acc["workspace"]["workspaceId"], "ws-mock");
    assert_eq!(acc["quota"]["windows"][0]["kind"], "5h");
    assert_eq!(acc["quota"]["windows"][0]["remainingPercent"], 94.64);
    assert_eq!(acc["quota"]["credits"]["totalAvailableCredits"], "15000");
    assert_eq!(acc["quota"]["consumption"]["usageCount"], 9818);
    assert_eq!(acc["quota"]["autoRecharge"]["lowerThresholdUsd"], "10.00");

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn sections_narrow_the_payload() {
    let home = temp_home("narrow");
    let api = serve_mock_api();
    let server = start_web(&home, &api, &[]);

    let (full_code, full) = get(&server.base, "/api/report?pretty=0", &[]);
    assert_eq!(full_code, 200);

    let (code, body) = get(
        &server.base,
        "/api/report?pretty=0&sections=identity,quota&quotaSections=windows",
        &[],
    );
    assert_eq!(code, 200);
    let json: Value = serde_json::from_str(&body).expect("JSON");
    let acc = &json["accounts"][0];

    assert!(acc.get("identity").is_some(), "identity must survive");
    assert!(acc.get("quota").is_some(), "quota must survive");
    assert!(acc.get("workspace").is_none(), "workspace must be removed");
    assert!(acc.get("surfaces").is_none(), "surfaces must be removed");
    assert!(acc.get("errors").is_none(), "errors must be removed");

    // quota keeps only the requested inner section.
    let quota = acc["quota"].as_object().unwrap();
    assert!(quota.contains_key("windows"));
    assert!(!quota.contains_key("wallet"));
    assert!(!quota.contains_key("credits"));

    // The spine is always there so a caller can still tell which account.
    assert_eq!(acc["label"], "mock");
    assert!(acc["ok"].is_boolean());
    assert!(acc["complete"].is_boolean());

    // Narrowing must actually shrink the bytes, or "smaller" is a lie.
    assert!(
        body.len() < full.len(),
        "narrowed body ({} bytes) is not smaller than full ({} bytes)",
        body.len(),
        full.len()
    );

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn unknown_section_is_a_client_error() {
    let home = temp_home("bogus");
    let api = serve_mock_api();
    let server = start_web(&home, &api, &[]);

    let (code, body) = get(&server.base, "/api/report?sections=identity,bogus", &[]);
    assert_eq!(code, 400, "unknown section must be a 400, body: {body}");
    let json: Value = serde_json::from_str(&body).expect("JSON");
    assert_eq!(json["error"], "unknown_section");
    assert!(json["message"].as_str().unwrap().contains("bogus"));

    let (code, body) = get(&server.base, "/api/report?quotaSections=wallet,nope", &[]);
    assert_eq!(code, 400);
    let json: Value = serde_json::from_str(&body).expect("JSON");
    assert_eq!(json["error"], "unknown_quota_section");

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn unknown_label_is_rejected_without_touching_the_api() {
    let home = temp_home("nolabel");
    let api = serve_mock_api();
    let server = start_web(&home, &api, &[]);

    let (code, body) = get(&server.base, "/api/report?label=missing", &[]);
    assert_eq!(
        code, 400,
        "a missing label is the caller's mistake, body: {body}"
    );
    let json: Value = serde_json::from_str(&body).expect("JSON");
    assert_eq!(json["error"], "usage");
    assert!(json["message"].as_str().unwrap().contains("missing"));

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn token_gates_every_route() {
    let home = temp_home("token");
    let api = serve_mock_api();
    let server = start_web(&home, &api, &["--token", "shared-secret"]);

    let (code, body) = get(&server.base, "/api/health", &[]);
    assert_eq!(code, 401, "missing token must be rejected");
    assert!(body.contains("unauthorized"));

    let (code, _) = get(&server.base, "/api/health?token=wrong", &[]);
    assert_eq!(code, 401);

    let (code, body) = get(&server.base, "/api/health?token=shared-secret", &[]);
    assert_eq!(code, 200);
    assert_eq!(body.trim(), r#"{"ok":true}"#);

    // The header form must work too, so a caller need not put the token in a URL.
    let (code, _) = get(
        &server.base,
        "/api/accounts",
        &[("x-odquota-token", "shared-secret")],
    );
    assert_eq!(code, 200);

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn non_get_is_rejected() {
    let home = temp_home("post");
    let api = serve_mock_api();
    let server = start_web(&home, &api, &[]);

    let addr = server.base.trim_start_matches("http://").to_string();
    let mut stream = std::net::TcpStream::connect(&addr).expect("connect");
    stream
        .write_all(format!("POST /api/report HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes())
        .expect("write");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("read");
    let text = String::from_utf8_lossy(&raw);
    assert!(
        text.starts_with("HTTP/1.1 405"),
        "POST must be refused: {}",
        text.lines().next().unwrap_or("")
    );
    assert!(text.to_lowercase().contains("allow: get, head"));

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn ui_page_is_served_and_has_no_ellipsis_trimming() {
    let home = temp_home("ui");
    let api = serve_mock_api();
    let server = start_web(&home, &api, &[]);

    let addr = server.base.trim_start_matches("http://").to_string();
    let mut stream = std::net::TcpStream::connect(&addr).expect("connect");
    stream
        .write_all(
            format!(
                "GET / HTTP/1.1\r\nHost: {addr}\r\nAccept: text/html\r\nConnection: close\r\n\r\n"
            )
            .as_bytes(),
        )
        .expect("write");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("read");
    let text = String::from_utf8_lossy(&raw);

    assert!(text.starts_with("HTTP/1.1 200"), "UI must be served");
    assert!(text.contains("<!doctype html>"));
    assert!(text.contains("/api/report"), "UI must know the API path");
    // The UI must not clip values with an ellipsis style.
    assert!(
        !text.contains("text-overflow: ellipsis"),
        "UI must not trim values with an ellipsis"
    );

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn two_stores_are_listed_and_compared_together() {
    let home = temp_home("two");
    let api = serve_mock_api();
    let second = add_second_store(&home, &api, "second");
    let server = start_web_with_extra(&home, &api, &[], Some(second.as_path()));

    let (code, body) = get(&server.base, "/api/accounts", &[]);
    assert_eq!(code, 200, "body: {body}");
    let json: Value = serde_json::from_str(&body).expect("JSON");
    assert_eq!(
        json["accounts"].as_array().unwrap().len(),
        2,
        "both stores must contribute an account: {body}"
    );
    assert_eq!(json["stores"].as_array().unwrap().len(), 2);
    // Each row names the file it came from, so two rows are attributable.
    for account in json["accounts"].as_array().unwrap() {
        assert!(account["store"].is_string(), "row has no store: {account}");
    }

    let (code, body) = get(&server.base, "/api/compare?text=1", &[]);
    assert_eq!(code, 200, "body: {body}");
    let json: Value = serde_json::from_str(&body).expect("JSON");
    let columns = json["columns"].as_array().unwrap();
    assert_eq!(
        columns.len(),
        2,
        "comparison must have one column per account"
    );
    assert!(json["text"].as_str().unwrap().contains("項目"));
    // The text grid must hold both labels, or the comparison is not side by side.
    for column in columns {
        assert!(json["text"]
            .as_str()
            .unwrap()
            .contains(column.as_str().unwrap()));
    }

    // The report itself must carry both, with the store that produced each.
    let (code, body) = get(
        &server.base,
        "/api/report?entitled=0&surfaces=0&catalog=0",
        &[],
    );
    assert_eq!(code, 200);
    let json: Value = serde_json::from_str(&body).expect("JSON");
    assert_eq!(json["accounts"].as_array().unwrap().len(), 2);
    assert_eq!(json["stores"].as_array().unwrap().len(), 2);

    let _ = fs::remove_dir_all(&home);
}

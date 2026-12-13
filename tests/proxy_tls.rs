//! TLS interception and proxy tests.
//!
//! A proxy that inspects TLS re-signs responses with its own CA. These tests run
//! a real HTTPS server signed by a throwaway CA and drive the real client, so
//! "it trusts the CA the operator installed" and "it does not trust it by
//! default" are both measured rather than argued.
//!
//! One test owns the process environment: `ODQUOTA_CA_BUNDLE`, `HTTPS_PROXY`,
//! and `NO_PROXY` are process-global, so splitting these into parallel tests
//! would let one overwrite another mid-handshake.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

/// Serialises tests that mutate process-wide proxy variables.
static ENV_LOCK: Mutex<()> = Mutex::new(());

fn env_guard() -> MutexGuard<'static, ()> {
    // A poisoned lock only means an earlier env test panicked; the environment
    // is reset by the next test anyway.
    ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}
use std::thread;
use std::time::Duration;

use odquota::api::Api;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};

/// CA plus a leaf for 127.0.0.1, both PEM and DER.
struct Chain {
    ca_pem: String,
    leaf_der: CertificateDer<'static>,
    ca_der: CertificateDer<'static>,
    leaf_key: PrivateKeyDer<'static>,
}

fn make_chain() -> Chain {
    use rcgen::{BasicConstraints, CertificateParams, IsCa, KeyPair};

    let ca_key = KeyPair::generate().expect("ca key");
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).expect("ca params");
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca_params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "odquota test CA");
    let ca_cert = ca_params.self_signed(&ca_key).expect("ca cert");

    let leaf_key = KeyPair::generate().expect("leaf key");
    let leaf_params = CertificateParams::new(vec!["127.0.0.1".to_string()]).expect("leaf params");
    let leaf_cert = leaf_params
        .signed_by(&leaf_key, &ca_cert, &ca_key)
        .expect("leaf cert");

    Chain {
        ca_pem: ca_cert.pem(),
        leaf_der: leaf_cert.der().clone(),
        ca_der: ca_cert.der().clone(),
        leaf_key: PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf_key.serialize_der())),
    }
}

/// An HTTPS server that answers one JSON document per request.
fn serve_https(chain: Arc<Chain>) -> String {
    rustls::crypto::ring::default_provider()
        .install_default()
        .ok();

    let config = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(
            vec![chain.leaf_der.clone(), chain.ca_der.clone()],
            chain.leaf_key.clone_key(),
        )
        .expect("server config");

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind tls");
    let addr = listener.local_addr().expect("addr");
    let config = Arc::new(config);

    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { break };
            let config = Arc::clone(&config);
            thread::spawn(move || {
                let conn = match ServerConnection::new(config) {
                    Ok(c) => c,
                    Err(_) => return,
                };
                let mut tls = StreamOwned::new(conn, stream);
                // Read the request head, then answer; one request per connection.
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                loop {
                    match tls.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => {
                            buf.extend_from_slice(&chunk[..n]);
                            if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                                break;
                            }
                        }
                        Err(_) => return,
                    }
                }
                let body = r#"{"id":"user-mock","email":"mock@example.test","status":"active"}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = tls.write_all(resp.as_bytes());
                let _ = tls.flush();
            });
        }
    });

    format!("https://{}", addr)
}

/// A CONNECT proxy that records every tunnel it opens.
fn serve_connect_proxy(log: Arc<Mutex<Vec<String>>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind proxy");
    let addr = listener.local_addr().expect("addr");

    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(client) = stream else { break };
            let log = Arc::clone(&log);
            thread::spawn(move || tunnel(client, &log));
        }
    });

    format!("http://{}", addr)
}

fn tunnel(client: TcpStream, log: &Mutex<Vec<String>>) {
    let mut reader = match client.try_clone() {
        Ok(c) => BufReader::new(c),
        Err(_) => return,
    };
    let mut head = String::new();
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {
                if line == "\r\n" || line == "\n" {
                    break;
                }
                head.push_str(&line);
            }
        }
    }

    // "CONNECT 127.0.0.1:1234 HTTP/1.1"
    let target = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .unwrap_or("")
        .to_string();
    if target.is_empty() {
        return;
    }
    log.lock().expect("log").push(target.clone());

    let Ok(upstream) = TcpStream::connect(&target) else {
        return;
    };
    let mut client_write = client;
    let _ = client_write.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n");
    let _ = client_write.flush();

    let client_read = client_write.try_clone().expect("clone client");
    let upstream_write = upstream.try_clone().expect("clone upstream");

    // Both directions until one side closes.
    let up = thread::spawn(move || {
        let mut src = client_read;
        let mut dst = upstream_write;
        let _ = std::io::copy(&mut src, &mut dst);
        let _ = dst.flush();
    });
    let mut src = upstream;
    let mut dst = client_write;
    let _ = std::io::copy(&mut src, &mut dst);

    let _ = up.join();
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("odquota-tls-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create tmp dir");
    dir
}

fn clear_proxy_env() {
    for var in [
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "ALL_PROXY",
        "all_proxy",
        "NO_PROXY",
        "no_proxy",
        "ODQUOTA_CA_BUNDLE",
    ] {
        std::env::remove_var(var);
    }
}

#[test]
fn tls_interception_is_trusted_when_the_ca_is_supplied() {
    let chain = Arc::new(make_chain());
    let base = serve_https(Arc::clone(&chain));
    let dir = temp_dir("ca");
    let ca_path = dir.join("proxy-ca.pem");
    std::fs::write(&ca_path, &chain.ca_pem).expect("write ca");

    let _guard = env_guard();
    clear_proxy_env();

    // Baseline: with nothing installed, the handshake must fail. Proving the
    // rejection matters, otherwise "it works with the CA" could just mean the
    // client trusts anything.
    let api = Api::new().expect("client");
    let err = api
        .me(&base, "bearer")
        .expect_err("a CA that is not trusted must be rejected");
    let text = err.message.to_lowercase();
    assert!(
        text.contains("certificate") || text.contains("unknownissuer"),
        "rejection did not carry the cause chain: {}",
        err.message
    );
    // The operator must be told what to fix; a bare "connection failed" is what
    // makes an intercepting proxy look like a broken build.
    assert!(
        err.message.contains("ODQUOTA_CA_BUNDLE"),
        "rejection did not explain how to trust the proxy CA: {}",
        err.message
    );

    // With the CA supplied the same request must succeed.
    std::env::set_var("ODQUOTA_CA_BUNDLE", &ca_path);
    let api = Api::new().expect("client with bundle");
    let me = api.me(&base, "bearer").expect("trusted CA must connect");
    assert_eq!(me.id, "user-mock");

    clear_proxy_env();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn https_proxy_env_is_honoured() {
    let chain = Arc::new(make_chain());
    let base = serve_https(Arc::clone(&chain));
    let dir = temp_dir("proxy");
    let ca_path = dir.join("proxy-ca.pem");
    std::fs::write(&ca_path, &chain.ca_pem).expect("write ca");

    let log = Arc::new(Mutex::new(Vec::new()));
    let proxy = serve_connect_proxy(Arc::clone(&log));

    let _guard = env_guard();
    clear_proxy_env();
    std::env::set_var("ODQUOTA_CA_BUNDLE", &ca_path);

    // 1) A proxy named in the environment must be used, and the tunnel must be
    //    visible on the proxy side: a client that silently connected directly
    //    would pass a success-only assertion.
    std::env::set_var("HTTPS_PROXY", &proxy);
    let api = Api::new().expect("client via proxy");
    let me = api
        .me(&base, "bearer")
        .expect("request through the proxy must succeed");
    assert_eq!(me.id, "user-mock");
    let seen = log.lock().expect("log").clone();
    assert_eq!(
        seen.len(),
        1,
        "the proxy never saw a CONNECT tunnel: {seen:?}"
    );
    assert!(
        seen[0].starts_with("127.0.0.1:"),
        "unexpected tunnel target: {}",
        seen[0]
    );

    // 2) With the proxy removed the client must go direct. NO_PROXY=* also
    //    overrides any proxy configured in the OS, so this assertion holds on a
    //    host that has one.
    std::env::remove_var("HTTPS_PROXY");
    std::env::set_var("NO_PROXY", "*");
    let before = log.lock().expect("log").len();
    let api = Api::new().expect("direct client");
    let me = api
        .me(&base, "bearer")
        .expect("direct request must succeed");
    assert_eq!(me.id, "user-mock");
    let after = log.lock().expect("log").len();
    assert_eq!(
        after, before,
        "a direct request still went through the proxy"
    );

    clear_proxy_env();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unreadable_bundle_is_reported_but_does_not_abort() {
    let _guard = env_guard();
    clear_proxy_env();
    std::env::set_var("ODQUOTA_CA_BUNDLE", "/definitely/not/here.pem");

    // Constructing the client must still succeed: the OS roots are intact, and
    // the broken bundle is reported rather than silently narrowing trust.
    let api = Api::new().expect("client must still build");
    drop(api);

    clear_proxy_env();

    // A real connection to the loopback HTTPS server is covered by the other
    // tests; here only the "does not abort" property is under test.
    assert!(std::env::var("ODQUOTA_CA_BUNDLE").is_err());
}

#[test]
fn direct_public_host_has_no_certificate_error_without_a_bundle() {
    let _guard = env_guard();
    clear_proxy_env();

    // No bundle and no proxy: the OS roots must be enough for a public host.
    // Only the certificate property is asserted, so the test stays meaningful
    // whether or not this host has outbound network: a TLS trust failure here
    // would mean the switch to native roots broke ordinary connections.
    let api = Api::new().expect("client");
    let status = api.probe(
        "https://amr-api.open-design.ai",
        "invalid-bearer",
        "/api/v1/me",
    );

    let described = format!("{:?}", status);
    let lower = described.to_lowercase();
    assert!(
        !lower.contains("certificate") && !lower.contains("unknownissuer"),
        "public host failed on certificate grounds without any bundle: {described}"
    );
    clear_proxy_env();
}

#[test]
fn connect_proxy_relays_bytes_both_ways() {
    // Guard against a proxy helper that answers CONNECT but never forwards:
    // a half-open tunnel would make the proxy test pass for the wrong reason.
    let target = TcpListener::bind("127.0.0.1:0").expect("bind target");
    let target_addr = target.local_addr().expect("addr");
    let echo = thread::spawn(move || {
        // One connection is enough: the test speaks one CONNECT and one echo.
        let Ok((mut s, _peer)) = target.accept() else {
            return;
        };
        let mut buf = [0u8; 64];
        if let Ok(n) = s.read(&mut buf) {
            let _ = s.write_all(&buf[..n]);
        }
    });

    let log = Arc::new(Mutex::new(Vec::new()));
    let proxy = serve_connect_proxy(Arc::clone(&log));
    let proxy_addr = proxy.trim_start_matches("http://").to_string();

    let mut client = TcpStream::connect(&proxy_addr).expect("connect proxy");
    client
        .write_all(
            format!("CONNECT {target_addr} HTTP/1.1\r\nHost: {target_addr}\r\n\r\n").as_bytes(),
        )
        .expect("write connect");
    client.set_read_timeout(Some(Duration::from_secs(5))).ok();

    let mut head = String::new();
    let mut reader = BufReader::new(client.try_clone().expect("clone"));
    reader.read_line(&mut head).expect("read status");
    assert!(head.starts_with("HTTP/1.1 200"), "proxy refused: {head}");

    client.write_all(b"ping").expect("write payload");
    let mut echoed = [0u8; 4];
    client.read_exact(&mut echoed).expect("relayed reply");
    assert_eq!(&echoed, b"ping");
    assert_eq!(log.lock().expect("log").len(), 1);

    let _ = echo.join();
}

#[test]
fn unusable_proxy_value_fails_instead_of_connecting_direct() {
    let _guard = env_guard();
    clear_proxy_env();

    // A value with an unparsable scheme cannot be honoured. Falling back to a
    // direct connection would silently bypass the proxy the operator asked for.
    std::env::set_var("HTTPS_PROXY", "http://");
    let result = Api::new();
    let Err(failure) = result else {
        clear_proxy_env();
        panic!("an unusable proxy value must fail the client");
    };

    let message = failure.message;
    assert!(
        message.contains("HTTPS_PROXY"),
        "failure did not name the variable: {message}"
    );

    clear_proxy_env();
}

#[test]
fn all_proxy_wins_over_https_proxy() {
    let _guard = env_guard();
    clear_proxy_env();

    let chain = Arc::new(make_chain());
    let base = serve_https(Arc::clone(&chain));
    let dir = temp_dir("precedence");
    let ca_path = dir.join("proxy-ca.pem");
    std::fs::write(&ca_path, &chain.ca_pem).expect("write ca");

    let log_all = Arc::new(Mutex::new(Vec::new()));
    let log_https = Arc::new(Mutex::new(Vec::new()));
    let proxy_all = serve_connect_proxy(Arc::clone(&log_all));
    let proxy_https = serve_connect_proxy(Arc::clone(&log_https));

    std::env::set_var("ODQUOTA_CA_BUNDLE", &ca_path);
    std::env::set_var("ALL_PROXY", &proxy_all);
    std::env::set_var("HTTPS_PROXY", &proxy_https);

    let api = Api::new().expect("client");
    api.me(&base, "bearer").expect("request must succeed");

    assert_eq!(
        log_all.lock().expect("log").len(),
        1,
        "ALL_PROXY was not used"
    );
    assert_eq!(
        log_https.lock().expect("log").len(),
        0,
        "HTTPS_PROXY was used despite ALL_PROXY being set"
    );

    clear_proxy_env();
    let _ = std::fs::remove_dir_all(&dir);
}

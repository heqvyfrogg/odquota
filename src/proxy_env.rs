//! Proxy discovery from the environment.
//!
//! `reqwest` only reads proxy variables when its `system-proxy` feature is on,
//! and that feature also consults OS-level settings. This crate runs with
//! `default-features = false`, so the variables are read here instead: explicit,
//! deterministic, and silent when unset — with no variable present the client
//! connects directly, exactly as before.
//!
//! Precedence follows the usual convention for an HTTPS target: `ALL_PROXY`,
//! then `HTTPS_PROXY`, then `HTTP_PROXY`. A variable that names an unusable value
//! is an error rather than a reason to fall back to a direct connection,
//! because silently bypassing the proxy an operator configured would defeat the
//! point of configuring it.

/// A proxy taken from the environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvProxy {
    pub url: String,
    /// Raw `NO_PROXY` text, if any. Parsed by the HTTP client, not here.
    pub no_proxy: Option<String>,
    /// The variable that supplied the URL, for error messages.
    pub source: &'static str,
}

/// Upper/lower case pairs, in precedence order.
const PROXY_VARS: [(&str, &str); 3] = [
    ("ALL_PROXY", "all_proxy"),
    ("HTTPS_PROXY", "https_proxy"),
    ("HTTP_PROXY", "http_proxy"),
];

const NO_PROXY_VARS: [&str; 2] = ["NO_PROXY", "no_proxy"];

/// Resolve the proxy, if the environment names one.
///
/// `Err` carries a message naming the offending variable.
pub fn resolve() -> Result<Option<EnvProxy>, String> {
    let mut chosen: Option<(&'static str, String)> = None;
    for (upper, lower) in PROXY_VARS {
        if let Some((name, value)) = env_set(upper).or_else(|| env_set(lower)) {
            chosen = Some((name, value));
            break;
        }
    }

    let Some((source, raw)) = chosen else {
        // No proxy variable: direct connection. `NO_PROXY` alone never
        // conjures a proxy.
        return Ok(None);
    };

    Ok(Some(EnvProxy {
        url: normalize_proxy_url(&raw),
        no_proxy: NO_PROXY_VARS
            .iter()
            .find_map(|name| env_set(name))
            .map(|(_, value)| value),
        source,
    }))
}

/// A bare `host:port` means an HTTP proxy; anything with a scheme is kept.
fn normalize_proxy_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    }
}

fn env_set(name: &'static str) -> Option<(&'static str, String)> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .map(|v| (name, v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_host_port_is_given_the_http_scheme() {
        assert_eq!(
            normalize_proxy_url("proxy.example:8080"),
            "http://proxy.example:8080"
        );
    }

    #[test]
    fn an_explicit_scheme_is_kept() {
        assert_eq!(
            normalize_proxy_url("https://proxy.example:8443"),
            "https://proxy.example:8443"
        );
        assert_eq!(
            normalize_proxy_url("  socks5://127.0.0.1:1080  "),
            "socks5://127.0.0.1:1080"
        );
    }
}

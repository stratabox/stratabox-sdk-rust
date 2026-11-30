use crate::constants::DEFAULT_PREVIEW_DOMAIN;
use crate::error::{Result, StrataBoxError};

fn parse_authority_host_port(authority: &str, default_port: u16) -> Result<(String, u16)> {
    let trimmed = authority.trim();
    if trimmed.is_empty() {
        return Err(StrataBoxError::invalid_argument(
            "endpoint missing host authority",
        ));
    }
    if let Some(rest) = trimmed.strip_prefix('[') {
        let (ipv6_host, after) = rest.split_once(']').ok_or_else(|| {
            StrataBoxError::invalid_argument(format!("malformed IPv6 authority '{authority}'"))
        })?;
        if ipv6_host.is_empty() {
            return Err(StrataBoxError::invalid_argument(
                "empty IPv6 host in endpoint",
            ));
        }
        let port = if let Some(port_str) = after.strip_prefix(':') {
            port_str.parse::<u16>().map_err(|_| {
                StrataBoxError::invalid_argument(format!(
                    "invalid port in endpoint authority '{authority}'"
                ))
            })?
        } else if after.is_empty() {
            default_port
        } else {
            return Err(StrataBoxError::invalid_argument(format!(
                "malformed authority '{authority}'"
            )));
        };
        return Ok((ipv6_host.to_string(), port));
    }

    if let Some((host, port_str)) = trimmed.rsplit_once(':') {
        if host.is_empty() {
            return Err(StrataBoxError::invalid_argument(format!(
                "endpoint missing host in '{authority}'"
            )));
        }
        let port = port_str.parse::<u16>().map_err(|_| {
            StrataBoxError::invalid_argument(format!(
                "invalid port in endpoint authority '{authority}'"
            ))
        })?;
        Ok((host.to_string(), port))
    } else {
        Ok((trimmed.to_string(), default_port))
    }
}

pub(crate) fn parse_ws_endpoint(endpoint: &str) -> Result<(String, u16, String, String)> {
    let trimmed = endpoint.trim();
    let (scheme_raw, rest) = trimmed.split_once("://").ok_or_else(|| {
        StrataBoxError::invalid_argument(format!("invalid endpoint '{endpoint}'"))
    })?;
    let scheme = scheme_raw.to_ascii_lowercase();
    let default_port = match scheme.as_str() {
        "http" | "ws" => 80u16,
        "https" | "wss" => {
            return Err(StrataBoxError::invalid_argument(
                "WebSocket PTY over https/wss requires a plain http/ws endpoint",
            ));
        }
        other => {
            return Err(StrataBoxError::invalid_argument(format!(
                "unsupported endpoint scheme '{other}'"
            )));
        }
    };

    let (authority, base_path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].trim_end_matches('/')),
        None => (rest, ""),
    };
    let (host, port) = parse_authority_host_port(authority, default_port)?;
    let host_hdr_base = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.clone()
    };
    let host_header = if port == default_port {
        host_hdr_base
    } else {
        format!("{host_hdr_base}:{port}")
    };
    Ok((host, port, host_header, base_path.to_string()))
}

pub(crate) fn format_preview_url(
    sandbox_id: &str,
    port: u16,
    endpoint: &str,
    configured_domain: Option<&str>,
    domain: Option<&str>,
    scheme: Option<&str>,
) -> Result<String> {
    let clean_id = sandbox_id.trim();
    if clean_id.is_empty() {
        return Err(StrataBoxError::invalid_argument(
            "sandbox_id must not be empty",
        ));
    }
    if port == 0 {
        return Err(StrataBoxError::invalid_argument(
            "port must be in 1..=65535, got 0",
        ));
    }

    let (ep_scheme_raw, ep_rest) = endpoint
        .trim()
        .split_once("://")
        .unwrap_or(("http", endpoint.trim()));
    let ep_scheme = match ep_scheme_raw.to_ascii_lowercase().as_str() {
        "ws" => "http".to_string(),
        "wss" => "https".to_string(),
        other => other.to_string(),
    };
    let ep_authority = ep_rest.split('/').next().unwrap_or("");
    let ep_explicit_port: Option<u16> = if let Some(rest) = ep_authority.strip_prefix('[') {
        rest.split_once(']')
            .and_then(|(_, after)| after.strip_prefix(':'))
            .and_then(|p| p.parse::<u16>().ok())
    } else {
        ep_authority
            .rsplit_once(':')
            .and_then(|(_, p)| p.parse::<u16>().ok())
    };

    let explicit_domain = domain.is_some_and(|d| !d.trim().is_empty());
    let raw_dom = if explicit_domain {
        domain.unwrap_or_default().trim()
    } else if let Some(cfg) = configured_domain.map(str::trim).filter(|s| !s.is_empty()) {
        cfg
    } else {
        DEFAULT_PREVIEW_DOMAIN
    };

    let (dom_scheme, dom_rest) = match raw_dom.split_once("://") {
        Some((s, r)) => (Some(s.to_ascii_lowercase()), r),
        None => (None, raw_dom),
    };
    let mut dom_netloc = dom_rest
        .split('/')
        .next()
        .unwrap_or("")
        .trim_start_matches('.')
        .trim_end_matches('/')
        .to_string();
    if dom_netloc.is_empty() {
        return Err(StrataBoxError::invalid_argument(
            "preview domain must not be empty",
        ));
    }

    let dom_has_port = dom_netloc.contains(':');
    let dom_host = dom_netloc
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if dom_host.is_empty() {
        return Err(StrataBoxError::invalid_argument(format!(
            "invalid preview domain '{raw_dom}'"
        )));
    }
    let is_localhost_dom = dom_host == "localhost" || dom_host.ends_with(".localhost");

    let final_scheme = if let Some(s) = scheme.map(str::trim).filter(|s| !s.is_empty()) {
        s.trim_end_matches([':', '/']).to_ascii_lowercase()
    } else if let Some(ds) = dom_scheme.filter(|s| !s.is_empty()) {
        ds
    } else if explicit_domain && !is_localhost_dom {
        "https".to_string()
    } else if ep_scheme == "http" || ep_scheme == "https" {
        ep_scheme
    } else {
        "http".to_string()
    };

    if !dom_has_port && !(explicit_domain && !is_localhost_dom) {
        if let Some(ep_port) = ep_explicit_port {
            let is_default = (final_scheme == "http" && ep_port == 80)
                || (final_scheme == "https" && ep_port == 443);
            if !is_default {
                dom_netloc = format!("{dom_netloc}:{ep_port}");
            }
        }
    }

    Ok(format!("{final_scheme}://{port}-{clean_id}.{dom_netloc}"))
}

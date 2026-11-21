//! Importing builds from the network. Desktop only.
//!
//! Build sites: pobb.in and poe.ninja PoB links, with the same URL rules as upstream's
//! `Modules/BuildSiteTools.lua`. Network rules from docs/10-security.md §2.2: only allowlisted
//! hosts, HTTPS only, timeouts, a response size cap, redirects only to allowlisted hosts, and a
//! generic User-Agent with no personal data.

use std::io::Read;
use std::time::Duration;

/// Build sites we can import from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Site {
    PobbIn,
    PoeNinja,
}

impl Site {
    pub fn label(self) -> &'static str {
        match self {
            Site::PobbIn => "pobb.in",
            Site::PoeNinja => "poe.ninja",
        }
    }
}

/// A recognised build link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildLink {
    pub site: Site,
    /// The site's build id.
    pub id: String,
    /// Where the raw build code is downloaded from.
    pub download_url: String,
}

/// Hosts the importer may contact (including redirects).
pub const ALLOWED_HOSTS: &[&str] = &["pobb.in", "poe.ninja"];
/// Largest accepted response (build codes are tens of KB).
pub const MAX_RESPONSE_BYTES: u64 = 4 * 1024 * 1024;
/// Total time allowed for one download.
pub const TIMEOUT: Duration = Duration::from_secs(20);
const MAX_REDIRECTS: usize = 3;

/// Recognises a build link. Accepts the forms upstream accepts (`https://pobb.in/<id>`,
/// `https://poe.ninja/pob/<id>`, `https://poe.ninja/poe1/pob/<id>`) plus the `pob://pobbin/<id>`
/// and `pob://poeninja/<id>` protocol links; the scheme and `www.` are optional.
pub fn parse_link(text: &str) -> Option<BuildLink> {
    let text = text.trim();
    if let Some(rest) = strip_ci_prefix(text, "pob:") {
        let rest = rest.trim_start_matches(['/', '\\']);
        let (site, id) = rest.split_once(['/', '\\'])?;
        let id = id.trim_end_matches(['/', '\\']);
        return match site.to_ascii_lowercase().as_str() {
            "pobbin" => pobb_in(id),
            "poeninja" => poe_ninja(id),
            _ => None,
        };
    }
    let rest = strip_ci_prefix(text, "https://")
        .or_else(|| strip_ci_prefix(text, "http://"))
        .unwrap_or(text);
    let rest = strip_ci_prefix(rest, "www.").unwrap_or(rest);
    if let Some(path) = strip_ci_prefix(rest, "pobb.in/") {
        // Upstream: `pobb%.in/(.+)%s*$`.
        return pobb_in(path);
    }
    if let Some(path) = strip_ci_prefix(rest, "poe.ninja/") {
        // Upstream: `poe%.ninja/?p?o?e?1?/pob/(%w+)%s*$`.
        let path = path.strip_prefix("poe1/").unwrap_or(path);
        let id = path.strip_prefix("pob/")?;
        return poe_ninja(id);
    }
    None
}

fn pobb_in(id: &str) -> Option<BuildLink> {
    let id = id.trim().trim_end_matches('/');
    if id.is_empty() || id.contains(char::is_whitespace) || id.contains(['?', '#']) {
        return None;
    }
    Some(BuildLink {
        site: Site::PobbIn,
        id: id.to_string(),
        download_url: format!("https://pobb.in/pob/{id}"),
    })
}

fn poe_ninja(id: &str) -> Option<BuildLink> {
    let id = id.trim().trim_end_matches('/');
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    Some(BuildLink {
        site: Site::PoeNinja,
        id: id.to_string(),
        download_url: format!("https://poe.ninja/poe1/pob/raw/{id}"),
    })
}

fn strip_ci_prefix<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    (s.len() >= prefix.len()
        && s.is_char_boundary(prefix.len())
        && s[..prefix.len()].eq_ignore_ascii_case(prefix))
    .then(|| &s[prefix.len()..])
}

/// Errors downloading a build.
#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("{0} isn't an allowed build site address")]
    HostNotAllowed(String),
    #[error("the site took too long or couldn't be reached: {0}")]
    Network(String),
    #[error("the site answered with HTTP {0}")]
    Status(u16),
    #[error("too many redirects")]
    TooManyRedirects,
    #[error("the response was too large")]
    TooLarge,
    #[error("the site didn't return a build code")]
    NotACode,
}

/// Downloads the raw build code for a link (blocking; run it off the UI thread).
pub fn download_code(link: &BuildLink) -> Result<String, ImportError> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .max_redirects(0) // followed manually, so every hop is checked against the allowlist
        .http_status_as_error(false)
        .user_agent(concat!("pob-rust/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut url = link.download_url.clone();
    for _ in 0..=MAX_REDIRECTS {
        check_allowed(&url)?;
        let mut resp = agent.get(&url).call().map_err(|e| ImportError::Network(e.to_string()))?;
        let status = resp.status().as_u16();
        if (300..400).contains(&status) {
            let location = resp
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .ok_or(ImportError::Status(status))?;
            url = resolve_redirect(&url, location);
            continue;
        }
        if status != 200 {
            return Err(ImportError::Status(status));
        }
        let mut body = Vec::new();
        resp.body_mut()
            .as_reader()
            .take(MAX_RESPONSE_BYTES + 1)
            .read_to_end(&mut body)
            .map_err(|e| ImportError::Network(e.to_string()))?;
        if body.len() as u64 > MAX_RESPONSE_BYTES {
            return Err(ImportError::TooLarge);
        }
        let text = String::from_utf8(body).map_err(|_| ImportError::NotACode)?;
        let code = text.trim();
        if code.is_empty()
            || !code.chars().all(|c| c.is_ascii_alphanumeric() || "-_+/=".contains(c))
        {
            return Err(ImportError::NotACode);
        }
        return Ok(code.to_string());
    }
    Err(ImportError::TooManyRedirects)
}

/// Rejects anything but HTTPS to an allowlisted host.
fn check_allowed(url: &str) -> Result<(), ImportError> {
    let rest =
        url.strip_prefix("https://").ok_or_else(|| ImportError::HostNotAllowed(url.to_string()))?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default().to_ascii_lowercase();
    if host.contains(['@', ':']) || !ALLOWED_HOSTS.contains(&host.as_str()) {
        return Err(ImportError::HostNotAllowed(host));
    }
    Ok(())
}

/// Turns a `Location` header into an absolute URL (absolute, or a path on the same host).
fn resolve_redirect(current: &str, location: &str) -> String {
    if location.starts_with("https://") || location.starts_with("http://") {
        return location.to_string();
    }
    let origin_end = current.find("://").map_or(0, |i| i + 3);
    let host_end = current[origin_end..].find('/').map_or(current.len(), |i| origin_end + i);
    format!("{}/{}", &current[..host_end], location.trim_start_matches('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pobb_in_links() {
        let l = parse_link("https://pobb.in/AbC123xyz").unwrap();
        assert_eq!((l.site, l.id.as_str()), (Site::PobbIn, "AbC123xyz"));
        assert_eq!(l.download_url, "https://pobb.in/pob/AbC123xyz");
        assert_eq!(parse_link("  pobb.in/AbC123xyz/ \n").unwrap().id, "AbC123xyz");
        assert_eq!(parse_link("https://www.pobb.in/AbC123xyz").unwrap().id, "AbC123xyz");
        assert_eq!(parse_link("pob://pobbin/AbC123xyz").unwrap().id, "AbC123xyz");
        assert!(parse_link("https://pobb.in/").is_none());
        assert!(parse_link("https://pobb.in/abc def").is_none());
    }

    #[test]
    fn poe_ninja_links() {
        for link in [
            "https://poe.ninja/pob/a1B2c3",
            "https://poe.ninja/poe1/pob/a1B2c3",
            "poe.ninja/pob/a1B2c3/",
            "pob://poeninja/a1B2c3",
        ] {
            let l = parse_link(link).unwrap_or_else(|| panic!("{link}"));
            assert_eq!((l.site, l.id.as_str()), (Site::PoeNinja, "a1B2c3"));
            assert_eq!(l.download_url, "https://poe.ninja/poe1/pob/raw/a1B2c3");
        }
        assert!(
            parse_link("https://poe.ninja/builds/settlers/character/acc/char").is_none(),
            "character pages aren't PoB links"
        );
        assert!(parse_link("https://poe.ninja/pob/a-b").is_none());
    }

    #[test]
    fn other_text_is_not_a_link() {
        assert!(parse_link("eNrtfWtz2ziy6Gfvr2D5w56qe0sKnyKpTWZLj8STGcfx2kpmd").is_none());
        assert!(parse_link("https://evil.example/pobb.in/abc").is_none());
        assert!(parse_link("https://pastebin.com/abc").is_none());
    }

    #[test]
    fn only_allowed_hosts() {
        assert!(check_allowed("https://pobb.in/pob/x").is_ok());
        assert!(check_allowed("https://poe.ninja/poe1/pob/raw/x").is_ok());
        assert!(check_allowed("http://pobb.in/pob/x").is_err(), "HTTPS only");
        assert!(check_allowed("https://pobb.in.evil.example/x").is_err());
        assert!(check_allowed("https://user@pobb.in/x").is_err());
        assert!(check_allowed("https://pobb.in:8443/x").is_err());
        assert_eq!(resolve_redirect("https://pobb.in/pob/x", "/pob/y"), "https://pobb.in/pob/y");
    }
}

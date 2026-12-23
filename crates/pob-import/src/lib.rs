//! Importing builds and characters from the network. Desktop only.
//!
//! Supports build links from pobb.in and poe.ninja, recognised with the same URL rules as
//! Path of Building's build site code. [`parse_link`] turns pasted text into a [`BuildLink`],
//! [`unsupported_link_hint`] explains links we can't use, and [`download_code`] fetches the
//! build code. [`account`] reads the characters of public Path of Exile profiles.
//!
//! Network rules from docs/10-security.md §2.2: only allowlisted hosts, HTTPS only, timeouts, a
//! response size cap, redirects only to allowlisted hosts, and a generic User-Agent with no
//! personal data.

pub mod account;
pub mod trade;

use std::io::Read;
use std::time::Duration;

/// Build sites we can import from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Site {
    PobbIn,
    PoeNinja,
}

impl Site {
    /// The site's name for display, e.g. `"pobb.in"`.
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
/// Most redirects followed for one download.
const MAX_REDIRECTS: usize = 3;
/// Where Path of Building's timeless jewel tables are downloaded from: its GitHub repository.
/// Build links can't point here.
const DATA_HOST: &str = "raw.githubusercontent.com";
const DATA_REPO: &str = "PathOfBuildingCommunity/PathOfBuilding";
const TABLES_DIR: &str = "src/Data/TimelessJewelData";
/// Total time allowed for one table file (up to 5 MB).
const DATA_TIMEOUT: Duration = Duration::from_secs(120);

/// Recognises a build link.
///
/// Accepts the forms PoB accepts (`https://pobb.in/<id>`, `https://poe.ninja/pob/<id>`,
/// `https://poe.ninja/poe1/pob/<id>`), plus the `pob://pobbin/<id>` and `pob://poeninja/<id>`
/// protocol links. The scheme and `www.` are optional, and matching ignores case.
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
        // As in PoB, everything after `pobb.in/` is the id.
        return pobb_in(path);
    }
    if let Some(path) = strip_ci_prefix(rest, "poe.ninja/") {
        // As in PoB: an optional `poe1/`, then `pob/`, then an id of letters and digits.
        let path = path.strip_prefix("poe1/").unwrap_or(path);
        let id = path.strip_prefix("pob/")?;
        return poe_ninja(id);
    }
    None
}

/// For text that is a link but not one we can import, a short explanation of what to do instead.
/// Returns `None` for supported links and for text that isn't a link (e.g. a build code).
pub fn unsupported_link_hint(text: &str) -> Option<String> {
    let text = text.trim();
    if parse_link(text).is_some() {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    let rest = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("http://"));
    let looks_like_link = rest.is_some() || lower.starts_with("www.") || lower.starts_with("pob:");
    if !looks_like_link {
        return None;
    }
    let host = rest.unwrap_or(&lower).split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.strip_prefix("www.").unwrap_or(host);
    Some(match host {
        "poe.ninja" if lower.contains("/character/") => "This is a poe.ninja character page, which can't be imported directly \
            (poe.ninja only lets browsers open it). Open the page, click \"Copy PoB code\", and paste the code here."
            .to_string(),
        "poe.ninja" | "pobb.in" => format!(
            "This {host} link isn't a build link. Use a build link like https://pobb.in/<id> or \
             https://poe.ninja/pob/<id>, or paste the build code."
        ),
        _ => format!(
            "Links from {host} aren't supported. Supported: pobb.in and poe.ninja build links. \
             You can also paste the build code itself."
        ),
    })
}

/// Builds a pobb.in link from an id, rejecting ids with whitespace, `?` or `#`.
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

/// Builds a poe.ninja link from an id, which must be ASCII letters and digits only.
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

/// Strips `prefix` from the start of `s`, ignoring ASCII case.
///
/// The lifetime `'a` says the returned slice borrows from `s`, not from `prefix`. The
/// `is_char_boundary` check avoids a panic when slicing in the middle of a multi-byte character.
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
    #[error("{0} isn't the file it should be (wrong size or checksum)")]
    WrongFile(String),
    #[error("the site asks to wait {0} seconds before the next request")]
    RateLimited(u64),
}

/// Downloads the raw build code for a link.
///
/// This blocks until done, so run it off the UI thread. Redirects are followed by hand, and
/// every hop is checked against [`ALLOWED_HOSTS`]. The response must look like a base64 code.
pub fn download_code(link: &BuildLink) -> Result<String, ImportError> {
    let body = fetch(&link.download_url, ALLOWED_HOSTS, MAX_RESPONSE_BYTES, TIMEOUT)?;
    let text = String::from_utf8(body).map_err(|_| ImportError::NotACode)?;
    let code = text.trim();
    if code.is_empty() || !code.chars().all(|c| c.is_ascii_alphanumeric() || "-_+/=".contains(c)) {
        return Err(ImportError::NotACode);
    }
    Ok(code.to_string())
}

/// Downloads one of PoB's timeless jewel table files, as the pinned `commit` of its GitHub
/// repository has it, and checks its size and SHA-256 hash. This blocks until done.
pub fn download_table_file(
    commit: &str,
    file: &str,
    bytes: u64,
    sha256: &str,
) -> Result<Vec<u8>, ImportError> {
    use sha2::{Digest, Sha256};
    let url = format!("https://{DATA_HOST}/{DATA_REPO}/{commit}/{TABLES_DIR}/{file}");
    let body = fetch(&url, &[DATA_HOST], bytes, DATA_TIMEOUT)?;
    let hash: String = Sha256::digest(&body).iter().map(|b| format!("{b:02x}")).collect();
    if body.len() as u64 != bytes || hash != sha256 {
        return Err(ImportError::WrongFile(file.to_string()));
    }
    Ok(body)
}

/// Fetches a URL on one of `hosts`, at most `max_bytes` of it.
fn fetch(
    url: &str,
    hosts: &[&str],
    max_bytes: u64,
    timeout: Duration,
) -> Result<Vec<u8>, ImportError> {
    fetch_with(url, hosts, max_bytes, timeout, |_| {})
}

/// [`fetch`], which also shows the headers of every answer to `headers`. Redirects are followed
/// by hand, and every hop must be on one of the hosts too.
fn fetch_with(
    url: &str,
    hosts: &[&str],
    max_bytes: u64,
    timeout: Duration,
    headers: impl Fn(&ureq::http::HeaderMap),
) -> Result<Vec<u8>, ImportError> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .max_redirects(0) // followed manually, so every hop is checked against the allowlist
        // Return error statuses as normal responses, so we can handle redirects and report
        // the status ourselves.
        .http_status_as_error(false)
        .user_agent(concat!("pob-rust/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut url = url.to_string();
    for _ in 0..=MAX_REDIRECTS {
        check_allowed(&url, hosts)?;
        let mut resp = agent.get(&url).call().map_err(|e| ImportError::Network(e.to_string()))?;
        let status = resp.status().as_u16();
        headers(resp.headers());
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
        // Read at most one byte past the limit, so an oversized body is detected without being
        // read in full.
        let mut body = Vec::new();
        resp.body_mut()
            .as_reader()
            .take(max_bytes + 1)
            .read_to_end(&mut body)
            .map_err(|e| ImportError::Network(e.to_string()))?;
        if body.len() as u64 > max_bytes {
            return Err(ImportError::TooLarge);
        }
        return Ok(body);
    }
    Err(ImportError::TooManyRedirects)
}

/// Rejects anything but HTTPS to an allowlisted host.
///
/// A host containing `@` (user info) or `:` (a port) is rejected too, since either could hide
/// the real host.
fn check_allowed(url: &str, hosts: &[&str]) -> Result<(), ImportError> {
    // The tests of this crate, and no other program, may ask a server of their own.
    #[cfg(test)]
    if url.starts_with("http://127.0.0.1:") {
        return Ok(());
    }
    let rest =
        url.strip_prefix("https://").ok_or_else(|| ImportError::HostNotAllowed(url.to_string()))?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default().to_ascii_lowercase();
    if host.contains(['@', ':']) || !hosts.contains(&host.as_str()) {
        return Err(ImportError::HostNotAllowed(host));
    }
    Ok(())
}

/// Turns a redirect's `Location` header into an absolute URL.
///
/// The header is either already absolute or a path on the current host.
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
    fn hints_for_unsupported_links() {
        let character = "https://poe.ninja/poe1/builds/covens/character/someone-1234/SomeChar#i=0";
        assert!(parse_link(character).is_none());
        assert!(unsupported_link_hint(character).unwrap().contains("Copy PoB code"));
        assert!(
            unsupported_link_hint("https://pastebin.com/abc").unwrap().contains("pastebin.com")
        );
        assert!(
            unsupported_link_hint("https://poe.ninja/poe1/builds")
                .unwrap()
                .contains("isn't a build link")
        );
        assert_eq!(unsupported_link_hint("https://pobb.in/AbC123"), None, "supported link");
        assert_eq!(unsupported_link_hint("eNrtfW1zm8iy8OfVr6BcdZ96bkVxm"), None, "a build code");
    }

    #[test]
    fn only_allowed_hosts() {
        let allowed = |url: &str| check_allowed(url, ALLOWED_HOSTS).is_ok();
        assert!(allowed("https://pobb.in/pob/x"));
        assert!(allowed("https://poe.ninja/poe1/pob/raw/x"));
        assert!(!allowed("http://pobb.in/pob/x"), "HTTPS only");
        assert!(!allowed("https://pobb.in.evil.example/x"));
        assert!(!allowed("https://user@pobb.in/x"));
        assert!(!allowed("https://pobb.in:8443/x"));
        // The timeless jewel tables' host is only for those, and they come from nowhere else.
        assert!(!allowed("https://raw.githubusercontent.com/x"));
        assert!(check_allowed("https://raw.githubusercontent.com/x", &[DATA_HOST]).is_ok());
        assert!(check_allowed("https://pobb.in/x", &[DATA_HOST]).is_err());
        assert_eq!(resolve_redirect("https://pobb.in/pob/x", "/pob/y"), "https://pobb.in/pob/y");
    }
}

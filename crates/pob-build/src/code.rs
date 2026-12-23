//! Build share codes, the short strings people paste to share a build.
//!
//! A code is the build XML compressed with zlib, then base64 encoded with `-` and `_` in place
//! of `+` and `/` (so it is safe in a URL). This is the same format Path of Building uses.
//! [`encode`] makes a code and [`decode`] reads one.

use std::io::{Read, Write};

use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::{GzEncoder, ZlibEncoder};

use crate::BuildError;
use crate::xml::MAX_XML_BYTES;

/// Encodes build XML as a share code.
pub fn encode(xml: &str) -> String {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
    enc.write_all(xml.as_bytes()).expect("writing to a Vec cannot fail");
    let compressed = enc.finish().expect("writing to a Vec cannot fail");
    base64_encode(&compressed).replace('+', "-").replace('/', "_")
}

/// Packs text the same way but with gzip, as the trade site takes a search in a link.
pub(crate) fn encode_gzip(text: &str) -> String {
    let mut enc = GzEncoder::new(Vec::new(), Compression::best());
    enc.write_all(text.as_bytes()).expect("writing to a Vec cannot fail");
    let compressed = enc.finish().expect("writing to a Vec cannot fail");
    base64_encode(&compressed).replace('+', "-").replace('/', "_")
}

/// Decodes a share code to build XML.
///
/// Accepts both base64 alphabets, optional padding and whitespace. Decompression stops at
/// [`MAX_XML_BYTES`], so a tiny code that expands to gigabytes (a "zip bomb") can't use up
/// memory.
pub fn decode(code: &str) -> Result<String, BuildError> {
    let cleaned: String = code.trim().chars().filter(|c| !c.is_whitespace()).collect();
    let bytes =
        base64_decode(&cleaned.replace('-', "+").replace('_', "/")).ok_or(BuildError::BadCode)?;
    let mut out = Vec::new();
    // Read at most one byte past the limit, so we can tell "too large" from "exactly at it".
    ZlibDecoder::new(&bytes[..])
        .take(MAX_XML_BYTES as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|_| BuildError::BadCode)?;
    if out.len() > MAX_XML_BYTES {
        return Err(BuildError::TooLarge);
    }
    String::from_utf8(out).map_err(|_| BuildError::BadCode)
}

/// The standard base64 alphabet.
const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 encoding with `=` padding.
fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                B64[((n >> (18 - 6 * i)) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

/// Lenient base64 decoding: padding is optional. Returns `None` on a character outside the
/// alphabet.
fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes() {
        if c == b'=' {
            break;
        }
        acc = (acc << 6) | B64.iter().position(|&x| x == c)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let xml = "<PathOfBuilding><Build level=\"90\"/></PathOfBuilding>";
        let code = encode(xml);
        assert!(!code.contains('+') && !code.contains('/'));
        assert_eq!(decode(&code).unwrap(), xml);
        assert_eq!(decode(&format!("  {code}\n")).unwrap(), xml, "whitespace tolerated");
    }

    #[test]
    fn rejects_garbage_and_bombs() {
        assert!(decode("not a code!").is_err());
        assert!(decode("AAAA").is_err());
        // 17 MB of zeros compresses to a tiny code; decoding must stop at the cap.
        let big = "0".repeat(MAX_XML_BYTES + 1024);
        assert!(matches!(decode(&encode(&big)), Err(BuildError::TooLarge)));
    }
}

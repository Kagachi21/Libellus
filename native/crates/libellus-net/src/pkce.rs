//! OAuth 2.0 authorization code flow with PKCE (S256), client-side.
//!
//! The verifier is derived from caller-supplied entropy and never leaves the
//! process; the challenge is `base64url(SHA-256(verifier))`. Nothing here
//! opens a socket: [`crate::provider::authorize_url`] builds the URL a browser
//! opens, and [`crate::provider::exchange_code`] redeems the code through the
//! `HttpTransport` seam.

use sha2::{Digest, Sha256};

/// The PKCE transformation the flow uses. Plain is refused.
pub const PKCE_METHOD: &str = "S256";

/// The shortest entropy input accepted for a verifier.
///
/// RFC 7636 requires a verifier of at least 43 characters; 32 bytes encode to
/// 43 base64url characters.
pub const MIN_ENTROPY_BYTES: usize = 32;

/// The verifier/challenge pair for one authorization attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PkcePair {
    /// Kept local until the token exchange; never placed in the URL.
    pub verifier: String,
    /// Sent in the authorization URL.
    pub challenge: String,
    pub method: &'static str,
}

impl PkcePair {
    /// Derives the pair from at least [`MIN_ENTROPY_BYTES`] bytes.
    pub fn from_entropy(entropy: &[u8]) -> Option<Self> {
        if entropy.len() < MIN_ENTROPY_BYTES {
            return None;
        }
        let verifier = base64url(entropy);
        let digest = Sha256::digest(verifier.as_bytes());
        Some(Self {
            challenge: base64url(&digest),
            verifier,
            method: PKCE_METHOD,
        })
    }
}

/// base64url without padding, as RFC 7636 requires.
pub fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[((triple >> 18) & 0x3F) as usize] as char);
        out.push(ALPHABET[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[((triple >> 6) & 0x3F) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[(triple & 0x3F) as usize] as char);
        }
    }
    out
}

/// Percent-encodes one query component, leaving RFC 3986 unreserved
/// characters untouched.
pub fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => {
                out.push('%');
                out.push_str(&format!("{byte:02X}"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64url_matches_the_rfc_7636_example() {
        // RFC 7636 Appendix B: the challenge for the sample verifier.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let digest = Sha256::digest(verifier.as_bytes());
        assert_eq!(
            base64url(&digest),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn short_entropy_is_refused_and_enough_entropy_produces_a_verifier_and_challenge() {
        assert!(PkcePair::from_entropy(&[7u8; 8]).is_none());
        let pair = PkcePair::from_entropy(&[7u8; 32]).expect("pair");
        assert_eq!(pair.method, "S256");
        assert!(pair.verifier.len() >= 43, "verifier {}", pair.verifier.len());
        assert_ne!(pair.verifier, pair.challenge);
        assert!(!pair.verifier.contains('='), "no padding in base64url");
    }

    #[test]
    fn query_components_are_percent_encoded() {
        assert_eq!(percent_encode("a b/c?d=e"), "a%20b%2Fc%3Fd%3De");
        assert_eq!(percent_encode("A-z_0.9~"), "A-z_0.9~");
    }
}

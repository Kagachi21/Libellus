//! Token material, kept out of every serialiser.
//!
//! FR-73's rule is that tokens are passed to the keychain crate and never to
//! `serde`. These types deliberately derive neither `Serialize` nor
//! `Deserialize`; the crate has no `serde` dependency at all. `Debug` is
//! redacted so a token cannot reach a log line through a derived formatter.

use std::fmt;

/// An OAuth access token.
#[derive(Clone, PartialEq, Eq)]
pub struct AccessToken(String);

impl AccessToken {
    pub fn new(secret: impl Into<String>) -> Self {
        Self(secret.into())
    }

    /// The secret, for building an `Authorization` header or a token-exchange
    /// form body and nothing else.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for AccessToken {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("AccessToken(<redacted>)")
    }
}

/// An OAuth refresh token.
#[derive(Clone, PartialEq, Eq)]
pub struct RefreshToken(String);

impl RefreshToken {
    pub fn new(secret: impl Into<String>) -> Self {
        Self(secret.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for RefreshToken {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("RefreshToken(<redacted>)")
    }
}

/// What one authorization produced.
#[derive(Clone, PartialEq, Eq)]
pub struct TokenPair {
    pub access: AccessToken,
    pub refresh: Option<RefreshToken>,
    pub expires_in_secs: Option<u64>,
}

impl fmt::Debug for TokenPair {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TokenPair")
            .field("access", &self.access)
            .field("refresh", &self.refresh)
            .field("expires_in_secs", &self.expires_in_secs)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_output_never_contains_the_secret() {
        let pair = TokenPair {
            access: AccessToken::new("super-secret-access"),
            refresh: Some(RefreshToken::new("super-secret-refresh")),
            expires_in_secs: Some(3600),
        };
        let printed = format!("{pair:?}");
        assert!(!printed.contains("super-secret"), "{printed}");
        assert!(printed.contains("redacted"), "{printed}");
        assert!(printed.contains("3600"), "{printed}");
    }
}

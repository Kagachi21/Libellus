#![forbid(unsafe_code)]
//! FR-73…FR-77, FR-112, FR-113: cloud connectors behind one provider trait.
//!
//! The shape is the same for every provider: OAuth 2.0 authorization code with
//! PKCE (S256), tokens stored in a [`keychain::TokenStore`] and never
//! serialised, then browse / open / save-back over an [`provider::HttpTransport`].
//!
//! Two seams keep this crate honest without a compiler:
//!
//! - **Transport.** The default build links no HTTP client. [`UnwiredTransport`]
//!   reports that with a reason, so a provider call fails instead of pretending
//!   the network exists. With `os-client`, `CurlTransport` uses the operating
//!   system's curl through stdin configuration and scratch files.
//! - **Keychain.** Token material is handed to [`keychain::TokenStore`]. The
//!   default build links no OS keychain backend. With `os-keychain`,
//!   `OsKeychain` uses the credential utility the platform provides.
//!
//! Both features are off by default and add no Cargo dependency. No telemetry
//! is emitted by this crate.
//!
//! [`settings::ProviderSetting`] is the settings surface for a connector: client
//! id, optional tenant, enabled flag and no token field. SharePoint's
//! tenant-consent prerequisite and Adobe's terms statement live there as
//! constants a settings screen prints before the first sign-in.

pub mod json;
pub mod keychain;
pub mod pkce;
pub mod provider;
pub mod providers;
pub mod settings;
pub mod token;
#[cfg(feature = "os-client")]
pub mod transport;

pub use keychain::{os_keychain_api, KeychainNotWired, MemoryTokenStore, TokenStore};
#[cfg(feature = "os-keychain")]
pub use keychain::OsKeychain;
pub use pkce::{base64url, PkcePair};
pub use provider::{
    authorize_url, exchange_code, save_local_then_upload, CloudProvider, HttpTransport,
    HttpResponse, NetRefusal, ProviderKind, RemoteEntry, UnwiredTransport,
};
pub use settings::{prerequisite_for, ProviderSetting, ProviderSettings};
pub use token::{AccessToken, RefreshToken, TokenPair};
#[cfg(feature = "os-client")]
pub use transport::{CurlTransport, TRANSPORT_LIMITATION};

/// The transport this build can use, named for a settings or diagnostics row.
#[cfg(feature = "os-client")]
pub fn transport_api() -> &'static str {
    transport::CURL
}

/// The transport this build can use, named for a settings or diagnostics row.
#[cfg(not(feature = "os-client"))]
pub fn transport_api() -> &'static str {
    "none"
}

/// What the connectors do not claim.
pub const NET_LIMITATION: &str = "Connectors speak OAuth 2.0 with PKCE and keep token material in the keychain only. The default build links no HTTP client and no OS keychain backend, so a call reports which seam is not wired. The opt-in os-client feature uses the operating system's curl through stdin configuration, and os-keychain uses the OS credential store; both stay off by default. Nothing here emits telemetry. The account's own terms (Adobe's, Microsoft's) govern what happens on the provider side.";

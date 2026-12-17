//! One provider trait, one refusal taxonomy, one transport seam.
//!
//! Every connector — the four FR-73…FR-76 providers and the two FR-112/FR-113
//! additions — implements [`CloudProvider`]. The shared code here is the part
//! that must not differ between them: the authorization URL, the code
//! exchange, the keychain hand-off, the bearer request, and the offline rule
//! that a failed upload never precedes the local save.

use std::path::{Path, PathBuf};

use libellus_core::error::{CoreError, ErrorCode};

use super::json::{self, Value};
use super::keychain::TokenStore;
use super::pkce::{percent_encode, PkcePair, PKCE_METHOD};
use super::token::{AccessToken, RefreshToken, TokenPair};

/// What the connector refuses, with a stable code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetRefusal {
    /// No HTTP client is linked in this build.
    TransportNotWired { transport: &'static str },
    /// A linked transport could not complete the request.
    TransportFailed {
        transport: &'static str,
        detail: String,
    },
    /// No OS keychain backend is linked in this build.
    KeychainNotWired { api: &'static str },
    /// A linked keychain backend could not complete the operation.
    KeychainFailed {
        api: &'static str,
        detail: String,
    },
    /// The provider requires an administrator's tenant-wide consent first.
    TenantConsentRequired { provider: &'static str },
    /// The provider's account terms must be accepted before connecting.
    TermsNotAccepted { provider: &'static str },
    /// No token is stored for this provider and account.
    AuthRequired { provider: &'static str },
    /// The connector has no client id in settings.
    NotConfigured { provider: &'static str, setting: &'static str },
    /// The PKCE entropy was too short for a verifier.
    EntropyTooShort { needed: usize },
    /// A provider response was not what its API promises.
    ResponseInvalid { provider: &'static str, detail: String },
    /// The provider has no item at the named path.
    RemoteNotFound { provider: &'static str, path: String },
}

impl NetRefusal {
    pub fn code(&self) -> &'static str {
        match self {
            Self::TransportNotWired { .. } => "net_transport_not_wired",
            Self::TransportFailed { .. } => "net_transport_failed",
            Self::KeychainNotWired { .. } => "keychain_not_wired",
            Self::KeychainFailed { .. } => "keychain_failed",
            Self::TenantConsentRequired { .. } => "tenant_consent_required",
            Self::TermsNotAccepted { .. } => "terms_not_accepted",
            Self::AuthRequired { .. } => "auth_required",
            Self::NotConfigured { .. } => "not_configured",
            Self::EntropyTooShort { .. } => "entropy_too_short",
            Self::ResponseInvalid { .. } => "response_invalid",
            Self::RemoteNotFound { .. } => "remote_not_found",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::TransportNotWired { transport } => format!(
                "The {transport} HTTP transport is not linked in this build, so no request was sent and no network call was made."
            ),
            Self::TransportFailed { transport, detail } => format!(
                "The {transport} HTTP transport could not complete the request: {detail} No token was changed."
            ),
            Self::KeychainNotWired { api } => format!(
                "The OS keychain backend ({api}) is not linked in this build, so token material cannot be stored."
            ),
            Self::KeychainFailed { api, detail } => format!(
                "The OS keychain backend ({api}) could not complete the operation: {detail} No partial token was kept."
            ),
            Self::TenantConsentRequired { provider } => format!(
                "{provider} requires a tenant administrator to grant tenant-wide consent to this application before the first sign-in."
            ),
            Self::TermsNotAccepted { provider } => format!(
                "{provider} is governed by the provider's own terms for the account that signs in; accept them before connecting."
            ),
            Self::AuthRequired { provider } => format!(
                "No stored token for {provider}. Sign in to that connector first."
            ),
            Self::NotConfigured { provider, setting } => format!(
                "The {provider} connector has no client id. Set {setting} in settings first."
            ),
            Self::EntropyTooShort { needed } => format!(
                "PKCE needs at least {needed} bytes of entropy for the verifier, and fewer were supplied."
            ),
            Self::ResponseInvalid { provider, detail } => {
                format!("The {provider} response could not be read: {detail}")
            }
            Self::RemoteNotFound { provider, path } => {
                format!("The {provider} provider has no item at {path}.")
            }
        }
    }

    /// The engine's error shape, so a connector failure has a stated code.
    pub fn error(&self) -> CoreError {
        CoreError::new(ErrorCode::Unsupported)
            .with_message(self.message())
            .with_detail(self.code())
    }
}

/// The connectors, by stable key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ProviderKind {
    GoogleDrive,
    OneDrive,
    Dropbox,
    Box,
    SharePoint,
    AdobeDocumentCloud,
}

impl ProviderKind {
    pub const ALL: [ProviderKind; 6] = [
        ProviderKind::GoogleDrive,
        ProviderKind::OneDrive,
        ProviderKind::Dropbox,
        ProviderKind::Box,
        ProviderKind::SharePoint,
        ProviderKind::AdobeDocumentCloud,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ProviderKind::GoogleDrive => "google_drive",
            ProviderKind::OneDrive => "onedrive",
            ProviderKind::Dropbox => "dropbox",
            ProviderKind::Box => "box",
            ProviderKind::SharePoint => "sharepoint",
            ProviderKind::AdobeDocumentCloud => "adobe_document_cloud",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            ProviderKind::GoogleDrive => "Google Drive",
            ProviderKind::OneDrive => "OneDrive",
            ProviderKind::Dropbox => "Dropbox",
            ProviderKind::Box => "Box",
            ProviderKind::SharePoint => "SharePoint",
            ProviderKind::AdobeDocumentCloud => "Adobe Document Cloud",
        }
    }

    pub fn from_key(key: &str) -> Option<ProviderKind> {
        ProviderKind::ALL
            .into_iter()
            .find(|kind| kind.as_str() == key)
    }

    /// The settings key that holds this connector's OAuth client id.
    pub fn client_id_setting(self) -> &'static str {
        match self {
            ProviderKind::GoogleDrive => "cloud.google_drive.clientId",
            ProviderKind::OneDrive => "cloud.onedrive.clientId",
            ProviderKind::Dropbox => "cloud.dropbox.clientId",
            ProviderKind::Box => "cloud.box.clientId",
            ProviderKind::SharePoint => "cloud.sharepoint.clientId",
            ProviderKind::AdobeDocumentCloud => "cloud.adobe_document_cloud.clientId",
        }
    }
}

/// One row in a provider's listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteEntry {
    pub id: String,
    pub name: String,
    pub path: String,
    pub is_folder: bool,
}

/// What a transport returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

/// The network seam. The default build links no HTTP client crate.
pub trait HttpTransport {
    fn request(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<&[u8]>,
    ) -> Result<HttpResponse, NetRefusal>;
}

/// The transport a build with no HTTP client uses: it refuses by name.
#[derive(Debug, Clone, Copy, Default)]
pub struct UnwiredTransport;

impl HttpTransport for UnwiredTransport {
    fn request(
        &self,
        _method: &str,
        _url: &str,
        _headers: &[(&str, &str)],
        _body: Option<&[u8]>,
    ) -> Result<HttpResponse, NetRefusal> {
        Err(NetRefusal::TransportNotWired { transport: "none" })
    }
}

/// A connector behind one trait.
pub trait CloudProvider {
    fn kind(&self) -> ProviderKind;

    /// The authorization endpoint, owned because a tenant-scoped provider
    /// (SharePoint) puts the tenant in the URL.
    fn authorize_endpoint(&self) -> String;

    /// The token endpoint, owned for the same tenant reason.
    fn token_endpoint(&self) -> String;

    fn api_base(&self) -> &'static str;
    fn scopes(&self) -> &'static [&'static str];

    /// Prerequisites a settings screen shows before the first sign-in.
    fn prerequisites(&self) -> &'static [&'static str] {
        &[]
    }

    /// Builds the URL a browser opens. The PKCE challenge goes on the wire;
    /// the verifier stays local.
    fn authorize(
        &self,
        client_id: &str,
        redirect_uri: &str,
        state: &str,
        pkce: &PkcePair,
    ) -> String {
        authorize_url(
            &self.authorize_endpoint(),
            client_id,
            redirect_uri,
            self.scopes(),
            state,
            &pkce.challenge,
        )
    }

    /// Redeems the authorization code and hands the tokens to the keychain.
    ///
    /// The tokens go from [`exchange_code`] straight into [`store_tokens`];
    /// they are never serialised and never returned to the caller.
    fn complete_authorization(
        &self,
        transport: &dyn HttpTransport,
        store: &dyn TokenStore,
        account: &str,
        client_id: &str,
        redirect_uri: &str,
        code: &str,
        pkce: &PkcePair,
    ) -> Result<(), NetRefusal> {
        let tokens = exchange_code(
            transport,
            self.kind(),
            &self.token_endpoint(),
            client_id,
            redirect_uri,
            code,
            &pkce.verifier,
        )?;
        store_tokens(store, self.kind(), account, &tokens)
    }

    fn browse(
        &self,
        transport: &dyn HttpTransport,
        store: &dyn TokenStore,
        account: &str,
        folder: &str,
    ) -> Result<Vec<RemoteEntry>, NetRefusal>;

    fn open(
        &self,
        transport: &dyn HttpTransport,
        store: &dyn TokenStore,
        account: &str,
        id: &str,
    ) -> Result<Vec<u8>, NetRefusal>;

    fn save_back(
        &self,
        transport: &dyn HttpTransport,
        store: &dyn TokenStore,
        account: &str,
        id: &str,
        bytes: &[u8],
    ) -> Result<RemoteEntry, NetRefusal>;
}

/// Builds an OAuth 2.0 authorization-code URL with a PKCE S256 challenge.
pub fn authorize_url(
    endpoint: &str,
    client_id: &str,
    redirect_uri: &str,
    scopes: &[&str],
    state: &str,
    challenge: &str,
) -> String {
    let separator = if endpoint.contains('?') { '&' } else { '?' };
    let scope = scopes.join(" ");
    format!(
        "{endpoint}{separator}response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&code_challenge={}&code_challenge_method={PKCE_METHOD}",
        percent_encode(client_id),
        percent_encode(redirect_uri),
        percent_encode(&scope),
        percent_encode(state),
        percent_encode(challenge),
    )
}

/// Redeems an authorization code for tokens at `token_endpoint`.
pub fn exchange_code(
    transport: &dyn HttpTransport,
    provider: ProviderKind,
    token_endpoint: &str,
    client_id: &str,
    redirect_uri: &str,
    code: &str,
    verifier: &str,
) -> Result<TokenPair, NetRefusal> {
    let body = format!(
        "grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}",
        percent_encode(code),
        percent_encode(redirect_uri),
        percent_encode(client_id),
        percent_encode(verifier),
    );
    let headers = [
        ("Content-Type", "application/x-www-form-urlencoded"),
        ("Accept", "application/json"),
    ];
    let response = transport.request("POST", token_endpoint, &headers, Some(body.as_bytes()))?;
    if !(200..300).contains(&response.status) {
        return Err(NetRefusal::ResponseInvalid {
            provider: provider.as_str(),
            detail: format!("token exchange returned status {}", response.status),
        });
    }
    parse_token_body(&response.body).ok_or_else(|| NetRefusal::ResponseInvalid {
        provider: provider.as_str(),
        detail: "token response could not be parsed".to_string(),
    })
}

/// Hands tokens to the keychain store. The only path out of [`TokenPair`].
pub fn store_tokens(
    store: &dyn TokenStore,
    provider: ProviderKind,
    account: &str,
    tokens: &TokenPair,
) -> Result<(), NetRefusal> {
    store.store(provider.as_str(), account, tokens)
}

/// Loads the stored access token for a provider and account.
pub fn access_token(
    store: &dyn TokenStore,
    provider: ProviderKind,
    account: &str,
) -> Result<AccessToken, NetRefusal> {
    match store.load(provider.as_str(), account)? {
        Some(tokens) => Ok(tokens.access),
        None => Err(NetRefusal::AuthRequired {
            provider: provider.as_str(),
        }),
    }
}

/// Sends an authorized request and parses a JSON response.
pub fn api_json(
    transport: &dyn HttpTransport,
    provider: ProviderKind,
    access: &AccessToken,
    method: &str,
    url: &str,
    body: Option<&[u8]>,
    content_type: Option<&str>,
) -> Result<Value, NetRefusal> {
    let response = send(transport, access, method, url, body, content_type)?;
    if !(200..300).contains(&response.status) {
        return Err(NetRefusal::ResponseInvalid {
            provider: provider.as_str(),
            detail: format!("{method} returned status {}", response.status),
        });
    }
    let text = String::from_utf8_lossy(&response.body);
    json::parse(&text).ok_or_else(|| NetRefusal::ResponseInvalid {
        provider: provider.as_str(),
        detail: format!("{method} did not return JSON"),
    })
}

/// Sends an authorized request and returns the raw response bytes.
pub fn api_bytes(
    transport: &dyn HttpTransport,
    provider: ProviderKind,
    access: &AccessToken,
    method: &str,
    url: &str,
    body: Option<&[u8]>,
    content_type: Option<&str>,
) -> Result<Vec<u8>, NetRefusal> {
    let response = send(transport, access, method, url, body, content_type)?;
    if !(200..300).contains(&response.status) {
        return Err(NetRefusal::ResponseInvalid {
            provider: provider.as_str(),
            detail: format!("{method} returned status {}", response.status),
        });
    }
    Ok(response.body)
}

fn send(
    transport: &dyn HttpTransport,
    access: &AccessToken,
    method: &str,
    url: &str,
    body: Option<&[u8]>,
    content_type: Option<&str>,
) -> Result<HttpResponse, NetRefusal> {
    let auth = format!("Bearer {}", access.expose());
    let mut headers: Vec<(&str, &str)> = vec![("Authorization", auth.as_str()), ("Accept", "application/json")];
    if let Some(kind) = content_type {
        headers.push(("Content-Type", kind));
    }
    transport.request(method, url, &headers, body)
}

/// A provider response that was not what its API promises.
pub fn response_invalid(provider: ProviderKind, detail: impl Into<String>) -> NetRefusal {
    NetRefusal::ResponseInvalid {
        provider: provider.as_str(),
        detail: detail.into(),
    }
}

/// A linked transport's own failure, named rather than hidden behind "not wired".
pub fn transport_failed(transport: &'static str, detail: impl Into<String>) -> NetRefusal {
    NetRefusal::TransportFailed {
        transport,
        detail: detail.into(),
    }
}

/// A linked keychain's own failure, named rather than hidden behind "not wired".
pub fn keychain_failed(api: &'static str, detail: impl Into<String>) -> NetRefusal {
    NetRefusal::KeychainFailed {
        api,
        detail: detail.into(),
    }
}

/// Maps a JSON listing's objects to [`RemoteEntry`] rows.
pub fn collect_entries(
    items: &[Value],
    folder: impl Fn(&Value) -> bool,
    path: &str,
) -> Vec<RemoteEntry> {
    items
        .iter()
        .filter_map(|item| {
            let id = item.get("id")?.as_str()?.to_string();
            let name = item.get("name")?.as_str()?.to_string();
            Some(RemoteEntry {
                id,
                name,
                path: path.to_string(),
                is_folder: folder(item),
            })
        })
        .collect()
}

/// FR-77: save locally first, then upload, as two separate steps.
///
/// A local save failure returns before the upload is called, so the network
/// is never touched when the document could not be written. A failed upload
/// returns its own error; the local file remains saved and the caller's dirty
/// state is not cleared by this function.
pub fn save_local_then_upload<L, U>(local: L, upload: U) -> Result<RemoteEntry, CoreError>
where
    L: FnOnce() -> Result<PathBuf, CoreError>,
    U: FnOnce(&Path) -> Result<RemoteEntry, CoreError>,
{
    let path = local()?;
    upload(&path)
}

fn parse_token_body(body: &[u8]) -> Option<TokenPair> {
    let text = std::str::from_utf8(body).ok()?.trim();
    if text.starts_with('{') {
        let value = json::parse(text)?;
        let access = value.get("access_token")?.as_str()?.to_string();
        let refresh = value
            .get("refresh_token")
            .and_then(Value::as_str)
            .map(RefreshToken::new);
        let expires = value.get("expires_in").and_then(|field| {
            field
                .as_u64()
                .or_else(|| field.as_str().and_then(|s| s.parse::<u64>().ok()))
        });
        return Some(TokenPair {
            access: AccessToken::new(access),
            refresh,
            expires_in_secs: expires,
        });
    }
    let mut access: Option<String> = None;
    let mut refresh: Option<RefreshToken> = None;
    let mut expires: Option<u64> = None;
    for pair in text.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        let value = percent_decode(value);
        match key {
            "access_token" => access = Some(value),
            "refresh_token" => refresh = Some(RefreshToken::new(value)),
            "expires_in" => expires = value.parse::<u64>().ok(),
            _ => {}
        }
    }
    Some(TokenPair {
        access: AccessToken::new(access?),
        refresh,
        expires_in_secs: expires,
    })
}

/// Reverses the form encoding used for token material in the OS keychain.
pub fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'+' => {
                out.push(b' ');
                at += 1;
            }
            b'%' if at + 2 < bytes.len() => {
                match (hex_value(bytes[at + 1]), hex_value(bytes[at + 2])) {
                    (Some(high), Some(low)) => {
                        out.push((high << 4) | low);
                        at += 3;
                    }
                    _ => {
                        out.push(bytes[at]);
                        at += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keychain::MemoryTokenStore;
    use crate::pkce::PkcePair;
    use std::cell::RefCell;

    struct FakeTransport {
        status: u16,
        body: Vec<u8>,
        requests: RefCell<Vec<(String, String, Vec<u8>)>>,
    }

    impl FakeTransport {
        fn new(status: u16, body: &str) -> Self {
            Self {
                status,
                body: body.as_bytes().to_vec(),
                requests: RefCell::new(Vec::new()),
            }
        }
    }

    impl HttpTransport for FakeTransport {
        fn request(
            &self,
            method: &str,
            url: &str,
            _headers: &[(&str, &str)],
            body: Option<&[u8]>,
        ) -> Result<HttpResponse, NetRefusal> {
            self.requests
                .borrow_mut()
                .push((method.to_string(), url.to_string(), body.unwrap_or(&[]).to_vec()));
            Ok(HttpResponse {
                status: self.status,
                body: self.body.clone(),
            })
        }
    }

    fn pair() -> PkcePair {
        PkcePair::from_entropy(&[3u8; 32]).expect("pkce")
    }

    #[test]
    fn the_authorization_url_carries_the_challenge_and_not_the_verifier() {
        let pkce = pair();
        let url = authorize_url(
            "https://example.test/auth",
            "client 1",
            "libellus://callback",
            &["files.read", "files.write"],
            "state-9",
            &pkce.challenge,
        );
        assert!(url.starts_with("https://example.test/auth?response_type=code"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains(&pkce.challenge));
        assert!(!url.contains(&pkce.verifier), "verifier must stay local: {url}");
        assert!(url.contains("client_id=client%201"));
        assert!(url.contains("scope=files.read%20files.write"));
    }

    #[test]
    fn a_json_token_response_becomes_a_token_pair() {
        let transport = FakeTransport::new(
            200,
            r#"{"access_token":"at-1","refresh_token":"rt-1","expires_in":3600}"#,
        );
        let tokens = exchange_code(
            &transport,
            ProviderKind::GoogleDrive,
            "https://example.test/token",
            "client",
            "libellus://callback",
            "code-1",
            "verifier-1",
        )
        .expect("tokens");
        assert_eq!(tokens.access.expose(), "at-1");
        assert_eq!(tokens.refresh.as_ref().map(RefreshToken::expose), Some("rt-1"));
        assert_eq!(tokens.expires_in_secs, Some(3600));
        let requests = transport.requests.borrow();
        assert_eq!(requests[0].0, "POST");
        let body = String::from_utf8_lossy(&requests[0].2);
        assert!(body.contains("code_verifier=verifier-1"), "{body}");
    }

    #[test]
    fn a_form_token_response_is_parsed_too() {
        let transport = FakeTransport::new(
            200,
            "access_token=at%2B2&refresh_token=rt%2B2&expires_in=1200",
        );
        let tokens = exchange_code(
            &transport,
            ProviderKind::Box,
            "https://example.test/token",
            "client",
            "libellus://callback",
            "code",
            "verifier",
        )
        .expect("tokens");
        assert_eq!(tokens.access.expose(), "at+2");
        assert_eq!(tokens.expires_in_secs, Some(1200));
    }

    #[test]
    fn a_failed_local_save_never_reaches_the_upload() {
        let upload_called = RefCell::new(false);
        let result = save_local_then_upload(
            || {
                Err(CoreError::new(ErrorCode::ReadOnly)
                    .with_message("the local file could not be written"))
            },
            |_| {
                *upload_called.borrow_mut() = true;
                Ok(RemoteEntry {
                    id: "x".to_string(),
                    name: "x".to_string(),
                    path: String::new(),
                    is_folder: false,
                })
            },
        );
        assert!(result.is_err());
        assert!(!*upload_called.borrow(), "upload must not run after a failed local save");
    }

    #[test]
    fn the_local_save_runs_before_the_upload_and_a_failed_upload_leaves_it_saved() {
        let order = RefCell::new(Vec::new());
        let result = save_local_then_upload(
            || {
                order.borrow_mut().push("local");
                Ok(PathBuf::from("saved.pdf"))
            },
            |path| {
                order.borrow_mut().push(if path == Path::new("saved.pdf") { "upload" } else { "wrong-path" });
                Err(CoreError::new(ErrorCode::Io).with_message("network failed"))
            },
        );
        assert!(result.is_err());
        assert_eq!(&*order.borrow(), &["local", "upload"]);
    }

    #[test]
    fn the_unwired_transport_refuses_by_name_without_network() {
        let transport = UnwiredTransport;
        let refusal = transport
            .request("GET", "https://example.test", &[], None)
            .expect_err("refused");
        assert_eq!(refusal.code(), "net_transport_not_wired");
    }

    #[test]
    fn a_listing_maps_objects_with_id_and_name() {
        let body = r#"{"files":[{"id":"f1","name":"A.pdf"},{"id":"d1","name":"Folder","folder":true}]}"#;
        let value = json::parse(body).expect("json");
        let items = value.get("files").and_then(Value::as_array).expect("files");
        let entries = collect_entries(items, |item| item.get("folder").and_then(Value::as_bool).unwrap_or(false), "root");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].id, "f1");
        assert!(!entries[0].is_folder);
        assert!(entries[1].is_folder);
    }

    #[test]
    fn tokens_are_stored_under_provider_and_account() {
        let store = MemoryTokenStore::new();
        let tokens = TokenPair {
            access: AccessToken::new("secret"),
            refresh: None,
            expires_in_secs: None,
        };
        store_tokens(&store, ProviderKind::Dropbox, "user@example.test", &tokens).expect("stored");
        let loaded = access_token(&store, ProviderKind::Dropbox, "user@example.test").expect("loaded");
        assert_eq!(loaded.expose(), "secret");
    }
}

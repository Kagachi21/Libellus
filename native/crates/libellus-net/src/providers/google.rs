//! Google Drive connector (FR-73).
//!
//! Client-side OAuth 2.0 with PKCE (S256): [`authorize`] builds the URL a
//! browser opens with the challenge, and `complete_authorization` redeems the
//! code with the verifier and hands the resulting tokens straight to the
//! keychain store. Token material never passes through a serialiser — this
//! crate has no `serde`.
//!
//! [`authorize`]: crate::provider::CloudProvider::authorize

use crate::json::Value;
use crate::keychain::TokenStore;
use crate::pkce::percent_encode;
use crate::provider::{
    access_token, api_bytes, api_json, collect_entries, response_invalid, CloudProvider,
    HttpTransport, NetRefusal, ProviderKind, RemoteEntry,
};

pub const AUTHORIZE_ENDPOINT: &str = "https://accounts.google.com/o/oauth2/v2/auth";
pub const TOKEN_ENDPOINT: &str = "https://oauth2.googleapis.com/token";
pub const API_BASE: &str = "https://www.googleapis.com/drive/v3";
pub const SCOPES: &[&str] = &["https://www.googleapis.com/auth/drive"];

#[derive(Debug, Clone, Copy, Default)]
pub struct GoogleDriveProvider;

impl CloudProvider for GoogleDriveProvider {
    fn kind(&self) -> ProviderKind {
        ProviderKind::GoogleDrive
    }

    fn authorize_endpoint(&self) -> String {
        AUTHORIZE_ENDPOINT.to_string()
    }

    fn token_endpoint(&self) -> String {
        TOKEN_ENDPOINT.to_string()
    }

    fn api_base(&self) -> &'static str {
        API_BASE
    }

    fn scopes(&self) -> &'static [&'static str] {
        SCOPES
    }

    fn browse(
        &self,
        transport: &dyn HttpTransport,
        store: &dyn TokenStore,
        account: &str,
        folder: &str,
    ) -> Result<Vec<RemoteEntry>, NetRefusal> {
        let access = access_token(store, self.kind(), account)?;
        let query = percent_encode(&format!("'{}' in parents and trashed = false", folder));
        let url = format!("{API_BASE}/files?q={query}&fields=files(id,name,mimeType)");
        let value = api_json(transport, self.kind(), &access, "GET", &url, None, None)?;
        let items = value
            .get("files")
            .and_then(Value::as_array)
            .ok_or_else(|| response_invalid(self.kind(), "listing has no files array"))?;
        Ok(collect_entries(
            items,
            |item| {
                item.get("mimeType").and_then(Value::as_str)
                    == Some("application/vnd.google-apps.folder")
            },
            folder,
        ))
    }

    fn open(
        &self,
        transport: &dyn HttpTransport,
        store: &dyn TokenStore,
        account: &str,
        id: &str,
    ) -> Result<Vec<u8>, NetRefusal> {
        let access = access_token(store, self.kind(), account)?;
        let url = format!("{API_BASE}/files/{id}?alt=media");
        api_bytes(transport, self.kind(), &access, "GET", &url, None, None)
    }

    fn save_back(
        &self,
        transport: &dyn HttpTransport,
        store: &dyn TokenStore,
        account: &str,
        id: &str,
        bytes: &[u8],
    ) -> Result<RemoteEntry, NetRefusal> {
        let access = access_token(store, self.kind(), account)?;
        let url = format!("{API_BASE}/files/{id}?uploadType=media");
        let value = api_json(
            transport,
            self.kind(),
            &access,
            "PATCH",
            &url,
            Some(bytes),
            Some("application/pdf"),
        )?;
        Ok(RemoteEntry {
            id: value
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or(id)
                .to_string(),
            name: value
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(id)
                .to_string(),
            path: String::new(),
            is_folder: false,
        })
    }
}

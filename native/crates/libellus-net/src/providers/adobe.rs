//! Adobe Document Cloud connector (FR-113): same shape as FR-73, with Adobe's
//! terms named on the settings surface.
//!
//! [`crate::settings::ADOBE_TERMS_PREREQUISITE`] states that Adobe's terms
//! govern the account that signs in. Token material follows the same rule as
//! every other provider: straight to the keychain store, never to a
//! serialiser.
//!
//! `[VERIFY]` The service paths under `cloud.adobe.io` are the documented
//! shape and have not been exercised against a live account.

use crate::json::Value;
use crate::keychain::TokenStore;
use crate::provider::{
    access_token, api_bytes, api_json, collect_entries, response_invalid, CloudProvider,
    HttpTransport, NetRefusal, ProviderKind, RemoteEntry,
};
use crate::settings::ADOBE_TERMS_PREREQUISITE;

pub const AUTHORIZE_ENDPOINT: &str = "https://ims-na1.adobelogin.com/ims/authorize/v2";
pub const TOKEN_ENDPOINT: &str = "https://ims-na1.adobelogin.com/ims/token/v3";
pub const API_BASE: &str = "https://cloud.adobe.io/api/rest/v1";
pub const SCOPES: &[&str] = &["openid", "pdf_services"];

#[derive(Debug, Clone, Copy, Default)]
pub struct AdobeDocumentCloudProvider;

impl CloudProvider for AdobeDocumentCloudProvider {
    fn kind(&self) -> ProviderKind {
        ProviderKind::AdobeDocumentCloud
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

    fn prerequisites(&self) -> &'static [&'static str] {
        &[ADOBE_TERMS_PREREQUISITE]
    }

    fn browse(
        &self,
        transport: &dyn HttpTransport,
        store: &dyn TokenStore,
        account: &str,
        folder: &str,
    ) -> Result<Vec<RemoteEntry>, NetRefusal> {
        let access = access_token(store, self.kind(), account)?;
        let url = format!("{API_BASE}/assets?folder={folder}");
        let value = api_json(transport, self.kind(), &access, "GET", &url, None, None)?;
        let items = value
            .get("assets")
            .and_then(Value::as_array)
            .ok_or_else(|| response_invalid(self.kind(), "listing has no assets array"))?;
        Ok(collect_entries(
            items,
            |item| item.get("type").and_then(Value::as_str) == Some("folder"),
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
        let url = format!("{API_BASE}/assets/{id}/content");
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
        let url = format!("{API_BASE}/assets/{id}/content");
        let value = api_json(
            transport,
            self.kind(),
            &access,
            "PUT",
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

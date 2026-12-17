//! OneDrive connector (FR-74), same shape and same token rule as FR-73.

use crate::json::Value;
use crate::keychain::TokenStore;
use crate::provider::{
    access_token, api_bytes, api_json, collect_entries, response_invalid, CloudProvider,
    HttpTransport, NetRefusal, ProviderKind, RemoteEntry,
};

pub const AUTHORIZE_ENDPOINT: &str = "https://login.microsoftonline.com/common/oauth2/v2.0/authorize";
pub const TOKEN_ENDPOINT: &str = "https://login.microsoftonline.com/common/oauth2/v2.0/token";
pub const API_BASE: &str = "https://graph.microsoft.com/v1.0";
pub const SCOPES: &[&str] = &["Files.ReadWrite", "offline_access"];

#[derive(Debug, Clone, Copy, Default)]
pub struct OneDriveProvider;

impl CloudProvider for OneDriveProvider {
    fn kind(&self) -> ProviderKind {
        ProviderKind::OneDrive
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
        let url = format!("{API_BASE}/me/drive/items/{folder}/children");
        let value = api_json(transport, self.kind(), &access, "GET", &url, None, None)?;
        let items = value
            .get("value")
            .and_then(Value::as_array)
            .ok_or_else(|| response_invalid(self.kind(), "listing has no value array"))?;
        Ok(collect_entries(
            items,
            |item| item.get("folder").is_some(),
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
        let url = format!("{API_BASE}/me/drive/items/{id}/content");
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
        let url = format!("{API_BASE}/me/drive/items/{id}/content");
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

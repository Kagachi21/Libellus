//! Box connector (FR-76), same shape and same token rule as FR-73.

use crate::json::Value;
use crate::keychain::TokenStore;
use crate::provider::{
    access_token, api_bytes, api_json, collect_entries, response_invalid, CloudProvider,
    HttpTransport, NetRefusal, ProviderKind, RemoteEntry,
};

pub const AUTHORIZE_ENDPOINT: &str = "https://account.box.com/api/oauth2/authorize";
pub const TOKEN_ENDPOINT: &str = "https://api.box.com/oauth2/token";
pub const API_BASE: &str = "https://api.box.com/2.0";
pub const SCOPES: &[&str] = &[];

#[derive(Debug, Clone, Copy, Default)]
pub struct BoxProvider;

impl CloudProvider for BoxProvider {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Box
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
        let url = format!("{API_BASE}/folders/{folder}/items?fields=id,name,type");
        let value = api_json(transport, self.kind(), &access, "GET", &url, None, None)?;
        let items = value
            .get("entries")
            .and_then(Value::as_array)
            .ok_or_else(|| response_invalid(self.kind(), "listing has no entries array"))?;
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
        let url = format!("{API_BASE}/files/{id}/content");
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
        let url = format!("{API_BASE}/files/{id}/content");
        let value = api_json(
            transport,
            self.kind(),
            &access,
            "POST",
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

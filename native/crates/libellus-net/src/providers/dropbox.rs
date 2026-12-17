//! Dropbox connector (FR-75), same shape and same token rule as FR-73.

use crate::json::Value;
use crate::keychain::TokenStore;
use crate::provider::{
    access_token, api_bytes, api_json, collect_entries, response_invalid, CloudProvider,
    HttpTransport, NetRefusal, ProviderKind, RemoteEntry,
};

pub const AUTHORIZE_ENDPOINT: &str = "https://www.dropbox.com/oauth2/authorize";
pub const TOKEN_ENDPOINT: &str = "https://api.dropboxapi.com/oauth2/token";
pub const API_BASE: &str = "https://api.dropboxapi.com/2";
pub const SCOPES: &[&str] = &["files.content.read", "files.content.write"];

#[derive(Debug, Clone, Copy, Default)]
pub struct DropboxProvider;

impl CloudProvider for DropboxProvider {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Dropbox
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
        let url = format!("{API_BASE}/files/list_folder");
        let body = format!("{{\"path\":{}}}", json_string(folder));
        let value = api_json(
            transport,
            self.kind(),
            &access,
            "POST",
            &url,
            Some(body.as_bytes()),
            Some("application/json"),
        )?;
        let items = value
            .get("entries")
            .and_then(Value::as_array)
            .ok_or_else(|| response_invalid(self.kind(), "listing has no entries array"))?;
        Ok(collect_entries(
            items,
            |item| item.get(".tag").and_then(Value::as_str) == Some("folder"),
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
        let url = format!("{API_BASE}/files/download");
        let body = format!("{{\"path\":{}}}", json_string(id));
        api_bytes(
            transport,
            self.kind(),
            &access,
            "POST",
            &url,
            Some(body.as_bytes()),
            Some("application/json"),
        )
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
        let url = format!("{API_BASE}/files/upload");
        let value = api_json(
            transport,
            self.kind(),
            &access,
            "POST",
            &url,
            Some(bytes),
            Some("application/octet-stream"),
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

/// Quotes a JSON string value for a request body.
fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

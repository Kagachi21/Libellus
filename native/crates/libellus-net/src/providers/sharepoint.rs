//! SharePoint connector (FR-112): Microsoft Graph, tenant consent, same token
//! rule as FR-73.
//!
//! The tenant is part of both OAuth endpoints, which is why the provider
//! carries it. A settings screen shows
//! [`crate::settings::TENANT_CONSENT_PREREQUISITE`] before the first sign-in:
//! tenant-wide consent is an administrator step, and discovering it only when
//! the first request fails would be too late.
//!
//! `[VERIFY]` The Graph paths below (`/sites/root/drive/...`) are the
//! documented shapes but have not been exercised against a live tenant.

use crate::json::Value;
use crate::keychain::TokenStore;
use crate::provider::{
    access_token, api_bytes, api_json, collect_entries, response_invalid, CloudProvider,
    HttpTransport, NetRefusal, ProviderKind, RemoteEntry,
};
use crate::settings::TENANT_CONSENT_PREREQUISITE;

pub const TOKEN_HOST: &str = "https://login.microsoftonline.com";
pub const API_BASE: &str = "https://graph.microsoft.com/v1.0";
pub const SCOPES: &[&str] = &["Sites.ReadWrite.All", "Files.ReadWrite.All", "offline_access"];

/// The SharePoint connector for one tenant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharePointProvider {
    pub tenant: String,
}

impl SharePointProvider {
    pub fn new(tenant: impl Into<String>) -> Self {
        Self {
            tenant: tenant.into(),
        }
    }

    /// The tenant segment used in URLs; `common` when none was configured.
    fn tenant_segment(&self) -> &str {
        let trimmed = self.tenant.trim();
        if trimmed.is_empty() {
            "common"
        } else {
            trimmed
        }
    }
}

impl Default for SharePointProvider {
    fn default() -> Self {
        Self::new(String::new())
    }
}

impl CloudProvider for SharePointProvider {
    fn kind(&self) -> ProviderKind {
        ProviderKind::SharePoint
    }

    fn authorize_endpoint(&self) -> String {
        format!(
            "{TOKEN_HOST}/{}/oauth2/v2.0/authorize",
            self.tenant_segment()
        )
    }

    fn token_endpoint(&self) -> String {
        format!("{TOKEN_HOST}/{}/oauth2/v2.0/token", self.tenant_segment())
    }

    fn api_base(&self) -> &'static str {
        API_BASE
    }

    fn scopes(&self) -> &'static [&'static str] {
        SCOPES
    }

    fn prerequisites(&self) -> &'static [&'static str] {
        &[TENANT_CONSENT_PREREQUISITE]
    }

    fn browse(
        &self,
        transport: &dyn HttpTransport,
        store: &dyn TokenStore,
        account: &str,
        folder: &str,
    ) -> Result<Vec<RemoteEntry>, NetRefusal> {
        let access = access_token(store, self.kind(), account)?;
        let url = if folder.trim().is_empty() || folder == "root" {
            format!("{API_BASE}/sites/root/drive/root/children")
        } else {
            format!("{API_BASE}/sites/root/drive/items/{folder}/children")
        };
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
        let url = format!("{API_BASE}/sites/root/drive/items/{id}/content");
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
        let url = format!("{API_BASE}/sites/root/drive/items/{id}/content");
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

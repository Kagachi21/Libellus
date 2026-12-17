//! The settings surface for connectors: no token field, prerequisites named.
//!
//! A connector's setting is a client id, an optional tenant and an enabled
//! flag. Token material is not part of this shape and cannot become part of it
//! by accident: [`ProviderSetting`] has no token field and this crate has no
//! `serde`. FR-112 requires the settings surface to name SharePoint's
//! tenant-consent step as a prerequisite rather than failing at first use, and
//! FR-113 requires it to state that Adobe's terms govern the account. Both
//! sentences live here once and are read by any settings screen.

use super::provider::{NetRefusal, ProviderKind};

/// FR-112: the prerequisite a SharePoint connector shows before first use.
pub const TENANT_CONSENT_PREREQUISITE: &str = "SharePoint requires a tenant administrator to grant tenant-wide consent to this application before the first sign-in. The tenant is named in this connector's settings.";

/// FR-113: what governs an Adobe Document Cloud account.
pub const ADOBE_TERMS_PREREQUISITE: &str = "Adobe Document Cloud is governed by Adobe's terms for the account that signs in. Libellus does not alter those terms and does not act for Adobe.";

/// The prerequisite sentence for a provider key, if it has one.
pub fn prerequisite_for(provider: &str) -> Option<&'static str> {
    match provider {
        "sharepoint" => Some(TENANT_CONSENT_PREREQUISITE),
        "adobe_document_cloud" | "adobe" => Some(ADOBE_TERMS_PREREQUISITE),
        _ => None,
    }
}

/// One connector's settings. Deliberately has no token field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderSetting {
    pub provider: ProviderKind,
    pub client_id: String,
    /// The tenant for a tenant-scoped provider such as SharePoint.
    pub tenant: Option<String>,
    pub enabled: bool,
}

impl ProviderSetting {
    pub fn new(provider: ProviderKind) -> Self {
        Self {
            provider,
            client_id: String::new(),
            tenant: None,
            enabled: false,
        }
    }

    /// The client id, or a refusal naming the setting key that is empty.
    pub fn client_id(&self) -> Result<&str, NetRefusal> {
        let trimmed = self.client_id.trim();
        if trimmed.is_empty() {
            Err(NetRefusal::NotConfigured {
                provider: self.provider.as_str(),
                setting: self.provider.client_id_setting(),
            })
        } else {
            Ok(trimmed)
        }
    }

    /// The prerequisite sentence a settings screen shows, if any.
    pub fn prerequisite(&self) -> Option<&'static str> {
        prerequisite_for(self.provider.as_str())
    }

    /// True when the connector has everything it needs to begin authorization,
    /// including a tenant for SharePoint.
    pub fn ready_to_connect(&self) -> bool {
        if self.client_id().is_err() {
            return false;
        }
        if self.provider == ProviderKind::SharePoint {
            return self
                .tenant
                .as_deref()
                .map(|tenant| !tenant.trim().is_empty())
                .unwrap_or(false);
        }
        true
    }
}

/// Every connector's settings, in the order the settings screen lists them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProviderSettings {
    pub entries: Vec<ProviderSetting>,
}

impl ProviderSettings {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, provider: ProviderKind) -> Option<&ProviderSetting> {
        self.entries.iter().find(|entry| entry.provider == provider)
    }

    pub fn get_mut(&mut self, provider: ProviderKind) -> Option<&mut ProviderSetting> {
        self.entries.iter_mut().find(|entry| entry.provider == provider)
    }

    pub fn set(&mut self, setting: ProviderSetting) {
        match self.get_mut(setting.provider) {
            Some(existing) => *existing = setting,
            None => self.entries.push(setting),
        }
    }

    /// Each entry paired with the prerequisite sentence to show, if any.
    pub fn listed(&self) -> Vec<(&ProviderSetting, Option<&'static str>)> {
        self.entries
            .iter()
            .map(|entry| (entry, entry.prerequisite()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sharepoint_names_tenant_consent_and_adobe_names_its_terms() {
        let sharepoint = ProviderSetting {
            provider: ProviderKind::SharePoint,
            client_id: "sp-client".to_string(),
            tenant: Some("contoso.onmicrosoft.com".to_string()),
            enabled: true,
        };
        let prerequisite = sharepoint.prerequisite().expect("prerequisite");
        assert!(prerequisite.contains("tenant administrator"));
        assert!(prerequisite.contains("consent"));

        let adobe = ProviderSetting::new(ProviderKind::AdobeDocumentCloud);
        let prerequisite = adobe.prerequisite().expect("prerequisite");
        assert!(prerequisite.contains("Adobe's terms"));
    }

    #[test]
    fn a_connector_without_a_client_id_is_not_configured_and_names_the_setting() {
        let setting = ProviderSetting::new(ProviderKind::GoogleDrive);
        let refusal = setting.client_id().expect_err("not configured");
        assert_eq!(refusal.code(), "not_configured");
        assert!(refusal.message().contains("cloud.google_drive.clientId"));
        assert!(!setting.ready_to_connect());
    }

    #[test]
    fn sharepoint_needs_a_tenant_as_well_as_a_client_id() {
        let mut setting = ProviderSetting::new(ProviderKind::SharePoint);
        setting.client_id = "sp-client".to_string();
        assert!(!setting.ready_to_connect());
        setting.tenant = Some("contoso.onmicrosoft.com".to_string());
        assert!(setting.ready_to_connect());
    }

    #[test]
    fn a_setting_has_no_token_field() {
        let setting = ProviderSetting::new(ProviderKind::Box);
        let printed = format!("{setting:?}");
        assert!(!printed.contains("token"), "{printed}");
    }
}

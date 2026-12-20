//! The shell's cloud sign-in and sync flow, built on `libellus-net`'s one
//! transport and one keychain seam.
//!
//! This module owns no HTTP client and no token field. The default build links
//! `UnwiredTransport` and `KeychainNotWired`, so every network action refuses
//! with the seam's name before any URL is contacted. Building the app with
//! `--features cloud` links the opt-in `os-client` / `os-keychain` backends
//! (system curl and the OS credential store), with no new Cargo dependency.
//!
//! Authorization is the OAuth 2.0 code flow with PKCE S256. The app has no
//! local redirect listener: it shows the URL, the user approves in a browser,
//! and pastes back the code and the `state` from the provider's redirect. Both
//! are checked before the code is redeemed, and the verifier never leaves the
//! process. Tokens go from the exchange straight into the keychain.

use std::fmt;

use libellus_net::keychain::{KeychainNotWired, MemoryTokenStore, TokenStore};
use libellus_net::pkce::{base64url, PkcePair};
use libellus_net::provider::{CloudProvider, HttpTransport, NetRefusal, ProviderKind};
use libellus_net::providers::SharePointProvider;
#[cfg(feature = "cloud")]
use libellus_net::CurlTransport;
use libellus_net::UnwiredTransport;

use crate::state::prefs::CloudConnectorSetting;
use crate::state::AppState;

/// The one honest statement about the shell's cloud flow.
pub const CLOUD_UI_LIMITATION: &str = "Sign-in uses OAuth 2.0 with PKCE S256. The app does not run a local redirect listener: approve in your browser, then paste the code and state from the redirect back into the dialog. The PKCE verifier stays in memory and token material goes straight to the keychain seam; no token is written to settings.json. The default build links no transport and no OS keychain, so every network action refuses with the missing seam's name. `--features cloud` links system curl and the OS credential store; those utilities are not bundled. Network calls run on the UI thread while the dialog is open, and this build has no automatic token refresh, no real-time collaboration and no event queue.";

/// The two network seams, held once for the lifetime of the window.
pub struct CloudRuntime {
    pub transport: Box<dyn HttpTransport>,
    pub store: Box<dyn TokenStore>,
}

impl fmt::Debug for CloudRuntime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Trait objects here are deliberately not `Debug`; the names of the
        // linked seams are the useful diagnostic and come from the crate that
        // owns them.
        f.debug_struct("CloudRuntime")
            .field("transport", &libellus_net::transport_api())
            .field("keychain", &libellus_net::os_keychain_api())
            .finish()
    }
}

impl Default for CloudRuntime {
    fn default() -> Self {
        #[cfg(feature = "cloud")]
        {
            Self {
                transport: Box::new(CurlTransport),
                store: Box::new(libellus_net::OsKeychain),
            }
        }
        #[cfg(not(feature = "cloud"))]
        {
            Self {
                transport: Box::new(UnwiredTransport),
                store: Box::new(KeychainNotWired::new(libellus_net::os_keychain_api())),
            }
        }
    }
}

impl CloudRuntime {
    /// Injects both seams, for tests that need a fake transport or store.
    pub fn with(transport: Box<dyn HttpTransport>, store: Box<dyn TokenStore>) -> Self {
        Self { transport, store }
    }

    /// An in-memory store for tests that only exercise the form's validation.
    pub fn test_runtime() -> Self {
        Self {
            transport: Box::new(UnwiredTransport),
            store: Box::new(MemoryTokenStore::new()),
        }
    }
}

/// One authorization attempt. The verifier lives here, never in the form.
#[derive(Debug, Clone)]
pub struct CloudAuth {
    pub provider: ProviderKind,
    pub account: String,
    pub client_id: String,
    pub redirect_uri: String,
    pub state: String,
    pub pkce: PkcePair,
}

pub(crate) fn parse_provider(key: &str) -> Result<ProviderKind, String> {
    ProviderKind::ALL
        .iter()
        .copied()
        .find(|kind| kind.as_str() == key.trim())
        .ok_or_else(|| format!("{} is not a connector in this build.", key.trim()))
}

fn provider_for_setting(setting: &CloudConnectorSetting) -> Result<Box<dyn CloudProvider>, String> {
    let kind = parse_provider(&setting.provider)?;
    if kind == ProviderKind::SharePoint {
        Ok(Box::new(SharePointProvider::new(
            setting.tenant.clone().unwrap_or_default(),
        )))
    } else {
        Ok(libellus_net::providers::provider_for(kind))
    }
}

impl AppState {
    /// The saved connector setting, or a blank one for a first sign-in.
    pub fn cloud_setting(&self, kind: ProviderKind) -> CloudConnectorSetting {
        self.prefs
            .cloud_connectors
            .iter()
            .find(|entry| entry.provider == kind.as_str())
            .cloned()
            .unwrap_or_else(|| CloudConnectorSetting {
                provider: kind.as_str().to_string(),
                client_id: String::new(),
                tenant: None,
                redirect_uri: "libellus://callback".to_string(),
                enabled: false,
            })
    }

    /// Copies the dialog's connector fields into the form and preferences.
    pub fn select_cloud_provider(&mut self, kind: ProviderKind) {
        let setting = self.cloud_setting(kind);
        self.ui.cloud.provider = kind.as_str().to_string();
        self.ui.cloud.client_id = setting.client_id;
        self.ui.cloud.redirect_uri = setting.redirect_uri;
        self.ui.cloud.tenant = setting.tenant.unwrap_or_default();
        self.ui.cloud.authorize_url.clear();
        if self.ui.cloud.account.trim().is_empty() {
            self.ui.cloud.account = self.prefs.cloud_account.clone().unwrap_or_default();
        }
    }

    /// Saves the connector fields and builds the authorization URL.
    ///
    /// Nothing is sent: the URL is shown for the user to approve in a browser.
    /// The two seams are checked first, so a default build never produces a
    /// URL it cannot redeem.
    pub fn begin_cloud_sign_in(&mut self) -> Result<(), String> {
        let kind = parse_provider(&self.ui.cloud.provider)?;
        if libellus_net::transport_api() == "none" {
            return Err(format!(
                "Sign-in needs an HTTP transport; this build links {}.",
                libellus_net::transport_api()
            ));
        }
        if libellus_net::os_keychain_api() == "none" {
            return Err(format!(
                "Sign-in needs an OS keychain; this build links {}.",
                libellus_net::os_keychain_api()
            ));
        }
        let client_id = self.ui.cloud.client_id.trim().to_string();
        let redirect_uri = self.ui.cloud.redirect_uri.trim().to_string();
        let account = self.ui.cloud.account.trim().to_string();
        if client_id.is_empty() {
            return Err(format!(
                "Set the client id under {} before signing in.",
                kind.client_id_setting()
            ));
        }
        if redirect_uri.is_empty() {
            return Err("Set the redirect URI registered with the provider.".to_string());
        }
        if account.is_empty() {
            return Err("Name the account this token belongs to.".to_string());
        }
        let tenant = {
            let text = self.ui.cloud.tenant.trim();
            if text.is_empty() {
                None
            } else {
                Some(text.to_string())
            }
        };
        let setting = CloudConnectorSetting {
            provider: kind.as_str().to_string(),
            client_id: client_id.clone(),
            tenant,
            redirect_uri: redirect_uri.clone(),
            enabled: true,
        };
        let net_setting = libellus_net::ProviderSetting {
            provider: kind,
            client_id: setting.client_id.clone(),
            tenant: setting.tenant.clone(),
            enabled: setting.enabled,
        };
        if !net_setting.ready_to_connect() {
            return Err(format!(
                "{} is not ready to connect; check its client id and tenant.",
                kind.display_name()
            ));
        }
        self.prefs.cloud_account = Some(account.clone());
        match self
            .prefs
            .cloud_connectors
            .iter_mut()
            .find(|entry| entry.provider == kind.as_str())
        {
            Some(existing) => *existing = setting,
            None => self.prefs.cloud_connectors.push(setting),
        }

        let mut verifier_entropy = [0u8; 32];
        let mut state_entropy = [0u8; 32];
        getrandom::getrandom(&mut verifier_entropy)
            .map_err(|error| format!("Could not create a PKCE verifier: {error}"))?;
        getrandom::getrandom(&mut state_entropy)
            .map_err(|error| format!("Could not create an authorization state: {error}"))?;
        let pkce = PkcePair::from_entropy(&verifier_entropy)
            .ok_or_else(|| "The PKCE verifier could not be derived.".to_string())?;
        let state = base64url(&state_entropy);
        let current = self.cloud_setting(kind);
        let url = provider_for_setting(&current)?.authorize(&client_id, &redirect_uri, &state, &pkce);
        self.pending_cloud_auth = Some(CloudAuth {
            provider: kind,
            account,
            client_id,
            redirect_uri,
            state,
            pkce,
        });
        self.ui.cloud.authorize_url = url;
        self.ui.cloud.code.clear();
        self.ui.cloud.state.clear();
        Ok(())
    }

    /// Redeems the pasted code and stores the tokens in the keychain.
    pub fn complete_cloud_sign_in(&mut self) -> Result<(), String> {
        let auth = self
            .pending_cloud_auth
            .clone()
            .ok_or_else(|| "Start sign-in first so a PKCE verifier exists.".to_string())?;
        let code = self.ui.cloud.code.trim();
        if code.is_empty() {
            return Err("Paste the code from the provider's redirect.".to_string());
        }
        let state = self.ui.cloud.state.trim();
        if state.is_empty() {
            return Err("Paste the state from the provider's redirect.".to_string());
        }
        if state != auth.state {
            return Err("The state does not match this sign-in attempt. Start again.".to_string());
        }
        let setting = self.cloud_setting(auth.provider);
        let provider = provider_for_setting(&setting)?;
        provider
            .complete_authorization(
                self.cloud_runtime.transport.as_ref(),
                self.cloud_runtime.store.as_ref(),
                &auth.account,
                &auth.client_id,
                &auth.redirect_uri,
                code,
                &auth.pkce,
            )
            .map_err(|error: NetRefusal| error.message().to_string())?;
        self.pending_cloud_auth = None;
        self.ui.cloud.account = auth.account;
        self.ui.cloud.authorize_url.clear();
        self.ui.cloud.code.clear();
        self.ui.cloud.state.clear();
        Ok(())
    }

    /// Lists the remote files in the connector's root folder.
    pub fn cloud_browse(&mut self) -> Result<(), String> {
        let account = self.ui.cloud.account.trim();
        if account.is_empty() {
            return Err("Name the account to browse.".to_string());
        }
        let kind = parse_provider(&self.ui.cloud.provider)?;
        let setting = self.cloud_setting(kind);
        let provider = provider_for_setting(&setting)?;
        let entries = provider
            .browse(
                self.cloud_runtime.transport.as_ref(),
                self.cloud_runtime.store.as_ref(),
                account,
                "",
            )
            .map_err(|error: NetRefusal| error.message().to_string())?;
        self.ui.cloud.entries = entries;
        Ok(())
    }

    /// Downloads one remote file to a local path with the atomic writer.
    pub fn cloud_download(&mut self, index: usize, dest: &std::path::Path) -> Result<String, String> {
        let Some(entry) = self.ui.cloud.entries.get(index).cloned() else {
            return Err("Choose a file from the list first.".to_string());
        };
        if entry.is_folder {
            return Err("Folders are not downloaded; choose a file.".to_string());
        }
        let account = self.ui.cloud.account.trim();
        let kind = parse_provider(&self.ui.cloud.provider)?;
        let provider = provider_for_setting(&self.cloud_setting(kind))?;
        let bytes = provider
            .open(
                self.cloud_runtime.transport.as_ref(),
                self.cloud_runtime.store.as_ref(),
                account,
                &entry.id,
            )
            .map_err(|error: NetRefusal| error.message().to_string())?;
        let written = libellus_core::pdf::atomic::write(
            dest,
            &bytes,
            libellus_core::pdf::atomic::CollisionPolicy::KeepBoth,
        )
        .map_err(|error: libellus_core::CoreError| error.user_message())?;
        match written {
            Some(written) => Ok(format!("Downloaded {} to {}.", entry.name, written.path.display())),
            None => Err("The destination exists; the download was not written.".to_string()),
        }
    }

    /// Uploads a saved PDF over one remote file from the browse list.
    ///
    /// FR-77's local save is the user's own save: this function checks that
    /// the PDF exists before it touches the network, and hands the bytes to
    /// the one provider seam only after `save_local_then_upload` accepted the
    /// local path.
    pub fn cloud_upload(&mut self, index: usize) -> Result<String, String> {
        let path = std::path::PathBuf::from(self.ui.cloud.upload_path.trim());
        let Some(target) = self.ui.cloud.entries.get(index).cloned() else {
            return Err("Choose a remote file from the list first.".to_string());
        };
        if target.is_folder {
            return Err("Choose a remote file, not a folder.".to_string());
        }
        if path.as_os_str().is_empty() {
            return Err("Choose a saved PDF to upload.".to_string());
        }
        let account = self.ui.cloud.account.trim().to_string();
        let kind = parse_provider(&self.ui.cloud.provider)?;
        let provider = provider_for_setting(&self.cloud_setting(kind))?;
        let entry = libellus_net::save_local_then_upload(
            || -> Result<std::path::PathBuf, libellus_core::CoreError> {
                if !path.is_file() {
                    return Err(libellus_core::CoreError::new(libellus_core::ErrorCode::Io)
                        .with_message(format!("{} is not a file.", path.display())));
                }
                Ok(path.clone())
            },
            |local| {
                let bytes = std::fs::read(local).map_err(|error| {
                    libellus_core::CoreError::new(libellus_core::ErrorCode::Io).with_message(
                        format!("The PDF {} could not be read: {error}", local.display()),
                    )
                })?;
                provider
                    .save_back(
                        self.cloud_runtime.transport.as_ref(),
                        self.cloud_runtime.store.as_ref(),
                        &account,
                        &target.id,
                        &bytes,
                    )
                    .map_err(|error| error.error())
            },
        )
        .map_err(|error: libellus_core::CoreError| error.user_message())?;
        Ok(format!("Uploaded {} as {}.", path.display(), entry.name))
    }

    /// Forgets the stored token for the current provider and account.
    pub fn cloud_disconnect(&mut self) -> Result<(), String> {
        let account = self.ui.cloud.account.trim();
        let kind = parse_provider(&self.ui.cloud.provider)?;
        self.cloud_runtime
            .store
            .forget(kind.as_str(), account)
            .map_err(|error: NetRefusal| error.message().to_string())?;
        self.pending_cloud_auth = None;
        self.ui.cloud.entries.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ui::Modal;

    #[test]
    fn a_default_runtime_names_the_seams_it_cannot_use() {
        let runtime = CloudRuntime::test_runtime();
        let error = runtime
            .transport
            .request("GET", "https://example.test", &[], None)
            .err()
            .expect("refused");
        assert_eq!(error.code(), "net_transport_not_wired");
        assert!(format!("{runtime:?}").contains("transport"));
    }

    #[cfg(not(feature = "cloud"))]
    #[test]
    fn sign_in_refuses_before_a_url_is_built_when_seams_are_missing() {
        let mut state = AppState::new(crate::state::prefs::Settings::default());
        state.open_connections(None);
        assert_eq!(state.ui.modal, Some(Modal::Connections));
        state.ui.cloud.client_id = "client".to_string();
        state.ui.cloud.account = "user@example.test".to_string();
        let error = state.begin_cloud_sign_in().expect_err("no transport");
        assert!(error.contains("transport"), "{error}");
        assert!(state.ui.cloud.authorize_url.is_empty());
        assert!(state.pending_cloud_auth.is_none());
    }

    #[cfg(feature = "cloud")]
    #[test]
    fn a_linked_build_builds_a_pkce_url_without_contacting_the_provider() {
        let mut state = AppState::new(crate::state::prefs::Settings::default());
        state.open_connections(None);
        state.ui.cloud.client_id = "client".to_string();
        state.ui.cloud.account = "user@example.test".to_string();
        state.begin_cloud_sign_in().expect("authorization URL");
        let url = state.ui.cloud.authorize_url.clone();
        assert!(url.contains("code_challenge_method=S256"), "{url}");
        assert!(!url.contains(&state.pending_cloud_auth.as_ref().unwrap().pkce.verifier));
        assert!(state.prefs.cloud_account.is_some());
        assert!(state
            .prefs
            .cloud_connectors
            .iter()
            .any(|entry| entry.provider == "google_drive" && entry.client_id == "client"));
        // No request has been sent: the URL is shown for the user's browser.
    }

    #[test]
    fn a_pasted_code_needs_a_matching_state_and_a_pending_verifier() {
        let mut state = AppState::new(crate::state::prefs::Settings::default());
        let error = state.complete_cloud_sign_in().expect_err("no attempt");
        assert!(error.contains("Start sign-in first"));
        state.ui.cloud.code = "code".to_string();
        state.ui.cloud.state = "state".to_string();
        let error = state.complete_cloud_sign_in().expect_err("no attempt");
        assert!(error.contains("Start sign-in first"));
    }

    #[test]
    fn provider_keys_are_parsed_from_the_registry_not_a_second_list() {
        for kind in ProviderKind::ALL {
            assert_eq!(parse_provider(kind.as_str()).expect("known"), kind);
        }
        assert!(parse_provider("other").is_err());
    }
}

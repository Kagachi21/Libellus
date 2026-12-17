//! The six connectors, one file each.
//!
//! FR-73…FR-76 are Google Drive, OneDrive, Dropbox and Box. FR-112 and FR-113
//! add SharePoint and Adobe Document Cloud behind the same [`CloudProvider`]
//! trait; neither changes the trait.

pub mod adobe;
pub mod box_provider;
pub mod dropbox;
pub mod google;
pub mod onedrive;
pub mod sharepoint;

pub use adobe::AdobeDocumentCloudProvider;
pub use box_provider::BoxProvider;
pub use dropbox::DropboxProvider;
pub use google::GoogleDriveProvider;
pub use onedrive::OneDriveProvider;
pub use sharepoint::SharePointProvider;

use crate::provider::{CloudProvider, ProviderKind};

/// A provider value for a kind, for a host that needs one without knowing
/// which concrete type it is. SharePoint gets an empty tenant; the settings
/// surface supplies the real one through [`SharePointProvider::new`].
pub fn provider_for(kind: ProviderKind) -> Box<dyn CloudProvider> {
    match kind {
        ProviderKind::GoogleDrive => Box::new(GoogleDriveProvider),
        ProviderKind::OneDrive => Box::new(OneDriveProvider),
        ProviderKind::Dropbox => Box::new(DropboxProvider),
        ProviderKind::Box => Box::new(BoxProvider),
        ProviderKind::SharePoint => Box::new(SharePointProvider::new(String::new())),
        ProviderKind::AdobeDocumentCloud => Box::new(AdobeDocumentCloudProvider),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keychain::MemoryTokenStore;
    use crate::pkce::PkcePair;
    use crate::provider::{HttpResponse, HttpTransport, NetRefusal};
    use crate::token::{AccessToken, TokenPair};
    use std::cell::RefCell;

    struct FakeTransport {
        status: u16,
        body: Vec<u8>,
        urls: RefCell<Vec<String>>,
    }

    impl FakeTransport {
        fn new(status: u16, body: &str) -> Self {
            Self {
                status,
                body: body.as_bytes().to_vec(),
                urls: RefCell::new(Vec::new()),
            }
        }
    }

    impl HttpTransport for FakeTransport {
        fn request(
            &self,
            _method: &str,
            url: &str,
            _headers: &[(&str, &str)],
            _body: Option<&[u8]>,
        ) -> Result<HttpResponse, NetRefusal> {
            self.urls.borrow_mut().push(url.to_string());
            Ok(HttpResponse {
                status: self.status,
                body: self.body.clone(),
            })
        }
    }

    fn signed_in_store(kind: ProviderKind) -> MemoryTokenStore {
        let store = MemoryTokenStore::new();
        store
            .store(
                kind.as_str(),
                "user@example.test",
                &TokenPair {
                    access: AccessToken::new("access"),
                    refresh: None,
                    expires_in_secs: None,
                },
            )
            .expect("stored");
        store
    }

    #[test]
    fn every_provider_implements_the_trait_with_its_own_endpoints() {
        for kind in ProviderKind::ALL {
            let provider = provider_for(kind);
            assert_eq!(provider.kind(), kind);
            assert!(provider.authorize_endpoint().starts_with("https://"));
            assert!(provider.token_endpoint().starts_with("https://"));
            assert!(provider.api_base().starts_with("https://"));
        }
    }

    #[test]
    fn google_drive_authorize_url_carries_pkce_and_complete_authorization_stores_tokens() {
        let provider = GoogleDriveProvider;
        let pkce = PkcePair::from_entropy(&[9u8; 32]).expect("pkce");
        let url = provider.authorize("client-1", "libellus://callback", "state-1", &pkce);
        assert!(url.starts_with(google::AUTHORIZE_ENDPOINT));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains(&pkce.challenge));
        assert!(!url.contains(&pkce.verifier));

        let transport = FakeTransport::new(200, r#"{"access_token":"at","refresh_token":"rt"}"#);
        let store = MemoryTokenStore::new();
        provider
            .complete_authorization(
                &transport,
                &store,
                "user@example.test",
                "client-1",
                "libellus://callback",
                "code-1",
                &pkce,
            )
            .expect("authorized");
        let loaded = store
            .load("google_drive", "user@example.test")
            .expect("load")
            .expect("stored");
        assert_eq!(loaded.access.expose(), "at");
    }

    #[test]
    fn google_drive_browse_reads_the_files_array_and_marks_folders() {
        let provider = GoogleDriveProvider;
        let store = signed_in_store(ProviderKind::GoogleDrive);
        let transport = FakeTransport::new(
            200,
            r#"{"files":[{"id":"f1","name":"Doc.pdf","mimeType":"application/pdf"},{"id":"d1","name":"Sub","mimeType":"application/vnd.google-apps.folder"}]}"#,
        );
        let entries = provider
            .browse(&transport, &store, "user@example.test", "root")
            .expect("browse");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].id, "f1");
        assert!(!entries[0].is_folder);
        assert!(entries[1].is_folder);
    }

    #[test]
    fn onedrive_dropbox_box_and_adobe_browse_their_own_listing_keys() {
        let cases: [(ProviderKind, &str, &str); 4] = [
            (
                ProviderKind::OneDrive,
                r#"{"value":[{"id":"o1","name":"One.pdf","folder":{}}]}"#,
                "value",
            ),
            (
                ProviderKind::Dropbox,
                r#"{"entries":[{"id":"db1","name":"Drop.pdf",".tag":"file"}]}"#,
                "entries",
            ),
            (
                ProviderKind::Box,
                r#"{"entries":[{"id":"b1","name":"Box.pdf","type":"file"}]}"#,
                "entries",
            ),
            (
                ProviderKind::AdobeDocumentCloud,
                r#"{"assets":[{"id":"a1","name":"Adobe.pdf","type":"file"}]}"#,
                "assets",
            ),
        ];
        for (kind, body, _key) in cases {
            let provider = provider_for(kind);
            let store = signed_in_store(kind);
            let transport = FakeTransport::new(200, body);
            let entries = provider
                .browse(&transport, &store, "user@example.test", "root")
                .unwrap_or_else(|error| panic!("{} browse failed: {}", kind.as_str(), error.message()));
            assert_eq!(entries.len(), 1, "{}", kind.as_str());
            assert_eq!(entries[0].name.ends_with(".pdf"), true, "{}", kind.as_str());
        }
    }

    #[test]
    fn sharepoint_puts_its_tenant_in_the_endpoints_and_names_tenant_consent() {
        let provider = SharePointProvider::new("contoso.onmicrosoft.com");
        assert!(provider
            .authorize_endpoint()
            .starts_with("https://login.microsoftonline.com/contoso.onmicrosoft.com/"));
        assert!(provider
            .token_endpoint()
            .starts_with("https://login.microsoftonline.com/contoso.onmicrosoft.com/"));
        let prerequisite = provider.prerequisites().join(" ");
        assert!(prerequisite.contains("tenant administrator"));
        assert!(prerequisite.contains("consent"));
    }

    #[test]
    fn adobe_states_that_its_terms_govern_the_account() {
        let provider = AdobeDocumentCloudProvider;
        let prerequisite = provider.prerequisites().join(" ");
        assert!(prerequisite.contains("Adobe's terms"));
    }

    #[test]
    fn a_provider_without_a_stored_token_asks_for_sign_in() {
        let provider = GoogleDriveProvider;
        let store = MemoryTokenStore::new();
        let transport = FakeTransport::new(200, "{}");
        let refusal = provider
            .browse(&transport, &store, "nobody", "root")
            .expect_err("refused");
        assert_eq!(refusal.code(), "auth_required");
    }
}

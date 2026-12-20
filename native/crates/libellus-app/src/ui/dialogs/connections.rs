//! Cloud connector settings, sign-in, listing and file transfer.
//!
//! The connector traits, OAuth URL, PKCE and keychain seam live in
//! `libellus-net`. This dialog owns no token and no HTTP client: it puts the
//! user's settings on screen, shows the authorization URL for a browser, and
//! redeems the code only after the pasted state matches this attempt.

use eframe::egui;
use std::path::PathBuf;

use libellus_net::{ProviderKind, NET_LIMITATION};

use crate::a11y;
use crate::state::cloud::CLOUD_UI_LIMITATION;
use crate::state::AppState;
use crate::theme;

/// FR-80: the client half is a link the service would return.
pub const SERVICE_CLIENT_REVIEW: &str = "FR-80 Review links: requires a configured review service. The client would only display a link the service returned.";
/// FR-81: status is a service fact, and validity is never claimed by the client.
pub const SERVICE_CLIENT_ESIGN: &str = "FR-81 eSign send and track: requires a configured eSign service. The client records the status the service returns and never claims signature validity.";
/// FR-82: the client keeps no event queue.
pub const SERVICE_CLIENT_AUDIT: &str = "FR-82 Audit trail: requires a configured audit service. The service appends events; the client keeps no event queue.";
/// FR-83: server-derived analytics, with no client telemetry.
pub const SERVICE_CLIENT_TEAM: &str = "FR-83 Team admin and analytics: requires a configured team service. Roles, seats and usage figures live there; no client telemetry is emitted.";

pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    ui.label(egui::RichText::new(NET_LIMITATION).size(theme::TYPE_SMALL));
    ui.label(egui::RichText::new(CLOUD_UI_LIMITATION).size(theme::TYPE_SMALL));

    ui.add_space(theme::SPACE_2);
    ui.label(egui::RichText::new("Linked seams").strong());
    ui.label(format!("HTTP transport: {}", libellus_net::transport_api()));
    ui.label(format!("OS keychain: {}", libellus_net::os_keychain_api()));
    ui.label(egui::RichText::new(sign_in_status()).size(theme::TYPE_SMALL));

    ui.add_space(theme::SPACE_3);
    ui.separator();
    ui.label(egui::RichText::new("Cloud connector").strong());
    let selected = state.ui.cloud.provider.clone();
    let selected_name = ProviderKind::ALL
        .iter()
        .copied()
        .find(|kind| kind.as_str() == selected)
        .map(|kind| kind.display_name().to_string())
        .unwrap_or(selected);
    egui::ComboBox::from_label("Provider")
        .selected_text(selected_name)
        .show_ui(ui, |ui| {
            for kind in ProviderKind::ALL {
                if ui
                    .selectable_value(
                        &mut state.ui.cloud.provider,
                        kind.as_str().to_string(),
                        kind.display_name(),
                    )
                    .clicked()
                {
                    state.select_cloud_provider(kind);
                }
            }
        });
    if let Some(kind) = ProviderKind::ALL
        .iter()
        .copied()
        .find(|kind| kind.as_str() == state.ui.cloud.provider)
    {
        if let Some(prerequisite) = libellus_net::prerequisite_for(kind.as_str()) {
            ui.label(egui::RichText::new(prerequisite).size(theme::TYPE_SMALL));
        }
    }

    field(ui, "Client id", "cloud-client-id", &mut state.ui.cloud.client_id, 300.0);
    field(
        ui,
        "Redirect URI registered with the provider",
        "cloud-redirect-uri",
        &mut state.ui.cloud.redirect_uri,
        360.0,
    );
    field(ui, "Account", "cloud-account", &mut state.ui.cloud.account, 240.0);
    if state.ui.cloud.provider == ProviderKind::SharePoint.as_str() {
        field(ui, "Tenant", "cloud-tenant", &mut state.ui.cloud.tenant, 300.0);
    }
    if ui.button("Start sign-in").clicked() {
        match state.begin_cloud_sign_in() {
            Ok(()) => state.ui.cloud.notice = Some("Approve the URL below in your browser, then paste the code and state from the redirect.".to_string()),
            Err(reason) => state.ui.cloud.notice = Some(reason),
        }
    }
    if !state.ui.cloud.authorize_url.is_empty() {
        ui.add_space(theme::SPACE_2);
        a11y::describe(ui, "Authorization URL — open in your browser");
        ui.add(
            egui::TextEdit::multiline(&mut state.ui.cloud.authorize_url)
                .id(egui::Id::new("cloud-authorize-url"))
                .desired_rows(3)
                .desired_width(460.0),
        );
        field(ui, "Code from the redirect", "cloud-code", &mut state.ui.cloud.code, 300.0);
        field(ui, "State from the redirect", "cloud-state", &mut state.ui.cloud.state, 240.0);
        if ui.button("Complete sign-in").clicked() {
            match state.complete_cloud_sign_in() {
                Ok(()) => state.ui.cloud.notice = Some("Signed in. The token is in the keychain, not in settings.json.".to_string()),
                Err(reason) => state.ui.cloud.notice = Some(reason),
            }
        }
    }

    ui.add_space(theme::SPACE_2);
    if ui.button("Browse remote files").clicked() {
        match state.cloud_browse() {
            Ok(()) => state.ui.cloud.notice = Some("Remote files listed.".to_string()),
            Err(reason) => state.ui.cloud.notice = Some(reason),
        }
    }
    for (index, entry) in state.ui.cloud.entries.clone().iter().enumerate() {
        ui.horizontal(|ui| {
            ui.label(format!(
                "{}{}",
                if entry.is_folder { "📁 " } else { "📄 " },
                entry.name
            ));
            if !entry.is_folder && ui.button(format!("Open↓##cloud-open-{index}")).clicked() {
                let dest = PathBuf::from(&state.ui.cloud.download_dir).join(&entry.name);
                match state.cloud_download(index, &dest) {
                    Ok(message) => state.ui.cloud.notice = Some(message),
                    Err(reason) => state.ui.cloud.notice = Some(reason),
                }
            }
        });
    }
    field(
        ui,
        "Download folder (blank uses the current directory)",
        "cloud-download-dir",
        &mut state.ui.cloud.download_dir,
        360.0,
    );
    field(
        ui,
        "Saved PDF to upload",
        "cloud-upload-path",
        &mut state.ui.cloud.upload_path,
        360.0,
    );
    for (index, entry) in state.ui.cloud.entries.clone().iter().enumerate() {
        if !entry.is_folder
            && ui
                .button(format!("Upload here: {}##cloud-upload-{index}", entry.name))
                .clicked()
        {
            match state.cloud_upload(index) {
                Ok(message) => state.ui.cloud.notice = Some(message),
                Err(reason) => state.ui.cloud.notice = Some(reason),
            }
        }
    }
    if ui.button("Disconnect this account").clicked() {
        match state.cloud_disconnect() {
            Ok(()) => state.ui.cloud.notice = Some("The stored token was forgotten.".to_string()),
            Err(reason) => state.ui.cloud.notice = Some(reason),
        }
    }
    if let Some(notice) = &state.ui.cloud.notice {
        ui.add_space(theme::SPACE_2);
        ui.label(egui::RichText::new(notice.as_str()).color(ui.visuals().error_fg_color));
    }

    ui.add_space(theme::SPACE_3);
    ui.separator();
    ui.label(egui::RichText::new("Service-backed clients").strong());
    for line in [
        SERVICE_CLIENT_REVIEW,
        SERVICE_CLIENT_ESIGN,
        SERVICE_CLIENT_AUDIT,
        SERVICE_CLIENT_TEAM,
    ] {
        ui.label(egui::RichText::new(line).size(theme::TYPE_SMALL));
    }
}

fn field(ui: &mut egui::Ui, label: &str, id: &str, value: &mut String, width: f32) {
    ui.horizontal(|ui| {
        a11y::describe(ui, label);
        ui.add(
            egui::TextEdit::singleline(value)
                .id(egui::Id::new(id))
                .desired_width(width),
        );
    });
}

/// What the window can honestly say about sign-in in this build.
fn sign_in_status() -> String {
    if libellus_net::transport_api() == "none" || libellus_net::os_keychain_api() == "none" {
        "Sign-in is unavailable until both an HTTP transport and an OS keychain are linked in this build. Build with --features cloud to link them; no token is stored here.".to_string()
    } else {
        "The transport and keychain are linked. Sign-in needs your own provider client id and redirect URI; nothing is sent until you approve it.".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_service_rows_name_the_missing_service_and_no_telemetry() {
        assert!(SERVICE_CLIENT_REVIEW.contains("requires a configured review service"));
        assert!(SERVICE_CLIENT_ESIGN.contains("never claims signature validity"));
        assert!(SERVICE_CLIENT_AUDIT.contains("keeps no event queue"));
        assert!(SERVICE_CLIENT_TEAM.contains("no client telemetry is emitted"));
    }

    #[test]
    fn the_surface_reports_its_linked_seams() {
        let status = sign_in_status();
        assert!(
            status.contains("unavailable") || status.contains("transport and keychain are linked"),
            "{status}"
        );
    }
}

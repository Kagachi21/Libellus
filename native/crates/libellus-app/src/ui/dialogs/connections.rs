//! Connector prerequisites and service-backed client status.
//!
//! This surface is deliberately read-only. It names the linked seams, the
//! prerequisites a connector has and the four client halves that wait for a
//! service. No button here can sign in, upload a document or emit telemetry.

use eframe::egui;

use crate::theme;

/// FR-80: the client half is a link the service would return.
pub const SERVICE_CLIENT_REVIEW: &str = "FR-80 Review links: requires a configured review service. The client would only display a link the service returned.";
/// FR-81: status is a service fact, and validity is never claimed by the client.
pub const SERVICE_CLIENT_ESIGN: &str = "FR-81 eSign send and track: requires a configured eSign service. The client records the status the service returns and never claims signature validity.";
/// FR-82: the client keeps no event queue.
pub const SERVICE_CLIENT_AUDIT: &str = "FR-82 Audit trail: requires a configured audit service. The service appends events; the client keeps no event queue.";
/// FR-83: server-derived analytics, with no client telemetry.
pub const SERVICE_CLIENT_TEAM: &str = "FR-83 Team admin and analytics: requires a configured team service. Roles, seats and usage figures live there; no client telemetry is emitted.";

pub fn show(ui: &mut egui::Ui) {
    ui.label(egui::RichText::new(libellus_net::NET_LIMITATION).size(theme::TYPE_SMALL));

    ui.add_space(theme::SPACE_3);
    ui.label(egui::RichText::new("Linked seams").strong());
    ui.label(format!("HTTP transport: {}", libellus_net::transport_api()));
    ui.label(format!("OS keychain: {}", libellus_net::os_keychain_api()));
    ui.label(
        egui::RichText::new(sign_in_status()).size(theme::TYPE_SMALL),
    );

    ui.add_space(theme::SPACE_3);
    ui.separator();
    ui.label(egui::RichText::new("Cloud connectors").strong());
    for kind in libellus_net::ProviderKind::ALL {
        ui.label(format!(
            "{}  ({})",
            kind.display_name(),
            kind.client_id_setting()
        ));
        if let Some(prerequisite) = libellus_net::prerequisite_for(kind.as_str()) {
            ui.label(egui::RichText::new(prerequisite).size(theme::TYPE_SMALL));
        }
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

/// What the window can honestly say about sign-in in this build.
fn sign_in_status() -> String {
    if libellus_net::transport_api() == "none" || libellus_net::os_keychain_api() == "none" {
        "Sign-in is unavailable until both an HTTP transport and an OS keychain are linked in this build. No token is stored here."
            .to_string()
    } else {
        "The transport and keychain are linked, but this build has no sign-in dialog. Opening a cloud file is still unavailable here."
            .to_string()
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
            status.contains("unavailable") || status.contains("no sign-in dialog"),
            "{status}"
        );
    }
}

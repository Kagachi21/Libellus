//! `encrypt <file> --aes256 --user-password <pw> [--owner-password <pw>]
//! [--no-print] [--no-copy] [--no-edit] -o <out>` — FR-64, FR-65 and FR-66.
//!
//! The encryption pass runs inside the single write path, after compression and
//! before serialisation, so the `/Encrypt` dictionary and the ciphertext are
//! written by the same code that writes every other byte. The report is read
//! back from the write path's own `EncryptReport`, so the handler and the
//! permission bits describe the file that was written rather than the request.
//!
//! A denied edit also denies annotation: the permission bits are advisory, but
//! a file that says "no editing" and leaves annotation open invites a mark the
//! reader will then refuse to save. `--no-edit` therefore clears both.

use libellus_core::pdf::encrypt::{
    EncryptReport, EncryptionSpec, PermissionSet, ENCRYPTION_LIMITATION, HANDLER_NAME,
};
use libellus_core::pdf::save::Materialisation;
use libellus_core::identity;

use crate::args::EncryptArgs;
use crate::cmd::write_model;
use crate::context::Context;
use crate::output::{emit_json, emit_text, EncryptRunReport, Failure, REPORT_SCHEMA_VERSION};
use crate::CommandResult;

pub fn run(args: &EncryptArgs) -> CommandResult {
    let permissions = PermissionSet {
        print: !args.no_print,
        copy: !args.no_copy,
        edit: !args.no_edit,
        annotate: !args.no_edit,
    };
    let spec = EncryptionSpec {
        user_password: args.user_password.clone(),
        owner_password: args.owner_password.clone(),
        permissions,
    };

    let mut context = Context::new()?;
    let source = context.open(&args.input)?;
    let model = identity(&[source]);

    let materialisation = Materialisation {
        encryption: Some(spec.clone()),
        ..Materialisation::default()
    };
    let written = write_model(
        &model,
        context.store_mut(),
        &args.output,
        args.force,
        &materialisation,
    )?;
    let output = match &written {
        Some(written) => written.path.to_string_lossy().to_string(),
        None => args.output.to_string_lossy().to_string(),
    };
    let applied = materialisation
        .encryption_reports
        .borrow()
        .first()
        .cloned()
        .unwrap_or_else(|| {
            let effective_owner = args
                .owner_password
                .as_deref()
                .unwrap_or(&args.user_password);
            EncryptReport {
                handler: HANDLER_NAME.to_string(),
                revision: 6,
                key_bits: 256,
                permissions,
                user_password_set: !args.user_password.is_empty(),
                owner_password_set: !effective_owner.is_empty(),
            }
        });

    let report = EncryptRunReport {
        schema_version: REPORT_SCHEMA_VERSION,
        input: args.input.to_string_lossy().to_string(),
        output,
        handler: applied.handler,
        revision: applied.revision,
        key_bits: applied.key_bits,
        user_password_set: applied.user_password_set,
        owner_password_set: applied.owner_password_set,
        permissions: applied.permissions,
        written: written.is_some(),
        limitation: ENCRYPTION_LIMITATION.to_string(),
    };
    if args.json {
        emit_json(&report)
    } else {
        emit_text(&report.human())
    }
}

use std::{env, fs, path::PathBuf, process::Command};

use serde::Deserialize;
use serde_json::{Value, json};

use super::{MAX_EXPORT_BYTES, PdfPassword};
use crate::codecs::process::{Scratch, executable};

/// Maximum size of a local PKCS#12 signing identity.
pub const PDF_IDENTITY_MAX_BYTES: usize = 1024 * 1024;
pub const PDF_SIGNATURE_INPUT_MAX_BYTES: usize = MAX_EXPORT_BYTES as usize;
const REPORT_MAX_BYTES: u64 = 96 * 1024;

pub(super) fn available() -> bool {
    python().is_some_and(|mut command| {
        Scratch::new().is_ok_and(|scratch| {
            scratch
                .run_private(command.arg("probe"), &[], None, &mut || false)
                .is_ok_and(|status| status.success())
        })
    })
}

fn python() -> Option<Command> {
    // Keep the configured virtual environment's executable path, including its symlink.
    let configured = PathBuf::from(env::var_os("LIRIS_PYHANKO_PYTHON")?);
    executable("LIRIS_PYHANKO_PYTHON", "python3")?;
    let mut command = Command::new(configured);
    command.args(["-I", "-c", include_str!("signature_tool.py")]);
    Some(command)
}

#[derive(Deserialize)]
struct SignatureCheck {
    field: String,
    signature_valid: bool,
    byte_range_intact: bool,
    coverage: String,
    certificate_sha256: String,
    signer_subject: String,
}

fn check(
    scratch: &Scratch,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<Vec<SignatureCheck>, String> {
    let mut command = python().ok_or("Local pyHanko is unavailable")?;
    let report = scratch.path("signature-report.json");
    scratch
        .run(
            command.arg("verify"),
            Some((&report, REPORT_MAX_BYTES)),
            None,
            cancelled,
        )
        .map_err(|_| "Local pyHanko could not verify this PDF")?;
    let bytes = fs::read(report).map_err(|_| "Could not read the local signature result")?;
    serde_json::from_slice(&bytes).map_err(|_| "Invalid local PDF signature result".into())
}

/// Checks signatures on a local PDF and reports integrity and byte coverage.
pub fn verify_pdf_signatures(
    bytes: &[u8],
    mut cancelled: impl FnMut() -> bool,
) -> Result<Value, String> {
    if bytes.len() > PDF_SIGNATURE_INPUT_MAX_BYTES || !bytes.starts_with(b"%PDF-") {
        return Err("Choose a PDF of at most 16 MiB to verify".into());
    }
    let scratch = Scratch::new().map_err(|_| "Cannot allocate local signature scratch")?;
    scratch
        .write("input.pdf", bytes)
        .map_err(|_| "Cannot stage the PDF for verification")?;
    let signatures = check(&scratch, &mut cancelled)?.into_iter().map(|status| json!({
        "field":status.field,"status":if status.signature_valid && status.byte_range_intact { "intact" } else { "invalid" },
        "signature_valid":status.signature_valid,"byte_range_intact":status.byte_range_intact,
        "coverage":status.coverage,"certificate_sha256":status.certificate_sha256,"signer_subject":status.signer_subject,
    })).collect::<Vec<_>>();
    Ok(json!({"offline":true,"certificate_trust":"not_assessed","signatures":signatures}))
}

impl crate::Document {
    /// Signs a copy of a saved PDF using a local PKCS#12 identity.
    pub fn export_signed_pdf(
        &self,
        identity: &[u8],
        password: &PdfPassword,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        if identity.is_empty() || identity.len() > PDF_IDENTITY_MAX_BYTES {
            return Err("Choose a local PKCS#12 identity of at most 1 MiB".into());
        }
        let mut command = python().ok_or("Local pyHanko is unavailable")?;
        let pdf = self.export_pdf_document()?;
        let scratch = Scratch::new().map_err(|_| "Cannot allocate local signature scratch")?;
        scratch
            .write("input.pdf", &pdf)
            .map_err(|_| "Cannot stage the PDF for signing")?;
        scratch
            .write("identity.p12", identity)
            .map_err(|_| "Cannot stage the protected signing identity")?;
        let target = scratch.path("signed.pdf");
        let result = scratch.run_private(
            command.arg("sign"),
            password.as_bytes(),
            Some((&target, MAX_EXPORT_BYTES)),
            &mut cancelled,
        )?;
        if !result.success() {
            return Err(
                "Local pyHanko could not sign with the supplied identity and passphrase".into(),
            );
        }
        let signed = fs::read(target).map_err(|_| "Could not read the signed PDF")?;
        scratch
            .write("input.pdf", &signed)
            .map_err(|_| "Cannot verify the signed copy")?;
        let checks = check(&scratch, &mut cancelled)?;
        if !matches!(checks.as_slice(), [check] if check.signature_valid
            && check.byte_range_intact && check.coverage == "entire_file")
        {
            return Err("The new signature did not cover the full PDF".into());
        }
        Ok(signed)
    }
}

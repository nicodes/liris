use std::{fs, path::PathBuf, process::Command};

use serde_json::{Value, json};
use zeroize::Zeroizing;

use super::{MAX_EXPORT_BYTES, PDF_IMPORT_MAX_BYTES, PdfInput};
use crate::codecs::process::{Scratch, executable};

/// Maximum UTF-8 password length for the supported PDF protection profile.
pub const PDF_PASSWORD_MAX_BYTES: usize = 127;

/// A one-operation credential that is never included in a project edit or a report.
pub struct PdfPassword(Zeroizing<String>);

impl PdfPassword {
    pub(super) fn as_bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }

    pub fn read(value: String) -> Result<Self, String> {
        let value = Zeroizing::new(value);
        if value.is_empty()
            || value.len() > PDF_PASSWORD_MAX_BYTES
            || value.chars().any(char::is_control)
        {
            return Err(
                "A PDF password must be 1 to 127 UTF-8 bytes without control characters".into(),
            );
        }
        Ok(Self(value))
    }

    pub fn read_line(bytes: Vec<u8>) -> Result<Self, String> {
        let bytes = Zeroizing::new(bytes);
        let length = bytes.strip_suffix(b"\n").map_or(bytes.len(), |line| {
            line.strip_suffix(b"\r").unwrap_or(line).len()
        });
        let line = std::str::from_utf8(&bytes[..length])
            .map_err(|_| "A PDF password must be valid UTF-8")?
            .to_owned();
        Self::read(line)
    }
}

pub(super) fn qpdf() -> Option<PathBuf> {
    executable("LIRIS_QPDF", "qpdf")
}

/// Reports the local helper used for PDF password protection.
pub fn pdf_security_status() -> Value {
    json!({"passwords":{"engine":"qpdf","available":qpdf().is_some(),
        "executable_env":"LIRIS_QPDF","encryption":"AES-256","max_password_bytes":PDF_PASSWORD_MAX_BYTES},
        "signatures":{"engine":"pyhanko","available":super::signature::available(), "executable_env":"LIRIS_PYHANKO_PYTHON", "certificate_trust":"not_assessed"},
        "offline":true})
}

fn workspace() -> Result<Scratch, String> {
    Scratch::new().map_err(|_| "Cannot allocate private PDF scratch space".into())
}

fn protect_bytes(
    source: &[u8],
    password: &PdfPassword,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<Vec<u8>, String> {
    let tool = qpdf().ok_or("Local qpdf is unavailable")?;
    let scratch = workspace()?;
    scratch
        .write("input.pdf", source)
        .map_err(|_| "Cannot stage the PDF for local protection")?;
    let target = scratch.path("output.pdf");
    let owner = Zeroizing::new(uuid::Uuid::new_v4().simple().to_string());
    let args = Zeroizing::new(format!(
        "input.pdf\n--encrypt\n--user-password={}\n--owner-password={}\n--bits=256\n--\noutput.pdf\n",
        password.0.as_str(),
        owner.as_str()
    ));
    let status = scratch.run_private(
        Command::new(&tool).arg("@-"),
        args.as_bytes(),
        Some((&target, MAX_EXPORT_BYTES)),
        cancelled,
    )?;
    if !status.success() {
        return Err("Local qpdf could not protect this PDF".into());
    }
    let verification = scratch.run_private(
        Command::new(&tool).args(["--requires-password", "output.pdf"]),
        &[],
        None,
        cancelled,
    )?;
    if !verification.success() {
        return Err("The local PDF output did not require its open password".into());
    }
    fs::read(target).map_err(|_| "Could not read the protected PDF".into())
}

impl PdfInput {
    /// Opens a supported local PDF with an explicitly provided password.
    pub fn read_protected(
        bytes: Vec<u8>,
        password: &PdfPassword,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Self, String> {
        if bytes.len() > PDF_IMPORT_MAX_BYTES || !bytes.starts_with(b"%PDF-") {
            return Err("Choose a protected PDF of at most 8 MiB".into());
        }
        let tool = qpdf().ok_or("Local qpdf is unavailable")?;
        let scratch = workspace()?;
        scratch
            .write("input.pdf", &bytes)
            .map_err(|_| "Cannot stage the protected PDF locally")?;
        let encrypted = scratch.run_private(
            Command::new(&tool).args(["--is-encrypted", "input.pdf"]),
            &[],
            None,
            &mut cancelled,
        )?;
        if !encrypted.success() {
            return Err("A password-protected PDF is required for this operation".into());
        }
        let target = scratch.path("output.pdf");
        let arguments = Zeroizing::new(format!(
            "input.pdf\n--password={}\n--decrypt\n--suppress-recovery\n--object-streams=disable\noutput.pdf\n",
            password.0.as_str()
        ));
        let status = scratch.run_private(
            Command::new(&tool).arg("@-"),
            arguments.as_bytes(),
            Some((&target, PDF_IMPORT_MAX_BYTES as u64)),
            &mut cancelled,
        )?;
        if !status.success() {
            return Err(
                "Cannot open this PDF with the supplied password and supported document format"
                    .into(),
            );
        }
        let bytes = fs::read(target).map_err(|_| "Could not read the authorized PDF")?;
        Self::read(bytes)
            .map_err(|_| "The authorized PDF uses unsupported document features".into())
    }
}

impl crate::Document {
    /// Exports an AES-256 protected copy of a saved PDF.
    pub fn export_protected_pdf(
        &self,
        password: &PdfPassword,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        protect_bytes(&self.export_pdf_document()?, password, &mut cancelled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdf_password_input_preserves_spaces_and_rejects_control_characters() {
        assert_eq!(
            PdfPassword::read_line(b"  orchard  \r\n".to_vec())
                .unwrap()
                .0
                .as_str(),
            "  orchard  "
        );
        assert!(PdfPassword::read_line(b"multiple\nlines\n".to_vec()).is_err());
        assert!(PdfPassword::read_line(b"\n".to_vec()).is_err());
        assert!(PdfPassword::read_line(vec![255]).is_err());
        assert!(PdfPassword::read("x".repeat(PDF_PASSWORD_MAX_BYTES + 1)).is_err());
    }
}

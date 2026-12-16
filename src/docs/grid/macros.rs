use std::{collections::HashSet, sync::Arc};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Docs, Document, Sheet};

/// Maximum preserved binary VBA project size.
pub const XLSM_VBA_MAX_BYTES: usize = 1024 * 1024;
const COMPOUND: [u8; 8] = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WorkbookMacros {
    #[serde(serialize_with = "encode", deserialize_with = "decode")]
    bytes: Arc<[u8]>,
    code_name: Option<String>,
    sheets: Vec<MacroSheet>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct MacroSheet {
    id: String,
    name: String,
    code_name: Option<String>,
}

impl WorkbookMacros {
    pub(super) fn new(
        bytes: Vec<u8>,
        code_name: Option<String>,
        sheets: &[Sheet],
        code_names: Vec<Option<String>>,
    ) -> Result<Self, String> {
        if sheets.len() != code_names.len() {
            return Err("XLSM worksheet code names do not match the worksheet list".into());
        }
        let binding = Self {
            bytes: bytes.into(),
            code_name,
            sheets: sheets
                .iter()
                .zip(code_names)
                .map(|(sheet, code_name)| MacroSheet {
                    id: sheet.id.clone(),
                    name: sheet.name.clone(),
                    code_name,
                })
                .collect(),
        };
        binding.validate(sheets)?;
        Ok(binding)
    }

    pub(in crate::docs) fn validate(&self, sheets: &[Sheet]) -> Result<(), String> {
        validate_bytes(&self.bytes)?;
        if self.sheets.len() != sheets.len()
            || self.sheets.is_empty()
            || self
                .sheets
                .iter()
                .zip(sheets)
                .any(|(saved, live)| saved.id != live.id || saved.name != live.name)
        {
            return Err(
                "remove the workbook VBA project before changing the worksheet roster or names"
                    .into(),
            );
        }
        let mut names = HashSet::new();
        for name in self.code_name.iter().chain(
            self.sheets
                .iter()
                .filter_map(|sheet| sheet.code_name.as_ref()),
        ) {
            if !valid_name(name) || !names.insert(name.to_ascii_lowercase()) {
                return Err("invalid or ambiguous VBA workbook or worksheet code name".into());
            }
        }
        Ok(())
    }

    pub(super) fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub(super) fn workbook_code(&self) -> Option<&str> {
        self.code_name.as_deref()
    }
    pub(super) fn sheet_code(&self, index: usize) -> Option<&str> {
        self.sheets[index].code_name.as_deref()
    }

    pub(crate) fn info(&self) -> Value {
        json!({
            "retained":true,
            "bytes":self.bytes.len(),
            "sha256":format!("{:x}",Sha256::digest(&self.bytes)),
            "workbook_code_name":self.code_name,
            "worksheets":self.sheets,
        })
    }
}

fn valid_name(name: &str) -> bool {
    name.len() <= 31
        && name
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn validate_bytes(bytes: &[u8]) -> Result<(), String> {
    if !(512..=XLSM_VBA_MAX_BYTES).contains(&bytes.len()) || !bytes.starts_with(&COMPOUND) {
        return Err(
            "XLSM VBA project must be a compound binary payload of 512 bytes through 1 MiB".into(),
        );
    }
    Ok(())
}

fn encode<S: Serializer>(data: &Arc<[u8]>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&STANDARD.encode(data))
}

fn decode<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Arc<[u8]>, D::Error> {
    let data = String::deserialize(deserializer)?;
    if data.len() > XLSM_VBA_MAX_BYTES.div_ceil(3) * 4 {
        return Err(serde::de::Error::custom("XLSM VBA project exceeds 1 MiB"));
    }
    let data = STANDARD.decode(data).map_err(serde::de::Error::custom)?;
    validate_bytes(&data).map_err(serde::de::Error::custom)?;
    Ok(data.into())
}

impl Docs {
    pub(super) fn require_unbound_workbook(&self) -> Result<(), String> {
        if self.workbook_macros.is_some() {
            return Err(
                "remove the workbook VBA project before changing the worksheet roster or names"
                    .into(),
            );
        }
        Ok(())
    }

    pub(crate) fn workbook_macros_info(&self) -> Option<Value> {
        self.workbook_macros.as_ref().map(WorkbookMacros::info)
    }
}

impl Document {
    /// Returns workbook VBA size and identity without exposing its binary data.
    pub fn workbook_macros(&self) -> Value {
        self.docs
            .as_ref()
            .and_then(Docs::workbook_macros_info)
            .unwrap_or_else(|| json!({"retained":false}))
    }

    pub(crate) fn remove_workbook_macros(&mut self) -> Result<(), String> {
        let docs = self.docs.as_mut().ok_or("document has no Docs workbook")?;
        docs.workbook_macros
            .take()
            .ok_or("workbook has no retained VBA project")?;
        Ok(())
    }
}

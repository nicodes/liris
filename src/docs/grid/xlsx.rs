//! Data and formula interchange for Office Open XML workbooks.

mod conditional;
mod export;
mod filters;
mod import;
mod panes;
mod sparklines;
mod validation;

/// Maximum compressed size accepted by XLSX import.
pub const XLSX_IMPORT_MAX_BYTES: usize = 16 * 1024 * 1024;

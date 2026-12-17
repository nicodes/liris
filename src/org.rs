//! Local organization authorization. Access is enforced by the service, which owns storage.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

mod model;
#[cfg(target_os = "linux")]
mod unix;

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use model::{Command, Permission, Role};
#[cfg(target_os = "linux")]
pub use unix::{Client, init, serve};

pub const AVAILABLE: bool = cfg!(target_os = "linux");

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Code {
    Denied,
    Conflict,
    Invalid,
    Unavailable,
    Corrupt,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Error {
    pub code: Code,
    pub error: String,
}

impl Error {
    fn new(code: Code, error: impl Into<String>) -> Self {
        Self {
            code,
            error: error.into(),
        }
    }

    fn denied() -> Self {
        Self::new(Code::Denied, "Organization access denied")
    }

    fn invalid(error: impl Into<String>) -> Self {
        Self::new(Code::Invalid, error)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{}", self.error)
    }
}

impl std::error::Error for Error {}

pub struct Reply {
    pub value: Value,
    pub bytes: Vec<u8>,
}

//! Platform-neutral project-file decoder.

mod datetime;
mod diagnostic;
pub mod domain;
mod formats;

pub use datetime::{DateTime, TimeOfDay};
pub use diagnostic::{Diagnostic, DiagnosticCode, EntityRef, Severity};
pub use domain::*;
pub use formats::{detect, read, read_with_options};

/// The stable project identifier shared by the delivery crates.
pub const PROJECT_NAME: &str = "mpp-reader";

use serde::Serialize;
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadOptions {
    /// Retain extended fields that lack stable, format-neutral names.
    pub preserve_unknown_fields: bool,
    /// Include the shared Task Flag1 through Flag20 custom slots.
    pub include_custom_flags: bool,
}

impl Default for ReadOptions {
    fn default() -> Self {
        Self {
            preserve_unknown_fields: true,
            include_custom_flags: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Decoded {
    pub source: SourceInfo,
    pub project: ProjectFile,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SourceInfo {
    pub format: FormatId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub producer: Option<Producer>,
    pub protection: Protection,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Producer {
    pub application: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FormatId {
    /// The binary `.mpp` file of Project 2010 and later.
    Mpp14,
    /// MS Project XML (MSPDI), the format of Project's "Save As XML".
    Mspdi,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Protection {
    #[default]
    None,
    Legacy,
    ReadProtected,
    WriteReserved,
}

#[derive(Clone, Debug, Error, PartialEq, Eq, Serialize)]
#[serde(tag = "code", rename_all = "snake_case")]
#[non_exhaustive]
pub enum ReadError {
    #[error("input is neither a Compound File Binary container nor an XML document")]
    NotAContainer,
    #[error("unsupported project format{identity}", identity = .identity.as_deref().map(|s| format!(": {s}")).unwrap_or_default())]
    UnsupportedFormat { identity: Option<String> },
    #[error("the project is password protected")]
    PasswordProtected,
    #[error("malformed project file: {message}")]
    Malformed {
        stream: Option<String>,
        offset: Option<u64>,
        message: String,
    },
}

impl ReadError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotAContainer => "not_a_container",
            Self::UnsupportedFormat { .. } => "unsupported_format",
            Self::PasswordProtected => "password_protected",
            Self::Malformed { .. } => "malformed",
        }
    }
}

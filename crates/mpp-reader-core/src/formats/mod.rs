//! Source formats and the dispatch between them.
//!
//! Input that starts like XML (after an optional byte order mark and
//! whitespace) goes to the MSPDI reader; everything else goes to the MPP
//! reader, which rejects what is not a Compound File Binary container.

pub(crate) mod mpp;
pub(crate) mod mspdi;

use crate::{Decoded, FormatId, ReadError, ReadOptions};

pub fn detect(bytes: &[u8]) -> Option<FormatId> {
    if mspdi::is_xml(bytes) {
        mspdi::detect(bytes)
    } else {
        mpp::detect(bytes)
    }
}

pub fn read(bytes: &[u8]) -> Result<Decoded, ReadError> {
    read_with_options(bytes, &ReadOptions::default())
}

pub fn read_with_options(bytes: &[u8], options: &ReadOptions) -> Result<Decoded, ReadError> {
    if mspdi::is_xml(bytes) {
        mspdi::read_with_options(bytes, options)
    } else {
        mpp::read_with_options(bytes, options)
    }
}

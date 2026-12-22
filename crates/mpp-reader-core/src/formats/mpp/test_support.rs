//! In-memory streams for tests that run the production readers.

use super::container::Container;
use std::collections::HashMap;

pub(super) struct Memory(pub(super) HashMap<String, Vec<u8>>);

impl Container for Memory {
    fn stream(&mut self, path: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(self.0.get(path).cloned())
    }
}

/// The streams of an entity table with one record. Every one of the metadata
/// `rows` points at it when its offset is 0. `variable` holds the VarMeta keys and payloads
/// of `owner`.
pub(super) fn single_record(
    storage: &str,
    rows: &[&[u8]],
    record: &[u8],
    owner: i32,
    variable: &[(u16, &[u8])],
) -> Memory {
    let mut meta = vec![0; 16];
    meta[..4].copy_from_slice(&0xFADF_ADBAu32.to_le_bytes());
    meta[8..12].copy_from_slice(&(rows.len() as u32).to_le_bytes());
    meta.extend(rows.concat());
    let mut var_meta = vec![0; 24];
    var_meta[8..12].copy_from_slice(&(variable.len() as u32).to_le_bytes());
    let mut var_data = Vec::new();
    for (key, payload) in variable {
        let mut entry = [0; 12];
        entry[..4].copy_from_slice(&owner.to_le_bytes());
        entry[4..8].copy_from_slice(&(var_data.len() as u32).to_le_bytes());
        entry[8..10].copy_from_slice(&key.to_le_bytes());
        var_meta.extend(entry);
        var_data.extend((payload.len() as u32).to_le_bytes());
        var_data.extend(*payload);
    }
    let path = |name: &str| format!("{storage}/{name}");
    Memory(HashMap::from([
        (path("FixedMeta"), meta),
        (path("FixedData"), record.to_vec()),
        (path("VarMeta"), var_meta),
        (path("Var2Data"), var_data),
    ]))
}

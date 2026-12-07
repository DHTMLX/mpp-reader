use super::*;
use std::collections::HashMap;

mod damage;
mod rows;
mod values;

const MAGIC: u32 = 0xFADF_ADBA;
/// The fallback (Appendix D.3) VarMeta key of assignment notes.
const NOTES_KEY: u16 = 71;

struct Memory(HashMap<String, Vec<u8>>);

impl Container for Memory {
    fn stream(&mut self, path: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(self.0.get(path).cloned())
    }
}

#[derive(Clone, Copy)]
struct Row {
    flags: u8,
    id: i32,
    task: i32,
    resource: i32,
    /// Whether the row owns a VarMeta entry.
    owned: bool,
    /// The physical record slot in `FixedData` and `Fixed2Data`.
    slot: usize,
}

fn row(id: i32, task: i32, resource: i32) -> Row {
    Row {
        flags: 0,
        id,
        task,
        resource,
        owned: true,
        slot: 0,
    }
}

fn meta(rows: &[Row], width: usize, record: usize) -> Vec<u8> {
    let mut bytes = vec![0; 16];
    bytes[0..4].copy_from_slice(&MAGIC.to_le_bytes());
    bytes[8..12].copy_from_slice(&(rows.len() as u32).to_le_bytes());
    for row in rows {
        let mut entry = vec![0; width];
        entry[0] = row.flags;
        entry[4..8].copy_from_slice(&((row.slot * record) as u32).to_le_bytes());
        bytes.extend(entry);
    }
    bytes
}

/// Builds the assignment streams with rows stored in the given slots. A
/// secondary record carries a GUID whose bytes all equal the unique ID.
fn container(rows: &[Row], secondary: bool) -> Memory {
    let slots = rows.iter().map(|row| row.slot + 1).max().unwrap_or(0);
    let mut primary = vec![0; slots * PRIMARY_RECORD_WIDTH];
    let mut secondary_data = vec![0; slots * SECONDARY_RECORD_WIDTH];
    let mut var_meta = vec![0; 24];
    let mut var_data = Vec::new();
    let owners: Vec<i32> = rows
        .iter()
        .filter(|row| row.owned)
        .map(|row| row.id)
        .collect();
    var_meta[8..12].copy_from_slice(&(owners.len() as u32).to_le_bytes());
    for owner in owners {
        let mut entry = [0; 12];
        entry[0..4].copy_from_slice(&owner.to_le_bytes());
        entry[4..8].copy_from_slice(&(var_data.len() as u32).to_le_bytes());
        entry[8..10].copy_from_slice(&NOTES_KEY.to_le_bytes());
        var_meta.extend(entry);
        var_data.extend(1u32.to_le_bytes());
        var_data.push(owner as u8);
    }
    for row in rows {
        let at = row.slot * PRIMARY_RECORD_WIDTH;
        primary[at..at + 4].copy_from_slice(&row.id.to_le_bytes());
        primary[at + 4..at + 8].copy_from_slice(&row.task.to_le_bytes());
        primary[at + 8..at + 12].copy_from_slice(&row.resource.to_le_bytes());
        let at = row.slot * SECONDARY_RECORD_WIDTH;
        secondary_data[at..at + 16].fill(row.id as u8);
    }
    let path = |name: &str| format!("{STORAGE}/{name}");
    let mut streams = HashMap::from([
        (
            path("FixedMeta"),
            meta(rows, PRIMARY_META_ROW_WIDTH, PRIMARY_RECORD_WIDTH),
        ),
        (path("FixedData"), primary),
        (path("VarMeta"), var_meta),
        (path("Var2Data"), var_data),
    ]);
    if secondary {
        streams.insert(
            path("Fixed2Meta"),
            meta(rows, SECONDARY_META_ROW_WIDTH, SECONDARY_RECORD_WIDTH),
        );
        streams.insert(path("Fixed2Data"), secondary_data);
    }
    Memory(streams)
}

/// Decodes the streams against tasks and resources 1–3 and returns every
/// diagnostic.
fn run(container: &mut impl Container) -> (Vec<Assignment>, Vec<Diagnostic>) {
    let tasks: Vec<Task> = (1..=3).map(Task::new).collect();
    let resources: Vec<Resource> = (1..=3).map(Resource::new).collect();
    let mut diagnostics = Diagnostics::default();
    let assignments = read_assignments(
        container,
        &Props::default(),
        &tasks,
        &resources,
        0,
        &ReadOptions::default(),
        &mut diagnostics,
    );
    (assignments, diagnostics.finish())
}

/// Decodes the rows and returns the `RecordSkipped` diagnostics.
fn decode(rows: &[Row], secondary: bool) -> (Vec<Assignment>, Vec<Diagnostic>) {
    let (assignments, diagnostics) = run(&mut container(rows, secondary));
    let skips = diagnostics
        .into_iter()
        .filter(|item| item.code == DiagnosticCode::RecordSkipped)
        .collect();
    (assignments, skips)
}

fn path(name: &str) -> String {
    format!("{STORAGE}/{name}")
}

/// Appends a VarMeta entry and its payload.
fn add_variable(memory: &mut Memory, owner: i32, key: u16, payload: &[u8]) {
    let data = memory.0.get_mut(&path("Var2Data")).unwrap();
    let offset = data.len() as u32;
    data.extend((payload.len() as u32).to_le_bytes());
    data.extend(payload);
    let meta = memory.0.get_mut(&path("VarMeta")).unwrap();
    let count = u32::from_le_bytes(meta[8..12].try_into().unwrap()) + 1;
    meta[8..12].copy_from_slice(&count.to_le_bytes());
    let mut entry = [0; 12];
    entry[0..4].copy_from_slice(&owner.to_le_bytes());
    entry[4..8].copy_from_slice(&offset.to_le_bytes());
    entry[8..10].copy_from_slice(&key.to_le_bytes());
    meta.extend(entry);
}

fn ids(assignments: &[Assignment]) -> Vec<i32> {
    assignments.iter().map(|item| item.id.0).collect()
}

fn with_slots(mut rows: Vec<Row>) -> Vec<Row> {
    for (slot, row) in rows.iter_mut().enumerate() {
        row.slot = slot;
    }
    rows
}

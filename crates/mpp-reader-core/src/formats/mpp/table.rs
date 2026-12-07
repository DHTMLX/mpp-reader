use std::collections::BTreeMap;

const MAGIC: u32 = 0xFADF_ADBA;

#[derive(Clone, Debug)]
pub(crate) struct FixedMeta<'a> {
    pub(crate) declared_count: u32,
    pub(crate) rows: Vec<&'a [u8]>,
}

impl<'a> FixedMeta<'a> {
    pub(crate) fn parse(bytes: &'a [u8], row_width: usize) -> Result<Self, String> {
        if bytes.len() < 16 || row_width == 0 {
            return Err("fixed metadata header is truncated".into());
        }
        if read_u32(bytes, 0) != Some(MAGIC) {
            return Err("fixed metadata magic is invalid".into());
        }
        let declared_count = read_u32(bytes, 8).unwrap();
        let rows = bytes[16..].chunks_exact(row_width).collect();
        Ok(Self {
            declared_count,
            rows,
        })
    }

    pub(crate) fn offset(&self, index: usize) -> Option<usize> {
        read_u32(self.rows.get(index)?, 4).and_then(|value| usize::try_from(value).ok())
    }
}

pub(crate) fn fixed_record<'a>(
    data: &'a [u8],
    meta: &FixedMeta<'_>,
    index: usize,
    maximum: usize,
) -> Option<&'a [u8]> {
    let start = meta.offset(index)?;
    if start > data.len() {
        return None;
    }
    let next = meta.offset(index + 1).unwrap_or(data.len());
    let extent = if next > start { next - start } else { maximum };
    let end = start.saturating_add(extent.min(maximum)).min(data.len());
    data.get(start..end)
}

#[derive(Clone, Debug)]
pub(crate) struct VarMeta {
    entries: BTreeMap<(i32, u16), usize>,
    pub(crate) declared_size: usize,
    pub(crate) declared_count: u32,
}

pub(crate) enum VarPayload<'a> {
    Absent,
    Value(&'a [u8]),
    Truncated { offset: usize },
}

impl VarMeta {
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 24 {
            return Err("variable metadata header is truncated".into());
        }
        let magic = read_u32(bytes, 0).unwrap();
        if magic != 0 && magic != MAGIC {
            return Err("variable metadata magic is invalid".into());
        }
        let declared_count = read_u32(bytes, 8).unwrap();
        let declared_size = read_u32(bytes, 20).unwrap() as usize;
        let physical_count = (bytes.len() - 24) / 12;
        let count = usize::try_from(declared_count)
            .unwrap_or(usize::MAX)
            .min(physical_count);
        let mut entries = BTreeMap::new();
        for index in 0..count {
            let at = 24 + index * 12;
            let owner = i32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
            let offset = read_u32(bytes, at + 4).unwrap() as usize;
            let key = u16::from_le_bytes(bytes[at + 8..at + 10].try_into().unwrap());
            entries.insert((owner, key), offset);
        }
        Ok(Self {
            entries,
            declared_size,
            declared_count,
        })
    }

    pub(crate) fn payload<'a>(&self, data: &'a [u8], owner: i32, key: u16) -> Option<&'a [u8]> {
        match self.payload_state(data, owner, key) {
            VarPayload::Value(value) => Some(value),
            VarPayload::Absent | VarPayload::Truncated { .. } => None,
        }
    }

    pub(crate) fn payload_state<'a>(&self, data: &'a [u8], owner: i32, key: u16) -> VarPayload<'a> {
        let Some(&offset) = self.entries.get(&(owner, key)) else {
            return VarPayload::Absent;
        };
        let Some(length) = read_u32(data, offset).map(|value| value as usize) else {
            return VarPayload::Truncated { offset };
        };
        let Some(start) = offset.checked_add(4) else {
            return VarPayload::Truncated { offset };
        };
        let Some(end) = start.checked_add(length) else {
            return VarPayload::Truncated { offset };
        };
        data.get(start..end)
            .map(VarPayload::Value)
            .unwrap_or(VarPayload::Truncated { offset })
    }

    /// The distinct payload types stored for one owner, in ascending order.
    pub(crate) fn keys(&self, owner: i32) -> Vec<u16> {
        let mut keys: Vec<u16> = self
            .entries
            .range((owner, 0)..=(owner, u16::MAX))
            .map(|(&(_, key), _)| key)
            .collect();
        keys.dedup();
        keys
    }

    pub(crate) fn contains_owner(&self, owner: i32) -> bool {
        self.entries
            .range((owner, 0)..=(owner, u16::MAX))
            .next()
            .is_some()
    }
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_meta_uses_physical_count() {
        let mut bytes = vec![0; 16 + 20];
        bytes[0..4].copy_from_slice(&MAGIC.to_le_bytes());
        bytes[8..12].copy_from_slice(&99u32.to_le_bytes());
        let meta = FixedMeta::parse(&bytes, 10).unwrap();
        assert_eq!(meta.declared_count, 99);
        assert_eq!(meta.rows.len(), 2);
    }

    #[test]
    fn var_meta_keeps_last_duplicate() {
        let mut bytes = vec![0; 24 + 24];
        bytes[8..12].copy_from_slice(&2u32.to_le_bytes());
        for (index, offset) in [4u32, 12].into_iter().enumerate() {
            let at = 24 + index * 12;
            bytes[at..at + 4].copy_from_slice(&7i32.to_le_bytes());
            bytes[at + 4..at + 8].copy_from_slice(&offset.to_le_bytes());
            bytes[at + 8..at + 10].copy_from_slice(&3u16.to_le_bytes());
        }
        let meta = VarMeta::parse(&bytes).unwrap();
        let mut data = vec![0; 20];
        data[12..16].copy_from_slice(&1u32.to_le_bytes());
        data[16] = 42;
        assert_eq!(meta.payload(&data, 7, 3), Some(&[42][..]));
    }

    #[test]
    fn declared_var_count_cannot_drive_allocation() {
        let mut bytes = vec![0; 24];
        bytes[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        let meta = VarMeta::parse(&bytes).unwrap();
        assert!(meta.entries.is_empty());
    }

    #[test]
    fn addressed_truncated_payload_is_distinct_from_absence() {
        let mut bytes = vec![0; 36];
        bytes[8..12].copy_from_slice(&1u32.to_le_bytes());
        bytes[24..28].copy_from_slice(&7i32.to_le_bytes());
        bytes[28..32].copy_from_slice(&4u32.to_le_bytes());
        bytes[32..34].copy_from_slice(&3u16.to_le_bytes());
        let meta = VarMeta::parse(&bytes).unwrap();
        assert!(matches!(
            meta.payload_state(&[0; 6], 7, 3),
            VarPayload::Truncated { offset: 4 }
        ));
        assert!(matches!(
            meta.payload_state(&[0; 6], 7, 4),
            VarPayload::Absent
        ));
    }
}

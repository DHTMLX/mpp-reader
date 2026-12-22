use crate::domain::ProjectProperties;
use std::collections::BTreeMap;

const VT_I2: u32 = 2;
const VT_LPSTR: u32 = 30;
const VT_LPWSTR: u32 = 31;

#[derive(Default)]
pub(crate) struct DocumentMetadata {
    pub(crate) title: Option<String>,
    pub(crate) subject: Option<String>,
    pub(crate) author: Option<String>,
    pub(crate) manager: Option<String>,
    pub(crate) company: Option<String>,
}

impl DocumentMetadata {
    pub(crate) fn apply(self, target: &mut ProjectProperties) {
        replace_if_present(&mut target.title, self.title);
        replace_if_present(&mut target.subject, self.subject);
        replace_if_present(&mut target.author, self.author);
        replace_if_present(&mut target.manager, self.manager);
        replace_if_present(&mut target.company, self.company);
    }
}

pub(crate) fn summary(bytes: &[u8]) -> Result<DocumentMetadata, String> {
    let properties = PropertySet::parse(bytes)?;
    Ok(DocumentMetadata {
        title: properties.text(2)?,
        subject: properties.text(3)?,
        author: properties.text(4)?,
        ..DocumentMetadata::default()
    })
}

pub(crate) fn document_summary(bytes: &[u8]) -> Result<DocumentMetadata, String> {
    let properties = PropertySet::parse(bytes)?;
    Ok(DocumentMetadata {
        manager: properties.text(14)?,
        company: properties.text(15)?,
        ..DocumentMetadata::default()
    })
}

fn replace_if_present(target: &mut Option<String>, source: Option<String>) {
    if source.as_ref().is_some_and(|value| !value.is_empty()) {
        *target = source;
    }
}

struct PropertySet<'a> {
    bytes: &'a [u8],
    section_end: usize,
    offsets: BTreeMap<u32, usize>,
    code_page: u16,
}

impl<'a> PropertySet<'a> {
    fn parse(bytes: &'a [u8]) -> Result<Self, String> {
        if read_u16(bytes, 0) != Some(0xfffe) || bytes.len() < 48 {
            return Err("property-set header is invalid or truncated".into());
        }
        let section_count = read_u32(bytes, 24).ok_or("property-set section count is absent")?;
        if section_count == 0 {
            return Err("property set contains no sections".into());
        }
        let descriptors_end = 28usize
            .checked_add(
                usize::try_from(section_count)
                    .map_err(|_| "property-set section count does not fit this platform")?
                    .checked_mul(20)
                    .ok_or("property-set descriptor size overflow")?,
            )
            .ok_or("property-set descriptor size overflow")?;
        if descriptors_end > bytes.len() {
            return Err("property-set section descriptors are truncated".into());
        }
        let section_start = usize::try_from(
            read_u32(bytes, 44).ok_or("property-set first section offset is absent")?,
        )
        .map_err(|_| "property-set section offset does not fit this platform")?;
        if section_start < descriptors_end {
            return Err("property-set section overlaps its descriptors".into());
        }
        let section_size = usize::try_from(
            read_u32(bytes, section_start).ok_or("property-set section header is truncated")?,
        )
        .map_err(|_| "property-set section size does not fit this platform")?;
        let section_end = section_start
            .checked_add(section_size)
            .ok_or("property-set section size overflow")?;
        if section_size < 8 || section_end > bytes.len() {
            return Err("property-set section exceeds its stream".into());
        }
        let count = usize::try_from(
            read_u32(bytes, section_start + 4).ok_or("property-set property count is absent")?,
        )
        .map_err(|_| "property-set property count does not fit this platform")?;
        if count > (section_size - 8) / 8 {
            return Err("property-set property table is truncated".into());
        }
        let mut offsets = BTreeMap::new();
        for index in 0..count {
            let at = section_start + 8 + index * 8;
            let id = read_u32(bytes, at).ok_or("property-set property ID is truncated")?;
            let relative = usize::try_from(
                read_u32(bytes, at + 4).ok_or("property-set property offset is truncated")?,
            )
            .map_err(|_| "property-set property offset does not fit this platform")?;
            let absolute = section_start
                .checked_add(relative)
                .ok_or("property-set property offset overflow")?;
            if absolute > section_end.saturating_sub(4) {
                return Err("property-set property lies outside its section".into());
            }
            offsets.insert(id, absolute);
        }
        let code_page = offsets
            .get(&1)
            .and_then(|offset| {
                (read_u32(bytes, *offset) == Some(VT_I2))
                    .then(|| read_u16(bytes, *offset + 4))
                    .flatten()
            })
            .unwrap_or(1252);
        Ok(Self {
            bytes,
            section_end,
            offsets,
            code_page,
        })
    }

    fn text(&self, id: u32) -> Result<Option<String>, String> {
        let Some(&offset) = self.offsets.get(&id) else {
            return Ok(None);
        };
        let value_type = read_u32(self.bytes, offset)
            .ok_or_else(|| format!("document property {id} has a truncated type"))?;
        match value_type {
            VT_LPSTR => {
                let length = usize::try_from(
                    read_u32(self.bytes, offset + 4)
                        .ok_or_else(|| format!("document property {id} has no string length"))?,
                )
                .map_err(|_| format!("document property {id} length does not fit this platform"))?;
                let start = offset
                    .checked_add(8)
                    .ok_or_else(|| format!("document property {id} offset overflow"))?;
                let end = start
                    .checked_add(length)
                    .ok_or_else(|| format!("document property {id} length overflow"))?;
                if end > self.section_end {
                    return Err(format!("document property {id} exceeds its section"));
                }
                let raw = self
                    .bytes
                    .get(start..end)
                    .ok_or_else(|| format!("document property {id} is truncated"))?;
                let length = raw
                    .iter()
                    .rposition(|byte| *byte != 0)
                    .map_or(0, |index| index + 1);
                let raw = &raw[..length];
                Ok(Some(decode_code_page(raw, self.code_page)))
            }
            VT_LPWSTR => {
                let words = usize::try_from(
                    read_u32(self.bytes, offset + 4)
                        .ok_or_else(|| format!("document property {id} has no string length"))?,
                )
                .map_err(|_| format!("document property {id} length does not fit this platform"))?;
                let length = words
                    .checked_mul(2)
                    .ok_or_else(|| format!("document property {id} length overflow"))?;
                let start = offset
                    .checked_add(8)
                    .ok_or_else(|| format!("document property {id} offset overflow"))?;
                let end = start
                    .checked_add(length)
                    .ok_or_else(|| format!("document property {id} length overflow"))?;
                if end > self.section_end {
                    return Err(format!("document property {id} exceeds its section"));
                }
                let raw = self
                    .bytes
                    .get(start..end)
                    .ok_or_else(|| format!("document property {id} is truncated"))?;
                let mut words: Vec<u16> = raw
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| u16::from_le_bytes(*pair))
                    .collect();
                while words.last() == Some(&0) {
                    words.pop();
                }
                Ok(Some(String::from_utf16_lossy(&words)))
            }
            _ => Ok(None),
        }
    }
}

fn decode_code_page(bytes: &[u8], code_page: u16) -> String {
    if code_page == 1200 {
        let words = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair));
        return String::from_utf16_lossy(&words.collect::<Vec<_>>());
    }
    let label: &[u8] = match code_page {
        874 => b"windows-874",
        932 => b"shift_jis",
        936 => b"gbk",
        949 => b"euc-kr",
        950 => b"big5",
        1250 => b"windows-1250",
        1251 => b"windows-1251",
        1252 | 0 => b"windows-1252",
        1253 => b"windows-1253",
        1254 => b"windows-1254",
        1255 => b"windows-1255",
        1256 => b"windows-1256",
        1257 => b"windows-1257",
        1258 => b"windows-1258",
        65001 => b"utf-8",
        _ => return String::from_utf8_lossy(bytes).into_owned(),
    };
    encoding_rs::Encoding::for_label(label)
        .map(|encoding| encoding.decode(bytes).0.into_owned())
        .unwrap_or_else(|| String::from_utf8_lossy(bytes).into_owned())
}

fn read_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        bytes.get(offset..offset.checked_add(2)?)?.try_into().ok()?,
    ))
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset.checked_add(4)?)?.try_into().ok()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_ansi_and_unicode_document_properties() {
        let summary = property_set(&[
            (2, Encoded::Ansi(b"R\xe9sum\xe9 \x80")),
            (3, Encoded::Wide("Plan")),
        ]);
        let metadata = super::summary(&summary).unwrap();
        assert_eq!(metadata.title.as_deref(), Some("Résumé €"));
        assert_eq!(metadata.subject.as_deref(), Some("Plan"));
    }

    #[test]
    fn standard_metadata_replaces_only_nonempty_fallbacks() {
        let mut target = ProjectProperties {
            title: Some("fallback".into()),
            subject: Some("kept".into()),
            ..ProjectProperties::default()
        };
        DocumentMetadata {
            title: Some("standard".into()),
            subject: Some(String::new()),
            ..DocumentMetadata::default()
        }
        .apply(&mut target);
        assert_eq!(target.title.as_deref(), Some("standard"));
        assert_eq!(target.subject.as_deref(), Some("kept"));
    }

    #[test]
    fn decodes_non_latin_windows_code_pages() {
        assert_eq!(decode_code_page(b"Za\xbf\xf3\xb3\xe6", 1250), "Zażółć");
    }

    enum Encoded<'a> {
        Ansi(&'a [u8]),
        Wide(&'a str),
    }

    fn property_set(properties: &[(u32, Encoded<'_>)]) -> Vec<u8> {
        let count = properties.len() + 1;
        let section_start = 48usize;
        let values_start = 8 + count * 8;
        let mut section = vec![0; values_start];
        section[4..8].copy_from_slice(&(count as u32).to_le_bytes());
        let mut entries = vec![(
            1u32,
            [
                VT_I2.to_le_bytes().as_slice(),
                &1252u16.to_le_bytes(),
                &[0, 0],
            ]
            .concat(),
        )];
        for (id, value) in properties {
            let encoded = match value {
                Encoded::Ansi(raw) => [
                    VT_LPSTR.to_le_bytes().as_slice(),
                    &u32::try_from(raw.len() + 1).unwrap().to_le_bytes(),
                    *raw,
                    &[0],
                ]
                .concat(),
                Encoded::Wide(value) => {
                    let words: Vec<u16> = value.encode_utf16().chain([0]).collect();
                    let mut encoded = Vec::new();
                    encoded.extend_from_slice(&VT_LPWSTR.to_le_bytes());
                    encoded.extend_from_slice(&u32::try_from(words.len()).unwrap().to_le_bytes());
                    for word in words {
                        encoded.extend_from_slice(&word.to_le_bytes());
                    }
                    encoded
                }
            };
            entries.push((*id, encoded));
        }
        for (index, (id, value)) in entries.into_iter().enumerate() {
            let at = 8 + index * 8;
            let value_offset = section.len() as u32;
            section[at..at + 4].copy_from_slice(&id.to_le_bytes());
            section[at + 4..at + 8].copy_from_slice(&value_offset.to_le_bytes());
            section.extend_from_slice(&value);
        }
        let section_size = section.len() as u32;
        section[0..4].copy_from_slice(&section_size.to_le_bytes());

        let mut bytes = vec![0; section_start];
        bytes[0..2].copy_from_slice(&0xfffeu16.to_le_bytes());
        bytes[24..28].copy_from_slice(&1u32.to_le_bytes());
        bytes[44..48].copy_from_slice(&(section_start as u32).to_le_bytes());
        bytes.extend_from_slice(&section);
        bytes
    }
}

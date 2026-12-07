#[derive(Debug)]
pub(crate) struct Identity {
    pub(crate) application: String,
    pub(crate) version: Option<u32>,
    pub(crate) format: Option<String>,
    pub(crate) format_identity: Option<String>,
}

pub(crate) fn parse(bytes: &[u8]) -> Option<Identity> {
    let mut offset = 28usize;
    let application = string(bytes, &mut offset)?;
    let format_identity = string(bytes, &mut offset)?;
    let _class = string(bytes, &mut offset)?;
    let format = matches!(
        format_identity.as_str(),
        "MSProject.MPP14" | "MSProject.MPT14" | "MSProject.GLOBAL14"
    )
    .then(|| format_identity.clone());
    let version = producer_version(&application);
    Some(Identity {
        application,
        version,
        format,
        format_identity: Some(format_identity),
    })
}

fn string(bytes: &[u8], offset: &mut usize) -> Option<String> {
    let length_end = offset.checked_add(4)?;
    let length = u32::from_le_bytes(bytes.get(*offset..length_end)?.try_into().ok()?) as usize;
    *offset += 4;
    if length == 0 || length > 1 << 20 {
        return None;
    }
    let raw = bytes.get(*offset..offset.checked_add(length)?)?;
    *offset += length;
    let raw = raw.strip_suffix(&[0]).unwrap_or(raw);
    Some(String::from_utf8_lossy(raw).into_owned())
}

fn producer_version(application: &str) -> Option<u32> {
    let before_minor = application.strip_suffix(".0")?;
    before_minor
        .rsplit(|character: char| character == '.' || character.is_ascii_whitespace())
        .next()?
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_documented_producer_separators() {
        assert_eq!(producer_version("Microsoft.Project 14.0"), Some(14));
        assert_eq!(producer_version("Microsoft.Project.16.0"), Some(16));
    }
}

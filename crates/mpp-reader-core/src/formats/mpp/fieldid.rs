#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FieldClass {
    Task,
    Resource,
    Assignment,
    Relation,
    Project,
    Unknown(u16),
}

pub(crate) fn class(id: u32) -> FieldClass {
    match id & 0xffff_0000 {
        0x0b40_0000 => FieldClass::Task,
        0x0c40_0000 => FieldClass::Resource,
        0x0f40_0000 => FieldClass::Assignment,
        0x0d40_0000 => FieldClass::Relation,
        0x0b60_0000 => FieldClass::Project,
        raw => FieldClass::Unknown((raw >> 16) as u16),
    }
}

#[allow(dead_code)]
pub(crate) fn enterprise_ordinal(id: u32) -> Option<u16> {
    matches!(
        class(id),
        FieldClass::Task | FieldClass::Resource | FieldClass::Assignment
    )
    .then_some(id as u16)
    .filter(|low| low & 0x8000 != 0)
    .map(|low| (low & 0x0fff) + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn splits_field_class_and_enterprise_ordinal() {
        assert_eq!(class(0x0b40_0056), FieldClass::Task);
        assert_eq!(enterprise_ordinal(0x0b40_8000), Some(1));
        assert_eq!(enterprise_ordinal(0x0b60_8000), None);
    }
}

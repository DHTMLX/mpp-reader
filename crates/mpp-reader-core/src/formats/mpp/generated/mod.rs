#[derive(Clone, Copy)]
pub(crate) struct PropertyKey {
    pub(crate) name: &'static str,
    pub(crate) key: u32,
}
/// An Appendix C variable-key substitution. Runtime field maps have no
/// substitution hook yet (`mpp-14.md` §5.6), and the fallback maps keep their
/// own keys; the table only names an unaddressed variable key in a diagnostic.
#[derive(Clone, Copy)]
pub(crate) struct VariableSubstitution {
    pub(crate) entity: &'static str,
    pub(crate) field: &'static str,
    pub(crate) key: u16,
}
#[derive(Clone, Copy)]
pub(crate) struct GeneratedField {
    pub(crate) name: &'static str,
    pub(crate) data_type: &'static str,
    pub(crate) units_field: Option<&'static str>,
    pub(crate) id: u32,
    pub(crate) storage: GeneratedStorage,
}
#[derive(Clone, Copy)]
pub(crate) enum GeneratedStorage {
    Fixed { block: u8, offset: usize },
    Var { key: u16 },
}

#[rustfmt::skip]
mod appendices;
pub(crate) use appendices::*;

pub(crate) fn property_key(name: &str) -> Option<u32> {
    PROPERTY_KEYS
        .iter()
        .find(|entry| entry.name == name)
        .map(|entry| entry.key)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn generated_registry_has_normative_counts() {
        assert_eq!(PROPERTY_KEYS.len(), 94);
        assert_eq!(VARIABLE_SUBSTITUTIONS.len(), 30);
        assert_eq!(
            TASK_FIELDS.len() + RESOURCE_FIELDS.len() + ASSIGNMENT_FIELDS.len(),
            1324
        );
        assert_eq!(
            PROPERTY_KEYS
                .iter()
                .find(|entry| entry.name == "TASK_FIELD_MAP")
                .map(|entry| entry.key),
            Some(131092)
        );
        assert!(VARIABLE_SUBSTITUTIONS
            .iter()
            .any(|entry| entry.entity == "Assignment"
                && entry.field == "Cost1"
                && entry.key == 16414));
    }
}

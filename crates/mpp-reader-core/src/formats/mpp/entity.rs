use super::fieldid::FieldClass;
use super::generated::{GeneratedField, ASSIGNMENT_FIELDS, RESOURCE_FIELDS, TASK_FIELDS};
use crate::domain::{AssignmentId, ResourceId, TaskId};
use crate::EntityRef;

/// The entity tables this reader decodes through the generic field-map path.
///
/// Calendars and relations are absent on purpose: `mpp-14.md` §7 and §10 give
/// them fixed record layouts with no field map, so they have no descriptor
/// registry to select.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Entity {
    Task,
    Resource,
    Assignment,
}

impl Entity {
    pub(crate) fn storage(self) -> &'static str {
        match self {
            Self::Task => "   114/TBkndTask",
            Self::Resource => "   114/TBkndRsc",
            Self::Assignment => "   114/TBkndAssn",
        }
    }

    /// Field-map property keys in the order `mpp-14.md` §5.6 tries them.
    pub(crate) fn field_map_keys(self) -> &'static [&'static str] {
        match self {
            Self::Task => &["TASK_FIELD_MAP", "TASK_FIELD_MAP2"],
            Self::Resource => &["RESOURCE_FIELD_MAP", "RESOURCE_FIELD_MAP2"],
            Self::Assignment => &["ASSIGNMENT_FIELD_MAP", "ASSIGNMENT_FIELD_MAP2"],
        }
    }

    pub(crate) fn fallback_fields(self) -> &'static [GeneratedField] {
        match self {
            Self::Task => TASK_FIELDS,
            Self::Resource => RESOURCE_FIELDS,
            Self::Assignment => ASSIGNMENT_FIELDS,
        }
    }

    pub(crate) fn class(self) -> FieldClass {
        match self {
            Self::Task => FieldClass::Task,
            Self::Resource => FieldClass::Resource,
            Self::Assignment => FieldClass::Assignment,
        }
    }

    pub(crate) fn reference(self, id: i32) -> EntityRef {
        match self {
            Self::Task => EntityRef::Task(TaskId(id)),
            Self::Resource => EntityRef::Resource(ResourceId(id)),
            Self::Assignment => EntityRef::Assignment(AssignmentId(id)),
        }
    }

    /// The human-readable noun used in diagnostics.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Resource => "resource",
            Self::Assignment => "assignment",
        }
    }
}

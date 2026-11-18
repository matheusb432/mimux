use crate::RecordKindName;

/// What a join or an import does with a kind's records the boxes hold differently.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum RecordKindMerge {
    /// The source's records replace the copy's, and the copy deletes those the source lacks.
    Replaced,
    /// Every box holds these records, such as built-ins and settings: the source's replace the
    /// copy's, and the copy deletes none.
    Fixed,
    /// Both boxes keep their own records and take each other's, such as paired devices.
    Union,
}

/// A record kind a module registers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecordKindSpec {
    pub name: RecordKindName,
    pub merge: RecordKindMerge,
}

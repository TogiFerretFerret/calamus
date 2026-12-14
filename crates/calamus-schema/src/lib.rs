//! Minimal typed schema metadata. Record encoding is deliberately separate.

use std::collections::BTreeSet;

pub trait Record {
    const NAME: &'static str;
    fn fields() -> Vec<Field> { Vec::new() }
    fn field(&self, _name: &str) -> Option<Scalar> { None }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FieldType {
    Bool,
    U64,
    I64,
    F64,
    String,
    Bytes,
    U128,
    I128,
    Uuid,
    Timestamp,
    Enum,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Field {
    pub name: String,
    pub kind: FieldType,
    pub nullable: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Index {
    pub name: String,
    pub fields: Vec<String>,
    pub unique: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Schema {
    pub name: String,
    pub fields: Vec<Field>,
    pub indexes: Vec<Index>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SchemaError {
    EmptyName,
    DuplicateField,
    DuplicateIndex,
    EmptyIndex,
    UnknownField,
    RepeatedIndexField,
}

impl Schema {
    pub fn validate(&self) -> Result<(), SchemaError> {
        if self.name.is_empty() {
            return Err(SchemaError::EmptyName);
        }
        let mut fields = BTreeSet::new();
        for field in &self.fields {
            if field.name.is_empty() {
                return Err(SchemaError::EmptyName);
            }
            if !fields.insert(field.name.as_str()) {
                return Err(SchemaError::DuplicateField);
            }
        }
        let mut indexes = BTreeSet::new();
        for index in &self.indexes {
            if index.name.is_empty() {
                return Err(SchemaError::EmptyName);
            }
            if !indexes.insert(index.name.as_str()) {
                return Err(SchemaError::DuplicateIndex);
            }
            if index.fields.is_empty() {
                return Err(SchemaError::EmptyIndex);
            }
            let mut seen = BTreeSet::new();
            for field in &index.fields {
                if !fields.contains(field.as_str()) {
                    return Err(SchemaError::UnknownField);
                }
                if !seen.insert(field.as_str()) {
                    return Err(SchemaError::RepeatedIndexField);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_index_fields() {
        let mut schema = Schema {
            name: "assignment".into(),
            fields: vec![Field { name: "due".into(), kind: FieldType::I64, nullable: false }],
            indexes: vec![Index { name: "by_due".into(), fields: vec!["due".into()], unique: false }],
        };
        assert_eq!(schema.validate(), Ok(()));
        schema.indexes[0].fields.push("missing".into());
        assert_eq!(schema.validate(), Err(SchemaError::UnknownField));
    }
}

mod scalar;
pub use scalar::{Scalar, FieldValue, FieldRef, Uuid, Timestamp, EnumNumber, OptionalRecord};

//! Before and after values for the fields a deployment or repository edit changes.

use piqueld_client::ManifestChange;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// A nested field or a position in an ordered list.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Part {
    /// An object member, including user-defined names.
    Key(String),
    /// A one-based list position.
    Item(usize),
}

/// A changed value within a manifest field. A missing side means added or removed.
#[derive(Debug, PartialEq, Eq)]
pub struct ChangeDisplay {
    /// The path within the field, empty for a scalar.
    pub label: String,
    /// The previous value, absent for additions.
    pub before: Option<String>,
    /// The new value, absent for removals.
    pub after: Option<String>,
}

impl ChangeDisplay {
    /// Returns the changed field or its changed nested values, paired by key and list position.
    #[must_use]
    pub fn of(change: &ManifestChange) -> Vec<Self> {
        let before = Self::fields(change.before.as_deref());
        let after = Self::fields(change.after.as_deref());
        before
            .keys()
            .chain(after.keys())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter_map(|path| {
                let old = before.get(path);
                let new = after.get(path);
                if !path.is_empty() && old == new {
                    return None;
                }
                let label = path
                    .iter()
                    .map(|part| match part {
                        Part::Key(key) => key.clone(),
                        Part::Item(position) => format!("#{position}"),
                    })
                    .collect::<Vec<_>>()
                    .join(" / ");
                Some(Self {
                    label,
                    before: old.map(Self::display),
                    after: new.map(Self::display),
                })
            })
            .collect()
    }

    /// Reads only structured values as JSON. Top-level strings arrive unquoted.
    fn fields(text: Option<&str>) -> BTreeMap<Vec<Part>, Value> {
        let mut fields = BTreeMap::new();
        if let Some(text) = text {
            let value = match serde_json::from_str(text) {
                Ok(value @ (Value::Object(_) | Value::Array(_))) => value,
                _ => Value::String(text.to_owned()),
            };
            Self::collect(&mut fields, &mut Vec::new(), value);
        }
        fields
    }

    /// Records each leaf of a structured value under its full path.
    fn collect(fields: &mut BTreeMap<Vec<Part>, Value>, path: &mut Vec<Part>, value: Value) {
        match value {
            Value::Object(object) if !object.is_empty() => {
                for (key, value) in object {
                    path.push(Part::Key(key));
                    Self::collect(fields, path, value);
                    path.pop();
                }
            }
            Value::Array(array) if !array.is_empty() => {
                for (index, value) in array.into_iter().enumerate() {
                    path.push(Part::Item(index + 1));
                    Self::collect(fields, path, value);
                    path.pop();
                }
            }
            leaf => {
                fields.insert(path.clone(), leaf);
            }
        }
    }

    /// A leaf without serialization punctuation.
    fn display(value: &Value) -> String {
        match value {
            Value::Array(_) => "Empty list".into(),
            Value::Object(_) => "Empty map".into(),
            Value::String(text) if text.is_empty() => "Empty string".into(),
            Value::String(text) => text.clone(),
            Value::Null => "Unset".into(),
            Value::Bool(_) | Value::Number(_) => value.to_string(),
        }
    }
}

#[cfg(test)]
mod tests;

//! Before and after values for the fields a deployment or repository edit changes.

use piqueld_client::ManifestChange;
use serde_json::Value;
use std::collections::BTreeSet;

/// A changed value within a manifest field.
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
    /// Returns the changed field or its changed nested values, preserving literal variable text.
    #[must_use]
    pub fn of(change: &ManifestChange) -> Vec<Self> {
        let field = change.field.as_str();
        let literal = field.starts_with("variables.")
            || (field.starts_with("environments.")
                && (field.contains(".variables.")
                    || field.ends_with(".branch")
                    || field.ends_with(".promote_from")))
            || (field.starts_with("jobs.") && field.ends_with(".service"));
        let parse = |text: &str| {
            if text == "<redacted>"
                && matches!(
                    field.rsplit('.').next(),
                    Some("environment" | "command" | "arguments" | "healthcheck")
                )
            {
                return Value::String("Value hidden".into());
            }
            if !literal {
                if text == "null" {
                    return Value::Null;
                }
                if let Ok(value @ (Value::Object(_) | Value::Array(_))) = serde_json::from_str(text)
                {
                    return value;
                }
            }
            Value::String(text.to_owned())
        };
        let before = change.before.as_deref().map(parse);
        let after = change.after.as_deref().map(parse);
        let mut rows = Vec::new();
        Self::compare(&mut rows, String::new(), before.as_ref(), after.as_ref());
        rows
    }

    /// Appends changed leaves under `label`, matching object members by name.
    fn compare(rows: &mut Vec<Self>, label: String, before: Option<&Value>, after: Option<&Value>) {
        if !label.is_empty() && before == after {
            return;
        }
        if let (Some(a), Some(b)) = (before, after)
            && !a.is_null()
            && !b.is_null()
            && (a.is_object() != b.is_object() || a.is_array() != b.is_array())
        {
            Self::compare(rows, label.clone(), before, None);
            Self::compare(rows, label, None, after);
            return;
        }
        let child = |key: &str| {
            if label.is_empty() {
                key.to_owned()
            } else {
                format!("{label} / {key}")
            }
        };
        let keys = [before, after]
            .into_iter()
            .flatten()
            .filter_map(Value::as_object)
            .flat_map(|map| map.keys())
            .collect::<BTreeSet<_>>();
        if !keys.is_empty() {
            for key in keys {
                Self::compare(
                    rows,
                    child(key),
                    before.and_then(|v| v.get(key)),
                    after.and_then(|v| v.get(key)),
                );
            }
            return;
        }
        let old = before
            .and_then(Value::as_array)
            .map_or_default(Vec::as_slice);
        let new = after
            .and_then(Value::as_array)
            .map_or_default(Vec::as_slice);
        if !old.is_empty() || !new.is_empty() {
            let (mut i, mut j) = (0, 0);
            while i < old.len() || j < new.len() {
                let (mut left, mut right) = (old.get(i), new.get(j));
                if let (Some(a), Some(b)) = (left, right)
                    && a != b
                {
                    if old[i + 1..].contains(b) {
                        right = None;
                    } else if new[j + 1..].contains(a) {
                        left = None;
                    }
                }
                let position = if right.is_some() { j + 1 } else { i + 1 };
                Self::compare(rows, child(&format!("#{position}")), left, right);
                i += usize::from(left.is_some());
                j += usize::from(right.is_some());
            }
            return;
        }
        rows.push(Self {
            label,
            before: before.map(Self::display),
            after: after.map(Self::display),
        });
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

//! A calculated table of stats, by PoB's output names.

use std::collections::BTreeMap;

use pob_calc::env::{Output, OutputValue};

/// One stat's value.
#[derive(Debug, Clone, PartialEq)]
pub enum StatValue {
    Num(f64),
    Bool(bool),
    /// The few outputs that are text, such as "Cannot fork". They can hold PoB's colour codes.
    Text(String),
}

/// JSON has no infinity, so it is written as `"inf"` or `"-inf"`; "not a number" is `null`.
impl serde::Serialize for StatValue {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            StatValue::Num(n) if n.is_nan() => s.serialize_none(),
            StatValue::Num(n) if n.is_infinite() => {
                s.serialize_str(if *n > 0.0 { "inf" } else { "-inf" })
            }
            StatValue::Num(n) => s.serialize_f64(*n),
            StatValue::Bool(b) => s.serialize_bool(*b),
            StatValue::Text(t) => s.serialize_str(t),
        }
    }
}

/// Stats by PoB's output names, in alphabetical order. A stat the build doesn't have is absent.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
// `transparent`: written as the map itself, without a wrapper around it.
#[serde(transparent)]
pub struct Stats(BTreeMap<String, StatValue>);

impl Stats {
    pub(crate) fn from_output(output: &Output) -> Stats {
        let value = |v: &OutputValue| match v {
            OutputValue::Num(n) => StatValue::Num(*n),
            OutputValue::Bool(b) => StatValue::Bool(*b),
            OutputValue::Str(s) => StatValue::Text(s.clone()),
        };
        Stats(output.iter().map(|(k, v)| (k.clone(), value(v))).collect())
    }

    pub fn get(&self, name: &str) -> Option<&StatValue> {
        self.0.get(name)
    }

    /// A stat that is a number. `None` if it's absent or something else.
    pub fn num(&self, name: &str) -> Option<f64> {
        match self.get(name) {
            Some(StatValue::Num(n)) => Some(*n),
            _ => None,
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &StatValue)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v))
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_writes_numbers_it_has_no_form_for() {
        let values = [
            StatValue::Num(1.5),
            StatValue::Num(f64::INFINITY),
            StatValue::Num(f64::NEG_INFINITY),
            StatValue::Num(f64::NAN),
            StatValue::Bool(true),
        ];
        assert_eq!(serde_json::to_string(&values).unwrap(), r#"[1.5,"inf","-inf",null,true]"#);
    }
}

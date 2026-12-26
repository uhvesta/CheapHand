//! Reading JSON that others wrote: what is missing or of another kind reads as empty.

use serde_json::Value;

pub(crate) trait Json {
    fn text(&self, key: &str) -> &str;
    fn num(&self, key: &str) -> u64;
    fn flag(&self, key: &str) -> bool;
    fn at(&self, key: &str) -> &Value;
    fn list(&self, key: &str) -> &[Value];
    fn texts(&self, key: &str) -> Vec<String>;
    /// The same with each member as it is meant: some models write a list or an object as a text.
    fn unpacked(&self) -> Value;
    /// The members of the object under `key`.
    fn members(&self, key: &str) -> impl Iterator<Item = (&String, &Value)>;
}

impl Json for Value {
    fn text(&self, key: &str) -> &str {
        self.at(key).as_str().unwrap_or_default()
    }

    fn num(&self, key: &str) -> u64 {
        let v = self.at(key);
        // A whole number may be written as `3.0`.
        v.as_u64()
            .or_else(|| v.as_f64().filter(|f| *f >= 0.0).map(|f| f as u64))
            .unwrap_or_default()
    }

    fn flag(&self, key: &str) -> bool {
        self.at(key).as_bool().unwrap_or_default()
    }

    fn at(&self, key: &str) -> &Value {
        self.get(key).unwrap_or(&Value::Null)
    }

    fn list(&self, key: &str) -> &[Value] {
        self.at(key)
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    fn texts(&self, key: &str) -> Vec<String> {
        self.list(key)
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect()
    }

    fn unpacked(&self) -> Value {
        let mut out = self.clone();
        for v in out.as_object_mut().into_iter().flat_map(|o| o.values_mut()) {
            let text = v.as_str().map(str::trim);
            let whole = text.filter(|t| t.starts_with(['[', '{']));
            let read = whole.and_then(|t| serde_json::from_str::<Value>(t).ok());
            if let Some(read) = read {
                *v = read;
            }
        }
        out
    }

    fn members(&self, key: &str) -> impl Iterator<Item = (&String, &Value)> {
        self.at(key).as_object().into_iter().flatten()
    }
}

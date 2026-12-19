//! Workbench settings revisions follow actual authoritative snapshots, never drafts.
use serde_json::Value;

#[derive(Default)]
pub struct Revision {
    current: u64,
    snapshot: Value,
}

impl Revision {
    pub fn record(&mut self, snapshot: Value) -> bool {
        if self.current > 0 && self.snapshot == snapshot {
            return false;
        }
        self.current = self.current.checked_add(1).expect("settings revision exhausted");
        self.snapshot = snapshot;
        true
    }

    pub fn value(&self) -> u64 {
        self.current
    }

    pub fn published(&self) -> &Value {
        &self.snapshot
    }

    pub fn matches(&self, revision: &Value) -> bool {
        self.current > 0 && revision.as_u64() == Some(self.current)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rejects_uninitialized_invalid_and_stale_revisions_after_either_writer() {
        let mut first = Revision::default();
        assert!(!first.matches(&json!(0)));
        assert!(first.record(json!({"opacity": 100, "text": 100})));
        assert_eq!(first.published()["opacity"], 100);
        let base = first.value();
        assert!(first.matches(&json!(base)));
        assert!(!first.record(json!({"opacity": 100, "text": 100})));
        assert!(!first.matches(&json!(base.to_string())));
        assert!(!first.matches(&Value::Null));
        assert!(first.record(json!({"opacity": 80, "text": 100})));
        assert!(!first.matches(&json!(base)), "do not overwrite the same setting");
        let newest = first.value();
        assert!(first.matches(&json!(newest)));
        assert!(first.record(json!({"opacity": 80, "text": 110})));
        assert!(!first.matches(&json!(newest)), "legacy also refuses updates to different settings");
        assert!(first.matches(&json!(first.value())));
    }
}

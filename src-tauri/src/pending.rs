use std::{collections::HashMap, sync::Mutex};

/// İkinci kopyadan gelen, arayüzün henüz almadığı yollar.
pub struct PendingPaths(Mutex<HashMap<String, Vec<String>>>);

impl PendingPaths {
    pub fn new() -> PendingPaths {
        PendingPaths(Mutex::default())
    }
    pub fn push(&self, label: &str, path: String) {
        self.extend(label, [path]);
    }
    pub fn take(&self, label: &str) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(label)
            .unwrap_or_default()
    }
    pub fn move_all(&self, from: &str, to: &str) -> bool {
        let mut paths = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(queue) = paths.remove(from) {
            paths.entry(to.to_owned()).or_default().extend(queue);
            true
        } else {
            false
        }
    }
    pub(crate) fn extend(&self, label: &str, queue: impl IntoIterator<Item = String>) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(label.to_owned())
            .or_default()
            .extend(queue);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pending_is_per_window() {
        let p = PendingPaths::new();
        p.push("main", "a".into());
        p.push("w2", "b".into());
        p.push("main", "c".into());
        assert_eq!(p.take("main"), ["a", "c"]);
        assert!(p.take("main").is_empty());
        assert_eq!(p.take("w2"), ["b"]);
    }
}

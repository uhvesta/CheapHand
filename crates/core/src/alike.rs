//! What many sessions have alike, such as the profiles and skills of a folder that they all work in.

use std::sync::{Arc, Mutex, PoisonError, Weak};

/// Keeps one of each for as long as somebody has it.
pub(crate) struct Alike<T>(Mutex<Vec<Weak<T>>>);

impl<T: PartialEq> Alike<T> {
    pub const fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }

    /// One that is equal to `new` and there already, or else that.
    pub fn one(&self, new: Arc<T>) -> Arc<T> {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mut found = None;
        all.retain(|w| {
            let Some(t) = w.upgrade() else { return false };
            if found.is_none() && (Arc::ptr_eq(&t, &new) || t == new) {
                found = Some(t);
            }
            true
        });
        found.unwrap_or_else(|| {
            all.push(Arc::downgrade(&new));
            new
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_ones_are_one_until_nobody_has_it() {
        let all = Alike::new();
        let a = all.one(Arc::new("a".to_owned()));
        let b = all.one(Arc::new("b".to_owned()));
        assert!(Arc::ptr_eq(&a, &all.one(Arc::new("a".to_owned()))));
        assert!(Arc::ptr_eq(&b, &all.one(b.clone())));
        assert_eq!(Arc::strong_count(&a), 1);
        drop(a);
        let _c = all.one(Arc::new("c".to_owned()));
        assert_eq!(all.0.lock().unwrap().len(), 2);
    }
}

//! Serde helpers for shared and interned values.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

// ---------------------------------------------------------------------------------------
// Serde helpers for shared tables
// ---------------------------------------------------------------------------------------

/// Serde for `Arc<T>` fields without serde's `rc` feature: the value is written in place
/// and read back into a fresh `Arc`.
pub(crate) mod serde_arc {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::sync::Arc;

    pub fn serialize<T: Serialize, S: Serializer>(value: &Arc<T>, s: S) -> Result<S::Ok, S::Error> {
        T::serialize(value, s)
    }

    pub fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Arc<T>, D::Error> {
        T::deserialize(d).map(Arc::new)
    }
}

/// Serde for `Option<Arc<T>>` fields.
pub(crate) mod serde_arc_opt {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::sync::Arc;

    pub fn serialize<T: Serialize, S: Serializer>(
        value: &Option<Arc<T>>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        value.as_deref().serialize(s)
    }

    pub fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<Arc<T>>, D::Error> {
        Option::<T>::deserialize(d).map(|v| v.map(Arc::new))
    }
}

/// `&'static str` fields (retail blueprint stems) read back from a snapshot go through a
/// process-wide intern table, so each distinct stem is leaked at most once.
pub(crate) mod serde_static_str {
    use std::collections::BTreeSet;
    use std::sync::{Mutex, OnceLock};

    pub(crate) fn intern(text: &str) -> &'static str {
        static TABLE: OnceLock<Mutex<BTreeSet<&'static str>>> = OnceLock::new();
        let table = TABLE.get_or_init(|| Mutex::new(BTreeSet::new()));
        let mut table = table
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(&known) = table.get(text) {
            return known;
        }
        let leaked: &'static str = Box::leak(text.to_owned().into_boxed_str());
        table.insert(leaked);
        leaked
    }
}

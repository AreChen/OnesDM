use rusqlite::types::ValueRef;
use sha2::{Digest, Sha256};

use super::{Result, Store, Task, decode_task};

/// A read-only desktop snapshot. Never keep a second copy of request headers
/// or cache unprotected task data in SQLite to speed up a refresh.
#[derive(Default)]
pub struct TaskHistory {
    tasks: Vec<Task>,
    fingerprints: Vec<[u8; 32]>,
}

impl std::ops::Deref for TaskHistory {
    type Target = Vec<Task>;

    fn deref(&self) -> &Self::Target {
        &self.tasks
    }
}

impl TaskHistory {
    /// Only changed rows need OS decryption and JSON decoding. Apply changes
    /// after reading the entire SQLite snapshot so a bad row cannot leave the
    /// search index pointing at a partially refreshed list.
    pub fn refresh(&mut self, store: &Store) -> Result<()> {
        let mut fingerprints = Vec::with_capacity(self.tasks.len());
        let mut changes = Vec::new();
        store.visit_tasks(false, |row| {
            let index = fingerprints.len();
            let stamp = fingerprint(row)?;
            if self.fingerprints.get(index) != Some(&stamp) {
                changes.push((index, decode_task(row)?));
            }
            fingerprints.push(stamp);
            Ok(())
        })?;
        self.tasks.truncate(fingerprints.len());
        for (index, task) in changes {
            if let Some(previous) = self.tasks.get_mut(index) {
                *previous = task;
            } else {
                self.tasks.push(task);
            }
        }
        self.fingerprints = fingerprints;
        Ok(())
    }
}

// Include every selected column, including the joined workspace and fields
// that can change without a state transition. Frame fields unambiguously.
fn fingerprint(row: &rusqlite::Row<'_>) -> rusqlite::Result<[u8; 32]> {
    let mut hash = Sha256::new();
    for column in 0..row.as_ref().column_count() {
        match row.get_ref(column)? {
            ValueRef::Null => hash.update([0]),
            ValueRef::Integer(value) => {
                hash.update([1]);
                hash.update(value.to_le_bytes());
            }
            ValueRef::Real(value) => {
                hash.update([2]);
                hash.update(value.to_le_bytes());
            }
            field @ (ValueRef::Text(bytes) | ValueRef::Blob(bytes)) => {
                hash.update([if matches!(field, ValueRef::Text(_)) {
                    3
                } else {
                    4
                }]);
                hash.update(bytes.len().to_le_bytes());
                hash.update(bytes);
            }
        }
    }
    Ok(hash.finalize().into())
}

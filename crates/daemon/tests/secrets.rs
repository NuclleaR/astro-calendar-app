//! T024: refresh tokens per Account.id in a SecretStore (research R5).

use astro_daemon::secrets::{MemorySecretStore, SecretError, SecretStore};

#[test]
fn save_load_replace_delete() {
    let store = MemorySecretStore::default();
    assert_eq!(store.load(1).unwrap(), None);
    store.save(1, "rt-1").unwrap();
    store.save(2, "rt-2").unwrap();
    assert_eq!(store.load(1).unwrap().as_deref(), Some("rt-1"));
    store.save(1, "rt-1b").unwrap();
    assert_eq!(store.load(1).unwrap().as_deref(), Some("rt-1b"));
    store.delete(1).unwrap();
    assert_eq!(store.load(1).unwrap(), None);
    assert_eq!(store.load(2).unwrap().as_deref(), Some("rt-2"));
    // Deleting a missing entry is not an error.
    store.delete(1).unwrap();
}

#[test]
fn an_unavailable_store_is_retryable() {
    let store = MemorySecretStore::unavailable();
    let err = store.load(1).unwrap_err();
    assert!(matches!(err, SecretError::Unavailable(_)));
    assert!(err.is_retryable());
    assert!(store.save(1, "x").unwrap_err().is_retryable());
}

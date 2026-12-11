//! Real OS keychain tests. They touch the user's keychain, so they only run when
//! FANOUT_KEYCHAIN_TEST is set:
//!   available   : a working keychain is expected (CI on macOS/Windows, Linux with gnome-keyring)
//!   unavailable : no keychain service; the store must fail closed

use fanout_core::secrets::{KeychainSecretStore, SecretError, SecretKey, SecretStore, SecretString, MAX_SECRET_BYTES};
use uuid::Uuid;

fn mode() -> Option<String> {
    std::env::var("FANOUT_KEYCHAIN_TEST").ok()
}

#[test]
fn real_keychain_round_trip_or_fail_closed() {
    let Some(mode) = mode() else {
        eprintln!("skipped: set FANOUT_KEYCHAIN_TEST=available|unavailable");
        return;
    };
    let service = format!("app.fanout.desktop.test.{}", Uuid::now_v7());
    match mode.as_str() {
        "available" => {
            let store = KeychainSecretStore::open_with_service(&service).expect("keychain must open");
            let id = Uuid::now_v7();
            let key = SecretKey::RefreshToken(id);
            assert_eq!(store.get(&key).expect("get"), None);
            // The full documented limit must fit on every OS. Windows Credential
            // Manager caps the blob at 2,560 bytes, so secrets must not be widened
            // to UTF-16 on the way in.
            let big = SecretString::new("r".repeat(MAX_SECRET_BYTES));
            store.set(&key, &big).expect("set a maximum-size token");
            assert_eq!(store.get(&key).expect("get"), Some(big));
            store.set(&key, &SecretString::new("rotated")).expect("overwrite");
            assert_eq!(
                store.get(&key).expect("get").map(|s| s.expose().to_owned()),
                Some("rotated".into())
            );
            store.delete(&key).expect("delete");
            store.delete(&key).expect("delete twice");
            assert_eq!(store.get(&key).expect("get"), None);
            let too_big = SecretString::new("x".repeat(2561));
            assert!(matches!(store.set(&key, &too_big), Err(SecretError::TooLarge { .. })));
        }
        "unavailable" => {
            let err = KeychainSecretStore::open_with_service(&service)
                .err()
                .expect("must fail closed without a keychain");
            assert!(matches!(err, SecretError::Unavailable(_)), "{err:?}");
        }
        other => panic!("unknown FANOUT_KEYCHAIN_TEST value {other:?}"),
    }
}

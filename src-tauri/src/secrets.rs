// GNU General Public License v3.0
// API keys in the OS credential store (Secret Service / Keychain / Credential Manager)
// instead of plain-text webview localStorage.

use keyring::Entry;

const SERVICE: &str = "com.opensource.companion";

/// Only these names can be read or written from the frontend.
pub const ALLOWED_SECRETS: &[&str] = &["gemini_api_key", "deepseek_api_key"];

fn entry(name: &str) -> Result<Entry, String> {
    if !ALLOWED_SECRETS.contains(&name) {
        return Err(format!("Unknown secret '{}'", name));
    }
    Entry::new(SERVICE, name).map_err(|e| format!("Credential store unavailable: {}", e))
}

pub fn get(name: &str) -> Result<Option<String>, String> {
    match entry(name)?.get_password() {
        Ok(v) => Ok(Some(v)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(format!("Credential store unavailable: {}", e)),
    }
}

pub fn set(name: &str, value: &str) -> Result<(), String> {
    let value = value.trim();
    let e = entry(name)?;
    if value.is_empty() {
        return match e.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(format!("Credential store unavailable: {}", err)),
        };
    }
    e.set_password(value)
        .map_err(|err| format!("Credential store unavailable: {}", err))
}

#[tauri::command]
pub async fn secret_get(name: String) -> Result<Option<String>, String> {
    tokio::task::spawn_blocking(move || get(&name))
        .await
        .map_err(|e| e.to_string())?
}

/// Stores a secret; an empty value deletes it.
#[tauri::command]
pub async fn secret_set(name: String, value: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || set(&name, &value))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unknown_names() {
        assert!(get("ssh_private_key").is_err());
        assert!(set("../../etc", "x").is_err());
    }
}

#[cfg(test)]
mod store_tests {
    /// Round-trips through the real OS credential store. Ignored by default because CI
    /// runners have no Secret Service; run with `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn os_store_roundtrip() {
        let e = keyring::Entry::new("com.opensource.companion.test", "roundtrip").unwrap();
        e.set_password("value-123").unwrap();
        assert_eq!(e.get_password().unwrap(), "value-123");
        e.delete_credential().unwrap();
        assert!(matches!(e.get_password(), Err(keyring::Error::NoEntry)));
    }
}

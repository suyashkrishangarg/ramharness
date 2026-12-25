//! Provider keys: from the environment, else saved in this computer's
//! credential store (Windows Credential Manager, macOS Keychain, the Secret
//! Service on Linux).
//!
//! The desktop app saves to the same entries (`secret_entry` in
//! desktop/src-tauri/src/lib.rs), so a key saved in the app, the terminal or
//! VS Code works in all three. A variable that is set wins, also when it is
//! empty: that is how a script says "no key".

use ram_agent::keys::split;

use super::USER_HOME_ENV;

const SERVICE: &str = "ramharness";

/// Where the entries are. Another user home has its own, so a test or a
/// benchmark run never sees the person's keys.
fn service() -> String {
    match std::env::var(USER_HOME_ENV) {
        Ok(home) if !home.trim().is_empty() => format!("{SERVICE} {home}"),
        _ => SERVICE.to_string(),
    }
}

/// Runs `work` on the entry of `variable`. On a thread of its own: on Linux
/// the store is asked over D-Bus, which must not block an async runtime.
fn entry<T: Send + 'static>(
    variable: &str,
    work: impl FnOnce(keyring::Entry) -> keyring::Result<T> + Send + 'static,
) -> Result<T, String> {
    let service = service();
    let variable = variable.to_string();
    std::thread::spawn(move || keyring::Entry::new(&service, &variable).and_then(work))
        .join()
        .map_err(|_| "the credential store failed".to_string())?
        .map_err(|err| format!("this computer's credential store: {err}"))
}

fn saved_value(variable: &str) -> Result<Option<String>, String> {
    entry(variable, |entry| match entry.get_password() {
        Ok(value) => Ok(Some(value)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(err) => Err(err),
    })
}

fn save(variable: &str, keys: &[String]) -> Result<(), String> {
    let value = keys.join(",");
    entry(variable, move |entry| {
        if !value.is_empty() {
            return entry.set_password(&value);
        }
        match entry.delete_credential() {
            Err(keyring::Error::NoEntry) => Ok(()),
            done => done,
        }
    })
}

/// The key (or keys, separated by commas) to use for `variable`.
pub fn read(variable: &str) -> Option<String> {
    match std::env::var(variable) {
        Ok(value) => Some(value),
        // A computer without a store simply has no saved keys.
        Err(_) => saved_value(variable).ok().flatten(),
    }
    .filter(|value| !value.trim().is_empty())
}

/// Whether the environment decides, whatever is saved.
pub fn in_environment(variable: &str) -> bool {
    std::env::var_os(variable).is_some()
}

/// The saved keys, each only by its last four characters.
pub fn saved(variable: &str) -> Result<Vec<String>, String> {
    let value = saved_value(variable)?.unwrap_or_default();
    Ok(split(&value).iter().map(|key| end(key)).collect())
}

/// The last four characters, by which people know a key.
pub(super) fn end(key: &str) -> String {
    let count = key.chars().count();
    // A short key would be half given away by its end.
    let shown = if count >= 12 { 4 } else { 0 };
    key.chars().skip(count - shown).collect()
}

/// Saves the keys in `value` beside the others. Returns how many there are.
pub fn add(variable: &str, value: &str) -> Result<usize, String> {
    let new = split(value);
    if new.is_empty() {
        return Err("no key was given".to_string());
    }
    let kept = saved_value(variable)?.unwrap_or_default();
    let all = split(&format!("{kept},{}", new.join(",")));
    save(variable, &all)?;
    Ok(all.len())
}

/// Forgets the saved keys that end in `ending`, or all of them. Returns how
/// many went.
pub fn remove(variable: &str, ending: Option<&str>) -> Result<usize, String> {
    let kept = split(&saved_value(variable)?.unwrap_or_default());
    let stays: Vec<String> = match ending {
        Some(ending) => kept
            .iter()
            .filter(|key| !key.ends_with(ending))
            .cloned()
            .collect(),
        None => Vec::new(),
    };
    if stays.len() < kept.len() {
        save(variable, &stays)?;
    }
    Ok(kept.len() - stays.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn only_the_end_of_a_long_key_is_shown() {
        assert_eq!(end("made-up-key-1234"), "1234");
        assert_eq!(end("short"), "");
    }
}

use codex_utils_absolute_path::AbsolutePathBuf;
use dirs::home_dir;
use std::path::PathBuf;

/// Environment variable that selects the ramharness configuration directory.
pub const RAMHARNESS_HOME_ENV_VAR: &str = "RAMHARNESS_HOME";

/// Legacy variable accepted during the fork transition.
///
/// Kept so existing checkouts, scripts and the inherited test suite keep
/// working. New installs use [`RAMHARNESS_HOME_ENV_VAR`].
pub const LEGACY_HOME_ENV_VAR: &str = "CODEX_HOME";

/// Returns the path to the ramharness configuration directory.
///
/// `RAMHARNESS_HOME` is the engine's variable. `CODEX_HOME` is accepted as a
/// deprecated fallback; when both are set, `RAMHARNESS_HOME` wins. If neither is
/// set, this defaults to `~/.ramharness`.
///
/// - If an override is set, the value must exist and be a directory. The value
///   will be canonicalized and this function will Err otherwise.
/// - If no override is set, this function does not verify that the directory
///   exists.
pub fn find_codex_home() -> std::io::Result<AbsolutePathBuf> {
    let ramharness_home = std::env::var(RAMHARNESS_HOME_ENV_VAR)
        .ok()
        .filter(|val| !val.is_empty());
    let legacy_home = std::env::var(LEGACY_HOME_ENV_VAR)
        .ok()
        .filter(|val| !val.is_empty());
    find_ramharness_home(ramharness_home.as_deref(), legacy_home.as_deref())
}

fn find_ramharness_home(
    ramharness_home_env: Option<&str>,
    legacy_home_env: Option<&str>,
) -> std::io::Result<AbsolutePathBuf> {
    let (var, val) = match (ramharness_home_env, legacy_home_env) {
        (Some(val), _) => (RAMHARNESS_HOME_ENV_VAR, val),
        (None, Some(val)) => (LEGACY_HOME_ENV_VAR, val),
        (None, None) => {
            let mut path = home_dir().ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "Could not find home directory",
                )
            })?;
            path.push(".ramharness");
            return AbsolutePathBuf::from_absolute_path(path);
        }
    };

    let path = PathBuf::from(val);
    let metadata = std::fs::metadata(&path).map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("{var} points to {val:?}, but that path does not exist"),
        ),
        _ => std::io::Error::new(err.kind(), format!("failed to read {var} {val:?}: {err}")),
    })?;

    if !metadata.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{var} points to {val:?}, but that path is not a directory"),
        ));
    }

    let canonical = path.canonicalize().map_err(|err| {
        std::io::Error::new(
            err.kind(),
            format!("failed to canonicalize {var} {val:?}: {err}"),
        )
    })?;
    AbsolutePathBuf::from_absolute_path(canonical)
}

#[cfg(test)]
mod tests {
    use super::RAMHARNESS_HOME_ENV_VAR;
    use super::find_ramharness_home;
    use codex_utils_absolute_path::AbsolutePathBuf;
    use dirs::home_dir;
    use pretty_assertions::assert_eq;
    use std::fs;
    use std::io::ErrorKind;
    use tempfile::TempDir;

    #[test]
    fn missing_override_path_is_fatal() {
        let temp_home = TempDir::new().expect("temp home");
        let missing = temp_home.path().join("missing-ramharness-home");
        let missing_str = missing
            .to_str()
            .expect("missing ramharness home path should be valid utf-8");

        let err =
            find_ramharness_home(Some(missing_str), None).expect_err("missing RAMHARNESS_HOME");
        assert_eq!(err.kind(), ErrorKind::NotFound);
        assert!(
            err.to_string().contains(RAMHARNESS_HOME_ENV_VAR),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn override_that_is_a_file_is_fatal() {
        let temp_home = TempDir::new().expect("temp home");
        let file_path = temp_home.path().join("ramharness-home.txt");
        fs::write(&file_path, "not a directory").expect("write temp file");
        let file_str = file_path
            .to_str()
            .expect("file ramharness home path should be valid utf-8");

        let err = find_ramharness_home(Some(file_str), None).expect_err("file RAMHARNESS_HOME");
        assert_eq!(err.kind(), ErrorKind::InvalidInput);
        assert!(
            err.to_string().contains("not a directory"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn valid_override_directory_is_canonicalized() {
        let temp_home = TempDir::new().expect("temp home");
        let temp_str = temp_home
            .path()
            .to_str()
            .expect("temp ramharness home path should be valid utf-8");

        let resolved = find_ramharness_home(Some(temp_str), None).expect("valid RAMHARNESS_HOME");
        let expected = temp_home
            .path()
            .canonicalize()
            .expect("canonicalize temp home");
        let expected = AbsolutePathBuf::from_absolute_path(expected).expect("absolute home");
        assert_eq!(resolved, expected);
    }

    #[test]
    fn ramharness_home_wins_over_the_deprecated_variable() {
        let ramharness_home = TempDir::new().expect("ramharness home");
        let legacy_home = TempDir::new().expect("legacy home");
        let ramharness_str = ramharness_home.path().to_str().expect("ramharness utf-8");
        let legacy_str = legacy_home.path().to_str().expect("legacy utf-8");

        let resolved =
            find_ramharness_home(Some(ramharness_str), Some(legacy_str)).expect("canonical");
        let expected = ramharness_home
            .path()
            .canonicalize()
            .expect("canonicalize ramharness home");
        assert_eq!(
            resolved,
            AbsolutePathBuf::from_absolute_path(expected).expect("absolute")
        );
    }

    #[test]
    fn deprecated_variable_still_resolves() {
        let legacy_home = TempDir::new().expect("legacy home");
        let legacy_str = legacy_home.path().to_str().expect("legacy utf-8");

        let resolved = find_ramharness_home(None, Some(legacy_str)).expect("legacy fallback");
        let expected = legacy_home
            .path()
            .canonicalize()
            .expect("canonicalize legacy home");
        assert_eq!(
            resolved,
            AbsolutePathBuf::from_absolute_path(expected).expect("absolute")
        );
    }

    #[test]
    fn without_an_override_the_default_is_a_ramharness_directory() {
        let resolved = find_ramharness_home(None, None).expect("default home");
        let mut expected = home_dir().expect("home dir");
        expected.push(".ramharness");
        let expected = AbsolutePathBuf::from_absolute_path(expected).expect("absolute home");
        assert_eq!(resolved, expected);
    }
}

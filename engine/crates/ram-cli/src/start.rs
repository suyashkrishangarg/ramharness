//! How the program starts: its home folder, the `.env` file in it, and the
//! runtime every command runs on.

use std::future::Future;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;

/// Selects the folder ramharness keeps its data in.
const HOME_ENV: &str = "RAMHARNESS_HOME";

/// Deep recursive futures need more than the default stack.
const STACK_BYTES: usize = 16 * 1024 * 1024;

/// The folder ramharness keeps its data in: `RAMHARNESS_HOME`, which must be
/// a folder that exists, else `~/.ramharness`, which may not exist yet.
pub fn home() -> anyhow::Result<PathBuf> {
    let chosen = std::env::var_os(HOME_ENV).filter(|value| !value.is_empty());
    home_from(chosen.map(PathBuf::from), std::env::home_dir())
}

fn home_from(chosen: Option<PathBuf>, user: Option<PathBuf>) -> anyhow::Result<PathBuf> {
    let Some(chosen) = chosen else {
        let user = user
            .filter(|path| !path.as_os_str().is_empty())
            .context("cannot find your home folder; set RAMHARNESS_HOME to a folder")?;
        return Ok(user.join(".ramharness"));
    };
    let folder = dunce::canonicalize(&chosen)
        .with_context(|| format!("{HOME_ENV} is {}", chosen.display()))?;
    anyhow::ensure!(
        folder.is_dir(),
        "{HOME_ENV} is {}, which is not a folder",
        chosen.display()
    );
    Ok(folder)
}

/// Loads `.env` from the home folder, then runs `main` on a thread and a
/// runtime with large stacks.
pub fn run<F, Fut>(main: F) -> anyhow::Result<()>
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = anyhow::Result<()>>,
{
    // A home that cannot be used is reported by the commands that need it.
    if let Ok(home) = home() {
        load_env(&home.join(".env"));
    }
    let main = std::thread::Builder::new()
        .name("main".to_string())
        .stack_size(STACK_BYTES)
        .spawn(move || {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_stack_size(STACK_BYTES)
                .build()?
                .block_on(main())
        })?;
    match main.join() {
        Ok(result) => result,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

/// Sets every variable in the file, over the ones already set. Lines that
/// cannot be read are skipped.
fn load_env(file: &Path) {
    let Ok(entries) = dotenvy::from_path_iter(file) else {
        return;
    };
    for (key, value) in entries.flatten() {
        // SAFETY: called before the program starts any thread.
        unsafe { std::env::set_var(key, value) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_home_folder_defaults_to_the_users() {
        let home = home_from(None, Some(PathBuf::from("user"))).expect("home");
        assert_eq!(home, Path::new("user").join(".ramharness"));
        assert!(home_from(None, None).is_err());
    }

    #[test]
    fn a_chosen_home_must_be_a_folder_that_exists() {
        let temp = tempfile::tempdir().expect("tempdir");
        let file = temp.path().join("file");
        std::fs::write(&file, "x").expect("write");
        assert!(home_from(Some(temp.path().to_path_buf()), None).is_ok());
        assert!(home_from(Some(file), None).is_err());
        assert!(home_from(Some(temp.path().join("missing")), None).is_err());
    }
}

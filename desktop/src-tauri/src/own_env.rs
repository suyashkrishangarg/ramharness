//! An AppImage starts the app with library, GTK and PATH settings that point into
//! the image. They are for the app; the user's shell, `git` or `python` would load
//! the wrong libraries with them. This works out what to undo for a program the app
//! starts. Elsewhere there is nothing to undo.

use std::process::Command;

/// Set by the image's start script to values that do not name the image.
const SET_BY_IMAGE: &[&str] = &["APPDIR", "APPIMAGE", "ARGV0", "OWD", "GDK_BACKEND", "GTK_THEME"];

/// The variables to change, and to what: `None` removes one.
pub fn changes() -> Vec<(String, Option<String>)> {
    match std::env::var("APPDIR") {
        Ok(image) if cfg!(target_os = "linux") && image.starts_with('/') => {
            let vars = std::env::vars_os()
                .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)));
            without(&image, vars)
        }
        _ => Vec::new(),
    }
}

pub fn restore(cmd: &mut Command) {
    for (name, value) in changes() {
        match value {
            Some(value) => cmd.env(name, value),
            None => cmd.env_remove(name),
        };
    }
}

fn without(
    image: &str,
    vars: impl Iterator<Item = (String, String)>,
) -> Vec<(String, Option<String>)> {
    vars.filter_map(|(name, value)| {
        if SET_BY_IMAGE.contains(&name.as_str()) {
            return Some((name, None));
        }
        if !value.contains(image) {
            return None;
        }
        let rest: Vec<&str> = value
            .split(':')
            .filter(|part| !part.is_empty() && !part.starts_with(image))
            .collect();
        Some((name, (!rest.is_empty()).then(|| rest.join(":"))))
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::without;

    #[test]
    fn only_what_the_image_set_is_undone() {
        let vars = [
            ("PATH", "/tmp/.mount_a/usr/bin:/usr/bin:/home/me/.local/bin"),
            ("LD_LIBRARY_PATH", "/tmp/.mount_a/usr/lib:"),
            ("GDK_BACKEND", "x11"),
            ("LANG", "en_US.UTF-8"),
        ];
        let vars = vars.iter().map(|(k, v)| (k.to_string(), v.to_string()));
        assert_eq!(
            without("/tmp/.mount_a", vars),
            [
                ("PATH".to_string(), Some("/usr/bin:/home/me/.local/bin".to_string())),
                ("LD_LIBRARY_PATH".to_string(), None),
                ("GDK_BACKEND".to_string(), None),
            ]
        );
    }
}

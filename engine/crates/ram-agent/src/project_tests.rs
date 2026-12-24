//! How a project runs its tests, from its own files, said once in the system
//! prompt. Without it models tried the usual runner, then guessed its
//! settings, then wrote a runner of their own: six to ten calls, on nearly
//! every task in a project with its own script (2026-12-24).

use std::path::Path;

/// More ways than this would not be an answer.
const MOST: usize = 3;
/// Files larger than this are not read for it.
const MAX_BYTES: u64 = 256 * 1024;
/// Where projects keep the script that runs their tests, and its names.
const FOLDERS: [&str; 6] = ["", "bin", "script", "scripts", "test", "tests"];
const SCRIPTS: [&str; 5] = ["runtests", "run_tests", "run-tests", "run_test", "test"];
const ENDINGS: [&str; 4] = ["", ".py", ".sh", ".ps1"];

/// One line for the system prompt, or `None` when the project does not say.
pub fn line(root: &Path) -> Option<String> {
    let mut ways: Vec<(String, String)> = Vec::new();
    ways.extend(
        [package_json(root), tox(root), make(root)]
            .into_iter()
            .flatten(),
    );
    for (command, file) in scripts(root) {
        // A script that another file already calls is no second way.
        let name = command
            .trim_matches('`')
            .rsplit('/')
            .next()
            .unwrap_or_default();
        let known = name != "test"
            && ways
                .iter()
                .any(|(known, why)| known.contains(name) || why.contains(name));
        if !known {
            ways.push((command, file));
        }
    }
    // A project with a runner of its own often has settings for pytest too,
    // and does not need it.
    if ways.is_empty() {
        ways.extend(pytest(root));
    }
    ways.truncate(MOST);
    let ways: Vec<String> = ways
        .iter()
        .map(|(command, file)| match file.is_empty() {
            true => command.clone(),
            false => format!("{command} ({file})"),
        })
        .collect();
    (!ways.is_empty()).then(|| {
        format!(
            "How this project runs its tests, from its own files: {}. Name the tests you need after it.",
            ways.join("; ")
        )
    })
}

fn read(root: &Path, name: &str) -> Option<String> {
    let path = root.join(name);
    let small = std::fs::metadata(&path).is_ok_and(|file| file.is_file() && file.len() < MAX_BYTES);
    small.then(|| std::fs::read_to_string(path).ok()).flatten()
}

fn package_json(root: &Path) -> Option<(String, String)> {
    let package: serde_json::Value = serde_json::from_str(&read(root, "package.json")?).ok()?;
    let script = package["scripts"]["test"].as_str()?;
    // What `npm init` writes.
    if script.contains("no test specified") {
        return None;
    }
    let manager = [
        ("pnpm-lock.yaml", "pnpm"),
        ("yarn.lock", "yarn"),
        ("bun.lock", "bun run"),
        ("bun.lockb", "bun run"),
    ]
    .into_iter()
    .find(|(lock, _)| root.join(lock).is_file())
    .map_or("npm", |(_, manager)| manager);
    let script: String = script.chars().take(80).collect();
    Some((
        format!("`{manager} test`"),
        format!("package.json: {script}"),
    ))
}

/// The first test command of `[testenv]` in tox.ini, with the folder it runs in.
fn tox(root: &Path) -> Option<(String, String)> {
    let text = read(root, "tox.ini")?;
    let mut inside = false;
    let mut folder = None;
    let mut commands = false;
    let mut found = None;
    for line in text.lines() {
        if line.starts_with('[') {
            inside = line.trim_end() == "[testenv]";
            continue;
        }
        if !inside || line.trim_start().starts_with('#') {
            continue;
        }
        let mut value = line;
        if !line.starts_with(char::is_whitespace) {
            let (key, after) = line.split_once('=').unwrap_or((line, ""));
            commands = key.trim() == "commands";
            if matches!(key.trim(), "changedir" | "change_dir") {
                folder = Some(plain(after)).filter(|folder| !folder.is_empty() && folder != ".");
            }
            value = after;
        }
        if commands && found.is_none() && value.to_ascii_lowercase().contains("test") {
            found = Some(plain(value)).filter(|command| !command.is_empty());
        }
    }
    let place = folder.map_or(String::new(), |folder| {
        format!(" in `{}`", folder.trim_start_matches('/'))
    });
    Some((format!("`{}`{place}", found?), "tox.ini".to_string()))
}

/// A tox value without its `{…}` parts; `{envpython}` is the Python at hand.
fn plain(value: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    let value = value.replace("{envpython}", "python");
    // `py39: command` is for one version only, and `-` ignores a failure.
    for c in value.trim().trim_start_matches("- ").chars() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A `test` target of a Makefile or a justfile.
fn make(root: &Path) -> Option<(String, String)> {
    [
        ("Makefile", "make"),
        ("makefile", "make"),
        ("justfile", "just"),
    ]
    .into_iter()
    .find_map(|(file, program)| {
        let text = read(root, file)?;
        let target = text.lines().any(|line| {
            line.strip_prefix("test")
                .is_some_and(|rest| rest.trim_start().starts_with(':') && !rest.contains(":="))
        });
        target.then(|| (format!("`{program} test`"), String::new()))
    })
}

/// Scripts named for it, such as `bin/test` or `tests/run_tests.py`.
fn scripts(root: &Path) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for folder in FOLDERS {
        for name in SCRIPTS {
            // `test.py` next to the code is as likely a scratch file.
            if name == "test" && !matches!(folder, "bin" | "script" | "scripts") {
                continue;
            }
            for ending in ENDINGS {
                let path = match folder {
                    "" => format!("{name}{ending}"),
                    folder => format!("{folder}/{name}{ending}"),
                };
                if !root.join(&path).is_file() {
                    continue;
                }
                let python = ending == ".py"
                    || ending.is_empty()
                        && read(root, &path).is_some_and(|text| {
                            text.lines().next().is_some_and(|first| {
                                first.starts_with("#!") && first.contains("python")
                            })
                        });
                let start = if python { "python " } else { "" };
                found.push((format!("`{start}{path}`"), String::new()));
            }
        }
    }
    found
}

/// pytest, when the project has settings for it.
fn pytest(root: &Path) -> Option<(String, String)> {
    [
        ("pytest.ini", "[pytest]"),
        ("pyproject.toml", "[tool.pytest"),
        ("setup.cfg", "[tool:pytest]"),
    ]
    .into_iter()
    .find(|(file, section)| read(root, file).is_some_and(|text| text.contains(section)))
    .map(|(file, _)| ("`python -m pytest`".to_string(), file.to_string()))
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    fn said(files: &[(&str, &str)]) -> Option<String> {
        let dir = tempfile::tempdir().expect("tempdir");
        for (name, text) in files {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
            std::fs::write(path, text).expect("write");
        }
        let line = line(dir.path())?;
        let ways = line.split_once("files: ").expect("the ways").1;
        Some(ways.split_once(". Name").expect("an end").0.to_string())
    }

    #[test]
    fn the_projects_own_files_say_how() {
        let tox = "[tox]\nenvlist = py3\n[testenv]\nchangedir = tests\ncommands =\n  # all\n  {envpython} run_tests.py {posargs:--all}\n[testenv:docs]\ncommands = make test\n";
        for (files, ways) in [
            // The script tox calls is not named twice.
            (
                vec![("tox.ini", tox), ("tests/run_tests.py", "")],
                "`python run_tests.py` in `tests` (tox.ini)",
            ),
            (
                vec![("bin/test", "#!/usr/bin/env python\n")],
                "`python bin/test`",
            ),
            (vec![("scripts/test.sh", "")], "`scripts/test.sh`"),
            (
                vec![
                    ("package.json", r#"{"scripts":{"test":"vitest run"}}"#),
                    ("pnpm-lock.yaml", ""),
                    ("Makefile", "build:\n\ntest: build\n\tgo\n"),
                ],
                "`pnpm test` (package.json: vitest run); `make test`",
            ),
            (
                vec![("pyproject.toml", "[tool.pytest.ini_options]\n")],
                "`python -m pytest` (pyproject.toml)",
            ),
        ] {
            assert_eq!(said(&files).as_deref(), Some(ways));
        }
    }

    #[test]
    fn a_project_that_does_not_say_gets_no_line() {
        for files in [
            vec![("main.py", "")],
            vec![("test.py", ""), ("Makefile", "testdata := x\n")],
            vec![(
                "package.json",
                r#"{"scripts":{"test":"echo \"Error: no test specified\" && exit 1"}}"#,
            )],
        ] {
            assert_eq!(said(&files), None);
        }
    }
}

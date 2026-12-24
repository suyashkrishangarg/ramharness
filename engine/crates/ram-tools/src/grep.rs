//! `grep`: in-process regular-expression search over workspace files.

use std::io::Read;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use globset::GlobBuilder;
use regex::Regex;
use regex::RegexBuilder;

use crate::error::ToolFailure;
use crate::glob::ignored_note;
use crate::glob::relative_path;
use crate::glob::walk;
use crate::path::ProtectedPaths;
use crate::path::Workspace;
use crate::reduce::looks_binary;
use crate::spec::Limits;

/// A normalized grep request.
#[derive(Debug, Clone)]
pub struct GrepRequest {
    pub pattern: String,
    pub base: PathBuf,
    pub include: Option<String>,
    pub case_sensitive: bool,
    pub fixed_strings: bool,
    /// Only the files' paths and how many lines match in each.
    pub files_only: bool,
    /// The most lines shown, or files with `files_only`.
    pub max_matches: usize,
    pub protected: ProtectedPaths,
}

/// Searches below `request.base` and renders `path:line:text`.
pub fn grep(
    request: &GrepRequest,
    workspace: &Workspace,
    limits: &Limits,
) -> Result<(String, bool), ToolFailure> {
    let expression = if request.fixed_strings {
        regex::escape(&request.pattern)
    } else {
        request.pattern.clone()
    };
    let regex = RegexBuilder::new(&expression)
        .case_insensitive(!request.case_sensitive)
        .build()
        .map_err(|error| {
            ToolFailure::invalid(
                format!("invalid regular expression `{}`: {error}", request.pattern),
                "Fix the expression, or pass fixed_strings=true to search for a literal string.",
            )
        })?;
    let include = match &request.include {
        Some(pattern) => Some(
            GlobBuilder::new(pattern)
                .literal_separator(true)
                .case_insensitive(cfg!(windows))
                .build()
                .map_err(|error| {
                    ToolFailure::invalid(
                        format!("invalid include glob `{pattern}`: {error}"),
                        "Use a glob such as `*.rs` or `src/**/*.ts`.",
                    )
                })?
                .compile_matcher(),
        ),
        None => None,
    };
    let include_anywhere = request
        .include
        .as_ref()
        .is_some_and(|pattern| !pattern.contains('/') && !pattern.contains('\\'));

    if !request.base.exists() {
        return Err(crate::list_dir::missing_base(&request.base, workspace));
    }
    let files: Vec<PathBuf> = if request.base.is_file() {
        vec![request.base.clone()]
    } else {
        walk(&request.base, &request.protected)
            .map(|entry| entry.path)
            .filter(|path| {
                let file_name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                include.as_ref().is_none_or(|matcher| {
                    matcher.is_match(relative_path(path, workspace.root()))
                        || (include_anywhere && matcher.is_match(&file_name))
                })
            })
            .collect()
    };

    let mut output = String::new();
    let mut matches = 0usize;
    let mut files_with_matches = 0usize;
    let mut skipped_large = 0usize;
    let mut skipped_binary = 0usize;
    let mut truncated = false;
    // The definitions among the lines, while there are few enough to show.
    let mut definitions: Vec<(&PathBuf, usize)> = Vec::new();

    // In batches, so that a search that is full early does not read it all.
    for batch in files.chunks(BATCH) {
        let shown = if request.files_only {
            files_with_matches
        } else {
            matches
        };
        if shown >= request.max_matches {
            truncated = true;
            break;
        }
        let found = in_parallel(batch, |file| search(file, &regex, request, limits));
        for (file, found) in batch.iter().zip(found) {
            let lines = match found {
                Found::Lines(lines) => lines,
                Found::Count(0) => continue,
                Found::Count(count) => {
                    if files_with_matches == request.max_matches {
                        truncated = true;
                        break;
                    }
                    let relative = relative_path(file, workspace.root());
                    output.push_str(&format!("{relative}: {count}\n"));
                    matches += count;
                    files_with_matches += 1;
                    continue;
                }
                Found::Large => {
                    skipped_large += 1;
                    continue;
                }
                Found::Binary => {
                    skipped_binary += 1;
                    continue;
                }
                Found::Unreadable => continue,
            };
            let relative = relative_path(file, workspace.root());
            let room = request.max_matches - matches;
            truncated |= lines.len() > room;
            for (number, line) in lines.iter().take(room) {
                output.push_str(&format!("{relative}:{number}:{line}\n"));
                if definitions.len() <= crate::definition::MOST && crate::definition::begins(line) {
                    definitions.push((file, *number));
                }
            }
            matches += lines.len().min(room);
            files_with_matches += usize::from(room > 0 && !lines.is_empty());
        }
    }

    if matches == 0 {
        let mut message = format!(
            "no matches for `{}` under {}",
            request.pattern,
            request.base.display()
        );
        if files.is_empty()
            && let Some(include) = &request.include
        {
            message.push_str(&format!(" (no file there matches `{include}`)"));
        }
        if skipped_large > 0 || skipped_binary > 0 {
            message.push_str(&format!(
                " ({skipped_binary} binary and {skipped_large} large file(s) skipped)"
            ));
        }
        message.push_str(ignored_note(&request.base));
        return Ok((message, false));
    }

    let mut header = format!("{matches} match(es) in {files_with_matches} file(s)\n");
    header.push_str(&output);
    if definitions.len() == matches && matches <= crate::definition::MOST && !truncated {
        for (file, line) in definitions {
            let code = std::fs::read(file).ok().and_then(|bytes| {
                let text = String::from_utf8_lossy(&bytes);
                crate::definition::code(&text, line, limits.max_line_chars)
            });
            if let Some(code) = code {
                let relative = relative_path(file, workspace.root());
                header.push_str(&format!(
                    "\n{relative} from line {line}, no need to read it again:\n{code}"
                ));
            }
        }
    }
    if truncated {
        header.push_str(&if request.files_only {
            format!(
                "... [stopped at {} files; narrow the search]",
                request.max_matches
            )
        } else {
            format!(
                "... [stopped at {} matches; narrow the search, or see which files match with files_only]",
                request.max_matches
            )
        });
    }
    Ok((header, truncated))
}

/// Files read side by side before their matches are written down.
const BATCH: usize = 256;

/// What a look into one file gave.
enum Found {
    /// Line numbers and lines, at most one more than the search may show.
    Lines(Vec<(usize, String)>),
    /// How many lines match, for `files_only`.
    Count(usize),
    Large,
    Binary,
    Unreadable,
}

fn search(file: &Path, regex: &Regex, request: &GrepRequest, limits: &Limits) -> Found {
    let Ok(mut opened) = std::fs::File::open(file) else {
        return Found::Unreadable;
    };
    let size = opened.metadata().map_or(0, |metadata| metadata.len());
    if usize::try_from(size).unwrap_or(usize::MAX) > limits.max_file_bytes {
        return Found::Large;
    }
    let mut bytes = Vec::new();
    if opened.read_to_end(&mut bytes).is_err() {
        return Found::Unreadable;
    }
    if looks_binary(&bytes) {
        return Found::Binary;
    }
    let text = String::from_utf8_lossy(&bytes);
    if request.files_only {
        return Found::Count(text.lines().filter(|line| regex.is_match(line)).count());
    }
    let lines = text
        .lines()
        .enumerate()
        .filter(|(_, line)| regex.is_match(line))
        .take(request.max_matches.saturating_add(1))
        .map(|(index, line)| (index + 1, truncate_line(line, limits.max_line_chars)))
        .collect();
    Found::Lines(lines)
}

/// `work` on every item, on several threads, with the results in order.
/// Reading files is mostly waiting for the disk and the virus scanner.
fn in_parallel<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism()
        .map_or(4, usize::from)
        .clamp(2, 8);
    if items.len() < threads {
        return items.iter().map(work).collect();
    }
    let next = AtomicUsize::new(0);
    let (next, work) = (&next, &work);
    let mut results: Vec<(usize, R)> = std::thread::scope(|scope| {
        // Collected first: a thread starts when it is asked for.
        #[allow(clippy::needless_collect)]
        let threads: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(move || {
                    let mut done = Vec::new();
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(index) else {
                            return done;
                        };
                        done.push((index, work(item)));
                    }
                })
            })
            .collect();
        threads
            .into_iter()
            .flat_map(|thread| match thread.join() {
                Ok(done) => done,
                Err(panic) => std::panic::resume_unwind(panic),
            })
            .collect()
    });
    results.sort_by_key(|(index, _)| *index);
    results.into_iter().map(|(_, result)| result).collect()
}

fn truncate_line(line: &str, max_chars: usize) -> String {
    if line.chars().count() <= max_chars {
        return line.to_string();
    }
    let mut truncated: String = line.chars().take(max_chars).collect();
    truncated.push_str(" ... [line truncated]");
    truncated
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ToolErrorCode;

    fn workspace() -> (tempfile::TempDir, Workspace) {
        let temp = tempfile::tempdir().expect("tempdir");
        let workspace = Workspace::new(temp.path()).expect("workspace");
        (temp, workspace)
    }

    #[test]
    fn files_only_names_the_files_and_counts_their_lines() {
        let (temp, workspace) = workspace();
        for (name, text) in [("a.txt", "x\nx\ny\n"), ("b.txt", "y\n"), ("c.txt", "x\n")] {
            std::fs::write(temp.path().join(name), text).expect("file");
        }
        let mut request = GrepRequest {
            files_only: true,
            ..request(&workspace, "x")
        };
        let run = |request: &GrepRequest| grep(request, &workspace, &Limits::default());
        let (output, truncated) = run(&request).expect("grep");
        assert_eq!(output, "3 match(es) in 2 file(s)\na.txt: 2\nc.txt: 1\n");
        assert!(!truncated);
        request.max_matches = 1;
        let (output, truncated) = run(&request).expect("grep");
        assert!(truncated && output.contains("a.txt: 2") && !output.contains("c.txt"));
    }

    fn request(workspace: &Workspace, pattern: &str) -> GrepRequest {
        GrepRequest {
            pattern: pattern.to_string(),
            base: workspace.root().to_path_buf(),
            include: None,
            case_sensitive: true,
            fixed_strings: false,
            files_only: false,
            max_matches: 200,
            protected: ProtectedPaths::with_home(workspace.root(), None),
        }
    }

    #[test]
    fn a_search_for_a_definition_shows_its_code() {
        let (temp, workspace) = workspace();
        std::fs::write(
            temp.path().join("a.py"),
            "import b\n\ndef total(x):\n    y = x + 1\n    return y\n\nprint(total(1))\n",
        )
        .expect("file");
        let run = |pattern: &str| {
            grep(
                &request(&workspace, pattern),
                &workspace,
                &Limits::default(),
            )
            .expect("grep")
            .0
        };
        assert_eq!(
            run("def total"),
            "1 match(es) in 1 file(s)\na.py:3:def total(x):\n\na.py from line 3, no need to read it again:\n3\tdef total(x):\n4\t    y = x + 1\n5\t    return y\n"
        );
        // A search for every use is about the uses.
        assert!(!run("total").contains("from line"));
    }

    #[test]
    fn finds_matches_with_line_numbers() {
        let (temp, workspace) = workspace();
        std::fs::write(
            temp.path().join("main.rs"),
            "fn main() {\n    let x = 1;\n}\n",
        )
        .expect("write");
        let (output, truncated) = grep(
            &request(&workspace, "let x"),
            &workspace,
            &Limits::default(),
        )
        .expect("grep");
        assert!(!truncated);
        assert!(output.contains("main.rs:2:"));
    }

    #[test]
    fn include_filters_files() {
        let (temp, workspace) = workspace();
        std::fs::write(temp.path().join("main.rs"), "needle").expect("write");
        std::fs::write(temp.path().join("notes.txt"), "needle").expect("write");
        let mut request = request(&workspace, "needle");
        request.include = Some("*.rs".to_string());
        let (output, _) = grep(&request, &workspace, &Limits::default()).expect("grep");
        assert!(output.contains("main.rs"));
        assert!(!output.contains("notes.txt"));
    }

    #[test]
    fn env_files_are_not_searched() {
        let (temp, workspace) = workspace();
        std::fs::write(temp.path().join(".env"), "TOKEN=needle").expect("write");
        std::fs::write(temp.path().join("main.rs"), "needle").expect("write");
        let (output, _) = grep(
            &request(&workspace, "needle"),
            &workspace,
            &Limits::default(),
        )
        .expect("grep");
        assert!(output.contains("main.rs"));
        assert!(!output.contains(".env"));
    }

    #[test]
    fn many_files_come_in_order_and_stop_at_the_limit() {
        let (temp, workspace) = workspace();
        for index in 0..600 {
            let text = "needle\nhay\nneedle\n";
            std::fs::write(temp.path().join(format!("f{index:03}")), text).expect("write");
        }
        let mut request = request(&workspace, "needle");
        request.max_matches = 5;
        let (output, truncated) = grep(&request, &workspace, &Limits::default()).expect("grep");
        assert!(truncated);
        assert!(
            output.starts_with(
                "5 match(es) in 3 file(s)\nf000:1:needle\nf000:3:needle\nf001:1:needle\nf001:3:needle\nf002:1:needle\n..."
            ),
            "{output}"
        );
        request.max_matches = 1200;
        let (output, truncated) = grep(&request, &workspace, &Limits::default()).expect("grep");
        assert!(!truncated);
        assert!(output.starts_with("1200 match(es) in 600 file(s)"));
    }

    #[test]
    fn ignored_folders_are_searched_only_when_named() {
        let (temp, workspace) = workspace();
        std::fs::write(temp.path().join(".gitignore"), "/out/\n").expect("write");
        std::fs::create_dir(temp.path().join("out")).expect("mkdir");
        std::fs::write(temp.path().join("out").join("made.txt"), "needle").expect("write");
        let mut request = request(&workspace, "needle");
        let (output, _) = grep(&request, &workspace, &Limits::default()).expect("grep");
        assert!(output.contains("no matches"), "{output}");
        assert!(output.contains(".gitignore"), "{output}");
        request.base = workspace.root().join("out");
        let (output, _) = grep(&request, &workspace, &Limits::default()).expect("grep");
        assert!(output.contains("out/made.txt:1:needle"), "{output}");
    }

    #[test]
    fn nothing_to_search_is_not_the_same_as_no_match() {
        let (temp, workspace) = workspace();
        let mut request = request(&workspace, "needle");
        request.base = workspace.root().join("no").join("such");
        let failure = grep(&request, &workspace, &Limits::default()).expect_err("missing");
        assert_eq!(failure.code, ToolErrorCode::NotFound);
        std::fs::write(temp.path().join("a.txt"), "needle").expect("write");
        request.base = workspace.root().to_path_buf();
        request.include = Some("*.rst".into());
        let (output, _) = grep(&request, &workspace, &Limits::default()).expect("grep");
        assert!(output.contains("no file there matches `*.rst`"), "{output}");
    }

    #[test]
    fn an_invalid_regex_has_a_remedy() {
        let (_temp, workspace) = workspace();
        let failure = grep(&request(&workspace, "["), &workspace, &Limits::default())
            .expect_err("invalid regex");
        assert_eq!(failure.code, ToolErrorCode::InvalidArguments);
        assert!(failure.remedy.contains("fixed_strings"));
    }
}

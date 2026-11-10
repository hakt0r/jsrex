//! Test-file discovery.

use std::path::{Path, PathBuf};

const SKIP_DIRS: &[&str] = &[
    ".git",
    ".worktrees",
    "node_modules",
    "target",
    "vendor",
    "__jsrex__",
];

pub(crate) fn discover(paths: &[String]) -> Result<Vec<PathBuf>, String> {
    let mut found = Vec::new();
    if paths.is_empty() {
        let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
        walk(&cwd, &mut found)?;
    } else {
        for path in paths {
            if is_glob(path) {
                expand_glob(path, &mut found)?;
                continue;
            }
            let path = PathBuf::from(path);
            if path.is_dir() {
                walk(&path, &mut found)?;
            } else if path.is_file() {
                found.push(canonical(&path)?);
            } else {
                return Err(format!("no such test path: {}", path.display()));
            }
        }
    }
    found.sort();
    found.dedup();
    Ok(found)
}

fn is_glob(path: &str) -> bool {
    path.contains(['*', '?', '['])
}

fn expand_glob(pattern: &str, found: &mut Vec<PathBuf>) -> Result<(), String> {
    let matches =
        glob::glob(pattern).map_err(|error| format!("invalid glob `{pattern}`: {error}"))?;
    for entry in matches {
        let path = entry.map_err(|error| format!("glob `{pattern}`: {error}"))?;
        if path.is_dir() {
            walk(&path, found)?;
        } else if path.is_file() && is_script(&path) {
            found.push(canonical(&path)?);
        }
    }
    Ok(())
}

fn is_script(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| matches!(extension, "js" | "mjs" | "jsx"))
}

fn canonical(path: &Path) -> Result<PathBuf, String> {
    std::fs::canonicalize(path)
        .map_err(|error| format!("cannot resolve {}: {error}", path.display()))
}

fn walk(dir: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return Ok(()),
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') && name != "." {
            continue;
        }
        if path.is_dir() {
            if SKIP_DIRS.iter().any(|skip| *skip == name) {
                continue;
            }
            walk(&path, found)?;
        } else if is_test_file(&name) {
            found.push(canonical(&path)?);
        }
    }
    Ok(())
}

fn is_test_file(name: &str) -> bool {
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return false;
    };
    if !matches!(extension, "js" | "mjs" | "jsx") {
        return false;
    }
    stem.ends_with(".test") || stem.ends_with(".spec")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_only_test_suffixes() {
        assert!(is_test_file("user.test.js"));
        assert!(is_test_file("user.spec.mjs"));
        assert!(is_test_file("view.test.jsx"));
        assert!(!is_test_file("user.js"));
        assert!(!is_test_file("user.test.ts"));
        assert!(!is_test_file("test.js"));
    }

    #[test]
    fn expands_globs_into_files() {
        let dir = std::env::temp_dir().join(format!("jsrex-glob-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("nested")).unwrap();
        std::fs::write(dir.join("a.smoke.js"), "export {}\n").unwrap();
        std::fs::write(dir.join("nested/b.smoke.js"), "export {}\n").unwrap();
        std::fs::write(dir.join("nested/c.js"), "export {}\n").unwrap();

        let pattern = format!("{}/**/*.smoke.js", dir.display());
        let mut found = Vec::new();
        expand_glob(&pattern, &mut found).unwrap();
        assert_eq!(found.len(), 2, "{found:?}");

        std::fs::write(dir.join("snapshot.test.js.snap"), "{}").unwrap();
        let mut all = Vec::new();
        expand_glob(&format!("{}/*.test.*", dir.display()), &mut all).unwrap();
        assert!(all.is_empty(), "snapshot files are not scripts: {all:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }
}

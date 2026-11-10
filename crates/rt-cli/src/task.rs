//! `jsrex task`: run a script from `./tasks`, the npm-scripts analogue.
//!
//! A task is a plain file in the `tasks` directory relative to the current
//! working directory. `jsrex task build` runs `tasks/build.js` (or `.mjs`, or
//! `tasks/build/index.js`) with the trailing arguments forwarded to the script.
//!
//! A `.js`/`.mjs` task without a shebang runs on the jsrex engine itself; a
//! task with a shebang, or any other file, runs as a child of its interpreter.

use std::io::BufRead;
use std::path::{Path, PathBuf};

const DIRECTORY: &str = "tasks";
const EXTENSIONS: &[&str] = &["js", "mjs", "sh", "py"];
const MODULES: &[&str] = &["js", "mjs"];

pub enum Runner {
    Module,
    Process {
        program: String,
        prefix: Vec<String>,
    },
}

pub fn directory() -> PathBuf {
    std::env::current_dir()
        .map(|cwd| cwd.join(DIRECTORY))
        .unwrap_or_else(|_| PathBuf::from(DIRECTORY))
}

pub fn runner(path: &Path) -> Result<Runner, String> {
    if let Some((program, prefix)) = shebang(path)? {
        return Ok(Runner::Process { program, prefix });
    }
    match path.extension().and_then(|extension| extension.to_str()) {
        Some(extension) if MODULES.contains(&extension) => Ok(Runner::Module),
        Some("sh") => Ok(Runner::Process {
            program: "sh".to_string(),
            prefix: Vec::new(),
        }),
        Some("py") => Ok(Runner::Process {
            program: "python3".to_string(),
            prefix: Vec::new(),
        }),
        _ => Err(format!(
            "task {} has no shebang and no known extension",
            path.display()
        )),
    }
}

pub fn exec(program: &str, prefix: &[String], path: &Path, args: &[String]) -> Result<(), String> {
    let status = std::process::Command::new(program)
        .args(prefix)
        .arg(path)
        .args(args)
        .status()
        .map_err(|error| format!("cannot run {program}: {error}"))?;
    if status.success() {
        return Ok(());
    }
    std::process::exit(status.code().unwrap_or(1))
}

pub fn resolve(name: &str) -> Result<String, String> {
    let dir = directory();
    ensure_dir(&dir)?;
    let path = candidates(&dir, name)
        .into_iter()
        .find(|path| path.is_file())
        .ok_or_else(|| missing(&dir, name))?;
    Ok(path.to_string_lossy().into_owned())
}

pub fn names() -> Result<Vec<String>, String> {
    let dir = directory();
    ensure_dir(&dir)?;
    collect(&dir, &dir)
}

pub fn print_names() -> Result<(), String> {
    let names = names()?;
    if names.is_empty() {
        return Err(format!("{} has no scripts", directory().display()));
    }
    println!("{}", names.join("\n"));
    Ok(())
}

fn ensure_dir(dir: &Path) -> Result<(), String> {
    if dir.is_dir() {
        return Ok(());
    }
    Err(format!(
        "no tasks directory at {} (create it, then add a script)",
        dir.display()
    ))
}

fn candidates(dir: &Path, name: &str) -> Vec<PathBuf> {
    let base = dir.join(without_suffix(name));
    let mut paths = vec![base.clone()];
    for extension in EXTENSIONS {
        paths.push(PathBuf::from(format!("{}.{extension}", base.display())));
    }
    for extension in MODULES {
        paths.push(base.join(format!("index.{extension}")));
    }
    paths
}

fn shebang(path: &Path) -> Result<Option<(String, Vec<String>)>, String> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(_) => return Ok(None),
    };
    let mut line = String::new();
    std::io::BufReader::new(file)
        .read_line(&mut line)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    Ok(parse_shebang(&line))
}

fn parse_shebang(line: &str) -> Option<(String, Vec<String>)> {
    let mut parts = line.strip_prefix("#!")?.split_whitespace();
    let first = parts.next()?;
    let mut arguments: Vec<String> = parts.map(str::to_string).collect();
    if arguments.first().map(String::as_str) == Some("-S") {
        arguments.remove(0);
    }
    if first.ends_with("/env") {
        let program = arguments.first()?.clone();
        arguments.remove(0);
        return Some((program, arguments));
    }
    Some((first.to_string(), arguments))
}

/// `task build.js` and `task build` name the same script.
fn without_suffix(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((stem, extension)) if EXTENSIONS.contains(&extension) && !stem.is_empty() => stem,
        _ => name,
    }
}

fn missing(dir: &Path, name: &str) -> String {
    let available = collect(dir, dir).unwrap_or_default();
    if available.is_empty() {
        return format!("no task `{name}`: {} has no scripts", dir.display());
    }
    format!(
        "no task `{name}` in {}\n\navailable tasks:\n  {}",
        dir.display(),
        available.join("\n  ")
    )
}

fn collect(root: &Path, dir: &Path) -> Result<Vec<String>, String> {
    let read = std::fs::read_dir(dir)
        .map_err(|error| format!("cannot read {}: {error}", dir.display()))?;
    let mut names = Vec::new();
    for entry in read.flatten() {
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let path = entry.path();
        let is_dir = entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);
        if is_dir {
            names.extend(collect(root, &path)?);
            continue;
        }
        let Some(name) = task_name(root, &path) else {
            continue;
        };
        if name.rsplit('/').next().unwrap_or(&name).starts_with('_') {
            continue;
        }
        names.push(name);
    }
    names.sort();
    Ok(names)
}

fn task_name(root: &Path, path: &Path) -> Option<String> {
    let extension = path.extension()?.to_str()?;
    if !EXTENSIONS.contains(&extension) {
        return None;
    }
    let relative = path.strip_prefix(root).ok()?;
    Some(
        relative
            .with_extension("")
            .to_string_lossy()
            .replace('\\', "/"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(DIRECTORY)).unwrap();
        dir
    }

    #[test]
    fn candidates_prefer_the_bare_path_then_extensions_then_index() {
        let dir = PathBuf::from("/project/tasks");
        let expected = [
            "/project/tasks/build",
            "/project/tasks/build.js",
            "/project/tasks/build.mjs",
            "/project/tasks/build.sh",
            "/project/tasks/build.py",
            "/project/tasks/build/index.js",
            "/project/tasks/build/index.mjs",
        ]
        .map(PathBuf::from);
        assert_eq!(candidates(&dir, "build"), expected);
        assert_eq!(candidates(&dir, "build.js"), expected);
        assert_eq!(candidates(&dir, "build.sh"), expected);
    }

    #[test]
    fn suffix_stripping_only_touches_script_extensions() {
        assert_eq!(without_suffix("build.js"), "build");
        assert_eq!(without_suffix("db/seed.mjs"), "db/seed");
        assert_eq!(without_suffix("check.sh"), "check");
        assert_eq!(without_suffix("smaps.py"), "smaps");
        assert_eq!(without_suffix("build"), "build");
        assert_eq!(without_suffix("notes.txt"), "notes.txt");
        assert_eq!(without_suffix(".js"), ".js");
    }

    #[test]
    fn shebangs_choose_the_interpreter() {
        assert_eq!(
            parse_shebang("#!/usr/bin/env node\n"),
            Some(("node".to_string(), Vec::new()))
        );
        assert_eq!(
            parse_shebang("#!/usr/bin/env -S deno run --allow-net\n"),
            Some((
                "deno".to_string(),
                vec!["run".to_string(), "--allow-net".to_string()]
            ))
        );
        assert_eq!(
            parse_shebang("#!/bin/sh\n"),
            Some(("/bin/sh".to_string(), Vec::new()))
        );
        assert_eq!(parse_shebang("import x from 'y'\n"), None);
    }

    #[test]
    fn runner_prefers_a_shebang_over_the_extension() {
        let root = temp("jsrex-task-runner");
        let node = root.join("tasks/check.mjs");
        std::fs::write(&node, "#!/usr/bin/env node\n").unwrap();
        let inferred = root.join("tasks/plain.mjs");
        std::fs::write(&inferred, "import x from 'y'\n").unwrap();
        let shell = root.join("tasks/check.sh");
        std::fs::write(&shell, "#!/bin/sh\n").unwrap();
        let python = root.join("tasks/check.py");
        std::fs::write(&python, "print(1)\n").unwrap();

        assert!(matches!(
            runner(&node),
            Ok(Runner::Process { program, .. }) if program == "node"
        ));
        assert!(matches!(runner(&inferred), Ok(Runner::Module)));
        assert!(matches!(
            runner(&shell),
            Ok(Runner::Process { program, .. }) if program == "/bin/sh"
        ));
        assert!(matches!(
            runner(&python),
            Ok(Runner::Process { program, .. }) if program == "python3"
        ));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn names_strip_extensions_and_keep_nested_paths() {
        let root = temp("jsrex-task-names");
        std::fs::write(root.join("tasks/build.js"), "").unwrap();
        std::fs::write(root.join("tasks/release.mjs"), "").unwrap();
        std::fs::write(root.join("tasks/check.sh"), "").unwrap();
        std::fs::write(root.join("tasks/_helper.sh"), "").unwrap();
        std::fs::write(root.join("tasks/README.md"), "").unwrap();
        std::fs::create_dir_all(root.join("tasks/db")).unwrap();
        std::fs::write(root.join("tasks/db/seed.js"), "").unwrap();

        let names = collect(&root.join("tasks"), &root.join("tasks")).unwrap();
        assert_eq!(names, ["build", "check", "db/seed", "release"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn task_name_ignores_non_script_files() {
        let root = PathBuf::from("/project/tasks");
        assert_eq!(
            task_name(&root, &root.join("db/seed.js")).as_deref(),
            Some("db/seed")
        );
        assert!(task_name(&root, &root.join("README.md")).is_none());
    }
}

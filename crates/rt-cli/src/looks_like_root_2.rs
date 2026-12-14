use super::*;

/// Whether `root` is a jsrex checkout: it has the built-in modules and the
/// vendored packages they import.
pub(crate) fn looks_like_root(root: &Path) -> bool {
    root.join("js").join("rt").join("std.js").is_file() && root.join("vendor").is_dir()
}


impl EvalFile {
    pub(crate) fn create(code: &str) -> Result<Self, String> {
        let dir = std::env::current_dir().unwrap_or_else(|_| std::env::temp_dir());
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let name = format!(".jsrex-eval-{}-{nanos}.mjs", std::process::id());
        let path = dir.join(&name);

        // Prefer the cwd so relative imports behave like a real entry; else temp.
        if std::fs::write(&path, code).is_err() {
            let fallback = std::env::temp_dir().join(&name);
            std::fs::write(&fallback, code)
                .map_err(|e| format!("cannot write eval snippet: {e}"))?;
            return Ok(Self { path: fallback });
        }
        Ok(Self { path })
    }

    pub(crate) fn path_str(&self) -> &str {
        // The path is generated from ASCII components.
        self.path.to_str().unwrap_or_default()
    }
}


impl Drop for EvalFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

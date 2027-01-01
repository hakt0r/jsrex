use super::*;

impl Runtime {
    /// Execute an in-memory entry module without writing it to disk.
    ///
    /// `entry` names the module for `import.meta.url` and resolves relative
    /// imports against its directory, exactly as a real file there would. The
    /// loader serves `source` from memory for that URL; no file is created or
    /// required.
    pub fn run_once_source(&mut self, entry: &str, source: &str) -> Result<(), Error> {
        let url = self.install_source(entry, source)?;
        self.run_once(&url)
    }

    /// Like [`Runtime::run_once_source`] but keeps the loop alive like
    /// [`Runtime::run_auto`].
    pub fn run_auto_source(&mut self, entry: &str, source: &str) -> Result<(), Error> {
        let url = self.install_source(entry, source)?;
        self.run_auto(&url)
    }

    fn install_source(&mut self, entry: &str, source: &str) -> Result<String, Error> {
        let url = self.resolve(entry)?;
        let state = self.js.op_state();
        let mut state = state.borrow_mut();
        let runtime = state.borrow_mut::<RuntimeState>();
        runtime
            .test
            .virtuals
            .borrow_mut()
            .insert(url.clone(), source.to_string());
        Ok(url)
    }
}

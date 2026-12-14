use super::*;

pub(crate) fn setpriv_command(spec: &SpawnSpec, uid: u32, gid: u32) -> io::Result<(String, Vec<String>)> {
    let setpriv = find_setpriv()?;
    let mut args = vec![
        setpriv.clone(),
        format!("--reuid={uid}"),
        format!("--regid={gid}"),
        "--init-groups".to_string(),
        "--".to_string(),
    ];
    args.extend(arguments(spec));
    Ok((setpriv, args))
}


pub(crate) const SETPRIV: [&str; 4] = [
    "/usr/bin/setpriv",
    "/bin/setpriv",
    "/usr/sbin/setpriv",
    "/sbin/setpriv",
];


pub(crate) fn find_setpriv() -> io::Result<String> {
    for path in SETPRIV {
        if std::path::Path::new(path).is_file() {
            return Ok(path.to_string());
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "rt:process: running as another user needs setpriv (util-linux)",
    ))
}


pub(crate) fn envp(spec: &SpawnSpec) -> io::Result<Vec<*mut libc::c_char>> {
    let mut pairs: Vec<(OsString, OsString)> = if spec.clear_env {
        Vec::new()
    } else {
        std::env::vars_os().collect()
    };
    for (key, value) in &spec.env {
        match pairs
            .iter_mut()
            .find(|(k, _)| k.as_bytes() == key.as_bytes())
        {
            Some(entry) => entry.1 = OsString::from(value),
            None => pairs.push((OsString::from(key), OsString::from(value))),
        }
    }
    let mut out = Vec::with_capacity(pairs.len() + 1);
    for (k, v) in pairs {
        let mut kv = k.into_vec();
        kv.push(b'=');
        kv.extend_from_slice(v.as_bytes());
        let c = CString::new(kv)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "env entry contains NUL"))?;
        out.push(c.into_raw());
    }
    out.push(std::ptr::null_mut());
    Ok(out)
}


pub(crate) fn pipe() -> io::Result<(RawFd, RawFd)> {
    let mut fds = [0 as RawFd; 2];
    // SAFETY: `fds` is a valid two-element array; `pipe2` fills it.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((fds[0], fds[1]))
}


pub(crate) fn close_all(ends: &[Option<RawFd>; 3]) {
    for fd in ends.iter().flatten() {
        // SAFETY: each fd was opened by `pipe` and is closed once here.
        unsafe { libc::close(*fd) };
    }
}


pub(crate) fn close2(a: RawFd, b: RawFd) {
    // SAFETY: both fds were opened by `pipe` and are closed once here.
    unsafe {
        libc::close(a);
        libc::close(b);
    }
}


pub(crate) fn cstr(bytes: &[u8]) -> io::Result<CString> {
    CString::new(bytes).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in literal"))
}


pub(crate) fn check(rc: i32) -> io::Result<()> {
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(rc))
    }
}

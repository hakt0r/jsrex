use std::path::Path;

pub fn euid() -> u32 {
    // SAFETY: `geteuid` is a read-only libc query with no preconditions.
    unsafe { libc::geteuid() }
}

pub fn is_root() -> bool {
    euid() == 0
}

pub fn user_manager_present() -> bool {
    Path::new(&format!("/run/user/{}/systemd/private", euid())).exists()
}

pub fn session_bus_present() -> bool {
    Path::new(&format!("/run/user/{}/bus", euid())).exists()
}

use super::*;

#[test]
fn a_plain_spawn_is_not_wrapped() {
    let spec = SpawnSpec::new("/usr/bin/id");
    let (program, args) = command_of(&spec).expect("plain command");
    assert_eq!(program, "/usr/bin/id");
    assert_eq!(args, ["/usr/bin/id"]);
}

#[test]
fn a_privilege_drop_goes_through_setpriv() {
    let mut spec = SpawnSpec::new("/usr/bin/id");
    spec.args = vec!["-u".to_string()];
    spec.uid = Some(4242);
    spec.gid = Some(4242);
    let (program, args) = command_of(&spec).expect("setpriv command");
    assert!(SETPRIV.contains(&program.as_str()));
    assert_eq!(args[0], program);
    assert_eq!(args[1], "--reuid=4242");
    assert_eq!(args[2], "--regid=4242");
    assert_eq!(args[3], "--init-groups");
    assert_eq!(args[4], "--");
    assert_eq!(&args[5..], ["/usr/bin/id", "-u"]);
}

#[test]
fn a_half_specified_drop_is_refused() {
    let mut spec = SpawnSpec::new("true");
    spec.uid = Some(1);
    assert!(command_of(&spec).is_err());
}

#[test]
fn pass_fds_maps_sources_to_three_and_four() {
    let (read3, write3) = pipe().expect("pipe 3");
    let (read4, write4) = pipe().expect("pipe 4");
    let mut spec = SpawnSpec::new("/bin/sh");
    spec.args = vec!["-c".to_string(), "printf a >&3; printf b >&4".to_string()];
    spec.stdout = Stdio::Null;
    spec.stderr = Stdio::Null;
    spec.pass_fds = vec![write3, write4];
    let spawned = spawn(&spec).expect("spawn mapped fds");
    unsafe {
        libc::close(write3);
        libc::close(write4);
    }
    let mut got3 = [0u8; 1];
    let mut got4 = [0u8; 1];
    // SAFETY: both read ends are live and each receives one byte.
    let n3 = unsafe { libc::read(read3, got3.as_mut_ptr().cast(), 1) };
    let n4 = unsafe { libc::read(read4, got4.as_mut_ptr().cast(), 1) };
    assert_eq!(n3, 1);
    assert_eq!(n4, 1);
    assert_eq!(&got3, b"a");
    assert_eq!(&got4, b"b");
    unsafe {
        libc::close(read3);
        libc::close(read4);
    }
    let mut status = 0;
    assert_eq!(unsafe { libc::waitpid(spawned.pid, &mut status, 0) }, spawned.pid);
    assert!(libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0);
}

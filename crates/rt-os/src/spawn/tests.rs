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

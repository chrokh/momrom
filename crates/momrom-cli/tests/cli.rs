use std::process::Command;

fn momrom() -> Command {
    Command::new(env!("CARGO_BIN_EXE_momrom"))
}

#[test]
fn help_lists_both_commands() {
    let out = momrom().arg("--help").output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("1g1r"));
    assert!(text.contains("clean"));
}

#[test]
fn dat_is_required() {
    let out = momrom().args(["clean", "in", "out"]).output().unwrap();
    assert!(!out.status.success());
}

#[test]
fn unknown_include_type_is_rejected() {
    let out = momrom()
        .args(["clean", "--dat", "x", "--include", "pirate", "in", "out"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("pirate"));
}

#[test]
fn missing_dat_gives_readable_error() {
    let out = momrom()
        .args(["clean", "--dat", "does-not-exist.xml", "in", "out"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("does-not-exist.xml"));
}

#[test]
fn priority_is_validated() {
    let out = momrom()
        .args(["1g1r", "--dat", "x", "--priority", "parent", "in", "out"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("parent"));

    let out = momrom()
        .args([
            "1g1r",
            "--dat",
            "x",
            "--priority",
            "region,region",
            "in",
            "out",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("more than once"));
}

#[test]
fn clean_has_no_priority_flag() {
    let out = momrom()
        .args(["clean", "--dat", "x", "--priority", "region", "in", "out"])
        .output()
        .unwrap();
    assert!(!out.status.success());
}

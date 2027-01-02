//! The gate that keeps injected libraries inside their application. The gate
//! itself stands for a library here: what matters is who gets it.

use std::{fs, path::Path, process::Command};

/// A program that runs `python` code, telling whether a process has the gate.
const PRELUDE: &str = r#"
import os, subprocess, sys
def has(command, **how):
    return 'gate.so' in subprocess.run(command, capture_output=True, text=True, **how).stdout
maps = ['cat', '/proc/self/maps']
itself = [sys.executable, '-c', 'print(open("/proc/self/maps").read())']
"#;

#[test]
fn only_the_application_keeps_the_libraries() {
    let folder = std::env::temp_dir().join(format!("lume-gate-{}", std::process::id()));
    let app = folder.join("app");
    fs::create_dir_all(&app).unwrap();
    let gate = folder.join("gate.so");
    let built = Command::new("cc")
        .args([
            "-shared", "-fPIC", "-O2", "-Wall", "-Wextra", "-Werror", "-o",
        ])
        .arg(&gate)
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/gate/lume-gate.c"))
        .arg("-ldl")
        .env_remove("LD_PRELOAD")
        .status()
        .unwrap();
    assert!(built.success());
    // A program in the application's own folder, next to the one that runs it.
    let (main, helper) = (app.join("main"), app.join("helper"));
    fs::copy("/usr/bin/find", &main).unwrap();
    fs::copy("/usr/bin/cat", &helper).unwrap();

    let run = |program: &Path, arguments: &[&str]| {
        let output = Command::new(program)
            .args(arguments)
            .env("LD_PRELOAD", &gate)
            .env("PATH", "/usr/bin:/bin")
            .output()
            .unwrap();
        assert!(
            output.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    let has =
        |program: &str, arguments: &[&str]| run(Path::new(program), arguments).contains("gate.so");
    let maps = "/proc/self/maps";

    // A wrapper that becomes the application passes the libraries on.
    assert!(has("/usr/bin/bash", &["-c", "exec cat /proc/self/maps"]));
    assert!(has(
        "/usr/bin/bash",
        &["-c", "exec sh -c 'exec env cat /proc/self/maps'"]
    ));
    // One that writes its own list keeps both.
    assert!(has(
        "/usr/bin/bash",
        &["-c", "LD_PRELOAD=libm.so.6 exec cat /proc/self/maps"]
    ));
    // A script's own commands get nothing; the program it runs for itself does.
    assert!(!has("/usr/bin/bash", &["-c", "cat /proc/self/maps; true"]));
    let script = format!("{} {maps}; true", helper.display());
    assert!(has("/usr/bin/bash", &["-c", &script]));
    // Named from where the script stands, it is judged the same way.
    let from = |folder: &Path, name: &str| {
        let script = format!("cd {} && ./{name} {maps}; true", folder.display());
        has("/usr/bin/bash", &["-c", &script])
    };
    assert!(from(&app, "helper"));
    assert!(!from(Path::new("/usr/bin"), "cat"));
    assert!(!from(Path::new("/usr/lib"), "../bin/cat"));
    // A program in the application's folder is part of it, and others are not.
    let main = main.to_str().unwrap();
    assert!(has(
        main,
        &[
            ".",
            "-maxdepth",
            "0",
            "-exec",
            helper.to_str().unwrap(),
            maps,
            ";"
        ]
    ));
    assert!(!has(
        main,
        &[".", "-maxdepth", "0", "-exec", "cat", maps, ";"]
    ));

    // The application: clean environment, whichever way it starts things.
    let code = format!(
        "{PRELUDE}
assert 'LD_PRELOAD' not in os.environ
assert not has(maps)
assert not has(maps, close_fds=False)
assert not has('cat /proc/self/maps', shell=True)
assert not has(maps, env=dict(os.environ))
assert has(itself)
assert has(itself, close_fds=False)
os.execvp('cat', maps)
"
    );
    assert!(has("/usr/bin/python3", &["-c", &code]));
    fs::remove_dir_all(folder).unwrap();
}

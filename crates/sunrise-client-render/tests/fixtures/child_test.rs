//! Re-running one test of this binary in a child process, and proving the child ran it.
use std::process::Command;

/// The libtest name of the test fn it is written in (`pack_terrain_normals`), so the name the
/// child is filtered by is the fn's own. The closure's type path is `crate::module::fn::{{closure}}`.
macro_rules! this_test {
    () => {{
        let path = std::any::type_name_of_val(&|| {});
        path.strip_suffix("::{{closure}}")
            .and_then(|path| path.split_once("::"))
            .expect("a closure's type path")
            .1
    }};
}

/// Runs the ignored test `test` alone in a child of this test binary, `configure` setting up the
/// command, and keeps the child's text in the log. libtest exits 0 when the filter matches
/// nothing, so the child's report must also show `test <test> ... ok` and one test passed.
pub(super) fn run_ignored(test: &str, configure: impl FnOnce(&mut Command)) {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args([
        "--exact",
        test,
        "--ignored",
        "--nocapture",
        "--test-threads=1",
    ]);
    configure(&mut command);
    let output = command.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    print!("{stdout}");
    eprint!("{stderr}");
    assert!(
        output.status.success(),
        "child test {test} failed: {}",
        output.status
    );
    assert!(
        stdout
            .lines()
            .any(|line| line == format!("test {test} ... ok"))
            && stdout
                .lines()
                .any(|line| line.starts_with("test result: ok. 1 passed;")),
        "child test {test}: the filter {test:?} did not run exactly one passing test"
    );
}

//! Run a daily that changes process-wide fixtures on its own.

/// True inside the fresh test process. The original test waits for that process and returns.
pub(crate) fn isolated(test: &str) -> bool {
    const CHILD: &str = "SUNRISE_RENDER_ISOLATED_TEST";
    if std::env::var(CHILD).as_deref() == Ok(test) {
        return true;
    }
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args(["--ignored", "--exact", test, "--test-threads=1"])
        .env(CHILD, test);
    let output = command.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    print!("{stdout}");
    eprint!("{stderr}");
    assert!(
        output.status.success(),
        "isolated test {test}: {}",
        output.status
    );
    // libtest exits 0 when the filter matches nothing: a stale name must not pass.
    assert!(
        stdout
            .lines()
            .any(|line| line == format!("test {test} ... ok"))
            && stdout
                .lines()
                .any(|line| line.starts_with("test result: ok. 1 passed;")),
        "isolated test {test}: the filter {test:?} did not run exactly one passing test"
    );
    false
}

use std::process::Command;

#[test]
fn version_flag_reports_build_version_without_starting_service() {
    let output = Command::new(env!("CARGO_BIN_EXE_chetor"))
        .arg("--version")
        .env("CHETOR_HOME", "/path/that/must/not/be/read")
        .output()
        .expect("run chetor --version");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        format!("chetor {}", env!("CARGO_PKG_VERSION"))
    );
    assert!(output.stderr.is_empty());
}

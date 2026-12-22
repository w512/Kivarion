use std::{fs, path::Path, process::Command};

#[test]
fn existing_destination_survives_an_attempted_upgrade() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/TestDatabase.kdbx");
    let original = fs::read(&source).unwrap();
    let dir = std::env::temp_dir().join(format!("kivarion-compat-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let output = dir.join("copy.kdbx");
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_kivarion-compat"))
            .arg(&source)
            .arg(&output)
            .arg("fixture")
            .output()
            .unwrap()
    };
    let first = run();
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let copy = fs::read(&output).unwrap();
    assert_eq!(
        keepass::Database::get_version(&mut copy.as_slice()).unwrap(),
        keepass::DatabaseVersion::KDB4(1)
    );
    assert!(!run().status.success());
    assert!(fs::read(&output).unwrap() == copy);
    assert!(fs::read(&source).unwrap() == original);
    fs::remove_file(output).unwrap();
    fs::remove_dir(dir).unwrap();
}

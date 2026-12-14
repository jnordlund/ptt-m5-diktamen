use ptt_bridge::logging::RotatingFile;
use std::io::Write;

#[test]
fn appends_to_existing_log_and_rotates_to_single_backup_past_limit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("logs").join("ptt-bridge.log");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "old\n").unwrap();
    let backup = path.with_file_name("ptt-bridge.log.1");

    let log = RotatingFile::open(&path, 20).unwrap();
    let mut w = log.clone();
    w.write_all(b"aaaaaaaaa\n").unwrap(); // 4 + 10 = 14 bytes, fits
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "old\naaaaaaaaa\n");
    assert!(!backup.exists());

    w.write_all(b"bbbbbbbbb\n").unwrap(); // would exceed 20 -> rotate first
    assert_eq!(
        std::fs::read_to_string(&backup).unwrap(),
        "old\naaaaaaaaa\n"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "bbbbbbbbb\n");

    let mut other = log.clone();
    other.write_all(b"ccccccccc\n").unwrap(); // 20 bytes exactly, fits
    other.write_all(b"ddddddddd\n").unwrap(); // rotate again, old backup replaced
    assert_eq!(
        std::fs::read_to_string(&backup).unwrap(),
        "bbbbbbbbb\nccccccccc\n"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "ddddddddd\n");
}

#[test]
fn creates_missing_log_directory() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a").join("b").join("x.log");
    let mut w = RotatingFile::open(&path, 1024).unwrap();
    w.write_all(b"hi\n").unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "hi\n");
}

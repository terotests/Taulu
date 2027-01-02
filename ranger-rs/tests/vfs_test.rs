use ranger::prelude::*;

use crate::vfs::*;

/// A path in a temporary folder (under `target/`) that no other test uses, without a file.
pub fn scratch(name: &str) -> string {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("test-files");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(name);
    let _ = std::fs::remove_file(&path);
    path.to_string_lossy().to_string()
}

#[test]
fn open_creates_a_missing_file_empty() {
    let d = open(&scratch("vfs-create"));
    assert_eq!((d.fd >= 0, size(&d)), (true, 0));
}

#[test]
fn open_fails_where_no_file_can_be() {
    let d = open(&format!("{}/no/such/folder", scratch("vfs-missing")));
    assert_eq!(d.fd, -1);
}

#[test]
fn append_adds_at_the_end() {
    let d = open(&scratch("vfs-append"));
    append(&d, "abc");
    append(&d, "de");
    assert_eq!((read(&d, 0), size(&d)), ("abcde".to_string(), 5));
}

#[test]
fn read_starts_at_a_byte_offset() {
    let d = open(&scratch("vfs-read"));
    append(&d, "äb€c");
    assert_eq!(read(&d, 2), "b€c");
}

#[test]
fn read_after_the_end_is_empty() {
    let d = open(&scratch("vfs-read-end"));
    append(&d, "ab");
    assert_eq!(read(&d, 2), "");
}

#[test]
fn what_is_appended_is_in_the_file_for_another_opener() {
    let path = scratch("vfs-other");
    let d = open(&path);
    append(&d, "x\ny");
    flush(&d);
    assert_eq!(read(&open(&path), 0), "x\ny");
}

#[test]
fn cut_shortens_the_file_and_append_goes_after_it() {
    let d = open(&scratch("vfs-cut"));
    append(&d, "abcdef");
    cut(&d, 2);
    append(&d, "z");
    assert_eq!(read(&d, 0), "abz");
}

#[test]
fn flush_succeeds_on_an_open_file() {
    let d = open(&scratch("vfs-flush"));
    append(&d, "a");
    assert!(flush(&d));
}

#[test]
fn an_exclusive_lock_is_taken_and_let_go() {
    let d = open(&scratch("vfs-lock"));
    assert_eq!((lock(&d, true), unlock(&d)), (true, true));
}

#[test]
fn two_openers_may_hold_the_shared_lock_at_once() {
    let path = scratch("vfs-shared");
    let a = open(&path);
    let b = open(&path);
    assert_eq!((lock(&a, false), lock(&b, false), unlock(&a), unlock(&b)), (true, true, true, true));
}

#[test]
fn the_exclusive_lock_is_free_after_the_shared_ones_are_let_go() {
    let path = scratch("vfs-free");
    let a = open(&path);
    let b = open(&path);
    lock(&a, false);
    unlock(&a);
    assert_eq!((lock(&b, true), unlock(&b)), (true, true));
}

#[test]
fn open_existing_does_not_create_a_file() {
    let path = scratch("vfs-existing-none");
    assert_eq!((open_existing(&path).fd, std::path::Path::new(&path).exists()), (-1, false));
}

#[test]
fn open_existing_reads_and_appends_to_a_file_that_is_there() {
    let path = scratch("vfs-existing");
    append(&open(&path), "ab");
    let d = open_existing(&path);
    append(&d, "c");
    assert_eq!(read(&d, 0), "abc");
}

#[test]
fn a_closed_file_lets_go_of_its_lock() {
    let path = scratch("vfs-close");
    let a = open(&path);
    lock(&a, true);
    let closed = close(&a);
    let b = open(&path);
    assert_eq!((closed, lock(&b, true), unlock(&b)), (true, true, true));
}

#[test]
fn rename_puts_a_file_in_the_place_of_another() {
    let from = scratch("vfs-rename-from");
    let to = scratch("vfs-rename-to");
    append(&open(&from), "new");
    append(&open(&to), "old");
    let ok = rename(&from, &to);
    assert_eq!((ok, read(&open(&to), 0), std::path::Path::new(&from).exists()), (true, "new".to_string(), false));
}

#[test]
fn rename_of_a_missing_file_fails_and_leaves_the_other() {
    let to = scratch("vfs-rename-keep");
    append(&open(&to), "old");
    assert_eq!((rename(&scratch("vfs-rename-none"), &to), read(&open(&to), 0)), (false, "old".to_string()));
}

#[test]
fn a_file_open_before_a_rename_still_reads_the_old_one() {
    let from = scratch("vfs-rename-open-from");
    let to = scratch("vfs-rename-open-to");
    let old = open(&to);
    append(&old, "old");
    append(&open(&from), "new");
    rename(&from, &to);
    assert_eq!((read(&old, 0), read(&open(&to), 0)), ("old".to_string(), "new".to_string()));
}

#[test]
fn first_line_reads_the_file_at_a_path_up_to_its_line_break() {
    let path = scratch("vfs-first");
    append(&open(&path), "taulu 1 2 30\nR 1 2\n");
    assert_eq!(first_line(&path), "taulu 1 2 30");
}

#[test]
fn first_line_of_a_file_without_a_line_break_is_all_of_it() {
    let path = scratch("vfs-first-all");
    append(&open(&path), "taulu");
    assert_eq!(first_line(&path), "taulu");
}

#[test]
fn first_line_of_a_missing_file_is_empty() {
    assert_eq!(first_line(&scratch("vfs-first-none")), "");
}

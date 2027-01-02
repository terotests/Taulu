use super::*;

/// A new path in a temporary folder of its own.
fn path(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("taulu-vfs-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("db").to_string_lossy().into_owned()
}

fn with_bytes(name: &str, bytes: &[u8]) -> Vfs {
    let mut vfs = Vfs::open(&path(name)).unwrap();
    vfs.append(bytes).unwrap();
    vfs
}

case!(open_creates_an_empty_file, Vfs::open(&path("create")).and_then(|v| v.len()), Ok(0));
case!(open_keeps_what_is_there, { let p = path("keep"); Vfs::open(&p).unwrap().append(b"abc").unwrap(); Vfs::open(&p).unwrap().len() }, Ok(3));
case!(open_of_a_folder_that_is_not_there_fails, Vfs::open("/nonexistent-taulu/x/db").err(), Some(Error::Storage));
case!(append_writes_at_the_end, { let mut v = with_bytes("append", b"ab"); v.append(b"cd").unwrap(); v.read_from(0) }, Ok(b"abcd".to_vec()));
case!(read_from_an_offset_gives_the_rest, with_bytes("from", b"abcd").read_from(1), Ok(b"bcd".to_vec()));
case!(read_from_the_end_gives_nothing, with_bytes("end", b"ab").read_from(2), Ok(Vec::new()));
case!(read_gives_at_most_the_length, (with_bytes("read", b"abcd").read(1, 2), with_bytes("short", b"ab").read(0, 9)), (Ok(b"bc".to_vec()), Ok(b"ab".to_vec())));
case!(cut_shortens_the_file, { let mut v = with_bytes("cut", b"abcd"); v.cut(1).unwrap(); v.read_from(0) }, Ok(b"a".to_vec()));
case!(flush_succeeds_on_a_file, with_bytes("flush", b"a").flush(), Ok(()));
case!(take_and_release_the_lock, {
    let mut v = with_bytes("lock", b"");
    let kinds = [Lock::Shared, Lock::Exclusive, Lock::None].map(|l| { v.take(l).unwrap(); v.lock() });
    v.take(Lock::Exclusive).unwrap();
    v.release().unwrap();
    (kinds, v.lock())
}, ([Lock::Shared, Lock::Exclusive, Lock::None], Lock::None));
case!(two_shared_locks_go_together, {
    let p = path("shared");
    let (mut a, mut b) = (Vfs::open(&p).unwrap(), Vfs::open(&p).unwrap());
    (a.take(Lock::Shared), b.take(Lock::Shared))
}, (Ok(()), Ok(())));
case!(an_exclusive_lock_keeps_others_out, {
    let p = path("exclusive");
    let (mut a, b) = (Vfs::open(&p).unwrap(), Vfs::open(&p).unwrap());
    a.take(Lock::Exclusive).unwrap();
    let blocked = b.file.try_lock_shared().is_err();
    a.release().unwrap();
    (blocked, b.file.try_lock_shared().is_ok())
}, (true, true));
case!(open_existing_makes_no_file, { let p = path("existing"); (Vfs::open_existing(&p).err(), std::path::Path::new(&p).exists()) }, (Some(Error::Storage), false));
case!(open_existing_opens_a_file_that_is_there, { let p = path("there"); Vfs::open(&p).unwrap().append(b"abc").unwrap(); Vfs::open_existing(&p).unwrap().len() }, Ok(3));
case!(one_file_may_be_written_in_two_ways, {
    let p = path("same");
    Vfs::open(&p).unwrap();
    (same_file(&p, &p.replace("/db", "/./db")), same_file("nowhere", "nowhere"), same_file(&p, "nowhere"))
}, (true, true, false));

// VACUUM: the first line at a path, and renaming over a file
case!(first_line_gives_the_line_with_its_newline, { let p = path("line"); std::fs::write(&p, b"taulu 1 2 3\nR 1 2\n").unwrap(); first_line(&p) }, Ok(b"taulu 1 2 3\n".to_vec()));
case!(first_line_without_a_newline_gives_what_is_there, { let p = path("noline"); std::fs::write(&p, b"taulu").unwrap(); first_line(&p) }, Ok(b"taulu".to_vec()));
case!(first_line_reads_at_most_line_bytes, { let p = path("longline"); std::fs::write(&p, vec![b'x'; LINE * 2]).unwrap(); first_line(&p).map(|l| l.len()) }, Ok(LINE));
case!(first_line_of_no_file_is_storage, first_line("/nonexistent-taulu/db").err(), Some(Error::Storage));
case!(first_line_reads_the_file_now_at_the_path, {
    let p = path("moved");
    let mut old = Vfs::open(&p).unwrap();
    old.append(b"old\n").unwrap();
    std::fs::write(format!("{}.new", p), b"new\n").unwrap();
    rename(&format!("{}.new", p), &p).unwrap();
    (first_line(&p), old.read_from(0))
}, (Ok(b"new\n".to_vec()), Ok(b"old\n".to_vec())));
case!(rename_puts_the_file_in_the_place_of_the_other, {
    let p = path("rename");
    std::fs::write(&p, b"a").unwrap();
    std::fs::write(format!("{}.vacuum", p), b"b").unwrap();
    rename(&format!("{}.vacuum", p), &p).unwrap();
    (std::fs::read(&p).unwrap(), std::path::Path::new(&format!("{}.vacuum", p)).exists())
}, (b"b".to_vec(), false));
case!(rename_of_no_file_is_storage_and_keeps_the_other, {
    let p = path("norename");
    std::fs::write(&p, b"a").unwrap();
    (rename(&format!("{}.vacuum", p), &p).err(), std::fs::read(&p).unwrap())
}, (Some(Error::Storage), b"a".to_vec()));

//! The database file as the operating system gives it: open or create, read
//! from an offset, append, cut at a length, flush to disk, take and let go of
//! the shared or exclusive lock, close; put a file in the place of another
//! and read the first line of the file at a path. Nothing else in the program touches files.
//!
//! Each operation is written for every target. Rust, Go, C++, Python and PHP
//! keep the file open and lock it with `flock`; JavaScript and Java have no
//! advisory file lock in their standard library, so there locking does
//! nothing and one process at a time may use the file.
use ranger::prelude::*;

/// An open database file; `fd` is the operating system's number for it (or
/// the place in a table of open files), -1 when it could not be opened.
pub struct Disk {
    pub fd: int,
}

#[ranger::target(rust)]
static FILES: std::sync::Mutex<std::collections::BTreeMap<int, std::fs::File>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Opens the file for reading and appending, creating it when it does not exist.
pub fn open(path: &str) -> Disk {
    let fd: int = ranger::native!(
        rust: {
            match std::fs::OpenOptions::new().read(true).append(true).create(true).open(path) {
                Ok(f) => {
                    let mut files = FILES.lock().unwrap();
                    let fd = files.last_key_value().map_or(0, |last| *last.0 + 1);
                    files.insert(fd, f);
                    fd
                }
                Err(_) => -1,
            }
        },
        es6: "taulu_open({path})",
        es6_polyfill: "function taulu_open(p) { try { return require('fs').openSync(p, 'a+'); } catch (e) { return -1; } }",
        go: "taulu_open({path})",
        go_import: "os",
        go_polyfill: "var taulu_files []*os.File\nfunc taulu_open(p string) int64 { f, err := os.OpenFile(p, os.O_RDWR|os.O_APPEND|os.O_CREATE, 0666); if err != nil { return -1 }; taulu_files = append(taulu_files, f); return int64(len(taulu_files) - 1) }",
        cpp: "taulu_open({path})",
        cpp_polyfill: "#include <fcntl.h>\n#include <unistd.h>\n#include <sys/file.h>\n#include <sys/stat.h>\nstatic int taulu_open(const std::string& p) { return open(p.c_str(), O_RDWR | O_APPEND | O_CREAT, 0666); }",
        python: "taulu_open({path})",
        python_polyfill: "import os, fcntl\ndef taulu_open(p):\n    try:\n        return os.open(p, os.O_RDWR | os.O_APPEND | os.O_CREAT, 0o666)\n    except OSError:\n        return -1\n",
        php: "taulu_open({path})",
        php_polyfill: "function taulu_open($p) { $h = @fopen($p, 'a+'); if ($h === false) { return -1; } $GLOBALS['taulu_files'][] = $h; return count($GLOBALS['taulu_files']) - 1; }",
        java7: "TauluFile.open({path})",
        java7_polyfill: "static class TauluFile { static java.util.ArrayList<String> paths = new java.util.ArrayList<String>(); static Integer open(String p) { try { new java.io.RandomAccessFile(p, \"rw\").close(); paths.add(p); return paths.size() - 1; } catch (java.io.IOException e) { return -1; } } static Integer size(Integer fd) { java.io.File f = new java.io.File(paths.get(fd)); return f.exists() ? (int) f.length() : -1; } static String read(Integer fd, Integer from) { try (java.io.RandomAccessFile f = new java.io.RandomAccessFile(paths.get(fd), \"r\")) { byte[] b = new byte[(int) Math.max(0, f.length() - from)]; f.seek(from); f.readFully(b); return new String(b, java.nio.charset.StandardCharsets.UTF_8); } catch (java.io.IOException e) { return \"\"; } } static Boolean append(Integer fd, String t) { try (java.io.FileOutputStream f = new java.io.FileOutputStream(paths.get(fd), true)) { f.write(t.getBytes(java.nio.charset.StandardCharsets.UTF_8)); f.getFD().sync(); return true; } catch (java.io.IOException e) { return false; } } static Boolean cut(Integer fd, Integer n) { try (java.io.RandomAccessFile f = new java.io.RandomAccessFile(paths.get(fd), \"rw\")) { f.setLength(n); return true; } catch (java.io.IOException e) { return false; } } static Boolean rename(String a, String b) { try { java.nio.file.Files.move(java.nio.file.Paths.get(a), java.nio.file.Paths.get(b), java.nio.file.StandardCopyOption.REPLACE_EXISTING, java.nio.file.StandardCopyOption.ATOMIC_MOVE); return true; } catch (Exception e) { return false; } } static String firstLine(String p) { try (java.io.FileInputStream f = new java.io.FileInputStream(p)) { byte[] b = new byte[255]; int got = 0; while (got < 255) { int k = f.read(b, got, 255 - got); if (k <= 0) { break; } got += k; } int n = 0; while (n < got && b[n] != 10) { n++; } return new String(b, 0, n, java.nio.charset.StandardCharsets.UTF_8); } catch (java.io.IOException e) { return \"\"; } } }",
    );
    Disk { fd: fd }
}

/// Opens a file that exists for reading and appending.
pub fn open_existing(path: &str) -> Disk {
    let fd: int = ranger::native!(
        rust: {
            match std::fs::OpenOptions::new().read(true).append(true).open(path) {
                Ok(f) => {
                    let mut files = FILES.lock().unwrap();
                    let fd = files.last_key_value().map_or(0, |last| *last.0 + 1);
                    files.insert(fd, f);
                    fd
                }
                Err(_) => -1,
            }
        },
        es6: "taulu_open_existing({path})",
        es6_polyfill: "function taulu_open_existing(p) { try { const fs = require('fs'); return fs.openSync(p, fs.constants.O_RDWR | fs.constants.O_APPEND); } catch (e) { return -1; } }",
        go: "taulu_open_existing({path})",
        go_import: "os",
        go_polyfill: "func taulu_open_existing(p string) int64 { f, err := os.OpenFile(p, os.O_RDWR|os.O_APPEND, 0666); if err != nil { return -1 }; taulu_files = append(taulu_files, f); return int64(len(taulu_files) - 1) }",
        cpp: "::open(({path}).c_str(), O_RDWR | O_APPEND)",
        python: "taulu_open_existing({path})",
        python_polyfill: "def taulu_open_existing(p):\n    try:\n        return os.open(p, os.O_RDWR | os.O_APPEND)\n    except OSError:\n        return -1\n",
        php: "(is_file({path}) ? taulu_open({path}) : -1)",
        java7: "(new java.io.File({path}).isFile() ? TauluFile.open({path}) : -1)",
    );
    Disk { fd: fd }
}

/// Lets go of an open file, and of its lock.
pub fn close(d: &Disk) -> bool {
    let fd = d.fd;
    let ok: bool = ranger::native!(
        rust: { FILES.lock().unwrap().remove(&fd).is_some() },
        es6: "taulu_close({fd})",
        es6_polyfill: "function taulu_close(fd) { try { require('fs').closeSync(fd); return true; } catch (e) { return false; } }",
        go: "(taulu_files[{fd}].Close() == nil)",
        cpp: "(::close({fd}) == 0)",
        python: "taulu_close({fd})",
        python_polyfill: "def taulu_close(fd):\n    try:\n        os.close(fd)\n        return True\n    except OSError:\n        return False\n",
        php: "fclose($GLOBALS['taulu_files'][{fd}])",
        java7: "(({fd}) >= 0)",
    );
    ok
}

/// The length of the file in bytes, or -1.
pub fn size(d: &Disk) -> int {
    let fd = d.fd;
    let n: int = ranger::native!(
        rust: {
            match FILES.lock().unwrap()[&fd].metadata() {
                Ok(m) => m.len() as int,
                Err(_) => -1,
            }
        },
        es6: "taulu_size({fd})",
        es6_polyfill: "function taulu_size(fd) { try { return require('fs').fstatSync(fd).size; } catch (e) { return -1; } }",
        go: "taulu_size({fd})",
        go_polyfill: "func taulu_size(fd int64) int64 { st, err := taulu_files[fd].Stat(); if err != nil { return -1 }; return st.Size() }",
        cpp: "taulu_size({fd})",
        cpp_polyfill: "static int taulu_size(int fd) { struct stat st; if (fstat(fd, &st) != 0) { return -1; } return (int) st.st_size; }",
        python: "taulu_size({fd})",
        python_polyfill: "def taulu_size(fd):\n    try:\n        return os.fstat(fd).st_size\n    except OSError:\n        return -1\n",
        php: "taulu_size({fd})",
        php_polyfill: "function taulu_size($fd) { $st = fstat($GLOBALS['taulu_files'][$fd]); return $st === false ? -1 : $st['size']; }",
        java7: "TauluFile.size({fd})",
    );
    n
}

/// The bytes from `offset` to the end, as UTF-8 text.
pub fn read(d: &Disk, offset: int) -> string {
    let fd = d.fd;
    let s: string = ranger::native!(
        rust: {
            use std::io::{Read, Seek};
            let files = FILES.lock().unwrap();
            let mut f = &files[&fd];
            let mut b: Vec<u8> = Vec::new();
            if f.seek(std::io::SeekFrom::Start(offset as u64)).is_ok() && f.read_to_end(&mut b).is_ok() {
                String::from_utf8_lossy(&b).into_owned()
            } else {
                String::new()
            }
        },
        es6: "taulu_read({fd}, {offset})",
        es6_polyfill: "function taulu_read(fd, from) { try { const fs = require('fs'); const n = fs.fstatSync(fd).size - from; if (n <= 0) { return ''; } const b = Buffer.alloc(n); let got = 0; while (got < n) { const k = fs.readSync(fd, b, got, n - got, from + got); if (k <= 0) { break; } got += k; } return b.toString('utf8', 0, got); } catch (e) { return ''; } }",
        go: "taulu_read({fd}, {offset})",
        go_polyfill: "func taulu_read(fd int64, from int64) string { f := taulu_files[fd]; st, err := f.Stat(); if err != nil || st.Size() <= from { return \"\" }; b := make([]byte, st.Size()-from); n, _ := f.ReadAt(b, from); return string(b[:n]) }",
        cpp: "taulu_read({fd}, {offset})",
        cpp_polyfill: "static std::string taulu_read(int fd, long from) { std::string out; char buf[65536]; long at = from; for (;;) { ssize_t k = pread(fd, buf, sizeof buf, at); if (k <= 0) { break; } out.append(buf, k); at += k; } return out; }",
        python: "taulu_read({fd}, {offset})",
        python_polyfill: "def taulu_read(fd, start):\n    parts = []\n    try:\n        while True:\n            b = os.pread(fd, 1 << 20, start)\n            if not b:\n                break\n            parts.append(b)\n            start += len(b)\n    except OSError:\n        pass\n    return b''.join(parts).decode('utf-8', 'replace')\n",
        php: "taulu_read({fd}, {offset})",
        php_polyfill: "function taulu_read($fd, $from) { $h = $GLOBALS['taulu_files'][$fd]; if (fseek($h, $from) !== 0) { return ''; } $s = stream_get_contents($h); return $s === false ? '' : $s; }",
        java7: "TauluFile.read({fd}, {offset})",
    );
    s
}

/// Writes `text` at the end of the file.
pub fn append(d: &Disk, text: &str) -> bool {
    let fd = d.fd;
    let ok: bool = ranger::native!(
        rust: {
            use std::io::Write;
            (&FILES.lock().unwrap()[&fd]).write_all(text.as_bytes()).is_ok()
        },
        es6: "taulu_append({fd}, {text})",
        es6_polyfill: "function taulu_append(fd, t) { try { const fs = require('fs'); const b = Buffer.from(t, 'utf8'); let put = 0; while (put < b.length) { put += fs.writeSync(fd, b, put, b.length - put); } return true; } catch (e) { return false; } }",
        go: "taulu_append({fd}, {text})",
        go_polyfill: "func taulu_append(fd int64, t string) bool { _, err := taulu_files[fd].WriteString(t); return err == nil }",
        cpp: "taulu_append({fd}, {text})",
        cpp_polyfill: "static bool taulu_append(int fd, const std::string& t) { size_t put = 0; while (put < t.size()) { ssize_t k = write(fd, t.data() + put, t.size() - put); if (k <= 0) { return false; } put += k; } return true; }",
        python: "taulu_append({fd}, {text})",
        python_polyfill: "def taulu_append(fd, t):\n    b = t.encode('utf-8')\n    try:\n        while b:\n            b = b[os.write(fd, b):]\n        return True\n    except OSError:\n        return False\n",
        php: "taulu_append({fd}, {text})",
        php_polyfill: "function taulu_append($fd, $t) { $h = $GLOBALS['taulu_files'][$fd]; $put = 0; while ($put < strlen($t)) { $k = fwrite($h, substr($t, $put)); if ($k === false || $k === 0) { return false; } $put += $k; } return fflush($h); }",
        java7: "TauluFile.append({fd}, {text})",
    );
    ok
}

/// Cuts the file to `length` bytes.
pub fn cut(d: &Disk, length: int) -> bool {
    let fd = d.fd;
    let ok: bool = ranger::native!(
        rust: { FILES.lock().unwrap()[&fd].set_len(length as u64).is_ok() },
        es6: "taulu_cut({fd}, {length})",
        es6_polyfill: "function taulu_cut(fd, n) { try { require('fs').ftruncateSync(fd, n); return true; } catch (e) { return false; } }",
        go: "(taulu_files[{fd}].Truncate({length}) == nil)",
        cpp: "(ftruncate({fd}, {length}) == 0)",
        python: "taulu_cut({fd}, {length})",
        python_polyfill: "def taulu_cut(fd, n):\n    try:\n        os.ftruncate(fd, n)\n        return True\n    except OSError:\n        return False\n",
        php: "ftruncate($GLOBALS['taulu_files'][{fd}], {length})",
        java7: "TauluFile.cut({fd}, {length})",
    );
    ok
}

/// Makes sure that what was written is on the disk.
pub fn flush(d: &Disk) -> bool {
    let fd = d.fd;
    let ok: bool = ranger::native!(
        rust: { FILES.lock().unwrap()[&fd].sync_data().is_ok() },
        es6: "taulu_flush({fd})",
        es6_polyfill: "function taulu_flush(fd) { try { require('fs').fsyncSync(fd); return true; } catch (e) { return false; } }",
        go: "(taulu_files[{fd}].Sync() == nil)",
        cpp: "(fsync({fd}) == 0)",
        python: "taulu_flush({fd})",
        python_polyfill: "def taulu_flush(fd):\n    try:\n        os.fsync(fd)\n        return True\n    except OSError:\n        return False\n",
        php: "fsync($GLOBALS['taulu_files'][{fd}])",
        java7: "(({fd}) >= 0)",
    );
    ok
}

/// Waits for the lock of the file: exclusive to change it, shared to read it.
pub fn lock(d: &Disk, exclusive: bool) -> bool {
    let fd = d.fd;
    let ok: bool = ranger::native!(
        rust: {
            // a copy of the handle shares the lock, and waiting for the lock
            // does not keep the table of files; WebAssembly has no file locks
            let copy = FILES.lock().unwrap()[&fd].try_clone();
            match copy {
                _ if cfg!(target_os = "wasi") => true,
                Ok(f) => {
                    if exclusive {
                        f.lock().is_ok()
                    } else {
                        f.lock_shared().is_ok()
                    }
                }
                Err(_) => false,
            }
        },
        es6: "({fd} >= 0)",
        go: "taulu_flock({fd}, taulu_how({exclusive}))",
        go_import: "syscall",
        go_polyfill: "func taulu_flock(fd int64, how int) bool { for { err := syscall.Flock(int(taulu_files[fd].Fd()), how); if err != syscall.EINTR { return err == nil } } }\nfunc taulu_how(exclusive bool) int { if exclusive { return syscall.LOCK_EX }; return syscall.LOCK_SH }",
        cpp: "(flock({fd}, {exclusive} ? LOCK_EX : LOCK_SH) == 0)",
        python: "taulu_lock({fd}, {exclusive})",
        python_polyfill: "def taulu_lock(fd, exclusive):\n    try:\n        fcntl.flock(fd, fcntl.LOCK_EX if exclusive else fcntl.LOCK_SH)\n        return True\n    except OSError:\n        return False\n",
        php: "flock($GLOBALS['taulu_files'][{fd}], {exclusive} ? LOCK_EX : LOCK_SH)",
        java7: "(({fd}) >= 0)",
    );
    ok
}

/// Lets go of the lock.
pub fn unlock(d: &Disk) -> bool {
    let fd = d.fd;
    let ok: bool = ranger::native!(
        rust: { cfg!(target_os = "wasi") || FILES.lock().unwrap()[&fd].unlock().is_ok() },
        es6: "({fd} >= 0)",
        go: "taulu_flock({fd}, syscall.LOCK_UN)",
        go_import: "syscall",
        cpp: "(flock({fd}, LOCK_UN) == 0)",
        python: "taulu_unlock({fd})",
        python_polyfill: "def taulu_unlock(fd):\n    try:\n        fcntl.flock(fd, fcntl.LOCK_UN)\n        return True\n    except OSError:\n        return False\n",
        php: "flock($GLOBALS['taulu_files'][{fd}], LOCK_UN)",
        java7: "(({fd}) >= 0)",
    );
    ok
}

/// Puts the file at `from` in the place of the file at `to`, in one step:
/// whoever opens `to` gets the one or the other, never a mix.
pub fn rename(from: &str, to: &str) -> bool {
    let ok: bool = ranger::native!(
        rust: { std::fs::rename(from, to).is_ok() },
        es6: "taulu_rename({from}, {to})",
        es6_polyfill: "function taulu_rename(a, b) { try { require('fs').renameSync(a, b); return true; } catch (e) { return false; } }",
        go: "(os.Rename({from}, {to}) == nil)",
        go_import: "os",
        cpp: "(std::rename(({from}).c_str(), ({to}).c_str()) == 0)",
        cpp_import: "<cstdio>",
        python: "taulu_rename({from}, {to})",
        python_polyfill: "def taulu_rename(a, b):\n    try:\n        os.replace(a, b)\n        return True\n    except OSError:\n        return False\n",
        php: "@rename({from}, {to})",
        java7: "TauluFile.rename({from}, {to})",
    );
    ok
}

/// The first line of the file at `path` (at most 255 bytes of it), without
/// its line break; "" when there is no such file.
pub fn first_line(path: &str) -> string {
    let s: string = ranger::native!(
        rust: {
            use std::io::Read;
            let mut b: Vec<u8> = Vec::new();
            match std::fs::File::open(path) {
                Ok(f) => {
                    let _ = f.take(255).read_to_end(&mut b);
                }
                Err(_) => {}
            }
            let n = b.iter().position(|c| *c == 10).unwrap_or(b.len());
            String::from_utf8_lossy(&b[..n]).into_owned()
        },
        es6: "taulu_first_line({path})",
        es6_polyfill: "function taulu_first_line(p) { try { const fs = require('fs'); const fd = fs.openSync(p, 'r'); const b = Buffer.alloc(255); let got = 0; try { while (got < 255) { const k = fs.readSync(fd, b, got, 255 - got, got); if (k <= 0) { break; } got += k; } } finally { fs.closeSync(fd); } let n = b.indexOf(10); if (n < 0 || n > got) { n = got; } return b.toString('utf8', 0, n); } catch (e) { return ''; } }",
        go: "taulu_first_line({path})",
        go_import: "os",
        go_polyfill: "func taulu_first_line(p string) string { f, err := os.Open(p); if err != nil { return \"\" }; defer f.Close(); b := make([]byte, 255); got := 0; for got < 255 { k, err := f.Read(b[got:]); got += k; if err != nil || k == 0 { break } }; for i := 0; i < got; i++ { if b[i] == 10 { return string(b[:i]) } }; return string(b[:got]) }",
        cpp: "taulu_first_line({path})",
        cpp_polyfill: "static std::string taulu_first_line(const std::string& p) { int fd = ::open(p.c_str(), O_RDONLY); if (fd < 0) { return \"\"; } std::string out; char buf[255]; long got = 0; while (got < 255) { ssize_t k = pread(fd, buf + got, 255 - got, got); if (k <= 0) { break; } got += k; } ::close(fd); for (long i = 0; i < got; i++) { if (buf[i] == 10) { return std::string(buf, i); } } return std::string(buf, got); }",
        python: "taulu_first_line({path})",
        python_polyfill: "def taulu_first_line(p):\n    try:\n        with open(p, 'rb') as f:\n            b = f.read(255)\n    except OSError:\n        return ''\n    n = b.find(b'\\n')\n    return (b if n < 0 else b[:n]).decode('utf-8', 'replace')\n",
        php: "taulu_first_line({path})",
        php_polyfill: "function taulu_first_line($p) { $h = @fopen($p, 'rb'); if ($h === false) { return ''; } $b = fread($h, 255); fclose($h); if ($b === false) { return ''; } $n = strpos($b, \"\\n\"); return $n === false ? $b : substr($b, 0, $n); }",
        java7: "TauluFile.firstLine({path})",
    );
    s
}

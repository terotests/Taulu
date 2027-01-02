//! The database file as the operating system gives it: open or create, read from
//! an offset, append, cut at a length, flush to disk, the advisory whole-file
//! lock (shared to read, exclusive to change), the first line of the file at a path,
//! and renaming a file over another. Nothing else touches files.

use crate::value::Error;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};

/// WebAssembly has no file locks: who runs the module there takes them (wasm/opfs.mjs).
const NO_LOCKS: bool = cfg!(target_os = "wasi");

/// The lock a process holds on the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lock {
    None,
    Shared,
    Exclusive,
}

pub struct Vfs {
    file: File,
    lock: Lock,
}

/// Every failure of the file is `storage`.
fn storage<T>(result: std::io::Result<T>) -> Result<T, Error> {
    result.map_err(|_| Error::Storage)
}

/// Whether the paths are written the same, or lead to one file.
pub fn same_file(a: &str, b: &str) -> bool {
    let real = |path: &str| std::fs::canonicalize(path).ok();
    a == b || real(a).is_some_and(|file| real(b) == Some(file))
}

/// The longest first line that `first_line` reads.
pub const LINE: usize = 256;

/// The first line of the file at the path, with its `\n` when it has one within
/// `LINE` bytes; at most `LINE` bytes.
pub fn first_line(path: &str) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    let file = storage(File::open(path))?;
    storage(file.take(LINE as u64).read_to_end(&mut bytes))?;
    if let Some(end) = bytes.iter().position(|&b| b == b'\n') {
        bytes.truncate(end + 1);
    }
    Ok(bytes)
}

/// Puts the file at `from` in the place of the one at `to`, in one step: the path
/// `to` leads to one or the other, never to neither.
pub fn rename(from: &str, to: &str) -> Result<(), Error> {
    storage(std::fs::rename(from, to))?;
    // That the new name stays after a crash is in the folder; best effort.
    let folder = std::path::Path::new(to).parent().filter(|p| !p.as_os_str().is_empty());
    if let Ok(dir) = File::open(folder.unwrap_or(std::path::Path::new("."))) {
        let _ = dir.sync_all();
    }
    Ok(())
}

impl Vfs {
    /// Opens the file, or creates it empty when it does not exist.
    pub fn open(path: &str) -> Result<Vfs, Error> {
        let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path);
        Ok(Vfs { file: storage(file)?, lock: Lock::None })
    }

    /// Opens the file, which must exist.
    pub fn open_existing(path: &str) -> Result<Vfs, Error> {
        let file = OpenOptions::new().read(true).write(true).open(path);
        Ok(Vfs { file: storage(file)?, lock: Lock::None })
    }

    pub fn lock(&self) -> Lock {
        self.lock
    }

    /// Takes the lock, waiting for it; a held lock of another kind is let go first.
    pub fn take(&mut self, lock: Lock) -> Result<(), Error> {
        if self.lock == lock {
            return Ok(());
        }
        self.release()?;
        if NO_LOCKS {
            self.lock = lock;
            return Ok(());
        }
        match lock {
            Lock::None => {}
            Lock::Shared => storage(self.file.lock_shared())?,
            Lock::Exclusive => storage(self.file.lock())?,
        }
        self.lock = lock;
        Ok(())
    }

    /// Lets go of the lock.
    pub fn release(&mut self) -> Result<(), Error> {
        if self.lock != Lock::None {
            self.lock = Lock::None;
            if !NO_LOCKS {
                storage(self.file.unlock())?;
            }
        }
        Ok(())
    }

    /// The length of the file in bytes.
    pub fn len(&self) -> Result<u64, Error> {
        Ok(storage(self.file.metadata())?.len())
    }

    /// The bytes from `offset` to the end.
    pub fn read_from(&mut self, offset: u64) -> Result<Vec<u8>, Error> {
        let mut bytes = Vec::new();
        storage(self.file.seek(SeekFrom::Start(offset)))?;
        storage(self.file.read_to_end(&mut bytes))?;
        Ok(bytes)
    }

    /// At most `length` bytes from `offset` on.
    pub fn read(&mut self, offset: u64, length: usize) -> Result<Vec<u8>, Error> {
        let mut bytes = Vec::new();
        storage(self.file.seek(SeekFrom::Start(offset)))?;
        storage((&mut self.file).take(length as u64).read_to_end(&mut bytes))?;
        Ok(bytes)
    }

    /// Writes the bytes at the end of the file.
    pub fn append(&mut self, bytes: &[u8]) -> Result<(), Error> {
        storage(self.file.seek(SeekFrom::End(0)))?;
        storage(self.file.write_all(bytes))
    }

    /// Cuts the file to `length` bytes.
    pub fn cut(&mut self, length: u64) -> Result<(), Error> {
        storage(self.file.set_len(length))
    }

    /// Makes sure what was written is on the disk.
    pub fn flush(&mut self) -> Result<(), Error> {
        storage(self.file.sync_data())
    }
}

#[cfg(test)]
#[path = "../tests/vfs_test.rs"]
mod tests;

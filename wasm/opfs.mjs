/**
 * Taulu in a browser with database files that stay there: run this in a dedicated Worker.
 * The files are in OPFS (the Origin Private File System), written through synchronous access
 * handles, and Web Locks stand for the file locks, so several tabs can use one database.
 */
import { program } from './wasi.mjs';

/** bytes: a WASI build. Gives run(script, file, { user, server }) -> { text, code }. */
export function taulu(bytes) {
  const start = program(bytes);
  /** `server` is the file that a `SYNC 'name'` in the script goes to. */
  return async function run(script, file, { user, server } = {}) {
    const names = [file, ...(server && server !== file ? [server] : [])], spare = names.map((n) => n + '.vacuum'), root = await navigator.storage.getDirectory();
    const open = new Map();
    const work = async () => {
      // a copy is made when it is not there, a server has to exist
      // `<name>.vacuum` is where VACUUM writes the compact file (made empty when not there)
      for (const n of [...names, ...spare]) {
        const h = await root.getFileHandle(n, { create: n === file || spare.includes(n) }).catch((e) => { if (e.name === 'NotFoundError') return null; throw e; });
        if (h) open.set(n, await h.createSyncAccessHandle());
      }
      try {
        return start([file, ...(user ? ['--user', user] : [])], script, {
          open: (path) => open.get(path) ?? null,
          size: (h) => h.getSize(), read: (h, at, b) => h.read(b, { at }),
          write(h, at, b) { if (h.write(b, { at }) !== b.length) throw new Error('disk full'); },
          cut: (h, n) => h.truncate(n), flush: (h) => h.flush(), close() {},
          // OPFS cannot rename a file that has an access handle: copy, then empty the source.
          // Not safe against a tab closed halfway, unlike a rename on a disk.
          rename(from, to) {
            const a = open.get(from), b = open.get(to); if (!a || !b) return false;
            const all = new Uint8Array(a.getSize()); a.read(all, { at: 0 });
            b.truncate(0); if (b.write(all, { at: 0 }) !== all.length) throw new Error('disk full'); b.flush(); a.truncate(0); a.flush();
          },
        });
      } finally { for (const h of open.values()) h.close(); }
    };
    // always the copy before the server, as the program itself does
    const locked = (i) => (i === names.length ? work() : navigator.locks.request('taulu:' + names[i], () => locked(i + 1)));
    return locked(0);
  };
}

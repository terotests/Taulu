/**
 * Runs the program itself (with its database files) from a WebAssembly build for WASI: the
 * few system calls it makes, over a `disk` that the caller gives. The disk is synchronous:
 *   open(path, create) -> file or null      size(file)       read(file, at, bytes) -> count
 *   write(file, at, bytes)    cut(file, length)    flush(file)    close(file)
 *   rename(from, to): puts the file at `from` in place of the one at `to` (VACUUM needs it)
 * `disk.roots` lists the absolute directories that paths may start with (WASI drops the first `/`).
 * Locking is up to the caller (a WebAssembly module cannot wait for a lock).
 */
const OK = 0, BADF = 8, IO = 29, NOENT = 44, NOSYS = 52;
class Exit { constructor(code) { this.code = code; } }

export function program(bytes) {
  const module = new WebAssembly.Module(bytes);
  /** args: as on the command line; script: what input.sql holds. Gives { text, code }. */
  return (args, script, disk) => {
    const enc = new TextEncoder(), dec = new TextDecoder(), out = [];
    const argv = ['taulu', ...args].map((a) => enc.encode(a + '\0')), names = ['.', ...(disk.roots ?? [])], dirs = names.map((d) => enc.encode(d));
    const input = enc.encode(script), files = new Map(); let next = 3 + dirs.length, mem;
    const view = () => new DataView(mem.buffer), at = (p, n) => new Uint8Array(mem.buffer, p >>> 0, n >>> 0);
    const where = (dir, p, n) => (dir > 3 ? names[dir - 3] + '/' : '') + dec.decode(at(p, n).slice());
    const size = (f) => (f.data ? f.data.length : disk.size(f.file));
    const stat = (p, type, n) => { at(p, 64).fill(0); view().setUint8(p + 16, type); view().setBigUint64(p + 32, BigInt(n), true); return OK; };
    // calls `each` with every buffer of a list until it does less than asked
    const buffers = (p, n, done, each) => {
      let sum = 0;
      for (let i = 0; i < n; i++) { const len = view().getUint32(p + 8 * i + 4, true), k = each(at(view().getUint32(p + 8 * i, true), len)); sum += k; if (k < len) break; }
      view().setUint32(done, sum, true); return OK;
    };
    const safe = (f) => (...a) => { try { return f(...a); } catch (e) { if (e instanceof Exit) throw e; return IO; } };
    const calls = {
      args_sizes_get(n, len) { view().setUint32(n, argv.length, true); view().setUint32(len, argv.reduce((s, a) => s + a.length, 0), true); return OK; },
      args_get(list, buf) { argv.forEach((a, i) => { view().setUint32(list + 4 * i, buf, true); at(buf, a.length).set(a); buf += a.length; }); return OK; },
      environ_sizes_get(n, len) { view().setUint32(n, 0, true); view().setUint32(len, 0, true); return OK; },
      environ_get: () => OK,
      random_get(p, n) { crypto.getRandomValues(at(p, n)); return OK; },
      clock_time_get(id, precision, p) { view().setBigUint64(p, BigInt(Date.now()) * 1000000n, true); return OK; },
      proc_exit(code) { throw new Exit(code); },
      fd_prestat_get(fd, p) { const d = dirs[fd - 3]; if (!d) return BADF; view().setUint32(p, 0, true); view().setUint32(p + 4, d.length, true); return OK; },
      fd_prestat_dir_name(fd, p, n) { const d = dirs[fd - 3]; if (!d) return BADF; at(p, n).set(d.subarray(0, n)); return OK; },
      path_filestat_get(dir, look, p, n, result) { const f = disk.open(where(dir, p, n), false); if (f == null) return NOENT; const k = disk.size(f); disk.close(f); return stat(result, 4, k); },
      path_open(dir, look, p, n, flags, rights, inherit, fdflags, result) {
        const path = where(dir, p, n);
        const f = path === 'input.sql' ? { data: input } : { file: disk.open(path, (flags & 1) !== 0) };
        if (!f.data && f.file == null) return NOENT;
        f.pos = 0; f.append = (fdflags & 1) !== 0; files.set(next, f); view().setUint32(result, next++, true); return OK;
      },
      path_rename(dir, p, n, dir2, p2, n2) { return disk.rename ? (disk.rename(where(dir, p, n), where(dir2, p2, n2)) === false ? NOENT : OK) : NOSYS; },
      fd_fdstat_get(fd, p) { at(p, 24).fill(0xff); view().setUint8(p, files.has(fd) ? 4 : fd < 3 ? 2 : 3); view().setUint16(p + 2, 0, true); return OK; },
      fd_filestat_get(fd, p) { const f = files.get(fd); return f ? stat(p, 4, size(f)) : BADF; },
      fd_filestat_set_size(fd, n) { const f = files.get(fd); if (!f) return BADF; disk.cut(f.file, Number(n)); return OK; },
      fd_seek(fd, by, from, p) { const f = files.get(fd); if (!f) return BADF; f.pos = [0, f.pos, size(f)][from] + Number(by); view().setBigUint64(p, BigInt(f.pos), true); return OK; },
      fd_read(fd, p, n, done) {
        const f = files.get(fd); if (!f) return BADF;
        return buffers(p, n, done, (b) => { const k = f.data ? Math.min(b.length, f.data.length - f.pos) : disk.read(f.file, f.pos, b); if (f.data) b.set(f.data.subarray(f.pos, f.pos + k)); f.pos += k; return k; });
      },
      fd_write(fd, p, n, done) {
        const f = files.get(fd); if (!f && fd > 2) return BADF;
        return buffers(p, n, done, (b) => { if (f) { if (f.append) f.pos = size(f); disk.write(f.file, f.pos, b); f.pos += b.length; } else if (fd === 1) out.push(b.slice()); return b.length; });
      },
      fd_sync(fd) { const f = files.get(fd); if (!f) return BADF; disk.flush(f.file); return OK; },
      fd_close(fd) { const f = files.get(fd); if (!f) return BADF; files.delete(fd); if (!f.data) disk.close(f.file); return OK; },
    };
    calls.fd_datasync = calls.fd_sync;
    const imports = {};
    for (const { module: m, name } of WebAssembly.Module.imports(module)) (imports[m] ??= {})[name] = calls[name] ? safe(calls[name]) : () => NOSYS;
    const wasm = new WebAssembly.Instance(module, imports).exports; mem = wasm.memory;
    let code = 0;
    try { wasm._start(); } catch (e) { if (!(e instanceof Exit)) throw e; code = e.code; } finally { for (const f of files.values()) if (!f.data) disk.close(f.file); }
    const all = new Uint8Array(out.reduce((s, b) => s + b.length, 0)); let i = 0;
    for (const b of out) { all.set(b, i); i += b.length; }
    return { text: dec.decode(all), code };
  };
}

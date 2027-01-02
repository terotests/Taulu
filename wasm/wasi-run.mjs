// The program from a WASI build, with files of the operating system: node wasm/wasi-run.mjs <file.wasm> [arguments]
import fs from 'node:fs';
import { program } from './wasi.mjs';
const disk = {
  roots: fs.readdirSync('/').map((d) => '/' + d),
  open(path, create) { try { return fs.openSync(path, 'r+'); } catch (e) { if (e.code !== 'ENOENT' || !create) return null; return fs.openSync(path, 'wx+'); } },
  size: (f) => fs.fstatSync(f).size, read: (f, at, b) => fs.readSync(f, b, 0, b.length, at),
  write(f, at, b) { let n = 0; while (n < b.length) n += fs.writeSync(f, b, n, b.length - n, at + n); },
  cut: (f, n) => fs.ftruncateSync(f, n), flush: (f) => fs.fsyncSync(f), close: (f) => fs.closeSync(f),
  rename: (from, to) => fs.renameSync(from, to),
};
const { text, code } = program(fs.readFileSync(process.argv[2]))(process.argv.slice(3), fs.readFileSync('input.sql', 'utf8'), disk);
fs.writeSync(1, text); process.exitCode = code;

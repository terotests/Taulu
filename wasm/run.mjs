// Runs input.sql of the current directory with a WebAssembly build: node wasm/run.mjs <file.wasm>
import fs from 'node:fs';
import { load } from './taulu.mjs';
const taulu = load(fs.readFileSync(process.argv[2]));
fs.writeSync(1, taulu(fs.readFileSync('input.sql')));

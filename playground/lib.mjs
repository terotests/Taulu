// The parts of the playground that do not need a browser: splitting a script into
// statements as the engine does, reading the engine's printed results back into
// tables, and turning CSV into SQL. playground/test.mjs tests them.

/** The statements of a script, as the engine's lexer cuts them: `;` ends one, except
 * inside '...' (where '' is a quote) and after `--` to the end of the line. Statements with
 * nothing but white space and comments are left out, as the engine prints nothing for them. */
export function splitStatements(script) {
  const out = [];
  let start = 0, i = 0, words = false;
  const n = script.length;
  while (i < n) {
    const c = script[i];
    if (c === '-' && script[i + 1] === '-') {
      while (i < n && script[i] !== '\n') i++;
    } else if (c === "'") {
      words = true; i++;
      while (i < n) {
        if (script[i] === "'") { if (script[i + 1] === "'") i += 2; else { i++; break; } } else i++;
      }
    } else if (c === ';') {
      if (words) out.push(script.slice(start, i + 1).trim());
      start = i + 1; words = false; i++;
    } else {
      if (!/\s/.test(c)) words = true;
      i++;
    }
  }
  if (words) out.push(script.slice(start).trim() + ';');
  return out;
}

/** The statement without its comments, for looking at its first words. */
export function stripComments(sql) {
  return sql.replace(/'(?:[^']|'')*'|--[^\n]*/g, (m) => (m[0] === "'" ? m : ' '));
}

/** Whether the engine prints a table (or an error) for the statement. */
export function isQuery(sql) {
  return /^[\s(]*(SELECT|WITH)\b/i.test(stripComments(sql));
}

/** Reads what the engine printed for the given statements, in order. Each result is
 * { kind: 'table', columns, rows, count } | { kind: 'error', error } | { kind: 'done', text }.
 * A value that holds `|` or a newline cannot be told apart from the separators; such a row
 * keeps the extra parts in its last column. */
export function parseResults(text, statements) {
  const lines = text.split('\n');
  if (lines[lines.length - 1] === '') lines.pop();
  let at = 0;
  const results = [];
  for (const sql of statements) {
    if (at >= lines.length) { results.push({ kind: 'error', error: 'no result' }); continue; }
    const line = lines[at++];
    if (line.startsWith('error: ')) { results.push({ kind: 'error', error: line.slice(7) }); continue; }
    if (!isQuery(sql)) { results.push({ kind: 'done', text: line }); continue; }
    const columns = line.split('|');
    const rows = [];
    let count = null;
    while (at < lines.length) {
      const l = lines[at++];
      const m = /^\((\d+) rows\)$/.exec(l);
      if (m && Number(m[1]) === rows.length) { count = rows.length; break; }
      const parts = l.split('|');
      if (parts.length > columns.length) parts.splice(columns.length - 1, parts.length, parts.slice(columns.length - 1).join('|'));
      if (parts.length < columns.length && rows.length) {
        // the line goes on a value of the row before it that held a newline
        const prev = rows[rows.length - 1];
        prev[prev.length - 1] += '\n' + l;
        continue;
      }
      rows.push(parts);
    }
    results.push({ kind: 'table', columns, rows, count: count ?? rows.length });
  }
  return results;
}

/** Tables and views that the statements create, in order, without those dropped again. */
export function createdNames(statements) {
  const names = [];
  for (const s of statements) {
    const sql = stripComments(s);
    let m = /^\s*CREATE\s+(TABLE|VIEW)\s+([A-Za-z_]\w*)/i.exec(sql);
    if (m) { const name = m[2].toLowerCase(); if (!names.some((x) => x.name === name)) names.push({ name, view: /view/i.test(m[1]) }); continue; }
    m = /^\s*DROP\s+(TABLE|VIEW)\s+([A-Za-z_]\w*)/i.exec(sql);
    if (m) { const name = m[2].toLowerCase(); const k = names.findIndex((x) => x.name === name); if (k >= 0) names.splice(k, 1); }
  }
  return names;
}

/** The columns of CREATE TABLE name (...) among the statements: [{ name, type, key }]. */
export function tableColumns(statements, table) {
  let cols = null;
  for (const s of statements) {
    const sql = stripComments(s);
    const m = /^\s*CREATE\s+TABLE\s+([A-Za-z_]\w*)\s*\(([\s\S]*)\)\s*;?\s*$/i.exec(sql);
    if (!m || m[1].toLowerCase() !== table) continue;
    cols = [];
    let depth = 0, part = '';
    for (const c of m[2] + ',') {
      if (c === '(') depth++;
      if (c === ')') depth--;
      if (c === ',' && depth === 0) {
        const w = part.trim().split(/\s+/);
        if (w[0]) cols.push({ name: w[0].toLowerCase(), type: (w[1] || '').toUpperCase(), key: /PRIMARY\s+KEY/i.test(part) ? 'PK' : /UNIQUE/i.test(part) ? 'UNIQUE' : '' });
        part = '';
      } else part += c;
    }
  }
  // columns that lead an index of CREATE [UNIQUE] INDEX
  for (const s of statements) {
    const m = /^\s*CREATE\s+(UNIQUE\s+)?INDEX\s+\w+\s+ON\s+([A-Za-z_]\w*)\s*\(\s*([A-Za-z_]\w*)/i.exec(stripComments(s));
    const c = m && cols && m[2].toLowerCase() === table && cols.find((x) => x.name === m[3].toLowerCase());
    if (c && !c.key) c.key = m[1] ? 'UNIQUE' : 'INDEX';
  }
  return cols;
}

/** Parses CSV (RFC 4180: quotes, "" inside quotes, CRLF) into rows of strings. The separator
 * is `,`, or `;` or a tab when the first line has more of those. */
export function parseCsv(text) {
  if (text.charCodeAt(0) === 0xfeff) text = text.slice(1);
  const first = text.slice(0, text.indexOf('\n') >>> 0);
  const count = (ch) => first.split(ch).length;
  const sep = count(';') > count(',') && count(';') >= count('\t') ? ';' : count('\t') > count(',') ? '\t' : ',';
  const rows = [];
  let row = [], field = '', q = false;
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (q) {
      if (c === '"') { if (text[i + 1] === '"') { field += '"'; i++; } else q = false; } else field += c;
    } else if (c === '"') q = true;
    else if (c === sep) { row.push(field); field = ''; }
    else if (c === '\n' || c === '\r') {
      if (c === '\r' && text[i + 1] === '\n') i++;
      row.push(field); field = '';
      if (row.length > 1 || row[0] !== '') rows.push(row);
      row = [];
    } else field += c;
  }
  row.push(field);
  if (row.length > 1 || row[0] !== '') rows.push(row);
  return rows;
}

const INT_MAX = 2147483647;
const RESERVED = new Set(('select from where group by having order limit offset join inner left cross on as and or not null ' +
  'is in between like exists case when then else end distinct all union except intersect with recursive create table view ' +
  'drop insert into values update set delete begin commit rollback primary key unique default int text asc desc over partition ' +
  'rows range preceding following current row unbounded true false').split(' '));

/** A name the engine takes: lower case ASCII letters, digits and `_`, not a keyword. */
export function sqlName(raw, taken = new Set()) {
  let s = String(raw).normalize('NFKD').replace(/[\u0300-\u036f]/g, '').toLowerCase()
    .replace(/[^a-z0-9_]+/g, '_').replace(/^_+|_+$/g, '');
  if (!s) s = 'col';
  if (/^[0-9]/.test(s)) s = 'c_' + s;
  if (RESERVED.has(s)) s += '_';
  let name = s, k = 2;
  while (taken.has(name)) name = `${s}_${k++}`;
  taken.add(name);
  return name;
}

/** What to make of a CSV column: INT when every value is a whole number in 32 bits; a number
 * with decimals is stored ×10^d as INT (the engine has no decimals) when it fits; TEXT otherwise. */
function columnKind(values) {
  let decimals = 0, numbers = 0;
  for (const raw of values) {
    const v = raw.trim();
    if (v === '') continue;
    const m = /^-?(\d+)(?:[.,](\d+))?$/.exec(v);
    if (!m) return { type: 'TEXT' };
    numbers++;
    if (m[2]) decimals = Math.max(decimals, m[2].length);
  }
  if (!numbers) return { type: 'TEXT' };
  if (decimals > 4) return { type: 'TEXT' };
  const scale = 10 ** decimals;
  for (const raw of values) {
    const v = raw.trim();
    if (v !== '' && Math.abs(Math.round(Number(v.replace(',', '.')) * scale)) > INT_MAX) return { type: 'TEXT' };
  }
  return { type: 'INT', scale };
}

export function sqlText(v) { return "'" + String(v).replace(/'/g, "''") + "'"; }

/** SQL that makes a table of CSV text: CREATE TABLE and INSERTs of `batch` rows each. The first
 * line names the columns. Gives { statements, table, columns: [{ name, from, type, scale }], rows }. */
export function csvToSql(text, tableName, batch = 500) {
  const rows = parseCsv(text);
  if (rows.length < 1) throw new Error('the file has no lines');
  const taken = new Set();
  const header = rows[0];
  const body = rows.slice(1);
  const width = Math.max(header.length, ...body.map((r) => r.length));
  const columns = [];
  for (let c = 0; c < width; c++) {
    const kind = columnKind(body.map((r) => r[c] ?? ''));
    let name = sqlName(header[c] ?? `col${c + 1}`, taken);
    if (kind.scale > 1) { taken.delete(name); name = sqlName(`${name}_x${kind.scale}`, taken); }
    columns.push({ name, from: header[c] ?? '', type: kind.type, scale: kind.scale || 1 });
  }
  const table = sqlName(tableName);
  const statements = [`CREATE TABLE ${table} (${columns.map((c) => `${c.name} ${c.type}`).join(', ')});`];
  const value = (c, raw) => {
    const v = (raw ?? '').trim();
    if (v === '') return c.type === 'INT' || raw === undefined ? 'NULL' : "''";
    if (c.type === 'TEXT') return sqlText(raw);
    const n = Math.round(Number(v.replace(',', '.')) * c.scale);
    return n < 0 ? `-${-n}` : String(n);
  };
  for (let i = 0; i < body.length; i += batch) {
    const part = body.slice(i, i + batch).map((r) => `(${columns.map((c, k) => value(c, r[k])).join(', ')})`);
    statements.push(`INSERT INTO ${table} VALUES\n${part.join(',\n')};`);
  }
  return { statements, table, columns, rows: body.length };
}

/** Whether a result suits a bar chart: a label column and a number column, 2-60 rows.
 * Gives { label, value } column indexes, or null. */
export function chartColumns(result) {
  if (result.kind !== 'table' || result.rows.length < 2 || result.rows.length > 60 || result.columns.length < 2) return null;
  const numeric = (k) => result.rows.every((r) => r[k] === 'NULL' || /^-?\d+$/.test(r[k]));
  let label = result.columns.findIndex((_, k) => !numeric(k));
  if (label < 0) label = 0;
  const value = result.columns.findIndex((_, k) => k !== label && numeric(k));
  if (value < 0) return null;
  return { label, value };
}

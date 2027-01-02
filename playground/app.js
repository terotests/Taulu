// The playground page. The engine keeps nothing between runs (each run starts from an empty
// database), so the page keeps the statements that changed the data and runs them first.
import { splitStatements, parseResults, createdNames, tableColumns, csvToSql, chartColumns, isQuery, schemaOf, dumpQuery, readDump, dumpScript, stripComments } from './lib.mjs';
import { DATASETS } from './examples.mjs';

const $ = (id) => document.getElementById(id);
const el = (tag, props = {}, ...children) => {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (v == null) continue; if (k === 'class') e.className = v; else if (k.startsWith('on')) e.addEventListener(k.slice(2), v); else if (v != null) e.setAttribute(k, v);
  }
  for (const c of children) if (c != null) e.append(c);
  return e;
};
const SHOW_ROWS = 1000;
const TIMEOUT_MS = 60000;
const STORE = 'taulu-playground-v1';

const state = {
  dataset: DATASETS[0],
  engine: 'rust',
  db: {},            // dataset id -> the statements that make its database now; none: the example data
  base: null,        // { statements, script, ms, tables: [{ name, view, count, columns }] }
  running: false,
};
const setupCache = {};
function setup(ds) { return (setupCache[ds.id] ??= ds.make()); }
function dbStatements() { return state.db[state.dataset.id] ?? setup(state.dataset); }

// ---- the worker --------------------------------------------------------------------------
let worker = null, nextId = 1, pending = null;
function startWorker() {
  worker = new Worker(new URL('./worker.js', import.meta.url), { type: 'module' });
  worker.onmessage = ({ data }) => {
    if (!pending || pending.id !== data.id) return;
    const p = pending; pending = null; clearTimeout(p.timer);
    data.error ? p.reject(new Error(data.error)) : p.resolve(data.results);
  };
  worker.onerror = (e) => { if (pending) { const p = pending; pending = null; clearTimeout(p.timer); p.reject(new Error(e.message || 'the worker failed')); } };
}
function stopWorker(reason) {
  worker?.terminate();
  startWorker();
  if (pending) { const p = pending; pending = null; clearTimeout(p.timer); p.reject(new Error(reason)); }
}
function runScripts(scripts) {
  return new Promise((resolve, reject) => {
    const id = nextId++;
    const timer = setTimeout(() => stopWorker(`stopped after ${TIMEOUT_MS / 1000} s`), TIMEOUT_MS);
    pending = { id, resolve, reject, timer };
    worker.postMessage({ id, engine: state.engine, scripts });
  });
}

// ---- keeping the session -------------------------------------------------------------------
function save() {
  const data = { dataset: state.dataset.id, engine: state.engine, db: state.db, sql: $('sql').value, each: $('each').checked };
  try { localStorage.setItem(STORE, JSON.stringify(data)); } catch {
    try { localStorage.setItem(STORE, JSON.stringify({ ...data, db: {} })); } catch { /* full or off */ }
  }
}
function restore() {
  try { return JSON.parse(localStorage.getItem(STORE)) || {}; } catch { return {}; }
}

// ---- the database as it is now --------------------------------------------------------------
async function refreshBase() {
  const all = splitStatements(dbStatements().join('\n'));
  const script = all.join('\n');
  const names = createdNames(all);
  const counts = names.map((t) => `SELECT COUNT(*) FROM ${t.name};`);
  setStatus('building the data…');
  const [res] = await runScripts([script + '\n' + counts.join('\n')]);
  const parsed = parseResults(res.text, [...all, ...counts]);
  const tables = names.map((t, i) => {
    const r = parsed[all.length + i];
    return { ...t, count: r.kind === 'table' ? r.rows[0][0] : null, columns: t.view ? null : tableColumns(all, t.name) };
  }).filter((t) => t.count !== null);
  state.base = { statements: all, script, ms: res.ms, tables };
  renderTables();
  setStatus(`data ready: ${all.length} statements in ${fmt(res.ms)}`);
}

/** Makes the database of `log` (statements that all succeeded) into the short script of
 * its tables, rows, indexes, views, roles, users and policies, and keeps that. The long log is
 * kept when a transaction is open, when SET USER was used (only admin reads every row, and
 * a session cannot go back to admin), or when the short script does not make the same rows. */
async function keep(log) {
  const all = splitStatements(log.join('\n'));
  state.db[state.dataset.id] = all;
  const schema = schemaOf(all);
  if (schema.open || all.some((s) => /^\s*SET\s+USER\b/i.test(stripComments(s)))) return;
  const tables = schema.objects.filter((o) => o.kind === 'table').map((o) => ({ name: o.name, columns: tableColumns([o.sql], o.name) }));
  if (tables.some((t) => !t.columns)) return;
  try {
    const [res] = await runScripts([all.join('\n') + '\n' + tables.map((t) => dumpQuery(t.name, t.columns)).join('\n')]);
    const lines = res.text.split('\n');
    if (lines.slice(0, all.length).some((l) => l.startsWith('error: '))) return;
    const rows = readDump(lines.slice(all.length).join('\n'), tables);
    const short = splitStatements(dumpScript(schema.objects, tables, rows, schema.user).join('\n'));
    const counts = tables.map((t) => `SELECT COUNT(*) FROM ${t.name};`);
    const [check] = await runScripts([short.join('\n') + '\n' + counts.join('\n')]);
    const r = parseResults(check.text, [...short, ...counts]);
    if (r.slice(0, short.length).some((x) => x.kind === 'error')) return;
    if (tables.some((t, k) => r[short.length + k].kind !== 'table' || Number(r[short.length + k].rows[0][0]) !== rows[k].length)) return;
    state.db[state.dataset.id] = short;
  } catch (e) {
    console.warn('keeping the whole log:', e);
  }
}

// ---- running ------------------------------------------------------------------------------
async function run() {
  if (state.running) return;
  const ta = $('sql');
  const selected = ta.selectionStart !== ta.selectionEnd ? ta.value.slice(ta.selectionStart, ta.selectionEnd) : ta.value;
  const statements = splitStatements(selected);
  if (!statements.length) { setStatus('nothing to run'); return; }
  save();
  state.running = true;
  $('run').disabled = true; $('stop').hidden = false;
  try {
    if (!state.base) await refreshBase();
    const base = state.base;
    const each = $('each').checked && statements.length > 1;
    const scripts = each
      ? [base.script, base.script, ...statements.map((_, i) => base.script + '\n' + statements.slice(0, i + 1).join('\n'))]
      : [base.script + '\n' + statements.join('\n')];
    setStatus('running…');
    const out = await runScripts(scripts);
    const last = out[out.length - 1];
    const results = parseResults(last.text, [...base.statements, ...statements]).slice(base.statements.length);
    // the first run warms the engine up; the second is the data alone
    const times = each ? statements.map((_, i) => Math.max(0, out[i + 2].ms - out[i + 1].ms)) : null;
    renderResults(statements, results, times);
    const done = each ? `${fmt(last.ms - out[1].ms)} for the statements, ${fmt(out[1].ms)} to rebuild the data · ${engineName()}`
      : `${fmt(last.ms)}, rebuilding the data included · ${engineName()}`;
    setStatus(done);
    const changed = statements.filter((s, i) => results[i].kind === 'done');
    if (changed.length) {
      await keep([...dbStatements(), ...changed]);
      save();
      await refreshBase();
      setStatus(done);
    }
  } catch (e) {
    renderResults([], [], null);
    $('results').prepend(el('div', { class: 'result error' }, el('div', { class: 'head' }, el('span', {}, String(e.message || e)))));
    setStatus('');
    state.base = null;
  } finally {
    state.running = false;
    $('run').disabled = false; $('stop').hidden = true;
  }
}

// ---- drawing ------------------------------------------------------------------------------
const fmt = (ms) => (ms >= 100 ? `${Math.round(ms)} ms` : `${ms.toFixed(1)} ms`);
const engineName = () => $('engine').selectedOptions[0].textContent;
function setStatus(text) { $('status').textContent = text; }
function toast(text) { const t = $('toast'); t.textContent = text; t.classList.add('show'); setTimeout(() => t.classList.remove('show'), 1800); }

function renderTables() {
  const box = $('tables');
  box.replaceChildren();
  if (!state.base.tables.length) { box.append(el('p', { class: 'about' }, 'No tables yet.')); return; }
  for (const t of state.base.tables) {
    const name = el('span', { class: 'tname' + (t.view ? ' view' : ''), title: 'Show rows', onclick: (e) => { e.preventDefault(); setSql(`SELECT * FROM ${t.name} LIMIT 100;`); run(); } }, t.name);
    const list = el('ul');
    for (const c of t.columns || []) list.append(el('li', {}, c.name, el('span', { class: 't' }, c.type.toLowerCase()), c.key ? el('span', { class: 'badge', title: c.key === 'FK' ? 'refers to another table' : 'has an index' }, c.key) : null));
    box.append(el('details', { class: 'table' }, el('summary', {}, name, t.view ? el('span', { class: 't' }, 'view') : null, el('span', { class: 'n' }, Number(t.count).toLocaleString('en') + ' rows')), t.view ? null : list));
  }
}

function firstLine(sql) {
  const lines = sql.split('\n').map((l) => l.trim()).filter((l) => l && !l.startsWith('--'));
  const s = lines.join(' ');
  return s.length > 140 ? s.slice(0, 140) + '…' : s;
}

function renderResults(statements, results, times) {
  const box = $('results');
  box.replaceChildren();
  results.forEach((r, i) => {
    const meta = times ? fmt(times[i]) : '';
    const head = el('div', { class: 'head' }, el('span', { class: 'sql', title: statements[i] }, firstLine(statements[i])));
    if (r.kind === 'error') {
      head.append(el('span', { class: 'meta' }, `error: ${r.error}`, meta ? ` · ${meta}` : ''));
      box.append(el('div', { class: 'result error' }, head));
    } else if (r.kind === 'done') {
      head.append(el('span', { class: 'meta' }, r.text, meta ? ` · ${meta}` : ''));
      box.append(el('div', { class: 'result done' }, head));
    } else {
      const card = el('div', { class: 'result' }, head);
      head.append(el('span', { class: 'meta' }, `${r.count.toLocaleString('en')} ${r.count === 1 ? 'row' : 'rows'}`, meta ? ` · ${meta}` : ''));
      const table = tableView(r);
      const cols = chartColumns(r);
      if (cols) {
        const chart = el('div', { class: 'chart' });
        chart.hidden = true;
        const tb = el('button', { class: 'on' }, 'Table'), cb = el('button', {}, 'Chart');
        tb.onclick = () => { table.hidden = false; chart.hidden = true; tb.classList.add('on'); cb.classList.remove('on'); };
        cb.onclick = () => { table.hidden = true; chart.hidden = false; if (!chart.firstChild) drawChart(chart, r, cols); cb.classList.add('on'); tb.classList.remove('on'); };
        head.append(el('span', { class: 'tabs' }, tb, ' ', cb));
        card.append(table, chart);
      } else card.append(table);
      box.append(card);
    }
  });
  if (!results.length && statements.length === 0 && !box.children.length) box.append(helpView());
}

function tableView(r) {
  const numeric = r.columns.map((_, k) => r.rows.length > 0 && r.rows.every((row) => row[k] === 'NULL' || /^-?\d+$/.test(row[k])));
  const thead = el('tr', {}, ...r.columns.map((c, k) => el('th', { class: numeric[k] ? 'num' : null }, c)));
  const body = el('tbody');
  for (const row of r.rows.slice(0, SHOW_ROWS)) {
    body.append(el('tr', {}, ...row.map((v, k) => el('td', { class: v === 'NULL' ? 'null' : numeric[k] ? 'num' : null }, v))));
  }
  const wrap = el('div', {}, el('div', { class: 'scroll' }, el('table', {}, el('thead', {}, thead), body)));
  if (r.rows.length > SHOW_ROWS) wrap.append(el('div', { class: 'more' }, `Showing the first ${SHOW_ROWS.toLocaleString('en')} rows. Add LIMIT and OFFSET to see the others.`));
  return wrap;
}

const SVG = 'http://www.w3.org/2000/svg';
const sv = (tag, attrs = {}, text) => { const e = document.createElementNS(SVG, tag); for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v); if (text != null) e.textContent = text; return e; };
function drawChart(box, r, { label, value }) {
  const rows = r.rows.map((row) => ({ label: row[label], v: row[value] === 'NULL' ? 0 : Number(row[value]), raw: row[value] }));
  const W = Math.max(320, box.clientWidth - 24), barH = 18, gap = 6, top = 4;
  const labelW = Math.min(200, 12 + 7 * Math.max(...rows.map((x) => x.label.length)));
  const valueW = 12 + 7 * Math.max(...rows.map((x) => x.raw.length));
  const lo = Math.min(0, ...rows.map((x) => x.v)), hi = Math.max(0, ...rows.map((x) => x.v));
  const x = (v) => labelW + ((v - lo) / (hi - lo || 1)) * (W - labelW - valueW - 8);
  const H = top + rows.length * (barH + gap);
  const svg = sv('svg', { viewBox: `0 0 ${W} ${H}`, role: 'img', 'aria-label': `${r.columns[value]} by ${r.columns[label]}` });
  svg.append(sv('line', { class: 'axis', x1: x(0), x2: x(0), y1: 0, y2: H }));
  rows.forEach((d, i) => {
    const y = top + i * (barH + gap);
    const g = sv('g', { class: 'row' });
    g.append(sv('title', {}, `${d.label}: ${d.raw}`));
    g.append(sv('rect', { x: 0, y: y - gap / 2, width: W, height: barH + gap, fill: 'transparent' }));
    const x0 = x(Math.min(0, d.v)), x1 = x(Math.max(0, d.v));
    g.append(sv('rect', { class: 'b', x: x0, y, width: Math.max(1, x1 - x0), height: barH, rx: 3 }));
    const lab = d.label.length > 28 ? d.label.slice(0, 27) + '…' : d.label;
    g.append(sv('text', { x: labelW - 8, y: y + barH / 2 + 4, 'text-anchor': 'end' }, lab));
    g.append(sv('text', { class: 'value', x: d.v < 0 ? x0 - 6 : x1 + 6, y: y + barH / 2 + 4, 'text-anchor': d.v < 0 ? 'end' : 'start' }, Number(d.raw).toLocaleString('en')));
    svg.append(g);
  });
  svg.setAttribute('width', W); svg.setAttribute('height', H);
  box.append(svg, el('div', { class: 'more' }, `${r.columns[value]} by ${r.columns[label]}`));
}

function helpView() {
  return el('div', { class: 'help' }, 'Pick an example on the left, or write SQL above and press Run.');
}

// ---- data, examples and CSV ------------------------------------------------------------------
function setSql(text) { $('sql').value = text; save(); }

function renderDataset() {
  const ds = state.dataset;
  $('about').innerHTML = ds.about;
  const box = $('examples');
  box.replaceChildren();
  for (const ex of ds.queries) {
    const b = el('button', { onclick: () => { for (const x of box.children) x.classList.remove('on'); b.classList.add('on'); setSql(ex.sql); run(); } }, ex.title);
    box.append(b);
  }
}

async function chooseDataset(id, { runFirst = true } = {}) {
  state.dataset = DATASETS.find((d) => d.id === id) || DATASETS[0];
  $('dataset').value = state.dataset.id;
  state.base = null;
  renderDataset();
  save();
  if (state.migrate?.includes(state.dataset.id)) {
    state.migrate = state.migrate.filter((x) => x !== state.dataset.id);
    await keep(dbStatements()).catch(() => {});
    save();
  }
  await refreshBase().catch((e) => setStatus(String(e.message || e)));
  if (runFirst) $('examples').firstChild?.click();
}

async function importCsv(file) {
  if (state.running) return;
  try {
    const text = await file.text();
    const taken = new Set(state.base?.tables.map((t) => t.name));
    let name = file.name.replace(/\.[^.]*$/, '') || 'data';
    const made = csvToSql(text, name);
    let table = made.table, k = 2;
    while (taken.has(table)) table = `${made.table}_${k++}`;
    const statements = table === made.table ? made.statements : csvToSql(text, table).statements;
    setStatus(`importing ${made.rows.toLocaleString('en')} rows…`);
    await keep([...dbStatements(), ...statements]);
    save();
    await refreshBase();
    const t = state.base.tables.find((x) => x.name === table);
    if (!t) throw new Error('the engine did not take the table; see the rows with Save .sql');
    const scaled = made.columns.filter((c) => c.scale > 1).map((c) => c.name);
    toast(`${table}: ${Number(t.count).toLocaleString('en')} rows${scaled.length ? ` · scaled: ${scaled.join(', ')}` : ''}`);
    setSql(`SELECT * FROM ${table} LIMIT 100;`);
    run();
  } catch (e) {
    toast(`Could not import: ${e.message || e}`);
  }
}

// ---- start ------------------------------------------------------------------------------
function share() {
  const bytes = new TextEncoder().encode($('sql').value);
  let bin = ''; for (const b of bytes) bin += String.fromCharCode(b);
  const q = btoa(bin).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  const url = `${location.origin}${location.pathname}#d=${state.dataset.id}&e=${state.engine}&q=${q}`;
  history.replaceState(null, '', url);
  navigator.clipboard?.writeText(url).then(() => toast('Link copied'), () => toast('Link is in the address bar'));
}
function fromHash() {
  const h = new URLSearchParams(location.hash.slice(1));
  const out = {};
  if (h.get('d')) out.dataset = h.get('d');
  if (h.get('e')) out.engine = h.get('e');
  if (h.get('q')) {
    try {
      const bin = atob(h.get('q').replace(/-/g, '+').replace(/_/g, '/'));
      out.sql = new TextDecoder().decode(Uint8Array.from(bin, (c) => c.charCodeAt(0)));
    } catch { /* a broken link */ }
  }
  return out;
}

function init() {
  startWorker();
  for (const d of DATASETS) $('dataset').append(el('option', { value: d.id }, d.title));
  const saved = restore();
  const linked = fromHash();
  state.db = saved.db || {};
  // the first version kept every statement run after the example data
  for (const [id, list] of Object.entries(saved.changes || {})) {
    const ds = DATASETS.find((d) => d.id === id);
    if (ds && list.length && !state.db[id]) { state.db[id] = [...ds.make(), ...list]; state.migrate = [...(state.migrate || []), id]; }
  }
  state.engine = linked.engine || saved.engine || 'rust';
  if (![...$('engine').options].some((o) => o.value === state.engine)) state.engine = 'rust';
  $('engine').value = state.engine;
  $('each').checked = !!saved.each;

  $('dataset').onchange = () => chooseDataset($('dataset').value);
  $('engine').onchange = () => { state.engine = $('engine').value; state.base = null; save(); refreshBase().then(run).catch((e) => setStatus(String(e.message || e))); };
  $('run').onclick = run;
  $('stop').onclick = () => stopWorker('stopped');
  $('each').onchange = save;
  $('share').onclick = share;
  $('reset').onclick = () => { delete state.db[state.dataset.id]; chooseDataset(state.dataset.id); toast('Back to the example data'); };
  $('export').onclick = () => {
    const text = dbStatements().join('\n') + '\n';
    const a = el('a', { href: URL.createObjectURL(new Blob([text], { type: 'application/sql' })), download: `${state.dataset.id}.sql` });
    a.click(); setTimeout(() => URL.revokeObjectURL(a.href), 1000);
  };
  $('import').onclick = () => $('file').click();
  $('file').onchange = () => { const f = $('file').files[0]; $('file').value = ''; if (f) importCsv(f); };
  document.body.addEventListener('dragover', (e) => { e.preventDefault(); document.body.classList.add('drop'); });
  document.body.addEventListener('dragleave', (e) => { if (e.target === document.body || !e.relatedTarget) document.body.classList.remove('drop'); });
  document.body.addEventListener('drop', (e) => { e.preventDefault(); document.body.classList.remove('drop'); const f = e.dataTransfer.files[0]; if (f) importCsv(f); });

  const ta = $('sql');
  ta.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); run(); }
    else if (e.key === 'Tab' && !e.shiftKey && !e.altKey) {
      e.preventDefault();
      ta.setRangeText('  ', ta.selectionStart, ta.selectionEnd, 'end');
    }
  });
  ta.addEventListener('input', () => { clearTimeout(ta.saveTimer); ta.saveTimer = setTimeout(save, 500); });

  const sql = linked.sql ?? saved.sql;
  chooseDataset(linked.dataset || saved.dataset || DATASETS[0].id, { runFirst: sql == null }).then(() => {
    if (sql != null) { setSql(sql); if (isQuery(splitStatements(sql)[0] || '') || linked.sql) run(); }
  });
  $('results').append(helpView());
}

init();

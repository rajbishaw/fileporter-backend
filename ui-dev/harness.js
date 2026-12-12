// Backend harness. Uses the global Tauri API (app.withGlobalTauri = true).
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);
const show = (v, isErr) => { $('out').textContent = JSON.stringify(v, null, 2); $('out').className = isErr ? 'err' : ''; };
let currentOp = null;

async function call(cmd, req) {
  try {
    const res = await invoke(cmd, req === undefined ? {} : { req });
    show(res ?? '(ok, no body)');
    return res;
  } catch (e) {
    show(e, true); // AppError: { code, message, retryable, details? }
    return undefined;
  }
}

document.querySelectorAll('button[data-cmd]').forEach((b) => b.addEventListener('click', () => call(b.dataset.cmd)));

const modes = ['friendly', 'short', 'full'];
$('toggle-path').addEventListener('click', async () => {
  const s = await call('settings_get');
  if (!s) return;
  const next = modes[(modes.indexOf(s.pathDisplayMode) + 1) % modes.length];
  await call('settings_set', { pathDisplayMode: next });
});

$('sim').addEventListener('click', async () => {
  const failAt = $('failAt').value ? Number($('failAt').value) : undefined;
  const res = await call('dev_simulate_job', { steps: Number($('steps').value), stepMs: Number($('stepMs').value), failAt });
  if (res) { currentOp = res.operationId; $('cancel').disabled = false; $('bar').value = 0; }
});
$('cancel').addEventListener('click', () => currentOp && call('operation_cancel', { operationId: currentOp }));

function logEvent(name, payload) {
  const line = `${new Date().toLocaleTimeString()}  ${name}  ${JSON.stringify(payload)}\n`;
  const el = $('events');
  el.textContent = (line + el.textContent).slice(0, 20000);
}

// ---------------------------------------------------------------- scan
let scanOp = null;
let scanId = null;
let cursor = null;
const fmt = (b) => b < 1e3 ? b + ' B' : b < 1e6 ? (b / 1e3).toFixed(0) + ' KB' : b < 1e9 ? (b / 1e6).toFixed(1) + ' MB' : (b / 1e9).toFixed(2) + ' GB';
const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));

async function refreshFolders(selectId) {
  const folders = (await call('folders_list')) || [];
  $('folder').innerHTML = folders.length
    ? folders.map((f) => `<option value="${esc(f.id)}">${esc(f.displayName)}${f.available ? '' : ' (unavailable)'}</option>`).join('')
    : '<option value="">— no folders —</option>';
  if (selectId) $('folder').value = selectId;
}

$('grant').addEventListener('click', async () => {
  const res = await call('folders_grant', { title: 'Choose a folder to scan' });
  if (res && res.folder) refreshFolders(res.folder.id);
});

$('scan').addEventListener('click', async () => {
  if (!$('folder').value) return;
  const res = await call('files_scan', { folderId: $('folder').value, includeHidden: $('hidden').checked });
  if (res) { scanOp = res.operationId; $('scanCancel').disabled = false; $('scanStatus').textContent = 'Scanning…'; }
});
$('scanCancel').addEventListener('click', () => scanOp && call('files_cancel', { operationId: scanOp }));

async function listFiles(append) {
  if (!scanId) return;
  const req = { scanId, sort: $('sort').value, direction: $('dir').value, limit: 100 };
  if ($('q').value) req.query = $('q').value;
  if ($('kind').value) req.kind = $('kind').value;
  if (append && cursor) req.cursor = cursor;
  const page = await call('files_list', req);
  if (!page) return;
  cursor = page.nextCursor || null;
  $('more').disabled = !cursor;
  const rows = page.items.map((f) => `<tr>
    <td>${esc(f.name)}${f.isPlaceholder ? '<span class="tag">cloud</span>' : ''}${f.isSymlink ? '<span class="tag">link</span>' : ''}</td>
    <td>${f.fileKind}</td><td class="num">${fmt(f.sizeBytes)}</td>
    <td>${f.modifiedAt ? new Date(f.modifiedAt).toLocaleString() : '—'}</td>
    <td>${esc(f.location.join(' › ') || '—')}</td>
    <td><button data-reveal="${esc(f.id)}">Reveal</button> <button data-meta="${esc(f.id)}">Info</button></td></tr>`).join('');
  const body = $('files').querySelector('tbody');
  body.innerHTML = (append ? body.innerHTML : '') + rows;
  $('count').textContent = `${body.children.length} shown${cursor ? ' (more available)' : ''}`;
}
$('list').addEventListener('click', () => listFiles(false));
$('more').addEventListener('click', () => listFiles(true));
$('q').addEventListener('input', () => listFiles(false));
['kind', 'sort', 'dir'].forEach((id) => $(id).addEventListener('change', () => listFiles(false)));
$('files').addEventListener('click', (e) => {
  const r = e.target.dataset.reveal, m = e.target.dataset.meta;
  if (r) call('files_reveal', { id: r });
  if (m) call('files_get_metadata', { id: m });
});

listen('scan://progress', ({ payload }) => {
  if (payload.operationId === scanOp) $('scanStatus').textContent = `Scanning… ${payload.filesScanned} files, ${payload.foldersScanned} folders`;
});
listen('scan://completed', ({ payload }) => {
  if (payload.operationId !== scanOp) return;
  const s = payload.summary;
  scanId = s.scanId; scanOp = null; $('scanCancel').disabled = true;
  $('scanStatus').textContent = `Done: ${s.filesScanned} files, ${s.foldersScanned} folders, ${fmt(s.totalBytes)} in ${payload.elapsedMs} ms (${payload.skippedEntries} skipped)`;
  listFiles(false);
});
listen('op://completed', ({ payload }) => {
  if (payload.operationId !== scanOp) return;
  scanOp = null; $('scanCancel').disabled = true;
  $('scanStatus').textContent = `${payload.status}: ${payload.detail}`;
});

for (const name of ['op://progress', 'op://completed', 'scan://progress', 'scan://completed']) {
  listen(name, ({ payload }) => {
    logEvent(name, payload);
    if (payload.operationId !== currentOp) return;
    if (name === 'op://progress' && payload.total) $('bar').value = payload.completed / payload.total;
    if (name === 'op://completed') { $('cancel').disabled = true; currentOp = null; }
  });
}

call('app_ping');
refreshFolders();
call('scans_latest').then((s) => { if (s) { scanId = s.scanId; $('scanStatus').textContent = `Last scan: ${s.folderName}, ${s.filesScanned} files`; listFiles(false); } });

// live.js — connects the clickable prototype (prototype.js) to the real
// FilePorter backend while the real UI is being built.
//
// Runs after prototype.js. Inside the Tauri app it replaces the prototype's
// mock functions with backend calls for everything that exists so far
// (folder picker, scan, progress, cancel, file list, settings, platform).
// Screens that aren't wired yet keep the prototype's sample data and are
// labelled "Sample data" in their header. Opened in a normal browser, the
// page stays a pure mock.
//
// This is a local test harness, not product code. Developer 2's UI replaces
// the whole ui-dev folder.

(function () {
  'use strict';

  const TAURI = window.__TAURI__;
  const LIVE = !!(TAURI && TAURI.core && TAURI.event);

  // Which screens talk to the backend. Shown in each screen's header and notes.
  const WIRING = {
    overview: ['partial', '“Files scanned” and recent activity are live. Duplicates and devices are sample data.'],
    scan: ['live', 'Folder picker, scan, progress, cancel and the file list use the real backend.'],
    categories: ['live', 'Counts come from the real scan. The preview is the backend’s plan (real paths, conflicts, keep both / skip / replace); applying moves files with progress, cancel and undo.'],
    duplicates: ['mock', 'Duplicate detection arrives in Milestone 4.'],
    rules: ['mock', 'Rules arrive in Milestone 5. Previews match against the real scan, but nothing is applied.'],
    history: ['live', 'The real operation journal: status, per-file outcomes, and undo when it is still safe.'],
    devices: ['live', 'Discovery (mDNS), manual add by IP, pairing with a 6-digit code on both screens, and forget use the real backend.'],
    send: ['live', 'Native picker, trusted devices, receiver approval, encrypted transfer with progress, BLAKE3 verification, cancel and retry use the real backend.'],
    transfers: ['live', 'Incoming requests, save location, conflicts (keep both / replace / skip), receive progress and history use the real backend.'],
    settings: ['partial', 'Path display, folder access, device name and platform info are live. The safety defaults and toggles are sample controls.'],
  };
  const KIND = { document: 'doc', image: 'img', video: 'vid', audio: 'aud', archive: 'zip', code: 'code', other: 'other' };
  const MAX_FILES = 5000; // the prototype renders every row, so cap what we load

  const topNote = document.querySelector('.topbar span');
  if (!LIVE) {
    if (topNote) topNote.textContent = '· opened outside the app: everything here is mock data';
    return;
  }

  // ------------------------------------------------------------ plumbing
  const LS = {
    os: 'macos',
    caps: null,
    settings: null,
    folders: [],
    scanOp: null,
    progress: { filesScanned: 0, foldersScanned: 0 },
    cancelledAt: 0,
    summary: null,
    early: {}, // completion events that arrived before files_scan returned
  };

  async function call(cmd, req) {
    try {
      return await TAURI.core.invoke(cmd, req === undefined ? {} : { req });
    } catch (e) {
      // Backend errors are AppError objects: { code, message, retryable, details? }.
      throw typeof e === 'object' && e && e.code ? e : { code: 'E_INTERNAL', message: String(e), retryable: false };
    }
  }
  function showError(e) {
    toast(`⚠️ ${esc(e.message)} <span style="opacity:.7">(${esc(e.code)})</span>`, null, null, 8000);
  }
  const sep = () => (LS.os === 'windows' ? '\\' : '/');
  const realFiles = () => S.files.length > 0 && S.files[0].real === true;

  function mapFile(f, folderName) {
    return {
      id: f.id,
      name: f.name,
      t: KIND[f.fileKind] || 'other',
      size: f.sizeBytes,
      mod: f.modifiedAt ? f.modifiedAt.slice(0, 10) : '—',
      dir: [folderName, ...f.location],
      hash: undefined,
      path: f.path,
      real: true,
    };
  }

  // Exposed for inline onclick handlers in the markup we generate.
  const API = (window.LIVEFP = {});

  // ------------------------------------------------------------- top bar
  if (topNote) topNote.textContent = '· connected to the FilePorter backend · screens marked “Sample data” aren’t wired yet';
  const spec = document.getElementById('specBtn');
  if (spec) {
    const a = document.createElement('a');
    a.href = 'harness.html';
    a.className = 'tbtn';
    a.textContent = 'Backend harness';
    a.style.textDecoration = 'none';
    spec.parentNode.insertBefore(a, spec);
  }

  // ------------------------------------------------- header + notes badge
  const origRenderHead = renderHead;
  window.renderHead = function () {
    origRenderHead();
    const w = WIRING[S.page];
    if (!w) return;
    const [cls, label] = { live: ['ok', 'Live backend'], partial: ['warn', 'Partly live'], mock: ['mute', 'Sample data'] }[w[0]];
    const chip = document.createElement('span');
    chip.className = 'chip ' + cls;
    chip.title = w[1];
    chip.textContent = label;
    chip.style.marginLeft = '8px';
    const h1 = document.querySelector('#phead h1');
    if (h1) h1.appendChild(chip);
  };
  const origRenderSpec = renderSpec;
  window.renderSpec = function () {
    origRenderSpec();
    const w = WIRING[S.page];
    if (!w) return;
    const div = document.createElement('div');
    div.className = 'banner ' + (w[0] === 'live' ? 'ok' : w[0] === 'partial' ? 'warn' : '');
    div.style.marginBottom = '12px';
    div.innerHTML = `<div><b>Backend status:</b> ${esc(w[1])}</div>`;
    const el = document.getElementById('spec');
    el.insertBefore(div, el.firstChild);
  };

  // Persist the path display mode whenever the prototype changes it.
  const origRender = render;
  window.render = function () {
    origRender();
    if (LS.settings && S.pathMode !== LS.settings.pathDisplayMode) {
      const mode = S.pathMode;
      LS.settings.pathDisplayMode = mode;
      call('settings_set', { pathDisplayMode: mode }).then((s) => (LS.settings = s), showError);
    }
  };

  // Real paths for files from the real scan; the prototype's fake paths otherwise.
  const origPathOf = pathOf;
  window.pathOf = function (dir, name) {
    if (!(realFiles() && S.scan.root && dir && dir[0] === S.scan.folder)) return origPathOf(dir, name);
    const parts = [...dir, name].filter(Boolean);
    if (S.pathMode === 'friendly') return parts.join(' › ');
    const rest = parts.slice(1);
    if (S.pathMode === 'full') return S.scan.root + (rest.length ? sep() + rest.join(sep()) : '');
    return '…' + sep() + parts.slice(name ? -2 : -1).join(sep());
  };

  // ---------------------------------------------------------------- scan
  window.pickFolder = function () {
    const usable = LS.folders.filter((f) => f.available);
    modal(`<div class="mh"><h2>Choose a folder to scan</h2></div>
      <div class="mb">
        ${usable.length ? '<p class="small muted">Folders FilePorter can already use:</p>' : '<p class="small muted">FilePorter only looks inside folders you choose.</p>'}
        ${usable.map((f) => `<div class="optc" onclick="LIVEFP.scanFolder('${esc(f.id)}')">📁 <div><b>${esc(f.displayName)}</b><div class="path">${esc(f.path)}</div></div></div>`).join('')}
      </div>
      <div class="mf"><button class="btn" onclick="closeModal()">Cancel</button>
        <button class="btn pri" data-focus onclick="LIVEFP.grantAndScan()">Choose another folder…</button></div>`);
  };

  async function refreshFolders() {
    LS.folders = await call('folders_list');
  }

  API.grantAndScan = async function () {
    closeModal();
    try {
      const res = await call('folders_grant', { title: 'Choose a folder to scan' });
      if (!res.folder) return; // picker closed
      await refreshFolders();
      API.scanFolder(res.folder.id);
    } catch (e) {
      showError(e);
    }
  };

  API.scanFolder = async function (folderId) {
    closeModal();
    const folder = LS.folders.find((f) => f.id === folderId);
    if (!folder) return;
    Object.assign(S.scan, { state: 'scanning', folder: folder.displayName, folderId, root: folder.path, error: null });
    S.states.scan = null;
    LS.progress = { filesScanned: 0, foldersScanned: 0 };
    if (S.page !== 'scan') S.page = 'scan';
    render();
    try {
      const started = await call('files_scan', { folderId, includeHidden: false });
      LS.scanOp = started.operationId;
      const early = LS.early[started.operationId];
      if (early) onDone(early.type, early.payload);
    } catch (e) {
      S.scan.state = 'error';
      S.scan.error = e;
      render();
    }
  };

  window.startScan = function () {
    if (S.scan.folderId) API.scanFolder(S.scan.folderId);
    else pickFolder();
  };
  window.cancelScan = function () {
    if (LS.scanOp) call('files_cancel', { operationId: LS.scanOp }).catch(showError);
  };
  window.permPrompt = function () {}; // the OS asks for permission itself

  async function loadScan(summary) {
    if (!LS.folders.length) await refreshFolders();
    const folder = LS.folders.find((f) => f.id === summary.folderId);
    const files = [];
    let cursor;
    do {
      const req = { scanId: summary.scanId, sort: 'name', limit: 500 };
      if (cursor) req.cursor = cursor;
      const page = await call('files_list', req);
      files.push(...page.items.map((f) => mapFile(f, summary.folderName)));
      cursor = page.nextCursor;
    } while (cursor && files.length < MAX_FILES);
    LS.summary = summary;
    S.files = files;
    S.dupSel = {};
    Object.assign(S.scan, {
      state: files.length ? 'results' : 'empty',
      folder: summary.folderName,
      folderId: summary.folderId,
      root: folder ? folder.path : null,
      error: null,
    });
  }

  function onDone(type, p) {
    if (ORG.ops.has(p.operationId)) return; // apply / undo, handled below
    if (p.operationId !== LS.scanOp) {
      LS.early[p.operationId] = { type, payload: p };
      return;
    }
    delete LS.early[p.operationId];
    LS.scanOp = null;
    if (type === 'completed') {
      loadScan(p.summary)
        .then(() => {
          render();
          announce(`Scan complete. ${p.summary.filesScanned} files.`);
        })
        .catch((e) => {
          S.scan.state = 'error';
          S.scan.error = e;
          render();
        });
      return;
    }
    if (p.status === 'cancelled') {
      S.scan.state = 'cancelled';
      LS.cancelledAt = LS.progress.filesScanned;
    } else {
      S.scan.state = 'error';
      S.scan.error = p.error || { code: 'E_INTERNAL', message: p.detail, retryable: false };
    }
    render();
  }

  TAURI.event.listen('scan://progress', ({ payload }) => {
    if (payload.operationId !== LS.scanOp) return;
    LS.progress = payload;
    if (S.page === 'scan' && S.scan.state === 'scanning') renderContent();
  });
  TAURI.event.listen('scan://completed', ({ payload }) => onDone('completed', payload));
  TAURI.event.listen('op://completed', ({ payload }) => onDone('op', payload));

  const origScan = P.scan.render;
  P.scan.render = function () {
    if (forced('scan')) return origScan.call(this); // design preview states stay as designed
    const st = S.scan.state;
    if (st === 'scanning') {
      const pr = LS.progress;
      return `<div class="card" style="max-width:620px;margin:30px auto">
        <div class="row"><span class="spin"></span><b>Scanning ${esc(S.scan.folder)}…</b><span style="flex:1"></span>
          <span class="muted small">${pr.filesScanned.toLocaleString()} files · ${pr.foldersScanned.toLocaleString()} folders</span></div>
        <div class="bar" style="margin:12px 0" role="progressbar" aria-busy="true"><i style="width:100%;opacity:.35"></i></div>
        <div class="row"><span class="muted small path">${esc(S.scan.root || '')}</span><span style="flex:1"></span>
          <button class="btn sm" onclick="cancelScan()">Cancel scan</button></div>
        <p class="small muted">Reading names, sizes and dates. Files are not opened.</p></div>`;
    }
    if (st === 'error' && S.scan.error) {
      const e = S.scan.error;
      return `<div class="banner err">⚠️ <div><b>FilePorter couldn’t scan “${esc(S.scan.folder || 'this folder')}”.</b><br>${esc(e.message)}
        <div class="row" style="margin-top:8px">${e.retryable ? '<button class="btn sm" onclick="startScan()">Try again</button>' : ''}
          <button class="btn sm" onclick="pickFolder()">Choose another folder</button></div>
        <div class="small" style="margin-top:6px;opacity:.8">Error code ${esc(e.code)} · ${e.retryable ? 'retryable' : 'not retryable'}</div></div></div>`;
    }
    if (st === 'cancelled') {
      return `<div class="banner warn">⏹ <div><b>Scan cancelled.</b> ${LS.cancelledAt.toLocaleString()} files had been read when you stopped. Partial results aren’t kept, so nothing looks complete when it isn’t.
        <div class="row" style="margin-top:8px"><button class="btn sm pri" onclick="startScan()">Scan again</button>
          <button class="btn sm" onclick="pickFolder()">Choose different folder</button></div></div></div>`;
    }
    if (st === 'empty') {
      return emptyBox('📂', 'No files found', `Nothing to list in ${esc(S.scan.folder)}. Hidden files and app packages (such as .app bundles) are skipped.`,
        '<button class="btn pri" onclick="pickFolder()">Choose another folder</button>');
    }
    let html = origScan.call(this);
    if (st === 'results' && LS.summary) {
      html = html.replace(/0 duplicate groups found\s*<button[^>]*>Review →<\/button>/, 'duplicate check arrives in Milestone 4.');
      const s = LS.summary;
      const notes = [];
      if (s.filesScanned > S.files.length) notes.push(`Showing the first ${S.files.length.toLocaleString()} of ${s.filesScanned.toLocaleString()} files (prototype display limit).`);
      notes.push(`${s.foldersScanned.toLocaleString()} folders · scanned ${new Date(s.finishedAt).toLocaleString()}.`);
      html = html.replace('</div></div>', ` <span class="small" style="opacity:.8">${notes.join(' ')}</span></div></div>`);
    }
    return html;
  };

  // ---------------------------------------------------- organise (not yet)
  const origDupGroups = dupGroups;
  window.dupGroups = function () {
    return realFiles() ? [] : origDupGroups();
  };

  // ------------------------------------------- organise: plan → apply → undo
  const ORG = { ops: new Set(), plan: null, policy: 'keepBoth', running: null, early: {}, history: [], details: {} };
  const KIND_LABEL = { categorize: 'Categorize', duplicates: 'Duplicates', rule: 'Rule applied', undo: 'Undo', scan: 'Scan' };
  const when = (t) => {
    const d = new Date(t);
    const today = new Date().toDateString() === d.toDateString();
    return today ? 'Today, ' + d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }) : d.toLocaleString([], { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
  };

  async function refreshOps() {
    const page = await call('history_list', { limit: 100 });
    ORG.history = page.items;
    S.history = page.items.map((h) => ({
      id: h.operationId,
      when: when(h.startedAt),
      kind: KIND_LABEL[h.kind] || h.kind,
      title: h.title,
      n: h.itemCount,
      status: h.status,
      undo: h.undoable,
      detail: h.detail + (h.undoUnavailableReason && h.status !== 'undone' && h.kind !== 'undo' ? ` Undo isn’t available: ${h.undoUnavailableReason}` : ''),
      real: true,
    }));
  }

  // Folder segments of an absolute path, shown like the file list does
  // (scanned folder name first) so the path display setting applies.
  function dirOf(abs) {
    const root = S.scan.root;
    const parts = abs.split(sep()).slice(0, -1);
    if (root && abs.startsWith(root + sep())) return [S.scan.folder, ...abs.slice(root.length + 1).split(sep()).slice(0, -1)];
    return parts.filter(Boolean);
  }

  function previewModal() {
    const p = ORG.plan;
    const rows = p.actions.slice(0, 300).map((a) => {
      const c = a.conflict;
      const chip = !c ? '' : c.policy === 'keepBoth' ? `<span class="chip warn">saved as ${esc(c.resolvedName || '')}</span>` : c.policy === 'skip' ? '<span class="chip mute">skipped</span>' : '<span class="chip err">replaces existing</span>';
      const f = S.files.find((x) => x.id === a.fileId);
      return `<tr><td>${ICON[f ? f.t : 'other']} ${esc(a.name)} ${chip}</td><td class="path">${esc(pathOf(dirOf(a.from), ''))}</td><td class="path">${esc(pathOf(dirOf(a.to || ''), ''))}</td></tr>`;
    }).join('');
    const more = p.actions.length > 300 ? `<p class="small muted">…and ${p.actions.length - 300} more.</p>` : '';
    const conflicts = p.conflictCount
      ? `<div class="banner warn">⚠️ <div>${p.conflictCount} name conflict${p.conflictCount === 1 ? '' : 's'}: a file with the same name is already in the destination (or two files share a name). Choose what to do below.</div></div>`
      : '';
    const sel = (v, label) => `<option value="${v}" ${ORG.policy === v ? 'selected' : ''}>${label}</option>`;
    const expires = new Date(p.expiresAt).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
    modal(`<div class="mh"><div style="font-size:24px">👀</div><div><h2>Preview: ${esc(p.title)}</h2><p class="small muted" style="margin:4px 0 0">${p.actionCount} file${p.actionCount === 1 ? '' : 's'} (${fmt(p.totalBytes)}) will move into category folders. Nothing is changed until you confirm. Preview valid until ${expires}.</p></div></div>
      <div class="mb">${conflicts}
      ${p.actionCount ? `<div style="max-height:300px;overflow:auto;border:1px solid var(--line);border-radius:8px"><table><thead><tr><th>File</th><th>From</th><th>To</th></tr></thead><tbody>${rows}</tbody></table></div>${more}` : '<p>Everything is already in its category folder. Nothing to move.</p>'}
      <div class="row" style="margin-top:12px"><span class="small"><b>If a name already exists:</b></span><select id="colPol" onchange="LIVEFP.orgPolicy(this.value)">${sel('keepBoth', 'Keep both (add “ (2)”)')}${sel('skip', 'Skip that file')}${sel('replace', 'Replace existing (old file to Trash)')}</select></div></div>
      <div class="mf"><button class="btn" onclick="closeModal()">Cancel</button><button class="btn pri" data-focus ${p.actionCount ? '' : 'disabled'} onclick="LIVEFP.orgApply(false)">Move ${p.actionCount} file${p.actionCount === 1 ? '' : 's'}</button></div>`, true);
  }

  async function preview() {
    if (!LS.summary) return go('scan');
    try {
      ORG.plan = await call('categorize_preview', { scanId: LS.summary.scanId, conflictPolicy: ORG.policy });
      previewModal();
    } catch (e) {
      closeModal();
      showError(e);
    }
  }
  window.catPreview = function () {
    if (!realFiles()) return toast('Scan a folder first.');
    preview();
  };
  API.orgPolicy = function (v) {
    ORG.policy = v;
    preview();
  };

  function progressModal(title, op) {
    modal(`<div class="mh"><span class="spin"></span><h2>${esc(title)}…</h2></div><div class="mb"><div class="bar" role="progressbar"><i id="opbar" style="width:0"></i></div><p class="small" id="optext">Starting…</p></div>
      <div class="mf"><button class="btn" onclick="LIVEFP.orgCancel('${op}')">Cancel</button></div>`);
  }
  API.orgCancel = function (op) {
    call('operation_cancel', { operationId: op }).catch(showError);
    const t = document.getElementById('optext');
    if (t) t.textContent = 'Stopping after the current file…';
  };

  function track(op, title, kind) {
    ORG.ops.add(op);
    ORG.running = { op, title, kind };
    progressModal(title, op);
    const early = ORG.early[op];
    delete ORG.early[op];
    if (early) finish(early);
  }

  async function finish(p) {
    ORG.running = null;
    closeModal();
    try {
      if (LS.summary) await loadScan(LS.summary);
    } catch (e) {
      /* the scan may have been replaced; History still updates */
    }
    await refreshOps().catch(showError);
    render();
    const undoBtn = p.status !== 'failed' && p.succeeded > 0 && !ORG.undoOps.has(p.operationId);
    const msg = p.status === 'completed' ? `✅ ${esc(p.detail)}` : p.status === 'cancelled' ? `⏹ ${esc(p.detail)}` : `⚠️ ${esc(p.detail)}${p.error ? ' (' + esc(p.error.code) + ')' : ''}`;
    toast(msg, undoBtn ? 'Undo' : null, undoBtn ? () => window.undoOp(p.operationId) : null, 8000);
    announce(p.detail);
  }
  ORG.undoOps = new Set();

  TAURI.event.listen('op://progress', ({ payload }) => {
    if (!ORG.running || payload.operationId !== ORG.running.op) return;
    const bar = document.getElementById('opbar');
    const txt = document.getElementById('optext');
    const total = payload.total || 0;
    if (bar && total) bar.style.width = Math.round((100 * payload.completed) / total) + '%';
    if (txt) txt.textContent = `${payload.completed} of ${total} files${payload.bytesTotal ? ' · ' + fmt(payload.bytesDone || 0) + ' of ' + fmt(payload.bytesTotal) : ''}`;
  });
  TAURI.event.listen('op://completed', ({ payload }) => {
    if (ORG.ops.has(payload.operationId)) return finish(payload);
    if (payload.operationId !== LS.scanOp) ORG.early[payload.operationId] = payload; // may be ours, before the command returned
  });

  API.orgApply = async function (confirmed) {
    const p = ORG.plan;
    if (!p) return;
    if (p.needsReplaceConfirmation && !confirmed) {
      return modal(`<div class="mh"><div style="font-size:26px">⚠️</div><div><h2>Replace existing files?</h2></div></div><div class="mb">Files that are already there will be moved to ${S.plat === 'mac' ? 'the Trash' : 'the Recycle Bin'} and replaced. Undo puts the moved files back, but the replaced files stay in the Trash for you to restore by hand.<label class="row" style="margin-top:12px"><input type="checkbox" id="repck" onchange="document.getElementById('repgo').disabled=!this.checked"> I understand the existing files will be replaced</label></div><div class="mf"><button class="btn" onclick="LIVEFP.orgBack()">Back</button><button class="btn dan" id="repgo" disabled onclick="LIVEFP.orgApply(true)">Replace</button></div>`);
    }
    try {
      const { operationId } = await call('operation_apply', { planId: p.planId, confirmReplace: !!confirmed });
      ORG.plan = null;
      track(operationId, p.title, 'apply');
    } catch (e) {
      closeModal();
      if (e.code === 'E_PLAN_STALE') {
        toast(`⚠️ ${esc(e.message)}`, 'Preview again', () => preview(), 10000);
      } else showError(e);
    }
  };
  API.orgBack = previewModal;
  window.applyOp = function () {
    // Duplicates and rules arrive in Milestones 4–5.
    closeModal();
    modal(`<div class="mh"><div style="font-size:24px">🚧</div><h2>Not connected yet</h2></div>
      <div class="mb">Duplicates and rules arrive in Milestones 4–5. Organizing by category works now.<br><br><b>No files were changed.</b></div>
      <div class="mf"><button class="btn pri" data-focus onclick="closeModal()">OK</button></div>`);
  };

  window.undoOp = function (id) {
    const h = S.history.find((x) => x.id === id) || { title: 'this change', n: '' };
    modal(`<div class="mh"><div style="font-size:24px">↩️</div><h2>Undo “${esc(h.title)}”?</h2></div><div class="mb">The moved files will be put back where they were. Undo only runs if every file is still exactly where FilePorter left it.</div><div class="mf"><button class="btn" onclick="closeModal()">Cancel</button><button class="btn pri" data-focus onclick="LIVEFP.orgUndo('${id}')">Undo</button></div>`);
  };
  API.orgUndo = async function (id) {
    const h = S.history.find((x) => x.id === id);
    try {
      const { operationId } = await call('operation_undo', { id });
      ORG.undoOps.add(operationId);
      track(operationId, 'Undo: ' + (h ? h.title : ''), 'undo');
    } catch (e) {
      closeModal();
      showError(e);
      refreshOps().then(render).catch(() => {});
    }
  };

  // History: real rows; a row expands to per-file outcomes.
  const statusOf = (s) => (s === 'running' ? '<span class="chip">Running</span>' : statusChip(s));
  const OUTCOME = { done: '<span class="chip ok">done</span>', skipped: '<span class="chip mute">skipped</span>', failed: '<span class="chip err">failed</span>', pending: '<span class="chip">pending</span>', undone: '<span class="chip mute">undone</span>' };
  API.histToggle = async function (id) {
    S._hx = S._hx === id ? null : id;
    renderContent();
    if (S._hx && !ORG.details[id]) {
      try {
        ORG.details[id] = await call('operation_detail', { id });
      } catch (e) {
        ORG.details[id] = { error: e };
      }
      if (S._hx === id) renderContent();
    }
  };
  const origHistory = P.history.render;
  P.history.render = function () {
    if (forced('history') || !S.history.length || !S.history[0].real) {
      if (!forced('history') && !S.history.length) return emptyBox('🕘', 'No changes yet', 'When you organize files, each change shows up here with an Undo option.', '<button class="btn" onclick="go(\'categories\')">Organize by category</button>');
      return origHistory.call(this);
    }
    const rowsHtml = S.history.map((h) => {
      let extra = '';
      if (S._hx === h.id) {
        const d = ORG.details[h.id];
        const items = !d ? '<span class="spin"></span>' : d.error ? esc(d.error.message) : `<table style="margin-top:8px"><thead><tr><th>Action</th><th>File</th><th>From</th><th>To</th><th>Outcome</th></tr></thead><tbody>${d.items.slice(0, 200).map((it) => `<tr><td class="small">${it.action}</td><td>${esc(it.name)}</td><td class="path">${esc(it.from)}</td><td class="path">${esc(it.to || '—')}</td><td>${OUTCOME[it.outcome] || it.outcome}${it.error ? ' <span class="small muted">' + esc(it.error.message) + '</span>' : ''}</td></tr>`).join('')}</tbody></table>${d.items.length > 200 ? `<p class="small muted">…and ${d.items.length - 200} more.</p>` : ''}`;
        extra = `<tr><td colspan="6" style="background:#151619"><div class="small">${esc(h.detail)}</div>${items}</td></tr>`;
      }
      return `<tr style="cursor:pointer" onclick="LIVEFP.histToggle('${h.id}')"><td class="small">${h.when}</td><td class="small">${h.kind}</td><td><b>${esc(h.title)}</b> <span class="path">${h.id}</span></td><td>${h.n}</td><td>${statusOf(h.status)}</td><td>${h.undo ? `<button class="btn sm" onclick="event.stopPropagation();undoOp('${h.id}')">↩ Undo</button>` : `<span class="small muted" title="${esc(h.detail)}">—</span>`}</td></tr>${extra}`;
    }).join('');
    return `<div class="row" style="margin-bottom:10px"><span style="flex:1"></span><button class="btn sm" onclick="LIVEFP.histRefresh()">Refresh</button></div>
      <div class="card" style="padding:0"><table><thead><tr><th>When</th><th>Type</th><th>What</th><th>Files</th><th>Status</th><th style="width:120px"></th></tr></thead><tbody>${rowsHtml}</tbody></table></div>
      <p class="small muted" style="margin-top:10px">Click a row for per-file details. Undo is only offered while every affected file is still where FilePorter put it.</p>`;
  };
  API.histRefresh = function () {
    ORG.details = {};
    refreshOps().then(render).catch(showError);
  };
  const origGo = window.go;
  window.go = function (page) {
    origGo(page);
    if (page === 'history') API.histRefresh();
  };

  const origDup = P.duplicates.render;
  P.duplicates.render = function () {
    if (!realFiles()) return origDup.call(this);
    const saved = S.files;
    let inner;
    S.files = SEED.map((x) => ({ ...x }));
    try {
      inner = origDup.call(this);
    } finally {
      S.files = saved;
    }
    return `<div class="futlock"><div class="futbody" aria-hidden="true" inert>${inner}</div>
      <div class="futov"><div class="futcard" role="status"><div class="futic">👯</div><span class="chip warn">Milestone 4</span>
        <h3>Duplicate detection isn’t connected yet</h3>
        <p>Your scan of ${esc(S.scan.folder)} found ${S.files.length.toLocaleString()} files. Content hashing and duplicate groups arrive in Milestone 4. The planned screen is shown faded behind this message, with sample data.</p>
        <button class="btn pri" onclick="go('scan')">Back to files</button></div></div></div>`;
  };

  // ------------------------------------------------------------- settings
  API.grantOnly = async function () {
    try {
      const res = await call('folders_grant', { title: 'Choose a folder FilePorter can use' });
      if (res.folder) {
        await refreshFolders();
        render();
        toast(`📁 ${esc(res.folder.displayName)} added.`);
      }
    } catch (e) {
      showError(e);
    }
  };
  API.revoke = async function (id) {
    try {
      await call('folders_revoke', { id });
      await refreshFolders();
      if (S.scan.folderId === id) {
        S.files = [];
        Object.assign(S.scan, { state: 'idle', folder: null, folderId: null, root: null });
        LS.summary = null;
      }
      render();
    } catch (e) {
      showError(e);
    }
  };
  API.setName = function (name) {
    call('settings_set', { deviceName: name }).then(
      (s) => {
        LS.settings = s;
        toast('Device name saved.');
      },
      (e) => {
        showError(e);
        render();
      },
    );
  };

  const origSettings = P.settings.render;
  P.settings.render = function () {
    let html = origSettings.call(this);
    const rows = LS.folders.map((f) => `<tr><td>📁 ${esc(f.displayName)}<div class="path small">${esc(f.path)}</div></td>
        <td>${f.available ? '<span class="chip ok">Allowed</span>' : '<span class="chip warn">Unavailable</span>'}</td>
        <td><button class="btn sm" onclick="LIVEFP.revoke('${esc(f.id)}')">Remove</button></td></tr>`).join('');
    html = html.replace(/<div class="card"><b>Folder access<\/b>[\s\S]*?<\/table><\/div>/,
      `<div class="card"><b>Folder access</b><table style="margin-top:8px">${rows || '<tr><td class="muted small">No folders yet.</td></tr>'}</table>
        <button class="btn sm" style="margin-top:8px" onclick="LIVEFP.grantOnly()">Grant a folder…</button></div>`);
    if (LS.settings) {
      html = html.replace(/(<label>This computer’s name<\/label><input type="text") value="[^"]*"/,
        `$1 onchange="LIVEFP.setName(this.value)" value="${esc(LS.settings.deviceName)}"`);
    }
    if (LS.caps) {
      const c = LS.caps;
      const yes = (v) => (v ? '<span class="chip ok">Yes</span>' : '<span class="chip mute">Not yet</span>');
      html = html.replace(/<div class="card"><b>Platform capabilities[\s\S]*?<\/table><\/div>/,
        `<div class="card"><b>Platform capabilities – ${c.os === 'windows' ? 'Windows' : c.os === 'macos' ? 'macOS' : 'Linux'}</b> <span class="chip ok">from backend</span>
          <table class="small" style="margin-top:8px">
          <tr><td>Removed files go to</td><td>${esc(c.trashLabel)}</td></tr>
          <tr><td>Undo can restore from ${esc(c.trashLabel)}</td><td>${yes(c.trashUndo)}</td></tr>
          <tr><td>Local network discovery</td><td>${yes(c.lanDiscovery)}</td></tr>
          <tr><td>Long paths (over 260 characters)</td><td>${yes(c.longPaths)}</td></tr>
          <tr><td>Background folder monitoring</td><td>${yes(c.folderMonitoring)}</td></tr>
          <tr><td>Resumable transfers</td><td>${yes(c.resumableTransfers)}</td></tr>
          <tr><td>Show files in</td><td>${esc(c.fileManagerLabel)}</td></tr></table></div>`);
    }
    return html;
  };

  // ============================================================ sharing
  // Nearby Devices, Send Files and Transfers & Inbox, on the real backend.
  const SH = {
    devices: [], // Device[] from the backend
    sel: null, // selected device id
    blocked: null, // AppError when discovery can't run
    pairing: null, // { pairingId, deviceId, name, code, incoming, approved }
    send: { picked: null, device: null, tid: null, state: null, error: null },
    progress: {}, // transferId -> TransferProgress
    incoming: [], // TransferIncoming[] awaiting an answer
    conflicts: [], // TransferConflict[] awaiting an answer
    history: [],
    dest: {}, // transferId -> destFolderId ('' = Downloads)
  };
  const TERMINAL = ['completed', 'failed', 'cancelled', 'declined'];
  const osLabel = (d) => (d.os === 'windows' ? 'Windows' : d.os === 'linux' ? 'Linux' : 'macOS') + (d.osVersion ? ' ' + d.osVersion : '');
  const icon = (d) => (d.os === 'windows' ? '🖥️' : '💻');
  function ago(iso) {
    if (!iso) return '—';
    const s = Math.max(0, (Date.now() - new Date(iso).getTime()) / 1000);
    if (s < 60) return 'just now';
    if (s < 3600) return Math.round(s / 60) + ' min ago';
    if (s < 86400) return Math.round(s / 3600) + ' h ago';
    return new Date(iso).toLocaleDateString();
  }
  const code3 = (c) => esc(c.slice(0, 3) + ' ' + c.slice(3));
  const devName = (id) => (SH.devices.find((d) => d.deviceId === id) || {}).name || 'the other computer';

  // Keep the prototype's own lists (overview counts, nav badge) in step.
  function syncProto() {
    S.devices = SH.devices.map((d) => ({
      id: d.deviceId, name: d.name, os: osLabel(d), ip: d.address || '—', icon: icon(d),
      state: d.state, last: d.state === 'unavailable' ? 'Last seen ' + ago(d.lastSeenAt) : 'Seen ' + ago(d.lastSeenAt),
    }));
    S.transfers = SH.history.map((t) => ({
      id: t.transferId, dir: t.direction, what: t.title, size: t.totalBytes, peer: t.deviceName,
      when: ago(t.startedAt), status: t.state, verified: t.verified, err: t.error && t.error.message,
    }));
  }
  function rerender(pages) {
    syncProto();
    if (pages.includes(S.page)) renderContent();
    renderNavBadges();
  }
  function renderNavBadges() {
    // The nav is part of render(); a light re-render keeps badges right.
    if (typeof renderNav === 'function') renderNav();
  }
  async function refreshDevices() {
    SH.devices = await call('devices_list');
    rerender(['devices', 'send', 'overview']);
  }
  async function refreshHistory() {
    SH.history = (await call('transfers_list', { limit: 100 })).items;
    rerender(['transfers', 'overview']);
  }
  function upsertDevice(d) {
    const i = SH.devices.findIndex((x) => x.deviceId === d.deviceId);
    if (i >= 0) SH.devices[i] = d;
    else SH.devices.push(d);
    rerender(['devices', 'send', 'overview']);
  }

  TAURI.event.listen('device://found', ({ payload }) => upsertDevice(payload.device));
  TAURI.event.listen('device://updated', ({ payload }) => upsertDevice(payload.device));
  TAURI.event.listen('device://lost', ({ payload }) => {
    SH.devices = SH.devices.filter((d) => d.deviceId !== payload.deviceId);
    rerender(['devices', 'send', 'overview']);
  });

  // ------------------------------------------------------------ pairing
  function pairModal() {
    const p = SH.pairing;
    if (!p) return closeModal();
    const head = p.incoming ? `${esc(p.name)} wants to pair` : `Pair with ${esc(p.name)}`;
    const body = p.approved
      ? `<div class="row small"><span class="spin"></span> You approved. Waiting for <b>${esc(p.name)}</b> to approve too…</div>`
      : `${p.incoming ? 'Only approve if you started this on the other computer and' : 'Check that'} the same code is showing on <b>${esc(p.name)}</b>.`;
    modal(`<div class="mh"><div style="font-size:24px">${p.incoming ? '📲' : '🔗'}</div><div><h2>${head}</h2></div></div>
      <div class="mb">${body}<div class="code">${code3(p.code)}</div><div class="small muted">Both people must approve. The code expires in 2 minutes.</div></div>
      <div class="mf"><button class="btn" onclick="LIVEFP.pairNo()">${p.incoming ? 'Decline' : 'Cancel'}</button>
      ${p.approved ? '' : '<button class="btn pri" data-focus onclick="LIVEFP.pairYes()">Codes match – Approve</button>'}</div>`);
  }
  API.pair = async function (id) {
    const name = devName(id);
    try {
      const r = await call('pair_request', { deviceId: id });
      SH.pairing = { pairingId: r.pairingId, deviceId: id, name, code: r.code, incoming: false, approved: false };
      pairModal();
    } catch (e) {
      showError(e);
    }
  };
  API.pairYes = function () {
    const p = SH.pairing;
    if (!p) return;
    p.approved = true;
    pairModal();
    call('pair_respond', { pairingId: p.pairingId, accept: true }).catch(showError);
  };
  API.pairNo = function () {
    const p = SH.pairing;
    if (!p) return closeModal();
    SH.pairing = null;
    closeModal();
    if (p.approved || !p.incoming) call('pair_cancel', { pairingId: p.pairingId }).catch(() => {});
    if (!p.approved) call('pair_respond', { pairingId: p.pairingId, accept: false }).catch(() => {});
  };
  TAURI.event.listen('pair://incoming', ({ payload }) => {
    SH.pairing = { pairingId: payload.pairingId, deviceId: payload.device.deviceId, name: payload.device.name, code: payload.code, incoming: true, approved: false };
    pairModal();
  });
  TAURI.event.listen('pair://result', ({ payload }) => {
    const p = SH.pairing;
    const name = devName(payload.deviceId);
    if (p && p.pairingId === payload.pairingId) {
      SH.pairing = null;
      closeModal();
    }
    const msg = {
      approved: `✅ ${esc(name)} is now trusted. Transfers between you are encrypted and verified.`,
      rejected: `Pairing with ${esc(name)} was declined or cancelled. Nothing was shared.`,
      timedOut: `Pairing with ${esc(name)} timed out.`,
      failed: `Pairing with ${esc(name)} didn’t complete${payload.error ? ': ' + esc(payload.error.message) : '.'}`,
    }[payload.outcome];
    toast(msg);
    refreshDevices().catch(showError);
  });

  API.forget = function (id) {
    modal(`<div class="mh"><h2>Forget ${esc(devName(id))}?</h2></div><div class="mb">You’ll need to pair again before sending or receiving files with this computer.</div>
      <div class="mf"><button class="btn" onclick="closeModal()">Cancel</button><button class="btn dan" onclick="LIVEFP.forgetGo('${esc(id)}')">Forget</button></div>`);
  };
  API.forgetGo = function (id) {
    closeModal();
    call('devices_forget', { deviceId: id }).then(refreshDevices, showError);
  };
  API.addManual = async function () {
    const host = (document.getElementById('fpHost') || {}).value || '';
    const port = parseInt((document.getElementById('fpPort') || {}).value, 10);
    try {
      const d = await call('devices_add_manual', port ? { host, port } : { host });
      upsertDevice(d);
      SH.sel = d.deviceId;
      toast(`Found ${esc(d.name)}.`);
      renderContent();
    } catch (e) {
      showError(e);
    }
  };
  API.rescan = function () {
    call('devices_discover_start').then(() => { SH.blocked = null; return refreshDevices(); }, (e) => { SH.blocked = e; renderContent(); });
  };
  API.selDevice = function (id) {
    SH.sel = id;
    renderContent();
  };

  const LAB = {
    trusted: '<span class="chip ok">Trusted</span>', new: '<span class="chip info">New</span>',
    unavailable: '<span class="chip mute">Unavailable</span>', pairing: '<span class="chip warn">Pairing…</span>',
  };
  const manualForm = () => `<div class="card" style="margin-top:14px"><b>Add a computer by address</b>
    <p class="small muted" style="margin:4px 0 8px">If discovery is blocked (guest Wi-Fi, VPN, firewall), enter the other computer’s IP address. It shows in its Nearby Devices screen.</p>
    <div class="row"><input id="fpHost" type="text" placeholder="192.168.1.24" style="flex:1"><input id="fpPort" type="text" placeholder="47800" style="width:90px">
    <button class="btn" onclick="LIVEFP.addManual()">Add</button></div></div>`;

  P.devices.head = () => '';
  P.devices.render = function () {
    const blocked = SH.blocked
      ? `<div class="banner err">🧱 <div><b>Discovery isn’t working on this network.</b> ${esc(SH.blocked.message)}<div class="row" style="margin-top:8px"><button class="btn sm" onclick="LIVEFP.rescan()">Try again</button></div><div class="small" style="opacity:.8;margin-top:5px">${esc(SH.blocked.code)}</div></div></div>`
      : '';
    if (!SH.devices.length) {
      return blocked + emptyBox('<span class="pulse">📡</span>', 'Looking for nearby computers…',
        'Open FilePorter on the other computer and keep both on the same Wi-Fi or network. Guest Wi-Fi and VPNs often block discovery.',
        '<span class="spin"></span>') + manualForm();
    }
    const d = SH.devices.find((x) => x.deviceId === SH.sel) || SH.devices[0];
    const id = esc(d.deviceId);
    let action;
    if (d.state === 'trusted') {
      action = `<div class="row"><button class="btn pri" onclick="S.send.device='${id}';LIVEFP.sendTo('${id}')">Send files to this device</button><button class="btn" onclick="LIVEFP.forget('${id}')">Forget device</button></div>`;
    } else if (d.state === 'unavailable') {
      action = `<div class="banner info" style="margin:0 0 10px">This computer isn’t on the network right now. It may be off, asleep, or on another network.</div><button class="btn" onclick="LIVEFP.forget('${id}')">Forget device</button>`;
    } else if (d.state === 'pairing') {
      action = '<div class="row small"><span class="spin"></span> Pairing in progress…</div>';
    } else {
      action = `<p class="small muted">Pairing lets you send and receive files with this computer. You’ll both confirm the same 6-digit code.</p><button class="btn pri" onclick="LIVEFP.pair('${id}')">Pair with this device</button>`;
    }
    return `${blocked}<div class="row" style="margin-bottom:14px"><span class="spin"></span><span class="small muted">Searching continuously on this network</span></div>
    <div class="grid" style="grid-template-columns:1.1fr 1fr">
     <div class="grid" style="align-content:start;gap:8px">${SH.devices.map((x) => `<div class="dev ${x.deviceId === d.deviceId ? 'sel' : ''} ${x.state === 'unavailable' ? 'dis' : ''}" tabindex="0" onclick="LIVEFP.selDevice('${esc(x.deviceId)}')"><div class="av">${icon(x)}</div><div style="flex:1"><b>${esc(x.name)}</b><div class="small muted">${esc(osLabel(x))} · ${x.state === 'unavailable' ? 'last seen ' : 'seen '}${ago(x.lastSeenAt)}</div></div>${LAB[x.state] || ''}</div>`).join('')}</div>
     <div class="card" style="align-self:start"><div class="row"><div class="av" style="width:48px;height:48px;border-radius:12px;background:var(--surf3);display:grid;place-items:center;font-size:24px">${icon(d)}</div><div><h3 style="margin:0">${esc(d.name)}</h3>${LAB[d.state] || ''}</div></div>
      <table style="margin:14px 0"><tr><td class="muted">System</td><td>${esc(osLabel(d))}</td></tr><tr><td class="muted">Address</td><td>${esc(d.address || '—')}</td></tr>
      <tr><td class="muted">Last seen</td><td>${ago(d.lastSeenAt)}</td></tr><tr><td class="muted">Fingerprint</td><td class="path">${esc(d.fingerprint)}</td></tr></table>
      ${action}</div></div>${manualForm()}`;
  };

  // --------------------------------------------------------------- send
  const sendState = () => SH.send.state;
  API.sendTo = function (id) {
    SH.send.device = id;
    S.send.step = SH.send.picked ? 2 : 1;
    go('send');
  };
  API.pick = async function (mode) {
    try {
      const r = await call('transfer_pick_items', { mode });
      if (r.selectionId) SH.send.picked = r;
      renderContent();
    } catch (e) {
      showError(e);
    }
  };
  API.sendStep = function (n) {
    S.send.step = n;
    renderContent();
  };
  API.sendDevice = function (id) {
    SH.send.device = id;
    renderContent();
  };
  API.sendGo = async function () {
    const s = SH.send;
    try {
      const r = await call('transfer_send', { deviceId: s.device, selectionId: s.picked.selectionId });
      Object.assign(s, { tid: r.transferId, state: 'queued', error: null });
      S.send.step = 3;
      renderContent();
    } catch (e) {
      showError(e);
    }
  };
  API.sendCancel = function () {
    modal(`<div class="mh"><h2>Cancel this transfer?</h2></div><div class="mb">Files that already arrived completely stay on the other computer. The file in progress is removed.</div>
      <div class="mf"><button class="btn" onclick="closeModal()">Keep sending</button><button class="btn dan" onclick="closeModal();LIVEFP.cancelTx(LIVEFP.sendTid())">Cancel transfer</button></div>`);
  };
  API.sendTid = () => SH.send.tid;
  API.cancelTx = (tid) => call('transfer_cancel', { transferId: tid }).catch(showError);
  API.sendRetry = async function () {
    try {
      const r = await call('transfer_retry', { transferId: SH.send.tid });
      Object.assign(SH.send, { tid: r.transferId, state: 'queued', error: null });
      S.send.step = 3;
      renderContent();
    } catch (e) {
      showError(e);
    }
  };
  API.sendReset = function () {
    SH.send = { picked: null, device: null, tid: null, state: null, error: null };
    S.send.step = 1;
    renderContent();
  };

  P.send.head = () => '';
  P.send.render = function () {
    const s = SH.send;
    const st = sendState();
    const steps = ['Choose files', 'Choose device', 'Receiver approval', 'Transfer', 'Verify', 'Done'];
    const stepOf = { queued: 3, connecting: 3, awaitingApproval: 3, transferring: 4, verifying: 5, completed: 6 };
    const cur = st ? (stepOf[st] || 6) : S.send.step;
    const stepper = '<div class="stepper">' + steps.map((t, i) => `<div data-n="${i + 1}" class="${i + 1 < cur ? 'done' : i + 1 === cur ? 'cur' : ''}">${t}</div>`).join('') + '</div>';
    const dn = esc(devName(s.device));
    const items = s.picked ? s.picked.items : [];
    const total = s.picked ? s.picked.totalBytes : 0;
    const err = s.error ? `<div class="small" style="opacity:.8;margin-top:5px">${esc(s.error.code)}${s.error.retryable ? ' · retryable' : ''}</div>` : '';

    if (st === 'declined') return stepper + `<div class="banner err">🚫 <div><b>${dn} declined the transfer.</b> Nothing was sent.<div class="row" style="margin-top:8px"><button class="btn sm pri" onclick="LIVEFP.sendRetry()">Send again</button><button class="btn sm" onclick="LIVEFP.sendReset()">Start new transfer</button></div></div></div>`;
    if (st === 'failed') return stepper + `<div class="banner err">⚠️ <div><b>The transfer failed.</b> ${esc(s.error ? s.error.message : '')}<div class="row" style="margin-top:8px"><button class="btn sm pri" onclick="LIVEFP.sendRetry()">Retry from start</button><button class="btn sm" onclick="LIVEFP.sendReset()">Start new transfer</button></div>${err}</div></div>`;
    if (st === 'cancelled') return stepper + `<div class="banner warn">⏹ <div><b>The transfer was cancelled.</b> ${esc(s.error ? s.error.message : '')} Files that arrived completely were kept; the unfinished one was removed.<div class="row" style="margin-top:8px"><button class="btn sm pri" onclick="LIVEFP.sendReset()">Start new transfer</button></div></div></div>`;
    if (st === 'completed') return stepper + `<div class="card" style="text-align:center;padding:30px"><div style="font-size:44px">✅</div><h3>Sent and verified</h3><p class="muted">${items.length} item${items.length === 1 ? '' : 's'} arrived on ${dn}. Every file’s BLAKE3 checksum matched, so they’re identical to yours.</p><div class="row" style="justify-content:center"><button class="btn" onclick="go('transfers')">View in Transfers</button><button class="btn pri" onclick="LIVEFP.sendReset()">Send more</button></div></div>`;
    if (st === 'queued' || st === 'connecting' || st === 'awaitingApproval') {
      return stepper + `<div class="card" style="text-align:center;padding:30px"><div class="pulse" style="font-size:40px">⏳</div><h3>${st === 'awaitingApproval' ? `Waiting for ${dn} to accept` : `Connecting to ${dn}…`}</h3><p class="muted">They’ll see what you’re sending (${items.length} item${items.length === 1 ? '' : 's'}, ${fmt(total)}) and choose where to save it.</p>
        <div class="row" style="justify-content:center"><button class="btn" onclick="LIVEFP.cancelTx(LIVEFP.sendTid())">Cancel request</button></div></div>`;
    }
    if (st === 'transferring' || st === 'verifying') {
      const p = SH.progress[s.tid] || { bytesDone: 0, totalBytes: total, filesDone: 0, fileCount: 0 };
      const pct = p.totalBytes ? (100 * p.bytesDone) / p.totalBytes : 100;
      const speed = p.bytesPerSecond ? `${fmt(p.bytesPerSecond)}/s · ~${Math.max(1, Math.round((p.totalBytes - p.bytesDone) / p.bytesPerSecond))} s left` : '';
      return stepper + `<div class="card"><div class="row"><b>${st === 'transferring' ? 'Sending to ' + dn : 'Verifying files on ' + dn}</b><span class="chip ok">🔒 Encrypted (TLS 1.3)</span><span style="flex:1"></span>${st === 'transferring' ? `<span class="small muted">${fmt(p.bytesDone)} of ${fmt(p.totalBytes)} · ${p.filesDone}/${p.fileCount} files ${speed ? '· ' + speed : ''}</span>` : '<span class="spin"></span>'}</div>
        <div class="bar" style="margin:14px 0" role="progressbar" aria-valuenow="${Math.round(pct)}"><i style="width:${st === 'verifying' ? 100 : pct}%"></i></div>
        ${p.currentItem ? `<div class="small muted">Now: ${esc(p.currentItem)}</div>` : ''}
        <div class="row" style="margin-top:10px"><span style="flex:1"></span>${st === 'transferring' ? '<button class="btn" onclick="LIVEFP.sendCancel()">Cancel transfer</button>' : ''}</div></div>`;
    }
    if (S.send.step === 2 && s.picked) {
      return stepper + `<div class="card"><b>Send to…</b><div class="grid" style="gap:8px;margin-top:10px">${SH.devices.map((d) => {
        const ok = d.state === 'trusted';
        const id = esc(d.deviceId);
        return `<div class="dev ${s.device === d.deviceId ? 'sel' : ''} ${ok ? '' : 'dis'}" ${ok ? `onclick="LIVEFP.sendDevice('${id}')"` : ''}><div class="av">${icon(d)}</div><div style="flex:1"><b>${esc(d.name)}</b><div class="small muted">${ok ? esc(osLabel(d)) + ' · ready' : d.state === 'new' ? 'Not paired yet – pair first in Nearby Devices' : 'Not on the network right now'}</div></div>${ok ? '<span class="chip ok">Trusted</span>' : d.state === 'new' ? `<button class="btn sm" onclick="event.stopPropagation();LIVEFP.selDevice('${id}');go('devices')">Pair</button>` : ''}</div>`;
      }).join('') || '<p class="muted small">No computers yet. Open Nearby Devices to find and pair one.</p>'}</div>
      <div class="row" style="margin-top:14px"><button class="btn" onclick="LIVEFP.sendStep(1)">← Back</button><span style="flex:1"></span><button class="btn pri" ${s.device && SH.devices.some((d) => d.deviceId === s.device && d.state === 'trusted') ? '' : 'disabled'} onclick="LIVEFP.sendGo()">Send request</button></div></div>`;
    }
    const list = items.map((it) => `<div class="row" style="padding:6px 0;border-bottom:1px solid var(--line)">${it.isFolder ? '📁' : '📄'} <span style="flex:1">${esc(it.name)}${it.isFolder ? ` <span class="muted small">(${it.fileCount} files)</span>` : ''}</span><span class="muted small">${fmt(it.sizeBytes)}</span></div>`).join('');
    return stepper + `<div class="card"><div class="row" style="margin-bottom:12px"><b>What do you want to send?</b><span style="flex:1"></span><button class="btn sm" onclick="LIVEFP.pick('files')">Choose files…</button><button class="btn sm" onclick="LIVEFP.pick('folder')">Choose folder…</button></div>
      ${list || '<p class="small muted">Nothing chosen yet. Picking again replaces the current choice.</p>'}
      <div class="row" style="margin-top:10px"><span class="muted small">${items.length} selected · ${fmt(total)}</span><span style="flex:1"></span><button class="btn pri" ${items.length ? '' : 'disabled'} onclick="LIVEFP.sendStep(2)">Next: choose device →</button></div></div>`;
  };

  // ---------------------------------------------------------- transfers
  TAURI.event.listen('transfer://state', ({ payload }) => {
    const { transferId, state, error } = payload;
    if (transferId === SH.send.tid) {
      SH.send.state = state;
      SH.send.error = error || null;
      if (state === 'completed') announce('Transfer completed and verified');
    }
    if (state !== 'awaitingApproval') SH.incoming = SH.incoming.filter((i) => i.transferId !== transferId);
    if (TERMINAL.includes(state)) {
      SH.conflicts = SH.conflicts.filter((c) => c.transferId !== transferId);
      delete SH.progress[transferId];
      if (transferId !== SH.send.tid && state === 'completed') toast('📥 A transfer finished and every file was verified.');
      if (transferId !== SH.send.tid && state === 'failed' && error) showError(error);
    }
    refreshHistory().catch(() => {});
    rerender(['send', 'transfers']);
  });
  let lastProgressPaint = 0;
  TAURI.event.listen('transfer://progress', ({ payload }) => {
    SH.progress[payload.transferId] = payload;
    const now = Date.now();
    if (now - lastProgressPaint > 150 && (S.page === 'send' || S.page === 'transfers')) {
      lastProgressPaint = now;
      renderContent();
    }
  });
  TAURI.event.listen('transfer://incoming', ({ payload }) => {
    SH.incoming.push(payload);
    toast(`📥 ${esc(payload.device.name)} wants to send you ${payload.fileCount} file${payload.fileCount === 1 ? '' : 's'}.`, 'Review', () => go('transfers'), 10000);
    refreshHistory().catch(() => {});
    rerender(['transfers']);
  });
  TAURI.event.listen('transfer://conflict', ({ payload }) => {
    SH.conflicts.push(payload);
    if (SH.conflicts.length === 1) conflictModal();
  });

  API.accept = function (tid) {
    const sel = document.getElementById('dest-' + tid);
    const v = sel ? sel.value : '';
    call('transfer_accept', v ? { transferId: tid, destFolderId: v } : { transferId: tid }).catch(showError);
  };
  API.decline = function (tid) {
    SH.incoming = SH.incoming.filter((i) => i.transferId !== tid);
    renderContent();
    call('transfer_decline', { transferId: tid }).then(() => toast('Declined. The sender was told.'), showError);
  };
  API.retryTx = (tid) => call('transfer_retry', { transferId: tid }).then(refreshHistory, showError);

  function conflictModal() {
    const c = SH.conflicts[0];
    if (!c) return closeModal();
    const trash = LS.caps ? LS.caps.trashLabel : 'Trash';
    const keepName = c.name.split('/').pop().replace(/(\.[^.]*)?$/, ' (1)$1');
    modal(`<div class="mh"><div style="font-size:24px">📄</div><div><h2>“${esc(c.name.split('/').pop())}” already exists</h2><p class="small muted" style="margin:4px 0 0">${esc(c.name)}</p></div></div>
    <div class="mb"><table class="small" style="margin-bottom:12px"><tr><th></th><th>Size</th><th>Modified</th></tr>
      <tr><td>Your file</td><td>${fmt(c.existingSizeBytes)}</td><td>${c.existingModifiedAt ? new Date(c.existingModifiedAt).toLocaleString() : '—'}</td></tr>
      <tr><td>Incoming</td><td>${fmt(c.incomingSizeBytes)}</td><td>now</td></tr></table>
     <div class="optc sel" onclick="pickCol(this,'keep')"><input type="radio" name="cc" checked> <div><b>Keep both</b><div class="small muted">The incoming file is saved as “${esc(keepName)}”. Nothing is lost.</div></div></div>
     <div class="optc" onclick="pickCol(this,'replace')"><input type="radio" name="cc"> <div><b>Replace</b><div class="small muted">Your current file is moved to the ${esc(trash)} and the incoming one takes its place.</div></div></div>
     <div class="optc" onclick="pickCol(this,'skip')"><input type="radio" name="cc"> <div><b>Skip</b><div class="small muted">Don’t receive this file. Other files still arrive.</div></div></div>
     <label class="row small" style="margin-top:6px"><input type="checkbox" id="ccAll"> Do this for all conflicts in this transfer</label>
     <label class="row small" id="repConf" style="margin-top:8px;display:none;color:var(--err)"><input type="checkbox" onchange="$('#colGo').disabled=!this.checked"> I understand my current file will be moved to the ${esc(trash)}</label></div>
    <div class="mf"><button class="btn" onclick="LIVEFP.conflictCancel()">Cancel transfer</button><button class="btn pri" id="colGo" onclick="LIVEFP.conflictGo()">Continue</button></div>`);
    window._cc = 'keep';
  }
  API.conflictGo = function () {
    const c = SH.conflicts.shift();
    if (!c) return closeModal();
    const choice = { keep: 'keepBoth', replace: 'replace', skip: 'skip' }[window._cc] || 'keepBoth';
    const all = !!(document.getElementById('ccAll') || {}).checked;
    call('transfer_resolve_conflict', { transferId: c.transferId, itemId: c.itemId, choice, applyToAll: all }).catch(showError);
    if (all) SH.conflicts = SH.conflicts.filter((x) => x.transferId !== c.transferId);
    conflictModal();
  };
  API.conflictCancel = function () {
    const c = SH.conflicts[0];
    if (c) {
      SH.conflicts = SH.conflicts.filter((x) => x.transferId !== c.transferId);
      API.cancelTx(c.transferId);
    }
    conflictModal();
  };

  const TX_CHIP = {
    completed: '<span class="chip ok">Completed</span>', failed: '<span class="chip err">Failed</span>',
    cancelled: '<span class="chip warn">Cancelled</span>', declined: '<span class="chip mute">Declined</span>',
    awaitingApproval: '<span class="chip info">Waiting for approval</span>', transferring: '<span class="chip info">In progress</span>',
    verifying: '<span class="chip info">Verifying</span>', connecting: '<span class="chip info">Connecting</span>', queued: '<span class="chip mute">Queued</span>',
  };
  P.transfers.render = function () {
    const dests = (def) => `<option value="">${esc(def)} (Downloads)</option>` + LS.folders.filter((f) => f.available).map((f) => `<option value="${esc(f.id)}">${esc(f.path)}</option>`).join('');
    const cards = SH.incoming.map((inc) => {
      const tid = esc(inc.transferId);
      const names = inc.items.map((i) => i.name + (i.isFolder ? ` (folder, ${i.fileCount} files)` : '')).join(', ');
      return `<div class="card" style="border-color:#9aa0a8;box-shadow:0 0 0 3px var(--ring);margin-bottom:16px"><div class="row"><span style="font-size:26px">📥</span><div style="flex:1"><b>${esc(inc.device.name)} wants to send you ${inc.fileCount} file${inc.fileCount === 1 ? '' : 's'}</b> <span class="chip ok">Trusted</span><div class="small muted">${fmt(inc.totalBytes)} · ${esc(names)}</div></div></div>
       <div class="row" style="margin-top:12px"><span class="small">Save to</span><select id="dest-${tid}">${dests(inc.defaultDest)}</select><span style="flex:1"></span><button class="btn" onclick="LIVEFP.decline('${tid}')">Decline</button><button class="btn pri" onclick="LIVEFP.accept('${tid}')">Accept</button></div></div>`;
    }).join('');
    const rows = SH.history.map((t) => {
      const p = SH.progress[t.transferId];
      const live = !TERMINAL.includes(t.state);
      const bar = live && p ? `<div class="bar" style="margin-top:6px;height:6px"><i style="width:${p.totalBytes ? (100 * p.bytesDone) / p.totalBytes : 0}%"></i></div><div class="small muted">${fmt(p.bytesDone)} of ${fmt(p.totalBytes)}${p.bytesPerSecond ? ' · ' + fmt(p.bytesPerSecond) + '/s' : ''}</div>` : '';
      const tid = esc(t.transferId);
      const act = live ? `<button class="btn sm" onclick="LIVEFP.cancelTx('${tid}')">Cancel</button>`
        : t.direction === 'sent' && (t.state === 'failed' || t.state === 'cancelled' || t.state === 'declined') ? `<button class="btn sm" onclick="LIVEFP.retryTx('${tid}')">Retry</button>` : '';
      return `<tr><td>${t.direction === 'sent' ? '📤' : '📥'}</td><td>${esc(t.title)}${t.error && t.state !== 'completed' ? `<div class="small" style="color:var(--err)">${esc(t.error.message)}</div>` : ''}${bar}</td><td class="small">${esc(t.deviceName)}</td><td>${fmt(t.totalBytes)}</td><td class="small">${ago(t.startedAt)}</td><td>${TX_CHIP[t.state] || esc(t.state)} ${t.verified ? '<span class="chip info" title="Every file’s BLAKE3 checksum matched">✔ verified</span>' : ''}</td><td>${act}</td></tr>`;
    }).join('');
    return cards + `<div class="card" style="padding:0"><table><thead><tr><th></th><th>Items</th><th>Device</th><th>Size</th><th>When</th><th>Status</th><th></th></tr></thead><tbody>
      ${rows || '<tr><td colspan="7" class="muted small" style="padding:16px">Nothing sent or received yet.</td></tr>'}</tbody></table></div>`;
  };

  async function initSharing() {
    try {
      await call('devices_discover_start');
    } catch (e) {
      SH.blocked = e;
    }
    await Promise.all([refreshDevices(), refreshHistory()]);
  }

  // ---------------------------------------------------------------- start
  (async function init() {
    try {
      const [caps, settings, ping] = await Promise.all([call('platform_capabilities'), call('settings_get'), call('app_ping'), refreshFolders()]);
      LS.caps = caps;
      LS.os = caps.os;
      LS.settings = settings;
      S.plat = caps.os === 'windows' ? 'win' : 'mac';
      S.pathMode = settings.pathDisplayMode;
      document.querySelectorAll('#platSeg button').forEach((b) => b.classList.toggle('on', b.dataset.p === S.plat));
      if (topNote) topNote.title = `Backend ${ping.appVersion} · contract ${ping.contractVersion} · ${ping.osVersion}`;
      const latest = await call('scans_latest');
      if (latest) await loadScan(latest);
      await refreshOps();
      await initSharing();
    } catch (e) {
      showError(e);
    }
    render();
  })();
})();

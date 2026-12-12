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

for (const name of ['op://progress', 'op://completed', 'scan://progress', 'scan://completed']) {
  listen(name, ({ payload }) => {
    logEvent(name, payload);
    if (payload.operationId !== currentOp) return;
    if (name === 'op://progress' && payload.total) $('bar').value = payload.completed / payload.total;
    if (name === 'op://completed') { $('cancel').disabled = true; currentOp = null; }
  });
}

call('app_ping');

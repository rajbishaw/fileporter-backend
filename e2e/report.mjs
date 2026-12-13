// Builds the HTML test report from one or more click-through runs.
//
//   node e2e/report.mjs <out.html> <run dir> [<run dir> …] [--notes notes.json]
//
// Each run dir holds result.json and shots/ (from e2e/run.mjs). Screenshots
// are embedded, so the report is a single file. notes.json may add a summary
// section: { "title", "summary": [..], "sections": [{ "title", "rows": [[k, v, status?]] }] }.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const esc = (s) => String(s ?? "").replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
const badge = (s, text) => `<span class="b ${esc(s)}">${text ? esc(text) : { pass: "Pass", fail: "Fail", warn: "Warning", skip: "Skipped", info: "Info" }[s] || esc(s)}</span>`;

function img(dir, name) {
  if (!name) return "";
  const p = path.join(dir, "shots", name);
  if (!fs.existsSync(p)) return "";
  return `data:image/jpeg;base64,${fs.readFileSync(p).toString("base64")}`;
}

function runSection(dir, r, i) {
  const res = r.results || [];
  const n = (s) => res.filter((x) => x.status === s).length;
  const buttons = r.buttons || [];
  const clickedN = buttons.filter((b) => b.clicked).length;
  const st = (b) => b.status || (b.clicked ? "clicked" : "not clicked");
  const clickable = buttons.filter((b) => st(b) !== "disabled").length;
  const areas = [...new Set(res.map((x) => x.area))];
  const verdict = r.crashed || n("fail") ? "fail" : n("warn") ? "warn" : "pass";
  return `
<section class="run" id="run-${i}">
  <h2>${esc(r.label)} ${badge(verdict)}</h2>
  <p class="muted">${esc(r.os)} · FilePorter ${esc(r.app || "?")} · started ${esc((r.started || "").replace("T", " ").slice(0, 19))} UTC · ${r.durationS ?? "?"} s</p>
  ${r.crashed ? `<div class="alert">The run stopped early: <code>${esc(r.crashed)}</code></div>` : ""}
  <div class="tiles">
    <div class="tile"><b>${res.length}</b><span>steps</span></div>
    <div class="tile ok"><b>${n("pass")}</b><span>passed</span></div>
    <div class="tile ${n("fail") ? "bad" : ""}"><b>${n("fail")}</b><span>failed</span></div>
    <div class="tile ${n("warn") ? "mid" : ""}"><b>${n("warn")}</b><span>warnings</span></div>
    <div class="tile"><b>${clickedN}/${clickable}</b><span>enabled buttons clicked</span></div>
    <div class="tile"><b>${(r.commands || []).length}</b><span>backend commands used</span></div>
    ${r.peer ? `<div class="tile"><b>${r.peer.receivedFiles}</b><span>files received by the 2nd computer</span></div>` : ""}
  </div>
  ${areas.map((a) => `
  <h3>${esc(a)}</h3>
  <table class="steps"><thead><tr><th>Step</th><th>Result</th><th>Notes</th><th class="r">Time</th><th>Screen</th></tr></thead><tbody>
  ${res.filter((x) => x.area === a).map((x) => {
    const src = img(dir, x.shot);
    return `<tr class="${x.status}"><td>${esc(x.name)}</td><td>${badge(x.status)}</td><td>${esc(x.detail)}${x.failedCalls?.length ? `<div class="muted small">Backend errors: ${x.failedCalls.map((c) => `${esc(c.cmd)} ${esc(c.code || "")}`).join(", ")}</div>` : ""}</td><td class="r">${(x.ms / 1000).toFixed(1)} s</td><td>${src ? `<a href="#" class="th" data-full="${src}"><img loading="lazy" src="${src}" alt="Screenshot: ${esc(x.name)}"></a>` : ""}</td></tr>`;
  }).join("")}
  </tbody></table>`).join("")}

  <h3>Button coverage</h3>
  <p class="muted">Every button that appeared on a screen during the run. Buttons repeated per file, device or category are grouped (‹file›, ‹device card›…; counts shown as #). <b>Disabled</b>: never enabled during the run (for example Next on a single page). <b>Skipped</b>: left out of the sweep on purpose because it is destructive and tested in its own step.</p>
  <table class="cov"><thead><tr><th>Screen › button</th><th>Result</th></tr></thead><tbody>
  ${buttons.map((b) => `<tr><td>${esc(b.key)}</td><td>${st(b) === "clicked" ? badge("pass", "clicked") : st(b) === "not clicked" ? badge("warn", "not clicked") : badge("skip", st(b))}</td></tr>`).join("")}
  </tbody></table>

  <h3>Backend commands</h3>
  <p class="muted">Backend commands the interface called during the run (counted by the app). Errors shown to the user appear in the steps above.</p>
  <table class="cmds"><thead><tr><th>Command</th><th class="r">Calls</th></tr></thead><tbody>
  ${(r.commands || []).map((c) => `<tr><td><code>${esc(c.cmd)}</code></td><td class="r">${c.count}</td></tr>`).join("")}
  </tbody></table>
  ${(r.consoleErrors || []).length ? `<h3>Console errors</h3><pre>${esc(r.consoleErrors.join("\n"))}</pre>` : ""}
  ${(r.log || []).length ? `<details><summary>Run log (${r.log.length} lines)</summary><pre>${esc(r.log.join("\n"))}</pre></details>` : ""}
</section>`;
}

export function writeReport(runs, file, notes = null) {
  const title = notes?.title || "FilePorter — end-to-end test report";
  const html = `<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>${esc(title)}</title>
<style>
:root{--bg:#0f1012;--card:#17181b;--line:#2a2c31;--ink:#e8e9eb;--mut:#9a9da4;--ok:#3fb950;--bad:#f85149;--mid:#d29922;--acc:#e5484d}
*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--ink);font:14px/1.5 -apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,sans-serif}
main{max-width:1180px;margin:0 auto;padding:32px 24px 80px}h1{font-size:28px;margin:0 0 4px}h2{font-size:22px;margin:48px 0 4px;display:flex;gap:12px;align-items:center}
h3{font-size:15px;margin:28px 0 8px;color:var(--ink)}.muted{color:var(--mut)}.small{font-size:12px}code{font:12px ui-monospace,Menlo,Consolas,monospace}
.b{display:inline-block;padding:1px 8px;border-radius:999px;font-size:12px;font-weight:600;border:1px solid}.b.pass{color:var(--ok);border-color:#3fb95066;background:#3fb95014}
.b.fail{color:var(--bad);border-color:#f8514966;background:#f8514914}.b.warn{color:var(--mid);border-color:#d2992266;background:#d2992214}.b.skip,.b.info{color:var(--mut);border-color:var(--line)}
.tiles{display:grid;grid-template-columns:repeat(auto-fill,minmax(150px,1fr));gap:10px;margin:16px 0}.tile{background:var(--card);border:1px solid var(--line);border-radius:10px;padding:12px 14px}
.tile b{display:block;font-size:22px}.tile span{color:var(--mut);font-size:12px}.tile.ok b{color:var(--ok)}.tile.bad b{color:var(--bad)}.tile.mid b{color:var(--mid)}
table{width:100%;border-collapse:collapse;background:var(--card);border:1px solid var(--line);border-radius:10px;overflow:hidden}th,td{padding:8px 10px;border-bottom:1px solid var(--line);text-align:left;vertical-align:top}
th{font-size:12px;color:var(--mut);font-weight:600;background:#1c1d21}tr:last-child td{border-bottom:0}.r{text-align:right;white-space:nowrap}tr.fail td{background:#f8514910}tr.warn td{background:#d2992209}
.steps td:first-child{width:34%}.th img{width:150px;border-radius:6px;border:1px solid var(--line);display:block}.cov{columns:2}.alert{border:1px solid #f8514966;background:#f8514914;padding:12px;border-radius:8px;margin:12px 0}
pre{background:var(--card);border:1px solid var(--line);border-radius:8px;padding:12px;overflow:auto;max-height:400px;font-size:12px}details{margin-top:16px}summary{cursor:pointer;color:var(--mut)}
nav.toc{display:flex;gap:10px;flex-wrap:wrap;margin:16px 0}nav.toc a{color:var(--ink);background:var(--card);border:1px solid var(--line);border-radius:999px;padding:4px 12px;text-decoration:none}
.sum li{margin:4px 0}#lb{position:fixed;inset:0;background:#000d;display:none;align-items:center;justify-content:center;z-index:9;cursor:zoom-out}#lb img{max-width:94vw;max-height:94vh;border-radius:8px}
</style></head><body><main>
<h1>${esc(title)}</h1>
<p class="muted">Generated ${esc(new Date().toISOString().replace("T", " ").slice(0, 16))} UTC · ${runs.map((r) => esc(r.result.label)).join(" + ")}</p>
<nav class="toc">${notes ? `<a href="#summary">Summary</a>` : ""}${runs.map((r, i) => `<a href="#run-${i}">${esc(r.result.label)}</a>`).join("")}</nav>
${notes ? `<section id="summary">${notes.summary?.length ? `<ul class="sum">${notes.summary.map((s) => `<li>${s}</li>`).join("")}</ul>` : ""}
${(notes.sections || []).map((s) => `<h3>${esc(s.title)}</h3><table><tbody>${s.rows.map(([k, v, st]) => `<tr><td style="width:34%">${esc(k)}</td><td>${v}</td><td style="width:90px">${st ? badge(st) : ""}</td></tr>`).join("")}</tbody></table>`).join("")}</section>` : ""}
${runs.map((r, i) => runSection(r.dir, r.result, i)).join("")}
</main><div id="lb"><img alt=""></div>
<script>
document.addEventListener("click",e=>{const a=e.target.closest(".th");const lb=document.getElementById("lb");if(a){e.preventDefault();lb.querySelector("img").src=a.dataset.full;lb.style.display="flex"}else if(e.target.closest("#lb"))lb.style.display="none"});
</script></body></html>`;
  fs.writeFileSync(file, html);
  return file;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const a = process.argv.slice(2);
  const ni = a.indexOf("--notes");
  const notes = ni >= 0 ? JSON.parse(fs.readFileSync(a.splice(ni, 2)[1], "utf8")) : null;
  const [outFile, ...dirs] = a;
  const runs = dirs.map((d) => ({ dir: d, result: JSON.parse(fs.readFileSync(path.join(d, "result.json"), "utf8")) }));
  console.log(writeReport(runs, outFile, notes));
}

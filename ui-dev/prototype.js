// FilePorter clickable prototype (Developer 2), extracted unchanged from
// FilePorter_Prototype.html. Real backend wiring lives in live.js, which
// runs after this file and overrides functions only when the app is
// running inside Tauri. Keep this file identical to the prototype so it
// can be refreshed by re-extracting.

/* ============================ RELEASE FLAGS ============================
   Future-release tabs (Insights) stay in the sidebar, dimmed, and open behind a
   "future work" overlay. Smaller future features (AI card on Overview, QR pairing
   button, resumable transfers, background monitoring) are hidden.
   Flip to true to unlock all of them. */
const SHOW_FUTURE = false;
const FUT = '<span class="chip future">Future</span>';
/* ============================ MOCK DATA ============================ */
const S = {
  plat:'mac', page:'overview', pathMode:'friendly',
  scan:{state:'idle', folder:null, pct:0, timer:null},
  files:[], filter:'all', q:'', sort:{k:'name',d:1},
  states:{},             // per-page forced state (from state switcher)
  dupSel:{},             // id -> checked to remove
  history:[],
  rules:[],
  devices:[],
  selDevice:null,
  send:{step:1, items:[], device:null, pct:0, timer:null, result:null},
  transfers:[],
  incoming:null,
  monitor:false
};
const ICON={doc:'📄',img:'🖼️',vid:'🎞️',aud:'🎵',zip:'🗜️',code:'💻',other:'📦',folder:'📁'};
const CATS=[
  {k:'doc',n:'Documents',ext:'pdf, docx, pptx, xlsx, txt',c:'#0f766e'},
  {k:'img',n:'Images',ext:'jpg, png, heic, svg',c:'#2563eb'},
  {k:'vid',n:'Videos',ext:'mp4, mov, mkv',c:'#9333ea'},
  {k:'aud',n:'Audio',ext:'mp3, wav, m4a',c:'#db2777'},
  {k:'zip',n:'Archives',ext:'zip, rar, 7z, dmg',c:'#ea580c'},
  {k:'code',n:'Code',ext:'js, py, json, sh',c:'#475569'},
  {k:'other',n:'Other',ext:'anything else',c:'#a3a3a3'}
];
function f(id,name,t,size,mod,dir,hash){return {id,name,t,size,mod,dir,hash}}
const SEED=[
 f(1,'Invoice_March_2026.pdf','doc',284e3,'2026-03-14',['Downloads'],'a1f3'),
 f(2,'Invoice_March_2026 (1).pdf','doc',284e3,'2026-03-14',['Downloads'],'a1f3'),
 f(3,'Q3 Board Deck.pptx','doc',8.4e6,'2026-09-30',['Downloads','Work'],'b77c'),
 f(4,'Q3 Board Deck - copy.pptx','doc',8.4e6,'2026-10-01',['Desktop'],'b77c'),
 f(5,'IMG_4412.HEIC','img',3.1e6,'2026-11-02',['Downloads','Phone import'],'c09e'),
 f(6,'IMG_4412 copy.HEIC','img',3.1e6,'2026-11-02',['Downloads'],'c09e'),
 f(7,'IMG_4413.HEIC','img',2.9e6,'2026-11-02',['Downloads','Phone import'],'c0aa'),
 f(8,'Screenshot 2026-12-01 at 10.22.png','img',640e3,'2026-12-01',['Desktop'],'d211'),
 f(9,'Screenshot 2026-12-03 at 18.04.png','img',712e3,'2026-12-03',['Desktop'],'d2f0'),
 f(10,'team-offsite.mp4','vid',412e6,'2026-08-21',['Downloads'],'e001'),
 f(11,'standup-recording.mov','vid',96e6,'2026-12-05',['Downloads'],'e002'),
 f(12,'podcast-ep12.mp3','aud',48e6,'2026-07-11',['Downloads'],'f310'),
 f(13,'project-assets.zip','zip',122e6,'2026-10-18',['Downloads'],'g001'),
 f(14,'project-assets (2).zip','zip',122e6,'2026-10-18',['Downloads'],'g001'),
 f(15,'FilePorterSetup-0.9.dmg','zip',88e6,'2026-12-02',['Downloads'],'g002'),
 f(16,'deploy.sh','code',4e3,'2026-11-28',['Downloads','scripts'],'h001'),
 f(17,'config.json','code',2e3,'2026-11-28',['Downloads','scripts'],'h002'),
 f(18,'Tax_Return_2025.pdf','doc',1.2e6,'2026-07-30',['Downloads'],'a900'),
 f(19,'meeting-notes.txt','doc',9e3,'2026-12-10',['Desktop'],'a901'),
 f(20,'unknown_file.bin','other',2.2e6,'2026-06-01',['Downloads'],'z001')
];
S.rules=[
 {id:1,name:'Invoices to Finance',on:true,cond:'Name contains "invoice"',act:'Move to Documents › Finance',match:f=>/invoice/i.test(f.name),dest:['Documents','Finance']},
 {id:2,name:'Screenshots to Pictures',on:true,cond:'Name starts with "Screenshot"',act:'Move to Pictures › Screenshots',match:f=>/^screenshot/i.test(f.name),dest:['Pictures','Screenshots']},
 {id:3,name:'Old installers',on:false,cond:'Extension is dmg / exe / msi',act:'Move to Downloads › Installers',match:f=>/\.(dmg|exe|msi)$/i.test(f.name),dest:['Downloads','Installers']}
];
S.history=[
 {id:'op-7f21',when:'Today, 11:42',kind:'Rule applied',title:'Screenshots to Pictures',n:6,status:'completed',undo:true,detail:'6 files moved from Desktop to Pictures › Screenshots.'},
 {id:'op-7e90',when:'Yesterday, 17:05',kind:'Duplicates',title:'Removed duplicate photos',n:14,status:'partial',undo:true,detail:'12 moved to Trash. 2 skipped: file in use by another app.'},
 {id:'op-7d11',when:'8 Dec, 09:30',kind:'Categorize',title:'Organized Downloads by type',n:212,status:'completed',undo:false,detail:'Undo window closed: 34 files have since been changed by other apps. Undo is only offered when every file is still where FilePorter left it.'},
 {id:'op-7c02',when:'6 Dec, 14:11',kind:'Rename',title:'Batch rename “IMG_” → “Trip_”',n:40,status:'undone',undo:false,detail:'Undone on 6 Dec, 14:15. All 40 names restored.'},
 {id:'op-7b55',when:'5 Dec, 10:00',kind:'Copy',title:'Copy Projects to external drive',n:0,status:'failed',undo:false,detail:'Failed: destination drive was disconnected (E_DEST_UNAVAILABLE). Nothing was changed.'}
];
S.devices=[
 {id:'d1',name:"Pavan's MacBook Pro",os:'macOS 15',ip:'192.168.1.24',state:'trusted',icon:'💻',last:'Seen now'},
 {id:'d2',name:'DESKTOP-OPS-02',os:'Windows 11',ip:'192.168.1.31',state:'trusted',icon:'🖥️',last:'Seen now'},
 {id:'d3',name:"Naman's ThinkPad",os:'Windows 11',ip:'192.168.1.40',state:'new',icon:'💻',last:'Discovered 1 min ago'},
 {id:'d4',name:'Studio iMac',os:'macOS 14',ip:'192.168.1.52',state:'new',icon:'🖥️',last:'Discovered just now'},
 {id:'d5',name:'Meeting-Room-PC',os:'Windows 10',ip:'—',state:'unavailable',icon:'🖥️',last:'Last seen 3 days ago'}
];
S.transfers=[
 {id:'tx-1a2',dir:'sent',what:'Q3 Board Deck.pptx',size:8.4e6,peer:"Pavan's MacBook Pro",when:'Today, 10:12',status:'completed',verified:true},
 {id:'tx-19f',dir:'received',what:'Design assets (folder, 48 files)',size:310e6,peer:'DESKTOP-OPS-02',when:'Yesterday, 16:40',status:'completed',verified:true},
 {id:'tx-18c',dir:'sent',what:'team-offsite.mp4',size:412e6,peer:'DESKTOP-OPS-02',when:'Yesterday, 12:03',status:'cancelled',verified:false},
 {id:'tx-17b',dir:'received',what:'logs.zip',size:22e6,peer:"Pavan's MacBook Pro",when:'9 Dec, 18:22',status:'failed',verified:false,err:'Integrity check failed – file was re-requested'}
];

/* ============================ HELPERS ============================ */
const $=s=>document.querySelector(s);
const esc=s=>String(s).replace(/[&<>"]/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;'}[c]));
function fmt(b){if(b<1e3)return b+' B';if(b<1e6)return (b/1e3).toFixed(0)+' KB';if(b<1e9)return (b/1e6).toFixed(1)+' MB';return (b/1e9).toFixed(2)+' GB'}
function pathOf(dir,name){
  const user='yashwant';const parts=[...dir,name].filter(Boolean);
  if(S.pathMode==='friendly') return parts.join(' › ');
  const sep=S.plat==='win'?'\\':'/';
  const root=S.plat==='win'?'C:\\Users\\'+user:'/Users/'+user;
  const full=root+sep+parts.join(sep);
  if(S.pathMode==='full') return full;
  return '…'+sep+parts.slice(name?-2:-1).join(sep);
}
function announce(t){$('#live').textContent=t}
function toast(msg,action,fn,ms=5000){
  const el=document.createElement('div');el.className='toast';el.innerHTML='<span style="flex:1">'+msg+'</span>';
  if(action){const b=document.createElement('button');b.textContent=action;b.onclick=()=>{fn();el.remove()};el.appendChild(b)}
  $('#toasts').appendChild(el);announce(msg.replace(/<[^>]+>/g,''));setTimeout(()=>el.remove(),ms);
}
function modal(html,wide){const m=$('#modal');m.className='modal'+(wide?' wide':'');m.innerHTML=html;$('#scrim').classList.add('on');const fb=m.querySelector('[data-focus]')||m.querySelector('button');fb&&fb.focus()}
function closeModal(){$('#scrim').classList.remove('on')}
document.addEventListener('keydown',e=>{if(e.key==='Escape'&&$('#scrim').classList.contains('on'))closeModal()});
function forced(p){return S.states[p]||null}
function stateSwitch(p,list){
  const cur=forced(p)||'live';
  return '<div class="statesw"><span>Preview state:</span>'+[['live','Live flow'],...list].map(([k,l])=>`<button class="${cur===k?'on':''}" onclick="setState('${p}','${k}')">${l}</button>`).join('')+'</div>';
}
function setState(p,k){S.states[p]=k==='live'?null:k;render()}
function go(p){S.page=p;render();$('#content').scrollTop=0;$('#content').focus({preventScroll:true})}

/* ============================ NAV ============================ */
const NAV=[
 {g:'Start',items:[['overview','🧭','Overview']]},
 {g:'Organize',items:[['scan','🔍','Scan & Organize'],['categories','🗂️','Categories'],['duplicates','👯','Duplicates'],['rules','⚙️','Folder Rules'],['history','🕘','History & Undo']]},
 {g:'Share',items:[['devices','📡','Nearby Devices'],['send','📤','Send Files'],['transfers','🔁','Transfers & Inbox']]},
 {g:'Insights',future:true,items:[['storage','📊','Storage Analytics'],['ai','✨','AI Suggestions'],['search','🔎','Document Search'],['qr','▦','QR Pairing']]},
 {g:'App',items:[['settings','🛠️','Settings']]}
];
function counts(k){
  if(k==='duplicates'){const g=dupGroups();return g.length?g.length:''}
  if(k==='scan'&&S.files.length)return S.files.length;
  if(k==='transfers'&&S.incoming)return '<b>1</b>';
  if(k==='devices')return S.devices.filter(d=>d.state==='new').length||'';
  return '';
}
function renderNav(){
  $('#side').innerHTML='<div class="brand"><div class="logo">⇄</div>FilePorter</div>'+NAV.map(s=>
   `<div class="grp"><span>${s.g}</span>${s.future?'<span class="chip future" style="font-size:9.5px">Future</span>':''}</div>`+
   s.items.map(([k,ic,l])=>{const c=counts(k);return `<button class="nav ${S.page===k?'on':''} ${s.future&&!SHOW_FUTURE?'fut':''}" ${s.future&&!SHOW_FUTURE?'title="Future release"':''} onclick="go('${k}')" ${S.page===k?'aria-current="page"':''}><span class="ic">${ic}</span>${l}${c!==''?`<span class="cnt ${k==='transfers'?'alert':''}">${c}</span>`:''}</button>`}).join('')
  ).join('');
}
function renderChrome(){
  $('#chrome').innerHTML = S.plat==='mac'
   ? '<div class="lights"><i></i><i></i><i></i></div><div class="title">FilePorter</div><div style="width:80px"></div>'
   : '<div style="width:110px;font-size:12px;color:var(--ink2)">⇄ FilePorter</div><div class="title"></div><div class="winctl"><span>—</span><span>☐</span><span>✕</span></div>';
}

/* ============================ PAGE DEFINITIONS ============================ */
const P={};

/* ---------- OVERVIEW ---------- */
P.overview={title:'Overview',sub:'Organize files safely and share them with nearby computers. Every change is previewed first and can be undone.',
 spec:{purpose:'Home dashboard. Shows the three headline counts and the most recent operations.',
  avail:['Files scanned, with a shortcut to scan or browse','Duplicate groups found in the last scan','Trusted devices currently nearby','Recent activity from the operation history','Future: AI suggestions for storage clean-up and duplicates (hidden)'],
  flow:null,cmds:['history_list(limit: 3)','devices_list(state: trusted)'],states:['First run (no folder scanned)','Returning user']},
 render(){
  return `
  <div class="grid g3">
   <div class="card"><div class="muted small">Files scanned</div><div class="stat">${S.files.length||'—'}</div><button class="btn sm pri" style="margin-top:8px" onclick="go('scan')">${S.files.length?'Browse files':'Scan a folder'}</button></div>
   <div class="card"><div class="muted small">Duplicate groups</div><div class="stat">${S.files.length?dupGroups().length:'—'}</div><button class="btn sm" style="margin-top:8px" onclick="go('duplicates')">Review duplicates</button></div>
   <div class="card"><div class="muted small">Trusted devices nearby</div><div class="stat">${S.devices.filter(d=>d.state==='trusted').length}</div><button class="btn sm" style="margin-top:8px" onclick="go('send')">Send files</button></div>
  </div>
  ${SHOW_FUTURE?`<h2 class="sect">Suggestions ${FUT}</h2>
  <div class="grid g2 futwrap">
   <div class="card"><b>Free up 137 MB</b><p class="small muted">4 groups of duplicates and 2 old installers can be cleared. You'll see a preview first.</p><button class="btn sm" onclick="go('duplicates')">Review</button></div>
   <div class="card"><b>Create “Finance › 2026”</b><p class="small muted">3 invoices and a tax return look related.</p><button class="btn sm" onclick="go('ai')">See suggestion</button></div>
  </div>`:''}
  <h2 class="sect">Recent activity</h2>
  <div class="card" style="padding:0">${S.history.slice(0,4).map(h=>`<div style="display:flex;gap:10px;padding:11px 14px;border-bottom:1px solid var(--line)"><span>${statusChip(h.status)}</span><span style="flex:1">${esc(h.title)} <span class="muted small">· ${h.kind}</span></span><span class="muted small">${h.when}</span></div>`).join('')}
   <div style="padding:10px 14px"><button class="btn sm ghost" onclick="go('history')">See full history →</button></div></div>`;
 }
};

/* ---------- SCAN ---------- */
P.scan={title:'Scan & Organize',sub:'Choose a folder to scan. FilePorter reads metadata only and never changes files during a scan.',
 spec:{purpose:'Entry point for organisation. The user grants access to one folder, the backend scans it and streams progress, then the file browser shows results.',
  avail:['Folder picker (native dialog)','OS permission prompt (macOS Files & Folders / Windows controlled folder access)','Live scan progress with cancel','File table: name, type, size, modified, location','Search box, type filter, column sort','Empty, error and cancelled states'],
  flow:['Folder selection','Permission','Scanning / progress','Results','Empty / error / cancelled'],
  cmds:['files_scan(folder) → operationId','event scan://progress {operationId, scanned, total}','event scan://completed','files_cancel(operationId)','E_PERMISSION_DENIED, E_PATH_NOT_FOUND'],
  states:['Idle','Permission needed','Scanning','Results','Empty folder','Error','Cancelled']},
 head(){return stateSwitch('scan',[['empty','Empty'],['error','Error'],['cancelled','Cancelled']])},
 render(){
  const st=forced('scan')||S.scan.state;
  if(st==='empty')return emptyBox('📂','This folder is empty','No files were found in Downloads › Archive. Choose another folder or check that hidden files are not what you need.','<button class="btn pri" onclick="pickFolder()">Choose another folder</button>');
  if(st==='error')return `<div class="banner err">⚠️ <div><b>FilePorter can’t read “Downloads”.</b><br>${S.plat==='mac'?'macOS has not given FilePorter access to this folder. Open System Settings › Privacy & Security › Files and Folders and turn on Downloads for FilePorter.':'Windows Controlled Folder Access blocked FilePorter. Allow FilePorter in Windows Security › Ransomware protection, then try again.'}<div class="row" style="margin-top:8px"><button class="btn sm">${S.plat==='mac'?'Open System Settings':'Open Windows Security'}</button><button class="btn sm" onclick="setState('scan','live');startScan()">Try again</button></div><div class="small" style="margin-top:6px;opacity:.8">Error code E_PERMISSION_DENIED · retryable</div></div></div>`+emptyBox('🔒','No access yet','','');
  if(st==='cancelled')return `<div class="banner warn">⏹ <div><b>Scan cancelled.</b> 1,204 of 3,880 files were scanned before you stopped. Partial results are not shown so nothing looks complete when it isn’t.<div class="row" style="margin-top:8px"><button class="btn sm pri" onclick="setState('scan','live');startScan()">Scan again</button><button class="btn sm" onclick="setState('scan','live');pickFolder()">Choose different folder</button></div></div></div>`;
  if(st==='idle')return emptyBox('🔍','Scan a folder to get started','FilePorter only looks inside folders you choose. You can add more folders later.','<button class="btn pri" data-focus onclick="pickFolder()">Choose folder…</button><div class="small muted" style="margin-top:10px">Shortcut <span class="kbd">'+(S.plat==='mac'?'⌘':'Ctrl')+'</span> + <span class="kbd">O</span></div>');
  if(st==='scanning'){const n=Math.round(S.scan.pct*38.8);return `<div class="card" style="max-width:620px;margin:30px auto"><div class="row"><span class="spin"></span><b>Scanning ${esc(S.scan.folder)}…</b><span class="sp" style="flex:1"></span><span class="muted small">${n.toLocaleString()} of 3,880 files</span></div><div class="bar" style="margin:12px 0" role="progressbar" aria-valuenow="${Math.round(S.scan.pct)}" aria-valuemin="0" aria-valuemax="100"><i style="width:${S.scan.pct}%"></i></div><div class="row"><span class="muted small path">${esc(pathOf(['Downloads','Phone import'],'IMG_44'+(10+Math.floor(S.scan.pct/5))+'.HEIC'))}</span><span style="flex:1"></span><button class="btn sm" onclick="cancelScan()">Cancel scan</button></div><p class="small muted">Reading names, sizes, dates and checksums. Files are not opened for editing.</p></div>`}
  // results
  let list=S.files.filter(x=>(S.filter==='all'||x.t===S.filter)&&x.name.toLowerCase().includes(S.q.toLowerCase()));
  const {k,d}=S.sort;list.sort((a,b)=>(a[k]>b[k]?1:a[k]<b[k]?-1:0)*d);
  const ar=key=>S.sort.k===key?(S.sort.d>0?' ▲':' ▼'):'';
  return `<div class="banner ok">✅ <div>Scan of <b>${esc(S.scan.folder)}</b> complete · ${S.files.length} files · ${fmt(S.files.reduce((a,b)=>a+b.size,0))} · ${dupGroups().length} duplicate groups found <button class="btn sm ghost" onclick="go('duplicates')">Review →</button></div></div>
  <div class="row" style="margin-bottom:12px">
   <input type="search" placeholder="Search by name…" value="${esc(S.q)}" oninput="S.q=this.value;renderContent()" style="width:260px" aria-label="Search files">
   <select onchange="S.filter=this.value;renderContent()" aria-label="Filter by type"><option value="all">All types</option>${CATS.map(c=>`<option value="${c.k}" ${S.filter===c.k?'selected':''}>${c.n}</option>`).join('')}</select>
   <span style="flex:1"></span><span class="muted small">${list.length} shown</span>
   <button class="btn sm" onclick="pickFolder()">Scan another folder</button>
  </div>
  <div class="card" style="padding:0;overflow:auto"><table><thead><tr>
   <th class="sort" onclick="sortBy('name')">Name${ar('name')}</th><th class="sort" onclick="sortBy('t')">Type${ar('t')}</th><th class="sort" onclick="sortBy('size')">Size${ar('size')}</th><th class="sort" onclick="sortBy('mod')">Modified${ar('mod')}</th><th>Location</th></tr></thead><tbody>
   ${list.map(x=>`<tr><td>${ICON[x.t]} ${esc(x.name)}</td><td><span class="chip mute">${CATS.find(c=>c.k===x.t).n}</span></td><td>${fmt(x.size)}</td><td>${x.mod}</td><td class="path">${esc(pathOf(x.dir,''))}</td></tr>`).join('')||'<tr><td colspan="5" class="empty">No files match “'+esc(S.q)+'”.</td></tr>'}
  </tbody></table></div>`;
 }
};
function sortBy(k){S.sort={k,d:S.sort.k===k?-S.sort.d:1};renderContent()}
function emptyBox(ic,h,p,act){return `<div class="empty"><div class="big">${ic}</div><h3>${h}</h3><p>${p}</p>${act}</div>`}
function pickFolder(){
  const folders=['Downloads','Desktop','Documents','Pictures'];
  modal(`<div class="mh"><h2>${S.plat==='mac'?'Choose a folder':'Select Folder'}</h2></div><div class="mb"><p class="small">This stands in for the native ${S.plat==='mac'?'macOS Finder':'Windows Explorer'} dialog.</p>${folders.map((x,i)=>`<div class="optc ${i===0?'sel':''}" onclick="document.querySelectorAll('.optc').forEach(e=>e.classList.remove('sel'));this.classList.add('sel');window._pf='${x}'">📁 <div><b>${x}</b><div class="path">${esc(pathOf([x],''))}</div></div></div>`).join('')}</div><div class="mf"><button class="btn" onclick="closeModal()">Cancel</button><button class="btn pri" data-focus onclick="closeModal();permPrompt(window._pf||'Downloads')">Choose</button></div>`);
  window._pf='Downloads';
}
function permPrompt(folder){
  modal(`<div class="mh"><div style="font-size:28px">🔐</div><div><h2>Allow FilePorter to access “${folder}”?</h2></div></div><div class="mb">${S.plat==='mac'?'macOS will ask you to confirm. FilePorter can then read file names, sizes and dates in this folder. It cannot change anything until you approve an action.':'FilePorter will read file names, sizes and dates in this folder. If Windows Controlled Folder Access is on, you may need to allow FilePorter.'}</div><div class="mf"><button class="btn" onclick="closeModal();S.states.scan='error';render()">Don’t Allow</button><button class="btn pri" data-focus onclick="closeModal();S.scan.folder='${folder}';startScan()">Allow</button></div>`);
}
function startScan(){
  S.scan.folder=S.scan.folder||'Downloads';S.scan.state='scanning';S.scan.pct=0;S.states.scan=null;render();
  clearInterval(S.scan.timer);
  S.scan.timer=setInterval(()=>{S.scan.pct=Math.min(100,S.scan.pct+4+Math.random()*7);
    if(S.scan.pct>=100){clearInterval(S.scan.timer);S.scan.state='results';S.files=SEED.map(x=>({...x}));announce('Scan complete. '+S.files.length+' files.');render()}
    else if(S.page==='scan')renderContent()},180);
}
function cancelScan(){clearInterval(S.scan.timer);S.scan.state='idle';S.states.scan='cancelled';render()}

/* ---------- CATEGORIES ---------- */
P.categories={title:'Categories',sub:'Files grouped automatically by type. Organize a whole folder by category with one reviewed step.',
 spec:{purpose:'Smart categorization by file type. Shows counts and sizes per category and lets the user move files into category folders after a preview.',
  avail:['Category cards with file count and total size','Click a card to list its files','“Organize by category” → preview of every move → confirm → progress → done with Undo','Collision handling if a destination file already exists'],
  flow:['Pick category view','Preview moves','Confirm','Apply / progress','Done + Undo (History)'],
  cmds:['categorize_preview(folder) → PlannedOperation[]','operation_apply(planId) → operationId','event op://progress','operation_undo(operationId)'],
  states:['No scan yet','Categories','Preview','Applying','Completed','Partial success']},
 render(){
  if(!S.files.length)return needScan();
  const sel=S._cat;
  return `<div class="row" style="margin-bottom:14px"><span class="muted small">Based on the last scan of <b>${esc(S.scan.folder)}</b></span><span style="flex:1"></span><button class="btn pri" onclick="catPreview()">Organize by category…</button></div>
  <div class="grid g4">${CATS.map(c=>{const fs=S.files.filter(x=>x.t===c.k);return `<div class="card catc ${sel===c.k?'sel':''}" tabindex="0" onclick="S._cat='${c.k}';renderContent()"><div class="row"><span style="font-size:22px">${ICON[c.k]}</span><b>${c.n}</b></div><div class="n" style="margin-top:6px">${fs.length}</div><div class="muted small">${fmt(fs.reduce((a,b)=>a+b.size,0))} · ${c.ext}</div></div>`}).join('')}</div>
  ${sel?`<h3 style="margin:22px 0 8px">${CATS.find(c=>c.k===sel).n}</h3><div class="card" style="padding:0"><table><thead><tr><th>Name</th><th>Size</th><th>Current location</th><th>Would move to</th></tr></thead><tbody>${S.files.filter(x=>x.t===sel).map(x=>`<tr><td>${ICON[x.t]} ${esc(x.name)}</td><td>${fmt(x.size)}</td><td class="path">${esc(pathOf(x.dir,''))}</td><td class="path">${esc(pathOf([S.scan.folder,CATS.find(c=>c.k===sel).n],''))}</td></tr>`).join('')}</tbody></table></div>`:'<p class="muted small" style="margin-top:16px">Select a category to see its files.</p>'}`;
 }
};
function needScan(){return emptyBox('🔍','Scan a folder first','This screen uses results from the last scan.','<button class="btn pri" onclick="go(\'scan\')">Go to Scan & Organize</button>')}
function catPreview(){
  const moves=S.files.filter(x=>x.dir.length===1||x.dir[0]!==S.scan.folder||true).slice(0,20);
  const conflict=moves.find(x=>x.name.startsWith('project-assets (2)'));
  modal(`<div class="mh"><div style="font-size:24px">👀</div><div><h2>Preview: organize ${esc(S.scan.folder)} by category</h2><p class="small muted" style="margin:4px 0 0">${moves.length} files will move into ${CATS.length} folders. Nothing is changed until you confirm.</p></div></div>
  <div class="mb"><div class="banner warn">⚠️ <div>1 name conflict: <b>project-assets (2).zip</b> already exists in Archives. Choose what to do below. Default is <b>Keep both</b>.</div></div>
  <div style="max-height:260px;overflow:auto;border:1px solid var(--line);border-radius:8px"><table><thead><tr><th>File</th><th>From</th><th>To</th></tr></thead><tbody>${moves.map(x=>`<tr><td>${ICON[x.t]} ${esc(x.name)} ${x===conflict?'<span class="chip warn">conflict</span>':''}</td><td class="path">${esc(pathOf(x.dir,''))}</td><td class="path">${esc(pathOf([S.scan.folder,CATS.find(c=>c.k===x.t).n],''))}</td></tr>`).join('')}</tbody></table></div>
  <div class="row" style="margin-top:12px"><span class="small"><b>If a name already exists:</b></span><select id="colPol"><option>Keep both (add “ (2)”)</option><option>Skip that file</option><option>Replace existing</option></select></div></div>
  <div class="mf"><button class="btn" onclick="closeModal()">Cancel</button><button class="btn pri" data-focus onclick="applyOp('Categorize','Organized '+S.scan.folder+' by type',${moves.length})">Move ${moves.length} files</button></div>`,true);
}
function applyOp(kind,title,n,after,partial){
  const pol=$('#colPol');if(pol&&pol.value.startsWith('Replace')&&!window._repOk){return confirmReplace(()=>applyOp(kind,title,n,after,partial))}
  window._repOk=false;
  let p=0;
  modal(`<div class="mh"><span class="spin"></span><h2>${esc(title)}…</h2></div><div class="mb"><div class="bar" role="progressbar"><i id="opbar" style="width:0"></i></div><p class="small" id="optext">Starting…</p></div><div class="mf"><button class="btn" id="opcancel">Cancel</button></div>`);
  const id='op-'+Math.random().toString(16).slice(2,6);
  let cancelled=false;
  $('#opcancel').onclick=()=>{cancelled=true};
  const t=setInterval(()=>{
    p+=12;const done=Math.min(n,Math.round(n*p/100));
    if($('#opbar')){$('#opbar').style.width=Math.min(p,100)+'%';$('#optext').textContent=done+' of '+n+' files';}
    if(cancelled||p>=100){clearInterval(t);closeModal();
      const status=cancelled?'cancelled':partial?'partial':'completed';
      const entry={id,when:'Just now',kind,title,n:cancelled?done:n,status,undo:!cancelled||done>0,detail:cancelled?`Cancelled after ${done} of ${n}. Files already moved can be undone.`:partial?partial:`${n} files changed.`};
      S.history.unshift(entry);after&&after(status);render();
      if(cancelled) toast(`Cancelled. ${done} of ${n} files were already changed.`,'Undo those',()=>undoOp(id),8000);
      else toast(partial?`⚠️ Done with issues: ${partial}`:`✅ ${title} – ${n} files.`,'Undo',()=>undoOp(id),8000);
    }},220);
}
function confirmReplace(cb){
  modal(`<div class="mh"><div style="font-size:26px">⚠️</div><div><h2>Replace existing files?</h2></div></div><div class="mb">Replacing overwrites the file that is already there. The replaced version is moved to ${S.plat==='mac'?'the Trash':'the Recycle Bin'} so it can be recovered, but FilePorter’s Undo cannot bring it back automatically.<label class="row" style="margin-top:12px"><input type="checkbox" id="repck" onchange="$('#repgo').disabled=!this.checked"> I understand the existing file will be replaced</label></div><div class="mf"><button class="btn" onclick="closeModal()">Back</button><button class="btn dan" id="repgo" disabled onclick="window._repOk=true;(${cb.toString()})()">Replace</button></div>`);
}
function undoOp(id){
  const h=S.history.find(x=>x.id===id);if(!h)return;
  modal(`<div class="mh"><div style="font-size:24px">↩️</div><h2>Undo “${esc(h.title)}”?</h2></div><div class="mb">${h.n} files will be put back where they were. If any file has been changed since, it will be skipped and listed.</div><div class="mf"><button class="btn" onclick="closeModal()">Cancel</button><button class="btn pri" data-focus onclick="closeModal();doUndo('${id}')">Undo</button></div>`);
}
function doUndo(id){const h=S.history.find(x=>x.id===id);h.status='undone';h.undo=false;h.detail='Undone just now. All files restored.';if(h.kind==='Duplicates'&&S._removed){S.files.push(...S._removed);S._removed=null}render();toast('↩️ Undone. Files restored.')}

/* ---------- DUPLICATES ---------- */
function dupGroups(){const m={};S.files.forEach(x=>{(m[x.hash]=m[x.hash]||[]).push(x)});return Object.values(m).filter(g=>g.length>1)}
P.duplicates={title:'Duplicates',sub:'Exact duplicates are files with identical content (same checksum), even if their names differ.',
 spec:{purpose:'Review exact duplicate groups and safely remove extra copies. One copy in each group is always kept.',
  avail:['Duplicate groups with checksum, size and recoverable space','Per-file checkbox; the oldest/“original” copy is pre-kept','Bulk: select all suggested copies','Action: move to Trash/Recycle Bin or move to a review folder','Confirm dialog → progress → completion toast with Undo','Partial success (file in use) state'],
  flow:['Duplicate groups','Select items','Confirm action','Operation progress','Completion / undo'],
  cmds:['duplicates_find(scanId) → DuplicateGroup[]','operation_preview / operation_apply','event op://progress','operation_undo','E_FILE_IN_USE (partial)'],
  states:['No duplicates','Groups','Confirming','Running','Completed','Partial success']},
 head(){return stateSwitch('duplicates',[['none','No duplicates'],['partial','Partial success']])},
 render(){
  if(!S.files.length)return needScan();
  if(forced('duplicates')==='none')return emptyBox('🎉','No duplicates found','Every file in Downloads is unique.','');
  const gs=dupGroups();
  if(!gs.length)return emptyBox('🎉','No duplicates left','You removed every exact duplicate. Check History to undo.','<button class="btn" onclick="go(\'history\')">Open History</button>');
  gs.forEach(g=>g.forEach((x,i)=>{if(S.dupSel[x.id]===undefined)S.dupSel[x.id]=i>0}));
  const selN=gs.flat().filter(x=>S.dupSel[x.id]);const save=selN.reduce((a,b)=>a+b.size,0);
  return `${forced('duplicates')==='partial'?'<div class="banner warn">⚠️ <div><b>12 of 14 duplicates moved to Trash.</b> 2 were skipped because another app is using them (E_FILE_IN_USE). Close Photos and <button class="btn sm">Retry 2 files</button> <button class="btn sm ghost" onclick="go(\'history\')">See details</button></div></div>':''}
  <div class="card row" style="margin-bottom:14px;position:sticky;top:-20px;z-index:2"><b>${gs.length} groups</b><span class="muted">· ${selN.length} copies selected · frees ${fmt(save)}</span><span style="flex:1"></span>
   <button class="btn sm" onclick="gs_all(true)">Select suggested</button><button class="btn sm" onclick="gs_all(false)">Clear</button>
   <button class="btn" ${selN.length?'':'disabled'} onclick="dupConfirm('folder')">Move to review folder…</button>
   <button class="btn pri" ${selN.length?'':'disabled'} onclick="dupConfirm('trash')">Move ${selN.length} to ${S.plat==='mac'?'Trash':'Recycle Bin'}…</button></div>
  ${gs.map(g=>{const kept=g.filter(x=>!S.dupSel[x.id]).length;return `<div class="dupg"><div class="hd">${ICON[g[0].t]} <b>${esc(g[0].name)}</b><span class="muted small">${g.length} copies · ${fmt(g[0].size)} each · checksum ${g[0].hash}…</span><span style="flex:1"></span>${kept===0?'<span class="chip err">At least one copy must be kept</span>':`<span class="chip ok">Keeping ${kept}</span>`}</div>
   ${g.map((x,i)=>`<label><input type="checkbox" ${S.dupSel[x.id]?'checked':''} onchange="S.dupSel[${x.id}]=this.checked;renderContent()"> <span style="flex:1">${esc(x.name)} ${i===0?'<span class="chip info">oldest – suggested keep</span>':''}</span><span class="path">${esc(pathOf(x.dir,''))}</span><span class="muted small" style="width:90px;text-align:right">${x.mod}</span></label>`).join('')}</div>`}).join('')}`;
 }
};
function gs_all(v){dupGroups().forEach(g=>g.forEach((x,i)=>S.dupSel[x.id]=v?i>0:false));renderContent()}
function dupConfirm(mode){
  const gs=dupGroups();
  if(gs.some(g=>g.every(x=>S.dupSel[x.id]))){modal(`<div class="mh"><div style="font-size:24px">✋</div><h2>Keep at least one copy</h2></div><div class="mb">In at least one group every copy is selected. FilePorter won’t remove the last copy of a file. Unselect one copy in each red group.</div><div class="mf"><button class="btn pri" onclick="closeModal()">OK</button></div>`);return}
  const sel=gs.flat().filter(x=>S.dupSel[x.id]);
  const bin=S.plat==='mac'?'Trash':'Recycle Bin';
  modal(`<div class="mh"><div style="font-size:24px">🗑️</div><div><h2>${mode==='trash'?'Move '+sel.length+' duplicates to the '+bin+'?':'Move '+sel.length+' duplicates to a review folder?'}</h2></div></div>
  <div class="mb">${mode==='trash'?`They will go to the ${bin}, not be permanently deleted. You can Undo from History while the files are still there.`:`They will be moved to <span class="path">${esc(pathOf([S.scan.folder,'FilePorter Duplicates'],''))}</span> so you can check them before deleting.`}
  <ul class="small">${sel.slice(0,6).map(x=>`<li>${esc(x.name)}</li>`).join('')}${sel.length>6?`<li>…and ${sel.length-6} more</li>`:''}</ul>Space freed: <b>${fmt(sel.reduce((a,b)=>a+b.size,0))}</b></div>
  <div class="mf"><button class="btn" onclick="closeModal()">Cancel</button><button class="btn pri" data-focus onclick="runDup('${mode}')">${mode==='trash'?'Move to '+bin:'Move to folder'}</button></div>`);
}
function runDup(mode){
  const sel=dupGroups().flat().filter(x=>S.dupSel[x.id]);
  applyOp('Duplicates',(mode==='trash'?'Removed ':'Moved ')+sel.length+' duplicate files',sel.length,(st)=>{if(st!=='cancelled'){S._removed=sel;S.files=S.files.filter(x=>!sel.includes(x));sel.forEach(x=>delete S.dupSel[x.id])}});
}

/* ---------- RULES ---------- */
P.rules={title:'Folder Rules',sub:'Rules describe where files should go. Every rule is previewed before it changes anything.',
 spec:{purpose:'User-defined folder rules. Background monitoring that runs rules automatically is a future release and hidden.',
  avail:['Rule list with on/off toggle, condition and action','Create / edit rule: name, condition (name contains, extension, older than, size), action (move, copy, rename)','“Preview & apply” lists every affected file before anything changes','Apply → progress → History entry with Undo','Future: run automatically when files arrive (hidden)'],
  flow:['Rule list','Create / edit','Preview affected files','Confirm','Apply','History / undo'],
  cmds:['rules_list / rules_save / rules_delete','rules_preview(ruleId, folder) → PlannedOperation[]','operation_apply(planId)','event op://progress'],
  states:['No rules','Rule list','Editor (with validation)','Preview: 0 matches / N matches','Applying','Done']},
 head(){return stateSwitch('rules',[['none','No rules yet']])},
 render(){
  if(forced('rules')==='none')return emptyBox('⚙️','No rules yet','Rules let you say things like “move invoices into Finance”. You’ll always see a preview first.','<button class="btn pri" onclick="ruleEdit()">Create your first rule</button>');
  return `<div class="row" style="margin-bottom:14px"><button class="btn pri" onclick="ruleEdit()">＋ New rule</button><span style="flex:1"></span>
   ${SHOW_FUTURE?`<span class="small muted">Run rules automatically when new files arrive</span><button class="toggle" disabled></button>${FUT}`:''}</div>
  <div class="card" style="padding:0"><table><thead><tr><th style="width:60px">On</th><th>Rule</th><th>When</th><th>Then</th><th style="width:250px"></th></tr></thead><tbody>
  ${S.rules.map(r=>`<tr><td><button class="toggle ${r.on?'on':''}" aria-pressed="${r.on}" aria-label="Enable ${esc(r.name)}" onclick="S.rules.find(x=>x.id===${r.id}).on=!${r.on};renderContent()"></button></td><td><b>${esc(r.name)}</b></td><td class="small">${esc(r.cond)}</td><td class="small">${esc(r.act)}</td>
  <td><div class="row" style="justify-content:flex-end"><button class="btn sm" onclick="ruleEdit(${r.id})">Edit</button><button class="btn sm pri" ${r.on?'':'disabled'} onclick="rulePreview(${r.id})">Preview & apply</button></div></td></tr>`).join('')}
  </tbody></table></div>
  <p class="small muted" style="margin-top:12px">Rules run in list order. A file matched by one rule is not touched by later rules in the same run.</p>`;
 }
};
function ruleEdit(id){
  const r=S.rules.find(x=>x.id===id)||{name:'',cond:'',act:''};
  modal(`<div class="mh"><h2>${id?'Edit rule':'New rule'}</h2></div><div class="mb">
   <div class="fld"><label>Rule name</label><input type="text" id="rn" value="${esc(r.name)}" placeholder="e.g. Receipts to Finance" data-focus></div>
   <div class="fld"><label>When a file…</label><div class="row"><select id="rc"><option>name contains</option><option>extension is</option><option>is older than (days)</option><option>is larger than (MB)</option></select><input type="text" id="rv" placeholder="invoice" value="${id===1?'invoice':id===2?'Screenshot':id===3?'dmg, exe, msi':''}"></div></div>
   <div class="fld"><label>Then…</label><div class="row"><select id="ra"><option>Move to</option><option>Copy to</option><option>Rename using pattern</option></select><input type="text" id="rd" value="${id?esc(r.act.replace(/^Move to /,'')):''}" placeholder="Documents › Finance"><button class="btn sm">Browse…</button></div></div>
   <div class="fld"><label>Apply to folder</label><select><option>${esc(S.scan.folder||'Downloads')}</option><option>Desktop</option></select></div>
   <p id="rerr" class="small" style="color:var(--err);display:none">Give the rule a name and a condition value.</p></div>
   <div class="mf">${id?'<button class="btn" style="margin-right:auto;color:var(--err)" onclick="S.rules=S.rules.filter(x=>x.id!=='+id+');closeModal();render();toast(\'Rule deleted\')">Delete rule</button>':''}<button class="btn" onclick="closeModal()">Cancel</button><button class="btn pri" onclick="saveRule(${id||0})">Save rule</button></div>`);
}
function saveRule(id){
  const n=$('#rn').value.trim(),v=$('#rv').value.trim(),c=$('#rc').value,a=$('#ra').value,d=$('#rd').value.trim()||'Sorted';
  if(!n||!v){$('#rerr').style.display='block';return}
  const re=new RegExp(v.split(/,\s*/).map(s=>s.replace(/[.*+?^${}()|[\]\\]/g,'\\$&')).join('|'),'i');
  const rule={id:id||Date.now(),name:n,on:true,cond:c[0].toUpperCase()+c.slice(1)+' "'+v+'"',act:a+' '+d,match:x=>re.test(x.name),dest:d.split(/\s*[›\/\\]\s*/)};
  if(id)S.rules[S.rules.findIndex(x=>x.id===id)]=rule;else S.rules.push(rule);
  closeModal();render();toast('Rule saved. Use “Preview & apply” to run it.');
}
function rulePreview(id){
  const r=S.rules.find(x=>x.id===id);
  const files=(S.files.length?S.files:SEED).filter(r.match);
  if(!files.length){modal(`<div class="mh"><h2>No files match “${esc(r.name)}”</h2></div><div class="mb">Nothing would change. Check the condition or scan a different folder.</div><div class="mf"><button class="btn pri" onclick="closeModal()">OK</button></div>`);return}
  modal(`<div class="mh"><div style="font-size:24px">👀</div><div><h2>Preview: ${esc(r.name)}</h2><p class="small muted" style="margin:4px 0 0">${files.length} files match · ${esc(r.cond)} → ${esc(r.act)}</p></div></div>
  <div class="mb"><div style="max-height:260px;overflow:auto;border:1px solid var(--line);border-radius:8px"><table><thead><tr><th><input type="checkbox" checked aria-label="all"></th><th>File</th><th>From</th><th>To</th></tr></thead><tbody>${files.map(x=>`<tr><td><input type="checkbox" checked></td><td>${ICON[x.t]} ${esc(x.name)}</td><td class="path">${esc(pathOf(x.dir,''))}</td><td class="path">${esc(pathOf(r.dest,''))}</td></tr>`).join('')}</tbody></table></div>
  <div class="row" style="margin-top:12px"><span class="small"><b>If a name already exists:</b></span><select id="colPol"><option>Keep both (add “ (2)”)</option><option>Skip that file</option><option>Replace existing</option></select></div></div>
  <div class="mf"><button class="btn" onclick="closeModal()">Cancel</button><button class="btn pri" data-focus onclick="applyOp('Rule applied','${esc(r.name).replace(/'/g,"\\'")}',${files.length})">Apply to ${files.length} files</button></div>`,true);
}

/* ---------- HISTORY ---------- */
function statusChip(s){return {completed:'<span class="chip ok">Completed</span>',partial:'<span class="chip warn">Partial</span>',undone:'<span class="chip mute">Undone</span>',failed:'<span class="chip err">Failed</span>',cancelled:'<span class="chip warn">Cancelled</span>'}[s]}
P.history={title:'History & Undo',sub:'Every change FilePorter makes is recorded here. Undo puts files back where they were.',
 spec:{purpose:'Operation journal (backed by Developer 1’s operation log). The single place to review and reverse changes.',
  avail:['List of operations: when, type, title, file count, status','Statuses: completed, partial, cancelled, failed, undone','Undo button when undo is still safe; explanation when it is not','Expandable detail with per-file outcome'],
  flow:['Operation list','Select','Undo confirm','Undo progress','Undone'],
  cmds:['history_list(limit, cursor)','operation_detail(operationId)','operation_undo(operationId)','E_UNDO_UNAVAILABLE (files changed since)'],
  states:['Empty history','List','Undo in progress','Undo partial']},
 head(){return stateSwitch('history',[['empty','Empty']])},
 render(){
  if(forced('history')==='empty')return emptyBox('🕘','No changes yet','When you organize, rename or remove files, each change shows up here with an Undo option.','');
  return `<div class="card" style="padding:0"><table><thead><tr><th>When</th><th>Type</th><th>What</th><th>Files</th><th>Status</th><th style="width:120px"></th></tr></thead><tbody>
  ${S.history.map(h=>`<tr style="cursor:pointer" onclick="S._hx=S._hx==='${h.id}'?null:'${h.id}';renderContent()"><td class="small">${h.when}</td><td class="small">${h.kind}</td><td><b>${esc(h.title)}</b> <span class="path">${h.id}</span></td><td>${h.n}</td><td>${statusChip(h.status)}</td><td>${h.undo?`<button class="btn sm" onclick="event.stopPropagation();undoOp('${h.id}')">↩ Undo</button>`:'<span class="small muted">—</span>'}</td></tr>
   ${S._hx===h.id?`<tr><td colspan="6" style="background:#151619"><div class="small">${esc(h.detail)}</div></td></tr>`:''}`).join('')}
  </tbody></table></div><p class="small muted" style="margin-top:10px">Click a row for details. Undo is only offered while every affected file is still where FilePorter put it.</p>`;
 }
};

/* ---------- DEVICES ---------- */
P.devices={title:'Nearby Devices',sub:'Computers running FilePorter on the same network. Pair once to send files securely.',
 spec:{purpose:'Discovery and secure pairing. Pairing creates a trusted, encrypted link; both users compare a 6-digit code.',
  avail:['Live discovery list with Trusted / New / Unavailable','Device details: name, OS, network address, last seen, fingerprint','Pair: compare code on both screens → waiting for approval → trusted / failed','Incoming pairing request from another device','Forget (un-trust) a device','Future: QR pairing link (hidden)'],
  flow:['Discovery','Device details','Pairing request / approval','Trusted / failed / unavailable'],
  cmds:['devices_discover_start / stop','event device://found, device://lost','pair_request(deviceId) → pairingId, code','event pair://approved | rejected | timeout','devices_forget(deviceId)'],
  states:['Searching','No devices found','List','Pairing (waiting)','Trusted','Failed / rejected','Unavailable','Firewall / network blocked']},
 head(){return stateSwitch('devices',[['searching','Searching'],['none','None found'],['blocked','Network blocked']])},
 render(){
  const st=forced('devices');
  if(st==='searching')return emptyBox('<span class="pulse">📡</span>','Looking for nearby computers…','Make sure FilePorter is open on the other computer and both are on the same Wi-Fi or network.','<span class="spin"></span>');
  if(st==='none')return emptyBox('📡','No computers found yet','Open FilePorter on the other computer and keep it on the same network. Guest Wi-Fi and VPNs often block discovery.','<div class="row" style="justify-content:center"><button class="btn pri">Search again</button>'+(SHOW_FUTURE?'<button class="btn" onclick="go(\'qr\')">Pair with QR code '+FUT+'</button>':'')+'</div>');
  if(st==='blocked')return `<div class="banner err">🧱 <div><b>Your ${S.plat==='mac'?'Mac’s firewall':'Windows Defender Firewall'} is blocking FilePorter.</b><br>Other computers can’t see this one. ${S.plat==='mac'?'Allow incoming connections for FilePorter in System Settings › Network › Firewall.':'When Windows asks, allow FilePorter on Private networks, or add it in Windows Security › Firewall.'}<div class="row" style="margin-top:8px"><button class="btn sm">Open settings</button><button class="btn sm" onclick="setState('devices','live')">Try again</button></div><div class="small" style="opacity:.8;margin-top:5px">E_DISCOVERY_BLOCKED · retryable</div></div></div>`;
  const d=S.devices.find(x=>x.id===S.selDevice)||S.devices[0];
  const lab={trusted:'<span class="chip ok">Trusted</span>',new:'<span class="chip info">New</span>',unavailable:'<span class="chip mute">Unavailable</span>',pairing:'<span class="chip warn">Pairing…</span>',failed:'<span class="chip err">Pairing failed</span>'};
  return `<div class="row" style="margin-bottom:14px"><span class="spin"></span><span class="small muted">Searching continuously on this network</span><span style="flex:1"></span><button class="btn sm" onclick="incomingPair()">Simulate incoming pairing request</button></div>
  <div class="grid" style="grid-template-columns:1.1fr 1fr">
   <div class="grid" style="align-content:start;gap:8px">${S.devices.map(x=>`<div class="dev ${x.id===d.id?'sel':''} ${x.state==='unavailable'?'dis':''}" tabindex="0" onclick="S.selDevice='${x.id}';renderContent()"><div class="av">${x.icon}</div><div style="flex:1"><b>${esc(x.name)}</b><div class="small muted">${x.os} · ${x.last}</div></div>${lab[x.state]}</div>`).join('')}</div>
   <div class="card" style="align-self:start"><div class="row"><div class="av" style="width:48px;height:48px;border-radius:12px;background:var(--surf3);display:grid;place-items:center;font-size:24px">${d.icon}</div><div><h3 style="margin:0">${esc(d.name)}</h3>${lab[d.state]}</div></div>
    <table style="margin:14px 0"><tr><td class="muted">System</td><td>${d.os}</td></tr><tr><td class="muted">Address</td><td>${d.ip}</td></tr><tr><td class="muted">Status</td><td>${d.last}</td></tr><tr><td class="muted">Fingerprint</td><td class="path">${d.state==='trusted'?'7F:A2:19:C4:…:0B':'Shown after pairing'}</td></tr></table>
    ${d.state==='trusted'?`<div class="row"><button class="btn pri" onclick="S.send.device='${d.id}';S.send.step=S.send.items.length?3:1;go('send')">Send files to this device</button><button class="btn" onclick="forget('${d.id}')">Forget device</button></div>`:
      d.state==='unavailable'?'<div class="banner info" style="margin:0">This computer hasn’t been seen for a while. It may be off, asleep, or on another network.</div>':
      d.state==='failed'?`<div class="banner err" style="margin:0 0 10px">The other person declined, or the codes didn’t match. Nothing was shared.</div><button class="btn pri" onclick="pair('${d.id}')">Try pairing again</button>`:
      `<p class="small muted">Pairing lets you send and receive files with this computer. You’ll both confirm the same 6-digit code.</p><button class="btn pri" onclick="pair('${d.id}')">Pair with this device</button>`}
   </div></div>`;
 }
};
function pair(id){
  const d=S.devices.find(x=>x.id===id);const code=String(100000+Math.floor(Math.random()*899999));
  d.state='pairing';render();
  modal(`<div class="mh"><div style="font-size:24px">🔗</div><div><h2>Pair with ${esc(d.name)}</h2></div></div><div class="mb">Check that this code also appears on <b>${esc(d.name)}</b>. Only approve if they match.<div class="code">${code.slice(0,3)} ${code.slice(3)}</div><div class="row small"><span class="spin"></span> Waiting for the other computer to approve… (times out in 60 s)</div></div>
   <div class="mf"><button class="btn" onclick="pairEnd('${id}','failed')">Cancel</button><button class="btn" onclick="pairEnd('${id}','failed')" title="demo">Simulate: they decline</button><button class="btn pri" data-focus onclick="pairEnd('${id}','trusted')">Simulate: they approve</button></div>`);
}
function pairEnd(id,st){const d=S.devices.find(x=>x.id===id);d.state=st;if(st==='trusted')d.last='Seen now';closeModal();render();toast(st==='trusted'?`✅ ${d.name} is now trusted. Transfers are end-to-end encrypted.`:`Pairing with ${d.name} didn’t complete.`)}
function forget(id){const d=S.devices.find(x=>x.id===id);modal(`<div class="mh"><h2>Forget ${esc(d.name)}?</h2></div><div class="mb">You’ll need to pair again before sending or receiving files with this computer.</div><div class="mf"><button class="btn" onclick="closeModal()">Cancel</button><button class="btn dan" onclick="S.devices.find(x=>x.id==='${id}').state='new';closeModal();render()">Forget</button></div>`)}
function incomingPair(){modal(`<div class="mh"><div style="font-size:24px">📲</div><div><h2>Studio iMac wants to pair</h2></div></div><div class="mb">Only approve if you started this on the other computer and the code matches.<div class="code">482 913</div></div><div class="mf"><button class="btn" onclick="closeModal();toast('Pairing request declined')">Decline</button><button class="btn pri" data-focus onclick="pairEnd('d4','trusted')">Codes match – Approve</button></div>`)}

/* ---------- SEND ---------- */
P.send={title:'Send Files',sub:'Send files or a whole folder to a paired computer nearby. Transfers are encrypted and verified.',
 spec:{purpose:'Desktop-to-desktop transfer wizard. The receiver must approve; the file is checked with a checksum after it arrives.',
  avail:['Step 1 – pick files or a folder (native picker), see total size','Step 2 – choose a trusted device (others disabled with reason)','Step 3 – wait for receiver to approve or decline','Step 4 – encrypted transfer progress, speed, time left, cancel','Step 5 – integrity verification','Result – completed / failed (retry) / cancelled'],
  flow:['Select files/folder','Choose device','Receiver approval','Transfer progress','Verify','Completed / failed / cancelled'],
  cmds:['transfer_send(deviceId, items[]) → transferId','event transfer://awaiting_approval | accepted | declined','event transfer://progress {transferId, bytes, total}','event transfer://verifying | completed | failed','transfer_cancel(transferId)','transfer_retry(transferId) – resumable transfers are a future release'],
  states:['Nothing selected','Selected','Awaiting approval','Declined','Transferring','Verifying','Completed','Failed','Cancelled']},
 head(){return stateSwitch('send',[['declined','Declined'],['failed','Failed'],['cancelled','Cancelled']])},
 render(){
  const fs=forced('send');const s=S.send;
  const steps=['Choose files','Choose device','Receiver approval','Transfer','Verify','Done'];
  const cur=fs?6:s.step;
  const stepper='<div class="stepper">'+steps.map((t,i)=>`<div data-n="${i+1}" class="${i+1<cur?'done':i+1===cur?'cur':''}">${t}</div>`).join('')+'</div>';
  if(fs==='declined')return stepper+`<div class="banner err">🚫 <div><b>Pavan’s MacBook Pro declined the transfer.</b> Nothing was sent. You can ask them and try again.<div class="row" style="margin-top:8px"><button class="btn sm pri" onclick="setState('send','live');S.send.step=3;sendApproval()">Send again</button></div></div></div>`;
  if(fs==='failed')return stepper+`<div class="banner err">⚠️ <div><b>Transfer failed at 62%.</b> The connection to DESKTOP-OPS-02 was lost. The partial file was removed on their side.<div class="row" style="margin-top:8px"><button class="btn sm pri">Retry from start</button>${SHOW_FUTURE?`<button class="btn sm" disabled>Resume ${FUT}</button>`:''}</div><div class="small" style="opacity:.8;margin-top:5px">E_PEER_DISCONNECTED · retryable</div></div></div>`;
  if(fs==='cancelled')return stepper+`<div class="banner warn">⏹ <div><b>You cancelled the transfer.</b> Files that already arrived completely were kept on the other computer; the unfinished one was removed.<div class="row" style="margin-top:8px"><button class="btn sm pri" onclick="setState('send','live');resetSend()">Start new transfer</button></div></div></div>`;
  let body='';
  if(s.step===1){
    const pool=[{n:'Q3 Board Deck.pptx',size:8.4e6,t:'doc'},{n:'Design assets',size:310e6,t:'folder',c:48},{n:'standup-recording.mov',size:96e6,t:'vid'},{n:'meeting-notes.txt',size:9e3,t:'doc'}];
    body=`<div class="card"><div class="row" style="margin-bottom:12px"><b>What do you want to send?</b><span style="flex:1"></span><button class="btn sm">Choose files…</button><button class="btn sm">Choose folder…</button></div>
     <p class="small muted">Or drag files here. For the demo, tick items below:</p>
     ${pool.map(p=>`<label class="optc ${s.items.find(i=>i.n===p.n)?'sel':''}" style="align-items:center"><input type="checkbox" ${s.items.find(i=>i.n===p.n)?'checked':''} onchange='toggleItem(${JSON.stringify(p)})'> ${ICON[p.t]} <span style="flex:1">${p.n}${p.c?` <span class="muted small">(${p.c} files)</span>`:''}</span><span class="muted small">${fmt(p.size)}</span></label>`).join('')}
     <div class="row" style="margin-top:10px"><span class="muted small">${s.items.length} selected · ${fmt(s.items.reduce((a,b)=>a+b.size,0))}</span><span style="flex:1"></span><button class="btn pri" ${s.items.length?'':'disabled'} onclick="S.send.step=2;renderContent()">Next: choose device →</button></div></div>`;
  } else if(s.step===2){
    body=`<div class="card"><b>Send to…</b><div class="grid" style="gap:8px;margin-top:10px">${S.devices.map(d=>{const ok=d.state==='trusted';return `<div class="dev ${s.device===d.id?'sel':''} ${ok?'':'dis'}" ${ok?`onclick="S.send.device='${d.id}';renderContent()"`:''}><div class="av">${d.icon}</div><div style="flex:1"><b>${esc(d.name)}</b><div class="small muted">${ok?d.os+' · ready':d.state==='new'?'Not paired yet – pair first in Nearby Devices':'Unavailable'}</div></div>${ok?'<span class="chip ok">Trusted</span>':d.state==='new'?'<button class="btn sm" onclick="event.stopPropagation();S.selDevice=\''+d.id+'\';go(\'devices\')">Pair</button>':''}</div>`}).join('')}</div>
    <div class="row" style="margin-top:14px"><button class="btn" onclick="S.send.step=1;renderContent()">← Back</button><span style="flex:1"></span><button class="btn pri" ${s.device?'':'disabled'} onclick="S.send.step=3;sendApproval()">Send request</button></div></div>`;
  } else if(s.step===3){
    const d=S.devices.find(x=>x.id===s.device);
    body=`<div class="card" style="text-align:center;padding:30px"><div class="pulse" style="font-size:40px">⏳</div><h3>Waiting for ${esc(d.name)} to accept</h3><p class="muted">They’ll see what you’re sending (${s.items.length} item${s.items.length>1?'s':''}, ${fmt(s.items.reduce((a,b)=>a+b.size,0))}) and choose where to save it.</p>
    <div class="row" style="justify-content:center"><button class="btn" onclick="resetSend()">Cancel request</button><button class="btn" onclick="setState('send','declined')">Simulate: declined</button><button class="btn pri" onclick="startTransfer()">Simulate: accepted</button></div></div>`;
  } else if(s.step===4||s.step===5){
    const d=S.devices.find(x=>x.id===s.device);const tot=s.items.reduce((a,b)=>a+b.size,0);
    body=`<div class="card"><div class="row"><b>${s.step===4?'Sending to '+esc(d.name):'Verifying files on '+esc(d.name)}</b><span class="chip ok">🔒 End-to-end encrypted</span><span style="flex:1"></span>${s.step===4?`<span class="small muted">${fmt(tot*s.pct/100)} of ${fmt(tot)} · 42 MB/s · ~${Math.max(1,Math.round((100-s.pct)/12))} s left</span>`:'<span class="spin"></span>'}</div>
     <div class="bar" style="margin:14px 0" role="progressbar" aria-valuenow="${Math.round(s.pct)}"><i style="width:${s.step===5?100:s.pct}%"></i></div>
     ${s.items.map((it,i)=>{const p=s.step===5?100:Math.max(0,Math.min(100,s.pct*s.items.length-i*100));return `<div class="row small" style="padding:4px 0">${ICON[it.t]} <span style="flex:1">${it.n}</span>${s.step===5?'<span class="chip info">checking checksum…</span>':p>=100?'<span class="chip ok">sent</span>':p>0?Math.round(p)+'%':'<span class="muted">queued</span>'}</div>`}).join('')}
     <div class="row" style="margin-top:10px"><span style="flex:1"></span>${s.step===4?'<button class="btn" onclick="cancelTransfer()">Cancel transfer</button>':''}</div></div>`;
  } else if(s.step===6){
    const d=S.devices.find(x=>x.id===s.device);
    body=`<div class="card" style="text-align:center;padding:30px"><div style="font-size:44px">✅</div><h3>Sent and verified</h3><p class="muted">${s.items.length} item${s.items.length>1?'s':''} arrived on ${esc(d.name)}. Checksums match, so the files are identical to yours.</p><div class="row" style="justify-content:center"><button class="btn" onclick="go('transfers')">View in Transfers</button><button class="btn pri" onclick="resetSend()">Send more</button></div></div>`;
  }
  return stepper+body;
 }
};
function toggleItem(p){const s=S.send;const i=s.items.findIndex(x=>x.n===p.n);i>=0?s.items.splice(i,1):s.items.push(p);renderContent()}
function resetSend(){clearInterval(S.send.timer);S.send={step:1,items:[],device:null,pct:0,timer:null};S.states.send=null;render()}
function sendApproval(){renderContent()}
function startTransfer(){const s=S.send;s.step=4;s.pct=0;renderContent();clearInterval(s.timer);
  s.timer=setInterval(()=>{s.pct=Math.min(100,s.pct+5+Math.random()*6);if(s.pct>=100){clearInterval(s.timer);s.step=5;renderContent();setTimeout(()=>{s.step=6;S.transfers.unshift({id:'tx-'+Math.random().toString(16).slice(2,5),dir:'sent',what:s.items.map(x=>x.n).join(', '),size:s.items.reduce((a,b)=>a+b.size,0),peer:S.devices.find(x=>x.id===s.device).name,when:'Just now',status:'completed',verified:true});announce('Transfer completed and verified');if(S.page==='send')renderContent()},1400)}else if(S.page==='send')renderContent()},200)}
function cancelTransfer(){modal(`<div class="mh"><h2>Cancel this transfer?</h2></div><div class="mb">Files that already arrived completely will stay on the other computer. The file in progress will be removed.</div><div class="mf"><button class="btn" onclick="closeModal()">Keep sending</button><button class="btn dan" onclick="clearInterval(S.send.timer);closeModal();S.transfers.unshift({id:'tx-c',dir:'sent',what:S.send.items.map(x=>x.n).join(', '),size:S.send.items.reduce((a,b)=>a+b.size,0),peer:'—',when:'Just now',status:'cancelled'});S.states.send='cancelled';render()">Cancel transfer</button></div>`)}

/* ---------- TRANSFERS ---------- */
P.transfers={title:'Transfers & Inbox',sub:'Incoming requests, files arriving now and the history of everything sent or received.',
 spec:{purpose:'Receive side of sharing plus transfer history. Receiving always needs approval; name conflicts need an explicit choice.',
  avail:['Incoming request card: sender, items, size, save location, Accept / Decline','Filename conflict dialog: Keep both / Replace / Skip (Replace needs confirmation)','Apply-to-all for multiple conflicts','Transfer history: direction, items, device, status, verified','Retry / reveal in Finder/Explorer'],
  flow:['Incoming request','Choose save location','Accept','Conflict? keep both / replace / skip','Receiving','Verified'],
  cmds:['event transfer://incoming {transferId, from, items, size}','transfer_accept(transferId, destFolder) / transfer_decline','event transfer://conflict {name, existing}','transfer_resolve_conflict(transferId, choice, applyToAll)','transfers_list()'],
  states:['No incoming','Incoming request','Conflict','Receiving','History (completed / failed / cancelled)']},
 render(){
  const inc=S.incoming;
  return `<div class="row" style="margin-bottom:14px"><button class="btn sm" onclick="S.incoming={from:'DESKTOP-OPS-02',items:['Q3 Board Deck.pptx','budget-2027.xlsx','logo.svg'],size:9.1e6};render()">Simulate incoming transfer</button></div>
  ${inc?`<div class="card" style="border-color:#9aa0a8;box-shadow:0 0 0 3px var(--ring);margin-bottom:16px"><div class="row"><span style="font-size:26px">📥</span><div style="flex:1"><b>${esc(inc.from)} wants to send you ${inc.items.length} files</b> <span class="chip ok">Trusted</span><div class="small muted">${fmt(inc.size)} · ${inc.items.join(', ')}</div></div></div>
   <div class="row" style="margin-top:12px"><span class="small">Save to</span><select><option>${esc(pathOf(['Downloads','FilePorter'],''))}</option><option>Desktop</option><option>Choose…</option></select><span style="flex:1"></span><button class="btn" onclick="S.incoming=null;render();toast('Declined. The sender was told.')">Decline</button><button class="btn pri" onclick="acceptIncoming()">Accept</button></div></div>`:''}
  <div class="card" style="padding:0"><table><thead><tr><th></th><th>Items</th><th>Device</th><th>Size</th><th>When</th><th>Status</th><th></th></tr></thead><tbody>
  ${S.transfers.map(t=>`<tr><td>${t.dir==='sent'?'📤':'📥'}</td><td>${esc(t.what)}${t.err?`<div class="small" style="color:var(--err)">${t.err}</div>`:''}</td><td class="small">${esc(t.peer)}</td><td>${fmt(t.size)}</td><td class="small">${t.when}</td><td>${statusChip(t.status)} ${t.verified?'<span class="chip info" title="Checksum verified">✔ verified</span>':''}</td><td>${t.status==='completed'?`<button class="btn sm">Show in ${S.plat==='mac'?'Finder':'Explorer'}</button>`:t.status==='failed'?'<button class="btn sm">Retry</button>':''}</td></tr>`).join('')}
  </tbody></table></div>`;
 }
};
function acceptIncoming(){
  modal(`<div class="mh"><div style="font-size:24px">📄</div><div><h2>“Q3 Board Deck.pptx” already exists</h2><p class="small muted" style="margin:4px 0 0">in ${esc(pathOf(['Downloads','FilePorter'],''))}</p></div></div>
  <div class="mb"><table class="small" style="margin-bottom:12px"><tr><th></th><th>Size</th><th>Modified</th></tr><tr><td>Your file</td><td>8.4 MB</td><td>30 Sep 2026</td></tr><tr><td>Incoming</td><td>8.6 MB</td><td>11 Dec 2026</td></tr></table>
   <div class="optc sel" onclick="pickCol(this,'keep')"><input type="radio" name="cc" checked> <div><b>Keep both</b><div class="small muted">Incoming file is saved as “Q3 Board Deck (2).pptx”. Nothing is lost.</div></div></div>
   <div class="optc" onclick="pickCol(this,'replace')"><input type="radio" name="cc"> <div><b>Replace</b><div class="small muted">Your current file is moved to the ${S.plat==='mac'?'Trash':'Recycle Bin'} and the incoming one takes its place.</div></div></div>
   <div class="optc" onclick="pickCol(this,'skip')"><input type="radio" name="cc"> <div><b>Skip</b><div class="small muted">Don’t receive this file. Other files still arrive.</div></div></div>
   <label class="row small" style="margin-top:6px"><input type="checkbox"> Do this for all conflicts in this transfer</label>
   <label class="row small" id="repConf" style="margin-top:8px;display:none;color:var(--err)"><input type="checkbox" onchange="$('#colGo').disabled=!this.checked"> I understand my current file will be replaced</label></div>
  <div class="mf"><button class="btn" onclick="closeModal()">Cancel transfer</button><button class="btn pri" id="colGo" onclick="finishIncoming()">Continue</button></div>`);
  window._cc='keep';
}
function pickCol(el,v){document.querySelectorAll('.optc').forEach(e=>{e.classList.remove('sel');e.querySelector('input').checked=false});el.classList.add('sel');el.querySelector('input').checked=true;window._cc=v;
  const r=v==='replace';$('#repConf').style.display=r?'flex':'none';$('#colGo').disabled=r&&!$('#repConf input').checked;$('#colGo').className='btn '+(r?'dan':'pri');$('#colGo').textContent=r?'Replace':'Continue'}
function finishIncoming(){const inc=S.incoming;closeModal();S.incoming=null;
  S.transfers.unshift({id:'tx-n',dir:'received',what:inc.items.join(', ')+(window._cc==='keep'?' (1 saved as copy)':window._cc==='skip'?' (1 skipped)':''),size:inc.size,peer:inc.from,when:'Just now',status:'completed',verified:true});render();toast('📥 Received and verified 3 files from '+inc.from)}

/* ---------- FUTURE: STORAGE ---------- */
function p1Banner(t){return `<div class="banner future">${FUT} <div><b>Future release.</b> ${t} This screen is a design prototype and is not wired to the backend yet.</div></div>`}
P.storage={title:'Storage Analytics',sub:'See what is using space and where.',future:true,
 spec:{purpose:'Future storage dashboard built on scan metadata.',avail:['Total scanned size and breakdown by type','Largest folders and largest files','Space recoverable from duplicates','Shortcuts into Duplicates and Categories'],flow:null,cmds:['storage_summary(scanId) (to be agreed)'],states:['No scan','Summary']},
 render(){
  const fs=S.files.length?S.files:SEED;const tot=fs.reduce((a,b)=>a+b.size,0);
  const by=CATS.map(c=>({...c,s:fs.filter(x=>x.t===c.k).reduce((a,b)=>a+b.size,0)})).filter(c=>c.s>0).sort((a,b)=>b.s-a.s);
  const dup=dupGroups().reduce((a,g)=>a+g[0].size*(g.length-1),0);
  return p1Banner('Storage analytics.')+`<div class="grid g3" style="margin-bottom:14px"><div class="card"><div class="muted small">Total scanned</div><div style="font-size:24px;font-weight:700">${fmt(tot)}</div></div><div class="card"><div class="muted small">Recoverable from duplicates</div><div style="font-size:24px;font-weight:700">${fmt(dup||137e6)}</div><button class="btn sm ghost" onclick="go('duplicates')">Review →</button></div><div class="card"><div class="muted small">Files</div><div style="font-size:24px;font-weight:700">${fs.length}</div></div></div>
  <div class="card"><b>By type</b><div class="hbar" style="margin-top:12px">${by.map(c=>`<i style="width:${c.s/tot*100}%;background:${c.c}" title="${c.n}: ${fmt(c.s)}"></i>`).join('')}</div><div class="legend">${by.map(c=>`<span><i style="background:${c.c}"></i>${c.n} ${fmt(c.s)}</span>`).join('')}</div></div>
  <div class="card" style="margin-top:14px;padding:0"><div style="padding:12px 14px"><b>Largest files</b></div><table>${[...fs].sort((a,b)=>b.size-a.size).slice(0,5).map(x=>`<tr><td>${ICON[x.t]} ${esc(x.name)}</td><td class="path">${esc(pathOf(x.dir,''))}</td><td style="text-align:right">${fmt(x.size)}</td></tr>`).join('')}</table></div>`;
 }
};
/* ---------- FUTURE: AI ---------- */
P.ai={title:'AI Suggestions',sub:'FilePorter suggests folders and groupings. You approve each one.',future:true,
 spec:{purpose:'Future AI-assisted classification, folder suggestions and similar-file detection. Suggestions never apply automatically.',avail:['Suggested folders with reason and file list','Similar (not identical) files, e.g. edited copies','Accept → goes through the normal preview/apply/undo flow','Dismiss / “don’t suggest this again”'],flow:['Suggestions','Review','Preview','Apply','Undo'],cmds:['suggestions_list() (to be agreed)','similar_find() (to be agreed)'],states:['Analysing','Suggestions','None']},
 render(){
  const sug=[
   ['🧾','Create “Finance › 2026”','3 invoices and a tax return mention amounts, dates and GST numbers.',['Invoice_March_2026.pdf','Tax_Return_2025.pdf','…']],
   ['📸','Create “Photos › Nov 2026 phone import”','14 HEIC photos taken on the same days from one phone.',['IMG_4412.HEIC','IMG_4413.HEIC','…']],
   ['🎤','Create “Meetings”','Recordings and notes with matching dates and titles.',['standup-recording.mov','meeting-notes.txt']]
  ];
  return p1Banner('AI-assisted classification and folder suggestions.')+`<div class="grid g3">${sug.map(s=>`<div class="card"><div style="font-size:24px">${s[0]}</div><b>${s[1]}</b><p class="small muted">${s[2]}</p><div class="small path">${s[3].join('<br>')}</div><div class="row" style="margin-top:12px"><button class="btn sm pri" onclick="toast('In P1 this opens the normal preview → apply → undo flow.')">Preview</button><button class="btn sm">Dismiss</button></div></div>`).join('')}</div>
  <h3 style="margin:22px 0 8px">Similar files ${FUT}</h3><div class="card" style="padding:0"><table><tr><th>File</th><th>Looks similar to</th><th>Similarity</th></tr><tr><td>🖼️ IMG_4413.HEIC</td><td>IMG_4412.HEIC</td><td><span class="chip warn">94% – burst shot</span></td></tr><tr><td>📄 Q3 Board Deck - v2.pptx</td><td>Q3 Board Deck.pptx</td><td><span class="chip warn">88% – 3 slides changed</span></td></tr></table></div>`;
 }
};
/* ---------- FUTURE: SEARCH ---------- */
P.search={title:'Document Search',sub:'Search the text inside PDFs and presentations, not just file names.',future:true,
 spec:{purpose:'Future PDF/PPT text extraction and in-document search. ',avail:['Search box with results showing matching snippet','Filter by file type and folder','Open file / show in folder','Indexing progress and “not yet indexed” notice'],flow:['Type query','Results with snippets','Open / reveal'],cmds:['docs_index_status()','docs_search(query) (to be agreed)'],states:['Indexing','Results','No results']},
 render(){
  const q=S._sq||'revenue';
  const R=[['Q3 Board Deck.pptx','Slide 4','Total <span class="hl">revenue</span> grew 18% quarter on quarter, led by…'],['Invoice_March_2026.pdf','Page 1','…recognised as <span class="hl">revenue</span> on delivery of services…'],['Tax_Return_2025.pdf','Page 3','Gross <span class="hl">revenue</span> from business or profession…']];
  return p1Banner('PDF and PPT text extraction.')+`<div class="row" style="margin-bottom:14px"><input type="search" value="${esc(q)}" style="width:380px" oninput="S._sq=this.value" placeholder="Search inside documents…"><select><option>All documents</option><option>PDF</option><option>PowerPoint</option></select><span class="small muted">Indexed 212 of 240 documents <span class="spin"></span></span></div>
  ${R.map(r=>`<div class="card" style="margin-bottom:10px"><div class="row"><b>📄 ${r[0]}</b><span class="chip mute">${r[1]}</span><span style="flex:1"></span><button class="btn sm">Open</button><button class="btn sm">Show in ${S.plat==='mac'?'Finder':'Explorer'}</button></div><p class="small" style="margin:8px 0 0">${r[2]}</p></div>`).join('')}`;
 }
};
/* ---------- FUTURE: QR ---------- */
P.qr={title:'QR Pairing',sub:'Pair by scanning a code – handy when automatic discovery is blocked.',future:true,
 spec:{purpose:'Future alternative pairing method.',avail:['QR code containing a one-time pairing token','Expiry countdown and refresh','Manual code fallback','Same approve/trust result as normal pairing'],flow:['Show QR','Other device scans','Approve','Trusted'],cmds:['pair_qr_create() → token, expiresAt (to be agreed)'],states:['Code shown','Expired','Paired']},
 render(){
  let cells='';let seed=7;for(let i=0;i<625;i++){seed=(seed*9301+49297)%233280;const r=Math.floor(i/25),c=i%25;const fin=(r<7&&c<7)||(r<7&&c>17)||(r>17&&c<7);const ring=fin&&((r%18===0||r%18===6||c%18===0||c%18===6)||((r%18>=2&&r%18<=4)&&(c%18>=2&&c%18<=4)));cells+=`<i style="background:${fin?(ring?'#111':'#fff'):(seed/233280>.52?'#111':'#fff')}"></i>`}
  return p1Banner('QR pairing.')+`<div class="card row" style="gap:30px;align-items:flex-start"><div class="qr">${cells}</div><div style="flex:1"><h3 style="margin-top:0">Scan with FilePorter on the other computer</h3><ol class="small"><li>Open FilePorter on the other computer</li><li>Go to Nearby Devices › Pair with QR</li><li>Point its camera at this code</li><li>Approve on both sides</li></ol><p class="small muted">Code expires in <b>4:32</b>. Can’t scan? Enter <span class="kbd">FLOW-482-913</span> instead.</p><button class="btn sm">Refresh code</button></div></div>`;
 }
};
/* ---------- SETTINGS ---------- */
P.settings={title:'Settings',sub:'Preferences, permissions and platform information.',
 spec:{purpose:'App preferences, including the open decision from the plan: show full paths, shortened paths or friendly folder labels. Changing it here updates every table in the prototype.',avail:['Path display mode (full / shortened / friendly)','Default action for duplicates and conflicts','Folder permissions granted to FilePorter','Device name and visibility on the network','Platform capabilities (what works on Windows vs macOS)','Keyboard shortcuts & accessibility'],flow:null,cmds:['settings_get / settings_set','platform_capabilities()'],states:['Default']},
 render(){
  const pm0=0;const pm=[['friendly','Friendly labels','Downloads › Work › file.pptx'],['short','Shortened path',S.plat==='win'?'…\\Work\\file.pptx':'…/Work/file.pptx'],['full','Full path',S.plat==='win'?'C:\\Users\\yashwant\\Downloads\\Work\\file.pptx':'/Users/yashwant/Downloads/Work/file.pptx']];
  const mod=S.plat==='mac'?'⌘':'Ctrl';
  return `<div class="grid g2">
  <div class="card"><b>How file locations are shown</b><p class="small muted">Open decision in the plan (section 6). Pick one to see it across the app.</p>${pm.map(p=>`<div class="optc ${S.pathMode===p[0]?'sel':''}" onclick="S.pathMode='${p[0]}';render()"><input type="radio" ${S.pathMode===p[0]?'checked':''}><div><b>${p[1]}</b><div class="path">${esc(p[2])}</div></div></div>`).join('')}</div>
  <div class="card"><b>Safety defaults</b>
   <div class="fld" style="margin-top:10px"><label>When a file name already exists</label><select><option>Keep both (recommended)</option><option>Skip</option><option>Ask every time</option></select><span class="small muted">“Replace” always asks for confirmation and can’t be the default.</span></div>
   <div class="fld"><label>Removed duplicates go to</label><select><option>${S.plat==='mac'?'Trash':'Recycle Bin'}</option><option>A review folder</option></select></div>
   <div class="row"><button class="toggle on"></button><span class="small">Always show a preview before bulk changes</span><span class="chip mute">locked on</span></div></div>
  <div class="card"><b>Folder access</b><table style="margin-top:8px"><tr><td>📁 Downloads</td><td><span class="chip ok">Allowed</span></td><td><button class="btn sm">Remove</button></td></tr><tr><td>📁 Desktop</td><td><span class="chip ok">Allowed</span></td><td><button class="btn sm">Remove</button></td></tr><tr><td>📁 Documents</td><td><span class="chip mute">Not granted</span></td><td><button class="btn sm" onclick="pickFolder()">Grant…</button></td></tr></table></div>
  <div class="card"><b>Sharing</b><div class="fld" style="margin-top:10px"><label>This computer’s name</label><input type="text" value="${S.plat==='mac'?'Yashwant’s MacBook Air':'YASHWANT-LAPTOP'}"></div>
   <div class="row" style="margin-bottom:8px"><button class="toggle on"></button><span class="small">Visible to nearby computers</span></div>
   <div class="row"><button class="toggle on"></button><span class="small">Ask before receiving files (required)</span><span class="chip mute">locked on</span></div>
   <div class="row" style="margin-top:8px"><button class="toggle" disabled></button><span class="small">Watch folders in background and run rules</span>${FUT}</div></div>
  <div class="card"><b>Platform capabilities – ${S.plat==='mac'?'macOS':'Windows'}</b><table class="small" style="margin-top:8px">
   ${S.plat==='mac'?'<tr><td>Folder access</td><td>Per-folder permission in Privacy & Security</td></tr><tr><td>Deleted files</td><td>Moved to Trash</td></tr><tr><td>Discovery</td><td>Bonjour / mDNS; macOS asks for Local Network permission</td></tr><tr><td>Firewall</td><td>May prompt for incoming connections</td></tr>':'<tr><td>Folder access</td><td>Controlled Folder Access may block writes</td></tr><tr><td>Deleted files</td><td>Moved to Recycle Bin</td></tr><tr><td>Discovery</td><td>mDNS; requires Private network profile</td></tr><tr><td>Firewall</td><td>Defender Firewall prompt on first run</td></tr><tr><td>Paths</td><td>Long paths over 260 characters need special handling</td></tr>'}</table></div>
  <div class="card"><b>Keyboard & accessibility</b><table class="small" style="margin-top:8px"><tr><td>Choose folder to scan</td><td><span class="kbd">${mod}</span> <span class="kbd">O</span></td></tr><tr><td>Search files</td><td><span class="kbd">${mod}</span> <span class="kbd">F</span></td></tr><tr><td>Undo last operation</td><td><span class="kbd">${mod}</span> <span class="kbd">Z</span></td></tr><tr><td>Close dialog</td><td><span class="kbd">Esc</span></td></tr><tr><td>Move between items</td><td><span class="kbd">Tab</span> / <span class="kbd">↑</span> <span class="kbd">↓</span></td></tr></table><p class="small muted">Progress is announced to screen readers. Focus is always visible.</p></div>
  </div>`;
 }
};

/* ============================ RENDER ============================ */
function renderSpec(){
  const p=P[S.page],s=p.spec;
  $('#spec').innerHTML=`<h2>About this screen</h2><p style="margin:0 0 6px"><b>${p.title}</b> ${p.future?FUT:''}</p><p class="muted" style="margin:0">${s.purpose}</p>
  <h3>What’s available here</h3><ul>${s.avail.map(a=>`<li>${a}</li>`).join('')}</ul>
  ${s.flow?`<h3>User flow (from plan §9)</h3><div class="flow">${s.flow.map(x=>`<span>${x}</span>`).join('<em>→</em>')}</div>`:''}
  ${s.states?`<h3>States to design & test</h3><div class="flow">${s.states.map(x=>`<span>${x}</span>`).join('')}</div>`:''}
  ${s.cmds.length?`<h3>Backend contract (Developer 1)</h3><ul>${s.cmds.map(c=>`<li><code>${esc(c)}</code></li>`).join('')}</ul><p class="small muted">Names are placeholders until agreed in <code>/docs/contracts</code>.</p>`:''}`;
}
function renderHead(){const p=P[S.page];$('#phead').innerHTML=`<div><h1>${p.title} ${p.future?FUT:''}</h1><p>${p.sub}</p></div><span class="sp"></span>${p.head?p.head():''}`}
function renderContent(){
  const pg=P[S.page];
  $('#content').innerHTML = (pg.future&&!SHOW_FUTURE)
   ? `<div class="futlock"><div class="futbody" aria-hidden="true" inert>${pg.render()}</div>
      <div class="futov"><div class="futcard" role="status">
        <div class="futic">🔒</div>${FUT}
        <h3>${pg.title} is future work</h3>
        <p>${pg.spec.purpose} It isn’t part of the first release yet. A preview of the planned screen is shown faded behind this message.</p>
        <button class="btn pri" onclick="go('overview')">Back to Overview</button>
      </div></div></div>`
   : pg.render();
  renderNav();
}
function render(){renderChrome();renderNav();renderHead();renderContent();renderSpec()}

$('#platSeg').onclick=e=>{const b=e.target.closest('button');if(!b)return;S.plat=b.dataset.p;document.querySelectorAll('#platSeg button').forEach(x=>x.classList.toggle('on',x===b));render()};
$('#specBtn').onclick=()=>{document.body.classList.toggle('showspec');$('#specBtn').classList.toggle('on')};
document.addEventListener('keydown',e=>{if((e.metaKey||e.ctrlKey)&&e.key.toLowerCase()==='o'){e.preventDefault();go('scan');pickFolder()}});
render();

// R3 smoke: drives the BUILT Leptos app served by sapp-serve against the
// fixture turn and asserts mockup B's rich feed: step bullets (with the
// in-place done state — no lingering caret), diff hunk +/- lines, and the
// composer textarea. Deliberately does NOT send a message: the send path
// spawns a real zellij attach-pty, which must not happen in a test env.
// Exit 0 = pass/skip; non-zero = real failure.
import { chromium } from 'playwright';
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, copyFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join, resolve } from 'node:path';
import { tmpdir } from 'node:os';
import net from 'node:net';

const __dirname = dirname(fileURLToPath(import.meta.url));
const REPO = resolve(__dirname, '..', '..');
const PORT = 7699;
const URL = `http://127.0.0.1:${PORT}`;
const log = (...a) => console.log(...a);
const skip = (m) => { log(`SKIP: ${m}`); process.exit(0); };
let server, browser;
const fail = (m) => { log(`FAIL: ${m}`); if (browser) browser.close().catch(()=>{}); if (server && !server.killed) try { server.kill(); } catch {} ; process.exit(1); };
const portFree = (p) => new Promise((res)=>{ const s=net.createConnection({host:'127.0.0.1',port:p},()=>{s.destroy();res(false);}); s.on('error',()=>res(true)); });
function resolveExe(){
  const EXE = process.platform === 'win32' ? 'sapp-serve.exe' : 'sapp-serve';
  if(process.env.SAPP_SERVE_EXE&&existsSync(process.env.SAPP_SERVE_EXE))return process.env.SAPP_SERVE_EXE;
  const ws=join(REPO,'target','release',EXE);
  if(existsSync(ws))return ws;
  const local=join(REPO,'server','target','release',EXE);
  return existsSync(local)?local:null;
}

const exe = resolveExe(); if (!exe) skip('sapp-serve release exe not built');
const distIndex = join(REPO, 'client', 'dist', 'index.html');
if (!existsSync(distIndex)) skip('client/dist not built (run `just build-client`)');
if (!(await portFree(PORT))) skip(`port ${PORT} busy`);

const cwd = join(tmpdir(), `sapp-r3-${Date.now()}`);
mkdirSync(join(cwd, '.run', 'sessions'), { recursive: true });
copyFileSync(
  join(REPO, 'server', 'tests', 'fixtures', 'claude', 'turn-bash-edit.ndjson'),
  join(cwd, '.run', 'sessions', 'demo.ndjson'),
);

server = spawn(exe, ['--interface','127.0.0.1','--port',String(PORT)], { cwd, stdio:'ignore', windowsHide:true });
const dl = Date.now()+6000; let up=false;
while(Date.now()<dl){ if(!(await portFree(PORT))){up=true;break;} await new Promise(r=>setTimeout(r,150)); }
if(!up) fail('sapp-serve never listened');

browser = await chromium.launch({ headless:true }).catch(e=>fail(`chromium launch failed: ${e.message}`));
const page = await browser.newPage();
page.on('console', m => { if (m.type() === 'error') log(`[browser console error] ${m.text()}`); });
await page.goto(URL, { waitUntil:'domcontentloaded' });

// Route into the fixture session.
await page.waitForSelector('button.sess', { timeout: 8000 }).catch(()=>fail('picker did not render a session card'));
await page.click('button.sess');
await page.waitForSelector('.appbar .title', { timeout: 8000 });

// Step bullets render (the fixture's Bash + Edit tool steps).
const stepsSeen = await page.waitForFunction(
  () => document.querySelectorAll('.console .feed-line .step').length >= 2,
  null, { timeout: 8000 }
).then(()=>true).catch(()=>false);
if (!stepsSeen) fail('fewer than 2 step bullets rendered from the fixture turn');
const stepTexts = await page.$$eval('.console .feed-line', (els)=>els.map(e=>e.textContent));
if (!stepTexts.some(t => t.includes('Run the buggy add'))) {
  fail(`no 'Run the buggy add' step (got ${JSON.stringify(stepTexts)})`);
}
log('steps ok: bullets rendered incl. the bash tool step');

// Diff hunk lines render with mockup +/- coloring classes.
const delText = await page.$eval('.hunk .hl.del', (e)=>e.textContent).catch(()=>null);
const addText = await page.$eval('.hunk .hl.add', (e)=>e.textContent).catch(()=>null);
if (!delText || !delText.includes('a - b')) fail(`del hunk line missing/wrong (got '${delText}')`);
if (!addText || !addText.includes('a + b')) fail(`add hunk line missing/wrong (got '${addText}')`);
log('diff ok: del/add hunk lines rendered');

// The whole fixture turn ends with turn_end: steps settle to done and the
// status line clears, so no caret may remain.
const caretGone = await page.waitForFunction(
  () => document.querySelectorAll('.console .caret').length === 0,
  null, { timeout: 8000 }
).then(()=>true).catch(()=>false);
if (!caretGone) fail('a caret is still blinking after turn_end (status not cleared or step stuck running)');
log('lifecycle ok: no caret after turn_end');

// Composer is mounted and accepts input (no send — see header comment).
await page.waitForSelector('.bottombar .cinput', { timeout: 4000 }).catch(()=>fail('composer textarea not mounted'));
await page.fill('.bottombar .cinput', 'hello from r3');
const draft = await page.$eval('.bottombar .cinput', (e)=>e.value);
if (draft !== 'hello from r3') fail(`composer did not hold the draft (got '${draft}')`);
log('composer ok: textarea mounted and editable');

await browser.close();
try { server.kill(); } catch {}
log('PASS: r3-app rich feed');
process.exit(0);

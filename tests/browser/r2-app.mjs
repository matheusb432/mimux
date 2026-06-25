// R2 smoke: drives the BUILT Leptos app served by sapp-serve against a fixture
// ndjson. Asserts: the picker lists the fixture session, clicking it routes to
// SessionView, the AppBar shows the session name + a conn pill, and the prompt
// line renders. Self-contained: starts its own sapp-serve, skips cleanly when
// the env can't run it. Exit 0 = pass/skip; non-zero = real failure.
import { chromium } from 'playwright';
import { spawn, execSync } from 'node:child_process';
import { existsSync, mkdirSync, copyFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join, resolve } from 'node:path';
import { tmpdir } from 'node:os';
import net from 'node:net';

const __dirname = dirname(fileURLToPath(import.meta.url));
const REPO = resolve(__dirname, '..', '..');
const PORT = 7698;
const URL = `http://127.0.0.1:${PORT}`;
const log = (...a) => console.log(...a);
const skip = (m) => { log(`SKIP: ${m}`); process.exit(0); };
let server, browser;
const fail = (m) => { log(`FAIL: ${m}`); if (browser) browser.close().catch(()=>{}); if (server && !server.killed) try { server.kill(); } catch {} ; process.exit(1); };
const portFree = (p) => new Promise((res)=>{ const s=net.createConnection({host:'127.0.0.1',port:p},()=>{s.destroy();res(false);}); s.on('error',()=>res(true)); });
function resolveExe(){
  const EXE = process.platform === 'win32' ? 'sapp-serve.exe' : 'sapp-serve';
  if(process.env.SAPP_SERVE_EXE&&existsSync(process.env.SAPP_SERVE_EXE))return process.env.SAPP_SERVE_EXE;
  // Workspace root target (produced by `just build` / `cargo build` at workspace level)
  const ws=join(REPO,'target','release',EXE);
  if(existsSync(ws))return ws;
  // Fallback: server-local target (produced if built from server/ directly)
  const local=join(REPO,'server','target','release',EXE);
  return existsSync(local)?local:null;
}

// The app must be built (Trunk) and embedded into the release exe.
const exe = resolveExe(); if (!exe) skip('sapp-serve release exe not built');
const distIndex = join(REPO, 'client', 'dist', 'index.html');
if (!existsSync(distIndex)) skip('client/dist not built (run `just build-client`)');
if (!(await portFree(PORT))) skip(`port ${PORT} busy`);

// Temp cwd with a fixture rich session under .run/sessions/demo.ndjson.
const cwd = join(tmpdir(), `sapp-r2-${Date.now()}`);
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

// Picker lists the fixture session.
await page.waitForSelector('button.sess', { timeout: 8000 }).catch(()=>fail('picker did not render a session card'));
const names = await page.$$eval('button.sess h3', (els)=>els.map(e=>e.textContent));
if (!names.includes('demo')) fail(`picker missing 'demo' session (got ${JSON.stringify(names)})`);
log(`picker ok: sessions ${JSON.stringify(names)}`);

// Click it → SessionView with AppBar title + conn pill.
await page.click('button.sess');
await page.waitForSelector('.appbar .title', { timeout: 8000 });
const title = await page.$eval('.appbar .title', (e)=>e.textContent);
if (title !== 'demo') fail(`AppBar title not 'demo' (got '${title}')`);
const hasPill = await page.$('.conn') !== null;
if (!hasPill) fail('no conn pill in AppBar');
log(`session view ok: title '${title}', conn pill present`);

// The fixture's first user message renders as a prompt line.
const promptSeen = await page.waitForFunction(
  () => Array.from(document.querySelectorAll('.console .feed-line .prm')).length > 0,
  null, { timeout: 8000 }
).then(()=>true).catch(()=>false);
if (!promptSeen) fail('no prompt line rendered from the fixture turn');
log('feed ok: prompt line rendered');

await browser.close();
try { server.kill(); } catch {}
log('PASS: r2-app smoke');
process.exit(0);

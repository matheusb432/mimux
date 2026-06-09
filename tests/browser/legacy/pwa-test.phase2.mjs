// Phase 2 PWA tests (T5–T10). Self-contained like browser-test.mjs: starts its
// own sapp-serve, drives the real embedded page, skips cleanly when the env
// can't run it. Exit 0 = pass/skip; non-zero = real failure.
import { chromium } from 'playwright';
import { spawn, execSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join, resolve } from 'node:path';
import net from 'node:net';
import { KEYMAP, byId } from '../../web/keymap.js';
import { THEMES, encodeTheme, decodeTheme } from '../../web/themes.js';

const __dirname = dirname(fileURLToPath(import.meta.url));
const REPO = resolve(__dirname, '..', '..');
const PORT = 7699;
const URL = `http://127.0.0.1:${PORT}`;
const PICK = join(REPO, 'scripts', 'psmux-pick.ps1');
const log = (...a) => console.log(...a);
const skip = (m) => { log(`SKIP: ${m}`); process.exit(0); };
let server, browser;
const fail = (m) => { log(`FAIL: ${m}`); if (browser) browser.close().catch(()=>{}); if (server && !server.killed) try { server.kill(); } catch {} ; process.exit(1); };
const which = (c) => { try { execSync(process.platform==='win32'?`where ${c}`:`which ${c}`,{stdio:'pipe'}); return true; } catch { return false; } };
const portFree = (p) => new Promise((res)=>{ const s=net.createConnection({host:'127.0.0.1',port:p},()=>{s.destroy();res(false);}); s.on('error',()=>res(true)); });
function resolveExe(){ if(process.env.SAPP_SERVE_EXE&&existsSync(process.env.SAPP_SERVE_EXE))return process.env.SAPP_SERVE_EXE; if(which('sapp-serve'))return 'sapp-serve'; const l=join(REPO,'server','target','release','sapp-serve.exe'); return existsSync(l)?l:null; }

// keymap (pure logic, no browser): universal program-agnostic controls only.
{
  const ids = KEYMAP.map((c) => c.id);
  for (const need of ['interrupt', 'close', 'send']) if (!ids.includes(need)) { console.log(`FAIL: keymap missing ${need}`); process.exit(1); }
  if (byId('interrupt').bytes !== '\x1b') { console.log('FAIL: interrupt must send ESC'); process.exit(1); }
  if (byId('send').bytes !== '\r') { console.log('FAIL: send must be CR'); process.exit(1); }
  for (const id of ['interrupt', 'close']) if (!byId(id).guard) { console.log(`FAIL: ${id} must be guarded`); process.exit(1); }
  if (KEYMAP.some((c) => c.id === 'model')) { console.log('FAIL: /model is codex-specific and must not be in the core keymap'); process.exit(1); }
  console.log('keymap ok: universal intents (interrupt/close/send), ESC/CR bytes, guarded interrupt/close, no codex-specific entries');
}

// themes (pure logic, no browser): 4 built-ins + custom start_url round-trip.
{
  for (const t of ['clay', 'paper', 'slate', 'nocturne']) if (!THEMES[t]) { console.log(`FAIL: missing built-in theme ${t}`); process.exit(1); }
  const round = decodeTheme(encodeTheme({ bg: '#101010', surface: '#202020', accent: '#ccaa66', status: '#9cc97f' }));
  if (!round || round.accent !== '#ccaa66') { console.log('FAIL: custom theme start_url round-trip broken'); process.exit(1); }
  console.log('themes ok: 4 built-ins + custom round-trip');
}

if (!which('psmux')) skip('psmux not on PATH');
const exe = resolveExe(); if (!exe) skip('sapp-serve not built');
if (!(await portFree(PORT))) skip(`port ${PORT} busy`);

server = spawn(exe, ['--interface','127.0.0.1','--port',String(PORT),'--pick',PICK], { cwd: REPO, stdio:'ignore', windowsHide:true });
const dl = Date.now()+6000; let up=false;
while(Date.now()<dl){ if(!(await portFree(PORT))){up=true;break;} await new Promise(r=>setTimeout(r,150)); }
if(!up) fail('sapp-serve never listened');

browser = await chromium.launch({ headless:true }).catch(e=>fail(`chromium launch failed: ${e.message}`));
const page = await browser.newPage();
await page.goto(URL, { waitUntil:'domcontentloaded' });
await page.waitForFunction(() => window.__sapp && window.__sapp.term, null, { timeout: 8000 }).catch(()=>fail('page did not boot __sapp'));

// T10: font-zoom changes pixels but NOT cols/rows, and sends no resize frame.
await page.evaluate(() => { window.__resizeFrames = 0; const s = window.__sapp.session;
  const orig = s.sendResize.bind(s); s.sendResize = (c,r) => { window.__resizeFrames++; return orig(c,r); }; });
const before = await page.evaluate(() => ({ cols: window.__sapp.term.cols, rows: window.__sapp.term.rows, fs: window.__sapp.term.options.fontSize }));
await page.click('#zoom-in');
const after = await page.evaluate(() => ({ cols: window.__sapp.term.cols, rows: window.__sapp.term.rows, fs: window.__sapp.term.options.fontSize }));
const frames = await page.evaluate(() => window.__resizeFrames);
if (before.cols !== 80 || before.rows !== 24) fail(`T10: fixed geometry not 80x24 (got ${before.cols}x${before.rows})`);
if (after.cols !== before.cols || after.rows !== before.rows) fail('T10: zoom changed cols/rows');
if (after.fs <= before.fs) fail('T10: zoom did not increase font size (pixels)');
if (frames !== 0) fail(`T10: zoom sent ${frames} resize frame(s); must send 0`);
log('T10 ok: fixed 80x24, zoom is pixels-only, no resize frame');

// T5a: manifest is linked, served, and valid (standalone + icons).
const manifestHref = await page.evaluate(() => { const el = document.querySelector('link[rel="manifest"]'); return el ? el.getAttribute('href') : null; });
if (!manifestHref) fail('T5a: no <link rel=manifest>');
const mres = await page.request.get(new globalThis.URL(manifestHref, URL).href);
if (!mres.ok()) fail(`T5a: manifest not served (${mres.status()})`);
const man = await mres.json();
if (man.display !== 'standalone') fail('T5a: manifest.display must be standalone');
if (!Array.isArray(man.icons) || man.icons.length < 2) fail('T5a: manifest needs >=2 icons');
log('T5a ok: manifest linked + valid');

// T9: idle drops the WSS and does NOT auto-reconnect; Resume tap reconnects.
await page.goto(`${URL}/?idleMs=800`, { waitUntil: 'domcontentloaded' });
await page.waitForFunction(() => window.__sapp && window.__sapp.session, null, { timeout: 8000 });
await page.waitForFunction(() => /connected/i.test(document.getElementById('status').textContent), null, { timeout: 8000 });
const idled = await page.waitForFunction(() => window.__sapp.session.idle === true, null, { timeout: 4000 }).then(()=>true).catch(()=>false);
if (!idled) fail('T9: session did not idle-drop');
await page.waitForTimeout(1500); // must stay down (no auto-reconnect while idle)
const stillIdle = await page.evaluate(() => window.__sapp.session.idle === true && !window.__sapp.session.isOpen());
if (!stillIdle) fail('T9: session auto-reconnected while idle (must wait for Resume)');
await page.click('#ovbtn'); // Resume
const resumed = await page.waitForFunction(() => /connected/i.test(document.getElementById('status').textContent), null, { timeout: 8000 }).then(()=>true).catch(()=>false);
if (!resumed) fail('T9: Resume did not reconnect');
log('T9 ok: idle drops WSS, no auto-reconnect, Resume reconnects');

// Keybar: collapsed by default; toggling reveals keys; tapping ^C sends \x03.
await page.goto(URL, { waitUntil: 'domcontentloaded' });
await page.waitForFunction(() => window.__sapp, null, { timeout: 8000 });
await page.evaluate(() => { window.__sent = []; const s = window.__sapp.session;
  const orig = s.send.bind(s); s.send = (d) => { window.__sent.push(typeof d === 'string' ? d : '[bin]'); return orig(d); }; });
const collapsed = await page.evaluate(() => !document.getElementById('keybar').classList.contains('open'));
if (!collapsed) fail('keybar: must start collapsed (opt-in)');
await page.click('#keybar-toggle');
await page.click('[data-key="c-c"]');
const ctrlC = await page.evaluate(() => window.__sent.some((b) => b === '\x03'));
if (!ctrlC) fail('keybar: ^C did not send \\x03');
log('keybar ok: opt-in row, ^C sends \\x03');

// Command menu: fresh page + send spy.
await page.goto(URL, { waitUntil: 'domcontentloaded' });
await page.waitForFunction(() => window.__sapp, null, { timeout: 8000 });
await page.evaluate(() => { window.__sent = []; const s = window.__sapp.session;
  const orig = s.send.bind(s); s.send = (d) => { window.__sent.push(typeof d === 'string' ? d : '[bin]'); return orig(d); }; });
// T6: a single-guard command (Send) sends its exact bytes after one confirm.
await page.click('#cmd-menu-btn');
await page.click('[data-cmd="send"]');
await page.click('#confirm-yes');               // single confirm
const sentCR = await page.evaluate(() => window.__sent.includes('\r'));
if (!sentCR) fail('T6: Send did not send CR after confirm');
log('T6 ok: command sends exact keymap bytes (after confirm)');
// T7: a double-guard command (Interrupt) needs TWO confirms; nothing sent before.
await page.evaluate(() => { window.__sent = []; });
await page.click('#cmd-menu-btn');
await page.click('[data-cmd="interrupt"]');
if (await page.evaluate(() => window.__sent.length) !== 0) fail('T7: interrupt sent before confirmation');
await page.click('#confirm-yes');                // 1 of 2
if (await page.evaluate(() => window.__sent.length) !== 0) fail('T7: interrupt sent after only 1 of 2 confirms');
await page.click('#confirm-yes');                // 2 of 2
const sentEsc = await page.evaluate(() => window.__sent.some((b) => b === '\x1b'));
if (!sentEsc) fail('T7: interrupt did not send ESC after 2 confirms');
log('T7 ok: double-confirm gates the interrupt');

// theme via start_url: /?theme=slate applies slate's accent token.
await page.goto(`${URL}/?theme=slate`, { waitUntil: 'domcontentloaded' });
await page.waitForFunction(() => window.__sapp, null, { timeout: 8000 });
const accent = (await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue('--accent').trim())).toLowerCase();
if (accent !== THEMES.slate.accent.toLowerCase()) fail(`theme: ?theme=slate did not apply slate's accent (got ${accent}, want ${THEMES.slate.accent}) — is applyTheme(resolveTheme()) wired in main.js?`);
log(`theme ok: start_url theme applied (--accent=${accent})`);

// theme switcher: opening the panel and tapping a built-in swatch applies it.
await page.click('#theme-btn');
await page.click('.swatch[data-theme="nocturne"]');
const nAccent = (await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue('--accent').trim())).toLowerCase();
if (nAccent !== THEMES.nocturne.accent.toLowerCase()) fail(`theme switcher: nocturne swatch did not apply (got ${nAccent}, want ${THEMES.nocturne.accent})`);
log('theme switcher ok: built-in swatch applies');

// T5b: SW registers + activates, and its source bypasses /ws (the live socket).
const swReady = await page.evaluate(async () => {
  if (!('serviceWorker' in navigator)) return 'no-sw-api';
  const reg = await navigator.serviceWorker.ready.catch(() => null);
  return reg && reg.active ? 'active' : 'inactive';
});
if (swReady === 'no-sw-api') log('T5b skip: no SW API in this context');
else if (swReady !== 'active') fail(`T5b: service worker not active (${swReady})`);
else log('T5b ok: service worker active');
const swSrc = await (await page.request.get(new globalThis.URL('/sw.js', URL).href)).text();
if (!/\/ws/.test(swSrc)) fail('T5b: sw.js must reference /ws to bypass it');
log('T5b ok: sw references /ws bypass');

await browser.close();
try { server.kill(); } catch {}
log('PASS: pwa-test T10');
process.exit(0);

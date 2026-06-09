// Browser-level regression test for sapp-serve — the gap ttyd's headless tests
// never closed. Drives the REAL embedded xterm.js page in headless Chromium:
//   T1 the picker menu renders (no dead "Reconnecting…" frame),
//   T2 a real browser keystroke reaches the picker's Read-Host (creates a session),
//   T3 the server process stays alive (ttyd crashed here: 0xC0000374),
//   T4 the page auto-reconnects after the socket drops (iOS background/lost-Wi-Fi)
//      without a manual reload — the keyboard-flakiness regression.
//
// Self-contained: starts/stops its own sapp-serve on a dedicated port and cleans
// up its psmux test session. Exit 0 = pass or clean SKIP; non-zero = real failure.

import { chromium } from 'playwright';
import { spawn, execSync, execFileSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join, resolve } from 'node:path';
import net from 'node:net';

const __dirname = dirname(fileURLToPath(import.meta.url));
const REPO = resolve(__dirname, '..', '..');
const PORT = 7698; // off the default 7681 so a real `just up` is never disturbed
const URL = `http://127.0.0.1:${PORT}`;
const SESSION = 'sapptest-browser';
const PICK = join(REPO, 'scripts', 'psmux-pick.ps1');

const log = (...a) => console.log(...a);
const skip = (msg) => { log(`SKIP: ${msg}`); process.exit(0); };
const fail = (msg) => { log(`FAIL: ${msg}`); cleanup(); process.exit(1); };

function which(cmd) {
  try { execSync(process.platform === 'win32' ? `where ${cmd}` : `which ${cmd}`, { stdio: 'pipe' }); return true; }
  catch { return false; }
}
function portFree(port) {
  return new Promise((res) => {
    const s = net.createConnection({ host: '127.0.0.1', port }, () => { s.destroy(); res(false); });
    s.on('error', () => res(true));
  });
}
function resolveExe() {
  if (process.env.SAPP_SERVE_EXE && existsSync(process.env.SAPP_SERVE_EXE)) return process.env.SAPP_SERVE_EXE;
  if (which('sapp-serve')) return 'sapp-serve';
  const local = join(REPO, 'server', 'target', 'release', 'sapp-serve.exe');
  if (existsSync(local)) return local;
  return null;
}
function psmux(args) {
  try { return execFileSync('psmux', args, { encoding: 'utf8' }); } catch { return ''; }
}
function killSession() { try { execFileSync('psmux', ['kill-session', '-t', SESSION], { stdio: 'pipe' }); } catch {} }

let server;
function cleanup() {
  if (server && !server.killed) { try { server.kill(); } catch {} }
  killSession();
}

// ---- preconditions (skip cleanly, never fail, when the env can't run this) ----
if (!which('psmux')) skip('psmux not on PATH (run `just install`)');
const exe = resolveExe();
if (!exe) skip('sapp-serve not found (run `just install` or `just build`)');
if (!(await portFree(PORT))) skip(`port ${PORT} busy`);

killSession(); // sweep any leftover from a crashed run

// ---- start sapp-serve ----
server = spawn(exe, ['--interface', '127.0.0.1', '--port', String(PORT), '--pick', PICK], {
  cwd: REPO, stdio: 'ignore', windowsHide: true,
});
server.on('error', (e) => fail(`could not start sapp-serve: ${e.message}`));

// wait for the listener
const upDeadline = Date.now() + 6000;
let up = false;
while (Date.now() < upDeadline) {
  if (!(await portFree(PORT))) { up = true; break; }
  await new Promise((r) => setTimeout(r, 150));
}
if (!up) fail('sapp-serve never started listening');

// ---- drive the real page ----
const browser = await chromium.launch({ headless: true }).catch((e) => fail(`chromium launch failed (run \`npm --prefix tests/browser run setup\`): ${e.message}`));
const page = await browser.newPage();
const rows = async () => page.evaluate(() => document.querySelector('.xterm-rows')?.innerText ?? '');
const waitFor = async (re, ms = 6000) => {
  const t0 = Date.now();
  while (Date.now() - t0 < ms) { if (re.test(await rows())) return true; await page.waitForTimeout(150); }
  return false;
};

await page.goto(URL, { waitUntil: 'domcontentloaded' });

// T1: menu renders
if (!(await waitFor(/psmux sessions/))) { await browser.close(); fail('picker menu never rendered (T1)'); }
log('T1 ok: menu rendered');

// T2: keystroke reaches Read-Host -> creates a session
await page.keyboard.type('n');
await page.keyboard.press('Enter');
if (!(await waitFor(/new session name/))) { await browser.close(); fail('keystroke did not reach Read-Host (T2)'); }
await page.keyboard.type(SESSION);
await page.keyboard.press('Enter');

const sessDeadline = Date.now() + 6000;
let made = false;
while (Date.now() < sessDeadline) {
  if (psmux(['list-sessions', '-F', '#{session_name}']).split(/\r?\n/).includes(SESSION)) { made = true; break; }
  await new Promise((r) => setTimeout(r, 200));
}
if (!made) { await browser.close(); fail('session was not created by the browser keystrokes (T2)'); }
log('T2 ok: keystroke created session', SESSION);

// T4: the page reconnects on its own after the socket drops (the iOS background /
// lost-Wi-Fi / server-blip case) — no manual reload. Kill the server out from
// under the live page (this genuinely closes the ws), confirm the page enters a
// disconnected/reconnecting state, bring the server back on the same port, and
// confirm status returns to "connected" by itself. (Old code only printed
// "reload to reconnect" and stayed dead, silently dropping every keystroke.)
const statusNow = () => page.evaluate(() => (document.getElementById('status')?.textContent ?? '').trim());
const serverArgs = ['--interface', '127.0.0.1', '--port', String(PORT), '--pick', PICK];
server.kill();
const downDeadline = Date.now() + 6000;
while (Date.now() < downDeadline && !(await portFree(PORT))) { await new Promise((r) => setTimeout(r, 100)); }
const sawDrop = await page
  .waitForFunction(() => /reconnect|disconnect|offline/i.test(document.getElementById('status')?.textContent ?? ''), null, { timeout: 8000 })
  .then(() => true).catch(() => false);
if (!sawDrop) { const s = await statusNow(); await browser.close(); fail(`page never showed a disconnected state after the socket dropped (T4); status="${s}"`); }
server = spawn(exe, serverArgs, { cwd: REPO, stdio: 'ignore', windowsHide: true });
server.on('error', (e) => fail(`could not restart sapp-serve for the reconnect test: ${e.message}`));
const reupDeadline = Date.now() + 6000;
let reup = false;
while (Date.now() < reupDeadline) { if (!(await portFree(PORT))) { reup = true; break; } await new Promise((r) => setTimeout(r, 150)); }
if (!reup) { await browser.close(); fail('sapp-serve did not restart on the same port for the reconnect test (T4)'); }
const reconnected = await page
  .waitForFunction(() => /^connected$/i.test((document.getElementById('status')?.textContent ?? '').trim()), null, { timeout: 12000 })
  .then(() => true).catch(() => false);
await browser.close();
if (!reconnected) fail('page did not auto-reconnect after the socket dropped (T4) — it still needs a manual reload');
log('T4 ok: auto-reconnected after socket drop (no reload)');

// T3: server survived the whole session
await new Promise((r) => setTimeout(r, 400));
if (server.exitCode !== null) fail(`sapp-serve exited (code ${server.exitCode}) — the ttyd crash class (T3)`);
log('T3 ok: sapp-serve still alive');

cleanup();
log('PASS: browser flow works end-to-end');
process.exit(0);

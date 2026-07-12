import { spawn, type ChildProcess } from 'node:child_process';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import net from 'node:net';

import { claudeFixture, distDir, repoRoot } from './paths.js';

const host = '127.0.0.1';

export type StartedSappServe = {
  readonly stop: () => void;
};

type StartSappServeOptions = {
  readonly port: number;
  readonly cwd?: string;
  readonly xdgStateHome?: string;
  readonly xdgConfigHome?: string;
  /** Overrides $HOME for the child — the Files tab's default listing root. */
  readonly home?: string;
  /**
   * Path to a `--zellij` executable override. Pass a {@link fakeZellijFixture}
   * so terminal opens resolve to a live-session reattach (mode `attach:true`)
   * hermetically, without a real multiplexer on the box.
   */
  readonly zellij?: string;
};

export function resolveSappServeExe(): string | undefined {
  const exe = process.platform === 'win32' ? 'sapp-serve.exe' : 'sapp-serve';
  const explicit = process.env.SAPP_SERVE_EXE;
  if (explicit !== undefined && existsSync(explicit)) {
    return explicit;
  }

  const workspaceRelease = join(repoRoot, 'target', 'release', exe);
  return existsSync(workspaceRelease) ? workspaceRelease : undefined;
}

export function builtAppSkipReason(): string | undefined {
  if (resolveSappServeExe() === undefined) {
    return 'sapp-serve release exe not built';
  }
  if (!existsSync(join(distDir, 'index.html'))) {
    return 'crates/client/dist not built (run `just build-client`)';
  }
  return undefined;
}

export async function portFree(port: number): Promise<boolean> {
  return new Promise((resolvePort) => {
    const socket = net.createConnection({ host, port }, () => {
      socket.destroy();
      resolvePort(false);
    });
    socket.once('error', () => resolvePort(true));
  });
}

export async function startSappServe(options: StartSappServeOptions): Promise<StartedSappServe> {
  const exe = resolveSappServeExe();
  if (exe === undefined) {
    throw new Error('sapp-serve release exe not built');
  }
  if (!(await portFree(options.port))) {
    throw new Error(`port ${options.port} busy`);
  }

  // Hermetic tracked-agents state: sapp-serve's agents_store_path resolves via
  // dirs::state_dir(), which honors $XDG_STATE_HOME. Point it at a per-test
  // temp dir so browser runs never read or mutate the developer's real
  // agent-tracking state (~/.local/state/sapp-phone-app/agents.json). Callers
  // that need to pre-seed the store (e.g. a TrackedOnly fixture) pass their
  // own dir via options.xdgStateHome.
  const xdgStateHome =
    options.xdgStateHome ?? join(tmpdir(), `sapp-serve-state-${options.port}-${Date.now()}`);
  mkdirSync(xdgStateHome, { recursive: true });

  const xdgConfigHome =
    options.xdgConfigHome ?? join(tmpdir(), `sapp-serve-config-${options.port}-${Date.now()}`);
  mkdirSync(xdgConfigHome, { recursive: true });

  const args = ['--interface', host, '--port', String(options.port)];
  if (options.zellij !== undefined) {
    args.push('--zellij', options.zellij);
  }

  const child = spawn(exe, args, {
    cwd: options.cwd,
    env: {
      ...process.env,
      XDG_STATE_HOME: xdgStateHome,
      XDG_CONFIG_HOME: xdgConfigHome,
      ...(options.home === undefined ? {} : { HOME: options.home })
    },
    stdio: 'ignore',
    windowsHide: true
  });

  await waitForListening(child, options.port);

  return {
    stop: () => {
      if (!child.killed) {
        child.kill();
      }
    }
  };
}

const baseAgentRecord = {
  agent: 'claude',
  cwd: '/repo',
  started_at: '2026-07-01T09:00:00Z',
  last_seen: '2026-07-01T09:10:00Z',
  turn_count: 1,
  status: 'running',
  ended_at: null
} as const;

function seedAgentsStore(
  name: string,
  record: Record<string, unknown>,
  tmpPrefix: string
): string {
  const xdgStateHome = mkdtempSync(join(tmpdir(), tmpPrefix));
  const storeDir = join(xdgStateHome, 'sapp-phone-app');
  mkdirSync(storeDir, { recursive: true });
  writeFileSync(
    join(storeDir, 'agents.json'),
    JSON.stringify({ version: 1, sessions: { [name]: record } })
  );
  return xdgStateHome;
}

/**
 * A tracked-agents `agents.json` seeded with one record for `name` whose
 * hook-captured `transcript_path` points at the committed Claude fixture —
 * sapp-serve's `resolve_session_mode` resolves that to `Rich`. Returns the
 * temp `XDG_STATE_HOME` dir to pass to `startSappServe`.
 */
export function richSessionFixture(name: string): string {
  return seedAgentsStore(
    name,
    { ...baseAgentRecord, transcript_path: claudeFixture },
    'sapp-serve-rich-'
  );
}

/**
 * A tracked-agents `agents.json` seeded with one record for `name` and no
 * transcript anywhere — sapp-serve's `resolve_session_mode` resolves that
 * combination to `TrackedOnly`. Returns the temp `XDG_STATE_HOME` dir to
 * pass to `startSappServe`.
 */
export function trackedOnlySessionFixture(name: string): string {
  return seedAgentsStore(name, { ...baseAgentRecord }, 'sapp-serve-tracked-only-');
}

/**
 * A fake `zellij` executable that reports `live` as the running sessions
 * (`list-sessions`) and, on `attach <name>`, holds the PTY open by exec'ing
 * `cat`. sapp-serve then resolves any name in `live` to an `AttachSession`
 * plan and streams the `{"type":"mode","attach":true}` frame — the only way
 * to drive a live-session reattach without a real multiplexer on the box.
 * Returns the executable path to pass as `startSappServe({ zellij })`.
 */
export function fakeZellijFixture(live: readonly string[]): string {
  const dir = mkdtempSync(join(tmpdir(), 'sapp-serve-fakezellij-'));
  const exe = join(dir, 'zellij');
  // `list-sessions -n` output: one line per live session, name as the first
  // token; sapp-serve's parser keeps any line without an "EXITED" marker.
  const listLines = live.map((name) => `  printf '%s\\n' '${name} [Created 1m 0s ago]'`).join('\n');
  writeFileSync(
    exe,
    `#!/bin/sh
case "$1" in
list-sessions)
${listLines}
  ;;
attach)
  exec cat
  ;;
esac
`
  );
  chmodSync(exe, 0o755);
  return exe;
}

/**
 * A `tab_profiles.toml` with one active profile whose tabs are `tabs` —
 * returns the temp `XDG_CONFIG_HOME` dir to pass to `startSappServe`.
 */
export function activeTabProfileFixture(profileName: string, tabs: readonly string[]): string {
  const xdgConfigHome = mkdtempSync(join(tmpdir(), 'sapp-serve-tabprofiles-'));
  const dir = join(xdgConfigHome, 'sapp-phone-app');
  mkdirSync(dir, { recursive: true });
  const tabLines = tabs.map((t) => `"${t}"`).join(', ');
  writeFileSync(
    join(dir, 'tab_profiles.toml'),
    `active_profile = "${profileName}"\n\n[[profiles]]\nname = "${profileName}"\ntabs = [${tabLines}]\n`
  );
  return xdgConfigHome;
}

async function waitForListening(child: ChildProcess, port: number): Promise<void> {
  const deadline = Date.now() + 6_000;
  while (Date.now() < deadline) {
    if (child.exitCode !== null) {
      throw new Error(`sapp-serve exited before listening on ${port}`);
    }
    if (!(await portFree(port))) {
      return;
    }
    await new Promise<void>((resolveWait) => {
      setTimeout(resolveWait, 150);
    });
  }
  throw new Error('sapp-serve never listened');
}

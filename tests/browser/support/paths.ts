import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const supportDir = dirname(fileURLToPath(import.meta.url));

export const repoRoot = resolve(supportDir, '..', '..', '..');
export const clientDir = join(repoRoot, 'crates', 'client');
export const distDir = join(clientDir, 'dist');
export const claudeFixture = join(
  repoRoot,
  'crates',
  'server',
  'tests',
  'fixtures',
  'claude',
  'turn-bash-edit.ndjson'
);

import { readFileSync } from 'node:fs';

export type WebManifest = {
  readonly name: string;
  readonly shortName: string;
  readonly startUrl: string;
  readonly scope: string;
  readonly display: string;
  readonly displayOverride: readonly string[];
  readonly icons: readonly WebManifestIcon[];
};

export type WebManifestIcon = {
  readonly src: string;
  readonly sizes: string;
};

export function readWebManifest(path: string): WebManifest {
  const raw: unknown = JSON.parse(readFileSync(path, 'utf8'));
  return parseWebManifest(raw);
}

function parseWebManifest(value: unknown): WebManifest {
  const record = requireRecord(value, 'manifest');
  return {
    name: requireString(record, 'name'),
    shortName: requireString(record, 'short_name'),
    startUrl: requireString(record, 'start_url'),
    scope: requireString(record, 'scope'),
    display: requireString(record, 'display'),
    displayOverride: requireStringArray(readField(record, 'display_override'), 'display_override'),
    icons: requireIcons(readField(record, 'icons'))
  };
}

function requireIcons(value: unknown): readonly WebManifestIcon[] {
  if (!Array.isArray(value)) {
    throw new Error('manifest.icons must be an array');
  }
  return value.map((icon, index) => {
    const record = requireRecord(icon, `manifest.icons[${index}]`);
    return {
      src: requireString(record, 'src'),
      sizes: requireString(record, 'sizes')
    };
  });
}

function requireRecord(value: unknown, label: string): object {
  if (typeof value !== 'object' || value === null) {
    throw new Error(`${label} must be an object`);
  }
  return value;
}

function requireString(record: object, key: string): string {
  const value = readField(record, key);
  if (typeof value !== 'string') {
    throw new Error(`${key} must be a string`);
  }
  return value;
}

function readField(record: object, key: string): unknown {
  return Reflect.get(record, key);
}

function requireStringArray(value: unknown, key: string): readonly string[] {
  if (!Array.isArray(value) || value.some((item) => typeof item !== 'string')) {
    throw new Error(`${key} must be a string array`);
  }
  return value;
}

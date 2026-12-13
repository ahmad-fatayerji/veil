// `pnpm package:windows`: the release GPUI setup and its updater signature,
// built locally the way the release workflows build and sign them.
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { resolve } from 'node:path';
import { buildInstaller } from './build-gpui-installer.mjs';

const root = resolve(import.meta.dirname, '..');
const version =
  process.env.VEIL_RELEASE_VERSION ||
  JSON.parse(readFileSync(resolve(root, 'package.json'), 'utf8')).version;
process.env.VEIL_RELEASE_VERSION = version;
const { output } = buildInstaller({ preview: false });

const env = { ...process.env };
if (!env.TAURI_SIGNING_PRIVATE_KEY && !env.TAURI_SIGNING_PRIVATE_KEY_PATH) {
  const directory = resolve(homedir(), '.veil', 'release-signing');
  env.TAURI_SIGNING_PRIVATE_KEY_PATH = resolve(directory, 'veil.key');
  env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD = readFileSync(
    resolve(directory, 'password.txt'),
    'utf8',
  ).trim();
}
execFileSync(
  process.execPath,
  [
    resolve(root, 'apps/desktop/node_modules/@tauri-apps/cli/tauri.js'),
    'signer',
    'sign',
    '--app-version',
    version,
    output,
  ],
  { cwd: root, env, stdio: 'inherit', windowsHide: true },
);
console.log(`Signed ${output}`);

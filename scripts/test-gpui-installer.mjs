// Run the actual NSIS sections with compile-time redirects for registry and shortcut writes.
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { buildInstaller } from './build-gpui-installer.mjs';

const { output, binary, id, version } = buildInstaller();
execFileSync(
  'powershell.exe',
  [
    '-NoProfile',
    '-NonInteractive',
    '-File',
    fileURLToPath(new URL('../packaging/windows/test-preview.ps1', import.meta.url)),
    '-PreviewId',
    id,
    '-Installer',
    output,
    '-Binary',
    binary,
    '-Version',
    version,
  ],
  { windowsHide: true, stdio: 'inherit' },
);

// Unsigned, independent of the Tauri signing workflow during the GPUI transition.
// Builds veil, then veil-setup without a payload (uninstall.exe), then
// veil-setup carrying both (the setup). See apps/veil-setup.
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync, rmSync } from 'node:fs';
import { randomUUID } from 'node:crypto';
import { dirname, resolve, join } from 'node:path';
import { pathToFileURL } from 'node:url';

const root = resolve(import.meta.dirname, '..');
const run = (file, args, stdio = 'inherit', env = process.env) =>
  execFileSync(file, args, { cwd: root, windowsHide: true, encoding: 'utf8', stdio, env });

export function buildInstaller({ preview = true } = {}) {
  if (process.platform !== 'win32' || process.arch !== 'x64')
    throw new Error('Requires x64 Windows.');
  const metadata = JSON.parse(
    run('cargo', ['metadata', '--locked', '--format-version', '1', '--no-deps'], 'pipe'),
  );
  const version =
    process.env.VEIL_RELEASE_VERSION ||
    metadata.packages.find((pkg) => pkg.name === 'veil').version;
  if (!/^\d+\.\d+\.\d+(?:-beta\.\d+)?$/.test(version))
    throw new Error('Unsupported installer version.');
  if (!preview && version === '0.0.0')
    throw new Error('Use the isolated preview until the GPUI package is versioned.');
  const id = preview ? randomUUID() : null;
  const dir = join(metadata.target_directory, preview ? 'debug' : 'release');
  const output = join(
    dir,
    'bundle',
    'setup',
    preview ? 'Veil-preview.exe' : 'Veil_' + version + '_x64-setup.exe',
  );
  const binary = join(dir, 'veil.exe');
  const setup = join(dir, 'veil-setup.exe');
  const uninstaller = join(dir, 'setup-stage', 'uninstall.exe');
  const profile = preview ? [] : ['--release'];
  const env = { ...process.env };
  delete env.VEIL_SETUP_PREVIEW_ID;
  if (id) env.VEIL_SETUP_PREVIEW_ID = id;
  run('cargo', ['build', '-p', 'veil', '--locked', ...profile]);
  run('cargo', ['build', '-p', 'veil-setup', '--locked', ...profile], 'inherit', env);
  mkdirSync(dirname(uninstaller), { recursive: true });
  copyFileSync(setup, uninstaller);
  run(
    'cargo',
    ['build', '-p', 'veil-setup', '--locked', '--features', 'payload', ...profile],
    'inherit',
    {
      ...env,
      VEIL_SETUP_APP: binary,
      VEIL_SETUP_UNINSTALLER: uninstaller,
    },
  );
  mkdirSync(dirname(output), { recursive: true });
  rmSync(output, { force: true });
  copyFileSync(setup, output);
  return { output, version, binary, id };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const args = process.argv.slice(2);
  if (args.length && (args.length !== 1 || args[0] !== '--release'))
    throw new Error('Expected only --release or no arguments.');
  console.log(buildInstaller({ preview: !args.length }).output);
}

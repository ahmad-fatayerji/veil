// Unsigned, independent of the Tauri signing workflow during the GPUI transition.
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, statSync } from 'node:fs';
import { randomUUID } from 'node:crypto';
import { dirname, resolve, join } from 'node:path';
import { pathToFileURL } from 'node:url';

const root = resolve(import.meta.dirname, '..');
const run = (file, args, stdio = 'inherit') =>
  execFileSync(file, args, { cwd: root, windowsHide: true, encoding: 'utf8', stdio });

export function buildInstaller({ preview = true } = {}) {
  if (process.platform !== 'win32' || process.arch !== 'x64')
    throw new Error('Requires x64 Windows.');
  const metadata = JSON.parse(
    run('cargo', ['metadata', '--locked', '--format-version', '1', '--no-deps'], 'pipe'),
  );
  const { version } = metadata.packages.find((pkg) => pkg.name === 'veil');
  if (!/^\d+\.\d+\.\d+(?:-beta\.\d+)?$/.test(version))
    throw new Error('Unsupported installer version.');
  if (!preview && version === '0.0.0')
    throw new Error('Use the isolated preview until the GPUI package is versioned.');
  const cached = join(process.env.LOCALAPPDATA, 'tauri', 'NSIS', 'makensis.exe');
  const compiler = process.env.MAKENSIS || (existsSync(cached) ? cached : 'makensis.exe');
  const id = preview ? randomUUID() : null;
  const dir = join(metadata.target_directory, preview ? 'debug' : 'release');
  const output = join(
    dir,
    'bundle',
    'nsis',
    preview ? 'Veil-preview.exe' : 'Veil_' + version + '_x64-setup.exe',
  );
  const binary = join(dir, 'veil.exe');
  run('cargo', ['build', '-p', 'veil', '--locked', ...(!preview ? ['--release'] : [])]);
  mkdirSync(dirname(output), { recursive: true });
  run(compiler, [
    '/V2',
    '/WX',
    '/DVERSION=' + version,
    '/DNUMERIC_VERSION=' + version.split('-')[0],
    '/DSIZE_KIB=' + Math.ceil(statSync(binary).size / 1024),
    '/DBINARY=' + binary,
    '/DOUTPUT=' + output,
    ...(id ? ['/DPREVIEW_ID=' + id] : []),
    resolve(root, 'packaging/windows/veil.nsi'),
  ]);
  return { output, version, binary, id };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const args = process.argv.slice(2);
  if (args.length && (args.length !== 1 || args[0] !== '--release'))
    throw new Error('Expected only --release or no arguments.');
  console.log(buildInstaller({ preview: !args.length }).output);
}

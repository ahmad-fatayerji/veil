import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { assertNativeBuild, nativeBuildArtifact } from './native-build-artifact.mjs';
import { jsonVersions, verifyVersions } from './release-files.mjs';

const bytes = Buffer.from('test executable');
const setupBytes = Buffer.from('test setup');
const expected = {
  sourceSha: 'a'.repeat(40),
  version: '0.1.2',
  workflowRun: '123',
  workflowAttempt: '2',
};
const metadata = {
  ...expected,
  executable: 'veil-desktop.exe',
  platform: 'windows-x86_64',
  sha256: createHash('sha256').update(bytes).digest('hex'),
  installer: 'Veil_0.1.2_x64-setup.exe',
  installerSha256: createHash('sha256').update(setupBytes).digest('hex'),
};

test('native provenance accepts exact source and same-run retry builds', () => {
  assertNativeBuild(metadata, expected, bytes, setupBytes);
  assertNativeBuild({ ...metadata, workflowAttempt: '1' }, expected, bytes, setupBytes);
});

test('native provenance rejects mismatched identity, platform, executable and content', () => {
  for (const field of [
    'sourceSha',
    'version',
    'workflowRun',
    'workflowAttempt',
    'platform',
    'executable',
    'sha256',
    'installer',
    'installerSha256',
  ])
    assert.throws(() =>
      assertNativeBuild({ ...metadata, [field]: 'wrong' }, expected, bytes, setupBytes),
    );
  for (const workflowAttempt of ['0', '3', '1.5', undefined])
    assert.throws(() =>
      assertNativeBuild({ ...metadata, workflowAttempt }, expected, bytes, setupBytes),
    );
  const tampered = Buffer.from('tampered');
  assert.throws(() => assertNativeBuild(metadata, expected, tampered, setupBytes), /checksum/);
  assert.throws(
    () => assertNativeBuild(metadata, expected, Buffer.alloc(0), setupBytes),
    /checksum/,
  );
  assert.throws(() => assertNativeBuild(metadata, expected, bytes, tampered), /installer/);
  assert.throws(() => assertNativeBuild(metadata, expected, bytes, Buffer.alloc(0)), /installer/);
  assert.throws(() =>
    assertNativeBuild(metadata, { ...expected, workflowRun: undefined }, bytes, setupBytes),
  );
});

test('artifact transfer verifies files before restoring and refuses a missing executable', (t) => {
  const root = mkdtempSync(join(tmpdir(), 'veil-native-build-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  for (const file of [...jsonVersions, 'apps/desktop/src-tauri/Cargo.toml', 'Cargo.lock']) {
    mkdirSync(dirname(join(root, file)), { recursive: true });
    copyFileSync(file, join(root, file));
  }
  execFileSync('git', ['init', '--quiet'], { cwd: root });
  execFileSync(
    'git',
    [
      '-c',
      'user.name=Test',
      '-c',
      'user.email=test@example.invalid',
      'commit',
      '--quiet',
      '--allow-empty',
      '-m',
      'fixture',
    ],
    { cwd: root },
  );
  const env = { GITHUB_RUN_ID: '123', GITHUB_RUN_ATTEMPT: '1' };
  const binary = join(root, 'target/release/veil-desktop.exe');
  const artifact = join(root, 'target/native-build');
  mkdirSync(dirname(binary), { recursive: true });
  const gpui = join(root, 'target/release/veil.exe');
  const installerName = `Veil_${verifyVersions(root)}_x64-setup.exe`;
  const setup = join(root, 'target/release/bundle/setup', installerName);
  writeFileSync(binary, 'stale legacy executable');
  assert.throws(() => nativeBuildArtifact('create', artifact, root, env), /ENOENT/);
  writeFileSync(gpui, bytes);
  // The setup carries the executable, so it is part of the same handoff.
  assert.throws(() => nativeBuildArtifact('create', artifact, root, env), /ENOENT/);
  mkdirSync(dirname(setup), { recursive: true });
  writeFileSync(setup, setupBytes);
  nativeBuildArtifact('create', artifact, root, env);
  rmSync(gpui);
  rmSync(setup);
  nativeBuildArtifact('restore', artifact, root, { ...env, GITHUB_RUN_ATTEMPT: '2' });
  assert.deepEqual(readFileSync(binary), bytes);
  assert.deepEqual(readFileSync(setup), setupBytes);
  const savedMetadata = JSON.parse(readFileSync(join(artifact, 'native-build.json'), 'utf8'));
  assert.equal(savedMetadata.version, verifyVersions(root));
  writeFileSync(join(artifact, 'veil-desktop.exe'), 'tampered');
  assert.throws(() => nativeBuildArtifact('restore', artifact, root, env), /checksum/);
  assert.deepEqual(readFileSync(binary), bytes);
  writeFileSync(join(artifact, 'veil-desktop.exe'), bytes);
  writeFileSync(join(artifact, installerName), 'tampered');
  assert.throws(() => nativeBuildArtifact('restore', artifact, root, env), /installer/);
  assert.deepEqual(readFileSync(setup), setupBytes);
  rmSync(join(artifact, 'veil-desktop.exe'));
  assert.throws(() => nativeBuildArtifact('restore', artifact, root, env), /ENOENT/);
  assert.throws(() => nativeBuildArtifact('unknown', artifact, root, env), /Usage/);
});

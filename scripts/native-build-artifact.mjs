import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { verifyVersions } from './release-files.mjs';

const executable = 'veil-desktop.exe';
const installerName = (version) => `Veil_${version}_x64-setup.exe`;
const checksum = (bytes) => createHash('sha256').update(bytes).digest('hex');

export function assertNativeBuild(metadata, expected, bytes, installerBytes) {
  for (const field of ['sourceSha', 'version', 'workflowRun']) {
    if (!expected[field] || metadata[field] !== expected[field])
      throw new Error(`Native build ${field} mismatch.`);
  }
  // Re-running failed publication jobs reuses the successful build from this run.
  const attempt = Number(metadata.workflowAttempt);
  const currentAttempt = Number(expected.workflowAttempt);
  if (
    !Number.isSafeInteger(attempt) ||
    attempt < 1 ||
    !Number.isSafeInteger(currentAttempt) ||
    attempt > currentAttempt
  )
    throw new Error('Native build workflowAttempt mismatch.');
  if (metadata.executable !== executable || metadata.platform !== 'windows-x86_64')
    throw new Error('Unexpected native build executable or platform.');
  if (!bytes?.length || metadata.sha256 !== checksum(bytes))
    throw new Error('Native build checksum mismatch or empty executable.');
  if (metadata.installer !== installerName(expected.version))
    throw new Error('Unexpected native build installer name.');
  if (!installerBytes?.length || metadata.installerSha256 !== checksum(installerBytes))
    throw new Error('Native build installer checksum mismatch or empty installer.');
}

export function nativeBuildArtifact(command, directory, root = '.', environment = process.env) {
  const expected = {
    sourceSha: execFileSync('git', ['rev-parse', 'HEAD'], { cwd: root, encoding: 'utf8' }).trim(),
    version: verifyVersions(root),
    workflowRun: environment.GITHUB_RUN_ID,
    workflowAttempt: environment.GITHUB_RUN_ATTEMPT,
  };
  const artifactDirectory = resolve(root, directory);
  // Only the GPUI binary is a valid build input. It keeps the 1.x installed
  // filename, which the setup installs it under.
  const binary = resolve(root, 'target/release', command === 'create' ? 'veil.exe' : executable);
  // The GPUI setup (apps/veil-setup) embeds the executable, so it is built
  // in the same unsigned job and handed over with it.
  const installer = installerName(expected.version);
  const setup = resolve(root, 'target/release/bundle/setup', installer);
  if (command === 'create') {
    const bytes = readFileSync(binary);
    const installerBytes = readFileSync(setup);
    const metadata = {
      ...expected,
      executable,
      platform: 'windows-x86_64',
      sha256: checksum(bytes),
      installer,
      installerSha256: checksum(installerBytes),
    };
    assertNativeBuild(metadata, expected, bytes, installerBytes);
    mkdirSync(artifactDirectory, { recursive: true });
    copyFileSync(binary, resolve(artifactDirectory, executable));
    copyFileSync(setup, resolve(artifactDirectory, installer));
    writeFileSync(
      resolve(artifactDirectory, 'native-build.json'),
      `${JSON.stringify(metadata, null, 2)}\n`,
    );
  } else if (command === 'restore') {
    const source = resolve(artifactDirectory, executable);
    if (!statSync(source).isFile()) throw new Error('Missing native build executable.');
    const sourceInstaller = resolve(artifactDirectory, installer);
    const metadata = JSON.parse(
      readFileSync(resolve(artifactDirectory, 'native-build.json'), 'utf8'),
    );
    assertNativeBuild(metadata, expected, readFileSync(source), readFileSync(sourceInstaller));
    mkdirSync(resolve(root, 'target/release'), { recursive: true });
    copyFileSync(source, binary);
    mkdirSync(dirname(setup), { recursive: true });
    copyFileSync(sourceInstaller, setup);
  } else {
    throw new Error('Usage: native-build-artifact.mjs create|restore <artifact-directory>');
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  nativeBuildArtifact(process.argv[2], process.argv[3]);
  console.log('Native build provenance verified.');
}

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { cp, link, mkdir, mkdtemp, open, rename, rm, symlink, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { verifyReceipts } from '../acceptance/receipts.mjs';
import { snapshot, verify } from '../artifacts/manifest.mjs';
import { readPE } from '../artifacts/pe.mjs';
import { readJson } from '../input.mjs';
import { makePE } from './fixtures/pe.mjs';

const root = fileURLToPath(new URL('../../target/', import.meta.url));
const cli = fileURLToPath(new URL('../artifacts/cli.mjs', import.meta.url));
const build = 'pr-23.1';
const plan = {
  schema: 'nativekit.plan/v1',
  files: [
    { id: 'setup', path: 'setup.exe', pe: { machine: 'x86', subsystem: 'gui' } },
    { id: 'app', path: 'bin/Example.exe', pe: { machine: 'x64', subsystem: 'gui' } },
    { id: 'worker', path: 'bin/helper.exe', pe: { machine: 'x64', subsystem: 'console' } },
    { id: 'data', path: 'bin/资源.bin' },
  ],
};

async function example(t) {
  await mkdir(root, { recursive: true });
  const base = await mkdtemp(join(root, 'artifact test-'));
  t.after(() => rm(base, { recursive: true, force: true }));
  const staged = join(base, 'source');
  const delivered = join(base, 'delivery');
  await mkdir(join(staged, 'bin'), { recursive: true });
  for (const { path, pe } of plan.files) {
    await writeFile(join(staged, path), pe ? makePE(pe) : Buffer.alloc(300001, 42));
  }
  await cp(staged, delivered, { recursive: true });
  return { base, staged, delivered, manifest: await snapshot(staged, plan, build) };
}

function failed(result, code, id) {
  assert.equal(result.status, 'failed');
  assert.equal(result.code, code);
  assert.equal(result.id, id);
  assert.ok(!Object.hasOwn(result, 'files'));
  assert.ok(!JSON.stringify(result).includes('Example.exe'));
}

test('seals a mixed inventory and verifies an independently copied tree without publishing paths', async t => {
  const { staged, delivered, manifest } = await example(t);
  assert.deepEqual(await snapshot(staged, plan, build), manifest);
  assert.equal(manifest.schema, 'nativekit.manifest/v1');
  assert.equal(manifest.files[0].pe.format, 'PE32');
  assert.equal(manifest.files[2].pe.format, 'PE32+');
  assert.equal(manifest.files[3].bytes, 300001);
  assert.equal(manifest.files[3].sha256, createHash('sha256').update(Buffer.alloc(300001, 42)).digest('hex'));
  assert.deepEqual(await verify(delivered, manifest, build), {
    schema: 'nativekit.receipt/v1', kind: 'artifacts', build, status: 'passed', code: 'ok',
    files: manifest.files.map(({ path, ...file }) => file),
  });
  failed(await verify(delivered, manifest, 'other'), 'build_mismatch');
  failed(await verify(delivered, plan, build), 'invalid_input');
});

test('fails on a single changed byte, an appended byte, a changed role or an invalid header', async t => {
  const { delivered, manifest } = await example(t);
  const app = join(delivered, plan.files[1].path);
  const bytes = makePE();
  bytes[999] ^= 1;
  await writeFile(app, bytes);
  failed(await verify(delivered, manifest, build), 'digest_mismatch', 'app');
  await writeFile(app, Buffer.concat([bytes, Buffer.of(0)]));
  failed(await verify(delivered, manifest, build), 'size_mismatch', 'app');
  await writeFile(app, makePE({ subsystem: 'console' }));
  failed(await verify(delivered, manifest, build), 'role_mismatch', 'app');
  await writeFile(app, Buffer.alloc(bytes.length));
  failed(await verify(delivered, manifest, build), 'invalid_pe', 'app');
  await assert.rejects(snapshot(delivered, plan, build), { code: 'invalid_pe' });
});

test('rejects unexpected files, extra directories and incomplete inventories', async t => {
  const { delivered, manifest } = await example(t);
  const extra = join(delivered, 'extra');
  await writeFile(extra, '');
  failed(await verify(delivered, manifest, build), 'inventory_mismatch');
  await rm(extra);
  await mkdir(extra);
  failed(await verify(delivered, manifest, build), 'inventory_mismatch');
  await rm(extra, { recursive: true });
  await rm(join(delivered, 'bin', 'Example.exe'));
  failed(await verify(delivered, manifest, build), 'inventory_mismatch');
});

test('rejects hard links, directory redirects, and linked roots', async t => {
  const { base, staged, delivered, manifest } = await example(t);
  const file = join(delivered, 'setup.exe');
  await rm(file);
  await link(join(staged, 'setup.exe'), file);
  failed(await verify(delivered, manifest, build), 'unsafe_entry', 'setup');
  await rm(file);
  await rename(join(delivered, 'bin'), join(base, 'original'));
  const type = process.platform === 'win32' ? 'junction' : 'dir';
  await symlink(join(base, 'original'), join(delivered, 'bin'), type);
  failed(await verify(delivered, manifest, build), 'unsafe_entry');
  await symlink(staged, join(base, 'redirect'), type);
  failed(await verify(join(base, 'redirect'), manifest, build), 'unsafe_entry');
});

test('rejects nonportable or conflicting names and malformed manifests before touching files', async () => {
  const absent = join(root, 'nonexistent');
  const invalid = [
    [], [{ id: 'invalid id', path: 'app' }], [{ ...plan.files[0], ignore: true }],
    [{ id: 'one', path: 'foo' }, { id: 'one', path: 'bar' }],
    [{ id: 'one', path: 'foo' }, { id: 'two', path: 'FOO' }],
    [{ id: 'one', path: 'foo' }, { id: 'two', path: 'foo/bar' }],
    [{ id: 'one', path: 'Foo/a' }, { id: 'two', path: 'foo/b' }],
    [{ id: 'one', path: 'foo', pe: { machine: 'x64', subsystem: 'unknown' } }],
  ];
  for (const path of ['..', './x', '../a', 'bin/../x', '/tmp/a', 'C:/a', 'a\\b', 'a//b',
    'bin/', 'x:y', 'nul.txt', 'COM¹', 'lpt1 ', 'x.', 'x\0', '\ud800', 'x/'.repeat(33) + 'a']) {
    invalid.push([{ id: 'a', path }]);
  }
  for (const files of invalid) {
    await assert.rejects(snapshot(absent, { ...plan, files }, build), { code: 'invalid_input' });
  }
  const data = { schema: 'nativekit.manifest/v1', build };
  const valid = { id: 'one', path: 'file', bytes: 0, sha256: 'a'.repeat(64) };
  for (const patch of [{ bytes: -1 }, { bytes: 0.5 }, { sha256: 'bad' }, { sha256: null }, { pe: null }]) {
    failed(await verify(absent, { ...data, files: [{ ...valid, ...patch }] }, build), 'invalid_input');
  }
  failed(await verify(absent, { ...data, files: [valid] }, build), 'io_error');
});

test('rejects Unicode case collisions in file and directory names before reading either tree', async () => {
  const absent = join(root, 'nonexistent');
  for (const paths of [
    ['straße', 'STRAẞE'], ['ß', 'SS'], ['ßẞ', 'SSß'], ['İ', 'i\u0307'],
    ['bin/Maße/report', 'bin/MAẞE/different'], ['Maße', 'MAẞE/data'], ['Maße/data', 'MAẞE'],
  ]) {
    const files = paths.map((path, i) => ({ id: String(i), path }));
    await assert.rejects(snapshot(absent, { ...plan, files }, build), { code: 'invalid_input' });
    const sealed = files.map(file => ({ ...file, bytes: 0, sha256: 'a'.repeat(64) }));
    failed(await verify(absent, { schema: 'nativekit.manifest/v1', build, files: sealed }, build), 'invalid_input');
  }
});

test('uses original NFC spellings when matching a valid Unicode inventory', async t => {
  await mkdir(root, { recursive: true });
  const dir = await mkdtemp(join(root, 'case test-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const paths = ['目录/Maße', '目录/Maße-2', '另一个目录/MAẞE'];
  const files = paths.map((path, i) => ({ id: String(i), path }));
  for (const parent of ['目录', '另一个目录']) await mkdir(join(dir, parent));
  for (const path of paths) await writeFile(join(dir, path), 'same bytes');
  const manifest = await snapshot(dir, { ...plan, files }, build);
  assert.deepEqual(manifest.files.map(file => file.path), paths);
  assert.equal((await verify(dir, manifest, build)).status, 'passed');
  manifest.files[0].path = '目录/MAẞE';
  failed(await verify(dir, manifest, build), 'inventory_mismatch');
});

test('CLI emits one JSON document, never runs the input, and returns nonzero on failure', async t => {
  const { base, staged, delivered, manifest } = await example(t);
  const input = join(base, 'private spec.json');
  const invoke = (action, dir, code) => {
    const result = spawnSync(process.execPath, [cli, action, build, dir, input], { encoding: 'utf8' });
    assert.equal(result.status, code, result.stderr);
    assert.equal(result.stderr, '');
    assert.ok(!result.stdout.includes(base));
    return JSON.parse(result.stdout);
  };
  await writeFile(input, JSON.stringify(plan));
  assert.deepEqual(invoke('snapshot', staged, 0), manifest);
  await writeFile(input, JSON.stringify(manifest));
  assert.deepEqual(invoke('verify', delivered, 0), await verify(delivered, manifest, build));
  await writeFile(join(delivered, 'setup.exe'), 'x');
  failed(invoke('verify', delivered, 1), 'size_mismatch', 'setup');
  await writeFile(input, '{broken');
  failed(invoke('verify', delivered, 1), 'invalid_input');
  await rm(input);
  failed(invoke('snapshot', staged, 1), 'io_error');
});

// Pass a real verification result through the other runtime as JSON on stdin.
if (process.platform === 'win32') {
  test('binds a native observation to only the selected file in the same successful build', async t => {
    const { base, delivered, manifest } = await example(t);
    const checked = await verify(delivered, manifest, build);
    const script = fileURLToPath(new URL('./fixtures/receipt.ps1', import.meta.url));
    const run = spawnSync('pwsh.exe', ['-NoProfile', '-NonInteractive', '-File', script], {
      encoding: 'utf8', input: JSON.stringify(checked), timeout: 30000,
    });
    assert.equal(run.status, 0, run.stderr);
    const log = join(base, 'observations.jsonl');
    await writeFile(log, run.stdout);
    const receipts = await readJson(log, 'jsonl');
    assert.equal(receipts.length, 4);
    const [timeout, window, shutdown, mismatch] = receipts;
    assert.deepEqual(timeout, {
      schema: 'nativekit.receipt/v1', kind: 'acceptance', build, id: 'window',
      status: 'failed', code: 'timeout', artifactId: 'setup',
      artifactSha256: manifest.files[0].sha256,
    });
    const expected = { build, artifactId: 'setup', checks: ['window', 'shutdown'] };
    assert.equal(verifyReceipts(expected, checked, [window, shutdown]).status, 'passed');
    assert.equal(verifyReceipts(expected, checked, [timeout, shutdown]).code, 'check_failed');
    assert.equal(mismatch.code, 'exit_code_mismatch');
    assert.equal(verifyReceipts(expected, checked, [window, mismatch]).code, 'check_failed');
  });
}

// Inspect existing system binaries read-only. These examples are never launched.
if (process.platform === 'win32' && process.arch === 'x64') {
  test('recognizes actual x64 and x86 Windows executables', async () => {
    for (const [name, machine, subsystem] of [
      ['System32/notepad.exe', 'x64', 'gui'],
      ['System32/cmd.exe', 'x64', 'console'],
      ['SysWOW64/cmd.exe', 'x86', 'console'],
    ]) {
      const file = await open(join(process.env.SystemRoot, name), 'r');
      try {
        const actual = await readPE(file, (await file.stat()).size);
        assert.equal(actual.machine, machine);
        assert.equal(actual.subsystem, subsystem);
      } finally {
        await file.close();
      }
    }
  });
}

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { verifyReceipts } from '../acceptance/receipts.mjs';

const build = 'build.42';
const expected = { build, artifactId: 'setup', checks: ['window', 'shutdown'] };
const passed = { schema: 'nativekit.receipt/v1', build, status: 'passed', code: 'ok' };
const sha256 = 'a'.repeat(64);
const files = [{ id: 'setup', bytes: 100, sha256 }, { id: 'copy', bytes: 100, sha256 }];
const artifacts = { ...passed, kind: 'artifacts', files };
const [ready, exit] = expected.checks.map(id => ({
  ...passed, kind: 'acceptance', id, artifactId: 'setup', artifactSha256: sha256,
}));
const summary = { ...passed, kind: 'summary', ...expected, artifactSha256: sha256 };

function failed(result, code, expectedBuild = build) {
  assert.deepEqual(result, {
    schema: passed.schema, kind: 'summary', build: expectedBuild, status: 'failed', code,
  });
}

test('requires an exact, independently declared set of checks in any arrival order', () => {
  assert.deepEqual(verifyReceipts(expected, artifacts, [exit, ready]), summary);
  for (const items of [[], [ready], [ready, ready], [ready, exit, exit],
    [ready, { ...exit, id: 'Shutdown' }], [ready, { ...exit, id: 'other' }]]) {
    failed(verifyReceipts(expected, artifacts, items), 'checks_mismatch');
  }
  for (const checks of [[], ['window', 'window'], ['bad id'], [null], new Array(1), Array(4097)]) {
    failed(verifyReceipts({ ...expected, checks }, artifacts, [ready, exit]), 'invalid_input');
  }
  failed(verifyReceipts({ ...expected, build: '/private/path' }, artifacts, []), 'invalid_input', null);
});

test('locks every check to the expected build, file ID and verified digest', () => {
  const other = 'b'.repeat(64);
  failed(verifyReceipts(expected, { ...artifacts, build: 'build.43' }, [ready, exit]), 'build_mismatch');
  failed(verifyReceipts({ ...expected, artifactId: 'missing' }, artifacts, [ready, exit]), 'artifact_mismatch');
  for (const [patch, code] of [
    [{ build: 'Build.42' }, 'build_mismatch'],
    [{ artifactId: 'copy' }, 'artifact_mismatch'], // Even identical bytes have distinct roles.
    [{ artifactSha256: other }, 'digest_mismatch'],
    [{ status: 'failed', code: 'exit_code_mismatch' }, 'check_failed'],
    [{ status: 'skipped' }, 'check_failed'],
    [{ code: 'timeout' }, 'check_failed'],
  ]) failed(verifyReceipts(expected, artifacts, [ready, { ...exit, ...patch }]), code);
  const different = [ready, exit].map(item => ({ ...item, artifactSha256: other }));
  failed(verifyReceipts(expected, artifacts, different), 'digest_mismatch');
});

test('malformed, unbound or failed evidence never yields a partial summary', () => {
  const { artifactId, artifactSha256, ...unbound } = exit;
  for (const item of [null, summary, unbound, { ...exit, schema: 'nativekit.receipt/v2' },
    { ...exit, artifactSha256: 'A'.repeat(64) }, { ...exit, privatePath: '/private/path' },
    Object.create(exit)]) {
    failed(verifyReceipts(expected, artifacts, [ready, item]), 'invalid_input');
  }
  for (const invalid of [[], [...files, files[0]], [null], [{ ...files[0], bytes: -1 }],
    [{ ...files[0], sha256: 'broken' }], [files[0], { ...files[1], pe: null }]]) {
    failed(verifyReceipts(expected, { ...artifacts, files: invalid }, [ready, exit]), 'invalid_input');
  }
  const failure = { ...passed, kind: 'artifacts', status: 'failed', code: 'size_mismatch', id: 'setup' };
  failed(verifyReceipts(expected, failure, [ready, exit]), 'check_failed');
});

test('CLI reads UTF-8 JSON lines and reports errors without publishing paths or input text', async t => {
  const root = fileURLToPath(new URL('../../target/', import.meta.url));
  await mkdir(root, { recursive: true });
  const dir = await mkdtemp(join(root, 'receipt test-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const cli = fileURLToPath(new URL('../acceptance/cli.mjs', import.meta.url));
  const inventory = join(dir, 'files.json');
  const input = join(dir, 'private checks.jsonl');
  const run = status => {
    const result = spawnSync(process.execPath, [cli, build, 'setup', inventory, input, ...expected.checks],
      { encoding: 'utf8' });
    assert.equal(result.status, status, result.stderr);
    assert.equal(result.stderr, '');
    return JSON.parse(result.stdout);
  };
  await writeFile(inventory, JSON.stringify(artifacts, null, 2));
  failed(run(1), 'io_error');
  const lines = [ready, exit].map(item => JSON.stringify(item));
  await writeFile(input, '\ufeff' + lines.join('\r\n') + '\r\n');
  assert.deepEqual(run(0), summary);
  await writeFile(input, lines[0]);
  failed(run(1), 'checks_mismatch');
  const duplicate = lines.join('\n').replace('"status":', '"status":"failed","status":');
  for (const invalid of [lines.join('\n\n'), duplicate, 'private text', Buffer.of(255),
    '{}\n'.repeat(4097), Buffer.alloc(8 * 1024 * 1024 + 1, 32)]) {
    await writeFile(input, invalid);
    failed(run(1), 'invalid_input');
  }
});

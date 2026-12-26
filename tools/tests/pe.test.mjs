import assert from 'node:assert/strict';
import { mkdir, mkdtemp, open, rm, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { inspectPE, readPE } from '../artifacts/pe.mjs';
import { makePE } from './fixtures/pe.mjs';

const invalid = { message: 'Invalid or unsupported PE executable header.' };

// Simulate short positional reads, including EOF partway through a field.
function reader(bytes) {
  return {
    total: 0,
    async read(target, offset, length, position) {
      assert.ok(position >= 0 && position + length <= 0x200);
      const count = Math.min(length, 7, Math.max(0, bytes.length - position));
      if (count) bytes.copy(target, offset, position, position + count);
      this.total += count;
      return { bytesRead: count };
    },
  };
}

test('identifies executable roles in subviews and bounded short reads', async () => {
  for (const machine of ['x86', 'x64', 'arm64']) {
    for (const subsystem of ['gui', 'console']) {
      const bytes = makePE({ machine, subsystem });
      const expected = { machine, format: machine === 'x86' ? 'PE32' : 'PE32+', subsystem };
      const view = new Uint8Array(bytes.length + 7);
      view.set(bytes, 7);
      assert.deepEqual(inspectPE(view.subarray(7)), expected);
      const handle = reader(bytes);
      assert.deepEqual(await readPE(handle, bytes.length), expected);
      assert.ok(handle.total <= 200);
    }
  }
});

test('reads a real handle without closing or moving its cursor', async (t) => {
  const root = fileURLToPath(new URL('../../target/', import.meta.url));
  await mkdir(root, { recursive: true });
  const dir = await mkdtemp(join(root, 'pe-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const path = join(dir, 'fixture.bin');
  const bytes = makePE();
  await writeFile(path, bytes);
  const file = await open(path, 'r');
  try {
    const byte = Buffer.alloc(1);
    await file.read(byte);
    assert.deepEqual(await readPE(file, (await file.stat()).size), inspectPE(bytes));
    await file.read(byte);
    assert.equal(byte.toString(), 'Z');
  } finally {
    await file.close();
  }
});

test('rejects truncated headers and short reads despite an outdated size', async () => {
  const bytes = makePE();
  for (const size of [0, 63, 0x80 + 23, 0x98 + 111, 0x98 + 239, 0x1af, 511]) {
    const part = bytes.subarray(0, size);
    assert.throws(() => inspectPE(part), invalid);
    await assert.rejects(readPE(reader(part), size), invalid);
  }
  for (const size of [63, 0x80 + 23, 0x98 + 111]) {
    await assert.rejects(readPE(reader(bytes.subarray(0, size)), bytes.length), invalid);
  }
});

test('rejects malformed signatures, offsets, widths, image flags and subsystems', async () => {
  const pe = 0x80;
  const opt = pe + 24;
  for (const [name, offset, value, width = 2] of [
    ['DOS signature', 0, 0],
    ['overlap with DOS', 0x3c, 60, 4],
    ['offset past EOF', 0x3c, 1020, 4],
    ['negative offset', 0x3c, 0xffffffff, 4],
    ['PE signature', pe + 2, 1],
    ['unknown machine', pe + 4, 0xffff],
    ['x86 with PE32+', pe + 4, 0x14c],
    ['empty section table', pe + 6, 0],
    ['section count', pe + 6, 97],
    ['short optional header', pe + 20, 70],
    ['oversized optional header', pe + 20, 0xffff],
    ['not executable', pe + 22, 0],
    ['DLL', pe + 22, 0x2002],
    ['ROM', opt, 0x107],
    ['x64 with PE32', opt, 0x10b],
    ['section table outside headers', opt + 60, 400, 4],
    ['headers past EOF', opt + 60, 1025, 4],
    ['unsupported subsystem', opt + 68, 1],
    ['data directories overflow', opt + 108, 17, 4],
  ]) {
    const bytes = makePE();
    bytes.writeUIntLE(value, offset, width);
    assert.throws(() => inspectPE(bytes), invalid, name);
    await assert.rejects(readPE(reader(bytes), bytes.length), invalid, name);
  }
});

test('invalid arguments and underlying errors do not disclose input', async () => {
  for (const input of [null, 'private-path', Buffer.from('private-content')]) {
    assert.throws(() => inspectPE(input), invalid);
  }
  const broken = { read() { throw new Error('private-path'); } };
  for (const size of [null, -1, 1.5, Infinity, Number.MAX_SAFE_INTEGER + 1, 1024]) {
    await assert.rejects(readPE(broken, size), invalid);
  }
});

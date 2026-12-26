import { createHash } from 'node:crypto';
import { constants } from 'node:fs';
import { lstat, open, opendir } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { readPE } from './pe.mjs';

const PLAN = 'nativekit.plan/v1';
const MANIFEST = 'nativekit.manifest/v1';
const token = /^[a-zA-Z0-9][a-zA-Z0-9._+-]{0,127}$/;
const validToken = s => typeof s === 'string' && token.test(s);
const isDigest = s => typeof s === 'string' && /^[0-9a-f]{64}$/.test(s);
const statOptions = { bigint: true };

class CheckError extends Error {
  constructor(code, id) {
    super(code);
    this.code = code;
    this.id = id;
  }
}

function requireCheck(ok, code = 'invalid_input', id) {
  if (!ok) throw new CheckError(code, id);
}

function fields(value, required, optional = []) {
  requireCheck(value && typeof value === 'object' && !Array.isArray(value) &&
    required.every(key => Object.hasOwn(value, key)) &&
    Object.keys(value).every(key => required.includes(key) || optional.includes(key)));
}

// Paths are relative, portable names, never expressions or archive extraction rules.
function components(path) {
  requireCheck(typeof path === 'string' && path.isWellFormed() &&
    path === path.normalize('NFC') && Buffer.byteLength(path) <= 1024);
  const parts = path.split('/');
  const device = /^(?:con|prn|aux|nul|conin\$|conout\$|(?:com|lpt)[0-9¹²³]) *(?:\.|$)/i;
  requireCheck(parts.length <= 32 && parts.every(part => part &&
    !/[\x00-\x1f\x7f\\:*?"<>|]|[. ]$/.test(part) && !device.test(part)));
  return parts;
}

function validate(document, build, sealed) {
  requireCheck(validToken(build));
  fields(document, sealed ? ['schema', 'build', 'files'] : ['schema', 'files']);
  requireCheck(document.schema === (sealed ? MANIFEST : PLAN));
  if (sealed) requireCheck(document.build === build, 'build_mismatch');
  const files = document.files;
  requireCheck(Array.isArray(files) && files.length >= 1 && files.length <= 4096);
  const ids = new Set();
  const names = new Set();
  const directories = new Set();
  for (const file of files) {
    fields(file, sealed ? ['id', 'path', 'bytes', 'sha256'] : ['id', 'path'], ['pe']);
    requireCheck(validToken(file.id) && !ids.has(file.id));
    ids.add(file.id);
    const parts = components(file.path);
    for (let i = 1; i < parts.length; ++i) {
      const parent = parts.slice(0, i).join('/');
      if (directories.has(parent)) continue;
      directories.add(parent);
      requireCheck(!names.has(parent.toUpperCase()));
      names.add(parent.toUpperCase());
    }
    requireCheck(!names.has(file.path.toUpperCase()));
    names.add(file.path.toUpperCase());
    if (sealed) {
      requireCheck(Number.isSafeInteger(file.bytes) && file.bytes >= 0 && isDigest(file.sha256));
    }
    if (Object.hasOwn(file, 'pe')) {
      fields(file.pe, sealed ? ['machine', 'subsystem', 'format'] : ['machine', 'subsystem']);
      requireCheck(['x86', 'x64', 'arm64'].includes(file.pe.machine) &&
        ['gui', 'console'].includes(file.pe.subsystem));
      if (sealed) requireCheck(file.pe.format === (file.pe.machine === 'x86' ? 'PE32' : 'PE32+'));
    }
  }
  return directories;
}

// Walk only declared directories. Callers supply a trusted, quiescent staging
// tree. These checks cannot isolate a tree writable by a concurrent adversary.
async function inventory(root, files, directories) {
  requireCheck((await lstat(root)).isDirectory(), 'unsafe_entry');
  const remaining = new Set(files.map(f => f.path));
  async function visit(parent) {
    for await (const entry of await opendir(join(root, parent))) {
      const name = (parent + entry.name).normalize('NFC');
      requireCheck(!entry.isSymbolicLink(), 'unsafe_entry');
      if (entry.isDirectory()) {
        requireCheck(directories.delete(name), 'inventory_mismatch');
        await visit(name + '/');
      } else {
        requireCheck(entry.isFile(), 'unsafe_entry');
        requireCheck(remaining.delete(name), 'inventory_mismatch');
      }
    }
  }
  await visit('');
  requireCheck(remaining.size === 0 && directories.size === 0, 'inventory_mismatch');
}

function sameFile(before, after) {
  return after.isFile() && after.nlink === 1n &&
    ['dev', 'ino', 'size', 'mtimeNs', 'ctimeNs'].every(key => before[key] === after[key]);
}

async function inspect(root, file, sealed, buffer) {
  const path = join(root, file.path);
  const before = await lstat(path, statOptions);
  const { id } = file;
  const bytes = Number(before.size);
  requireCheck(before.isFile() && before.nlink === 1n, 'unsafe_entry', id);
  requireCheck(Number.isSafeInteger(bytes), 'file_too_large', id);
  if (sealed) requireCheck(bytes === file.bytes, 'size_mismatch', id);
  const handle = await open(path, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0) |
    (constants.O_NONBLOCK ?? 0));
  try {
    requireCheck(sameFile(before, await handle.stat(statOptions)), 'file_changed', id);
    let pe;
    if (file.pe) {
      try {
        pe = await readPE(handle, bytes);
      } catch {
        throw new CheckError('invalid_pe', id);
      }
      requireCheck(pe.machine === file.pe.machine && pe.subsystem === file.pe.subsystem,
        'role_mismatch', id);
    }
    const hash = createHash('sha256');
    for (let pos = 0; pos < bytes;) {
      const { bytesRead } = await handle.read(buffer, 0, Math.min(buffer.length, bytes - pos), pos);
      requireCheck(bytesRead > 0, 'file_changed', id);
      hash.update(buffer.subarray(0, bytesRead));
      pos += bytesRead;
    }
    requireCheck(sameFile(before, await handle.stat(statOptions)) &&
      sameFile(before, await lstat(path, statOptions)), 'file_changed', id);
    const sha256 = hash.digest('hex');
    if (sealed) requireCheck(sha256 === file.sha256, 'digest_mismatch', id);
    return { id, bytes, sha256, ...(pe && { pe }) };
  } finally {
    await handle.close();
  }
}

async function scan(directory, document, build, sealed) {
  requireCheck(typeof directory === 'string' && directory.length > 0);
  const root = resolve(directory);
  const directories = validate(document, build, sealed);
  await inventory(root, document.files, directories);
  const results = [];
  const buffer = Buffer.alloc(128 * 1024);
  for (const file of document.files) {
    const entry = await inspect(root, file, sealed, buffer);
    results.push(sealed ? entry : { ...entry, path: file.path });
  }
  return results;
}

function receipt(build, error) {
  const failed = error instanceof CheckError;
  return {
    schema: 'nativekit.receipt/v1', kind: 'artifacts',
    build: validToken(build) ? build : null,
    status: failed ? 'failed' : 'passed', code: failed ? error.code : 'ok',
    ...(failed && error.id && { id: error.id }),
  };
}

/** Snapshot a trusted, fully staged directory. Errors contain no filesystem paths. */
export async function snapshot(directory, plan, build) {
  try {
    const files = await scan(directory, plan, build, false);
    return { schema: MANIFEST, build, files };
  } catch (error) {
    throw error instanceof CheckError ? error : new CheckError('io_error');
  }
}

/** Verify an independent tree. A failed check never returns a partial inventory. */
export async function verify(directory, manifest, build) {
  try {
    const files = await scan(directory, manifest, build, true);
    return { ...receipt(build), files };
  } catch (error) {
    return failure(build, error);
  }
}

export function failure(build, error) {
  if (error instanceof CheckError) return receipt(build, error);
  return receipt(build, new CheckError(error === undefined ? 'invalid_input' : 'io_error'));
}

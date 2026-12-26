import { lstat, readFile } from 'node:fs/promises';
import { CheckError, requireCheck } from './contracts.mjs';

function parseReceipt(text) {
  const receipt = JSON.parse(text);
  // NativeKit v1 emits only ASCII identifiers, fixed strings and integer
  // sizes. Accept pretty printing, but never silently discard duplicate keys
  // or round an input number. Manifests with arbitrary paths use JSON.parse.
  requireCheck(JSON.stringify(receipt) === text.replace(/[ \t\r\n]+/g, ''));
  return receipt;
}

// The CLI only consumes regular files in a trusted, quiescent staging area.
export async function readJson(path, format = 'json') {
  try {
    const info = await lstat(path);
    requireCheck(info.isFile() && info.size <= 8 * 1024 * 1024);
    const text = new TextDecoder('utf-8', { fatal: true }).decode(await readFile(path));
    if (format === 'json') return JSON.parse(text);
    if (format === 'receipt') return parseReceipt(text);
    requireCheck(format === 'jsonl');
    const rows = text.split(/\r?\n/, 4098);
    if (rows.at(-1) === '') rows.pop();
    requireCheck(rows.length <= 4096);
    return rows.map(parseReceipt);
  } catch (error) {
    if (error instanceof SyntaxError || error instanceof TypeError) throw new CheckError('invalid_input');
    throw error;
  }
}

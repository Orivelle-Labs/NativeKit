// Static role identification only. This does not validate executable code,
// Authenticode signatures, the installer payload or Windows loader behavior.
const DOS = 64;
const COFF = 24; // Includes the four-byte PE signature.

function invalid() {
  throw new Error('Invalid or unsupported PE executable header.');
}

function peOffset(dos, size) {
  if (dos.length < DOS || dos.readUInt16LE(0) !== 0x5a4d) invalid();
  const offset = dos.readInt32LE(0x3c);
  if (offset < DOS || offset + COFF > size) invalid();
  return offset;
}

function imageInfo(coff, offset, size) {
  if (coff.readUInt32LE(0) !== 0x4550) invalid();
  const machine = { 0x14c: 'x86', 0x8664: 'x64', 0xaa64: 'arm64' }[coff.readUInt16LE(4)];
  const sections = coff.readUInt16LE(6);
  const optionalSize = coff.readUInt16LE(20);
  const flags = coff.readUInt16LE(22);
  if (!machine || sections < 1 || sections > 96 || !(flags & 2) || (flags & 0x2000)) invalid();

  // Fixed optional-header fields through NumberOfRvaAndSizes. Never allocate
  // based on the claimed size of the optional header or section table.
  const prefix = machine === 'x86' ? 96 : 112;
  const tableEnd = offset + COFF + optionalSize + sections * 40;
  if (optionalSize < prefix || tableEnd > size) invalid();
  return { machine, prefix, optionalSize, tableEnd };
}

function role(optional, { machine, prefix, optionalSize, tableEnd }, size) {
  const pe32 = machine === 'x86';
  if (optional.readUInt16LE(0) !== (pe32 ? 0x10b : 0x20b)) invalid();
  const headers = optional.readUInt32LE(60);
  const subsystem = { 2: 'gui', 3: 'console' }[optional.readUInt16LE(68)];
  const directories = optional.readUInt32LE(prefix - 4);
  if (!subsystem || headers < tableEnd || headers > size || prefix + directories * 8 > optionalSize) {
    invalid();
  }
  return { machine, format: pe32 ? 'PE32' : 'PE32+', subsystem };
}

/** Identify a PE executable in a Buffer or Uint8Array without copying it. */
export function inspectPE(bytes) {
  if (!(bytes instanceof Uint8Array) || bytes.byteLength < DOS) invalid();
  const buffer = Buffer.from(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const offset = peOffset(buffer, buffer.length);
  const info = imageInfo(buffer.subarray(offset), offset, buffer.length);
  return role(buffer.subarray(offset + COFF), info, buffer.length);
}

async function readAt(handle, position, length) {
  const buffer = Buffer.alloc(length);
  for (let i = 0; i < length;) {
    let count;
    try {
      ({ bytesRead: count } = await handle.read(buffer, i, length - i, position + i));
    } catch {
      invalid(); // Filesystem errors can include sensitive paths.
    }
    if (!Number.isInteger(count) || count <= 0 || count > length - i) invalid();
    i += count;
  }
  return buffer;
}

/** Read at most 200 bytes by position. Pass the size from the same open file.
 * The caller retains the handle and its current position.
 */
export async function readPE(fileHandle, size) {
  if (!Number.isSafeInteger(size) || size < DOS) invalid();
  const offset = peOffset(await readAt(fileHandle, 0, DOS), size);
  const info = imageInfo(await readAt(fileHandle, offset, COFF), offset, size);
  return role(await readAt(fileHandle, offset + COFF, info.prefix), info, size);
}

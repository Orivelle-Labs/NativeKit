// Synthetic headers for static inspection. No executable instructions.
export function makePE({ machine = 'x64', subsystem = 'gui' } = {}) {
  const arch = { x86: 0x14c, x64: 0x8664, arm64: 0xaa64 }[machine];
  const kind = { gui: 2, console: 3 }[subsystem];
  if (!Number.isInteger(arch) || !Number.isInteger(kind)) throw new Error('Unknown PE fixture role.');
  const pe = 0x80;
  const optional = pe + 24;
  const pe32 = machine === 'x86';
  const length = pe32 ? 224 : 240;
  const bytes = Buffer.alloc(1024);
  bytes.write('MZ');
  bytes.writeUInt32LE(pe, 0x3c);
  bytes.write('PE', pe);
  bytes.writeUInt16LE(arch, pe + 4);
  bytes.writeUInt16LE(1, pe + 6);
  bytes.writeUInt16LE(length, pe + 20);
  bytes.writeUInt16LE(pe32 ? 0x102 : 0x22, pe + 22);
  bytes.writeUInt16LE(pe32 ? 0x10b : 0x20b, optional);
  bytes.writeUInt32LE(0x1000, optional + 32);
  bytes.writeUInt32LE(0x200, optional + 36);
  bytes.writeUInt32LE(0x2000, optional + 56);
  bytes.writeUInt32LE(0x200, optional + 60);
  bytes.writeUInt16LE(kind, optional + 68);
  bytes.writeUInt32LE(16, optional + (pe32 ? 92 : 108));
  const section = optional + length;
  bytes.write('.text', section);
  bytes.writeUInt32LE(0x200, section + 8);
  bytes.writeUInt32LE(0x1000, section + 12);
  bytes.writeUInt32LE(0x200, section + 16);
  bytes.writeUInt32LE(0x200, section + 20);
  return bytes;
}

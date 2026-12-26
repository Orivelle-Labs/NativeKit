// Shared rules for the JSON emitted by the standalone verification tools.
export const RECEIPT = 'nativekit.receipt/v1';
const token = /^[a-zA-Z0-9][a-zA-Z0-9._+-]{0,127}$/;
export const validToken = s => typeof s === 'string' && token.test(s);
export const isDigest = s => typeof s === 'string' && /^[0-9a-f]{64}$/.test(s);

export class CheckError extends Error {
  constructor(code, id) {
    super(code);
    this.code = code;
    this.id = id;
  }
}

export function requireCheck(ok, code = 'invalid_input', id) {
  if (!ok) throw new CheckError(code, id);
}

export function fields(value, required, optional = []) {
  requireCheck(value && typeof value === 'object' && !Array.isArray(value) &&
    required.every(key => Object.hasOwn(value, key)) &&
    Object.keys(value).every(key => required.includes(key) || optional.includes(key)));
}

export function validatePE(pe, sealed) {
  fields(pe, sealed ? ['machine', 'subsystem', 'format'] : ['machine', 'subsystem']);
  requireCheck(['x86', 'x64', 'arm64'].includes(pe.machine) &&
    ['gui', 'console'].includes(pe.subsystem));
  if (sealed) requireCheck(pe.format === (pe.machine === 'x86' ? 'PE32' : 'PE32+'));
}

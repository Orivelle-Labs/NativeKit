import { CheckError, fields, isDigest, RECEIPT, requireCheck, validatePE, validToken } from '../contracts.mjs';

const header = ['schema', 'kind', 'build', 'status', 'code'];

function passed(value, kind, build, keys) {
  // A failed inventory never contains a list of partially checked files.
  if (kind === 'artifacts' && value?.status === 'failed') fields(value, header, ['id']);
  else fields(value, [...header, ...keys]);
  requireCheck(value.schema === RECEIPT && value.kind === kind && validToken(value.build));
  requireCheck(value.build === build, 'build_mismatch');
  requireCheck(value.status === 'passed' && value.code === 'ok', 'check_failed');
}

function verifiedDigest(artifacts, build, artifactId) {
  passed(artifacts, 'artifacts', build, ['files']);
  const { files } = artifacts;
  requireCheck(Array.isArray(files) && files.length > 0 && files.length <= 4096);
  const ids = new Set();
  let digest;
  for (const file of files) {
    fields(file, ['id', 'bytes', 'sha256'], ['pe']);
    requireCheck(validToken(file.id) && !ids.has(file.id));
    ids.add(file.id);
    requireCheck(Number.isSafeInteger(file.bytes) && file.bytes >= 0 && isDigest(file.sha256));
    if (Object.hasOwn(file, 'pe')) validatePE(file.pe, true);
    if (file.id === artifactId) digest = file.sha256;
  }
  requireCheck(digest, 'artifact_mismatch');
  return digest;
}

export function failure(build, error) {
  return {
    schema: RECEIPT, kind: 'summary', build: validToken(build) ? build : null,
    status: 'failed', code: error instanceof CheckError ? error.code : 'io_error',
  };
}

/** Supply the expected build, file and exact set of checks independently of
 * the observations. The trusted artifact receipt anchors the file digest. */
export function verifyReceipts(expected, artifacts, observations) {
  const build = expected?.build;
  try {
    fields(expected, ['build', 'artifactId', 'checks']);
    const { artifactId, checks } = expected;
    requireCheck(validToken(build) && validToken(artifactId));
    requireCheck(Array.isArray(checks) && checks.length > 0 && checks.length <= 4096);
    const remaining = new Set();
    for (const id of checks) {
      requireCheck(validToken(id) && !remaining.has(id));
      remaining.add(id);
    }
    const digest = verifiedDigest(artifacts, build, artifactId);
    requireCheck(Array.isArray(observations));
    requireCheck(observations.length === checks.length, 'checks_mismatch');
    for (const item of observations) {
      passed(item, 'acceptance', build, ['id', 'artifactId', 'artifactSha256']);
      requireCheck(validToken(item.id) && validToken(item.artifactId) && isDigest(item.artifactSha256));
      requireCheck(remaining.delete(item.id), 'checks_mismatch');
      requireCheck(item.artifactId === artifactId, 'artifact_mismatch');
      requireCheck(item.artifactSha256 === digest, 'digest_mismatch');
    }
    return {
      schema: RECEIPT, kind: 'summary', build, status: 'passed', code: 'ok',
      artifactId, artifactSha256: digest, checks: [...checks],
    };
  } catch (error) {
    return failure(build, error);
  }
}

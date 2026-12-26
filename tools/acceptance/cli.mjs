import { CheckError } from '../contracts.mjs';
import { readJson } from '../input.mjs';
import { failure, verifyReceipts } from './receipts.mjs';

const [build, artifactId, files, observations, ...checks] = process.argv.slice(2);

async function run() {
  if (!build || !artifactId || !files || !observations || !checks.length) {
    console.error('Usage: node tools/acceptance/cli.mjs <build> <artifactId> <artifacts.json> <observations.jsonl> <checkId> ...');
    return failure(build, new CheckError('invalid_input'));
  }
  try {
    const artifacts = await readJson(files, 'receipt');
    const items = await readJson(observations, 'jsonl');
    return verifyReceipts({ build, artifactId, checks }, artifacts, items);
  } catch (error) {
    return failure(build, error);
  }
}

const result = await run();
console.log(JSON.stringify(result));
if (result.status === 'failed') process.exitCode = 1;

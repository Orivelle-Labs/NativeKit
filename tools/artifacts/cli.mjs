import { lstat, readFile } from 'node:fs/promises';
import { failure, snapshot, verify } from './manifest.mjs';

const [command, build, directory, input, ...extra] = process.argv.slice(2);

async function run() {
  if (!['snapshot', 'verify'].includes(command) || !build || !directory || !input || extra.length) {
    console.error('Usage: node tools/artifacts/cli.mjs <snapshot|verify> <build> <directory> <input.json>');
    return failure(build);
  }
  try {
    const info = await lstat(input);
    if (!info.isFile() || info.size > 8 * 1024 * 1024) return failure(build);
    let document;
    try {
      const decoder = new TextDecoder('utf-8', { fatal: true });
      document = JSON.parse(decoder.decode(await readFile(input)));
    } catch (error) {
      if (error instanceof SyntaxError || error instanceof TypeError) return failure(build);
      throw error;
    }
    return await (command === 'snapshot' ? snapshot : verify)(directory, document, build);
  } catch (error) {
    return failure(build, error);
  }
}

const result = await run();
console.log(JSON.stringify(result));
if (result.status === 'failed') process.exitCode = 1;

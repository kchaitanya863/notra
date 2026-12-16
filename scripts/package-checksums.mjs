import { createHash } from 'node:crypto';
import { createReadStream } from 'node:fs';
import { readdir, writeFile } from 'node:fs/promises';
import { relative, resolve, sep } from 'node:path';

const root = resolve(process.argv[2] || 'target/release/bundle');
const checksumFile = resolve(root, 'SHA256SUMS.txt');

async function listFiles(directory) {
  const entries = await readdir(directory, { withFileTypes: true });
  const files = [];
  for (const entry of entries) {
    const path = resolve(directory, entry.name);
    if (entry.isDirectory()) files.push(...await listFiles(path));
    else if (entry.isFile() && path !== checksumFile) files.push(path);
  }
  return files;
}

async function checksum(path) {
  const hash = createHash('sha256');
  for await (const chunk of createReadStream(path)) hash.update(chunk);
  return hash.digest('hex');
}

const files = (await listFiles(root)).sort();
if (files.length === 0) throw new Error(`No package files found under ${root}`);

const lines = [];
for (const path of files) {
  const name = relative(root, path).split(sep).join('/');
  lines.push(`${await checksum(path)}  ${name}`);
}
await writeFile(checksumFile, `${lines.join('\n')}\n`, 'utf8');
console.log(`Wrote SHA-256 checksums for ${files.length} package(s) to ${checksumFile}`);

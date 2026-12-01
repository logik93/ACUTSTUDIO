import { createHash } from 'node:crypto';
import { createReadStream } from 'node:fs';
import { copyFile, mkdir, mkdtemp, rm, stat } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { spawnSync } from 'node:child_process';

const version = '7.1.1';
const release = `ffmpeg-${version}-essentials_build`;
const url = `https://github.com/GyanD/codexffmpeg/releases/download/${version}/${release}.zip`;
const expectedHash = '04861d3339c5ebe38b56c19a15cf2c0cc97f5de4fa8910e4d47e5e6404e4a2d4';
const vendor = fileURLToPath(new URL('../vendor/', import.meta.url));
const files = ['bin/ffmpeg.exe', 'bin/ffprobe.exe', 'LICENSE', 'README.txt'];

function run(command, args) {
  const result = spawnSync(command, args, { stdio: 'inherit', windowsHide: true });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`${command} exited with code ${result.status}`);
}

async function sha256(file) {
  const hash = createHash('sha256');
  for await (const chunk of createReadStream(file)) hash.update(chunk);
  return hash.digest('hex');
}

const work = await mkdtemp(path.join(tmpdir(), 'autocut-ffmpeg-'));
try {
  const zip = path.join(work, 'ffmpeg.zip');
  run('curl', ['--fail', '--location', '--retry', '2', '--output', zip, url]);
  if (await sha256(zip) !== expectedHash) {
    throw new Error('FFmpeg download SHA-256 mismatch.');
  }
  const archiveFiles = files.map(file => `${release}/${file}`);
  if (process.platform === 'win32') {
    run('tar.exe', ['-xf', zip, '-C', work, ...archiveFiles]);
  } else {
    run('unzip', ['-q', zip, ...archiveFiles, '-d', work]);
  }
  await mkdir(vendor, { recursive: true });
  for (const file of files) {
    const source = path.join(work, release, file);
    if (!(await stat(source)).size) throw new Error(`Empty FFmpeg release file: ${file}`);
    await copyFile(source, path.join(vendor, path.basename(file)));
  }
} finally {
  await rm(work, { recursive: true, force: true });
}

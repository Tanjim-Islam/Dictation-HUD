// Tauri uses the target triple as a suffix when staging a sidecar.
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync } from 'node:fs';
import { resolve, join } from 'node:path';

const profile = process.argv[2] === 'release' ? 'release' : 'debug';
const host = execFileSync('rustc', ['-vV'], { encoding: 'utf8' }).match(/^host: (\S+)$/m)[1];
const destination = 'src-tauri/binaries';
const target = process.env.DICTATION_ASR_TARGET || process.env.TAURI_ENV_TARGET_TRIPLE || host;
const universal = target === 'universal-apple-darwin';
const windows = target.includes('windows');
const filename = 'dictation-asr' + (windows ? '.exe' : '');
const output = resolve(process.env.CARGO_TARGET_DIR || 'src-tauri/target');
if (process.platform === 'darwin') execFileSync('sh', ['scripts/prepare-sparkle.sh'], { stdio: 'inherit' });
mkdirSync(destination, { recursive: true });
const slices = [];
for (const triple of universal ? ['aarch64-apple-darwin', 'x86_64-apple-darwin'] : [target]) {
  const args = ['build', '--locked', '-p', 'asr-helper', '-j', '4', '--manifest-path', 'src-tauri/Cargo.toml'];
  const explicit = universal || triple !== host;
  if (explicit) args.push('--target', triple);
  if (profile === 'release') args.push('--release');
  execFileSync('cargo', args, { stdio: 'inherit' });
  const dir = join(output, explicit ? triple : '', profile);
  slices.push(join(dir, filename));
  if (universal) copyFileSync(join(dir, filename), join(destination, `dictation-asr-${triple}`));
  if (windows) {
    for (const dll of ['onnxruntime.dll', 'onnxruntime_providers_shared.dll', 'sherpa-onnx-c-api.dll', 'sherpa-onnx-cxx-api.dll']) {
      copyFileSync(join(dir, dll), join(destination, dll));
    }
  }
}
const staged = join(destination, 'dictation-asr-' + target + (windows ? '.exe' : ''));
if (universal) execFileSync('lipo', ['-create', ...slices, '-output', staged]);
else copyFileSync(slices[0], staged);

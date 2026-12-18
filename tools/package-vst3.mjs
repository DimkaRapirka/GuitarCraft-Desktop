// npm run bundle:vst3 [-- --target x86_64-pc-windows-gnu]
import { execFileSync } from 'node:child_process';
import { mkdirSync, readFileSync, copyFileSync, writeFileSync, chmodSync } from 'node:fs';
import { resolve, join } from 'node:path';

const run = (cmd, args) => execFileSync(cmd, args, { stdio: 'inherit' });
const args = process.argv.slice(2);
if (args.length && (args.length !== 2 || args[0] !== '--target')) throw Error('Expected --target <triple>');
const target = args[1] || execFileSync('rustc', ['-vV'], { encoding:'utf8' }).match(/^host: (.+)$/m)[1].trim();
const mac = target.endsWith('apple-darwin');
const win = target.startsWith('x86_64-pc-windows-');
if (!mac && !win) throw Error('Supported targets are macOS and Windows x64.');
const version = readFileSync('crates/gc-vst3/Cargo.toml', 'utf8').match(/^version = "([^"]+)"/m)[1];
run('cargo', ['build', '--locked', '--release', '-p', 'gc-vst3', ...args]);
const release = resolve(process.env.CARGO_TARGET_DIR || 'target', args[1] || '', 'release');
const bundle = join(release, 'bundle', 'vst3', 'GuitarCraft.vst3');
const contents = join(bundle, 'Contents');
const bin = join(contents, mac ? 'MacOS' : 'x86_64-win');
mkdirSync(bin, { recursive:true });
mkdirSync(join(contents, 'Resources'), { recursive:true });
copyFileSync('vendor/nice-plug/LICENSE', join(contents, 'Resources', 'nice-plug-LICENSE.txt'));
if (mac) {
  const exe = join(bin, 'GuitarCraft');
  copyFileSync(join(release, 'libguitarcraft_vst3.dylib'), exe);
  chmodSync(exe, 0o755);
  writeFileSync(join(contents, 'Info.plist'), `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>GuitarCraft</string>
  <key>CFBundleName</key><string>GuitarCraft</string>
  <key>CFBundlePackageType</key><string>BNDL</string>
  <key>CFBundleIdentifier</key><string>com.getartcraft.guitarcraft.vst3</string>
  <key>CFBundleShortVersionString</key><string>${version}</string>
  <key>CFBundleVersion</key><string>${version}</string>
  <key>CFBundleSignature</key><string>????</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
`);
  run('codesign', ['--force', '--sign', '-', '--timestamp=none', bundle]);
  run('codesign', ['--verify', '--deep', '--strict', bundle]);
} else {
  copyFileSync(join(release, 'guitarcraft_vst3.dll'), join(bin, 'GuitarCraft.vst3'));
  if (target.endsWith('-gnu')) {
    copyFileSync(join(release, 'WebView2Loader.dll'), join(bin, 'WebView2Loader.dll'));
  }
}
console.log(bundle);

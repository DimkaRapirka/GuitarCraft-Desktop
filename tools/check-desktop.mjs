// Exercise the installed WebView through the desktop control port, using a fresh data directory.
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { mkdir, mkdtemp, readFile, rm } from 'node:fs/promises';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { once } from 'node:events';
import { call } from './gc.mjs';

const exe = process.argv[2];
assert(exe, 'Pass the path to the built or installed GuitarCraft executable');
const temp = await mkdtemp(path.join(os.tmpdir(), 'guitarcraft-desktop-'));
const data = path.join(temp, 'data');
const probe = net.createServer().listen(0, '127.0.0.1');
await once(probe, 'listening');
const { port } = probe.address();
await new Promise(resolve => probe.close(resolve));
process.env.GC_CONTROL_FILE = path.join(data, 'control.json');
const launch = () => spawn(path.resolve(exe), [], {
  env: { ...process.env, GC_DATA_DIR: data, GC_DOCUMENTS_DIR: path.join(temp, 'docs'), GC_CONTROL_PORT: String(port) },
  stdio: ['ignore', 'ignore', 'inherit'],
});
let child = launch();
let exit = once(child, 'exit');
async function restart() {
  child.kill();
  await exit;
  child = launch();
  exit = once(child, 'exit');
  await until(async () => (await dom('#btn-settings'))?.text, 90000);
}
const dom = selector => call('eval.dom', { selector });
const demo = (...steps) => call('demo.run', { steps });
const screenshotDir = process.env.GC_SCREENSHOT_DIR;
async function screenshot(name) {
  if (!screenshotDir) return;
  await mkdir(screenshotDir, { recursive: true });
  await delay(300);
  const ids = execFileSync('xdotool', ['search', '--onlyvisible', '--name', '^GuitarCraft$'], {encoding:'utf8'});
  const window = ids.trim().split(/\s+/).at(-1);
  execFileSync('import', ['-window', window, '-resize', '1440x', '-quality', '89', path.join(screenshotDir, name+'.jpg')]);
}
async function until(test, ms = 10000) {
  const deadline = Date.now() + ms;
  let last;
  while (Date.now() < deadline) {
    assert.equal(child.exitCode, null, 'GuitarCraft exited');
    try {
      const ok = await test();
      if (ok) return ok;
    } catch (err) { last = err; }
    await delay(150);
  }
  throw last || new Error('Timed out waiting for WebView');
}
try {
  await until(() => call('state.get', {timeoutMs: 1000}), 90000);
  await until(() => dom('[data-ctl="channel"]'));
  assert(await dom('html[lang="en"]'));
  assert((await dom(".amp-desc")).text.includes("British crunch"));
  assert((await dom('#btn-settings')).text.includes('SETTINGS'));
  await call('ui.openSettings',{tab:'language'});
  await until(() => dom('#set-language option[value="en"]:checked'));
  assert.equal((await dom('#set-language option[value="ru"]')).text, 'Русский');
  await call('ui.closeModals');
  await call('ui.openSettings',{tab:'audio'});
  await until(async () => (await dom('.lat-box b'))?.text.includes('Estimated latency'));
  if (process.platform === 'win32') {
    assert.equal((await dom('#set-audio-driver option:checked')).text, 'WASAPI');
  }
  assert.match((await dom('.lat-box span')).text, /^Output \d+\.\d ms$/);
  const windowsRunnerWithoutAudio = process.platform === 'win32'
    && process.env.GITHUB_ACTIONS === 'true'
    && (await dom('#set-output-device option[value="default"]'))?.text === 'Default'
    && !(await dom('#set-output-device option:not([value="default"])'));
  const output = await call('engine.status');
  const route = (await dom('#active-output')).text;
  if (windowsRunnerWithoutAudio) {
    assert.equal(route, 'No audio output device is available');
  } else {
    assert(output.output && route.startsWith(output.output));
  }
  await call('ui.closeModals');
  assert((await dom('#btn-latency')).text.includes('kHz'));
  assert.equal((await call('engine.status')).diPlaying, false);
  assert.equal((await dom('#btn-play')).text, '▶');
  const loops = await call('di.list');
  assert.equal(loops.length, 12);
  assert.equal(loops.find(loop => loop.current).index, 4);
  assert.equal((await dom('#di-select option:checked')).text, 'E · Tight riff');
  assert.equal((await dom('#di-file')).text, 'File…');
  assert.equal((await dom('#di-tempo')).text, '120 BPM');
  assert.equal(loops.filter(loop => loop.group === 'take').length, 4);
  assert.equal(loops.filter(loop => loop.group === 'mute').length, 4);
  await assert.rejects(call('di.play', {index:999}), /DI/);
  assert.equal((await call('engine.status')).diPlaying, false);
  for (const {index, name, bpm} of loops.slice(4)) {
    assert.equal((await call('di.play', {index})).playing, name);
    const native = await call('engine.status');
    assert.equal(native.di, name);
    assert.equal(native.diPlaying, true);
    assert(await dom('#di-select option[value="'+index+'"]:checked'));
    assert.equal((await dom('#di-tempo')).text, bpm+' BPM');
    assert.equal((await call('settings.get')).bpm, 120);
  }
  await call('di.play', {index:5});
  await demo({click:'#di-tempo',dur:80});
  await until(async () => (await call('settings.get')).bpm === 160);
  await call('di.play', {index:4});
  assert.equal((await call('settings.get')).bpm, 160);
  await demo({click:'#di-tempo',dur:80});
  await until(async () => (await call('settings.get')).bpm === 120);
  await call('di.stop');
  console.log('DI menu, recorded loops, native playback, invalid index and tempo button passed.');
  await demo({click:'#btn-play'});
  await until(async () => (await call('engine.status')).diPlaying);
  await demo({click:'#btn-play'});
  await until(async () => !(await call('engine.status')).diPlaying);
  await demo({click:'#btn-tuner'});
  await until(() => dom('#tn-note'));
  const tapX = (await dom('#btn-tap')).x;
  if (windowsRunnerWithoutAudio) {
    console.log('No WASAPI output endpoint on this runner. Skipping playback in the tuner UI.');
    assert.equal(await call('tuner.read'), null);
  } else {
    const audio = await call('engine.status');
    assert(audio.sr > 0, 'The audio stream did not open');
    await call('di.play', {index:3});
    let reading;
    try {
      await until(async () => {
        reading = await call('tuner.read');
        return reading?.note === 'E' && reading.octave === 2 && Math.abs(reading.cents) <= 4;
      }, 15000);
    } catch (error) {
      console.error({audio, reading});
      throw error;
    }
    await until(async () => (await dom('#mini-tuner')).text.includes('¢'));
    assert.equal((await dom('#btn-tap')).x, tapX, 'A tuner reading moved TAP');
    await call('ui.openSettings',{tab:'audio'});
    await until(() => dom('#measure-input'));
    assert.match((await dom('#active-input')).text, /.+ · DI$/);
    const inputGain = async () => (await call('state.raw')).input.gain;
    const before = await inputGain();
    await demo({click:'#measure-input'});
    await until(() => dom('#measure-input:not([disabled])'), 12000);
    const result = (await dom('#input-reading')).text;
    assert.match(result, /dBFS/);
    assert(await dom('#apply-input:not([hidden])'));
    assert.equal(await inputGain(), before, 'Measurement changed the input without confirmation');
    await demo({click:'#apply-input'});
    assert((await inputGain()) < 0, result);
    await call('di.stop');
    await until(async () => (await call('tuner.read')) === null, 3000);
    await demo({click:'#measure-input'});
    await until(() => dom('#measure-input:not([disabled])'), 12000);
    assert.match((await dom('#input-reading')).text, /Weak signal/);
    assert(await dom('#apply-input[hidden]'), 'Silence offered an input boost');
    await call('ui.closeModals');
    await call('history.undo');
    assert.equal(await inputGain(), before);
  }
  await demo({click:'#btn-tuner'});
  const ampDepth = async () => (await call('state.raw')).amp.channels;
  assert.equal((await ampDepth()).rhythm.depth, 0.5);
  await demo({click:'[data-channel="rhythm"]'});
  await until(() => dom('[data-knob="amp.depth"]'));
  const [presence, depthKnob, master] = await Promise.all(['presence','depth','master'].map(id => dom('[data-ctl="'+id+'"]')));
  assert(presence.x < depthKnob.x && depthKnob.x < master.x);
  await demo({drag:'[data-knob="amp.depth"]',dy:-36,dur:180});
  assert((await ampDepth()).rhythm.depth > 0.5);
  assert.equal((await ampDepth()).lead.depth, 0.5);
  await call('history.undo');
  assert.equal((await ampDepth()).rhythm.depth, 0.5);
  await until(() => dom('[data-voice="punch"]'));
  await demo({click:'[data-voice="punch"]'});
  assert.equal((await ampDepth()).rhythm.voice, 'punch');
  assert.equal((await ampDepth()).lead.voice, 'classic');
  await call('history.undo');
  assert.equal((await ampDepth()).rhythm.voice, 'classic');
  await until(() => dom('[data-channel="crunch"]'));
  await demo({click:'[data-channel="crunch"]'});
  assert(await dom('.brand img.logo[src="wasm/app-icon.png"]'));
  await screenshot('amplifier');
  assert.equal((await call('catalog.search', {query:'clarinot'}))[0].id, 'gc.clarinot-clean');
  const { added: uid } = await call('chain.add', {pedal:'gc.clarinot-clean',index:0});
  const artPedal = (await call('chain.add', {pedal:'gc.pulse',index:1})).added;
  const art = await until(() => dom('[data-pedal-vis="'+ artPedal +'"] img.pr-print[src$="night-moth.png"]'));
  assert(art.w > 15 && art.h > 15);
  await demo({click:'.board-remove'});
  assert.equal(await dom('[data-board-pedal="'+artPedal+'"]'),null);
  assert(await dom('.scene-board [data-board-pedal="'+uid+'"].sel'));
  await demo({click:'.board-remove'});
  assert.equal(await dom('.scene-board [data-board-pedal]'),null);
  assert(await dom('.scene-board [data-board-add="0"]'));
  await demo({click:'.scene-board [data-board-add="0"]'});
  await until(() => dom('#cat-search'));
  await call('ui.closeModals');
  await call('history.undo');
  assert(await dom('.scene-board [data-board-pedal="'+uid+'"]'));
  await call('history.redo');
  assert(await dom('.scene-board [data-board-add="0"]'));
  await call('history.undo');
  const chainIds = async () => (await call('state.get')).chain.map(block => block.uid);
  const initialOrder = await chainIds();
  const lastSlot = '[data-chain-slot="' + initialOrder.length + '"]';
  await demo({drag:'[data-block="cab"]',dropOn:lastSlot,dur:180});
  assert.equal((await chainIds()).at(-1), 'cab');
  await call('history.undo');
  assert.deepEqual(await chainIds(), initialOrder);
  await call('history.redo');
  assert.equal((await chainIds()).at(-1), 'cab');
  await call('chain.move', {target:'eq',before:'amp'});
  assert.equal((await chainIds()).indexOf('eq') + 1, (await chainIds()).indexOf('amp'));
  await call('ui.select', {target:uid});
  assert(await dom('[data-pedal-vis="'+uid+'"] .pr-wear[style*="data:image/png"]'));
  assert(await dom('[data-knob="'+uid+'.depth"] .knob-cap:not([style*="transform"]) > .knob-rotor[style*="rotate"]'));
  const depth = async () => (await call('state.get')).chain.find(b => b.uid === uid).params.depth.value;
  const before = await depth();
  await demo({drag:'[data-knob="'+uid+'.depth"]',dy:-30,dur:180});
  assert((await depth()) > before);
  await call('history.undo');
  assert.equal(await depth(),before);
  await call('history.redo');
  await call('midi.learn', {id:uid+'.depth',type:'param'});
  await call('midi.simulate', {from:'QA controller',data:[176,23,64]});
  await call('midi.simulate', {from:'QA controller',data:[176,23,127]});
  assert.equal(await depth(), 1);
  await call('midi.simulate', {from:'other controller',data:[176,23,0]});
  assert.equal(await depth(), 1);
  await call('ui.select',{target:'delay'});
  await call('settings.set',{bpm:100});
  await demo({click:'[data-sync="1/8."]'});
  assert((await dom('[data-rack=delay] .lcd-text b')).text.includes('450 ms'));
  await call('ui.select',{target:'cab'});
  if (screenshotDir) {
    await demo({hideCursor:true});
    await delay(3600);
    await screenshot('cabinet');
  }
  await demo({click:'[data-cab="1x10-tiny"]'},{click:'#btn-closeup'});
  assert(await dom('.cab-pic.close'));
  await call('param.set', {target:'cab',param:'b.on',value:true});
  const cab = async () => (await call('state.raw')).cab;
  const mix = await cab();
  await demo({click:'.s-b .ms-focus'});
  assert(await dom('.s-b .ms-focus[aria-pressed="true"]'));
  assert.equal((await dom('.cab-pic.close .mic-a')).w, 0);
  assert((await dom('.cab-pic.close .mic-b')).w > 0);
  assert.deepEqual(await cab(), mix, 'Mic focus changed the sound');
  await demo({drag:'.cab-pic .aim-b',dropOn:'.cab-pic',dur:180});
  assert((await cab()).mics.b.position < 0.02);
  assert.deepEqual((await cab()).mics.a, mix.mics.a);
  await demo({click:'.s-a .ms-focus'});
  assert.equal((await dom('.cab-pic.close .mic-b')).w, 0);
  assert((await dom('.cab-pic.close .mic-a')).w > 0);
  assert.equal(await dom('.s-a .ms-speakers'), null);
  const positions = (await cab()).mics;
  for (const model of ['4x12-g','4x12-v']) {
    await demo({click:'[data-cab="'+model+'"]'}, {click:'.s-a [data-speaker="1"]'}, {click:'.s-b [data-speaker="4"]'});
    const split = (await cab()).mics;
    assert.deepEqual(split.a, {...positions.a, speaker:1});
    assert.deepEqual(split.b, {...positions.b, speaker:4});
    assert((await dom('.cab-caption')).text.includes('#4'));
    await demo({click:'.s-b [data-speaker="1"]'});
    assert.equal((await cab()).mics.b.speaker,1);
    assert.equal((await cab()).mics.a.speaker,1);
  }
  await demo({click:'[data-cab="1x10-tiny"]'});
  assert.equal(await dom('.s-b .ms-speakers'), null);
  assert(!(await call('skin.list')).some(skin => ['tokyo-ghoul', 'tokyo-ghoul-white'].includes(skin.id)));
  const skinFile = path.resolve('app/assets/skins/skin_ember.png');
  const importedSkin = await call('skin.import',{file:skinFile,name:'Imported combo',edit:false});
  assert((await call('skin.list')).some(skin => skin.id === importedSkin.skin && skin.user));
  await until(() => dom('.skin-frame img[alt="Imported combo"]'));
  await until(() => dom('[data-knob="amp.gain"]'));
  const source = path.resolve('app/assets/gear/bg_studio.png');
  const uploaded = await call('settings.background.import',{scene:'studio',file:source});
  assert((await readFile(uploaded.path)).subarray(0,8).equals(Buffer.from('89504e470d0a1a0a','hex')));
  assert(await dom('.app[style*="--gc-background-studio"] .scene-studio'));
  await call('settings.background.select',{scene:'board',id:uploaded.id});
  await call('ui.openSettings',{tab:'appearance'});
  await until(() => dom('#background-board option[value="' + uploaded.id + '"]'));
  await call('ui.closeModals');
  await call('settings.background.select',{scene:'studio'});
  assert.equal(await dom('.app[style*="--gc-background-studio"]'),null);
  assert(await dom('.app[style*="--gc-background-board"]'));
  await assert.rejects(call('settings.background.select',{scene:'rack',id:'missing.png'}),/отсутствует/);
  await call('preset.save',{name:'WASM QA',bank:'QA'});
  await call('preset.load',{name:'WASM QA'});
  assert.equal((await call('state.get')).preset,'WASM QA');
  await demo({click:'[data-plus="0"]'},{click:'#cat-build'},{click:'[data-add-block="gain"]'},{type:'#builder-name',text:' QA',cps:100},{click:'#builder-save'});
  await until(async () => (await call('catalog.search',{query:'My pedal QA'})).some(d=>d.source==='user'));
  await assert.rejects(call('state.get',{},'mcp'), /выключен/);
  await call('settings.set',{mcpEnabled:true});
  assert.equal((await call('state.get',{},'mcp')).preset,'WASM QA');
  await assert.rejects(call('settings.set',{bpm:200},'mcp'),/недоступны/);
  await call('ui.openSettings',{tab:'agents'});
  await until(() => dom('#set-mcp'));
  await call('ui.closeModals');
  const [factory] = await call('catalog.search',{query:'ZVEX'},'mcp');
  assert.equal(factory.id, 'gc.fuzz-factory');
  assert.equal(factory.source, 'builtin');
  const {added: fuzz} = await call('chain.add',{pedal:factory.id,position:'pre-amp'},'mcp');
  for (const knob of ['volume','gate','comp','drive','stab']) {
    assert(await dom('[data-knob="'+fuzz+'.'+knob+'"]'));
  }
  assert(await dom('[data-board-pedal="'+fuzz+'"] img[src$="factory-storm.png"]'));
  if (screenshotDir) {
    await call('chain.add',{pedal:'gc.crown',before:'amp'});
    await call('chain.add',{pedal:'gc.spring',after:'cab'});
    await call('preset.save',{name:'Velvet Crunch',bank:'Studio'});
    await call('settings.set',{showAgentPanel:false});
    await call('ui.select',{target:fuzz});
    await demo({hideCursor:true});
    await delay(3600);
    await screenshot('pedalboard');
    await demo({click:'[data-plus="0"]'},{type:'#cat-search',text:'Fuzz Factory',cps:80},{hideCursor:true});
    await until(() => dom('.cat-detail [data-model="gc.fuzz-factory"]'));
    await screenshot('catalog');
    await call('ui.closeModals');
  }
  await call('param.set',{target:fuzz,param:'stab',value:0.42},'mcp');
  await call('preset.save',{name:'Fuzz Factory QA',bank:'QA'});
  await call('preset.load',{name:'Fuzz Factory QA'});
  assert.equal((await call('state.get')).chain.find(block => block.uid === fuzz).params.stab.value,0.42);
  const ctl = JSON.parse(await readFile(process.env.GC_CONTROL_FILE,'utf8'));
  assert.equal(ctl.pid,child.pid);
  await call('di.play', {index:6});
  await call('di.stop');
  for (const [language, settingsLabel, latencyLabel] of [
    ['ru', 'НАСТРОЙКИ', 'Оценка задержки'],
    ['en', 'SETTINGS', 'Estimated latency'],
  ]) {
    await call('settings.set', {language});
    await restart();
    assert(await dom('html[lang="' + language + '"]'));
    await until(() => dom('#di-select option[value="6"]:checked'));
    assert.equal((await dom('#di-select option:checked')).text, language==='ru'?'Drop C · Брейкдаун':'Drop C · Breakdown');
    assert.equal((await call('engine.status')).diPlaying,false);
    assert((await dom('#btn-settings')).text.includes(settingsLabel));
    await call('ui.openSettings',{tab:'language'});
    await until(() => dom('#set-language option[value="' + language + '"]:checked'));
    await call('ui.openSettings',{tab:'audio'});
    await until(async () => (await dom('.lat-box b'))?.text.includes(latencyLabel));
    await call('ui.closeModals');
  }
  console.log('Desktop UI, chain reordering, backgrounds, amp skin, Depth, tuner, microphone focus, catalog, MIDI, history, presets and MCP passed.');
} finally {
  if (child.exitCode === null && child.signalCode === null) child.kill();
  await exit;
  await rm(temp,{recursive:true,force:true,maxRetries:5,retryDelay:200});
}

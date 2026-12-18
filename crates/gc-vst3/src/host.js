// Isolated bridge for one plug-in view. No Tauri runtime, remote commands or network.
(() => {
  if (window !== window.top) return;
  window.__gcVst = true;
  let seq = 0, busy = false, touching = false, changed = 0;
  let queued = null;
  const waiting = new Map();
  const hex = path => Array.from(new TextEncoder().encode(path), b => b.toString(16).padStart(2,'0')).join('');
  function invoke(name, args) {
    if (name === 'engine_set_rig') changed = performance.now();
    const id = ++seq;
    return new Promise((resolve,reject) => {
      waiting.set(id, {resolve,reject});
      window.ipc.postMessage(JSON.stringify({id,name,args}));
    });
  }
  window.__TAURI__ = {
    core: {invoke, convertFileSrc: path => '/user/' + hex(path)},
    event: {listen: async () => () => {}}
  };
  window.__gcReply = (id,ok,value) => {
    const job=waiting.get(id);
    if (!job) return;
    waiting.delete(id);
    if (ok) job.resolve(value);
    else job.reject(Error(value));
  };
  const id = name => document.getElementById(name);
  function fit() {
    const scale=Math.min(1, innerWidth/1160, innerHeight/740);
    if(scale>0) document.documentElement.style.zoom=String(scale);
  }
  window.addEventListener('resize', fit);
  window.addEventListener('DOMContentLoaded', () => {
    const style=document.createElement('style');
    style.textContent='.gc-track,.gc-rate{font-size:11px;font-weight:650;letter-spacing:1.6px;color:#e5ad61}.gc-rate{color:#c5bdb3}#rack-sync.on{color:#ffbf65}.brand small{letter-spacing:.5px}#rack-bypass.on{background:#ffad4a;color:#161517}.footer{gap:9px}';
    style.textContent += `
      .topbar {padding:0 12px;gap:12px}
      .topbar .brand {min-width:0;gap:7px;flex-shrink:0}
      .topbar .io {gap:7px;flex-shrink:0}
      .topbar .presetbar {gap:4px}
      .topbar .preset-name {min-width:105px;padding:0 7px}
      .topbar .preset-name .pn {min-width:0}
      .topbar .preset-actions,.topbar .history {gap:3px}
      .topbar .preset-actions button {padding:5px 7px}
      @media(max-width:1250px){.topbar .brand>div,.topbar .preset-name small{display:none}}
    `;
    document.head.append(style);
    fit();
  });
  document.addEventListener('pointerdown',()=>{touching=true},true);
  for(const name of ['pointerup','pointercancel','blur'])window.addEventListener(name,()=>{touching=false},true);
  document.addEventListener('click',e=>{
    if(e.target.closest('#rack-bypass')) invoke('rack_bypass');
    if(e.target.closest('#rack-sync')) invoke('rack_sync');
  });
  // Host callbacks can arrive with no open editor. Pull a fresh document only on recall
  // or automation, and never replace the control beneath an active gesture.
  setInterval(async()=>{
    const app=window.__app;
    if(busy||!app?.rpc||!id('rack-bypass')) return;
    busy=true;
    try {
      const t=await invoke('rack_status');
      id('rack-bypass')?.classList.toggle('on',t.bypass);
      id('rack-sync')?.classList.toggle('on',t.sync);
      const brand=document.querySelector('.brand small');
      if(brand && brand.textContent!=='VST3 · RACK') brand.textContent='VST3 · RACK';
      const hostTempo=t.sync&&t.tempo>0;
      const bpm=hostTempo?t.tempo:t.manual;
      // Only a project recall replaces the stored manual tempo. Follow the
      // host's changing tempo on the LCD without rebuilding the rack or recording edits.
      if(t.recall){
        app.settings.bpm=t.manual;
        app.engine.bpm=t.manual;
      }
      const liveTempo=hostTempo?t.tempo:undefined;
      if(t.recall||app.hostTempo!==liveTempo){
        app.hostTempo=liveTempo;
        app.refreshDelay();
      }
      const rate=id('rack-rate');
      if(rate) rate.textContent=(t.rate/1000).toFixed(1)+' kHz';
      const field=id('bpm');
      if(field){
        field.disabled=!!hostTempo;
        if(document.activeElement!==field) field.value=String(Math.round(bpm*100)/100);
      }
      if(id('btn-tap')) id('btn-tap').disabled=!!hostTempo;
      if(t.rig) queued=t;
      if(!queued || touching || (!queued.recall&&performance.now()-changed<220))return;
      const {rig,recall}=queued;queued=null;
      if(recall){
        app.catalog.load(rig,undefined,'DAW');
        app.catalog.clear_history();
        app.selected='amp';
      }else{
        app.catalog.follow_host(rig);
      }
      app.store.changed('structure',{source:'host'});
    }finally{busy=false}
  },100);
})();

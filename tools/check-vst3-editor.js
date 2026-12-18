// Only embedded by cargo build -p gc-vst3 --features editor-test.
// Run the resulting bundle in Steinberg EditorHost with an isolated GC_DOCUMENTS_DIR.
(() => {
  const log = msg => window.ipc.postMessage('QA ' + msg);
  window.addEventListener('error', e => log('ERROR '+(e.message||e.target?.src)),true);
  window.addEventListener('unhandledrejection', e=>log('REJECTION '+e.reason));
  const later=ms=>new Promise(r=>setTimeout(r,ms));
  const check=(v,name)=>{if(!v)throw Error(name)};
  window.addEventListener('DOMContentLoaded',async()=>{
    log('page loaded');
    const warn = console.warn;
    console.warn = (...args) => { log('WARN '+args.join(' ')); warn(...args); };
    try{
      for(let i=0;i<120&&!window.__app?.rpc;i++) await later(100);
      check(window.__app?.rpc,'No UI: '+document.body.innerText.slice(0,200));
      const app=window.__app;
      const call=(k,v={})=>app.rpc(k,v);
      const q=selector=>document.querySelector(selector);
      check(q('#rack-bypass')&&q('#btn-tuner')&&q('#rack-sync')&&!q('#src-di'),'Host transport');
      for(let i=0;i<60&&!q('.amp-desc');i++) await later(80);
      check(q('.amp-desc'),'Amplifier');
      log('opened '+innerWidth+'x'+innerHeight+' / '+app.presets.length+' presets / '+document.body.scrollWidth);
      const {added}=await call('chain.add',{pedal:'gc.clarinot-clean',index:0});
      check(added,'Pedal missing');
      await call('chain.add',{pedal:'gc.spring',after:'cab'});
      await call('chain.move',{target:'eq',before:'amp'});
      await call('param.set',{target:'cab',param:'b.on',value:true});
      await call('param.set',{target:'delay',param:'feedback',value:0.63});
      await call('param.set',{target:'amp',param:'depth',value:0.78});
      for (const target of [added,'cab','delay','eq','reverb','amp']){
        await call('ui.select',{target});
        await later(130);
        check(q('#stage').childElementCount>0,'Missing stage '+target);
        log('stage '+target+' / '+q('#stage').textContent.trim().slice(0,42));
      }
      const bounds=s=>q(s).getBoundingClientRect();
      check(bounds('.presetbar').left>=bounds('#io-in').right && bounds('.presetbar').right<=bounds('#io-out').left,'Topbar');
      await call('ui.select',{target:'cab'});
      const click=async selector=>{
        for(let i=0;i<40&&!q(selector);i++) await later(60);
        check(q(selector),'Control missing '+selector);
        q(selector).click();
        await later(140);
      };
      await call('ui.select',{target:'amp'});
      const readVoices=async expected=>{
        const voices=r=>[r.amp.channel,r.amp.channels.rhythm.voice,r.amp.channels.lead.voice].join('/');
        check(voices(await call('state.raw'))===expected,'UI '+expected);
        let actual;
        for(let i=0;i<20;i++){
          actual=voices(await window.__TAURI__.core.invoke('rack_open'));
          if(actual===expected) return log('UI and VST3 '+expected);
          await later(50);
        }
        throw Error('VST3 '+actual+' expected '+expected);
      };
      await click('[data-channel="rhythm"]');
      await click('[data-voice="punch"]');
      await readVoices('rhythm/punch/classic');
      check(q('[data-voice="punch"][aria-pressed="true"]'),'Punch switch');
      await click('#btn-overview');
      await click('.ov-amp [data-channel="lead"]');
      await click('.ov-amp [data-voice="sustain"]');
      await readVoices('lead/punch/sustain');
      await call('ui.select',{target:'amp'});
      await later(250);
      check(q('[data-voice="sustain"][aria-pressed="true"]'),'Sustain from overview');
      check(bounds('.power-amp').right<=bounds('.amp-bar').right,'Amp bar overflow');
      await click('[data-channel="crunch"]');
      await readVoices('crunch/punch/sustain');
      check(!q('.amp-voices'),'Unexpected voice on Crunch');
      await call('ui.select',{target:'delay'});
      await click('[data-sync="1/8"]');
      const manual=app.settings.bpm;
      app.hostTempo=90;
      app.refreshDelay();
      const delay=()=>q('[data-rack="delay"] .lcd-text').textContent;
      check(delay().includes('333 ms') && delay().includes('90 BPM'),'Host tempo LCD '+delay());
      app.hostTempo=undefined;
      app.refreshDelay();
      check(app.settings.bpm===manual && delay().includes(Math.round(30000/manual)+' ms'),'Manual tempo lost');
      await call('ui.select',{target:'cab'});
      await click('.s-a [data-speaker="2"]');
      await click('.s-b [data-speaker="4"]');
      check(bounds('.aim-b').top>bounds('.aim-a').top+60,'Speaker rows');
      await click('.s-b [data-speaker="2"]');
      check(bounds('.aim-a').bottom<bounds('.aim-b').top,'Overlapping mic handles');
      check(q('.s-a [data-speaker="2"]').getAttribute('aria-pressed')==='true','A lost routing');
      await click('.s-b .ms-focus');
      check(q('.cab-pic.close .aim-b[data-speaker="2"]')&&q('.cab-caption').textContent.includes('#2'),'Close-up');
      await click('#btn-settings');
      check(q('#measure-input')&&!q('#set-output-device')&&!q('[data-set-tab="midi"]'),'Host input panel');
      await click('#measure-input');
      check(q('#measure-input').disabled&&q('#input-reading').textContent.length,'Start input measurement');
      await click('.settings-bg .close');
      await later(300);
      const d=await window.__TAURI__.core.invoke('rack_open');
      check(d.amp.channels.rhythm.voice==='punch'&&d.amp.channels.lead.voice==='sustain','Voices not stored '+JSON.stringify(d.amp));
      check(d.cab.mics.a.speaker===2&&d.cab.mics.b.speaker===2,'Speaker routing not stored');
      check(d.chain[0].uid===added&&d.chain.findIndex(x=>x.kind==='eq')<d.chain.findIndex(x=>x.kind==='amp'),'Order');
      check(d.cab.mics.b.on&&Math.abs(d.delay.feedback-0.63)<.01&&Math.abs(d.amp.channels.crunch.depth-.78)<.01,'Bridge');
      log('PASS rack, amp, Punch, Sustain, whole chain, dual mic, effects, chain order, 4x12 speaker routing, sync LCD and track input panel');
    }catch(e){log('FAIL '+e.message+' '+e.stack);}
  });
})();

import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';

async function renderer(api){
  const {port,origin,wait}=api;
  const tab=await wait(async()=>{
    const views=await (await fetch('http://127.0.0.1:'+Number(port)+'/json/list')).json();
    return views.find(t=>t.type==='page'&&t.url===origin+'index.html');
  },'Dock renderer',19000);
  const ws=new WebSocket(tab.webSocketDebuggerUrl);
  await new Promise((ok,fail)=>{ws.onopen=ok;ws.onerror=fail;});
  let id=0;
  const send=(method,params={})=>new Promise((ok,fail)=>{
    const k=++id;
    const timer=setTimeout(()=>fail(Error('Renderer stopped: '+method)),6000);
    ws.onmessage=({data})=>{
      const m=JSON.parse(data);
      if(m.id!==k)return;
      clearTimeout(timer);
      if(m.error||m.result.exceptionDetails)fail(Error('Lyric command failed: '+method));
      else ok(m.result);
    };
    ws.send(JSON.stringify({method,params,id:k}));
  });
  const read=async expression=>(await send('Runtime.evaluate',{expression,returnByValue:true})).result.value;
  // No player names, track metadata, titles or real lyric contents go in the receipts.
  const state=()=>read('(()=>{const s=window.dockLyricsState;if(!s)return null;const {current,next,...safe}=s;const layer=document.querySelector("#dock-lyrics"),bg=layer.querySelector(".lyric-background");return {...safe,empty:current==="当前无可控媒体 · 点按返回图标",textPresent:!!current,background:getComputedStyle(bg).opacity,fg:getComputedStyle(layer).getPropertyValue("--lyric-color"),main:parseFloat(getComputedStyle(document.querySelector("#lyric-current")).fontSize),w:innerWidth,h:innerHeight}})()');
  return {state,send,close:()=>ws.close()};
}

export default async function test({api,check,input,click,patch}){
  const {go,wait,request,json,picture,output,evaluate}=api;
  const media=(action,name)=>request('media',{action,name});
  await go('lyrics');
  await click('[data-lyric-preset=aurora]');
  const field=(name,value)=>input('[data-lyric-field='+name+']',value);
  await field('fontSize',29);
  await field('backgroundTheme','pine');
  await field('backgroundOpacity',75);
  await field('backgroundMotion',true);
  await field('widthMode','fixed');
  await field('width',760);
  await wait(()=>evaluate('observed.messages.widgets?.lyrics.appearance?.width===760'),'custom style persisted');
  await picture('lyric-settings.png');
  await media('show');
  const view=await renderer(api);
  try{
    const settled=async(name,match)=>{
      let last=null;
      const state=await wait(async()=>{
        last=await view.state();
        return last?.active&&last.opacity===1&&last.iconsHidden&&!last.moving&&match(last)&&last;
      },'settled lyric '+name,11500).catch(async e=>{await json('last-lyric.json',last);throw e;});
      await media('ready');
      await json(name+'.json',state);
      if(state.empty){
        const pic=await view.send('Page.captureScreenshot',{format:'png',fromSurface:true,captureBeyondViewport:false});
        await fs.writeFile(path.join(output,name+'.png'),Buffer.from(pic.data,'base64'));
        await media('photo','native-'+name+'.png');
      }
      return state;
    };
    const first=await settled('pine',s=>s.appearance.backgroundTheme==='pine'&&s.main===29&&s.width===760);
    assert.equal(first.background,'0.75');
    assert.equal(first.fg,'#edfff8');
    assert(first.textPresent&&first.appearance.backgroundMotion);
    await check('Custom font size, fixed width, album style effects and icon acknowledgement reached the live lyric surface');
    await delay(3300);
    const lease=await view.state();
    assert(lease.active&&lease.iconsHidden&&lease.iconSequence>first.iconSequence);
    await check('Renewed the hidden icon lease and kept lyrics visible past the watchdog');
    await click('[data-lyric-preset=gold]');
    await field('backgroundTheme','wallpaper');
    await field('backgroundOpacity',90);
    const second=await settled('wallpaper',s=>s.appearance.backgroundTheme==='wallpaper'&&s.appearance.texture==='gradient'&&s.background==='0.9');
    assert.equal(second.appearance.font,'song');
    await go('appearance');
    await patch({reducedMotion:true});
    await settled('still',s=>s.reduced);
    await check('Changed lyric material in place, switched to wallpaper colours and respected reduced motion');
    await media('toggle');
    await media('return');
    await media('show');
    const again=await settled('reopen',s=>s.appearance.font==='song');
    await view.send('Input.dispatchMouseEvent',{type:'mousePressed',x:Math.round(again.w/2),y:Math.round(again.h*.6),button:'left',buttons:1,clickCount:1});
    await view.send('Input.dispatchMouseEvent',{type:'mouseReleased',x:Math.round(again.w/2),y:Math.round(again.h*.6),button:'left',buttons:0,clickCount:1});
    await media('return');
    await check('Menu toggle and click on the pill each restored the native Dock');
  }finally{view.close();}
}

// Exercise the packaged workbench via Windows commands and its DOM. Labels and
// scroll geometry use the same measurement script as the installed application.
import fs from 'node:fs/promises';
import path from 'node:path';
import readline from 'node:readline';
import assert from 'node:assert/strict';
import {setTimeout as delay} from 'node:timers/promises';
const [, , port, mode, output, profile] = process.argv;
const fixture = path.join(profile, 'reference');
const input = readline.createInterface({input:process.stdin});
const request = (kind, fields = {}) => new Promise((resolve, reject) => {
  input.once('line', line => {
    if(line==='ok')return resolve();
    try{resolve(JSON.parse(line));}catch{reject(new Error('Fixture stopped'));}
  });
  process.stdout.write(JSON.stringify({kind,...fields})+'\n');
});
const log = line => request('log', {line});
const json = (file, data) => fs.writeFile(path.join(output,file), JSON.stringify(data,null,2));
const wait = async (probe,label,timeout=13000) => {
  const until = Date.now()+timeout;
  do {const value = await probe(); if(value) return value; await delay(40);} while(Date.now()<until);
  throw Error('Waiting for '+label);
};
const origin = 'https://prism-workspace.local/';
const pages = ['welcome','startup','appearance','glass','weather','components','launcher','dock','lyrics',
  'shortcuts','displays','performance','npu','companion','updates','apps'];
const target = await wait(async()=>{
  const tabs = await (await fetch('http://127.0.0.1:'+Number(port)+'/json/list')).json();
  return tabs.find(tab => tab.type==='page' && tab.url===origin+'workspace.html');
}, 'the local workbench renderer');
const ws = new WebSocket(target.webSocketDebuggerUrl);
await new Promise((resolve,reject) => { ws.onopen=resolve;ws.onerror=reject; });
const calls = new Map(),errors = [];
let serial=0;
ws.onmessage=({data})=>{
  const {id,method,params,result,error}=JSON.parse(data);
  if(id && calls.has(id)){
    const [ok,fail,timer]=calls.get(id);
    clearTimeout(timer);calls.delete(id);
    if(error)fail(new Error(JSON.stringify(error)));else ok(result);
  }
  if(method==='Runtime.exceptionThrown') errors.push(params.exceptionDetails.exception?.description||params.exceptionDetails.text);
  if(method==='Log.entryAdded' && params.entry.level==='error') errors.push(params.entry.text);
};
const command=(method,params={})=>new Promise((resolve,reject)=>{
  const id=++serial;
  const timer=setTimeout(()=>{calls.delete(id);reject(Error('Timed out on '+method));},20000);
  calls.set(id,[resolve,reject,timer]);ws.send(JSON.stringify({id,method,params}));
});
const evaluate=async expression=>{
  const {result,exceptionDetails}=await command('Runtime.evaluate',{expression,returnByValue:true,awaitPromise:true,userGesture:true});
  if(exceptionDetails)throw new Error(exceptionDetails.exception?.description || exceptionDetails.text);
  return result.value;
};
// The host publishes partial snapshots while resolving icons. An empty set of
// <img> nodes passes every(img.complete), even when only placeholders exist.
function appFrame(){
  if(!workspaceProbe.ready('apps'))return null;
  const feedback=document.querySelector('#apps-feedback');
  if(feedback.dataset.state==='error')throw Error('Application library scan failed');
  if(feedback.getAttribute('aria-busy')!=='false'||feedback.textContent.includes('正在更新应用库'))return null;
  const grid=document.querySelector('.apps-grid'),page=document.querySelector('#apps-page').getBoundingClientRect();
  const tiles=[...grid.querySelectorAll('.apps-tile')];
  const icons=[...grid.querySelectorAll('img')];
  if(!tiles.length||!icons.length||icons.some(img=>!img.complete||!img.naturalWidth||!img.naturalHeight)||
    tiles.some(t=>!t.querySelector('.apps-icon img,.apps-folder-preview')))return null;
  const box=grid.getBoundingClientRect(),pager=document.querySelector('.apps-pagination').getBoundingClientRect();
  const inside=(a,b)=>a.top>=b.top-.75&&a.left>=b.left-.75&&a.bottom<=b.bottom+.75&&a.right<=b.right+.75;
  const clipped=tiles.filter(t=>{
    const tile=t.getBoundingClientRect();
    return !inside(tile,box)||[...t.querySelectorAll('.apps-icon,img,.apps-name,.apps-detail')].some(n=>
      !inside(n.getBoundingClientRect(),tile)||n.scrollHeight>n.clientHeight+1);
  }).length;
  const geometry={tiles:tiles.length,icons:icons.length,clipped,height:grid.clientHeight,scrollHeight:grid.scrollHeight,
    page:document.querySelector('.apps-page-count').textContent,
    pagination:inside(pager,page)&&pager.top>=box.bottom-.75&&pager.height>0};
  // Keep identifiers and icon URLs transient. Only anonymous geometry goes into the report.
  return {geometry,signature:JSON.stringify([geometry,tiles.map(t=>t.dataset.appId),icons.map(img=>img.currentSrc)])};
}
async function ready(name){
  if(name!=='apps')return wait(()=>evaluate('workspaceProbe.ready('+JSON.stringify(name)+')'),name+' renderer');
  let signature,changed;
  const frame=await wait(async()=>{
    const state=await evaluate('('+appFrame+')()');
    if(!state){signature=undefined;return false}
    if(state.signature!==signature){signature=state.signature;changed=Date.now();return false}
    return Date.now()-changed>=220&&state.geometry;
  },'completed application scan and stable visible icons',45000);
  assert.equal(frame.clipped,0,'Clipped application icons or text');
  assert(frame.scrollHeight<=frame.height+1&&frame.pagination,'Application grid or pagination does not fit');
  return frame;
}
const go=async page=>{
  assert.equal(await evaluate('workspaceProbe.open('+JSON.stringify(page)+')'),true);
  await ready(page);
  await delay(350);
};
const picture=async (file,exact=true)=>{
  let options={format:'png',fromSurface:true,captureBeyondViewport:false};
  const [width,height,ratio]=await evaluate('[innerWidth,innerHeight,devicePixelRatio]');
  const original=width===1001&&ratio===1;
  if(original)options.clip={x:0,y:0,width:1000*2/3,height:720*2/3,scale:1};
  const image=Buffer.from((await command('Page.captureScreenshot',options)).data,'base64');
  await fs.writeFile(path.join(output,file),image);
  if(exact){
    assert(Math.abs(image.readUInt32BE(16)-(original?1000:Math.round(width*ratio)))<=1,file+' width');
    assert(Math.abs(image.readUInt32BE(20)-Math.round(height*ratio))<=1,file+' height');
  }
  await request('photo',{name:'native-'+file});
};
async function obtainFixture(){
  await evaluate('window.workspaceMessages={}; chrome.webview.addEventListener("message",event=>{const m=event.data;if(m.type)workspaceMessages[m.type]=m;});true');
  await request('open',{id:16});
  await wait(()=>evaluate('workspaceMessages.layout && workspaceMessages.settings && !!workspaceMessages.widgets'),'layout and settings');
  const settingsLayout=await evaluate('workspaceMessages.layout');
  await request('open',{id:12});
  await wait(()=>evaluate('workspaceMessages.apps?.snapshot.entries.length && workspaceMessages["apps-loading"]?.loading===false'),'application scan',45000);
  await ready('apps');
  const messages=await evaluate('["layout","settings","startup","weather-location","npu-status","updates","widgets","runtime","apps"].map(key=>workspaceMessages[key]).filter(Boolean)');
  messages.push({...messages[0],type:'apps-layout'});
  messages[0]=settingsLayout;
  const apps=messages.find(m=>m.type==='apps').snapshot;
  await fs.mkdir(path.join(fixture,'icons'),{recursive:true});
  // Test data remains local. Launch targets and display device paths are not
  // required by the comparison host. At 1000 × 720 the installed WebView fits
  // three rows while the 150% Rust client fits two. Supply both first pages.
  const urls = await evaluate(`(()=>{
    const grid=document.querySelector('.apps-grid'),snapshot=workspaceMessages.apps.snapshot;
    const columns=Number(grid.style.getPropertyValue('--apps-columns'));
    const urls=new Set([...grid.querySelectorAll('img')].map(img=>img.src));
    const entries=snapshot.entries.filter(e=>e.kind!=='action'&&!e.folder);
    const folders=snapshot.folders.map(f=>({...f,kind:'folder'}));
    const first=entries.concat(folders).sort((a,b)=>a.order-b.order||a.name.localeCompare(b.name,'zh-CN')).slice(0,3*columns);
    for(const entry of first){
      const items=entry.kind==='folder'
        ?snapshot.entries.filter(e=>e.folder===entry.id).sort((a,b)=>a.order-b.order).slice(0,4):[entry];
      for(const item of items){
        if(!item.icon)throw Error('Missing icon on the installed comparison page');
        urls.add(item.icon);
      }
    }
    return [...urls];
  })()`);
  for (const item of apps.entries) {
    delete item.path;
    item.icon=urls.includes(item.icon) ? item.icon.slice(origin.length) : '';
  }
  for(const m of messages) if(m.type==='settings')m.snapshot.monitors.forEach((d,i)=>d.id='monitor-'+i);
  const images=['wallpaper.png',...urls.map(u=>{
    if(!u.startsWith(origin+'icons/'))throw Error('Unexpected icon URL');
    return u.slice(origin.length);
  })];
  for(const file of images) {
    if(!/^(?:wallpaper|icons\/[0-9-]+)\.png$/.test(file))throw Error('Unexpected resource');
    const src=JSON.stringify(origin+file);
    const data=await evaluate('(async()=>{const image=new Image();image.src='+src+';await image.decode();const c=document.createElement("canvas");c.width=image.naturalWidth;c.height=image.naturalHeight;c.getContext("2d").drawImage(image,0,0);return c.toDataURL("image/png").split(",")[1];})()');
    await fs.writeFile(path.join(fixture,file),Buffer.from(data,'base64'));
  }
  await fs.writeFile(path.join(fixture,'messages.json'), JSON.stringify(messages));
  await log('Matched workbench inputs: '+apps.entries.length+' applications and actions, '+urls.length+' first-page icons, '+messages.length+' host messages.');
}
async function capture(){
  // A guarded capture ends on any user input. Resume only verified frames.
  // Keep the original host messages for the installed-version comparison.
  const resume=process.env.PRISMGLASS_RESUME_CAPTURE==='1';
  const saved=resume ? await fs.readFile(path.join(output,'measurements.json'),'utf8')
    .then(JSON.parse).catch(e=>{if(e.code!=='ENOENT')throw e;}) : null;
  const {captures=[],completed=[],sessions=[]}=saved||{};
  if(!saved)await obtainFixture();
  else await fs.access(path.join(fixture,'messages.json'));
  assert.deepEqual(completed,pages.slice(0,completed.length));
  const physical=JSON.parse(await fs.readFile(path.join(output,'native.json'),'utf8')).physical;
  for(const c of captures){
    assert(pages.includes(c.page)&&Number.isInteger(c.segment));
    assert.equal(c.file,c.page+(c.segment?'-scroll-'+String(c.segment).padStart(2,'0'):'')+'.png');
    await fs.access(path.join(output,c.file));
    if(physical)await fs.access(path.join(output,'native-'+c.file));
  }
  const checkpoint=async()=>{
    await json('progress.tmp',{captures,completed,sessions});
    await fs.rename(path.join(output,'progress.tmp'),path.join(output,'measurements.json'));
  };
  const geometry=c=>[c.width,c.height,c.dpr,c.expanded,c.scroll.map(s=>
    [s.key,s.scrollTop,s.scrollLeft,s.clientWidth,s.clientHeight,s.scrollHeight,s.scrollWidth])];
  sessions.push({started:new Date().toISOString(),firstRegion:captures.length});
  for(const page of pages){
    if(completed.includes(page))continue;
    if(page==='apps'){await request('open',{id:12});await ready(page);}
    else await go(page);
    await evaluate('workspaceProbe.reset()');
    const existing=captures.filter(c=>c.page===page);
    for(let segment=0;segment<64;segment++){
      await delay(180);const frame=await ready(page);
      const file=page+(segment?'-scroll-'+String(segment).padStart(2,'0'):'')+'.png';
      const measurement=await evaluate('workspaceProbe.measure()');
      if(page==='apps')measurement.appGrid=frame;
      assert.equal(measurement.page,page);
      if(segment<existing.length){
        assert.equal(existing[segment].file,file);
        assert.deepEqual(geometry(measurement),geometry(existing[segment]),'Changed viewport on resume: '+file);
      }else{
        await picture(file);
        captures.push({...measurement,file,segment});
      }
      const more=await evaluate('workspaceProbe.next()');
      assert.deepEqual(errors,[]);
      if(!more)completed.push(page);
      if(segment>=existing.length||!more)await checkpoint();
      if(!more)break;
    }
    assert(completed.includes(page),'Truncated capture on '+page);
  }
  assert.deepEqual(completed,pages);
  await log('Verified '+pages.length+' pages and '+captures.length+' visible regions.');
}
async function run(){
  await command('Runtime.enable');
  await command('Log.enable');
  await command('Page.enable');
  if(mode==='Diagnostics'){
    for(let i=0;i<5;i++){
      const runtime=await evaluate('({state:document.readyState,visible:document.visibilityState,inner:[innerWidth,innerHeight],page:window.PrismWorkspace?.state.page,settings:!!window.PrismWorkspace?.state.settings,glass:typeof window.PrismGlassRenderer,canvas:[document.querySelector("#glass")?.width,document.querySelector("#glass")?.height],messages:performance.getEntriesByType("resource").map(e=>[e.name.split("/").pop(),e.responseStatus])})');
      await log(JSON.stringify({...runtime,errors}));
      if(i===1)await command('Page.reload',{ignoreCache:true});
      await delay(700);
    }
    return;
  }
  const state=await evaluate('({url:location.href,ready:document.readyState,page:window.PrismWorkspace?.state.page,section:window.PrismWorkspace?.state.section,width:innerWidth,height:innerHeight,dpr:devicePixelRatio,version:navigator.userAgent,glass:!!document.getElementById("glass")?.getContext("webgl"),active:document.hasFocus()})');
  await json('webview.json',state);await log(JSON.stringify(state));
  assert.equal(await evaluate(await fs.readFile(new URL('InstalledWorkspace.js',import.meta.url),'utf8')),true);
  if(mode==='Probe'){
    await delay(420);
    await picture('workbench.png',false);
    for(const page of ['appearance','glass','weather','components','lyrics','displays','updates','apps']){
      await go(page);
      if(page==='apps')await wait(()=>evaluate('!!document.querySelector(".apps-grid img")'),'application icons',30000);
      await picture('probe-'+page+'.png',false);
    }
  }else if(mode==='Capture')await capture();
  else await (await import('./WorkspaceCases.mjs')).default({mode,profile,json,go,picture,log,request,evaluate,wait,command,ready,output,pages,origin,port});
  assert.deepEqual(errors,[]);
}
try {await run();}
catch(error){
  await picture('failure.png',false).catch(()=>{});
  await json('failure.json',{error:String(error),body:await evaluate('document.body.innerText.slice(0,1000)').catch(()=>null)});
  throw error;
}finally{
  await json('errors.json',errors);
  ws.close();input.close();
}

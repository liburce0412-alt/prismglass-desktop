import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
import {setTimeout as delay} from 'node:timers/promises';

// Page functions run against the actual control elements, including the
// cross-document parameter editor. Host messages are observed, never forged.
export default async function exercise(api) {
  const {mode,profile,output,json,go,picture,log,request,evaluate,wait,command,ready}=api;
  const call = (fn,...args)=>evaluate('('+fn.toString()+')(...'+JSON.stringify(args)+')');
  const record=[];
  const check=async (name,detail={})=>{
    record.push({name,...detail});
    await json('checks.json',record);
    await log(name);
  };
  const fileFromOutput=async name=>JSON.parse(await fs.readFile(path.join(output,name),'utf8'));
  const file=async name=>JSON.parse(await fs.readFile(path.join(profile,name),'utf8'));
  const click=(selector,editor=false)=>call((selector,editor)=>{
    const doc=editor?document.getElementById('glass-editor').contentDocument:document;
    const el=doc.querySelector(selector);
    if(!el||el.disabled)throw new Error('Missing control '+selector);
    el.click();
  },selector,editor);
  const input=(selector,value,editor=false)=>call((selector,value,editor)=>{
    const doc=editor?document.getElementById('glass-editor').contentDocument:document;
    const el=doc.querySelector(selector);
    if(!el||el.disabled)throw new Error('Missing control '+selector);
    if(el.type==='checkbox') {
      if(el.checked!==value)el.click();
    }else{
      el.value=value;
      if(el.value!==String(value))throw Error('Unsupported '+selector+' '+value);
      for(const type of ['input','change'])el.dispatchEvent(new Event(type,{bubbles:true}));
    }
  },selector,value,editor);
  await call(()=>{
    window.observed={saved:0,errors:[],messages:{},live:0};
    window.chrome.webview.addEventListener('message',({data})=>{
      if(data.type==='saved')observed.saved++;
      if(data.type==='error'||data.type==='action-error')observed.errors.push(data.message);
      if(data.type==='optical-frame')observed.live++;
      observed.messages[data.type]=data;
    });
    window.chrome.webview.addEventListener('sharedbufferreceived',()=>observed.live++);
  });
  const idle=()=>wait(async()=>{
    const state=await evaluate('({sent:!!PrismWorkspace.state.sent,pending:Object.keys(PrismWorkspace.state.pending),blocked:PrismWorkspace.state.blocked,errors:observed.errors})');
    assert.deepEqual(state.errors,[]);
    assert(!state.blocked,'settings blocked');
    return !state.sent&&!state.pending.length;
  },'the save acknowledgement');
  const snapshot=()=>evaluate('PrismWorkspace.state.settings');
  const saved=async(expected,action)=>{
    const before=await evaluate('observed.saved');
    await action();
    await wait(async()=>{
      assert.deepEqual(await evaluate('observed.errors'),[]);
      return await evaluate('observed.saved')>before;
    },'saved '+Object.keys(expected).join(','));
    await idle();
    const state=await snapshot();
    for(const [key,value] of Object.entries(expected))assert.deepEqual(state[key],value,key);
    return state;
  };
  const patch=async values=>saved(values,async()=>{
    for(const [key,v] of Object.entries(values))await input('[data-setting="'+key+'"]',v);
  });
  const assertRestored=async()=>{
    const cfg=await snapshot(),appearance=await file('appearance.json'),lyrics=await file('dock-lyrics.json');
    for(const [k,v] of Object.entries({
      theme:'Astro',trafficLights:'right',textScale:130,reducedMotion:false,layoutLocked:true,
      gridColumns:7,showLabels:false,hotkey:'Ctrl+Alt+Shift+F8',glassOpacity:85,liveGlassBackground:false,
      windowAnimations:false,stageMaxWidth:82,stageMaxHeight:77,stageGroupLayout:'grid',
      stageSingleSize:'remember',stageHideCovered:false,pauseOnBattery:true,pauseOnRemote:false,
      pauseOnPowerSaver:false,manualPaused:false,
    })){
      assert.deepEqual(cfg[k],v,k);
      assert.deepEqual(({liveGlassBackground:false,...appearance})[k],v,'saved '+k);
    }
    assert.equal(cfg.glassStyle,cfg.glassPresets[0].id);
    assert.equal(cfg.glassPresets[0].name,'内屏 · 光学');
    assert.equal(cfg.glassPresets[0].baseStyle,'C');
    assert.equal(cfg.dockIconSize,56);
    assert.equal(cfg.dockAutoHide,false);
    assert.equal(cfg.leftAutoHide,false);
    assert.equal(cfg.rightAutoHide,false);
    assert.equal(cfg.topAutoHide,false);
    assert.equal(cfg.monitors[0].edge,'right');
    assert.equal(cfg.monitors[0].dockOffset,22);
    assert(cfg.desktopWidgets.includes('YearDots'));
    assert(cfg.autoHideWidgets.includes('YearDots'));
    assert(lyrics.enabled&&!lyrics.online&&!lyrics.holdGaps);
    assert.equal(lyrics.offsetMs,200);
    assert.equal(lyrics.appearance.effect,'wave');
    assert.equal(lyrics.appearance.backgroundTheme,'pine');
    assert.equal(lyrics.appearance.fontSize,29);
    await check('Verified persisted workbench, display, widget, Dock, lyric and glass values');
  };
  if(mode==='Lyrics'){
    await (await import('./WorkspaceLyrics.mjs')).default({api,call,check,input,click,patch});
  }else if(mode==='Windows'||mode==='Narrow'){
    await (await import('./WorkspaceWindows.mjs')).default({api,call,check,patch,saved,click});
  }else if(mode==='Controls'){
    await ready('welcome');
    assert.equal(await evaluate('document.querySelector(".welcome-peace span").textContent'),'我们的心愿是世界和平');
    assert.equal(await evaluate('document.querySelector("#settings-search").nextElementSibling.id'),'settings-nav');
    await input('#settings-query','红绿灯');
    await click('#settings-search-results button');
    await ready('appearance');
    await click('#section-back');
    await ready('welcome');
    await click('#section-forward');
    await ready('appearance');
    await patch({trafficLights:'right',reducedMotion:true});
    await saved({theme:'Astro'},()=>click('.theme-preview [data-theme=Astro]'));
    await delay(300);
    await picture('right-astro.png');
    await saved({theme:'Sky'},()=>click('.theme-preview [data-theme=Sky]'));
    await patch({trafficLights:'left',reducedMotion:false});
    await saved({layoutLocked:true},()=>click('#layout-lock'));
    await check('Searched settings, navigated back and forward, switched both themes and button sides, toggled motion, locked the layout');
    await go('glass');
    await patch({glassOpacity:85});
    await wait(()=>call(()=>{
      const editor=document.getElementById('glass-editor')?.contentDocument;
      const slider=document.querySelector('[data-setting="glassOpacity"]');
      return editor?.getElementById('scene')?.style.clipPath.startsWith('inset(')
        && editor.body.dataset.theme===document.body.dataset.theme
        && slider?.style.getPropertyValue('--fraction')==='0.625';
    }),'preview background clipped to stage, editor theme and strength synchronized');
    if((await fileFromOutput('native.json')).sampleWallpaper) {
      await patch({liveGlassBackground:true});
      await patch({liveGlassBackground:false});
    }
    for(const style of 'ABCDEFGHIJ'){
      await saved({glassStyle:style},()=>click('[data-select-preset="'+style+'"]',true));
    }
    await saved({glassStyle:'C'},()=>click('#preset-C',true));
    const parameter=await call(()=>{
      const el=document.getElementById('glass-editor').contentDocument.querySelector('[data-parameter=refraction][type=range]');
      return Math.abs(el.valueAsNumber-Number(el.min)) < .001?Number(el.max):Number(el.min);
    });
    const glass=await saved({},()=>input('[data-parameter=refraction][type=range]',parameter,true));
    assert.equal(glass.glassOverrides.C.refraction,parameter);
    assert.equal(await call(()=>{
      const el=document.getElementById('glass-editor').contentDocument.querySelector('[data-parameter=refraction][type=range]');
      return el.style.getPropertyValue('--fraction')===(el.valueAsNumber===Number(el.min)?'0':'1');
    }),true);
    const name=async (selector,label)=>saved({},async()=>{
      await click(selector,true);
      await input('#preset-name',label,true);
      await evaluate('document.getElementById("glass-editor").contentDocument.getElementById("preset-name-form").requestSubmit()');
    });
    const custom=await name('#save-preset','内屏测试');
    assert.equal(custom.glassPresets[0].parameters.refraction,parameter);
    const current=await name('#rename-preset','内屏 · 光学');
    assert.equal(current.glassPresets[0].name,'内屏 · 光学');
    await check('Selected ten glass styles, edited refraction, saved and renamed a custom material',{parameter});
    await go('weather');
    await input('#weather-query','南昌');
    await click('#weather-search');
    await wait(()=>evaluate('!!document.querySelector(".weather-result")'),'offline place lookup');
    assert.match(await evaluate('document.querySelector(".weather-result").innerText'),/南昌|Nanchang/i);
    await click('.weather-result');
    await wait(()=>evaluate('/南昌|Nanchang/i.test(document.querySelector("#weather-current").textContent)'),'weather location');
    await check('Selected Nanchang from offline results');
    await go('components');
    await patch({topAutoHide:false,dockAutoHide:false,leftAutoHide:false,rightAutoHide:false});
    await saved({desktopWidgets:['YearDots'],autoHideWidgets:['YearDots']},async()=>{
      await input('[data-widget=YearDots]',true);
      await input('[data-auto-hide-widget=YearDots]',true);
    });
    for(const [side,order,hidden] of [[1,'leftCardOrder','hiddenLeftCards'],[2,'cardOrder','hiddenCards']]){
      const prefix='.component-settings>.component-group:nth-child('+(side+1)+') ';
      const first=await call(prefix=>document.querySelector(prefix+'[data-visibility]').dataset.visibility,prefix);
      const config=await saved({},()=>click(prefix+'.component-order button:not(:disabled)'));
      assert.equal(config[order][1],first);
      await saved({[hidden]:[first]},()=>click(prefix+'[data-visibility="'+first+'"]'));
    }
    await check('Enabled a desktop card, auto-hide and reorder/visibility on both rails');
    await go('launcher');
    await patch({gridColumns:7,showLabels:false});
    await go('dock');
    await patch({windowAnimations:false,stageHideCovered:false,stageMaxWidth:82,stageMaxHeight:77,stageSingleSize:'remember',stageGroupLayout:'grid',dockIconSize:56});
    await check('Applied grid, Dock size, animation and Stage Manager layout settings');
    await go('displays');
    for(const edge of ['left','bottom','right']){
      const cfg=await saved({},()=>input('.monitor-card select',edge));
      assert.equal(cfg.monitors[0].edge,edge);
    }
    const cfg=await saved({},()=>input('.monitor-card input[type=range]',22));
    assert.equal(cfg.monitors[0].dockOffset,22);
    for(const enabled of [false,true]){
      const result=await saved({},()=>click('.monitor-options input'));
      assert.equal(result.monitors[0].enabled,enabled);
      assert.equal(result.monitors[0].dock,true);
    }
    await check('Moved Dock to all edges and disabled/re-enabled the display in the preview');
    await go('shortcuts');
    await saved({hotkey:'Ctrl+Alt+Shift+F8'},async()=>{
      await evaluate('document.querySelector("[data-setting=hotkey]").focus()');
      for(const type of ['keyDown','keyUp'])await command('Input.dispatchKeyEvent',{type,key:'F8',code:'F8',windowsVirtualKeyCode:119,modifiers:11});
    });
    await check('Recorded Ctrl+Alt+Shift+F8 and received Win32 registration acknowledgement');
    await go('performance');
    await patch({manualPaused:true,pauseOnBattery:true,pauseOnPowerSaver:false,pauseOnRemote:false});
    await patch({manualPaused:false});
    await go('lyrics');
    for(const selector of ['#lyrics-toggle','[data-action=lyrics-earlier]','#lyrics-gaps','[data-lyric-preset=aurora]'])await click(selector);
    await input('[data-lyric-field=backgroundTheme]','pine');
    await input('[data-lyric-field=fontSize]',29);
    await wait(async()=>{const l=await file('dock-lyrics.json').catch(()=>null);return l?.appearance?.fontSize===29},'lyric preferences');
    await check('Toggled playback, gap and offset, edited the aurora preset and background');
    await go('appearance');
    await saved({theme:'Astro'},()=>click('.theme-preview [data-theme=Astro]'));
    await patch({trafficLights:'right',textScale:130});
    await delay(400);
    await picture('text-130.png');
    await assertRestored();
  }else if(mode==='Resume'){
    await ready('welcome');
    await assertRestored();
    await go('weather');
    assert.match(await evaluate('document.querySelector("#weather-current").innerText'),/南昌|Nanchang/i);
    await go('glass');
    await wait(()=>evaluate('document.getElementById("glass-editor").contentDocument.getElementById("edit-preset").value.startsWith("user-")'),'custom glass preset loaded');
    await go('lyrics');
    assert.equal(await evaluate('document.querySelector("[data-lyric-field=fontSize]").value'),'29');
    await picture('resumed-lyrics.png');
    await check('Reopened the same private profile, custom material, lyrics and weather after full process exit');
  }else if(mode==='Materials'){
    await go('glass');
    await saved({glassStyle:'I'},()=>click('[data-select-preset=I]',true));
    await delay(400);
    await picture('classic.png');
    const config=await saved({},()=>click('#desktop-serpantinum'));
    assert.equal(config.glassPresets.length,1);
    assert.equal(config.glassStyle,config.glassPresets[0].id);
    assert.equal(config.glassPresets[0].model,'serpantinum');
    await wait(()=>evaluate('document.getElementById("glass-editor").contentDocument.getElementById("edit-preset").value.startsWith("user-")'),'optical preset');
    await delay(500);
    await picture('serpantinum.png');
    await go('appearance');
    await picture('serpantinum-appearance.png');
    await go('glass');
    await saved({glassStyle:'I'},()=>click('[data-select-preset=I]',true));
    await go('appearance');
    await picture('classic-appearance.png');
    await go('glass');
    const redone=await saved({glassStyle:config.glassStyle},()=>click('#desktop-serpantinum'));
    assert.deepEqual(config.glassPresets,redone.glassPresets);
    await check('Switched Classic and Serpantinum and returned to the same editable preset without duplicating it');
  }else if(mode==='Apps'||mode==='Drag'){
    await request('open',{id:12});
    await wait(async()=>{
      const state=await evaluate('({page:PrismWorkspace.state.page,count:observed.messages.apps?.snapshot.entries.length,busy:observed.messages["apps-loading"]?.loading,visible:document.visibilityState})');
      if(state.visible==='hidden')throw new Error('App center dismissed after losing foreground');
      return state.page==='apps' && state.count && state.busy===false;
    },'full app library',45000);
    await ready('apps');
    const apps=()=>evaluate('observed.messages.apps.snapshot');
    const menu=(name,scope='.apps-menu button')=>call((name,scope)=>{
      const el=[...document.querySelectorAll(scope)].find(el=>el.textContent===name);
      if(!el||el.disabled)throw new Error('Missing menu item '+name);
      el.click();
    },name,scope);
    const context=(selector,at=0)=>call((selector,at)=>{
      const control=document.querySelectorAll(selector)[at];
      if(!control)throw new Error('Missing context menu control '+selector);
      control.dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,button:2}));
    },selector,at);
    const ok=()=>saved({},()=>click('.apps-dialog .primary'));
    const name=async val=>{
      await input('.apps-name-input',val);
      await ok();
    };
    const search=async value=>{await input('.apps-search',value);await delay(200);};
    const runKey=async(key,code,modifiers=0)=>{
      for(const type of ['keyDown','keyUp'])await command('Input.dispatchKeyEvent',{type,key,windowsVirtualKeyCode:code,modifiers});
    };
    const initial=await apps();
    const count=initial.entries.filter(e=>e.kind!=='action').length;
    assert(count>1);
    assert.equal(new Set(initial.entries.map(e=>e.id)).size,initial.entries.length);
    const dockCount=async()=>{
      const docks=(await fs.readdir(profile)).filter(p=>/^dock-[a-f0-9]+\.json$/.test(p));
      if(!docks.length)return 0;
      assert.equal(docks.length,1);
      return (await file(docks[0])).order.filter(p=>p.shortcut).length;
    };
    if(mode==='Drag'){
      await (await import('./WorkspaceWindows.mjs')).runDrag({api,call,dockCount,check,apps});
      return;
    }
    const pages=Number((await evaluate('document.querySelector(".apps-page-count").textContent')).split('/')[1]);
    const gridFrames=[];
    let visited=new Set(),icons=0;
    for(let i=0;i<pages;i++){
      const frame=await ready('apps');
      assert.equal(frame.page,(i+1)+' / '+pages);
      gridFrames.push(frame);
      const tiles=await call(()=>Array.from(document.querySelectorAll('.apps-tile')).map(tile=>{
        const img=tile.querySelector('img');
        return [tile.dataset.appId,!!img,img?.naturalWidth||0];
      }));
      for(const [id,image,width] of tiles){
        assert(!visited.has(id));
        visited.add(id);
        if(image){assert(width>0);icons++}
      }
      await picture('apps-page-'+String(i+1).padStart(2,'0')+'.png');
      if(i+1<pages)await click('[aria-label=下一页]');
    }
    assert.equal(visited.size,count);
    assert.equal(icons,count);
    const byIconSource=initial.entries.reduce((acc,entry)=>{
      const key=entry.iconSource||'missing';
      acc[key]=(acc[key]||0)+1;
      return acc;
    },{});
    assert.equal(byIconSource.missing,undefined);
    const fallback=initial.entries.filter(e=>e.iconSource==='stock').map(e=>({
      kind:e.kind,exists:e.exists,packaged:/^shell:/i.test(e.path),
      extension:/^\.\w{1,7}$/.test(path.extname(e.path))?path.extname(e.path):''
    }));
    await check('Traversed every page of the application grid',{pages,count,icons,actions:initial.entries.length-count,byIconSource,fallback,gridFrames});
    await menu('全部','.apps-tab');
    await runKey('k',75,2);
    assert(await evaluate('document.activeElement.matches(".apps-search")'));
    await search('renwuguanliqi');
    assert(await evaluate('!!document.querySelector(\'[data-app-id="action:tasks"]\')'));
    await search('rwg');
    assert(await evaluate('!!document.querySelector(\'[data-app-id="action:tasks"]\')'));
    await runKey('ArrowDown',40);
    assert(await evaluate('document.activeElement.matches(".apps-tile")'));
    await runKey('Escape',27);
    await check('Searched by full pinyin and initials, navigated with Ctrl+K, arrows and Escape');
    await click('.apps-new');
    await name('测试分类');
    await menu('测试分类','.apps-tab');
    await click('.apps-edit');
    await menu('向前移动分类');
    await idle();
    await wait(()=>evaluate('observed.messages.apps.snapshot.categories.at(-2).name==="测试分类"'),'category order');
    await click('.apps-edit');await menu('重命名分类');await name('内屏收纳');
    await menu('内屏收纳','.apps-tab');
    await click('.apps-edit');await menu('在此分类新建文件夹');await name('应用组合');
    await context('.apps-tile');await menu('重命名');await name('内屏文件夹');
    await check('Created, moved and renamed a category and created and renamed a folder');
    await menu('全部','.apps-tab');
    const id=await evaluate('document.querySelector(".apps-tile").dataset.appId');
    await context('.apps-tile');
    await menu('编辑搜索别名');
    await name('prism-find-me-rzs');
    await search('prism-find-me-rzs');
    assert.equal(await evaluate('document.querySelector(".apps-tile").dataset.appId'),id);
    await context('.apps-tile');await saved({},()=>menu('固定到 Dock'));
    assert.equal(await dockCount(),1);
    await context('.apps-tile');await saved({},()=>menu('固定到 Dock'));
    assert.equal(await dockCount(),1);
    await check('Found an application by a new alias and verified repeated Dock pin is idempotent');
    await context('.apps-tile');await menu('移动到分类或文件夹…');
    const folder=(await apps()).folders.find(f=>f.name==='内屏文件夹');
    await input('.apps-select',folder.id);await ok();
    await search('');
    await menu('内屏收纳','.apps-tab');
    await call(id=>{
      const tile=[...document.querySelectorAll('.apps-grid .apps-tile')].find(el=>el.dataset.appId===id);
      if(!tile?.querySelector('.apps-folder-preview'))throw Error('Expected the fixture folder');
      tile.click();
    },folder.id);
    assert.equal(await evaluate('document.querySelector(".apps-tile").dataset.appId'),id);
    await context('.apps-tile');await menu('移出文件夹');await ok();
    await click('.apps-back');
    await context('.apps-tile',await call(()=>[...document.querySelectorAll('.apps-tile')].findIndex(item=>item.textContent.includes('内屏文件夹'))));
    await menu('解散文件夹');await ok();
    await click('.apps-edit');await menu('移除分类');await ok();
    const final=await apps(),savedLibrary=await file('app-center.json');
    assert.deepEqual(initial.categories,final.categories);
    assert.equal(final.folders.length,0);
    assert.equal(final.entries.find(e=>e.id===id).category,'uncategorized');
    assert.equal(savedLibrary.aliases[id],'prism-find-me-rzs');
    await check('Moved a real entry in and out of a folder, dissolved the folder, removed only the fixture category');
    await search('PrismGlass 设置');
    await click('[data-app-id="action:settings"]');
    await ready('welcome');
    await check('Returned from a search action to the shared settings window');
  }else throw Error('Unknown exercise '+mode);
  assert.deepEqual(await evaluate('observed.errors'),[]);
}

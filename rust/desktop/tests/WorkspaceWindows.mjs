import assert from 'node:assert/strict';
import {setTimeout as delay} from 'node:timers/promises';

const gestures = ({request,wait,json},call) => {
  const native=async(action='state',fields={})=>{
    const values=await request('native',{action,...fields});
    if(!values)return;
    const [x,y,w,h,cx,cy,cw,ch,dpi,visible,active,iconic,zoomed,dx,dy,dw,dh]=values;
    if(!iconic){
      assert.deepEqual([x,y,w,h],[cx,cy,cw,ch],'Windows supplied a non-client frame');
    }
    return {x,y,w,h,dpi,visible,active,iconic,zoomed,dx,dy,dw,dh,scale:dpi/96};
  };
  const sameFrame=(a,b)=>a&&['x','y','w','h','dpi','iconic','visible','zoomed','active'].every(key=>a[key]===b[key]);
  const stable=(label,test)=>{
    let previous;
    return wait(async()=>{
      const state=await native();
      const complete=test(state)&&sameFrame(previous,state);
      previous=state;
      return complete&&state;
    },label,4500);
  };
  // WebView2 receives the size and DPI asynchronously. Require matching
  // client and DOM measurements on both sides of the hit test.
  const point=(selector,x=.5,y=.5)=>wait(async()=>{
    const before=await native();
    if(!before.visible||before.iconic)return false;
    const hit=await call((s,x,y)=>{
      const el=document.querySelector(s);
      if(!el)return null;
      const r=el.getBoundingClientRect();
      const left=r.left+r.width*x,top=r.top+r.height*y;
      if(r.width<1||r.height<1||!el.contains(document.elementFromPoint(left,top)))return null;
      return {left,top,ratio:devicePixelRatio,width:innerWidth,height:innerHeight};
    },selector,x,y);
    if(!hit)return false;
    const after=await native(),pixel=Math.max(1,hit.ratio/2);
    if(!sameFrame(before,after)||Math.abs(hit.ratio-after.scale)>.01||
      Math.abs(hit.width*hit.ratio-after.w)>pixel||Math.abs(hit.height*hit.ratio-after.h)>pixel)return false;
    return {x:after.x+Math.round(hit.left*hit.ratio),y:after.y+Math.round(hit.top*hit.ratio)};
  },'unobstructed control at monitor DPI '+selector,4500);
  const hover=async s=>native('hover',typeof s==='string'?await point(s):s);
  const tap=async s=>{
    await hover(s);
    await native('down');
    await native('up');
  };
  const focusLog=[];
  const focus=async()=>{
    const attempt={before:await native()};
    focusLog.push(attempt);
    try{
      await native('focus');
      attempt.restored=await stable('visible workspace',s=>s.visible&&!s.iconic);
      if(!attempt.restored.active){
        // Foreground requests across input queues can be declined. Activate
        // the inert part of the wordmark, away from the later drag source.
        attempt.wordmark=await point('.workspace-brand',.15);
        attempt.clicked=await native('activate',attempt.wordmark);
      }
      attempt.focused=await stable('Windows foreground',s=>s.visible&&s.active&&!s.iconic);
      await wait(()=>call(()=>document.visibilityState==='visible'&&!document.body.classList.contains('inactive')),
        'WebView activation',3500);
      return attempt.focused;
    }finally{
      attempt.last=await native();
      await json('focus.json',focusLog);
    }
  };
  const drag=async(start,end,options={})=>{
    await hover(start);
    await native('down');
    await native('drag',{...end,...options});
    await native('up');
  };
  return {native,stable,point,hover,tap,focus,drag};
};
export default async function inspect({api,call,check,patch,saved,click}) {
  const {mode,go,picture,request,wait,ready,evaluate,json,pages}=api;
  const {native,stable,point,hover,tap,focus,drag}=gestures(api,call);
  const start=await native();
  assert.equal(start.visible,1);
  const size=start.scale;
  if(mode==='Narrow'){
    await go('appearance');
    await patch({textScale:130,trafficLights:'right'});
    const w=Math.round(560*size),h=Math.round(420*size);
    const rect={x:start.x,y:start.y,w,h};
    await native('fit',rect);
    await wait(()=>evaluate('innerWidth===560&&innerHeight===420'),'smallest window');
    const all=[];
    for(const page of pages){
      await go(page);
      if(page==='apps'){
        await wait(()=>evaluate('observed.messages.apps?.snapshot.entries.length && observed.messages["apps-loading"]?.loading===false'),'apps',45000);
        await native('fit',rect);
        await wait(()=>evaluate('innerWidth===560&&innerHeight===420'),'narrow apps');
      }
      await ready(page);
      await evaluate('workspaceProbe.reset()');
      await delay(180);
      const geometry=await call(()=>{
        const view=workspaceProbe.measure(),visible=el=>el?.getClientRects().length;
        const docs=[document,document.getElementById('glass-editor')?.contentDocument].filter(Boolean);
        const over=[],overlap=[];
        for(const doc of docs){
          for(const el of doc.querySelectorAll('.settings-scroll,.workspace-header,#settings-nav,#settings-fields,#lyrics-studio,.setting-row,.welcome-actions,.workspace-footer,.layout-scene,.widget-row,.monitor-card,.monitor-options,.component-group,.control-deck,.editor-workbench,.material-editor,.material-fields,.apps-toolbar,.apps-grid,.apps-pagination,.glass-runtime-controls,.parameter-row,.shortcut-list')){
            if(!visible(el)||el.scrollWidth<=el.clientWidth+2)continue;
            over.push({id:el.id||el.className,delta:el.scrollWidth-el.clientWidth});
          }
        }
        const controls=[...document.querySelectorAll('.workspace-header > :is(.window-lights,.workspace-brand,nav,form,button)')].filter(visible);
        for(let i=0;i<controls.length;i++)for(let j=0;j<i;j++){
          const a=controls[i].getBoundingClientRect(),b=controls[j].getBoundingClientRect();
          if(a.left<b.right&&a.right>b.left)overlap.push([controls[i].id||controls[i].className,controls[j].id||controls[j].className]);
        }
        const pills=[...document.querySelectorAll('[data-window]')];
        return {...view,over,overlap,lightSpacing:pills[1].getBoundingClientRect().left-pills[0].getBoundingClientRect().left};
      });
      assert.equal(geometry.page,page);
      assert.equal(geometry.width,560);
      assert.equal(geometry.lightSpacing,-23);
      await picture('small-'+page+'.png');
      all.push(geometry);
      await json('small.json',all);
    }
    const issues=all.filter(p=>p.over.length||p.overlap.length).map(({page,over,overlap})=>({page,over,overlap}));
    assert.deepEqual(issues,[]);
    await check('Checked all narrow pages at 560 by 420 DIP and 130% type',{pages});
    await native('finish');
    return;
  }
  const red='[data-window=close]',yellow='[data-window=minimize]',green='[data-window=zoom]';
  const activeScript='!document.body.classList.contains("inactive")';
  const style=()=>call(()=>[...document.querySelectorAll('.window-lights button')].map(b=>{
    const style=getComputedStyle(b,'::before'),svg=getComputedStyle(b.firstElementChild),r=b.getBoundingClientRect();
    return {x:r.x+r.width/2,y:r.y+r.height/2,size:parseFloat(style.width),scale:new DOMMatrix(style.transform==='none'?'':style.transform).a,opacity:Number(svg.opacity),color:style.background};
  }));
  await focus();
  await hover('.welcome-wish');
  await wait(()=>evaluate(activeScript),'active lamps');
  await delay(220);
  const resting=await style();
  assert(resting.every(l=>l.size===14&&l.opacity===0));
  assert.equal(resting[1].x-resting[0].x,23);
  await picture('window-resting.png');
  await hover(red);
  await delay(250);
  const hot=await style();
  assert(hot.every(l=>l.opacity===1));
  await picture('window-hover.png');
  await native('down');
  await delay(180);
  const held=await style();
  assert(Math.abs(held[0].scale-1.12)<.001);
  assert.equal(held[1].scale,1);
  await picture('window-held.png');
  await native('drag',await point('.welcome-wish'));
  await native('up');
  await delay(220);
  assert.equal((await native()).visible,1);
  await hover(red);
  await native('down');
  await native('drag',await point('.welcome-wish'));
  await native('drag',await point(red));
  await delay(180);
  const reentered=await style();
  assert.equal(reentered[0].scale,1);
  await native('up');
  await delay(220);
  assert.equal((await native()).visible,1,'returning to close after a drag-out must not close');
  await check('Three 14 DIP lamps at 23 DIP spacing, group hover, single press, drag-out stays cancelled even after re-entry',{resting,hot,held,reentered});
  await native('blur');
  await wait(()=>evaluate('document.body.classList.contains("inactive")'),'unfocused gray lamps',3000);
  await hover(yellow);
  await delay(260);
  assert.equal((await native()).active,0);
  const inactive=await style();
  assert(inactive.every(l=>!l.color.includes('linear-gradient')));
  assert.equal(new Set(inactive.map(l=>l.color)).size,1);
  await picture('window-unfocused.png');
  await focus();
  await check('Inactive lamps remain pearl gray and hover does not activate the window',{inactive});
  const from=await point('.workspace-brand');
  await drag(from,{x:from.x+54,y:from.y+36});
  const moved=await stable('dragged title',s=>s.x!==start.x&&s.y!==start.y);
  await delay(230);
  await picture('window-moved.png');
  const corner=await point('.edge-se');
  await call(()=>{window.resizeSample=[];for(const name of ['pointerdown','pointerup','pointercancel'])document.addEventListener(name,e=>resizeSample.push([name,e.target.className,e.clientX,e.clientY]),{capture:true})});
  await drag(corner,{x:corner.x-104,y:corner.y-86});
  await json('resize.json',{corner,moved,result:await native(),events:await evaluate('resizeSample')});
  const resized=await stable('resized bottom corner',s=>s.w<start.w-12&&s.h<start.h-12);
  await delay(270);
  await picture('window-resized.png');
  await check('Windows moved by the integrated header and resized by its lower corner',{start,moved,resized});
  await tap(green);
  const zoomed=await stable('maximization',s=>s.zoomed);
  await json('maximized.json',zoomed);
  await wait(()=>evaluate('document.body.classList.contains("maximized")'),'restore label');
  await delay(410);
  await hover(green);
  await picture('window-maximized.png');
  await tap(green);
  const restored=await stable('restored window',s=>!s.zoomed);
  await delay(340);
  await picture('window-restored.png');
  assert.deepEqual([restored.x,restored.y,restored.w,restored.h],[resized.x,resized.y,resized.w,resized.h]);
  await tap(yellow);
  const minimized=await stable('minimization',s=>s.iconic);
  await focus();
  await delay(330);
  await check('Maximize, restore bounds, minimize, activate',{zoomed,restored,minimized});
  await go('appearance');
  await patch({trafficLights:'right'});
  await delay(250);
  const right=await style();
  assert.equal(right[1].x-right[0].x,-23);
  await picture('window-mirrored.png');
  await tap(red);
  await stable('close button',s=>!s.visible);
  await native('finish');
  await request('open',{id:16});
  const reopened=await stable('reopened settings',s=>s.visible&&!s.iconic);
  await wait(()=>evaluate('document.body.classList.contains("lights-right")'),'mirrored buttons');
  assert.deepEqual([reopened.x,reopened.y,reopened.w,reopened.h],[resized.x,resized.y,resized.w,resized.h]);
  await picture('window-reopened.png');
  await check('Right-hand close, reopen with preserved size, coordinates and control order',{right,reopened});
  await native('finish');
}

export async function runDrag({api,call,dockCount,check,apps}){
  const {evaluate,wait,ready,picture,json}=api;
  const {native,point,focus,drag}=gestures(api,call);
  const original=await apps();
  const tile=i=>'.apps-grid .apps-tile:nth-child('+(i+1)+')';
  const visible=()=>evaluate('[...document.querySelectorAll(".apps-grid .apps-tile")].map(el=>el.dataset.appId)');
  const setup=await visible();
  const candidates=setup.map((id,i)=>({entry:original.entries.find(e=>e.id===id),i})).filter(p=>p.entry?.exists!==false&&p.entry?.kind==='app');
  const a=candidates.find(p=>candidates.some(q=>p.i>q.i&&p.entry.category===q.entry.category));
  assert(a,'need two launchable applications on one page');
  const b=candidates.find(p=>a.i>p.i&&p.entry.category===a.entry.category);
  await call(()=>{
    window.dragEvents=[];
    // A failed physical drag must never launch the entry under the pointer.
    document.addEventListener('click',event=>{
      if(!event.target.closest('.apps-grid .apps-tile'))return;
      event.preventDefault();
      event.stopImmediatePropagation();
      dragEvents.push(['blocked-click']);
    },true);
    for(const name of ['dragstart','dragend','drop'])document.addEventListener(name,e=>dragEvents.push([name,e.dataTransfer?.dropEffect]),true);
  });
  const finish=async label=>{
    await delay(250);
    await wait(()=>evaluate('!document.querySelector(".apps-dragging")'),'drag finish',5000);
    const report=await evaluate('({events:dragEvents,errors:observed.errors,visible:document.visibilityState,feedback:document.getElementById("apps-feedback")?.textContent})');
    await json('drag-'+label+'.json',report);
    assert.deepEqual(report.errors,[]);
    assert.equal(report.visible,'visible');
    assert(!report.events.some(event=>event[0]==='blocked-click'),'A drag became a click');
    assert(report.events.some(e=>e[0]==='dragstart'));
    await evaluate('dragEvents.length=0');
  };
  await ready('apps');
  await focus();
  await delay(280);
  const initial=await dockCount();
  const dockPoint=async()=>{
    const {dx,dy,dw,dh}=await native();
    return {x:Math.round(dx+dw*.5),y:Math.round(dy+dh*.68)};
  };
  await drag(await point(tile(a.i)),await dockPoint(),{dock:true,cancel:true,delay:220});
  await finish('cancel');
  assert.equal(await dockCount(),initial);
  assert.deepEqual(await visible(),setup);
  await check('Escape cancelled a physical application drag before dropping on the Dock');
  await drag(await point(tile(a.i)),await dockPoint(),{dock:true,delay:250});
  await finish('pin');
  await wait(async()=>await dockCount()===initial+1,'real OLE Dock pin',3800);
  assert.deepEqual(await visible(),setup);
  await check('App center dropped one launcher on the native Dock using the actual mouse and OLE');
  await drag(await point(tile(a.i)),await point(tile(b.i),.18),{delay:60});
  await finish('move');
  await wait(async()=> (await visible())[b.i]===a.entry.id,'pointer reorder',3300);
  await check('Dragging a tile to the side of another reordered it in the grid');
  const order=await visible();
  await drag(await point(tile(order.indexOf(b.entry.id))),await point(tile(order.indexOf(a.entry.id))),{delay:880});
  await finish('group');
  await wait(()=>evaluate('!!document.querySelector(".apps-dialog .apps-name-input")'),'hover grouping dialog',3300);
  await picture('group-dialog.png');
  await call(()=>{
    document.querySelector('.apps-name-input').value='内屏组合';
    document.querySelector('.apps-dialog .primary').click();
  });
  const grouped=await wait(async()=>{
    const latest=await apps();
    return latest.folders.some(f=>f.name==='内屏组合')&&latest;
  },'persisted drag group');
  const folder=grouped.folders.find(f=>f.name==='内屏组合');
  assert.deepEqual(grouped.entries.filter(e=>e.folder===folder.id).map(e=>e.id).sort(),[b.entry.id,a.entry.id].sort());
  assert.equal(await dockCount(),initial+1);
  await check('Center hover and drop grouped the two intended apps after naming the new folder');
  await native('finish');
}

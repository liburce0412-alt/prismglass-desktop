'use strict';
(()=>{
 const $=id=>document.getElementById(id),post=value=>window.chrome?.webview?.postMessage(typeof value==='string'?value:JSON.stringify(value));
 let layout=null,receiveGlass=null,opened=false,amount=0,velocity=0,target=0,raf=0,last=0,filterTimer=0,path='',busy=false,mode='quota',reduceMotion=false,selectionElement=null,selectionCard=null,selectionScale=0,lastShape=-1;const reduced=matchMedia('(prefers-reduced-motion: reduce)');
 const folder='<svg data-prism-icon="folders" viewBox="0 0 24 24"><path d="M3 8V6a2 2 0 0 1 2-2h4l2 3h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8Z"/><path data-prism-part="flap" d="M3 10h18"/></svg>',file='<svg data-prism-icon="file-text" viewBox="0 0 24 24"><path d="M6 3h8l4 4v14H6Z M14 3v5h4"/></svg>';
 const titles={quota:'Codex 额度',notes:'随手记',tasks:'待办',countdown:'倒计时',links:'收藏链接',calculator:'计算器',manage:'组件管理',files:'文件浏览'};let visibleCards=['quota','notes','tasks','countdown','links','calculator'];
 const summaries={notes:'灵感随记',tasks:'',countdown:'',links:'',calculator:'四则运算'};
 for(const button of document.querySelectorAll('#triggers [data-mode]')){const summary=document.createElement('small');summary.className='rail-summary';summary.textContent=summaries[button.dataset.mode]||'';button.append(summary);const icon=button.querySelector('svg');icon.classList.add('utility-icon');}
 function summary(name,value){const el=document.querySelector(`#triggers [data-mode="${name}"] .rail-summary`);if(el){el.textContent=value;el.title=value;}}
 function calculate(input){
  if(typeof input!=='string'||input.length>240||/[^0-9.+\-*/()\s×÷]/.test(input))throw Error('只支持数字、括号和四则运算');
  const source=input.replaceAll('×','*').replaceAll('÷','/');let at=0,tokens=0,depth=0;const space=()=>{while(/\s/.test(source[at]||'')&&at<source.length)at++;};
  const bounded=value=>{if(!Number.isFinite(value)||Math.abs(value)>1e100)throw Error('计算结果超出范围');return value;};
  function primary(){space();if(++tokens>160||++depth>20)throw Error('表达式过长或括号层数过多');let result;if(source[at]==='+'||source[at]==='-'){const sign=source[at++];result=primary()*(sign==='-'?-1:1);}else if(source[at]==='('){at++;result=expression();space();if(source[at++]!==')')throw Error('请补齐括号');}else{const match=/^(?:\d+(?:\.\d*)?|\.\d+)/.exec(source.slice(at));if(!match)throw Error('请检查数字和运算符');at+=match[0].length;result=Number(match[0]);}depth--;return bounded(result);}
  function product(){let value=primary();while(true){space();const op=source[at];if(op!=='*'&&op!=='/')return value;at++;const right=primary();if(op==='/'&&right===0)throw Error('不能除以零');value=bounded(op==='*'?value*right:value/right);}}
  function expression(){let value=product();while(true){space();const op=source[at];if(op!=='+'&&op!=='-')return value;at++;const right=product();value=bounded(op==='+'?value+right:value-right);}}
  if(!source.trim())throw Error('先输入一个算式');const result=expression();space();if(at!==source.length)throw Error('请检查数字和运算符');return Number(result.toPrecision(12));
 }
 window.ShelfCalculator={calculate};
 function arrange(hidden=[],order=[]){selectionElement=null;const names=Object.keys(titles).filter(name=>!['manage','files'].includes(name));visibleCards=[...new Set([...order,...names])].filter(name=>names.includes(name)&&!hidden.includes(name));const top=26;document.querySelectorAll('#triggers [data-mode]').forEach(el=>{const index=visibleCards.indexOf(el.dataset.mode);el.hidden=index<0;if(index>=0)el.style.top=top+index*74+'px';});$('manage-trigger').style.top=top+visibleCards.length*74+'px';wake();}
 PrismGlassRenderer($('glass'),message=>{if(message==='painted')document.body.dataset.glassReady='true';if(message==='painted'||message.startsWith('error:'))post(message);},cb=>receiveGlass=cb);
 function glass(rebuild=false){if(!layout||!receiveGlass)return;const s=layout.scale,cards=[{name:'ShelfRail',x:420*s,y:4*s,w:88*s,h:(visibleCards.length*74+58)*s,r:28*s,fixedShape:true,rimStrength:.32}];if(selectionCard)cards.push(selectionCard);if(amount>.001)cards.push({name:'ShelfPanel',x:(404-400*amount)*s,y:4*s,w:400*amount*s,h:612*s,r:26*s,fixedShape:true,rimStrength:.3,opacity:amount});receiveGlass({...layout,type:rebuild?'layout':'geometry',cards});}
 function measureSelection(){const el=document.querySelector('#triggers button:hover')||document.querySelector('#triggers button[aria-expanded=true]'),scale=layout?.scale||1;if(el&&el===selectionElement&&scale===selectionScale)return;selectionElement=el;selectionScale=scale;selectionCard=null;if(el&&!el.hidden){const r=el.getBoundingClientRect();selectionCard={name:'ShelfSelection',x:r.x,y:r.y,w:r.width,h:r.height,r:18*scale,rimStrength:.12};}}
 function frame(now){raf=0;const dt=Math.max(0,Math.min(.1,(now-last)/1000));last=now;measureSelection();if(layout?.paused||reduceMotion||reduced.matches){amount=target;velocity=0;}else{const omega=24,y=amount-target,j=velocity+omega*y,e=Math.exp(-omega*dt);amount=target+(y+j*dt)*e;velocity=(velocity-omega*j*dt)*e;if(Math.abs(amount-target)<.0005&&Math.abs(velocity)<.01){amount=target;velocity=0;}}if(amount<0||amount>1){amount=Math.max(0,Math.min(1,amount));velocity=0;}const panel=$('panel');panel.style.opacity=String(amount);panel.style.clipPath=`inset(0 0 0 ${(1-amount)*100}% round 26px)`;panel.style.pointerEvents=opened?'auto':'none';const q=800*(layout?.scale||1),shape=Math.round(amount*q)/q,submitted=shape!==lastShape;if(submitted){lastShape=shape;post({action:'shape',amount:shape});}glass();if(window.shelfTrace)window.shelfTrace.push({time:now,amount,velocity,dt,submitted});if(amount!==target||velocity!==0)raf=requestAnimationFrame(frame);}
 function wake(){if(!raf){last=performance.now();raf=requestAnimationFrame(frame);}}
 window.addEventListener('prism-preferences',e=>{reduceMotion=!!e.detail?.reducedMotion;wake();});
 function page(next){mode=next;for(const el of document.querySelectorAll('.page'))el.hidden=el.id!==next+'-page';$('title').textContent=titles[next];$('message').textContent='';document.querySelectorAll('[data-mode]').forEach(el=>el.setAttribute('aria-expanded',String(opened&&el.dataset.mode===next)));}
 function setExpanded(value,next,pin){opened=value;if(typeof pin==='boolean')pinned=pin;target=value?1:0;$('panel').inert=!value;$('panel').setAttribute('aria-hidden',String(!value));if(next)page(next);if(!value){pinned=false;clearTimeout(hoverTimer);clearTimeout(closeTimer);clearTimeout(filterTimer);$('filter').value='';document.activeElement?.blur();}wake();}
 document.querySelector('#triggers').addEventListener('pointerover',wake);document.querySelector('#triggers').addEventListener('pointerout',wake);
 function action(name,value){if(name==='close')setExpanded(false);else if(name==='pin-mode'||name==='hover-mode')setExpanded(true,value,name==='pin-mode');post({action:name,value});}
 let pinned=false,hoverTimer=0,closeTimer=0;
 let positionDragging=false;const positionGrip=document.createElement('button');positionGrip.id='position-grip';positionGrip.type='button';positionGrip.textContent='⠿';positionGrip.title='拖动右栏位置 · 右键或 Home 恢复默认 · 方向键微调';positionGrip.setAttribute('aria-label',positionGrip.title);$('shelf').append(positionGrip);
 positionGrip.addEventListener('pointerdown',e=>{if(e.button!==0)return;e.preventDefault();e.stopPropagation();clearTimeout(hoverTimer);clearTimeout(closeTimer);positionDragging=true;positionGrip.setPointerCapture(e.pointerId);post('position:drag');});
 for(const event of ['pointerup','pointercancel','lostpointercapture'])positionGrip.addEventListener(event,()=>{positionDragging=false;if(event==='pointercancel')post('position:cancel');});
 positionGrip.addEventListener('contextmenu',e=>{e.preventDefault();post('position:reset');});positionGrip.addEventListener('keydown',e=>{const command={Home:'reset',Escape:'cancel',ArrowLeft:'left',ArrowRight:'right',ArrowUp:'up',ArrowDown:'down'}[e.key];if(command){e.preventDefault();e.stopPropagation();post('position:'+command);}});
 const cancelClose=()=>clearTimeout(closeTimer),closeLater=()=>{clearTimeout(hoverTimer);clearTimeout(closeTimer);if(!pinned&&!positionDragging)closeTimer=setTimeout(()=>{if(!pinned&&!positionDragging)action('close');},250);};
 document.querySelectorAll('[data-mode]').forEach(el=>{el.onclick=()=>{clearTimeout(hoverTimer);cancelClose();const next=el.dataset.mode;if(opened&&mode===next&&pinned){pinned=false;action('close');}else{pinned=true;action('pin-mode',next);}};el.addEventListener('pointerenter',()=>{clearTimeout(hoverTimer);cancelClose();if(!pinned&&(!opened||mode!==el.dataset.mode))hoverTimer=setTimeout(()=>{if(!pinned)action('hover-mode',el.dataset.mode);},210);});el.addEventListener('pointerleave',closeLater);});
 $('panel').addEventListener('pointerenter',()=>{clearTimeout(hoverTimer);cancelClose();});$('panel').addEventListener('pointerleave',closeLater);$('panel').addEventListener('pointerdown',()=>{clearTimeout(hoverTimer);cancelClose();pinned=true;action('pin');});document.querySelectorAll('[data-system]').forEach(el=>el.onclick=()=>action('system',el.dataset.system));$('close').onclick=()=>action('close');$('browse').onclick=()=>{page('files');action('home');};for(const id of ['back','up','home','pick','more','explorer','copy'])$(id).onclick=()=>{if(['back','up','home','pick'].includes(id)){$('filter').value='';clearTimeout(filterTimer);}action(id);};
 $('quota-refresh').onclick=()=>action('quota-refresh');
 $('note-save').onclick=()=>action('note-save',$('note-text').value);$('note-text').oninput=()=>{action('note-dirty');$('message').textContent='有未保存的修改';summary('notes','未保存');};$('countdown-form').onsubmit=e=>{e.preventDefault();post({action:'countdown-save',value:$('countdown-title').value,date:$('countdown-date').value});};
 let taskRevision=null, pendingTaskAdd=null;
 const taskField=$('task-input'),taskSubmit=$('task-form').querySelector('button');
 $('task-form').onsubmit=e=>{
  e.preventDefault();
  const value=taskField.value.trim();
  if(!value||pendingTaskAdd!==null)return;
  if(taskRevision===null){action('task-add',value);taskField.value='';return;}
  pendingTaskAdd=taskField.value;taskSubmit.disabled=true;
  action('task-add',value);
 };
 function taskRows(state){
  taskRevision=Number.isSafeInteger(state.taskRevision)?state.taskRevision:null;
  const tasks=state.tasks||[],list=$('tasks-list');
  list.replaceChildren();
  for(const task of tasks){
   const button=document.createElement('button');button.className='task'+(task.done?' done':'');
   button.innerHTML='<i></i><span></span>';button.querySelector('span').textContent=task.text;
   button.setAttribute('aria-label',(task.done?'标记未完成：':'完成：')+task.text);
   if(taskRevision===null){button.onclick=()=>action('task-toggle',task.id);list.append(button);continue;}
   const edit={value:task.id,revision:taskRevision,previousText:task.text,previousDone:task.done};
   button.onclick=()=>post({action:'task-toggle',...edit});
   const remove=document.createElement('button');remove.className='link-remove';remove.textContent='×';
   remove.setAttribute('aria-label','删除：'+task.text);
   remove.onclick=()=>post({action:'task-remove',...edit});
   const row=document.createElement('div');row.className='task-row';row.append(button,remove);list.append(row);
  }
  $('tasks-empty').hidden=tasks.length>0;
 }
 let editingLink=null, linkSavePending=false;
 function pendingLinkSave(waiting){
  linkSavePending=waiting;
  for(const id of ['link-submit','link-cancel','link-name','link-url'])$(id).disabled=waiting;
 }
 function finishLinkEdit(){
  editingLink=null;pendingLinkSave(false);
  $('link-submit').textContent='添加';$('link-submit').disabled=false;$('link-cancel').hidden=true;
  $('link-name').value='';$('link-url').value='';
 }
 function editLink(link){
  if(editingLink){$('message').textContent='请先保存或取消当前链接修改';return;}
  editingLink={...link};
  $('link-submit').textContent='保存修改';$('link-cancel').hidden=false;
  $('link-name').value=link.name;$('link-url').value=link.url;
  $('link-name').focus();
 }
 $('link-form').onsubmit=e=>{
  e.preventDefault();
  if(linkSavePending)return;
  if(!editingLink){post({action:'link-add',value:$('link-name').value,url:$('link-url').value});return;}
  pendingLinkSave(true);
  post({action:'link-edit',value:editingLink.id,previousName:editingLink.name,previousUrl:editingLink.url,
   title:$('link-name').value,url:$('link-url').value});
 };
 $('link-cancel').onclick=()=>{finishLinkEdit();$('message').textContent='已取消修改';};
 $('link-restore').onclick=()=>action('link-restore');
 $('calculator-form').onsubmit=e=>{e.preventDefault();try{const result=String(calculate($('calculator-input').value));$('calculator-result').textContent=result;summary('calculator','= '+result);$('calculator-result').classList.remove('invalid');}catch(error){$('calculator-result').textContent=error.message;$('calculator-result').classList.add('invalid');}};
 document.querySelectorAll('[data-key]').forEach(button=>button.onclick=()=>{const input=$('calculator-input'),key=button.dataset.key;if(key==='clear'){input.value='';$('calculator-result').textContent='0';summary('calculator','四则运算');$('calculator-result').classList.remove('invalid');}else if(key==='back'){const start=input.selectionStart,end=input.selectionEnd;input.setRangeText('',start===end?Math.max(0,start-1):start,end,'end');}else if(input.value.length<240)input.setRangeText(key,input.selectionStart,input.selectionEnd,'end');input.focus();});
 $('filter').addEventListener('input',()=>{clearTimeout(filterTimer);filterTimer=setTimeout(()=>action('filter',$('filter').value),240);});
 let composing=false;document.addEventListener('compositionstart',()=>composing=true);document.addEventListener('compositionend',()=>composing=false);
 document.addEventListener('keydown',e=>{if(composing||e.isComposing||e.keyCode===229||e.defaultPrevented)return;if(e.key==='Escape'){e.preventDefault();action('close');}});
 document.addEventListener('pointermove',e=>receiveGlass?.({type:'pointer',x:e.clientX,y:e.clientY,down:e.buttons===1}));document.addEventListener('pointerleave',()=>receiveGlass?.({type:'pointer',x:-999,y:-999,down:false}));document.addEventListener('pointerdown',e=>receiveGlass?.({type:'pointer',x:e.clientX,y:e.clientY,down:true}));document.addEventListener('pointerup',e=>receiveGlass?.({type:'pointer',x:e.clientX,y:e.clientY,down:false}));
 function size(n){return n<1024?n+' B':n<1048576?(n/1024).toFixed(0)+' KB':n<1073741824?(n/1048576).toFixed(1)+' MB':(n/1073741824).toFixed(1)+' GB';}
 function quota(snapshot,busy){const now=Date.now()/1000,fresh=snapshot.state==='fresh'&&snapshot.fetchedAt>0&&now>=snapshot.fetchedAt-30&&now-snapshot.fetchedAt<=600,week=snapshot.weekly,short=snapshot.shortTerm,known=fresh&&week&&Number.isFinite(week.remainingPercent),remaining=known?Math.max(0,Math.min(100,week.remainingPercent)):null,number=remaining===null?'—':String(Math.round(remaining));$('quota-remaining').textContent=remaining===null?'—':number+'%';document.querySelector('.quota-progress').style.strokeDasharray=remaining===null?'0 100':remaining+' 100';document.querySelector('[data-mode=quota]').setAttribute('aria-label',remaining===null?'Codex 周额度未知':'Codex 本周剩余 '+number+'%');document.querySelector('[data-mode=quota]').classList.toggle('quota-unknown',remaining===null);const percent=w=>w&&Number.isFinite(w.remainingPercent)?Math.round(Math.max(0,Math.min(100,w.remainingPercent)))+'%':'未提供';const reset=w=>w?.resetsAt>0?new Date(w.resetsAt*1000).toLocaleString('zh-CN',{month:'numeric',day:'numeric',hour:'2-digit',minute:'2-digit'}):'未提供';$('quota-week-value').textContent=week?(fresh?'':'上次 ')+percent(week):'—';$('quota-week-reset').textContent=reset(week);$('quota-short-value').textContent=short?(fresh?'':'上次 ')+percent(short):'未提供';$('quota-short-label').textContent=short?(short.windowDurationMins%60===0?short.windowDurationMins/60+' 小时剩余':short.windowDurationMins+' 分钟剩余'):'短期额度';$('quota-short-reset').textContent=reset(short);$('quota-status').textContent=busy?'正在刷新…':fresh?snapshot.message||'已读取':snapshot.fetchedAt>0?'额度已过期，显示上次记录':snapshot.message||'尚未读取额度';$('quota-updated').textContent=snapshot.fetchedAt>0?'上次读取：'+new Date(snapshot.fetchedAt*1000).toLocaleString('zh-CN'):'等待读取';$('quota-refresh').disabled=!!busy;}
 function utilities(state){
  const pending=(state.tasks||[]).filter(task=>!task.done).length;summary('tasks',pending?pending+' 项待办':'暂无待办');summary('links',state.links?.length?state.links.length+' 个网址':'未添加');
  if(state.countdownDate){const parts=state.countdownDate.split('-').map(Number),now=new Date(),days=Math.round((Date.UTC(parts[0],parts[1]-1,parts[2])-Date.UTC(now.getFullYear(),now.getMonth(),now.getDate()))/86400000);summary('countdown',Number.isFinite(days)?days>0?days+' 天后':days<0?Math.abs(days)+' 天前':'就是今天':'设置日期');}else summary('countdown','设置日期');
  const hidden=state.hiddenCards||[];arrange(hidden,state.cardOrder||[]);$('manage-list').replaceChildren();const heading=text=>{const label=document.createElement('h3');label.className='manage-heading';label.textContent=text;$('manage-list').append(label);};window.PrismCursorSettings?.update(state.cursor,state.cursorScale);heading('右侧 · 桌面空间');for(const name of Object.keys(titles).filter(key=>!['manage','files'].includes(key))){const button=document.createElement('button');button.className='manage-row';button.setAttribute('aria-pressed',String(!hidden.includes(name)));const label=document.createElement('span');label.textContent=titles[name];button.append(label,document.createElement('i'));button.onclick=()=>action('card-toggle',name);$('manage-list').append(button);}heading('左侧 · 桌面组件');const leftTitles={network:'网络与电池',Weather:'天气',Music:'音乐',Focus:'专注',Folders:'常用位置',System:'性能',Tools:'工具',Life:'生活'};for(const [name,title] of Object.entries(leftTitles)){const button=document.createElement('button');button.className='manage-row';button.setAttribute('aria-pressed',String(!(state.hiddenLeftCards||[]).includes(name)));const label=document.createElement('span');label.textContent=title;button.append(label,document.createElement('i'));button.onclick=()=>action('left-card-toggle',name);$('manage-list').append(button);}
  $('links-list').replaceChildren();
  for(const link of state.links||[]){
   const row=document.createElement('div');row.className='link-row';
   const open=document.createElement('button');open.className='link-open';
   const label=document.createElement('span'),url=document.createElement('small');
   label.textContent=link.name;url.textContent=link.url;open.append(label,url);
   open.title=link.url;open.onclick=()=>action('link-open',link.id);
   if(state.linkEdit){
    const edit=document.createElement('button');edit.className='link-remove';edit.textContent='✎';
    edit.setAttribute('aria-label','编辑 '+link.name);edit.onclick=()=>editLink(link);
    row.append(open,edit);
   }else row.append(open);
   const remove=document.createElement('button');remove.className='link-remove';remove.textContent='×';
   remove.setAttribute('aria-label','移除 '+link.name);remove.onclick=()=>action('link-remove',link.id);
   row.append(remove);$('links-list').append(row);
  }
  $('links-empty').hidden=!!state.links?.length;
  $('link-restore').hidden=!state.removedLink;
  $('link-restore').textContent=state.removedLink?'恢复：'+state.removedLink.name:'恢复最近移除的链接';
 }
 window.chrome?.webview?.addEventListener('message',event=>{const m=event.data;
  if(m.type==='layout'){const previous=layout;layout=m;selectionElement=null;document.body.dataset.theme=m.theme;document.documentElement.style.setProperty('--scale',m.scale);glass(true);if(!previous||previous.wallpaper!==m.wallpaper)receiveGlass?.({type:'wallpaper',version:m.wallpaper,file:m.wallpaperFile});wake();}
  else if(m.type==='expanded')setExpanded(m.value,m.mode,m.pinned);
  else if(m.type==='cursor-settings')window.PrismCursorSettings?.update(m.settings,m.scale,m.busy);
  else if(m.type==='quota')quota(m.snapshot,m.busy);
  else if(m.type==='loading'){busy=true;$('status').textContent='正在读取…';$('more').disabled=true;}
  else if(m.type==='error'||m.type==='saved'){
   if(m.action==='task-add'&&pendingTaskAdd!==null){
    if(m.type==='saved'&&taskField.value===pendingTaskAdd)taskField.value='';
    pendingTaskAdd=null;taskSubmit.disabled=false;
   }
   if(m.action==='link-edit'&&linkSavePending){
    if(m.type==='saved')finishLinkEdit();
    else pendingLinkSave(false);
   }
if(!m.scope||m.scope===mode||m.scope==='cursor'&&mode==='manage')$('message').textContent=m.scope==='notes'&&m.type==='saved'&&m.text!==$('note-text').value?'新草稿未保存':m.message;if(m.type==='saved'&&m.scope==='notes')summary('notes',m.text===$('note-text').value?'已保存':'未保存');}
  else if(m.type==='notes'){$('note-text').value=m.text;summary('notes',m.text.trim()?'已记录':'空白便笺');}
  else if(m.type==='local-state'){const s=m.state;utilities(s);taskRows(s);$('countdown-title').value=s.countdownTitle;$('countdown-date').value=s.countdownDate;if(s.countdownDate){const today=new Date(),parts=s.countdownDate.split('-').map(Number);const targetDate=Date.UTC(parts[0],parts[1]-1,parts[2]),todayDate=Date.UTC(today.getFullYear(),today.getMonth(),today.getDate()),days=Math.round((targetDate-todayDate)/86400000);$('countdown-name').textContent=s.countdownTitle;$('countdown-days').textContent=Math.abs(days);$('countdown-label').textContent=days>0?'天后到来':days<0?'天前已到来':'就是今天';}}
  else if(m.type==='page'){
   busy=false;$('more').disabled=false;page('files');if(m.error){$('status').textContent=m.error;return;}path=m.path;$('path').textContent=path||'此电脑 · 常用位置与驱动器';$('path').title=path||'此电脑';$('filter').disabled=!path;$('copy').disabled=!path;$('up').disabled=!path;$('back').disabled=!m.canBack;
   if(!m.append)$('list').replaceChildren();for(const entry of m.entries){const button=document.createElement('button');button.className='entry';button.innerHTML=(entry.directory?folder:file)+'<span><b></b><small></small></span><em></em>';button.querySelector('b').textContent=entry.name;button.querySelector('small').textContent=entry.directory?'文件夹':size(entry.size)+' · '+entry.modified;button.querySelector('em').textContent=entry.directory?'›':'↗';button.title=entry.path;button.onclick=()=>{if(!busy){clearTimeout(filterTimer);if(entry.directory)$('filter').value='';action('open',entry.path);}};$('list').append(button);}
   $('more').hidden=!m.more;$('more').textContent=m.entries.length?'继续加载':'继续查找此文件夹';$('status').textContent=$('list').children.length?'':m.more?'当前批次没有匹配，继续加载可浏览后续文件。':'没有可显示的文件。';
   $('hint').textContent=path?'仅按名称筛选当前文件夹 · 不含子文件夹':'按需浏览文件夹，不进行全盘索引';
  }
 });arrange();post('ready');
})();

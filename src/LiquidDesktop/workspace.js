'use strict';
(()=>{
 const $=id=>document.getElementById(id),post=value=>window.chrome?.webview?.postMessage(typeof value==='string'?value:JSON.stringify(value));
 const pages={welcome:['◈','开始使用',''],startup:['⏻','启动与退出',''],appearance:['◐','外观',''],glass:['◇','玻璃',''],weather:['☀','天气城市',''],components:['▥','桌面组件',''],launcher:['▦','应用中心',''],dock:['▰','Dock',''],lyrics:['♫','歌词',''],shortcuts:['⌨','快捷键',''],displays:['▣','显示器',''],performance:['◷','动效与省电',''],npu:['▤','文字提取',''],companion:['▣','iPad 伴随屏',''],updates:['↻','检查更新','']};
 const searchableSettings={
  startup:['开机自启、Windows 启动管理与退出桌面','登录 自动启动'],
  appearance:['主题、文字大小、鼠标拖尾、减少动态效果与锁定布局','晴空 星空 Sky Astro 字体 指针 动画'],
  glass:['玻璃材质、折射、模糊、颜色与透明强度','磨砂 高光 实时背景 采样 glass'],
  weather:['选择天气城市','位置 定位 温度 地区'],
  components:['桌面卡片、照片、灵动岛与左右侧栏的显示和自动收起','小组件 时钟 日历 月相 沙漏 盆景 专注 待办 倒计时 隐藏 音乐 系统性能 电池 网络'],
  launcher:['应用排列、名称显示与分类','应用库 图标 每行应用数 启动器 launcher'],
  dock:['窗口展开与收起动画、台前调度、窗口组布局、图标尺寸与自动收起','任务栏 窗口动画 弹出 呼出 缩放 大小 自动隐藏 合并 拆分 单窗宽度 高度'],
  lyrics:['Dock 歌词、在线匹配、样式与同步偏移','音乐 字体 大小 翻译 双语 背景'],
  shortcuts:['设置唤起应用中心的快捷键','热键 快捷方式 组合键 hotkey'],
  displays:['每块屏幕的组件开关与 Dock 底边距离','多屏 扩展屏 副屏 显示器 monitor'],
  performance:['暂停动效、电池、省电模式与远程桌面','动画 性能 耗电 全屏 锁屏'],
  npu:['从屏幕提取文字','识别 截图 OCR NPU'],
  companion:['iPad 连接、配对、权限与共享','伴随屏 平板 二维码 网络 设备'],
  updates:['检查版本与下载安装更新','升级 软件版本']
 };
 const defaults={theme:'Sky',glassStyle:'',glassOpacity:100,liveGlassBackground:false,layoutLocked:false,textScale:100,reducedMotion:false,gridColumns:6,showLabels:true,dockAutoHide:true,topAutoHide:true,leftAutoHide:true,rightAutoHide:true,autoHideWidgets:[],windowAnimations:true,stageManager:false,stageHideCovered:true,stageGroupLayout:'auto',stageSingleSize:'fit',stageMaxWidth:85,stageMaxHeight:85,dockIconSize:48,hotkey:'Ctrl+Alt+Space',manualPaused:false,pauseOnBattery:false,pauseOnPowerSaver:true,pauseOnRemote:true};
 const left={network:'电池与网络',Weather:'天气',Music:'音乐',Focus:'专注',Folders:'文件夹',System:'系统',Tools:'工具',Life:'生活与生态瓶'},right={quota:'额度',notes:'随手记',tasks:'待办',countdown:'倒计时',links:'收藏链接',calculator:'计算器'};
 let page='apps',section='appearance',settings=null,pending={},sent=null,saveTimer=0,blocked=false,glassReceive,layout,visible=true,composing=false,appsEntrancePending=true;
 let settingsAuthority=null,pendingRevision=null,sentMeta=null,settingsRequest=0,settingsConflict=false;
 const revisioned=()=>settingsAuthority?.settingsProtocol===1;
 let weather={query:'',request:0,busy:false,more:false,places:[],error:'',place:null,loadError:''};
 let startup={enabled:false,registered:false,systemDisabled:false,error:'',loaded:false,busy:false};
 let npu={available:false,loaded:false,busy:false,canceling:false,text:'',message:'',error:false};
 let updates={current:'—',latest:'',state:'idle',message:'点击检查 GitHub 上的最新正式版本。'},updateSettingPending=false;
 let photoCommand=null,photoInFlight=false;
 const reduced=matchMedia('(prefers-reduced-motion: reduce)');
 function settingsButtons(){
  $('retry-save').hidden=page==='apps'||!blocked;
  $('retry-save').textContent=settingsConflict?'确认按当前版本保存':'重试保存';
  $('discard-settings').hidden=page==='apps'||!blocked||!revisioned();
 }
 function status(message,state=''){ if(blocked&&state!=='error')return;$('workspace-status').textContent=message;$('workspace-status').dataset.state=state;settingsButtons();if(state==='error'&&blocked&&settings){if(!revisioned())settings={...settings,...pending};renderSettings();}syncGlassEditor(); }
 function element(tag,text,props={}){const el=document.createElement(tag);if(text!==undefined)el.textContent=text;Object.assign(el,props);return el;}
 function sendPatch(){
  clearTimeout(saveTimer);if(!settings||sent||blocked||!Object.keys(pending).length)return;
  const exact=revisioned(),revision=exact?pendingRevision:settings.revision;
  const request=exact?++settingsRequest:0;
  sent=pending;pending={};pendingRevision=null;
  sentMeta=exact?{request,revision}:null;
  post({action:'settings',changes:sent,revision,...(exact?{settingsRequest:request}:{})});status('正在保存…','saving');
 }
 function change(key,value){
  if(revisioned()&&!Object.keys(pending).length)pendingRevision=settingsAuthority.revision;
  pending[key]=value;settings={...settings,[key]:value};
  if(!revisioned())blocked=false;
  if(!blocked){status('正在保存…','saving');clearTimeout(saveTimer);saveTimer=setTimeout(sendPatch,160);}
  applyVisual();
 }
 function monitorDraftRows(rows, optimistic){
  return (rows||[]).map(row=>{
    const edits=optimistic?.find(patch=>patch.id===row.id)?.edits||{};
    return {...row,...Object.fromEntries(Object.entries(edits).map(([key,change])=>[key,change.to]))};
  });
 }
 function mergeRejectedMonitors(first,last){
  const monitors=new Map();
  for(const row of [...(first||[]),...(last||[])]){
    if(!row.edits)continue;
    const previous=monitors.get(row.id)?.edits||{},edits={...previous};
    for(const [key,updated] of Object.entries(row.edits)){
      const from=previous[key]?.from??updated.from;
      if(from===updated.to)delete edits[key];else edits[key]={from,to:updated.to};
    }
    monitors.set(row.id,{id:row.id,edits});
  }
  return [...monitors.values()];
 }
 function resolveSettings(next){
  if(next.settingsProtocol===1){
    if(!Number.isSafeInteger(next.revision)||next.revision<=0)return;
    if(revisioned()&&next.revision<settingsAuthority.revision)return;
  }else if(revisioned())return;
  settingsAuthority=next;
  if(next.photoBusy===false)photoInFlight=false;
  const overlay=revisioned()?sent:Object.fromEntries(Object.entries(sent||{}).filter(([key])=>['glassStyle','glassOverrides','glassPresets'].includes(key)));
  settings={...next,...overlay,...pending};
  if(revisioned()&&(sent?.monitors||pending.monitors))settings.monitors=monitorDraftRows(monitorDraftRows(next.monitors,sent?.monitors),pending.monitors);
  applyVisual();if(page==='settings')renderSettings();
  if(next.error)status(next.error,'error');
 }
 function handleSettingsReply(m){
  if(!revisioned())return false;
  if(!sentMeta||m.settingsRequest!==sentMeta.request)return true;
  if(m.type==='saved'&&m.revision===settingsAuthority.revision){
    // Only an acknowledgement for our write may advance edits queued behind it.
    if(pendingRevision===sentMeta.revision)pendingRevision=m.revision;
    sent=null;sentMeta=null;blocked=false;settingsConflict=false;
    resolveSettings(settingsAuthority);status(m.message||'已保存');sendPatch();flushPhotoCommand();
  }else{
    const base=pendingRevision??sentMeta.revision;
    const rejectedMonitors=sent.monitors&&pending.monitors?mergeRejectedMonitors(sent.monitors,pending.monitors):null;
    pending={...sent,...pending,...(rejectedMonitors?{monitors:rejectedMonitors}:{})};pendingRevision=base;
    sent=null;sentMeta=null;photoCommand=null;blocked=true;
    settingsConflict=m.conflict===true||m.type==='saved'||base!==settingsAuthority.revision;
    resolveSettings(settingsAuthority);
    status(m.message||(settingsConflict?'设置已在其他入口更新，请检查后再保存；编辑仍保留。':'未能保存，编辑仍保留。'),'error');
  }
  return true;
 }
 function retrySettings(){
  if(!blocked)return;
  if(revisioned()){
    if(settingsConflict&&pending.monitors){
      const checked=[];
      for(const patch of pending.monitors.filter(row=>row.edits&&Object.keys(row.edits).length)){
        const target=settingsAuthority.monitors?.find(row=>row.id===patch.id&&row.editable!==false);
        if(!target){status('有显示器已不可编辑；原更改仍保留，可放弃后重新选择。','error');return;}
        const edits={};
        for(const [key,edit] of Object.entries(patch.edits)){
          if(target[key]===undefined){status('显示器字段无法核对，未保存。','error');return;}
          if(target[key]!==edit.to)edits[key]={from:target[key],to:edit.to};
        }
        checked.push({id:patch.id,edits});
      }
      pending.monitors=checked;
    }
    pendingRevision=settingsAuthority.revision;
  }
  blocked=false;settingsConflict=false;sendPatch();
 }
 function discardSettings(){
  if(!revisioned()||!blocked)return;
  clearTimeout(saveTimer);pending={};pendingRevision=null;blocked=false;settingsConflict=false;
  resolveSettings(settingsAuthority);status('已恢复当前保存的设置');
 }
 function flushPhotoCommand(){if(!photoCommand||sent||blocked||Object.keys(pending).length||settings?.photoBusy)return;if(!visible||page!=='settings'||section!=='components'){photoCommand=null;return;}const command=photoCommand;photoCommand=null;photoInFlight=true;renderSettings();post(command);}
 function managePhoto(command,id){if(!settings||settings.photoBusy||photoInFlight||photoCommand)return;if(blocked){status('请先重试保存设置，再管理照片','error');return;}photoCommand={action:'photos',command};if(id)photoCommand.id=id;sendPatch();flushPhotoCommand();if(page==='settings'&&section==='components')renderSettings();}
 function photoControls(){
  const group=element('section',undefined,{className:'component-group photo-settings'}),head=element('div',undefined,{className:'photo-heading'}),title=element('h2','照片',{className:'setting-section-title'}),seen=new Set();
  const photos=(Array.isArray(settings.photoCards)?settings.photoCards:[]).filter(card=>card&&/^Photo(?:[2-6])?$/.test(card.id)&&!seen.has(card.id)&&seen.add(card.id)).slice(0,6),busy=!!settings.photoBusy||photoInFlight||!!photoCommand;
  const add=element('button','＋ 添加照片',{id:'photos-add',type:'button',disabled:busy||photos.length>=6});add.addEventListener('click',()=>managePhoto('add'));
  head.append(title,element('span',photos.length+' / 6',{className:'photo-count'}),add);group.append(head);group.setAttribute('aria-label','照片卡片');group.setAttribute('aria-busy',String(busy));
  const list=element('div',undefined,{className:'photo-list'}),legacy=!photos.length&&(settings.desktopWidgets||[]).includes('Photo');
  for(const card of legacy?[{id:'Photo',title:'壁纸预览',legacy:true}]:photos){
   const item=element('article',undefined,{className:'photo-item'});item.dataset.photoId=card.id;
   const thumb=element('div',undefined,{className:'photo-thumbnail'}),label=String(card.title||'照片').slice(0,100);
   if(typeof card.image==='string'&&/^photo-cards\/[a-f0-9]{32}\.png$/.test(card.image)){const image=element('img',undefined,{src:card.image,alt:label,loading:'lazy',decoding:'async'});image.addEventListener('error',()=>{image.remove();thumb.append(element('span','照片'));},{once:true});thumb.append(image);}else thumb.append(element('span',card.legacy?'壁纸':'照片'));
   const details=element('div',undefined,{className:'photo-details'}),name=element('strong',label,{className:'photo-title',title:label}),actions=element('div',undefined,{className:'photo-actions'});
   const showLabel=element('label',undefined,{className:'photo-display'}),show=element('input',undefined,{type:'checkbox',checked:(settings.desktopWidgets||[]).includes(card.id),disabled:busy,className:'setting-switch'});show.dataset.widget=card.id;show.setAttribute('role','switch');show.setAttribute('aria-label','显示'+label);show.addEventListener('change',()=>change('desktopWidgets',show.checked?[...new Set([...(settings.desktopWidgets||[]),card.id])]:(settings.desktopWidgets||[]).filter(id=>id!==card.id)));showLabel.append(element('span','显示'),show);actions.append(showLabel);
   if(!card.legacy)for(const [command,text] of [['replace','换图'],['remove','移除']]){const button=element('button',text,{type:'button',disabled:busy});button.dataset.photoCommand=command;button.setAttribute('aria-label',text+'：'+label);button.addEventListener('click',()=>managePhoto(command,card.id));actions.append(button);}
   const hideLabel=element('label',undefined,{className:'photo-autohide'}),hide=element('input',undefined,{type:'checkbox',checked:(settings.autoHideWidgets||[]).includes(card.id),disabled:busy});hide.dataset.autoHideWidget=card.id;hide.setAttribute('aria-label',label+' · 遮挡时收起');hide.addEventListener('change',()=>change('autoHideWidgets',hide.checked?[...new Set([...(settings.autoHideWidgets||[]),card.id])]:(settings.autoHideWidgets||[]).filter(id=>id!==card.id)));hideLabel.append(hide,element('span','遮挡时收起'));
   details.append(name,actions,hideLabel);item.append(thumb,details);list.append(item);
  }
  group.append(list);if(!photos.length)group.append(element('p',legacy?'添加照片，替换壁纸预览':'可多选，每张独立摆放',{className:'photo-hint'}));
  if(settings.photoError){const error=element('p',String(settings.photoError),{className:'photo-error'});error.setAttribute('role','status');group.append(error);}return group;
 }
 function row(title,note,control){const kind=control.type==='checkbox'?'toggle':control.tagName==='SELECT'?'choice':control.classList.contains('range-control')?'range':'action',el=element('label',undefined,{className:'setting-row setting-'+kind}),copy=element('span',title);if(note)copy.append(element('small',note));el.append(copy,control);$('settings-fields').append(el);}
 function toggle(key,title,note){const el=element('input',undefined,{type:'checkbox',checked:!!settings[key],className:'setting-switch'});el.setAttribute('role','switch');el.dataset.setting=key;el.addEventListener('change',()=>change(key,el.checked));row(title,note,el);}
 function choice(key,title,note,options){const select=element('select');select.dataset.setting=key;for(const [value,label] of options)select.append(element('option',label,{value:String(value)}));select.value=String(settings[key]);select.addEventListener('change',()=>change(key,typeof defaults[key]==='number'?Number(select.value):select.value));row(title,note,select);}
 function range(key,title,note,min,max,step=1,unit='%'){const wrap=element('div',undefined,{className:'range-control'}),input=element('input',undefined,{type:'range',min,max,step,value:settings[key]}),out=element('output',settings[key]+unit);input.dataset.setting=key;input.setAttribute('aria-label',title);input.addEventListener('input',()=>out.textContent=input.value+unit);input.addEventListener('change',()=>change(key,Number(input.value)));wrap.append(input,out);row(title,note,wrap);}
 function note(text){$('settings-fields').append(element('p',text,{className:'settings-note'}));}
 function heading(text){$('settings-fields').append(element('h2',text,{className:'setting-section-title'}));}
 function updateLayoutLock(){const button=$('layout-lock');if(!button||!settings)return;button.textContent=settings.layoutLocked?'解锁布局':'锁定布局';button.setAttribute('aria-pressed',String(!!settings.layoutLocked));button.title=settings.layoutLocked?'布局已锁定，点击允许拖动位置':'锁定小组件、组件栏与台前调度的位置';}
 let editorSync=0;
 function syncGlassEditor(){if(editorSync)return;editorSync=requestAnimationFrame(()=>{editorSync=0;const frame=$('glass-editor');if(!frame||!settings)return;frame.contentWindow?.postMessage({type:'glass-editor-state',active:visible&&page==='settings'&&section==='glass',motionPaused:!!(layout?.paused||settings.manualPaused||settings.reducedMotion),settings:{wallpaperVersion:layout?.wallpaper??0,wallpaperFile:layout?.wallpaperFile||'wallpaper.png',glassStyle:settings.glassStyle||'',glassOverrides:settings.glassOverrides||{},glassPresets:settings.glassPresets||[],glassOpacity:settings.glassOpacity,liveGlassBackground:!!settings.liveGlassBackground},status:{state:$('workspace-status').dataset.state,message:$('workspace-status').textContent}},location.origin);});}
 function validParameters(value){if(!value||typeof value!=='object'||Array.isArray(value))return false;const ranges=window.PrismGlassMaterials?.ranges;if(!ranges)return false;return Object.entries(value).every(([key,number])=>ranges[key]&&typeof number==='number'&&Number.isFinite(number)&&number>=ranges[key].min&&number<=ranges[key].max);}
 function validOverrides(value){return value&&typeof value==='object'&&!Array.isArray(value)&&Object.keys(value).length<=10&&Object.entries(value).every(([key,parameters])=>/^[A-J]$/.test(key)&&validParameters(parameters));}
 function validPresets(value){if(!Array.isArray(value)||value.length>64)return false;const ids=new Set();return value.every(p=>p&&typeof p==='object'&&/^user-[a-f0-9]{32}$/.test(p.id)&&!ids.has(p.id)&&ids.add(p.id)&&typeof p.name==='string'&&p.name===p.name.trim()&&p.name.length>0&&p.name.length<=48&&!/[\u0000-\u001f\u007f]/.test(p.name)&&/^[A-J]$/.test(p.baseStyle)&&validParameters(p.parameters));}
 window.addEventListener('message',event=>{const frame=$('glass-editor');if(!frame||event.source!==frame.contentWindow||event.origin!==location.origin||!settings)return;const data=event.data;if(data?.type==='glass-editor-ready'){syncGlassEditor();return;}if(data?.type==='glass-editor-dismiss'){dismiss();return;}if(data?.type!=='glass-editor-change'||!data.changes||typeof data.changes!=='object'||Array.isArray(data.changes))return;const changes=data.changes,keys=Object.keys(changes);if(!keys.length||keys.some(key=>!['glassStyle','glassOverrides','glassPresets'].includes(key)))return;if('glassOverrides' in changes&&!validOverrides(changes.glassOverrides))return;if('glassPresets' in changes&&!validPresets(changes.glassPresets))return;if('glassStyle' in changes){const style=changes.glassStyle;if(typeof style!=='string'||!(/^[A-J]$/.test(style)||style===''||(changes.glassPresets||settings.glassPresets||[]).some(p=>p.id===style)))return;}for(const key of keys)change(key,changes[key]);sendPatch();});
 function glassControls(){
  const frame=element('iframe',undefined,{id:'glass-editor',title:'玻璃材质编辑器',src:'glass-editor.html?settings'});frame.setAttribute('sandbox',window.PrismDesktop?'allow-scripts allow-same-origin allow-forms':'allow-scripts allow-same-origin');frame.addEventListener('load',syncGlassEditor);$('settings-fields').append(frame);
  const bar=element('div',undefined,{className:'glass-runtime-controls'}),liveLabel=element('label'),live=element('input',undefined,{type:'checkbox',checked:!!settings.liveGlassBackground,className:'setting-switch'});live.dataset.setting='liveGlassBackground';live.setAttribute('role','switch');live.addEventListener('change',()=>change('liveGlassBackground',live.checked));liveLabel.title='读取后方窗口与 Lively 动态壁纸，仅在本机处理；关闭后使用静态壁纸取样';liveLabel.append(element('span','桌面实时背景'),live);
  const strengthLabel=element('label'),strength=element('input',undefined,{type:'range',min:60,max:100,step:1,value:settings.glassOpacity||100}),out=element('output',(settings.glassOpacity||100)+'%');strength.dataset.setting='glassOpacity';strength.setAttribute('aria-label','桌面玻璃强度');strength.addEventListener('input',()=>out.textContent=strength.value+'%');strength.addEventListener('change',()=>change('glassOpacity',Number(strength.value)));strengthLabel.append(element('span','桌面玻璃强度'),strength,out);bar.append(liveLabel,strengthLabel);$('settings-fields').append(bar);syncGlassEditor();
 }
 function updateControlsStatus(){
  const check=$('updates-check');if(!check)return;
  const state=updates.state,error=state==='error'||state==='failed',downloading=state==='downloading',open=$('updates-open'),auto=$('updates-auto');
  const message=state==='ready'&&!updates.automaticEnabled?'新版已下载并通过校验。启用自动覆盖更新后可安装。':updates.message||'';
  if(!blocked)status(message,error?'error':'');
  $('updates-current').textContent=updates.current||'—';$('updates-latest').textContent=updates.latest||'尚未检查';
  $('updates-status').textContent=downloading?`${message} ${Math.max(0,Math.min(100,Number(updates.progress)||0))}%`:message;
  auto.checked=!!updates.automaticEnabled;auto.disabled=updateSettingPending||!updates.automaticSupported||state==='applying';
  $('updates-auto-note').textContent=updates.automaticSupported?'开启后后台检查并下载，验证通过且可安全重启时覆盖安装。':'通过官方安装器安装后可使用自动覆盖更新。';
  check.disabled=['checking','downloading','applying'].includes(state);
  check.textContent=state==='checking'?'检查中…':downloading?'下载中…':state==='applying'?'安装准备中…':error?'重试检查':'检查更新';
  open.hidden=!['available','downloading','ready','failed','error'].includes(state);
  open.textContent=state==='error'?'打开官方发布页 ↗':'打开官方发布页下载 ↗';
 }
 function updateControls(){
  row('当前版本','',element('span','',{id:'updates-current'}));row('最新正式版本','来自 PrismGlass 官方 GitHub 仓库',element('span','',{id:'updates-latest'}));
  const auto=element('input',undefined,{id:'updates-auto',type:'checkbox',className:'setting-switch'});auto.setAttribute('role','switch');auto.setAttribute('aria-describedby','updates-auto-note');
  auto.addEventListener('change',()=>{updateSettingPending=true;post({action:'updates-auto',enabled:auto.checked});updateControlsStatus();});row('自动覆盖更新','',auto);
  $('settings-fields').append(element('p','',{id:'updates-auto-note',className:'settings-note'}));
  const message=element('p','',{id:'updates-status',className:'settings-note'});message.setAttribute('role','status');$('settings-fields').append(message);
  const check=element('button','检查更新',{id:'updates-check',type:'button'});check.addEventListener('click',()=>{updates={...updates,state:'checking',message:'正在检查最新正式版本…'};updateControlsStatus();post({action:'updates-check'});});
  const download=element('button','打开官方发布页下载 ↗',{id:'updates-open',type:'button',hidden:true});download.addEventListener('click',()=>post({action:'updates-open'}));row('获取更新','自动更新开启时，检查到新版后开始下载。',check);$('settings-fields').append(download);
  updateControlsStatus();
 }
 function npuUpdate(){if(!$('npu-capture'))return;$('npu-capture').disabled=!npu.available||npu.busy;$('npu-capture').textContent=npu.busy?'正在识别…':'提取当前屏幕文字';$('npu-copy').disabled=!npu.text||npu.busy;$('npu-clear').disabled=npu.canceling||!npu.text&&!npu.busy;$('npu-clear').textContent=npu.busy?'取消识别':'清除';$('npu-result').value=npu.text;$('npu-status').textContent=npu.message||'识别结果只保留在当前窗口。';$('npu-status').dataset.error=String(npu.error);}
 function npuControls(){
  note('提取设置窗口所在屏幕的文字。点击后窗口会短暂隐藏；画面仅在本机处理，不保存截图。识别可能有误，请核对后复制。');
  const actions=element('div',undefined,{className:'companion-actions'}),capture=element('button','提取当前屏幕文字',{id:'npu-capture',type:'button'}),copy=element('button','复制文字',{id:'npu-copy',type:'button'}),clear=element('button','清除',{id:'npu-clear',type:'button'});
  capture.addEventListener('click',()=>{if(npu.busy||!npu.available)return;npu={...npu,busy:true,text:'',message:'正在识别…',error:false};npuUpdate();post({action:'npu-capture'});});copy.addEventListener('click',()=>post({action:'npu-copy'}));clear.addEventListener('click',()=>{npu={...npu,canceling:npu.busy,text:'',message:npu.busy?'正在取消…':'已清除',error:false};npuUpdate();post({action:'npu-clear'});});actions.append(capture,copy,clear);
  const message=element('p','',{id:'npu-status',className:'life-note'});message.setAttribute('role','status');const result=element('textarea',undefined,{id:'npu-result',readOnly:true,rows:10,placeholder:'识别出的文字会显示在这里'});result.setAttribute('aria-label','提取的屏幕文字');$('settings-fields').append(actions,message,result);npuUpdate();if(!npu.loaded)post({action:'npu-read'});
 }
 function startupControlsUpdate(){const input=$('login-startup');if(!input)return;input.checked=!!startup.enabled;input.disabled=!startup.loaded||startup.busy||!!startup.error;const message=$('startup-status');message.textContent=startup.error||(startup.busy?'正在保存…':startup.systemDisabled?'Windows 已禁用这个启动项，请在 Windows 启动应用中开启。':startup.enabled?'已开启，下次登录 Windows 时生效。':'已关闭，默认不会随 Windows 启动。');}
 function startupControls(){const input=element('input',undefined,{id:'login-startup',type:'checkbox'});input.addEventListener('change',()=>{startup.busy=true;post({action:'startup',enabled:input.checked});startupControlsUpdate();});row('开机自启','登录当前 Windows 账户后自动开启 PrismGlass；默认关闭。',input);const message=element('p','',{id:'startup-status',className:'settings-note'});message.setAttribute('role','status');$('settings-fields').append(message);const button=element('button','Windows 启动应用 ↗',{type:'button'});button.addEventListener('click',()=>post({action:'system',command:'startup-settings'}));row('系统启动管理','如果被 Windows 禁用，可在这里检查。',button);note('开启自启只影响这台电脑的桌面美化；伴随屏服务仍需手动连接。退出 PrismGlass 会恢复普通 Windows 桌面，不会取消已开启的自启。');startupControlsUpdate();}
 function go(next){if(section==='weather'&&next!=='weather')cancelWeather();if(section==='npu'&&next!=='npu')npu={...npu,text:'',busy:false,message:'',error:false};section=next;if(!blocked)status(section==='companion'?'连接与权限管理':section==='npu'?'文字不会自动保存':'设置会自动保存');post({action:'section',section});requestAnimationFrame(()=>document.querySelector('#settings-nav [aria-current=page]')?.scrollIntoView({block:'nearest'}));if(section==='startup')post({action:'startup-read'});renderSettings();}
 function cancelWeather(keepOffline=false){const request=weather.request++;weather.busy=false;weather.error='';if(!keepOffline){weather.more=false;weather.places=[];}post({action:keepOffline?'weather-cancel-others':'weather-cancel',request});}
 function weatherResults(){const list=$('weather-results');if(!list)return;list.replaceChildren();const message=$('weather-search-status');message.textContent=weather.busy?(weather.more?'正在联网搜索，仍可选择本机结果。':'正在搜索…'):weather.error||(!weather.places.length?'输入城市名并搜索，例如“杭州”或“London”。':'选择匹配的城市，保存后自动更新天气。');$('weather-search').disabled=weather.busy;$('weather-cancel').hidden=!weather.busy;$('weather-others').hidden=!weather.more;$('weather-others').disabled=weather.busy;
  for(const [index,place] of weather.places.entries()){const button=element('button',place.name,{type:'button',className:'weather-result'});button.addEventListener('click',()=>{post({action:'weather-select',request:weather.request,index});if(weather.busy&&weather.more){cancelWeather(true);weatherResults();}});list.append(button);}
 }
 function weatherControls(){note('先查内置 GeoNames 城市目录。未命中或点击「搜索其他同名地点」时，将城市名发送给 Open-Meteo。选择后按城市坐标读取 Open-Meteo 预报，中国城市遇到该服务不可用时尝试晴钟 7Timer! 的 3 小时分时预报。使用所选城市，不读取设备定位。同名位置请核对完整所属地区。');
  const current=element('p',weather.loadError||('当前城市：'+(weather.place?.name||'尚未选择，沿用当前天气配置')),{id:'weather-current',className:'settings-note'});$('settings-fields').append(current);
  const form=element('form',undefined,{className:'weather-search-form'}),input=element('input',undefined,{id:'weather-query',type:'search',value:weather.query,maxLength:80,placeholder:'输入城市名称'});input.setAttribute('aria-label','天气城市名称');input.addEventListener('input',()=>{weather.query=input.value;if(weather.busy||weather.places.length){cancelWeather();weather.error='';weatherResults();}});
  const search=element('button','搜索城市',{id:'weather-search',type:'submit'}),cancel=element('button','取消',{id:'weather-cancel',type:'button',hidden:!weather.busy}),others=element('button','搜索其他同名地点',{id:'weather-others',type:'button',hidden:true});
  cancel.addEventListener('click',()=>{cancelWeather(weather.more);weather.error='已取消搜索';weatherResults();});
  others.addEventListener('click',()=>{if(!weather.more||weather.busy)return;weather.busy=true;weather.error='';post({action:'weather-search-others',request:++weather.request});weatherResults();cancel.focus();});
  form.addEventListener('submit',e=>{e.preventDefault();if(composing||weather.busy)return;const query=weather.query.trim();if(query.length<2){weather.error='请输入至少 2 个字的城市名称。';weatherResults();input.focus();return;}weather.request++;weather.busy=true;weather.more=false;weather.error='';weather.places=[];weatherResults();post({action:'weather-search',query,request:weather.request});});form.append(input,search,cancel);$('settings-fields').append(form,element('p','',{id:'weather-search-status',className:'life-note'}),element('div',undefined,{id:'weather-results',className:'weather-results'}),others);$('weather-search-status').setAttribute('role','status');weatherResults();
 }
 function welcomeControls(){
  const wish=element('p',undefined,{className:'welcome-wish'});const declaration=element('strong',undefined,{className:'welcome-peace'});declaration.append(element('span','我们的心愿是世界和平'),element('small','Our wish is world peace.',{lang:'en'}));wish.append(element('span','感谢您使用 PrismGlass。',{className:'welcome-thanks'}),declaration);$('settings-fields').append(wish);
  note('可从顶栏齿轮或托盘中的“PrismGlass 设置”打开设置。');
  for(const [target,title,detail,label] of [['weather','天气城市','选择城市后，桌面和伴随屏使用同一份天气。','选择城市'],['lyrics','Dock 歌词','播放音乐后开启歌词显示；在线匹配由你单独开启。','设置歌词'],['displays','显示器','副屏默认关闭，可按屏幕分别开启 Dock 和组件。','设置显示器'],['launcher','应用中心','搜索应用，调整分类，把常用应用固定到 Dock。','整理应用']]){const button=element('button',label,{type:'button'});button.addEventListener('click',()=>go(target));row(title,detail,button);}
  const companion=element('button','连接 iPad',{type:'button'});companion.addEventListener('click',()=>post({action:'companion-open'}));row('可选：iPad 伴随屏','打开连接向导，按需配对和授权；默认不开启网络服务。',companion);
  heading('日常使用');note('点击 Dock 图标打开应用；当前前台应用再次点击会最小化。点击应用中心，或按 '+(settings.hotkey||'你设置的快捷键')+' 搜索应用。退出时使用托盘菜单或开始菜单里的“退出 PrismGlass”，恢复普通 Windows 桌面。');
  const done=element('button','完成',{type:'button',className:'welcome-done'});done.addEventListener('click',dismiss);$('settings-fields').append(done);
 }
 function searchSettings(){
  const query=$('settings-query').value.trim().normalize('NFKC').toLowerCase(),terms=query.split(/\s+/).filter(Boolean),results=$('settings-search-results');results.replaceChildren();$('settings-search-clear').disabled=!$('settings-query').value;
  if(!terms.length){results.hidden=true;$('settings-search-status').textContent='';return;}
  const matches=Object.entries(searchableSettings).filter(([id,words])=>terms.every(term=>[pages[id][1],...words].join(' ').normalize('NFKC').toLowerCase().includes(term))).sort(([a],[b])=>Number(pages[b][1].toLowerCase()===query)-Number(pages[a][1].toLowerCase()===query));
  for(const [target,[description]] of matches){const item=element('li'),button=element('button',undefined,{type:'button'});button.dataset.settingsTarget=target;button.append(element('strong',pages[target][1]),element('span',description));button.addEventListener('click',()=>{go(target);$('settings-title').focus({preventScroll:true});document.querySelector('.settings-scroll').scrollTop=0;});item.append(button);results.append(item);}
  results.hidden=!matches.length;$('settings-search-status').textContent=matches.length?'找到 '+matches.length+' 个设置页面':'没有找到相关设置，试试“动画”“玻璃”或“快捷键”。';
 }
 function visibility(key,names){const orderKey=key==='hiddenCards'?'cardOrder':'leftCardOrder',order=[...new Set([...(settings[orderKey]||[]),...Object.keys(names)])].filter(id=>names[id]);for(const [at,id] of order.entries()){const input=element('input',undefined,{type:'checkbox',checked:!(settings[key]||[]).includes(id)});input.dataset.visibility=id;input.setAttribute('aria-label','显示'+names[id]);input.addEventListener('change',()=>{const hidden=new Set(settings[key]||[]);input.checked?hidden.delete(id):hidden.add(id);change(key,[...hidden]);});const controls=element('div',undefined,{className:'component-order'});for(const delta of [-1,1]){const button=element('button',delta<0?'↑':'↓',{disabled:at+delta<0||at+delta>=order.length,type:'button'});button.setAttribute('aria-label',(delta<0?'上移':'下移')+names[id]);button.addEventListener('click',()=>{const next=order.slice();[next[at],next[at+delta]]=[next[at+delta],next[at]];change(orderKey,next);renderSettings();});controls.append(button);}controls.append(input);row(names[id],'',controls);}}
 function changeMonitor(id,key,value){
  if(!window.PrismDesktop){change('monitors',settings.monitors.map(row=>row.id===id?{...row,[key]:value}:row));return;}
  // The web page is also shipped with 2.0.1's C# host. Only the Rust host
  // receives a per-field change with an explicit previous value.
  const list=settings.monitors.map(row=>{
   const orig=pending.monitors?.find(saved=>saved.id===row.id);
   const edits={...(orig?.edits||{})};
   const next={...row};delete next.edits;
   if(row.id===id){
    const from=edits[key]?.from??row[key];
    if(from===value)delete edits[key];else edits[key]={from,to:value};
    next[key]=value;
   }
   if(Object.keys(edits).length)next.edits=edits;
   return next;
  });
  change('monitors',list);
 }
 function monitorControls(){for(const monitor of settings.monitors||[]){const card=element('section',undefined,{className:'monitor-card'});card.dataset.connected=String(monitor.connected!==false);card.append(element('h3',(monitor.name||monitor.id)+(monitor.primary?' · 主屏幕':'')),element('small',monitor.connected===false?'已断开 · 保留配置，重新连接后恢复':'已连接'));
   const options=element('div',undefined,{className:'monitor-options'});for(const [key,name] of Object.entries({enabled:'启用',top:'顶栏',left:'左侧组件',right:'右侧组件',dock:'Dock'})){const label=element('label',name),input=element('input',undefined,{type:'checkbox',checked:monitor[key]!==false,disabled:monitor.editable===false});input.addEventListener('change',()=>changeMonitor(monitor.id,key,input.checked));label.prepend(input);options.append(label);}
   const offset=element('input',undefined,{type:'range',min:0,max:200,step:2,value:monitor.dockOffset??18,disabled:monitor.editable===false});offset.setAttribute('aria-label','Dock 距离底边');const label=element('label','Dock 距离底边 · '+(monitor.dockOffset??18)+' px',{className:'setting-row'});offset.addEventListener('input',()=>label.firstChild.textContent='Dock 距离底边 · '+offset.value+' px');offset.addEventListener('change',()=>changeMonitor(monitor.id,'dockOffset',Number(offset.value)));label.append(offset);card.append(options,label);$('settings-fields').append(card);
  }note('每块屏幕单独保存配置，重新连接后恢复。设置可从主屏幕打开。');}
 function renderSettings(){if(!settings)return;const fields=$('settings-fields');const keepEditor=section==='glass'&&fields.dataset.section==='glass'&&!!$('glass-editor');fields.dataset.section=section;if(!keepEditor)fields.replaceChildren();$('keyboard-hint').textContent=section==='companion'?'Esc 关闭':'自动保存 · Esc 关闭';$('settings-title').textContent=pages[section][1];$('settings-subtitle').textContent=pages[section][2];$('settings-lyrics').hidden=section!=='lyrics';$('runtime-state').hidden=!['performance','dock'].includes(section);$('reset-page').hidden=['displays','welcome','weather','startup','updates','companion','npu'].includes(section);
  $('settings-search').hidden=!window.PrismDesktop&&section!=='welcome';
  for(const button of $('settings-nav').children)button.setAttribute('aria-current',button.dataset.page===section?'page':'false');
  if(section==='welcome')welcomeControls();
  if(section==='startup')startupControls();
  if(section==='updates')updateControls();
  if(section==='npu'){npuControls();$('keyboard-hint').textContent='本机识别 · Esc 关闭';}
  if(section==='companion'){const manage=element('button','管理 iPad 伴随屏',{id:'companion-open',type:'button'});manage.onclick=()=>post({action:'companion-open'});fields.append(manage);}
  if(section==='weather')weatherControls();
  if(section==='appearance'){const preview=element('div',undefined,{className:'theme-preview'});preview.dataset.theme=settings.theme;for(const symbol of ['▦','◈','♫','⌁'])preview.append(element('i',symbol));fields.append(preview);choice('theme','主题','',[['Sky','Sky · 晴空'],['Astro','Astro · 星空']]);range('textScale','文字大小','',90,130,5);toggle('reducedMotion','减少动态效果','');const cursor=element('button','鼠标与拖尾 ↗');cursor.addEventListener('click',()=>post({action:'system',command:'cursor-settings'}));row('鼠标','指针样式、大小与拖尾',cursor);const lock=element('button','锁定布局',{id:'layout-lock',type:'button'});lock.addEventListener('click',()=>{change('layoutLocked',!settings.layoutLocked);sendPatch();});row('布局','锁定小组件、组件栏与台前调度的位置，点击功能照常使用。',lock);updateLayoutLock();}
  if(section==='glass'){if(!keepEditor)glassControls();else{const live=fields.querySelector('[data-setting=liveGlassBackground]'),strength=fields.querySelector('[data-setting=glassOpacity]');live.checked=!!settings.liveGlassBackground;strength.value=settings.glassOpacity||100;strength.nextElementSibling.textContent=strength.value+'%';syncGlassEditor();}}
  if(section==='components'){
   heading('顶部与任务栏组件');toggle('topAutoHide','顶部灵动岛 · 被窗口遮挡时自动收起','关闭后保持在窗口前方，实时玻璃可透出后方画面');toggle('dockAutoHide','Dock 任务栏 · 被窗口遮挡时自动收起','与 Dock 页面同步；不更改 Windows 任务栏设置');
   const topGroup=element('section',undefined,{className:'component-group'});topGroup.append(...fields.children);
   heading('桌面卡片');
   for(const [name,label] of Object.entries({Weather:'天气',System:'系统性能',Clock:'时钟',Calendar:'日历',Battery:'电池',Folders:'常用位置',Music:'当前曲目',Focus:'专注',Tools:'工具',BreathingOrb:'呼吸光球',DigitalClock:'数码钟',Moon:'月相',Hourglass:'专注沙漏',SunPath:'日光窗',YearDots:'期待日历',Tide:'潮汐休息',Orrery:'专注星仪',Bonsai:'待办盆景'})){
    const input=element('input',undefined,{type:'checkbox',checked:(settings.desktopWidgets||[]).includes(name)});input.dataset.widget=name;
    input.addEventListener('change',()=>change('desktopWidgets',input.checked?[...(settings.desktopWidgets||[]),name]:(settings.desktopWidgets||[]).filter(item=>item!==name)));row(label,'',input);
    const hide=element('input',undefined,{type:'checkbox',checked:(settings.autoHideWidgets||[]).includes(name)});hide.dataset.autoHideWidget=name;hide.setAttribute('aria-label',label+' · 被窗口遮挡时自动收起');hide.addEventListener('change',()=>change('autoHideWidgets',hide.checked?[...(settings.autoHideWidgets||[]),name]:(settings.autoHideWidgets||[]).filter(item=>item!==name)));row(label+' · 遮挡时收起','',hide);
   }
   const cards=element('section',undefined,{className:'component-group component-cards'});cards.append(...fields.children);
   heading('左侧栏');toggle('leftAutoHide','被窗口遮挡时自动收起','关闭后保持在窗口前方');visibility('hiddenLeftCards',left);
   const leftRail=element('section',undefined,{className:'component-group'});leftRail.append(...fields.children);
   heading('右侧栏');toggle('rightAutoHide','被窗口遮挡时自动收起','关闭后保持在窗口前方');visibility('hiddenCards',right);
   const rightRail=element('section',undefined,{className:'component-group'});rightRail.append(...fields.children);
   const columns=element('div',undefined,{className:'component-settings'});columns.append(cards,leftRail,rightRail);fields.append(photoControls(),topGroup,columns);note('锁定布局后，小组件、组件栏和台前调度位置不再随拖动改变，点击功能照常使用。');
  }
  if(section==='launcher'){choice('gridColumns','每行应用数','重新排版不会改变已保存顺序',[[5,'5 个 · 宽松'],[6,'6 个 · 标准'],[7,'7 个 · 紧凑'],[8,'8 个 · 密集']]);toggle('showLabels','显示应用名称','关闭后仍可通过搜索和工具提示识别');const button=element('button','整理应用与分类');button.addEventListener('click',()=>open('apps'));row('应用库','',button);note('收录桌面、开始菜单、商店应用和手动添加的入口。拖动只改变这里的排列，不移动原文件。可以给多音字应用设置搜索别名。');}
  if(section==='dock'){toggle('windowAnimations','Dock 窗口展开与收起动画','关闭时按系统方式直接显示或收起；开启时沿 Dock 图标曲面展开和收拢。台前调度可独立开启。');toggle('stageManager','台前调度','以侧倾小窗显示窗口组；点击切换、拖放或 Shift 点击并组，右键拆分。关闭后恢复窗口。');toggle('stageHideCovered','最大化或全屏时隐藏','普通窗口最大化时，在屏幕左边缘中段停留即可查看窗口组。游戏或演示全屏时保持隐藏。');choice('stageGroupLayout','窗口组布局','并组时排列；之后保留手动调整',[['auto','自动 · 两窗并排，多窗网格'],['columns','并排'],['grid','网格'],['preserve','保留位置']]);choice('stageSingleSize','单窗呼出尺寸','最大化和全屏窗口保持原状态',[['fit','自动适配'],['remember','记住上次大小']]);range('stageMaxWidth','单窗最大宽度','相对可用工作区；下次呼出时应用',50,100);range('stageMaxHeight','单窗最大高度','适配后仍可手动调整',50,100);toggle('dockAutoHide','被窗口遮挡时自动收起','靠近屏幕底边，或打开应用中心时保持可见');range('dockIconSize','图标尺寸','按当前屏幕可用宽度排列',32,72,4,' px');note('按住图标拖动可重新排序，Esc 取消；拖离 Dock 只取消固定。应用中心菜单可以固定入口，拖向 Dock 同样有效。');}
  if(section==='shortcuts'){const input=element('input',undefined,{type:'text',readOnly:true,value:settings.hotkey});input.dataset.setting='hotkey';input.setAttribute('aria-label','唤起应用中心快捷键');input.addEventListener('keydown',e=>{if(e.key==='Tab')return;if(e.key==='Escape'){e.preventDefault();e.stopPropagation();input.value=settings.hotkey;input.blur();return;}e.preventDefault();if(e.isComposing||['Control','Alt','Shift','Meta'].includes(e.key))return;const modifiers=[e.ctrlKey?'Ctrl':'',e.altKey?'Alt':'',e.shiftKey?'Shift':''].filter(Boolean);if(!modifiers.length){status('请包含 Ctrl、Alt 或 Shift 修饰键','error');return;}const key=e.code==='Space'?'Space':/^[a-z0-9]$/i.test(e.key)?e.key.toUpperCase():/^F([1-9]|1[0-2])$/.test(e.key)?e.key:null;if(!key){status('请选择字母、数字、空格或 F1–F12','error');return;}input.value=[...modifiers,key].join('+');change('hotkey',input.value);});const capture=element('div',undefined,{className:'component-order'}),clear=element('button','清除',{type:'button'});clear.addEventListener('click',()=>{input.value='';change('hotkey','');});capture.append(input,clear);row('唤起应用中心','点击后录制组合键；Esc 取消，占用时保留原绑定',capture);note('应用中心内：Ctrl+K 聚焦搜索，方向键选择，Enter 打开，Tab 遍历控件。Esc 依次取消拖动、关闭菜单或文件夹、关闭应用中心。中文输入法选字时不会触发打开。');}
  if(section==='displays')monitorControls();
  if(section==='performance'){toggle('manualPaused','手动暂停动效','其他暂停原因消失后也保持暂停');toggle('pauseOnBattery','使用电池时暂停','接通电源后按其他条件决定是否恢复');toggle('pauseOnPowerSaver','省电模式时暂停','跟随 Windows 省电状态');toggle('pauseOnRemote','远程桌面时暂停','降低远程会话中的绘制开销');note('全屏覆盖、锁屏或关闭屏幕时会暂停对应动效。');}
  window.PrismDesktop?.extend({section,settings,fields,row,choice,toggle,note,change,changeMonitor,post,element});
  window.dispatchEvent(new CustomEvent('prism-panel-change',{detail:{mode:page==='settings'&&section==='lyrics'?'music':''}}));
 }
 function applyVisual(){if(!settings)return;if(settings.reducedMotion||settings.manualPaused)stopAppsEntrance();updateLayoutLock();syncGlassEditor();document.documentElement.style.setProperty('--text-scale',(settings.textScale||100)/100);document.body.classList.toggle('reduced-motion',!!settings.reducedMotion);window.dispatchEvent(new CustomEvent('prism-settings-applied',{detail:settings}));window.PrismApps?.configure?.({columns:settings.gridColumns,showLabels:settings.showLabels});if(layout)renderGlass();}
 function renderGlass(){document.body.classList.toggle('welcome-motion-paused',!visible||!!layout?.paused||!!settings?.manualPaused);if(!layout||!glassReceive)return;glassReceive({...layout,type:'layout',width:innerWidth,height:innerHeight,theme:settings?.theme||layout.theme,paused:!visible||layout.paused||settings?.reducedMotion||reduced.matches,cards:[{name:'Workspace',x:1,y:1,w:innerWidth-2,h:innerHeight-2,r:32,fixedShape:true,rimStrength:.6}],...window.PrismDesktop?.geometry()});}
 function stopAppsEntrance(){$('apps-page').classList.remove('workspace-apps-opening');}
 function enterApps(){stopAppsEntrance();if(visible&&!reduced.matches&&!settings?.reducedMotion&&!settings?.manualPaused&&!layout?.paused)$('apps-page').classList.add('workspace-apps-opening');}
 function open(next){const nextPage=next==='apps'?'apps':'settings',entering=nextPage==='apps'&&(page!=='apps'||appsEntrancePending);page=nextPage;syncGlassEditor();if(page==='apps'){if(entering){appsEntrancePending=false;enterApps();}}else{appsEntrancePending=true;stopAppsEntrance();}$('apps-feedback').hidden=page!=='apps';$('workspace-status').hidden=page==='apps';settingsButtons();$('apps-page').hidden=page!=='apps';$('settings-page').hidden=page!=='settings';$('show-apps').setAttribute('aria-pressed',String(page==='apps'));$('show-settings').setAttribute('aria-pressed',String(page==='settings'));$('keyboard-hint').textContent=page==='apps'?'方向键选择 · Enter 打开 · Esc 返回':'自动保存 · Esc 关闭';post({action:'page',page,section});if(page==='apps')requestAnimationFrame(()=>PrismApps.focus());else{renderSettings();if(section==='companion'&&!blocked)status('连接与权限管理');requestAnimationFrame(()=>document.querySelector('#settings-nav [aria-current=page]')?.scrollIntoView({block:'nearest'}));}window.dispatchEvent(new CustomEvent('prism-panel-change',{detail:{mode:page==='settings'&&section==='lyrics'?'music':''}}));}
 function dismiss(){if(page==='apps'&&PrismApps.cancel())return;sendPatch();post({action:'close'});}
 function runtime(value){const box=$('runtime-state');box.replaceChildren(element('strong','当前运行状态'));const monitors=value?.monitors||value?.screens||[];if(monitors.length){for(const monitor of monitors){const line=element('div',(monitor.name||monitor.id||'显示器')+'：');const reasons=monitor.reasons||monitor.pauseReasons||[];line.append(element('span',reasons.length?reasons.join('、'):'动效可运行'));box.append(line);}}else{const reasons=value?.reasons||value?.pauseReasons||[];box.append(element('div',reasons.length?reasons.join('、'):'无活动暂停原因'));}if(value?.hotkeyError)box.append(element('div',value.hotkeyError));if(value?.stageError)box.append(element('div',value.stageError));if(value?.windowError)box.append(element('div',value.windowError));if(value?.glassError)box.append(element('div',value.glassError));}
 function receive(m){if(m.scope==='settings'&&(m.type==='saved'||m.type==='error')&&handleSettingsReply(m))return;if(m.scope==='apps'&&(m.type==='saved'||m.type==='error')){$('apps-feedback').textContent=m.message||'';$('apps-feedback').dataset.state=m.type==='error'?'error':'';return;}if(m.type==='layout'){layout=m;if(layout.paused)stopAppsEntrance();renderGlass();syncGlassEditor();glassReceive?.({type:'wallpaper',version:m.wallpaper,file:m.wallpaperFile});}else if(m.type==='apps'){PrismApps.update(m.snapshot);}else if(m.type==='apps-loading'){$('apps-feedback').setAttribute('aria-busy',String(m.loading));if(m.loading){$('apps-feedback').textContent='正在更新应用库…';$('apps-feedback').dataset.state='';}}else if(m.type==='settings'){resolveSettings(m.snapshot);}else if(m.type==='npu-status'){npu={...npu,...m.value,loaded:true};npuUpdate();}else if(m.type==='npu-result'){npu={...npu,text:m.text||'',busy:!!m.busy,canceling:!!m.canceling,message:m.message||'',error:!!m.error};npuUpdate();}else if(m.type==='updates'){updates=m.value;updateSettingPending=false;if(section==='updates')updateControlsStatus();}else if(m.type==='startup'){startup={...m.value,loaded:true,busy:false};if(section==='startup')startupControlsUpdate();}else if(m.type==='weather-location'){weather.place=m.place;weather.loadError=m.error||'';if($('weather-current'))$('weather-current').textContent=weather.loadError||('当前城市：'+(weather.place?.name||'尚未选择，沿用当前天气配置'));}else if(m.type==='weather-results'){if(m.request!==weather.request||!weather.busy)return;weather.busy=false;weather.more=m.more===true;weather.places=m.places||[];weather.error=m.error||'';weatherResults();}else if(m.type==='page'){if(pages[m.section])section=m.section;open(m.page);}else if(m.type==='dismiss')dismiss();else if(m.type==='visibility'){visible=!!m.visible;renderGlass();syncGlassEditor();if(!visible){cancelWeather();appsEntrancePending=true;stopAppsEntrance();PrismApps.suspend?.();window.dispatchEvent(new CustomEvent('prism-panel-change',{detail:{mode:''}}));}}else if(m.type==='runtime')runtime(m.value);else if(m.type==='saved'){if(m.scope==='settings'){sent=null;blocked=false;status(m.message||'已保存');sendPatch();flushPhotoCommand();if(page==='settings'&&section==='components')renderSettings();}else status(m.message||'已保存');}else if(m.type==='error'){if(m.scope==='settings')photoCommand=null;if(blocked&&m.scope!=='settings')return;if(sent&&m.scope==='settings'){pending={...sent,...pending};sent=null;blocked=true;}status(m.message||'未能保存，点击这里重试','error');}else if(m.type==='widgets'&&m.lyrics){for(const [id,key] of [['lyrics-toggle','enabled'],['lyrics-online','online'],['lyrics-gaps','holdGaps']]){const el=$(id);el.setAttribute('aria-checked',String(m.lyrics[key]));el.textContent=m.lyrics[key]?'开启':'关闭';}$('lyrics-status').textContent=m.lyrics.status||'';$('lyrics-offset').textContent=(m.lyrics.offsetMs/1000).toFixed(1)+' s';}}
 window.PrismDesktop?.configure(pages,searchableSettings);
 for(const [key,[icon,label]] of Object.entries(pages)){const button=element('button');button.dataset.page=key;const mark=element('span');mark.innerHTML='<svg class="control-icon" aria-hidden="true"><use href="control-icons.svg#'+key+'"/></svg>';button.append(mark,document.createTextNode(label));button.addEventListener('click',()=>go(key));$('settings-nav').append(button);}
 const windowsSettings=element('button','Windows 设置 ↗',{className:'quiet'});windowsSettings.style.marginTop='auto';windowsSettings.addEventListener('click',()=>post({action:'system',command:'windows-settings'}));$('settings-nav').append(windowsSettings);
 $('show-apps').addEventListener('click',()=>open('apps'));$('show-settings').addEventListener('click',()=>open('settings'));$('close-workspace').addEventListener('click',dismiss);
 $('workspace-status').addEventListener('click',()=>{if(!revisioned())retrySettings();});
 $('retry-save').addEventListener('click',retrySettings);
 $('discard-settings').addEventListener('click',discardSettings);
 $('settings-query').addEventListener('input',e=>{if(!e.isComposing)searchSettings();});$('settings-query').addEventListener('compositionend',searchSettings);
 function clearSettingsSearch(){$('settings-query').value='';searchSettings();$('settings-query').focus();}
 $('settings-search-clear').addEventListener('click',clearSettingsSearch);
 $('settings-search').addEventListener('submit',e=>{e.preventDefault();if(!composing&&!$('settings-search').hidden)$('settings-search-results').querySelector('button')?.click();});
 $('settings-search').addEventListener('keydown',e=>{if(composing||e.isComposing||e.keyCode===229)return;if(e.key==='Escape'&&$('settings-query').value){e.preventDefault();clearSettingsSearch();return;}const buttons=[...$('settings-search-results').querySelectorAll('button')],at=buttons.indexOf(document.activeElement);if(e.key==='ArrowDown'&&(e.target===$('settings-query')||at>=0)&&buttons.length){e.preventDefault();buttons[Math.min(buttons.length-1,at+1)].focus();}else if(e.key==='ArrowUp'&&at>=0){e.preventDefault();(buttons[at-1]||$('settings-query')).focus();}});
 const resetFields={appearance:['theme','textScale','reducedMotion',...(window.PrismDesktop?['trafficLights']:[])],glass:['glassStyle','glassOpacity','liveGlassBackground'],components:['desktopWidgets','autoHideWidgets','topAutoHide','leftAutoHide','rightAutoHide','dockAutoHide','hiddenCards','hiddenLeftCards','cardOrder','leftCardOrder'],launcher:['gridColumns','showLabels'],dock:['dockAutoHide','dockIconSize','windowAnimations','stageManager','stageHideCovered','stageGroupLayout','stageSingleSize','stageMaxWidth','stageMaxHeight'],shortcuts:['hotkey'],performance:['manualPaused','pauseOnBattery','pauseOnPowerSaver','pauseOnRemote']};
 $('reset-page').addEventListener('click',()=>{if(section==='lyrics'){post('action:lyrics-style-reset');return;}for(const key of resetFields[section]||[])change(key,defaults[key]??(key==='trafficLights'?'left':[]));renderSettings();});
 $('settings-lyrics').querySelectorAll('[data-action]').forEach(button=>button.addEventListener('click',()=>post('action:'+button.dataset.action)));
 document.addEventListener('compositionstart',()=>composing=true);document.addEventListener('compositionend',()=>composing=false);
 document.addEventListener('keydown',e=>{if(composing||e.isComposing||e.keyCode===229)return;if(e.key==='Escape'&&!e.defaultPrevented){e.preventDefault();dismiss();}if(e.ctrlKey&&e.key.toLowerCase()==='k'){e.preventDefault();open('apps');}});
 for(const name of ['pointermove','pointerdown','pointerup'])document.addEventListener(name,e=>glassReceive?.({type:'pointer',x:e.clientX*(window.PrismDesktop?devicePixelRatio:1),y:e.clientY*(window.PrismDesktop?devicePixelRatio:1),down:!!e.buttons}));document.addEventListener('pointerleave',()=>glassReceive?.({type:'pointer',x:-999,y:-999,down:false}));
 PrismGlassRenderer($('glass'),message=>{if(message==='painted')post('painted');else if(message.startsWith('error:'))post(message);},fn=>glassReceive=fn);
 $('apps-page').addEventListener('animationend',e=>{if(e.animationName==='workspace-apps-rise')stopAppsEntrance();});$('apps-page').addEventListener('animationcancel',e=>{if(e.animationName==='workspace-apps-rise')stopAppsEntrance();});PrismApps.init($('apps-page'),post);window.chrome?.webview?.addEventListener('message',e=>receive(e.data));window.addEventListener('resize',renderGlass);reduced.addEventListener('change',()=>{if(reduced.matches)stopAppsEntrance();renderGlass();syncGlassEditor();});window.addEventListener('pagehide',()=>{clearTimeout(saveTimer);sendPatch();});window.PrismWorkspace={receive,open,change,sendPatch,get state(){return{page,section,settings,pending,sent,blocked};}};post('ready');
})();

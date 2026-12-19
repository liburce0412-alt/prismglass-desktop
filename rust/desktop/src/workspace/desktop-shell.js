'use strict';
// The shell owns the borderless toolbar, navigation and accessible previews.
// Settings and activation still use the workbench's normal host messages.
window.PrismShell = (()=>{
  const $=id=>document.getElementById(id);
  const symbol=name=>'<svg class="control-icon" aria-hidden="true"><use href="control-icons.svg#'+name+'"></use></svg>';
  const path=d=>'<svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="'+d+'"/></svg>';
  const post=(command,side)=>window.chrome.webview.postMessage(JSON.stringify({action:'window',command,side}));
  const body=document.body;
  const magnifier=path('M16 16l5 5M18 10.5a7.5 7.5 0 1 1-15 0 7.5 7.5 0 0 1 15 0');
  const sections=[];
  let previous='', page='', current=-1;
  function fillRange(input){
    const min=Number(input.min||0), max=Number(input.max||100);
    const fraction=String(max>min?(input.valueAsNumber-min)/(max-min):0);
    if(input.style.getPropertyValue('--fraction')!==fraction)input.style.setProperty('--fraction',fraction);
  }
  function fillRanges(doc){
    for(const input of doc.querySelectorAll('input[type=range]'))fillRange(input);
  }
  function trackRanges(doc){
    // The original editor updates range values programmatically when a preset,
    // paired number input or host snapshot changes. Refresh only on those events.
    const update=()=>fillRanges(doc);
    doc.addEventListener('input',e=>{
      if(e.target.type==='range')fillRange(e.target);
      else if(e.target.type==='number')update();
    });
    doc.addEventListener('click',e=>{if(e.target.closest('button'))update();});
    doc.addEventListener('change',update);
    if(doc!==document){
      doc.addEventListener('submit',update);
      doc.defaultView.addEventListener('message',e=>{if(e.data?.type==='glass-editor-state')update();});
    }
    update();
  }
  function rememberSection(section){
    if(sections[current]!==section){
      sections.splice(current+1,sections.length,section);
      if(sections.length>32)sections.shift();
      current=sections.length-1;
    }
    $('section-back').disabled=current<=0;
    $('section-forward').disabled=current+1>=sections.length;
  }
  function visit(step){
    const next=current+step, target=sections[next];
    if(!target)return;
    current=next;
    // Reuse the actual page button so leaving a page also cancels its work.
    $('settings-nav').querySelector('[data-page="'+target+'"]').click();
  }
  function toolbar(more) {
    const header=document.querySelector('.workspace-header'), brand=header.querySelector('.workspace-brand');
    brand.innerHTML='<img alt="" src="brand.png" width="26" height="26"><strong>PrismGlass</strong>';
    const lamps=document.createElement('div');
    lamps.className='window-lights';
    lamps.setAttribute('role','group');
    lamps.setAttribute('aria-label','窗口控制');
    // Chromium dispatches click even when the pointer leaves the button
    // during a press and re-enters before release. Match native Frame::track:
    // leaving once, losing capture or deactivation cancels the entire press.
    let press=null;
    function cancelPress(){
      if(!press)return;
      const {button,id}=press;
      press=null;
      button.classList.remove('held');
      if(button.hasPointerCapture(id))button.releasePointerCapture(id);
    }
    window.addEventListener('blur',cancelPress);
    for(const [command,label,icon] of [
      ['close','关闭','<path d="M4.8 4.8l6.4 6.4m0-6.4l-6.4 6.4"/>'],
      ['minimize','最小化','<path d="M4 8h8"/>'],
      ['zoom','最大化','<path fill="currentColor" stroke="none" d="M4 4h6.4L4 10.4zm8 8H5.6L12 5.6z"/>']
    ]) {
      const lamp=document.createElement('button');
      lamp.type='button';
      lamp.dataset.window=command;
      lamp.setAttribute('aria-label',label);
      lamp.innerHTML='<svg aria-hidden="true" viewBox="0 0 16 16" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" fill="none">'+icon+'</svg>';
      const activate=()=>{
        if(command==='close'){
          PrismWorkspace.sendPatch();
          window.chrome.webview.postMessage('{"action":"close"}');
        }else post(command);
      };
      const inside=e=>lamp.contains(document.elementFromPoint(e.clientX,e.clientY));
      const owns=e=>press?.button===lamp&&press.id===e.pointerId;
      lamp.addEventListener('pointerdown',e=>{
        if(!e.isPrimary||e.button!==0)return;
        cancelPress();
        lamp.setPointerCapture(e.pointerId);
        press={button:lamp,id:e.pointerId};
        lamp.classList.add('held');
      });
      lamp.addEventListener('pointermove',e=>{if(owns(e)&&!inside(e))cancelPress();});
      lamp.addEventListener('pointerup',e=>{
        if(!owns(e))return;
        const fire=e.button===0&&lamp.hasPointerCapture(e.pointerId)&&inside(e);
        cancelPress();
        if(fire)activate();
      });
      for(const event of ['pointercancel','lostpointercapture']){
        lamp.addEventListener(event,e=>{if(owns(e))cancelPress();});
      }
      // Keyboard and accessibility activation have no pointer sequence.
      lamp.addEventListener('click',e=>{if(e.detail===0)activate();});
      lamps.append(lamp);
    }
    header.prepend(lamps);
    const history=document.createElement('div');
    history.id='section-history';
    history.setAttribute('role','group');
    history.setAttribute('aria-label','浏览设置');
    for(const [id,caption,step,icon,shortcut] of [
      ['section-back','后退',-1,'M15 5l-7 7 7 7','Alt+ArrowLeft'],
      ['section-forward','前进',1,'M9 5l7 7-7 7','Alt+ArrowRight']
    ]){
      const button=document.createElement('button');
      button.id=id;button.type='button';button.disabled=true;
      button.setAttribute('aria-label',caption);
      button.setAttribute('aria-keyshortcuts',shortcut);
      button.innerHTML=path(icon);
      button.onclick=()=>visit(step);
      history.append(button);
    }
    brand.after(history);
    more.innerHTML='<svg viewBox="0 0 24 24" aria-hidden="true"><g fill="currentColor"><circle cx="5" cy="12" r="1.85"/><circle cx="12" cy="12" r="1.85"/><circle cx="19" cy="12" r="1.85"/></g></svg>';
    $('show-apps').insertAdjacentHTML('afterbegin',symbol('launcher'));
    $('show-settings').insertAdjacentHTML('afterbegin',symbol('settings'));
    const search=$('settings-search');
    $('settings-nav').before(search);
    search.querySelector('label').innerHTML=magnifier;
    const query=$('settings-query');
    query.placeholder='搜索设置';
    query.setAttribute('aria-label','搜索设置');
    query.setAttribute('aria-keyshortcuts','Control+F');
    const clear=$('settings-search-clear');
    clear.setAttribute('aria-label','清除搜索');
    clear.innerHTML=path('M6 6l12 12M6 18L18 6');
    const reset=()=>{
      if(query.value){query.value='';query.dispatchEvent(new Event('input',{bubbles:true}));}
    };
    $('settings-search-results').addEventListener('click',e=>{if(e.target.closest('button'))reset();});
    search.addEventListener('focusout',()=>requestAnimationFrame(()=>{if(!search.contains(document.activeElement))reset()}));
    document.addEventListener('keydown',e=>{
      if(e.defaultPrevented||e.isComposing||e.keyCode===229||document.querySelector('dialog[open],.apps-dialog-shade'))return;
      if(e.ctrlKey&&!e.altKey&&e.key.toLowerCase()==='f'){
        e.preventDefault();
        const field=page==='apps'?document.querySelector('.apps-search'):query;
        field.focus();field.select();
      }
      if(page==='settings'&&e.altKey&&!e.ctrlKey&&!e.shiftKey&&['ArrowLeft','ArrowRight'].includes(e.key)&&!e.target.closest('input,select,textarea')){
        e.preventDefault();
        visit(e.key==='ArrowLeft'?-1:1);
      }
    });
    for(const [i,edge] of ['w','e','n','nw','ne','s','sw','se'].entries()){
      const handle=document.createElement('div');
      handle.className='frame-handle edge-'+edge;
      handle.setAttribute('aria-hidden','true');
      handle.addEventListener('pointerdown',e=>{
        if(e.button!==0||!e.isPrimary)return;
        e.preventDefault();
        if(handle.hasPointerCapture(e.pointerId))handle.releasePointerCapture(e.pointerId);
        post('resize',i+1);
      });
      body.append(handle);
    }
    window.chrome.webview.addEventListener('message',({data})=>{
      if(data.type==='active'){
        body.classList.toggle('inactive',!data.active);
        if(!data.active)cancelPress();
      }
      if(data.type==='visibility'&&!data.visible)cancelPress();
      if(data.type==='widgets'&&data.lyrics&&body.dataset.section==='lyrics')queueMicrotask(()=>fillRanges(document));
      if(data.type==='layout'){
        body.classList.toggle('maximized',!!data.maximized);
        body.classList.toggle('motion-paused',!!data.paused);
        const editor=$('glass-editor');
        if(editor)updateEditor(editor);
        lamps.lastElementChild.setAttribute('aria-label',data.maximized?'还原':'最大化');
      }
    });
    window.addEventListener('prism-settings-applied',e=>{
      const settings=e.detail;
      body.dataset.theme=settings.theme;
      if(body.classList.contains('lights-right')!==(settings.trafficLights==='right'))cancelPress();
      body.classList.toggle('lights-right',settings.trafficLights==='right');
      body.classList.toggle('large-type',settings.textScale>=120);
      body.classList.toggle('manual-pause',!!settings.manualPaused);
      const editor=$('glass-editor');
      if(editor)updateEditor(editor);
    });
  }
  function mount(more) {
    toolbar(more);
    trackRanges(document);
    window.addEventListener('prism-panel-change',()=>{
      page=window.PrismWorkspace?.state.page||'settings';
      body.dataset.page=page;
      $('settings-search').hidden=page!=='settings';
      if(page==='apps')previous='';
    });
    const nav=$('settings-nav');
    nav.addEventListener('keydown',e=>{
      if(e.altKey||e.ctrlKey||e.metaKey||e.isComposing||!e.target.matches('button[data-page]'))return;
      const buttons=[...nav.querySelectorAll('button[data-page]')];
      const i=buttons.indexOf(e.target);
      const next={ArrowUp:i-1,ArrowDown:i+1,Home:0,End:buttons.length-1}[e.key];
      if(next===undefined)return;
      e.preventDefault();
      if(buttons[next]&&next!==i){buttons[next].focus();buttons[next].click();}
    });
    queueMicrotask(()=>{
      const appsSearch=document.querySelector('.apps-search');
      appsSearch.insertAdjacentHTML('beforebegin',magnifier);
      appsSearch.setAttribute('aria-keyshortcuts','Control+F Control+K');
      for(const button of nav.querySelectorAll('[data-page]')){
        const label=document.createElement('span');
        label.className='nav-label';
        label.textContent=button.textContent;
        button.lastChild.replaceWith(label);
        button.setAttribute('aria-label',label.textContent);
        button.firstElementChild.className='nav-glyph';
      }
      const external=nav.querySelector('.quiet');
      if(external)external.innerHTML=symbol('settings')+'<span class="nav-label">Windows 设置</span>'+path('M6 18L18 6M7 6H18V17');
    });
  }
  function updateEditor(frame) {
    const doc=frame.contentDocument;
    if(!doc?.body||doc.URL==='about:blank')return;
    const theme=body.dataset.theme==='Astro'?'Astro':'Sky';
    doc.body.dataset.theme=theme;
    // Keep the preview on the same GPU text treatment as the workspace, even
    // when a dark and light part of the wallpaper cross the same label.
    const lab=doc.defaultView.GlassLab;
    if(lab?.getState().options?.textTheme!==theme)lab?.updateOptions({textTheme:theme});
    doc.body.classList.toggle('motion-paused',body.matches('.manual-pause,.motion-paused,.reduced-motion'));
    const scene=doc.getElementById('scene'), stage=doc.getElementById('preview-stage');
    if(!scene||!stage||scene.dataset.clipped)return;
    // The editor samples its own background across the full texture. Limit the
    // visible canvas to the preview; outside it the window lens stays continuous.
    const clip=()=>{
      const {top,right,bottom,left}=stage.getBoundingClientRect();
      const px=n=>Math.round(n*devicePixelRatio)/devicePixelRatio+'px';
      scene.style.clipPath='inset('+px(top)+' calc(100% - '+px(right)+') calc(100% - '+px(bottom)+') '+px(left)+' round 14px)';
    };
    scene.dataset.clipped='true';
    trackRanges(doc);
    clip();
    const observer=new ResizeObserver(clip);
    observer.observe(stage);
    observer.observe(doc.body);
    doc.addEventListener('scroll',clip,{passive:true});
    doc.defaultView.addEventListener('pagehide',()=>{
      observer.disconnect();
      doc.removeEventListener('scroll',clip);
    },{once:true});
  }
  // Layout previews use the same preference controls as the desktop. Keep
  // them separate from app launch targets and user files.
  function previewLayout(fields,element,dock){
    const scene=element('div',undefined,{className:dock?'layout-scene dock-scene':'layout-scene grid-scene'});
    scene.setAttribute('aria-hidden','true');
    const strip=element('div');
    const samples=[['launcher','应用','#4767ef'],['weather','天气','#ff9721'],['lyrics','音乐','#ee577c'],
      ['appearance','外观','#965eee'],['components','组件','#19a996'],['settings','设置','#6f82a0'],
      ['performance','动效','#289f64'],['displays','屏幕','#1688eb']];
    for(const [glyph,name,color] of samples){
      const mark=element('div');
      mark.style.setProperty('--tint',color);
      mark.innerHTML=symbol(glyph);
      if(!dock)mark.append(element('small',name));
      strip.append(mark);
    }
    scene.append(strip);
    const count=fields.querySelector('[data-setting=gridColumns]');
    const names=fields.querySelector('[data-setting=showLabels]');
    const size=fields.querySelector('[data-setting=dockIconSize]');
    const refresh=()=>{
      if(dock)strip.style.setProperty('--icon-size',size.value+'px');
      else{
        strip.classList.toggle('labels',names.checked);
        strip.style.setProperty('--column-count',count.value);
      }
      [...strip.children].forEach((node,i)=>node.hidden=i>=(dock?5:Number(count.value)));
    };
    for(const field of [count,names,size])field?.addEventListener('input',refresh);
    refresh();
    fields.prepend(scene);
  }
  function shortcuts(fields,element){
    const note=fields.querySelector('.settings-note');
    const shortcuts=element('dl',undefined,{className:'shortcut-list'});
    for(const [title,keys] of [
      ['搜索设置或应用',['Ctrl','F']],['在应用中心搜索',['Ctrl','K']],['选择应用',['←','↑','↓','→']],
      ['打开选中的应用',['Enter']],['上一个设置页面',['Alt','←']],['下一个设置页面',['Alt','→']],
      ['切换控件',['Tab']],['取消拖动或逐层返回',['Esc']]
    ]){
      const group=element('div'), combo=element('dd');
      group.append(element('dt',title),combo);
      for(const key of keys)combo.append(element('kbd',key));
      shortcuts.append(group);
    }
    note.before(shortcuts);
    note.textContent='用中文输入法选字时，回车只确认候选字。按 Esc 会依次退出拖动、菜单、文件夹和应用中心。';
  }
  function render({section,settings,fields,change,element}){
    body.dataset.section=section;
    rememberSection(section);
    fillRanges(document);
    const scroll=document.querySelector('.settings-scroll');
    if(previous!==section){
      scroll.scrollTop=0;
      if(!settings.reducedMotion&&!settings.manualPaused&&!body.classList.contains('motion-paused')&&!matchMedia('(prefers-reduced-motion: reduce)').matches){
        scroll.getAnimations().forEach(a=>a.cancel());
        scroll.animate([{opacity:.7,transform:'translateY(4px)'},{opacity:1,transform:'none'}],{duration:165,easing:'cubic-bezier(.2,.8,.3,1)'});
      }
    }
    previous=section;
    const title=$('settings-title');
    if(title)title.setAttribute('aria-live','polite');
    if(section==='welcome'){
      const wish=fields.querySelector('.welcome-wish');
      const image=element('img',undefined,{alt:'',src:'flight.svg',className:'flight'});
      wish.append(image);
      fields.querySelector('.settings-note').hidden=true;
      const list=element('section',undefined,{className:'welcome-actions'});
      const targets=['weather','lyrics','displays','launcher','companion'];
      fields.querySelectorAll('.setting-row').forEach((row,i)=>{
        const button=row.querySelector('button'),copy=row.querySelector('span');
        const marker=element('span',undefined,{className:'welcome-symbol'});
        marker.innerHTML=symbol(targets[i]);
        const label=copy.firstChild.textContent.replace('可选：','');
        const action=button.textContent;
        button.replaceChildren(marker,copy);
        button.setAttribute('aria-label',label+' · '+action);
        button.dataset.target=targets[i];
        button.insertAdjacentHTML('beforeend',path('M9 5l7 7-7 7'));
        if(i===4){
          copy.firstChild.textContent=label;
          if(!settings.companionAvailable){
            copy.querySelector('small').textContent='独立伴随屏应用未安装';
            button.disabled=true;
          }
        }
        list.append(button);
        row.remove();
      });
      wish.after(list);
      const note=fields.querySelector('p.settings-note:not([hidden])');
      if(note){
        note.textContent=(settings.hotkey?'按 '+settings.hotkey+' 搜索应用。':'从 Dock 打开应用中心。')+'再次点按前台应用的图标可最小化窗口。在托盘菜单退出 PrismGlass 可恢复普通桌面。';
      }
      fields.querySelector('.welcome-done').textContent='返回桌面';
    }
    if(section==='appearance'){
      const preview=fields.querySelector('.theme-preview');
      preview.replaceChildren();
      preview.setAttribute('role','group');preview.setAttribute('aria-label','主题');
      for(const [theme,name] of [['Sky','晴空'],['Astro','星空']]){
        const button=element('button',undefined,{type:'button'});
        button.dataset.theme=theme;
        button.setAttribute('aria-pressed',String(settings.theme===theme));
        button.innerHTML='<span class="scene-thumb" aria-hidden="true"><i></i><b></b><em></em></span><span>'+name+'<small>'+theme+'</small></span>'+symbol('check');
        button.onclick=()=>{
          for(const b of preview.children)b.setAttribute('aria-pressed',String(b===button));
          fields.querySelector('[data-setting=theme]').value=theme;
          change('theme',theme);
        };
        preview.append(button);
      }
      fields.querySelector('[data-setting=theme]').closest('label').hidden=true;
      const lights=fields.querySelector('[data-setting=trafficLights]').closest('label');
      fields.querySelector('[data-setting=textScale]').closest('label').after(lights);
    }
    if(section==='components'){
      const cards=fields.querySelector('.component-cards');
      for(const box of cards.querySelectorAll('[data-widget]')){
        const row=box.closest('label'),hide=row.nextElementSibling;
        if(!hide?.querySelector('[data-auto-hide-widget]'))continue;
        const group=element('div',undefined,{className:'widget-row'});
        row.before(group);
        hide.querySelector('span').textContent='遮挡时收起';
        group.append(row,hide);
      }
    }
    if(section==='launcher')previewLayout(fields,element,false);
    if(section==='dock'){
      // Put all Dock settings together before the grouped window controls.
      const row=name=>fields.querySelector('[data-setting='+name+']').closest('.setting-row');
      const first=row('windowAnimations');
      first.before(row('dockIconSize'),row('dockAutoHide'));
      first.after(fields.querySelector('.settings-note'),element('h2','台前调度',{className:'setting-section-title'}));
      row('stageManager').querySelector('span').firstChild.textContent='启用台前调度';
      previewLayout(fields,element,true);
    }
    if(section==='shortcuts')shortcuts(fields,element);
    if(section==='glass'){
      const frame=$('glass-editor');
      if(!frame.dataset.shell){frame.dataset.shell='on';frame.addEventListener('load',()=>updateEditor(frame));}
      updateEditor(frame);
    }
    if(section==='weather'){
      const current=$('weather-current');
      const glyph=element('span',undefined,{className:'weather-art'});
      glyph.setAttribute('aria-hidden','true');
      glyph.innerHTML='<i></i><b></b>';
      const scene=element('div',undefined,{className:'weather-place'});
      current.before(scene);scene.append(glyph,current);
      const detail=fields.querySelector('.settings-note:not(#weather-current)');
      const info=element('details',undefined,{className:'weather-data'});
      info.append(element('summary','天气来源与定位隐私'),detail);
      fields.append(info);
    }
    if(section==='startup'){
      $('login-startup').className='setting-switch';
      $('login-startup').setAttribute('role','switch');
      const note=fields.lastElementChild;
      const guide=element('section',undefined,{className:'exit-guide'});
      const icon=element('div');
      icon.innerHTML=symbol('tray');
      guide.append(icon,element('h2','退出并恢复桌面'));
      note.textContent='在 Windows 托盘菜单选择「退出 PrismGlass」，即可恢复普通桌面，并保留开机自启设置。伴随屏仍需单独连接。';
      guide.append(note);
      fields.append(guide);
    }
    if(section==='companion'){
      const lead=element('div',undefined,{className:'companion-illustration'});
      lead.innerHTML='<span></span><i></i>';
      fields.prepend(lead);
    }
    if(section==='displays'){
      fields.querySelectorAll('.monitor-card').forEach((card,i)=>{
        const icon=element('div',String(i+1),{className:'display-art'});
        icon.setAttribute('aria-hidden','true');
        const select=card.querySelector('select');
        const enabled=card.querySelector('.monitor-options input');
        const refresh=()=>{
          icon.dataset.dock=select.value;
          icon.classList.toggle('off',!enabled.checked);
        };
        select.addEventListener('change',refresh);
        enabled.addEventListener('input',refresh);
        refresh();
        card.prepend(icon);
      });
    }
    if(section==='updates'){
      const mark=element('img',undefined,{src:'brand.png',alt:'',className:'update-mark'});
      const identity=element('div',undefined,{className:'update-identity'});
      identity.append(mark,element('h2','PrismGlass'));
      fields.prepend(identity);
    }
  }
  return {mount,render};
})();

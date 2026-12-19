'use strict';

// Only the standalone desktop loads these additions to the shared workbench.
window.PrismDesktop = {
  dragToken: () => crypto.randomUUID(),
  geometry: () => {
    const dpr=devicePixelRatio, width=Math.round(innerWidth*dpr), height=Math.round(innerHeight*dpr);
    // The host clips the window. Cover every pixel even when maximized. Account for
    // the shader's two-DIP inset and a physical antialiasing margin.
    const radius = document.body?.classList.contains('maximized') ? 0 : 20*dpr;
    const bleed = Math.ceil(2*dpr+.8+radius*(1-Math.SQRT1_2));
    return {width,height,materialScale:dpr,cards:[{name:'Workspace', x:-bleed,y:-bleed,w:width+bleed*2,h:height+bleed*2,
      r:radius,fixedShape:true,rimStrength:.55,adaptiveInk:true}]};
  },
  configure(pages, search) {
    const close = document.getElementById('close-workspace');
    close.hidden = true;
    search.appearance.push(search.appearance[0],'窗口按钮 左侧 右侧');
    search.appearance[0]='主题、文字大小、红绿灯位置与布局';
    search.glass.push(search.glass[0],'蛇形桌面 Serpantinum');
    search.glass[0]='玻璃材质、蛇形玻璃、折射与透明强度';
    search.displays.push(search.displays[0],'左边 右边 底边');
    search.displays[0]='分屏组件、Dock 停靠位置与边距';
    search.weather.push('MSN');
    search.weather[0]='选择微软天气城市';

    window.chrome.webview.addEventListener('message', event => {
      const m = event.data;
      if (m.type === 'visibility' && !m.visible) {
        window.PrismWorkspace?.sendPatch();
        if (tools.open) tools.close();
      }
    });

    // Reuse the space previously reserved for the duplicate close button.
    const more = document.createElement('button'), tools = document.createElement('dialog');
    more.type = 'button';
    more.id = 'desktop-tools';
    more.textContent = '•••';
    more.title = '桌面工具';
    more.setAttribute('aria-label', more.title);
    more.setAttribute('aria-haspopup','dialog');
    close.before(more);
    window.PrismShell.mount(more);
    tools.id = 'desktop-tools-menu';
    tools.setAttribute('aria-label',more.title);
    tools.className = 'apps-dialog';
    document.body.append(tools);
    more.onclick = () => {
      if (tools.open) return tools.close();
      const commands = window.PrismWorkspace.state.settings?.commands;
      if (!commands) return;
      tools.replaceChildren();
      for (const [label, items] of [
        ['桌面', [['壁纸库',416],['天气',6],['管理组件',7],['台前调度',8],['导入 LRC',commands.lrc]]],
        ['截图', [['开始截图',4],['截图晾绳',5],['晾绳设置',commands.shelf]]],
        ['个人工具', [['随手记',515],['待办',516],['倒计时',517],['收藏链接',518],['生态瓶',511]]],
        ['本机', [['物理背光',commands.brightness],['显示设置',commands.display],['HDR 设置',commands.hdr],['本机集成',417]]],
      ]) {
        const title = document.createElement('h2');
        title.className = 'setting-section-title';
        title.textContent = label;
        const group = document.createElement('div');
        for (const [name,id] of items) {
          const button = document.createElement('button');
          button.type = 'button';
          button.textContent = name;
          button.onclick = () => {
            tools.close();
            window.chrome.webview.postMessage(JSON.stringify({action:'desktop-command',id}));
          };
          group.append(button);
        }
        tools.append(title,group);
      }
      tools.showModal();
    };
    tools.onkeydown = e => e.stopPropagation();
    tools.onclick = event => {
      if (event.target !== tools) return;
      const rect = tools.getBoundingClientRect();
      if (event.clientX<rect.left || event.clientX>rect.right || event.clientY<rect.top || event.clientY>rect.bottom) tools.close();
    };
    tools.addEventListener('close', () => window.chrome.webview.postMessage('{"action":"interaction","active":false}'));
    more.addEventListener('click', () => {
      if (tools.open) window.chrome.webview.postMessage('{"action":"interaction","active":true}');
    });
    window.addEventListener('pagehide', () => window.PrismWorkspace?.sendPatch());
    document.getElementById('settings-nav').addEventListener('click', () => {
      document.querySelector('.settings-scroll').scrollTop = 0;
    });
  },
  extend({section,settings,fields,choice,note,change,element}) {
    switch (section) {
      case 'welcome': {
        const descriptions = fields.querySelectorAll('.setting-row small');
        ['选择桌面预报所在的城市','调整歌词样式、同步和在线匹配','分屏设置 Dock 和桌面组件','整理分类，固定常用应用'].forEach((text,i)=>{
          if(descriptions[i])descriptions[i].textContent=text;
        });
        break;
      }
      case 'appearance':
        choice('trafficLights','窗口红绿灯位置','关闭按钮靠近外侧',[['left','左侧'],['right','右侧']]);
        break;
      case 'glass': {
        // Import into the ordinary editable preset collection on first use.
        // Deleting this preset or resetting the page never rewrites A–J.
        const bar = fields.querySelector('.glass-runtime-controls');
        let button = document.getElementById('desktop-serpantinum');
        if (!button) {
          button = element('button', '蛇形玻璃', {type:'button',id:'desktop-serpantinum'});
          bar.firstElementChild.after(button);
        }
        const presets = settings.glassPresets || [];
        const existing = presets.find(p => p.model === 'serpantinum');
        const active = presets.some(p => p.id === settings.glassStyle && p.model === 'serpantinum');
        button.setAttribute('aria-pressed',String(active));
        button.disabled = !existing && presets.length >= 64;
        button.title = button.disabled ? '自定义预设已满，先移除一项可再添加' :
          existing ? '使用已保存的蛇形桌面玻璃' : '添加并使用 Serpantinum 风格的玻璃，可在我的预设中调整';
        button.onclick = () => {
          const live = window.PrismWorkspace.state.settings.glassPresets || [];
          let preset = live.find(p => p.model === 'serpantinum');
          if (!preset) {
            if (live.length >= 64) return;
            let name = '蛇形玻璃';
            for (let n = 2; live.some(p => p.name === name); n++) name = '蛇形玻璃 ' + n;
            preset = {
              id:'user-' + crypto.randomUUID().replaceAll('-',''), name, baseStyle:'E', model:'serpantinum',
              parameters:{
                bevel:26,refraction:1.15,ior:1.5,dispersion:.11,edge:1,power:2.6,
                blur:2.7,diffusion:.88,saturation:1.25,grain:.004,
                tintR:.73,tintG:.78,tintB:.85,tintOpacity:.10,
                reflection:.30,highlight:.36,shadow:.12,adaptive:1,density:1,tintMin:0,tintMax:.32
              }
            };
            change('glassPresets',[...live,preset]);
          }
          change('glassStyle',preset.id);
          window.PrismWorkspace.sendPatch();
        };
        break;
      }
      case 'weather':
        fields.querySelector('.settings-note').textContent =
          '优先搜索本机的 GeoNames 城市目录。未找到城市或搜索其他同名地点时，才会将城市名发送给 Open-Meteo。国内城市优先使用微软 MSN 天气，其他地区使用 Open-Meteo。不会读取设备定位。';
        break;
      case 'displays':
        fields.querySelectorAll('.monitor-card').forEach((card,index) => {
          const monitor = settings.monitors[index];
          const select = element('select');
          select.setAttribute('aria-label', 'Dock 停靠位置');
          for (const [side,label] of [['bottom','底部'],['left','左侧'],['right','右侧']]) {
            select.append(element('option','Dock · '+label,{value:side}));
          }
          select.value = monitor.edge;
          select.onchange = () => change('monitors',settings.monitors.map(item =>
            item.id === monitor.id ? {...item,edge:select.value} : item));
          card.querySelector('h3').prepend(select);
          const offset=card.querySelector('input[type=range]');
          if (offset) {
            const update = () => {
              const label=select.value==='bottom'?'Dock 距离底边':'Dock 距离侧边';
              offset.parentElement.firstChild.textContent=label+' · '+offset.value+' px';
              offset.setAttribute('aria-label',label);
            };
            select.addEventListener('change',update);
            offset.addEventListener('input',update);
            update();
          }
        });
        break;
      case 'companion':
        if (!settings.companionAvailable) {
          fields.querySelector('button').disabled = true;
          note('伴随屏由独立应用提供。此预览仅包含美化桌面。');
        }
        break;
      case 'updates':
        fields.querySelector('#updates-latest').closest('.setting-row').querySelector('small').textContent =
          '来自独立桌面更新通道';
        document.getElementById('updates-open').hidden = true;
        break;
    }
    window.PrismShell.render({section,settings,fields,change,element});
  }
};

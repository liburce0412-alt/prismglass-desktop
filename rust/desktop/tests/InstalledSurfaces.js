// Read geometry from the unmodified installed pages. Send actual commands via
// the reference host. Do not add CSS, replace data bindings or fake DOM sizes.
(() => {
    const get = query => document.querySelector(query);
    const modes = {performance: 'system', garden: 'life', expanded: 'open',
        lyrics:'music',style:'music',motion:'music',trail:'manage',rightcards:'manage',leftcards:'manage'};
    const target = name => modes[name] || name;
    const life = id => {
        get('[data-life-tab="'+id.split('-')[1]+'"]').click();
        return true;
    };
    const change = id => {
        const mode = target(id.split('-')[1]);
        if (mode === 'pill') get('#collapse').click();
        if (mode === 'open') {
            get('#handle').dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowDown',bubbles:true,cancelable:true}));
        }
        return true;
    };
    const detail = id => {
        if (id==='right-files') {get('#browse').click();return true;}
        const destination={
            'left-lyrics':'#lyrics-toggle', 'left-style':'#lyrics-replay',
            'left-motion':'#lyrics-style-reset','life-gardentools':'[data-life-page=garden]',
            'right-trail':'#cursor-trail-toggle','right-rightcards':'#manage-list',
            'right-leftcards':'#manage-list .manage-row:last-child'
        };
        const el=get(destination[id]);
        if (!el) return false;
        for (let box=el.parentElement;box;box=box.parentElement){
            if (box.scrollHeight<=box.clientHeight+1||!['auto','scroll'].includes(getComputedStyle(box).overflowY))continue;
            const rect=box.getBoundingClientRect();
            const delta=(el.getBoundingClientRect().top-rect.top)*box.offsetHeight/rect.height;
            const header=box.querySelector(':scope > .eyebrow');
            const inset=header&&getComputedStyle(header).position==='sticky'?parseFloat(getComputedStyle(box).scrollPaddingBlockStart)||0:0;
            box.scrollTop=id==='life-gardentools'?box.scrollHeight:box.scrollTop+delta-12-inset;
            return box.scrollTop>0;
        }
        return false;
    };
    const ready = id => {
        const [type,name] = id.split('-'), mode = target(name);
        const canvas = get('canvas#popup-glass,canvas#glass');
        if (!canvas || canvas.getContext('webgl')?.isContextLost() || document.fonts.status !== 'loaded' ||
            Math.abs(window.devicePixelRatio-1)>.001) return false;
        if (type === 'top') {
            return document.body.dataset.ready === 'true' && window.islandState?.mode === mode &&
                Math.abs(window.islandState.velocityWidth) < .1 && Math.abs(window.islandState.velocityHeight) < .1;
        }
        if (document.body.dataset.glassReady !== 'true') return false;
        if (id==='left-garden' && !get('.lunar-sphere[data-ready=true]')) return false;
        if (type === 'life') return !get('[data-life-page="'+(name==='gardentools'?'garden':name)+'"]').hidden;
        if (type === 'left') return get('#dock').dataset.mode === mode && get('#detail').getBoundingClientRect().width > 350;
        return get('#panel').getAttribute('aria-hidden') === 'false' && !get('#'+mode+'-page').hidden;
    };
    const measure = (id,x,y) => {
        const [type,name] = id.split('-'), mode = target(name);
        const rounded = n => Math.round(n*100)/100;
        const box = el => {
            if (!el) return null;
            const r = el.getBoundingClientRect();
            return [rounded(r.left+x),rounded(r.top+y),rounded(r.width),rounded(r.height)];
        };
        const trigger = type==='left'
            ? (mode==='network'?'#wifi-trigger':mode==='battery'?'#battery-trigger':'[data-widget="'+mode+'"]')
            : type==='right' ? (mode==='manage'?'#manage-trigger':'#triggers [data-mode="'+mode+'"]') : '#handle';
        const root = get(type==='life'||type==='left'?'#detail':type==='right'?'#panel':'#island');
        const controls = [...root.querySelectorAll('button,input,textarea,select,summary,strong,small,h1,h2,h3,label,p,span,svg,progress')]
            .filter(el=>el.getClientRects().length && el.checkVisibility({opacityProperty:true,visibilityProperty:true}))
            .map(el=>{
                const css=getComputedStyle(el);
                const selector=el.id || el.dataset.action || el.classList[0] || el.localName;
                return {selector,tag:el.localName,geometry:box(el),font:css.fontSize,weight:css.fontWeight,
                    label:el.localName==='input'||el.localName==='textarea'?el.placeholder:el.textContent.trim().slice(0,58)};
            });
        return {id,panel:box(root),trigger:box(get(trigger)),controls,
            rail:type==='left'?box(get('#rail')):null,
            close:box(get(type==='left'||type==='life'?'#close-panel':type==='right'?'#close':'#collapse')),
            dpr:devicePixelRatio,viewport:[innerWidth,innerHeight]};
    };
    window.surfaceProbe={ready,change,measure,life,detail};
    return true;
})();

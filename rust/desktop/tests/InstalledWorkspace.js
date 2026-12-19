// Loaded through ExecuteScriptAsync after the native fixture messages have been delivered.
// No changes to document styles, rendering code, animations or setting values.
(() => {
    const find = selector => document.querySelector(selector);
    const editor = () => find('#glass-editor')?.contentDocument;
    const active = () => PrismWorkspace.state.page === 'apps' ? 'apps' : PrismWorkspace.state.section;
    const forms = 'button, input, select, textarea, summary, [data-app-id], [role=button], a[href]';
    let regions, pending, expanded;

    function open(page) {
        if (page === 'apps') find('#show-apps').click();
        else {
            if (PrismWorkspace.state.page !== 'settings') find('#show-settings').click();
            find('#settings-nav [data-page="' + page + '"]').click();
        }
        return active() === page;
    }

    function ready(page) {
        const canvas = find('#glass'), gl = canvas.getContext('webgl');
        const ratio=window.PrismDesktop?.geometry ? devicePixelRatio : 1;
        if (active() !== page || !gl || gl.isContextLost() || canvas.width !== Math.round(innerWidth*ratio) ||
            canvas.height !== Math.round(innerHeight*ratio) || Math.abs(devicePixelRatio - ratio) > .001 ||
            document.fonts.status !== 'loaded') return false;
        if (page === 'apps') return !find('#apps-page').hidden && !!find('#apps-page .apps-grid') &&
            [...document.querySelectorAll('#apps-page img')].every(img => img.complete);
        if (find('#settings-page').hidden || find('#settings-fields').dataset.section !== page ||
            find('#settings-nav [aria-current=page]')?.dataset.page !== page) return false;
        if (page !== 'glass') return true;
        const doc = editor();
        return doc?.body?.dataset.renderer === 'ready' && doc.fonts.status === 'loaded';
    }

    function reset() {
        expanded = false;
        return schedule();
    }

    function schedule() {
        // Walk the actual scrollable regions in the page, including the same-origin glass editor.
        regions = active() === 'apps'
            ? [['.apps-grid',find('.apps-grid')],['.apps-tabs',find('.apps-tabs'),'x']]
            : [['.settings-scroll',find('.settings-scroll')]];
        const doc = editor();
        if (doc) regions.push(['#glass-editor',doc.scrollingElement],['#material-fields',doc.getElementById('material-fields')]);
        regions = regions.filter(([,el]) => el?.clientHeight).map(([key,el,axis]) => ({key,el,axis:axis || 'y'}));
        pending = [];
        for (const {key,el,axis} of regions) {
            el.scrollTo({top:0,left:0,behavior:'instant'});
            const size = axis === 'x' ? el.clientWidth : el.clientHeight;
            const max = (axis === 'x' ? el.scrollWidth : el.scrollHeight) - size;
            const step = Math.max(1,size - Math.min(64,Math.round(size / 4)));
            for (let position = 0; position < max; ) {
                position = Math.min(max,position+step);
                pending.push({key,el,axis,position});
            }
        }
        return true;
    }

    function next() {
        // Review the initial layout first, then expose and traverse every
        // disclosure, including colour, optics and extra glass presets.
        if (!pending.length && !expanded) {
            const groups = [document,editor()].filter(Boolean)
                .flatMap(d => [...d.querySelectorAll('details:not([open]) > summary')])
                .filter(el => el.getClientRects().length);
            if (groups.length) {
                for (const summary of groups) summary.click();
                expanded = true;
                return schedule();
            }
        }
        if (!pending.length) return false;
        const {key,el,axis,position} = pending.shift();
        if (key === '#material-fields') el.scrollIntoView({block:'center',behavior:'instant'});
        el.scrollTo({[axis === 'x' ? 'left' : 'top']:position, behavior:'instant'});
        const actual = axis === 'x' ? el.scrollLeft : el.scrollTop;
        if (Math.abs(actual-position)>1) throw new Error('Could not scroll ' + key);
        return true;
    }

    const rounded = n => Math.round(n*100)/100;
    function bounds(el) {
        const doc = el.ownerDocument;
        const frame = doc.defaultView.frameElement;
        const r = el === doc.scrollingElement
            ? {left:0,top:0,width:el.clientWidth,height:el.clientHeight} : el.getBoundingClientRect();
        const x = frame ? frame.getBoundingClientRect().left+frame.clientLeft : 0;
        const y = frame ? frame.getBoundingClientRect().top+frame.clientTop : 0;
        return {left:rounded(r.left+x),top:rounded(r.top+y),width:rounded(r.width),height:rounded(r.height),
            x:Math.round(r.left+x+r.width/2),y:Math.round(r.top+y+r.height/2)};
    }

    function controls(doc) {
        const frame = doc.defaultView.frameElement;
        return [...doc.querySelectorAll(forms)].filter(el => el.getClientRects().length).map(el => {
            const box = bounds(el);
            const hit = document.elementFromPoint(box.x,box.y);
            const target = frame && hit === frame
                ? doc.elementFromPoint(box.x-frame.getBoundingClientRect().left-frame.clientLeft,
                    box.y-frame.getBoundingClientRect().top-frame.clientTop) : hit;
            // Never export input values, hrefs, app paths or host messages.
            const key = el.dataset.page || el.id || el.dataset.setting || el.dataset.action ||
                el.dataset.lyricField || el.dataset.param || el.dataset.selectPreset || '';
            const label = (el.getAttribute('aria-label') || el.innerText || '').trim().replace(/\s+/g,' ').slice(0,60);
            const viaLabel = !!target && !!el.labels && [...el.labels].some(node => node.contains(target));
            return {key,label,tag:el.localName,frame:frame?.id || '',menu:el.matches('#settings-nav [data-page]'),
                ...box,visible:!!target && el.contains(target),viaLabel,
                disabled:!!el.disabled};
        });
    }

    function measure() {
        const page = active(), doc = editor(), nav = find('#settings-nav');
        const buttons = controls(document);
        if (doc) buttons.push(...controls(doc));
        return {page, expanded, title:page === 'apps' ? find('#show-apps').innerText : find('#settings-title').innerText,
            width:innerWidth, height:innerHeight, dpr:devicePixelRatio,
            navTop:nav.scrollTop, nav:buttons.filter(b => b.menu),
            editor:doc?.body?.dataset.renderer,
            icons:page === 'apps' ? document.querySelectorAll('[data-app-id] img').length : undefined,
            scroll:regions.map(({key,el,axis}) => ({key,axis,...bounds(el),scrollTop:el.scrollTop,scrollLeft:el.scrollLeft,
                clientHeight:el.clientHeight,scrollHeight:el.scrollHeight,clientWidth:el.clientWidth,scrollWidth:el.scrollWidth})),
            controls:buttons};
    }
    window.workspaceProbe = {open,ready,reset,next,measure};
    return true;
})()

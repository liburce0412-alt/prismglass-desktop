// The rail, wallpaper, glass, hit mask, edge hiding and opening spring live in
// Rust. Keep the original inner page's controls, IME, artwork and scrolling.
(() => {
    const right = !!document.querySelector('#shelf');
    const panel = document.querySelector(right ? '#panel' : '#detail');
    const post = text => chrome.webview.postMessage(text);
    window.PrismGlassRenderer = (_canvas, _post, receive) => {
        receive(() => {});
        document.body.dataset.glassReady = 'true';
        _post('painted');
    };
    const source = chrome.webview;
    // Use the same outlines as the rail. The existing page owns the labels,
    // empty flags and live announcements, including late weather updates.
    function outline(parent, d) {
        const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
        svg.setAttribute('viewBox', '0 0 24 24');
        svg.setAttribute('class', 'empty-symbol');
        svg.setAttribute('aria-hidden', 'true');
        const path = document.createElementNS(svg.namespaceURI, 'path');
        path.setAttribute('d', d);
        svg.append(path);
        parent.prepend(svg);
    }
    if (right) {
        outline(document.querySelector('#tasks-empty'),
            'M10 6h10M10 12h10M10 18h7M3 6l1.5 1.5L7 4.5M3 12h3M3 18h3');
        outline(document.querySelector('#links-empty'),
            'M10 14l4-4M8.5 9.5 5 13a4.25 4.25 0 0 0 6 6l3.5-3.5M15.5 14.5 19 11a4.25 4.25 0 0 0-6-6L9.5 8.5');
    } else {
        outline(document.querySelector('.weather-header'),
            'M19 10c0 5-7 11-7 11S5 15 5 10a7 7 0 1 1 14 0ZM14.4 10a2.4 2.4 0 1 1-4.8 0 2.4 2.4 0 1 1 4.8 0Z');
    }
    let active, height, revision = 0;
    function commit(mode) {
        const token = ++revision;
        active = mode;
        height = null;
        if (!mode) return;
        requestAnimationFrame(() => requestAnimationFrame(() => {
            if (token !== revision) return;
            height = panel.offsetHeight;
            post('content:'+JSON.stringify({mode, width:panel.offsetWidth, height}));
        }));
    }
    source.addEventListener('message', e => {
        const m = e.data;
        if (m.type === 'quota' && m.snapshot?.shortTerm && !m.snapshot.shortTerm.windowDurationMins) {
            setTimeout(() => {
                const label=document.querySelector('#quota-short-label');
                if (label) label.textContent='短期额度';
            });
        }
        if (right && m.type === 'expanded' && m.value) commit(m.mode);
        if (m.type === 'surface-hide') {
            commit(null);
            document.activeElement?.blur();
        }
    });
    panel.addEventListener('pointerdown', () => post('pin-content'),true);
    if (!right) {
        // Keep the original title outside the scrolling content. It shares the
        // close button's row without a second, opaque sticky header.
        const page = document.querySelector('#widget-page');
        const title = page.querySelector('.eyebrow');
        title.setAttribute('role', 'heading');
        title.setAttribute('aria-level', '1');
        panel.querySelector('.panel-top').prepend(title);
        // The original page emits this after both keyboard and pointer selection.
        window.addEventListener('prism-panel-change', ({detail:{mode}}) => {
            title.hidden = page.hidden;
            if (mode !== active) page.scrollTop = 0;
            commit(mode === 'closed' ? null : mode);
        });
        new ResizeObserver(() => {
            if (!active || height === null || height === panel.offsetHeight) return;
            height = panel.offsetHeight;
            post('resize:'+JSON.stringify({mode:active, height}));
        }).observe(panel);
    }
})();

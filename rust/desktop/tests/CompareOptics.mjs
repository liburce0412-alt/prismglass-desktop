import assert from 'node:assert/strict';
import {execFileSync, spawn} from 'node:child_process';
import {mkdtemp, readFile, realpath, rm, writeFile} from 'node:fs/promises';
import {createServer} from 'node:http';
import {basename, dirname, join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {setTimeout as delay} from 'node:timers/promises';

const root = fileURLToPath(new URL('../../../', import.meta.url));
const dockReview = process.env.PRISMGLASS_DOCK_REVIEW;
const output = await realpath(dockReview || process.env.PRISMGLASS_OPTICAL_REVIEW || join(root, 'artifacts', 'prismglass-rust-desktop', 'optical'));
const fixture = JSON.parse(await readFile(join(output, 'fixture.json'), 'utf8'));
const legacy = process.env.PRISMGLASS_OPTICAL_LEGACY_ROOT || join(root, 'src', 'LiquidDesktop');
const browserPath = process.argv[2] || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const styles = ['A','B','C','D','E','F','G','H','I','J','custom'];
const pinned = name => execFileSync('git',['show','a299711:src/LiquidDesktop/'+name],{cwd:root});
let dockContract;
if (dockReview) {
  const host = pinned('LiquidDesktop.cs').toString('utf8');
  const inset = host.match(/int insetY=name=="Dock"\?(\d+):0;/);
  const radius = host.match(/r=Math\.Min\(name=="Dock"\?(\d+):\d+,\(rect\.Height-insetY\)\/2\)/);
  assert.ok(inset && radius, 'Pinned desktop Dock layout contract unavailable');
  dockContract = {inset:Number(inset[1]),radius:Number(radius[1])};
}

const review = String.raw`
const input = __FIXTURE__;
const dockContract = __DOCK_CONTRACT__;
const lens = document.getElementById('lens');
let receiver, time = 0, messageSequence = 0;
const messages = [];
let frames = new Map();
let random = 139771;
Math.random = () => ((random = (Math.imul(random, 1664525) + 1013904223) >>> 0) / 4294967296);
Object.defineProperty(performance, 'now', {value:() => time});
window.requestAnimationFrame = callback => { frames.set(++messageSequence, callback); return messageSequence; };
window.cancelAnimationFrame = key => { frames.delete(key); };

function tick() {
  const requested = frames;
  frames = new Map();
  time += input.timestepMs;
  requested.forEach(callback => callback(time));
}

PrismGlassRenderer(lens, message => {
  if (!message.includes('-shape:') && !message.startsWith('widget-shapes')) messages.push(message);
}, callback => { receiver = callback; });
const backdrop = new Image();
backdrop.src = '/wallpaper.png';
backdrop.decode().then(() => { window.wallpaperReady = true; });

function layout(style, theme, spec) {
  window.dispatchEvent(new CustomEvent('prism-preferences', {
    detail:{glassStyle:style === 'custom' ? input.preset[0].id : style, glassPresets:input.preset, glassOpacity:100}
  }));
  let card;
  if (spec) {
    let [x,y,w,h] = spec.skin;
    const side = spec.name.startsWith('left');
    if (side) w -= dockContract.inset;
    else { y += dockContract.inset; h -= dockContract.inset; }
    card = {name:'Dock',x,y,w,h,r:Math.min(dockContract.radius,Math.floor((side?w:h)/2)),insetY:dockContract.inset};
  } else {
    const [x,y,w,h] = input.plate;
    card = {name:'Dock',x,y,w,h,r:input.radius,continuous:true};
  }
  receiver({type:'layout',width:input.width,height:input.height,theme,cards:[card],paused:false});
  receiver({type:'pointer',x:-40,y:-40,down:false});
  for(let i=0;i<85;i++) tick();
  receiver({type:'geometry',cards:[card]});
}

function move(index) {
  const [x,y,down] = input.steps[index];
  receiver({type:'pointer',x,y,down});
  tick();
}

function capture(rect, alpha) {
  const [x,y,w,h] = rect || input.crop;
  const canvas = document.createElement('canvas');
  canvas.width = w;
  canvas.height = h;
  const image = canvas.getContext('2d');
  if (!alpha) image.drawImage(backdrop,x,y,w,h,0,0,w,h);
  image.drawImage(lens,x,y,w,h,0,0,w,h);
  return canvas.toDataURL('image/png').split(',')[1];
}

function description() {
  receiver({type:'stats'});
  const gl = lens.getContext('webgl');
  const debug = gl?.getExtension('WEBGL_debug_renderer_info');
  const renderer = debug ? gl.getParameter(debug.UNMASKED_RENDERER_WEBGL) : gl?.getParameter(gl.RENDERER);
  const stats = messages.filter(message => message.startsWith('stats:')).at(-1)?.slice(6);
  const result = stats ? JSON.parse(stats) : null;
  if (result) delete result.cpuTimings;
  return {renderer, fixtureClock:'deterministic virtual time for pointer replay', stats:result,
    errors:messages.filter(message => message.startsWith('error:'))};
}
`.replace('__FIXTURE__', JSON.stringify(fixture)).replace('__DOCK_CONTRACT__',JSON.stringify(dockContract || null));
const html = '<!doctype html><meta charset="utf-8"><canvas id="lens"></canvas>' +
  '<script src="/glass-materials.js"></script><script src="/glass-renderer.js"></script><script src="/review.js"></script>';
const rendererSource = name => dockReview
  ? pinned(name)
  : readFile(join(legacy,name));
const assets = new Map([
  ['/', ['text/html', html]],
  ['/review.js', ['text/javascript', review]],
  ['/glass-materials.js', ['text/javascript', await rendererSource('glass-materials.js')]],
  ['/glass-renderer.js', ['text/javascript', await rendererSource('glass-renderer.js')]],
  ['/wallpaper.png', ['image/png', await readFile(join(output, 'wallpaper.png'))]],
]);
const server = createServer((request, response) => {
  const asset = assets.get(new URL(request.url, 'http://127.0.0.1').pathname);
  if (!asset) { response.writeHead(404).end(); return; }
  response.writeHead(200, {'Content-Type':asset[0], 'Cache-Control':'no-store'}).end(asset[1]);
});
await new Promise((resolve, reject) => server.listen(0, '127.0.0.1', resolve).once('error', reject));

const profile = await mkdtemp(join(output, 'optical-chromium-'));
const browser = spawn(browserPath, [
  '--headless=new','--remote-debugging-port=0','--no-first-run','--no-default-browser-check',
  '--no-proxy-server','--disable-background-networking','--disable-sync','--disable-extensions',
  '--enable-webgl','--enable-unsafe-swiftshader','--user-data-dir=' + profile,'about:blank'
], {windowsHide:true,stdio:['ignore','ignore','pipe']});
const exited = new Promise(resolve => {
  browser.once('exit', resolve);
  browser.once('error', resolve);
});
let browserErrors = '';
let socket;
let sequence = 0;
const commands = new Map();
browser.stderr.on('data', chunk => { browserErrors = (browserErrors + chunk.toString()).slice(-2500); });

async function until(read, label, timeout = 10000) {
  const end = Date.now() + timeout;
  while (Date.now() < end) {
    const value = await read();
    if (value) return value;
    await delay(80);
  }
  throw new Error(label);
}

function cdp(method, params = {}) {
  return new Promise((resolve, reject) => {
    const id = ++sequence;
    const timeout = setTimeout(() => {
      commands.delete(id);
      reject(new Error(method + ' timed out'));
    }, 18000);
    commands.set(id, ({error, result}) => {
      clearTimeout(timeout);
      if (error) reject(new Error(error.message)); else resolve(result);
    });
    socket.send(JSON.stringify({method, params, id}));
  });
}

async function evalJs(expression) {
  const reply = await cdp('Runtime.evaluate', {expression, returnByValue:true, awaitPromise:true});
  if (reply.exceptionDetails) throw new Error(reply.exceptionDetails.exception?.description || 'Legacy browser evaluation threw');
  return reply.result.value;
}

async function save(name, rect=null, alpha=false) {
  const pixels = await evalJs('capture(' + JSON.stringify(rect) + ',' + JSON.stringify(alpha) + ')');
  assert.ok(pixels?.length > 100, name + ' did not return a PNG');
  await writeFile(join(output, name + '.png'), Buffer.from(pixels, 'base64'));
}

try {
  const port = await until(async () => {
    try { return (await readFile(join(profile, 'DevToolsActivePort'), 'utf8')).split(/\r?\n/)[0]; }
    catch (error) { if (error.code !== 'ENOENT') throw error; return null; }
  }, 'Isolated WebGL browser did not start', 20000);
  const pages = await (await fetch('http://127.0.0.1:' + port + '/json/list')).json();
  socket = new WebSocket(pages.find(page => page.type === 'page').webSocketDebuggerUrl);
  await new Promise((resolve, reject) => { socket.onopen = resolve; socket.onerror = reject; });
  socket.onmessage = ({data}) => {
    const response = JSON.parse(data);
    const finish = commands.get(response.id);
    commands.delete(response.id);
    finish?.(response);
  };
  await cdp('Page.enable');
  await cdp('Runtime.enable');
  await cdp('Page.navigate', {url:'http://127.0.0.1:' + server.address().port});
  await until(() => evalJs("window.wallpaperReady === true && messages.some(message => message.startsWith('wallpaper-loaded:'))"), 'Original WebGL wallpaper or shader did not load');
  if (dockReview) {
    for (const theme of ['Sky','Astro']) for (const spec of fixture.cases) {
      await evalJs('layout("I",'+JSON.stringify(theme)+','+JSON.stringify(spec)+')');
      const name='legacy-'+theme.toLowerCase()+'-'+spec.name;
      await save(name, spec.crop);
      await save(name+'-layer', spec.crop, true);
    }
  } else for (const theme of ['Sky','Astro']) {
    for (const style of styles) {
      await evalJs('layout(' + JSON.stringify(style) + ',' + JSON.stringify(theme) + ')');
      await save('legacy-' + theme.toLowerCase() + '-' + style);
      if (theme === 'Sky' && style === 'I') {
        await save('legacy-sky-I-repeat');
        await evalJs('layout("I","Sky")');
        await save('legacy-sky-I-repaint');
      }
      if (theme !== 'Sky' || !['G','I','J','custom'].includes(style)) continue;
      await save('legacy-motion-' + style + '-00');
      for (let step=1;step<fixture.steps.length;step++) {
        await evalJs('move(' + step + ')');
        if (fixture.samples.includes(step)) await save('legacy-motion-' + style + '-' + String(step).padStart(2,'0'));
      }
    }
  }
  const renderer = await evalJs('description()');
  assert.equal(renderer.stats?.ready,true);
  assert.ok(renderer.renderer);
  assert.deepEqual(renderer.errors,[]);
  await writeFile(join(output,'legacy-renderer.json'), JSON.stringify(renderer,null,2) + '\n');
  console.log(renderer.renderer);
} catch (error) {
  console.error(error, browserErrors);
  process.exitCode = 1;
} finally {
  if (socket?.readyState === WebSocket.OPEN) {
    socket.send(JSON.stringify({id:++sequence,method:'Browser.close'}));
  }
  await Promise.race([exited, delay(1500)]);
  if (browser.exitCode === null) browser.kill();
  await Promise.race([exited, delay(2000)]);
  socket?.close();
  server.closeAllConnections();
  await new Promise(resolve => server.close(resolve));
  if (dirname(profile) === output && basename(profile).startsWith('optical-chromium-') && await realpath(profile) === profile) {
    await rm(profile, {recursive:true,force:true,maxRetries:12,retryDelay:160});
  }
}

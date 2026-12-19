import {execFile} from 'node:child_process';
import {mkdtemp, mkdir, readFile, rm, writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {dirname, join} from 'node:path';
import {fileURLToPath, pathToFileURL} from 'node:url';
import {promisify} from 'node:util';

const repo = fileURLToPath(new URL('../../../', import.meta.url));
const browser = process.argv[2] || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const html = await readFile(join(repo,'src/LiquidDesktop/sidedock.html'),'utf8');
const css = await readFile(join(repo,'src/LiquidDesktop/lifestyle.css'),'utf8');
const jar = html.match(/<div class="terrarium"[^>]*>(.*?)<\/div>/s)?.[1];
if (!jar) throw Error('The garden vessel markup is missing');
const destination = join(repo,'rust/desktop/assets/garden-atlas.png');
const temp = await mkdtemp(join(tmpdir(),'PrismGlassGarden-'));
try {
    const cells = [];
    for (const theme of ['Sky','Astro']) {
        for (const plant of ['fern','succulent','bamboo','orchid','maple','cedar']) {
            for (const stage of [0,1,2,3]) {
                for (const decor of ['stones','moss','sand']) {
                    cells.push('<section data-theme="'+theme+'" class="garden-card"><div class="terrarium" data-plant="'+plant+'" data-decor="'+decor+'" data-stage="'+stage+'" style="--growth:'+ [22,44,65,87][stage] +'px">'+jar+'</div></section>');
                }
            }
        }
    }
    const ownCss = 'html,body{margin:0!important;padding:0!important;background:transparent!important}body{display:grid;grid-template-columns:repeat(12,184px)}.garden-card{display:grid;place-items:center;width:184px;height:218px;overflow:hidden;margin:0!important;padding:0!important;background:transparent!important;border:0!important;box-shadow:none!important}.garden-card .terrarium{box-sizing:border-box;width:160px;height:180px;margin:0}*,*::before,*::after{animation:none!important;transition:none!important}';
    const page = join(temp,'garden.html');
    await writeFile(page,'<!doctype html><meta charset="utf-8"><style>'+css.replaceAll('body[data-theme=Astro]','[data-theme=Astro]')+ownCss+'</style><body>'+cells.join('')+'</body>');
    await mkdir(dirname(destination),{recursive:true});
    const atlas=destination;
    await promisify(execFile)(browser,['--headless=new','--disable-extensions','--disable-background-networking','--no-first-run','--hide-scrollbars','--force-device-scale-factor=1','--default-background-color=00000000','--user-data-dir='+join(temp,'profile'),'--window-size=2208,2616','--screenshot='+atlas,pathToFileURL(page).href],{windowsHide:true,timeout:40000,maxBuffer:2_000_000});
    const out=await readFile(atlas);
    if(out.readUInt32BE(16)!==2208 || out.readUInt32BE(20)!==2616) throw Error('Unexpected garden atlas size');
    console.log('Rendered 144 garden states from the shipped plant artwork.');
} finally {
    await rm(temp,{recursive:true,force:true,maxRetries:4,retryDelay:250});
}

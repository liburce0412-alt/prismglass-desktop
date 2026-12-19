// Compare every installed and candidate viewport without rescaling. Keep full
// image errors even when changes (e.g. the second Close button) are intentional.
import fs from 'node:fs';
import path from 'node:path';
import {execFileSync} from 'node:child_process';
import assert from 'node:assert/strict';

const [, , before, after, output, mode] = process.argv;
assert(!mode || mode==='--physical-reflow');
const physical=mode==='--physical-reflow';
const read = folder => JSON.parse(fs.readFileSync(path.join(folder,'measurements.json'),'utf8'));
const original = read(before), current = read(after);
const native=physical&&JSON.parse(fs.readFileSync(path.join(after,'native.json'),'utf8'));
if(physical){
  assert(native.physical && native.matchedPhysicalSize);
  assert.deepEqual(native.frame.slice(2),[1000,720]);
  assert.deepEqual([native.internal,native.dpi,...native.screen],
    [original.monitor.name,original.monitor.dpi,original.monitor.width,original.monitor.height]);
  assert.deepEqual(JSON.parse(fs.readFileSync(path.join(after,'errors.json'),'utf8')),[]);
}
const pixels = (folder,file) => {
  if(!/^[a-z0-9-]+\.png$/.test(file))throw Error('Invalid viewport name');
  const data=execFileSync('ffmpeg',['-v','error','-i',path.resolve(folder,file),'-frames:v','1','-pix_fmt','rgb24','-f','rawvideo','pipe:1'],
    {maxBuffer:4_000_000, windowsHide:true});
  assert.equal(data.length,1000*720*3);
  return data;
};
const key = m=>m.page+'-'+m.segment;
const index = inputs=>{
  const map = new Map();
  for(const input of inputs){
    const stem=[input.frame,input.tag,input.key || input.label].join('/');
    let n=1;while(map.has(stem+'#'+n))n++;
    map.set(stem+'#'+n,input);
  }
  return map;
};
const metrics = (a,b) => {
  const result={};
  for(const [name,x0,y0,x1,y1] of [['full',0,0,1000,720],['inside',6,68,994,687],['nav',6,68,180,687],['content',180,68,994,687]]){
    let sum=0,peak=0,count=0,different=0,overEight=0;
    for(let y=y0;y<y1;y++) for(let x=x0;x<x1;x++){
      const i=(y*1000+x)*3;
      const r=Math.abs(a[i]-b[i]),g=Math.abs(a[i+1]-b[i+1]),bl=Math.abs(a[i+2]-b[i+2]);
      const delta=Math.max(r,g,bl);
      count++;sum+=r+g+bl;peak=Math.max(peak,delta);different+=delta>0;overEight+=delta>8;
    }
    result[name]={rgbMae:+(sum/3/count).toFixed(5),peak,pixels:count,different,overEight,overEightPercent:+(overEight/count*100).toFixed(3)};
  }
  return result;
};
const report = {reference:original.build,monitor:original.monitor,
  definition:'Unmodified 1000x720 client captures. Inside excludes the 68px workspace header, 33px footer and 6px outside edges, including intentional frame and close-button changes. Full compares every pixel. Distinct scroll positions are flagged. Measurements include native controls and same-origin editor controls, matched by frame, element, id or label and occurrence.',
  missing:[],extra:current.captures.filter(c=>!original.captures.some(o=>key(o)===key(c))).map(key),pages:[]};
if(physical){
  // The installed and current hosts use different CSS zoom at the same
  // physical size. Check each scrollable area in both layouts independently.
  report.definition='Installed WebView and candidate physical DWM client, both 1000x720 pixels. Geometry in physical pixels using the measured device scale. Fixed regions use the installed header and sidebar cuts. Equal ordinals can show different content after reflow. Missing and extra segments are retained. No rescaling, pixel masking or scroll normalization.';
  report.candidate=native.exe;
  report.sessions=current.sessions;
  report.coverage=[];
  const ids=[...new Set(original.captures.map(c=>c.page))].sort();
  assert.deepEqual([...new Set(current.captures.map(c=>c.page))].sort(),ids);
  assert.deepEqual([...current.completed].sort(),ids);
  for(const page of ids){
    const audit=(list,folder,prefix)=>{
      const views=list.filter(c=>c.page===page);
      const reached=new Map(),controls=new Set(),seen=new Set();
      for(const [i,v] of views.entries()){
        assert.equal(v.segment,i);
        assert.equal(v.file,page+(i?'-scroll-'+String(i).padStart(2,'0'):'')+'.png');
        const png=fs.readFileSync(path.join(folder,prefix+v.file));
        assert.deepEqual([png.readUInt32BE(16),png.readUInt32BE(20)],[1000,720]);
        for(const s of v.scroll){
          const gap=s.axis==='x'?s.scrollWidth-s.clientWidth-s.scrollLeft:s.scrollHeight-s.clientHeight-s.scrollTop;
          const name=(v.expanded?'expanded/':'initial/')+s.key;
          reached.set(name,Math.min(reached.get(name)??Infinity,gap));
        }
        for(const [name,control] of index(v.controls)){
          controls.add(name);
          if(control.visible||control.viaLabel)seen.add(name);
        }
      }
      return {regions:views.length,scrollEndGap:Object.fromEntries(reached),
        controls:controls.size,visible:seen.size,notHit:[...controls].filter(id=>!seen.has(id))};
    };
    report.coverage.push({page,installed:audit(original.captures,before,''),candidate:audit(current.captures,after,'native-')});
  }
}
for(const a of original.captures){
  const b=current.captures.find(m=>key(m)===key(a));
  if(!b){report.missing.push(key(a));continue;}
  const ref=index(a.controls),cand=index(b.controls);
  let maximum=0, common=0,visible=0;
  const moved=[],removed=[];
  for(const [label,r] of ref){
    const s=cand.get(label);
    if(!s){removed.push(label);continue;}
    const change=Math.max(...['left','top','width','height'].map(k=>Math.abs(r[k]*(physical?a.dpr:1)-s[k]*(physical?b.dpr:1))));
    cand.delete(label);common++;visible+=r.visible && s.visible;
    if(change>.5)moved.push({label,change:+change.toFixed(2)});
    maximum=Math.max(maximum,change);
  }
  const scroll=c=>c.scroll.map(s=>[s.key,s.scrollLeft,s.scrollTop]);
  const item = {page:a.page,segment:a.segment,file:a.file,measurements:[a.width,b.width,a.height,b.height,a.dpr,b.dpr],
    scroll:[scroll(a),scroll(b)],sameScroll:JSON.stringify(scroll(a))===JSON.stringify(scroll(b)),
    geometry:{common,visible,maximum:+maximum.toFixed(2),moved,removed,added:[...cand.keys()]},
    pixels:metrics(pixels(before,a.file),pixels(after,(physical?'native-':'')+b.file))};
  report.pages.push(item);
  console.log(a.file.padEnd(28),item.pixels.full.rgbMae.toFixed(3),item.pixels.inside.rgbMae.toFixed(3),
    item.pixels.inside.overEightPercent.toFixed(2)+'%',moved.length+'/'+common,'max '+item.geometry.maximum,removed.length+' removed',cand.size+' added',item.sameScroll?'':'SCROLL');
}
fs.writeFileSync(output,JSON.stringify(report,null,2));
assert.equal(new Set(original.captures.map(m=>m.page)).size,16);
if(physical){
  for(const row of report.coverage){
    for(const side of ['installed','candidate']){
      for(const [area,gap] of Object.entries(row[side].scrollEndGap)){
        assert(gap<=2,`${row.page} ${side} ${area} stopped ${gap} CSS pixels short`);
      }
    }
  }
}else{
  assert.deepEqual(report.missing,[]);
  assert.deepEqual(report.extra,[]);
}

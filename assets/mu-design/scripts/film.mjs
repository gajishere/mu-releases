// node film.mjs <page or address> <outdir> : film strips of the opening, the first screen at rest, the scroll from top to bottom, and the footer
import { tab } from './cdp.mjs'; import { mkdirSync } from 'node:fs'; import { pathToFileURL } from 'node:url'; import { resolve } from 'node:path';
const [url0,out]=process.argv.slice(2), url=/^(https?|file):/.test(url0)?url0:pathToFileURL(resolve(url0)).href; mkdirSync(out,{recursive:true});
const strip=async(t,name,frames,w,cols)=>{ const s=await tab('about:blank',{width:cols*(w+6)+6,height:400}); const H=await s.run(`(async()=>{document.body.innerHTML='<style>body{margin:6px;display:grid;grid-template-columns:repeat(${cols},${w}px);gap:6px;font:12px sans-serif}img{width:100%;display:block;border:1px solid #999}</style>'+${JSON.stringify(frames.map(([l,d])=>`<div><img src="data:image/jpeg;base64,${d}">${l}</div>`).join(''))};await Promise.all([...document.images].map(i=>i.decode()));return document.documentElement.scrollHeight})()`); await s.shot(`${out}/${name}.png`,{x:0,y:0,width:cols*(w+6)+6,height:H}); await s.close(); };
const grab=async t=>(await t.cdp('Page.captureScreenshot',{format:'jpeg',quality:70})).data;
const seq=async(t,times,t0=Date.now())=>{const f=[];for(const ms of times){const d=ms-(Date.now()-t0);if(d>0)await t.sleep(d);const at=Date.now()-t0;f.push([at+' ms',await grab(t)]);}return f;};
const open=async o=>{const t=await tab(url,o);await t.sleep(5500);return t;};
const go=async(t,y)=>{const from=await t.run('scrollY');for(let i=1;i<=10;i++){await t.run(`scrollTo({top:${Math.round(from+(y-from)*i/10)},behavior:'instant'})`);await t.sleep(30);}};
const jobs={
 opening:async()=>{const t=await tab('about:blank');const fr=[];t.on(m=>{if(m.method==='Page.screencastFrame'){fr.push([m.params.metadata.timestamp*1000,m.params.data]);t.cdp('Page.screencastFrameAck',{sessionId:m.params.sessionId}).catch(()=>{});}});await t.sleep(500);/* a new tab can't be recorded at once */await t.cdp('Page.startScreencast',{format:'jpeg',quality:70,everyNthFrame:1});await t.cdp('Page.navigate',{url});await t.sleep(5000);await t.cdp('Page.stopScreencast');
   const a=fr.length>1?fr.slice(1):fr,s=a[0][0],pick=[0,80,160,260,360,480,620,800,1000,1300,1700,2300].map(ms=>a.reduce((p,q)=>Math.abs(q[0]-s-ms)<Math.abs(p[0]-s-ms)?q:p));await strip(t,'opening',pick.map(([x,d])=>[Math.round(x-s)+' ms',d]),440,4);await t.close();},
 idle:async()=>{const t=await tab(url);await t.sleep(4000);await strip(t,'hero-idle-loop',await seq(t,[0,1200,2400,3600,4800,6000,7200,8400,9600,10800,12000,14000]),440,4);await t.close();},
 scroll:async()=>{const t=await open(),max=()=>t.run('document.documentElement.scrollHeight-innerHeight'),n=12*Math.min(4,Math.ceil((await max()/300+1)/12)),f=[]; // a frame about every 300 px, further apart on very long pages
   for(let i=0;i<n;i++){if(i)await go(t,await max()*i/(n-1));f.push([await t.run('Math.round(scrollY)')+' px',await grab(t)]);}
   for(let i=0;i<n;i+=12)await strip(t,'scroll-'+(i/12+1),f.slice(i,i+12),440,4);await t.close();},
 bottom:async()=>{const t=await open();const f=[];const H=await t.run('document.documentElement.scrollHeight');for(const y of [900,500,350,200,100,0]){await go(t,H-900-y);await t.sleep(600);f.push(['bottom -'+y,await grab(t)]);}await t.sleep(1500);f.push(['+1.5s',await grab(t)]);await t.sleep(1500);f.push(['+3s',await grab(t)]);await strip(t,'footer',f,440,4);await t.close();},
};
const r=await Promise.allSettled(Object.entries(jobs).map(([n,j])=>j().catch(e=>{throw Error(n+': '+e.message)})));
r.forEach(x=>x.reason&&console.log(x.reason.message)); console.log('done'); process.exit(0);

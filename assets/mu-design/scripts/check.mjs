// node check.mjs <page.html | file: or http: address> : script errors, outside requests, broken pictures, sideways scrolling, controls without a name
import { pathToFileURL } from 'node:url'; import { resolve } from 'node:path';
const arg=process.argv[2]; if(!arg){ console.error('usage: node check.mjs <page.html or address>'); process.exit(1); }
const url=/^(https?|file):/.test(arg)?arg:pathToFileURL(resolve(arg)).href, home=new URL(url).origin, out=[]; let found=false;
const { tab } = await import('./cdp.mjs');
await Promise.all([[1440,900],[1024,768],[390,844],[320,640]].map(async([w,h])=>{ const t=await tab('about:blank',{width:w,height:h,mobile:w<500}), bad=new Set();
  t.on(({method,params:p})=>{
    if(method==='Runtime.exceptionThrown') bad.add('error: '+(p.exceptionDetails.exception?.description||p.exceptionDetails.text).slice(0,90));
    if(method==='Network.loadingFailed'&&!p.canceled) bad.add('failed: '+p.errorText);
    if(method==='Network.requestWillBeSent'&&/^https?:/.test(p.request.url)&&new URL(p.request.url).origin!==home) bad.add('outside request: '+p.request.url.slice(0,90)); });
  await t.cdp('Network.enable'); await t.cdp('Page.navigate',{url}); await t.sleep(3500);
  for(let i=1;i<=16;i++){ await t.run(`scrollTo({top:(document.documentElement.scrollHeight-innerHeight)*${i}/16,behavior:'instant'})`); await t.sleep(300); }
  const r=await t.run(()=>({ over:Math.max(0,document.documentElement.scrollWidth-innerWidth), broken:[...document.images].filter(i=>i.complete&&!i.naturalWidth&&i.currentSrc).length,
    nameless:[...document.querySelectorAll('button,a[href],input:not([type=hidden]),select,textarea')].filter(e=>e.checkVisibility({visibilityProperty:true})&&!(e.innerText.trim()||(e.localName==='input'&&/^(submit|button|reset)$/.test(e.type)&&(e.value.trim()||(e.type!=='button'&&!e.hasAttribute('value'))))||e.getAttribute('aria-label')||e.getAttribute('aria-labelledby')||e.title||e.labels?.length||e.querySelector('img[alt]:not([alt=""]),svg[aria-label],title'))).map(e=>e.localName+': '+e.outerHTML.replace(/\s+/g,' ').slice(0,80)) }));
  if(r.over||r.broken||r.nameless.length||bad.size) found=true;
  out.push([w,[`${w}: overflow ${r.over}, broken ${r.broken}, nameless ${r.nameless.length}`,...bad,...r.nameless].join('\n  ')]); await t.close(); }));
console.log(out.sort((a,b)=>b[0]-a[0]).map(x=>x[1]).join('\n')); process.exit(found?1:0);

// node shots.mjs <page.html or address> <output folder> : scrolls through the page at 1440 and 390 wide and takes a picture at every step.
// WIDTH=390: only that width. ONLY="<css selector>": only that part of the page, from its top to its end; of a section that is pinned while scrolling this shows the stages.
import { tab } from './cdp.mjs'; import { writeFileSync, mkdirSync } from 'node:fs';
import { pathToFileURL } from 'node:url'; import { resolve } from 'node:path'; const [u0,out]=process.argv.slice(2), url=/^(https?|file):/.test(u0)?u0:pathToFileURL(resolve(u0)).href; mkdirSync(out,{recursive:true});
const { WIDTH, ONLY } = process.env; if (WIDTH && !(+WIDTH>0)) { console.error(`WIDTH="${WIDTH}" is not a number`); process.exit(1); }
const go = async (id, o, step) => { const t = await tab(url, o); await t.sleep(5000); let y=0, n=0;
  const part = async () => { const b = await t.run(`(()=>{ const e=document.querySelector(${JSON.stringify(ONLY)}), b=(e?.closest('.pin-spacer')||e)?.getBoundingClientRect(); return e?.getClientRects().length ? [b.top+scrollY-80, b.bottom+scrollY-innerHeight].map(Math.round) : 0; })()`).catch(()=>0); if (!b) { console.error(`${o.width}: nothing to see on the page matches ONLY="${ONLY}"`); process.exit(1); } return b; };
  if (ONLY) for (let i=0;i<2;i++) { y=Math.max(0,(await part())[0]); await t.run(`scrollTo({top:${y},behavior:'instant'})`); await t.sleep(1100); } // twice: what loads on the way can move it
  await t.shot(`${out}/${id}-000.png`);
  for(;;){ let max=await t.run('document.documentElement.scrollHeight-innerHeight'); if (ONLY) { max=Math.min(max,(await part())[1]); if (y>=max) break; } y+=step; const to=Math.min(y,max);
    for (let i=1;i<=6;i++){ await t.run(`scrollTo({top:${Math.round(to-step+step*i/6)},behavior:'instant'})`); await t.sleep(70);} await t.sleep(1100);
    n++; const yy=await t.run('Math.round(scrollY)'); await t.shot(`${out}/${id}-${String(n).padStart(3,'0')}-y${yy}.png`); if (to>=max||n>25) break; }
  await t.close(); };
await Promise.all((WIDTH?[+WIDTH]:[1440,390]).map(w => w<500 ? go('phone',{width:w,height:844,mobile:true},760) : go('desktop',{width:w,height:900},700)));

process.exit(0);

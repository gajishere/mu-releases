// Starts a hidden Chrome of its own (CHROME_PATH, else the first Chrome, Edge or Chromium in the usual places), opens tabs in it to run code, scroll and take pictures, and closes it on exit.
import { readFileSync, writeFileSync } from 'node:fs';
import { spawn } from 'node:child_process'; import { mkdtempSync, existsSync, rmSync } from 'node:fs'; import { homedir, tmpdir } from 'node:os'; import { join } from 'node:path';
// the browser to use; a CHROME_PATH that leads nowhere stops here, so that nobody checks with another browser than they think
const browser = () => {
  const { CHROME_PATH, LOCALAPPDATA, ProgramFiles, 'ProgramFiles(x86)': x86 } = process.env, fail = text => { console.error(text); process.exit(1); };
  if (CHROME_PATH) return existsSync(CHROME_PATH) ? CHROME_PATH : fail(`CHROME_PATH="${CHROME_PATH}" does not exist. Set it to the program file of Chrome, Edge or Chromium, or unset it to search the usual places.`);
  const places = process.platform === 'win32' ? ['Google/Chrome/Application/chrome.exe','Microsoft/Edge/Application/msedge.exe','Chromium/Application/chrome.exe'].flatMap(f => [ProgramFiles,x86,LOCALAPPDATA].filter(Boolean).map(d => join(d,f)))
    : process.platform === 'darwin' ? ['Google Chrome','Microsoft Edge','Chromium'].flatMap(n => ['/Applications',join(homedir(),'Applications')].map(d => `${d}/${n}.app/Contents/MacOS/${n}`))
    : ['/usr/bin/google-chrome','/usr/bin/google-chrome-stable','/opt/google/chrome/chrome','/usr/bin/microsoft-edge','/usr/bin/microsoft-edge-stable','/opt/microsoft/msedge/msedge','/usr/bin/chromium','/usr/bin/chromium-browser','/snap/bin/chromium'];
  return places.find(f => existsSync(f)) || fail('No Chrome, Edge or Chromium found in the usual places. Set CHROME_PATH to the program file of one of them.');
};
const program = browser(), dir = mkdtempSync(join(tmpdir(),'mu-design-')), chrome = spawn(program,['--headless=new','--remote-debugging-port=0','--user-data-dir='+dir,'--hide-scrollbars','--mute-audio','--no-first-run','--allow-file-access-from-files','about:blank'],{stdio:'ignore'});
chrome.on('error',e=>{ console.error(`${program} does not start (${e.code}). Set CHROME_PATH to the program file of Chrome, Edge or Chromium.`); process.exit(1); });
process.on('exit',()=>{ chrome.kill(); try { rmSync(dir,{ recursive:true, force:true, maxRetries:10, retryDelay:100 }); } catch {} }); // Windows frees Chrome's files a moment late
for (const s of ['SIGINT','SIGTERM']) process.on(s,()=>process.exit(1));
 for (let i=0;i<100&&!existsSync(join(dir,'DevToolsActivePort'));i++) await new Promise(r=>setTimeout(r,100)); await new Promise(r=>setTimeout(r,300));
const port = readFileSync(join(dir,'DevToolsActivePort'),'utf8').split('\n')[0].trim();
export async function tab(url, { width=1440, height=900, mobile=false, scale=1 } = {}) {
  const t = await (await fetch(`http://127.0.0.1:${port}/json/new?about:blank`, { method:'PUT' })).json();
  const ws = new WebSocket(t.webSocketDebuggerUrl); await new Promise(r => ws.onopen = r);
  let id=0; const p=new Map(), subs=[]; ws.onmessage = e => { const m=JSON.parse(e.data); if (m.id) { const f=p.get(m.id); p.delete(m.id); m.error?f[1](Error(m.error.message)):f[0](m.result);} else subs.forEach(s=>s(m)); };
  const cdp = (method, params={}) => new Promise((a,b)=>{ p.set(++id,[a,b]); ws.send(JSON.stringify({id,method,params})); });
  const run = async (x) => { const r = await cdp('Runtime.evaluate',{ expression: typeof x==='function'?`(${x})()`:x, awaitPromise:true, returnByValue:true }); if (r.exceptionDetails) throw Error(r.exceptionDetails.exception?.description||r.exceptionDetails.text); return r.result.value; };
  await cdp('Page.enable'); await cdp('Runtime.enable'); await cdp('Emulation.setDeviceMetricsOverride',{ width, height, deviceScaleFactor:scale, mobile });
  await cdp('Emulation.setFocusEmulationEnabled',{enabled:true});
  await cdp('Page.navigate',{ url });
  const sleep = ms => new Promise(r=>setTimeout(r,ms));
  const shot = async (f, clip) => writeFileSync(f, Buffer.from((await cdp('Page.captureScreenshot',{ format:f.endsWith('jpg')?'jpeg':'png', captureBeyondViewport:!!clip, ...(clip&&{clip:{...clip,scale:clip.scale||1}}) })).data,'base64'));
  const wheel = (dy,x=width/2,y=height/2) => cdp('Input.dispatchMouseEvent',{type:'mouseWheel',x,y,deltaX:0,deltaY:dy});
  const close = async () => { await cdp('Page.close').catch(()=>{}); ws.close(); };
  return { cdp, run, shot, sleep, wheel, close, on: f=>subs.push(f) };
}

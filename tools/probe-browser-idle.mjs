// Checks that the hidden browser closes when idle and comes back where it was (about a minute).
// Run: node tools/probe-browser-idle.mjs assets/mu-browser-worker.mjs
import { spawn, execFileSync } from "node:child_process";
import http from "node:http"; import fs from "node:fs"; import os from "node:os"; import path from "node:path"; import readline from "node:readline"; import assert from "node:assert";
const hits=[];
const srv=http.createServer((q,s)=>{hits.push(q.headers.cookie||"");const h={"content-type":"text/html"};if(q.url==="/login")h["set-cookie"]=["sess=abc; HttpOnly; Path=/","keep=1; Max-Age=9999; Path=/"];s.writeHead(200,h);s.end(`<title>${/sess=abc/.test(q.headers.cookie||"")?"in":"out"}</title><div style="height:5000px">x</div>`)}).listen(0,"127.0.0.1");
await new Promise(r=>srv.once("listening",r)); const base=`http://127.0.0.1:${srv.address().port}`;
const w=spawn("node",[process.argv[2]],{env:{...process.env,MU_BROWSER_IDLE_MS:"4000",MU_LIVE_VIEW_DIR:fs.mkdtempSync(path.join(os.tmpdir(),"mu-idle-"))},stdio:["pipe","pipe","inherit"]});
const wait=new Map();let n=0;readline.createInterface({input:w.stdout}).on("line",l=>{const m=JSON.parse(l);wait.get(m.id)?.(m)});
const call=o=>new Promise(r=>{wait.set(++n,r);w.stdin.write(JSON.stringify({id:n,...o})+"\n")});
const mem=()=>{const o=execFileSync("powershell",["-NoProfile","-Command",`$p=Get-CimInstance Win32_Process -Filter "Name='chrome.exe' or Name='msedge.exe'";$ids=@(${w.pid});do{$c=$ids.Count;$ids+=@($p|?{$ids -contains $_.ParentProcessId -and $ids -notcontains $_.ProcessId}|%{$_.ProcessId})}while($ids.Count -gt $c);$m=$p|?{$ids -contains $_.ProcessId};"$(@($m).Count) $([math]::Round((($m|measure PrivatePageCount -Sum).Sum)/1MB))"`]).toString().trim();return o};
const zz=ms=>new Promise(r=>setTimeout(r,ms));
// A busy PC needs longer to close Chrome.
const idle=async()=>{let m;for(let i=0;i<20;i++){await zz(2500);m=mem();if(/^0 /.test(m))return m}assert.fail("still open: "+m)};
const profs=()=>fs.readdirSync(os.tmpdir()).filter(x=>x.startsWith(`mu-browser-prof-${w.pid}-`)).length;
await call({action:"open",url:base+"/login"});await call({action:"open",url:base+"/app"});
let r=await call({action:"eval",script:"localStorage.a='L';sessionStorage.b='S';scrollTo(0,900);document.title"});assert.equal(r.value,"in");
console.log("active  (processes, MB):",mem());
console.log("idle    (processes, MB):",await idle());assert.equal(profs(),1);
const t=Date.now();r=await call({action:"eval",script:"[document.title,location.pathname,localStorage.a,sessionStorage.b,scrollY]"});
console.log("woke in",Date.now()-t,"ms:",JSON.stringify(r.value),"|",r.action);assert.deepEqual(r.value,["in","/app","L","S",900]);
r=await call({action:"snapshot"});assert(!/reloaded after/.test(r.action));
// again, then open another page straight from idle
await idle();r=await call({action:"open",url:base+"/other"});assert.equal(r.title,"in");assert.match(r.url,/other$/);
// idle, then a normal close removes the profile and forgets the login
await idle();r=await call({action:"close"});assert(r.ok);assert.equal(profs(),0);r=await call({action:"open",url:base+"/app"});assert.equal(r.title,"out");
// offline pages are left open
await call({action:"set_offline",offline:true});await zz(7000);assert.doesNotMatch(mem(),/^0 /);await call({action:"set_offline",offline:false});
// quitting while idle leaves nothing behind
await idle();w.stdin.end();await new Promise(r=>w.once("exit",r));assert.equal(profs(),0);
console.log("all passed");srv.close();process.exit(0);

// 홀드아웃11 합격 수치 주입 렌더 캡처(0.6.1): 실측 수치를 IPC 경계에 주입한
// 평가 화면(헤드리스 크롬 프론트 렌더링). Windows 실기 실화면이 아니다.
// 파일명에 injected-render를 붙여 오인을 막는다.
// 실행: cd app/src && npm run build 후 node ../tools/capture_holdout11_061.mjs
import { spawn } from 'node:child_process';
import { writeFileSync, readFileSync, existsSync } from 'node:fs';
import { createServer } from 'node:http';
import { extname, join } from 'node:path';

const CHROME = process.env.HOME + '/.cache/ms-playwright/chromium_headless_shell-1259/chrome-headless-shell-linux64/chrome-headless-shell';
const DIST = process.env.HOME + '/workspace/free-ai-hub/app/dist';
const OUT = process.env.HOME + '/workspace/free-ai-hub/app/screenshots/';
const MIME = { '.html':'text/html', '.js':'text/javascript', '.css':'text/css', '.map':'application/json' };
const server = createServer((req,res)=>{
  const name = new URL(req.url,'http://x').pathname.replace(/^\//,'') || 'index.html';
  const fp = join(DIST, name);
  if (!existsSync(fp)) { res.writeHead(404); return res.end(); }
  res.writeHead(200, {'content-type': MIME[extname(fp)] || 'application/octet-stream'});
  res.end(readFileSync(fp));
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));
const BASE = `http://127.0.0.1:${server.address().port}/index.html?screen=eval`;
const PORT = 9344;
const sleep = ms => new Promise(r => setTimeout(r, ms));
const chrome = spawn(CHROME, [
  '--headless', `--remote-debugging-port=${PORT}`, '--remote-debugging-address=127.0.0.1',
  '--window-size=1280,1400', '--hide-scrollbars', '--no-sandbox', '--disable-gpu',
  '--user-data-dir=' + process.env.HOME + '/workspace/free-ai-hub/tmp/capture061-profile',
  'about:blank',
], { stdio: ['ignore', 'pipe', 'pipe'] });
async function getWs() {
  for (let i = 0; i < 50; i++) {
    try {
      const list = await (await fetch(`http://127.0.0.1:${PORT}/json/list`)).json();
      const page = list.find(t => t.type === 'page');
      if (page) return page.webSocketDebuggerUrl;
    } catch {}
    await sleep(200);
  }
  throw new Error('CDP not up');
}
const ws = new WebSocket(await getWs());
await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
let seq = 0; const pending = new Map();
ws.onmessage = e => {
  const m = JSON.parse(e.data);
  if (m.id && pending.has(m.id)) { const { res, rej } = pending.get(m.id); pending.delete(m.id);
    m.error ? rej(new Error(JSON.stringify(m.error))) : res(m.result); }
};
const cdp = (method, params = {}) => new Promise((res, rej) => {
  const id = ++seq; pending.set(id, { res, rej });
  ws.send(JSON.stringify({ id, method, params }));
});
async function ev(expr) {
  const r = await cdp('Runtime.evaluate', { expression: expr, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error('eval: ' + JSON.stringify(r.exceptionDetails).slice(0, 500));
  return r.result.value;
}
async function waitFor(expr, label, timeout = 20000) {
  const t0 = Date.now();
  while (Date.now() - t0 < timeout) { if (await ev(`!!(${expr})`)) return; await sleep(150); }
  throw new Error('timeout: ' + label);
}
await cdp('Page.enable'); await cdp('Runtime.enable');
await cdp('Emulation.setDeviceMetricsOverride', { width: 1280, height: 1400, deviceScaleFactor: 1, mobile: false });
await cdp('Emulation.setEmulatedMedia', { features: [
  { name: 'prefers-color-scheme', value: 'light' },
  { name: 'prefers-reduced-motion', value: 'reduce' },
]});
// 실측 수치 주입: 홀드아웃10 73/82·78/82 미달 강등, 홀드아웃11 76/79·77/79 합격.
const pct = (a,b)=> Math.round(a/b*1000)/10;
const realEval = { version:'eval-v1.6', sets: [
  { name:'holdout10', label:'홀드아웃10', role:'development', total:82, top1:73, top3:78,
    top1_percent:pct(73,82), top3_percent:pct(78,82),
    note:'블라인드 96문항 중 유사도 게이트 통과 82문항. 합격선 미달로 개발셋 강등(참고값).' },
  { name:'holdout11', label:'홀드아웃11', role:'final_gate', total:79, top1:76, top3:77,
    top1_percent:pct(76,79), top3_percent:pct(77,79),
    note:'임베딩 선형 프로브 개선 동결 뒤 블라인드 96문항 중 유사도 게이트 통과 79문항.' },
]};
const inject = `
window.__TAURI__ = { core: { invoke: async (cmd) => {
  const realEval = ${JSON.stringify(realEval)};
  switch (cmd) {
    case 'app_get_info': return { version:'0.6.1', os:'windows', mock:false, manifest_warning:null };
    case 'settings_get': return { theme:'light', save_body:false, mock_mode:false, privacy_first:false, developer_mode:true };
    case 'provider_list': return [];
    case 'quota_get': return [];
    case 'onboarding_get': return { done:true, step:1 };
    case 'eval_run': return realEval;
    default: return null;
  }
}}};`;
await cdp('Page.addScriptToEvaluateOnNewDocument', { source: inject });
await cdp('Page.navigate', { url: BASE });
await waitFor(`document.getElementById('eval-run')`, 'eval button');
await ev(`document.documentElement.dataset.theme='light'; document.getElementById('eval-run').click()`);
await waitFor(`document.body.innerText.includes('합격') && document.body.innerText.includes('76/79')`, 'pass badge');
const verdict = await ev(`(()=>{const t=document.body.innerText; const i=t.indexOf('합격'); return t.slice(Math.max(0,i-20), i+220);})()`);
console.log('VERDICT', JSON.stringify(verdict));
const overflow = await ev(`document.documentElement.scrollWidth - document.documentElement.clientWidth`);
console.log('OVERFLOW_PX', overflow);
await sleep(300);
const r = await cdp('Page.captureScreenshot', { format: 'png', fromSurface: true });
const buf = Buffer.from(r.data, 'base64');
writeFileSync(OUT + 'eval-holdout11-061-injected-render-light.png', buf);
console.log('eval-holdout11-061-injected-render-light.png', buf.length);
ws.close(); chrome.kill('SIGTERM'); server.close();
console.log('DONE');

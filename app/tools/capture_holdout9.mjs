// 홀드아웃7 수치 주입 렌더 캡처: cargo test 실측 수치를 IPC 경계에 주입한
// 평가 화면(헤드리스 크롬 프론트 렌더링, 수치는 2026-12-18 0.5.1 실측값).
// 주의: Windows 실기 실화면이 아니다. 파일명에 injected-render를 붙여 오인을 막는다.
// 실행: cd app/src && npm run build 후 node ../tools/capture_holdout9.mjs
import { spawn } from 'node:child_process';
import { writeFileSync, readFileSync, existsSync } from 'node:fs';
import { createServer } from 'node:http';
import { extname, join, resolve, sep } from 'node:path';
import { CHROME, DIST, SHOTS, failIf, profileDir } from './capture_common.mjs';

const OUT = SHOTS + '/';
const MIME = { '.html':'text/html', '.js':'text/javascript', '.css':'text/css', '.map':'application/json' };
const server = createServer((req,res)=>{
  const name = new URL(req.url,'http://x').pathname.replace(/^\//,'') || 'index.html';
  const fp = resolve(DIST, name);
  if ((fp !== resolve(DIST) && !fp.startsWith(resolve(DIST) + sep)) || !existsSync(fp)) { res.writeHead(404); return res.end(); }
  res.writeHead(200, {'content-type': MIME[extname(fp)] || 'application/octet-stream'});
  res.end(readFileSync(fp));
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));
const BASE = `http://127.0.0.1:${server.address().port}/index.html?screen=eval`;
const PORT = 9343;
const sleep = ms => new Promise(r => setTimeout(r, ms));

const chrome = spawn(CHROME, [
  '--headless', `--remote-debugging-port=${PORT}`, '--remote-debugging-address=127.0.0.1',
  '--window-size=1280,1600', '--hide-scrollbars', '--no-sandbox', '--disable-gpu',
  '--user-data-dir=' + profileDir('holdout9'),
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
async function shot(name) {
  await ev(`document.documentElement.dataset.theme='light'`);
  await sleep(300);
  const r = await cdp('Page.captureScreenshot', { format: 'png', fromSurface: true });
  const buf = Buffer.from(r.data, 'base64');
  writeFileSync(OUT + name, buf);
  console.log(name, buf.length);
}

await cdp('Page.enable'); await cdp('Runtime.enable');
await cdp('Emulation.setDeviceMetricsOverride', { width: 1280, height: 1600, deviceScaleFactor: 1, mobile: false });
await cdp('Emulation.setEmulatedMedia', { features: [
  { name: 'prefers-color-scheme', value: 'light' },
  { name: 'prefers-reduced-motion', value: 'reduce' },
]});

// 실측 수치 주입 (cargo test eval_report 2026-12-18 0.5.1 실측값 그대로)
const pct = (a,b)=> Math.round(a/b*1000)/10;
const cats = [['code:generate','코드 생성'],['code:debug','버그 수정'],['writing:blog','블로그 글'],
 ['research:fact','사실 조사'],['summary:doc','문서 요약'],['translate','번역'],['math','수학·계산'],
 ['data:table','표·데이터 처리'],['plan:multi','다단계 계획'],['qa:knowledge','지식 질문'],
 ['creative:story','창작·이야기'],['game:design','게임 기획']];
const realEval = {
  version:'eval-v1.5', total:120, top1:119, top3:120, top1_percent:pct(119,120), top3_percent:100,
  holdout_total:60, holdout_top1:60, holdout_top3:60, holdout_top1_percent:100, holdout_top3_percent:100,
  holdout2_total:60, holdout2_top1:51, holdout2_top3:57, holdout2_top1_percent:pct(51,60), holdout2_top3_percent:pct(57,60),
  holdout3_total:60, holdout3_top1:54, holdout3_top3:59, holdout3_top1_percent:pct(54,60), holdout3_top3_percent:pct(59,60),
  holdout4_total:60, holdout4_top1:52, holdout4_top3:56, holdout4_top1_percent:pct(52,60), holdout4_top3_percent:pct(56,60),
  holdout5_total:60, holdout5_top1:48, holdout5_top3:56, holdout5_top1_percent:pct(48,60), holdout5_top3_percent:pct(56,60),
  holdout6_total:60, holdout6_top1:51, holdout6_top3:58, holdout6_top1_percent:pct(51,60), holdout6_top3_percent:pct(58,60),
  holdout7_total:60, holdout7_top1:53, holdout7_top3:58, holdout7_top1_percent:pct(53,60), holdout7_top3_percent:pct(58,60),
  holdout8_total:86, holdout8_top1:70, holdout8_top3:83, holdout8_top1_percent:pct(70,86), holdout8_top3_percent:pct(83,86),
  holdout9_total:86, holdout9_top1:75, holdout9_top3:81, holdout9_top1_percent:pct(75,86), holdout9_top3_percent:pct(81,86),
  by_category: cats.map(([category,label])=>({category,label,total:10,top1:10,top3:10})),
  failures: [],
};
const inject = `
window.__TAURI__ = { core: { invoke: async (cmd) => {
  const realEval = ${JSON.stringify(realEval)};
  switch (cmd) {
    case 'app_get_info': return { version:'0.5.3', os:'windows', mock:false, manifest_warning:null };
    case 'settings_get': return { theme:'light', save_body:false, mock_mode:false, privacy_first:false };
    case 'provider_list': return [];
    case 'quota_get': return [];
    case 'onboarding_get': return { done:true, step:1 };
    case 'eval_run': return realEval;
    default: return null;
  }
}}};`;
await cdp('Page.addScriptToEvaluateOnNewDocument', { source: inject });
await cdp('Page.navigate', { url: BASE });
await waitFor(`document.getElementById('eval-run')`, 'eval button real');
await ev(`document.documentElement.dataset.theme='light'; document.getElementById('eval-run').click()`);
await sleep(2000); console.log('BODY', (await ev(`document.getElementById('eval-result')?.innerHTML.slice(0,1000)`))); await waitFor(`document.body.innerText.includes('홀드아웃9 86문항')`, 'real holdout9');
const verdict = await ev(`(()=>{const t=document.body.innerText; const i=t.indexOf('합격선 미달'); return t.slice(Math.max(0,i-40), i+160);})()`);
console.log('VERDICT', JSON.stringify(verdict));
await ev(`(()=>{const hs=[...document.querySelectorAll('h3')]; const h=hs.find(x=>x.textContent.includes('홀드아웃9')); if(h) h.scrollIntoView({block:'start'}); window.scrollBy(0,-30); const m=document.querySelector('.main'); if(m&&h) m.scrollTop += h.getBoundingClientRect().top-30;})()`);
await sleep(300);
await shot('eval-holdout9-053-injected-render-light.png'); // 주입 렌더링: Windows 실화면 아님

const overflow = await ev(`document.documentElement.scrollWidth - document.documentElement.clientWidth`);
console.log('OVERFLOW_PX', overflow);
failIf([...(verdict ? [] : ['판정 문구 없음']), ...(overflow === 0 ? [] : [`가로 넘침 ${overflow}px`])]);
ws.close(); chrome.kill('SIGTERM'); server.close();
console.log('DONE');

// 0.6.0 설정 화면 캡처(헤드리스 크롬 모의 미리보기 렌더링, Windows 실화면 아님).
// 개발자 모드 토글(백엔드 developer_mode 저장 연결)과 버전 0.6.0 표시를 확인한다.
// 데이터는 전부 모의(mock) 미리보기이며 실제 호출·저장은 하지 않는다.
import { spawn } from 'node:child_process';
import { writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { extname, join } from 'node:path';

const HOME = process.env.HOME;
const DIST = join(HOME, 'workspace/free-ai-hub/app/dist');
const OUT = join(HOME, 'workspace/free-ai-hub/app/screenshots/settings-mock-060-light.png');
const CHROME = join(HOME, '.cache/ms-playwright/chromium_headless_shell-1259/chrome-headless-shell-linux64/chrome-headless-shell');
const sleep = ms => new Promise(r => setTimeout(r, ms));

const types = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.map': 'application/json' };
const server = createServer(async (req, res) => {
  const name = req.url === '/' ? 'index.html' : req.url.slice(1);
  try {
    const body = await readFile(join(DIST, name));
    res.writeHead(200, { 'content-type': types[extname(name)] ?? 'application/octet-stream' });
    res.end(body);
  } catch { res.writeHead(404); res.end(); }
});
await new Promise(r => server.listen(0, '127.0.0.1', r));
const port = server.address().port;

const chrome = spawn(CHROME, ['--remote-debugging-port=0', '--no-sandbox', '--disable-gpu',
  '--user-data-dir=' + join(HOME, 'workspace/tmp/freeaihub-060-profile'),
  '--window-size=1280,1000', 'about:blank'], { stdio: ['ignore', 'pipe', 'pipe'] });
let wsUrl = '';
chrome.stderr.on('data', d => {
  const m = String(d).match(/DevTools listening on (ws:\/\/\S+)/);
  if (m) wsUrl = m[1];
});
for (let i = 0; i < 50 && !wsUrl; i++) await sleep(200);
if (!wsUrl) throw new Error('chrome DevTools ws not found');
// 브라우저 엔드포인트에서 페이지 타깃을 만든다.
const browserWs = new WebSocket(wsUrl);
await new Promise((res, rej) => { browserWs.onopen = res; browserWs.onerror = rej; });
let seq = 0; const pending = new Map();
browserWs.onmessage = e => {
  const m = JSON.parse(e.data);
  if (m.id && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); }
};
const bsend = (method, params = {}) => new Promise(res => {
  const id = ++seq; pending.set(id, res);
  browserWs.send(JSON.stringify({ id, method, params }));
});
const created = await bsend('Target.createTarget', { url: `http://127.0.0.1:${port}/index.html` });
const targetId = created.result.targetId;
const attached = await bsend('Target.attachToTarget', { targetId, flatten: true });
const sessionId = attached.result.sessionId;
const send = (method, params = {}) => new Promise(res => {
  const id = ++seq; pending.set(id, res);
  browserWs.send(JSON.stringify({ id, method, params, sessionId }));
});
async function ev(expr) {
  const m = await send('Runtime.evaluate', { expression: expr, awaitPromise: true, returnByValue: true });
  if (m.result?.exceptionDetails) throw new Error(JSON.stringify(m.result.exceptionDetails).slice(0, 500));
  return m.result?.result?.value;
}
async function waitFor(expr, timeout = 15000) {
  const t0 = Date.now();
  while (Date.now() - t0 < timeout) { if (await ev(expr)) return; await sleep(150); }
  throw new Error('waitFor timeout: ' + expr);
}

await send('Page.enable'); await send('Runtime.enable');
await send('Emulation.setDeviceMetricsOverride', { width: 1280, height: 1000, deviceScaleFactor: 1, mobile: false });
await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'light' }] });
await waitFor(`!!document.querySelector('[data-screen="settings"]')`);
await sleep(600);
await ev(`document.querySelector('[data-wiz="skip"]')?.click()`);
await sleep(400);
await ev(`document.querySelector('[data-screen="settings"]').click()`);
await waitFor(`document.body.innerText.includes('개발자 모드')`);
await waitFor(`document.body.innerText.includes('버전 0.6.0')`);
const checks = await ev(`({
  hasDeveloperToggle: !!document.getElementById('set-developer'),
  developerChecked: document.getElementById('set-developer')?.checked ?? null,
  hasVersion060: document.body.innerText.includes('버전 0.6.0'),
  hasMockBanner: document.body.innerText.includes('미리보기 모의'),
  evalNavHidden: !document.querySelector('[data-screen="eval"]'),
  horizontalOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
})`);
console.log('CHECKS', JSON.stringify(checks));
await ev(`window.scrollTo(0,0)`);
await sleep(300);
const shot = await send('Page.captureScreenshot', { format: 'png' });
writeFileSync(OUT, Buffer.from(shot.result.data, 'base64'));
console.log('SHOT', OUT);
chrome.kill(); server.close();

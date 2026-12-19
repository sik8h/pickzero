// 캡처 도구 공용 경로·크롬 탐색. 고정 절대경로·크롬 버전 번호를 박지 않는다.
// 경로는 이 파일 위치 기준 상대경로라 어느 트리·클론에서 실행해도 그 트리를 본다.
// 크롬 탐색 순서: 환경변수 PICKZERO_CHROME/CHROME_BIN → Playwright 캐시의
// chromium_headless_shell-*/chromium-* (버전 번호 큰 순) → PATH의
// google-chrome/chromium 등. 못 찾으면 종료코드 2로 실패한다(성공 오인 방지).
import { spawn } from 'node:child_process';
import { existsSync, readdirSync } from 'node:fs';
import { readFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { homedir, tmpdir } from 'node:os';
import { delimiter, dirname, extname, join, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

const TOOLS = dirname(fileURLToPath(import.meta.url));
export const APP = resolve(TOOLS, '..');
export const DIST = join(APP, 'dist');
export const SHOTS = join(APP, 'screenshots');
export const profileDir = name => join(tmpdir(), `pickzero-${name}-profile-${process.pid}`);

export function findChrome() {
  for (const env of ['PICKZERO_CHROME', 'CHROME_BIN']) {
    const v = process.env[env];
    if (v && existsSync(v)) return v;
    if (v) throw new Error(`${env}=${v} 파일이 없습니다`);
  }
  const cache = join(homedir(), '.cache', 'ms-playwright');
  const rels = [
    'chrome-headless-shell-linux64/chrome-headless-shell',
    'chrome-linux/chrome',
    'chrome-linux64/chrome',
    'chrome-mac/Chromium.app/Contents/MacOS/Chromium',
  ];
  if (existsSync(cache)) {
    const dirs = readdirSync(cache)
      .filter(d => /^chromium(_headless_shell)?-\d+$/.test(d))
      .sort((a, b) => Number(b.split('-').pop()) - Number(a.split('-').pop()));
    for (const d of dirs) for (const r of rels) {
      const p = join(cache, d, r);
      if (existsSync(p)) return p;
    }
  }
  for (const name of ['google-chrome', 'google-chrome-stable', 'chromium', 'chromium-browser', 'chrome']) {
    for (const dir of (process.env.PATH || '').split(delimiter)) {
      const p = join(dir, name);
      if (dir && existsSync(p)) return p;
    }
  }
  throw new Error('크롬 실행파일을 찾지 못했습니다. PICKZERO_CHROME 환경변수로 경로를 지정하세요');
}
export const CHROME = findChrome();

// 검사 실패를 종료코드에 반영한다. failures가 비어 있지 않으면 2로 끝난다.
export function failIf(failures, label = 'CAPTURE-CHECK') {
  if (failures.length) {
    console.error(`${label} FAIL: ${failures.join('; ')}`);
    process.exitCode = 2;
  } else {
    console.log(`${label} PASS`);
  }
}

export const sleep = ms => new Promise(r => setTimeout(r, ms));

// dist 정적 서버(127.0.0.1 임의 포트). dist 밖 경로 탈출은 404로 막는다.
export async function startDistServer() {
  const types = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.map': 'application/json' };
  const server = createServer(async (req, res) => {
    const name = new URL(req.url, 'http://x').pathname.replace(/^\//, '') || 'index.html';
    const fp = resolve(DIST, name);
    try {
      if (fp !== resolve(DIST) && !fp.startsWith(resolve(DIST) + sep)) throw new Error('path escape');
      const body = await readFile(fp);
      res.writeHead(200, { 'content-type': types[extname(name)] ?? 'application/octet-stream' });
      res.end(body);
    } catch { res.writeHead(404); res.end(); }
  });
  await new Promise(r => server.listen(0, '127.0.0.1', r));
  return { server, port: server.address().port };
}

// dist 서버 + 헤드리스 크롬 spawn + CDP 세션을 한 번에 연다.
// targetPath가 있으면 그 경로(예: '/index.html')로, 없으면 about:blank로
// 타깃을 만든다. 반환: { port, send, ev, waitFor, close }.
// Page/Runtime 도메인은 켜 둔 상태로 돌려준다. 끝나면 close()로 정리한다.
export async function launchCapture({ profile, width = 1280, height = 1000, targetPath = null }) {
  const { server, port } = await startDistServer();
  const chrome = spawn(CHROME, ['--remote-debugging-port=0', '--no-sandbox', '--disable-gpu',
    '--user-data-dir=' + profileDir(profile),
    `--window-size=${width},${height}`, 'about:blank'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let wsUrl = ''; let chromeErr = '';
  chrome.stderr.on('data', d => {
    chromeErr += String(d);
    const m = chromeErr.match(/DevTools listening on (ws:\/\/\S+)/);
    if (m) wsUrl = m[1];
  });
  for (let i = 0; i < 150 && !wsUrl; i++) await sleep(200);
  if (!wsUrl) {
    chrome.kill(); server.close();
    throw new Error('chrome DevTools ws not found: ' + chromeErr.slice(-400));
  }
  const ws = new WebSocket(wsUrl);
  await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
  let seq = 0; const pending = new Map();
  ws.onmessage = e => {
    const m = JSON.parse(e.data);
    if (m.id && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); }
  };
  const bsend = (method, params = {}) => new Promise(res => {
    const id = ++seq; pending.set(id, res);
    ws.send(JSON.stringify({ id, method, params }));
  });
  const created = await bsend('Target.createTarget',
    { url: targetPath ? `http://127.0.0.1:${port}${targetPath}` : 'about:blank' });
  const attached = await bsend('Target.attachToTarget',
    { targetId: created.result.targetId, flatten: true });
  const sessionId = attached.result.sessionId;
  const send = (method, params = {}) => new Promise(res => {
    const id = ++seq; pending.set(id, res);
    ws.send(JSON.stringify({ id, method, params, sessionId }));
  });
  async function ev(expr) {
    const m = await send('Runtime.evaluate',
      { expression: expr, awaitPromise: true, returnByValue: true });
    if (m.result?.exceptionDetails)
      throw new Error(JSON.stringify(m.result.exceptionDetails).slice(0, 600));
    return m.result?.result?.value;
  }
  async function waitFor(expr, timeout = 15000) {
    const t0 = Date.now();
    while (Date.now() - t0 < timeout) {
      try { if (await ev(expr)) return; } catch { /* 탐색 중 문서 교체 */ }
      await sleep(150);
    }
    throw new Error('waitFor timeout: ' + expr);
  }
  await send('Page.enable'); await send('Runtime.enable');
  return { port, send, ev, waitFor, close: () => { chrome.kill(); server.close(); } };
}

// 0.6.2 화면 완성도·접근성 재점검(헤드리스 크롬 모의 미리보기 렌더링, Windows 실화면 아님).
// 사전: cd ../src && npm run build:dev (prod dist에는 mock.js가 없어 미리보기가 안 됨).
// dist를 로컬로 서빙해 전 화면 × 데스크톱/모바일 × 라이트/다크 × reduced-motion을 실측하고
// 대표 캡처를 screenshots/*-062.png 로 저장한다. 실제 AI 호출·키 저장은 하지 않는다(모의).
import { spawn } from 'node:child_process';
import { writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { extname, join } from 'node:path';

const HOME = process.env.HOME;
const DIST = join(HOME, 'workspace/free-ai-hub/app/dist');
const SHOTS = join(HOME, 'workspace/free-ai-hub/app/screenshots');
const CHROME = join(HOME, '.cache/ms-playwright/chromium_headless_shell-1259/chrome-headless-shell-linux64/chrome-headless-shell');
const sleep = ms => new Promise(r => setTimeout(r, ms));
const types = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.map': 'application/json' };
const server = createServer(async (req, res) => {
  const name = (req.url === '/' ? 'index.html' : req.url.split('?')[0].slice(1)) || 'index.html';
  try {
    const body = await readFile(join(DIST, name));
    res.writeHead(200, { 'content-type': types[extname(name)] ?? 'application/octet-stream' });
    res.end(body);
  } catch { res.writeHead(404); res.end(); }
});
await new Promise(r => server.listen(0, '127.0.0.1', r));
const port = server.address().port;
const chrome = spawn(CHROME, ['--remote-debugging-port=0', '--no-sandbox', '--disable-gpu',
  '--user-data-dir=' + join(HOME, 'workspace/tmp/freeaihub-062-profile-' + process.pid),
  '--window-size=1440,1000', 'about:blank'], { stdio: ['ignore', 'pipe', 'pipe'] });
let wsUrl = ''; let chromeErr = '';
chrome.stderr.on('data', d => { chromeErr += String(d); const m = chromeErr.match(/DevTools listening on (ws:\/\/\S+)/); if (m) wsUrl = m[1]; });
for (let i = 0; i < 150 && !wsUrl; i++) await sleep(200);
if (!wsUrl) { chrome.kill(); server.close(); throw new Error('chrome DevTools ws not found: ' + chromeErr.slice(-400)); }
const ws = new WebSocket(wsUrl);
await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
let seq = 0; const pending = new Map();
ws.onmessage = e => { const m = JSON.parse(e.data); if (m.id && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); } };
const bsend = (method, params = {}) => new Promise(res => { const id = ++seq; pending.set(id, res); ws.send(JSON.stringify({ id, method, params })); });
const created = await bsend('Target.createTarget', { url: 'about:blank' });
const attached = await bsend('Target.attachToTarget', { targetId: created.result.targetId, flatten: true });
const sessionId = attached.result.sessionId;
const send = (method, params = {}) => new Promise(res => { const id = ++seq; pending.set(id, res); ws.send(JSON.stringify({ id, method, params, sessionId })); });
async function ev(expr) {
  const m = await send('Runtime.evaluate', { expression: expr, awaitPromise: true, returnByValue: true });
  if (m.result?.exceptionDetails) throw new Error(JSON.stringify(m.result.exceptionDetails).slice(0, 600));
  return m.result?.result?.value;
}
async function waitFor(expr, timeout = 15000) {
  const t0 = Date.now();
  while (Date.now() - t0 < timeout) { try { if (await ev(expr)) return; } catch { /* 탐색 중 문서 교체 */ } await sleep(150); }
  throw new Error('waitFor timeout: ' + expr);
}
await send('Page.enable'); await send('Runtime.enable');

const AUDIT = `(() => {
  const vw = document.documentElement.clientWidth;
  const vis = el => { const r = el.getBoundingClientRect(); const s = getComputedStyle(el);
    return r.width > 0 && r.height > 0 && s.visibility !== 'hidden' && s.display !== 'none'; };
  const over = [...document.querySelectorAll('body *')].filter(vis)
    .map(el => ({ el, r: el.getBoundingClientRect() }))
    .filter(({r}) => r.right > vw + 0.5 || r.left < -0.5)
    .filter(({el}) => !el.closest('.table-wrap'))  // 표는 자체 가로 스크롤 영역
    .slice(0, 8).map(({el,r}) => el.tagName.toLowerCase() + '.' + (el.className.baseVal ?? el.className ?? '') +
      ' [' + Math.round(r.left) + '..' + Math.round(r.right) + ']');
  const ids = [...document.querySelectorAll('[id]')].map(e => e.id);
  const dupIds = [...new Set(ids.filter((v,i) => ids.indexOf(v) !== i))];
  const nameOf = el => (el.getAttribute('aria-label') || el.innerText || el.value || el.title || '').trim();
  const unnamedButtons = [...document.querySelectorAll('button')].filter(vis).filter(b => !nameOf(b)).length;
  const unlabeled = [...document.querySelectorAll('input,select,textarea')].filter(vis)
    .filter(el => !(el.labels && el.labels.length) && !el.getAttribute('aria-label') && !el.getAttribute('aria-labelledby'))
    .map(el => el.id || el.type);
  const smallTargets = [...document.querySelectorAll('button,a[href],input[type=checkbox],input[type=radio],select')]
    .filter(vis).filter(el => !el.disabled)
    .map(el => ({ el, r: el.getBoundingClientRect() }))
    .filter(({r}) => r.width < 24 || r.height < 24)
    .slice(0, 8).map(({el,r}) => (el.id || el.className || el.tagName) + ' ' + Math.round(r.width) + 'x' + Math.round(r.height));
  const headings = [...document.querySelectorAll('h1,h2,h3')].filter(vis).map(h => h.tagName);
  return {
    overflowPx: document.documentElement.scrollWidth - vw,
    over, dupIds, unnamedButtons, unlabeled, smallTargets, headings: headings.join(','),
    mockBadgeVisible: (() => { const b = document.getElementById('mock-badge');
      return !!b && !b.hidden && vis(b); })(),
    bannerVisible: (() => { const b = document.getElementById('banner'); return !!b && !b.hidden && vis(b); })(),
    title: document.getElementById('page-title')?.textContent,
  };
})()`;

async function gotoScreen(screen, { width, height = 1000, scheme = 'light', reduced = false }) {
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: width < 760 });
  await send('Emulation.setEmulatedMedia', { features: [
    { name: 'prefers-color-scheme', value: scheme },
    { name: 'prefers-reduced-motion', value: reduced ? 'reduce' : 'no-preference' },
  ]});
  await send('Page.navigate', { url: `http://127.0.0.1:${port}/index.html?screen=${screen}` });
  const marker = { home: '#home-prompt', providers: '[data-card]', quota: '.quota-row,.empty',
    history: '.history-item,.empty', compare: '#compare-prompt,.empty', settings: '#set-theme', help: '#help-search' }[screen];
  await waitFor(`document.querySelector('[data-screen="${screen}"]')?.getAttribute('aria-current') === 'page' &&
    !!document.querySelector('${marker}')`);
  await sleep(400);
}
async function shot(name) {
  await ev(`window.scrollTo(0,0)`); await sleep(200);
  const s = await send('Page.captureScreenshot', { format: 'png' });
  const out = join(SHOTS, name);
  writeFileSync(out, Buffer.from(s.result.data, 'base64'));
  console.log('SHOT', out);
}

const screens = ['home', 'providers', 'quota', 'history', 'compare', 'settings', 'help'];
const results = [];
for (const width of [1440, 390, 360]) {
  for (const scheme of ['light', 'dark']) {
    for (const screen of screens) {
      await gotoScreen(screen, { width, scheme });
      const a = await ev(AUDIT);
      results.push({ width, scheme, screen, ...a });
      console.log(`AUDIT ${width} ${scheme} ${screen} overflow=${a.overflowPx} over=${JSON.stringify(a.over)} dup=${a.dupIds} unnamedBtn=${a.unnamedButtons} unlabeled=${JSON.stringify(a.unlabeled)} small=${JSON.stringify(a.smallTargets)} mockBadge=${a.mockBadgeVisible} banner=${a.bannerVisible} headings=${a.headings}`);
    }
  }
}
// reduced-motion: 스피너/막대 전이·애니메이션 실측
await gotoScreen('home', { width: 1440, scheme: 'light', reduced: true });
const rm = await ev(`(() => {
  const d = document.createElement('div'); d.className = 'spinner'; document.body.append(d);
  const b = document.createElement('div'); b.className = 'bar'; b.innerHTML = '<div style="width:50%"></div>'; document.body.append(b);
  const cs = getComputedStyle(d), bs = getComputedStyle(b.firstChild);
  const out = { spinnerAnim: cs.animationDuration + '/' + cs.animationIterationCount,
    barTransition: bs.transitionDuration, matches: matchMedia('(prefers-reduced-motion: reduce)').matches };
  d.remove(); b.remove(); return out;
})()`);
console.log('REDUCED-MOTION', JSON.stringify(rm));
// 포커스: Tab 첫 이동 = 본문 바로가기, 아웃라인 실측
await gotoScreen('home', { width: 1440, scheme: 'light' });
await ev(`document.body.focus()`);
for (const type of ['keyDown', 'keyUp'])
  await send('Input.dispatchKeyEvent', { type, key: 'Tab', code: 'Tab', windowsVirtualKeyCode: 9 });
await sleep(200);
console.log('FOCUS-TAB1', JSON.stringify(await ev(`(() => { const a = document.activeElement;
  const s = getComputedStyle(a); return { cls: a.className, text: a.textContent.trim(),
    outline: s.outlineWidth + ' ' + s.outlineStyle + ' ' + s.outlineColor, top: Math.round(a.getBoundingClientRect().top) }; })()`)));
// 내비 키보드 이동 후 포커스 보존(재렌더로 body로 떨어지지 않음)
await ev(`document.querySelector('[data-screen="providers"]').focus()`);
for (const type of ['keyDown', 'keyUp'])
  await send('Input.dispatchKeyEvent', { type, key: ' ', code: 'Space', windowsVirtualKeyCode: 32 });
await waitFor(`!!document.querySelector('[data-card]')`); await sleep(300);
console.log('FOCUS-NAV', JSON.stringify(await ev(`({ screen: document.activeElement.dataset?.screen ?? null,
  tag: document.activeElement.tagName })`)));
// 마법사: 딥링크 없이 열어 포커스·Esc·모바일 다크 캡처
await send('Emulation.setDeviceMetricsOverride', { width: 390, height: 900, deviceScaleFactor: 1, mobile: true });
await send('Emulation.setEmulatedMedia', { features: [
  { name: 'prefers-color-scheme', value: 'dark' }, { name: 'prefers-reduced-motion', value: 'reduce' }] });
await send('Page.navigate', { url: `http://127.0.0.1:${port}/index.html` });
await waitFor(`!document.getElementById('wizard-backdrop').hidden`);
await sleep(400);
console.log('WIZARD', JSON.stringify(await ev(`({ focus: document.activeElement.id,
  overflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
  audit: (${AUDIT}).over })`)));
await shot('wizard-mobile-dark-062.png');
for (const type of ['keyDown', 'keyUp'])
  await send('Input.dispatchKeyEvent', { type, key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27 });
await sleep(300);
console.log('WIZARD-ESC', JSON.stringify(await ev(`({ hidden: document.getElementById('wizard-backdrop').hidden,
  focusTag: document.activeElement.tagName })`)));

// 대표 캡처(모의 미리보기)
await gotoScreen('home', { width: 1440, scheme: 'light' }); await shot('home-desktop-light-062.png');
await gotoScreen('providers', { width: 390, height: 900, scheme: 'light' }); await shot('providers-mobile-light-062.png');
await gotoScreen('providers', { width: 360, height: 900, scheme: 'dark' }); await shot('providers-mobile-dark-062.png');
await gotoScreen('settings', { width: 1440, scheme: 'dark' }); await shot('settings-desktop-dark-062.png');
await gotoScreen('quota', { width: 390, height: 900, scheme: 'dark' }); await shot('quota-mobile-dark-062.png');
await gotoScreen('help', { width: 360, height: 900, scheme: 'light' }); await shot('help-mobile-light-062.png');

const bad = results.filter(r => r.overflowPx !== 0 || r.over.length || r.dupIds.length || r.unnamedButtons || r.unlabeled.length);
console.log('SUMMARY scenarios=' + results.length + ' bad=' + bad.length +
  ' maxOverflow=' + Math.max(...results.map(r => r.overflowPx)));
chrome.kill(); server.close();
if (bad.length) process.exitCode = 2;

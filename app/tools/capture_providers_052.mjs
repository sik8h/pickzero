// 0.5.2 업체 화면 캡처(헤드리스 크롬 모의 미리보기 렌더링, Windows 실화면 아님).
// 자동 과금 위험 배지·경고 문구와 Ollama 자동 감지(모의 결과) 표시를 확인한다.
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { SHOTS, failIf, launchCapture, sleep } from './capture_common.mjs';

const OUT = join(SHOTS, 'providers-mock-052-light.png');
const { send, ev, waitFor, close } =
  await launchCapture({ profile: '052', targetPath: '/index.html' });

await send('Emulation.setDeviceMetricsOverride', { width: 1280, height: 1000, deviceScaleFactor: 1, mobile: false });
await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'light' }] });
await waitFor(`!!document.querySelector('[data-screen="providers"]')`);
await sleep(600);
await ev(`document.querySelector('[data-wiz="skip"]')?.click()`);
await sleep(400);
await ev(`document.querySelector('[data-screen="providers"]').click()`);
await waitFor(`document.body.innerText.includes('자동 과금 위험')`);
await waitFor(`document.body.innerText.includes('Ollama 실행 중으로 감지됐습니다')`);
const checks = await ev(`({
  autoChargeBadges: document.querySelectorAll('.badge-warn').length,
  hasAutoChargeBanner: document.body.innerText.includes('자동 과금 위험:'),
  hasWarningList: document.body.innerText.includes('업체 경고:'),
  hasAutoExclude: document.body.innerText.includes('자동 전환 제외'),
  ollamaStatus: document.getElementById('ollama-detect-status')?.textContent ?? '',
  hasBillingOrLabel: document.body.innerText.includes('다음 중 하나를 확인했습니다'),
  hasCerebrasBillingLabel: document.body.innerText.includes('이 업체는 결제수단 등록이 필요합니다'),
  hasGlmExactNote: document.body.innerText.includes('Flash라고 전부 무료가 아닙니다'),
  hasCustomFreeBlockNote: document.body.innerText.includes('임의 업체/모델:free 표기는 통과하지 않습니다'),
  horizontalOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
})`);
console.log('CHECKS', JSON.stringify(checks));
failIf([
  ...(checks.autoChargeBadges > 0 ? [] : ['자동 과금 위험 배지 없음']),
  ...(checks.hasAutoChargeBanner ? [] : ['자동 과금 위험 배너 없음']),
  ...(checks.hasWarningList ? [] : ['업체 경고 목록 없음']),
  ...(checks.hasAutoExclude ? [] : ['자동 전환 제외 표기 없음']),
  ...(checks.hasBillingOrLabel ? [] : ['결제 확인 문구 없음']),
  ...(checks.hasCerebrasBillingLabel ? [] : ['Cerebras 결제 문구 없음']),
  ...(checks.hasGlmExactNote ? [] : ['GLM 정확 허용목록 문구 없음']),
  ...(checks.hasCustomFreeBlockNote ? [] : ['custom :free 차단 문구 없음']),
  ...(checks.horizontalOverflow === 0 ? [] : [`가로 넘침 ${checks.horizontalOverflow}px`]),
]);
await ev(`window.scrollTo(0,0)`);
await sleep(300);
const shot = await send('Page.captureScreenshot', { format: 'png' });
writeFileSync(OUT, Buffer.from(shot.result.data, 'base64'));
console.log('SHOT', OUT);
close();

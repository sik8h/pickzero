// 0.6.0 설정 화면 캡처(헤드리스 크롬 모의 미리보기 렌더링, Windows 실화면 아님).
// 개발자 모드 토글(백엔드 developer_mode 저장 연결)과 버전 0.6.0 표시를 확인한다.
// 데이터는 전부 모의(mock) 미리보기이며 실제 호출·저장은 하지 않는다.
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { SHOTS, failIf, launchCapture, sleep } from './capture_common.mjs';

const OUT = join(SHOTS, 'settings-mock-060-light.png');
const { send, ev, waitFor, close } =
  await launchCapture({ profile: '060', targetPath: '/index.html' });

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
failIf([
  ...(checks.hasDeveloperToggle ? [] : ['개발자 모드 토글 없음']),
  ...(checks.hasVersion060 ? [] : ['버전 0.6.0 표기 없음']),
  ...(checks.hasMockBanner ? [] : ['미리보기 모의 배너 없음']),
  ...(checks.evalNavHidden ? [] : ['개발자 모드 꺼짐인데 평가 메뉴 표시']),
  ...(checks.horizontalOverflow === 0 ? [] : [`가로 넘침 ${checks.horizontalOverflow}px`]),
]);
await ev(`window.scrollTo(0,0)`);
await sleep(300);
const shot = await send('Page.captureScreenshot', { format: 'png' });
writeFileSync(OUT, Buffer.from(shot.result.data, 'base64'));
console.log('SHOT', OUT);
close();

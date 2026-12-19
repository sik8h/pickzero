import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { SHOTS, launchCapture, sleep } from './capture_common.mjs';
const { port, send, ev, waitFor, close } = await launchCapture({ profile: 'designextra', width: 1440, height: 1000 });
async function shot(name) {
  const overflow = await ev(`document.documentElement.scrollWidth - document.documentElement.clientWidth`);
  const s = await send('Page.captureScreenshot', { format: 'png' });
  writeFileSync(join(SHOTS, name), Buffer.from(s.result.data, 'base64'));
  console.log(name, 'overflow=' + overflow);
}
await send('Page.navigate', { url: `http://127.0.0.1:${port}/index.html?screen=home` });
await waitFor(`!!document.getElementById('home-prompt')`);
await sleep(700);
await shot('home-design-empty-desktop-light.png');
// 옵션 펼침
await ev(`document.querySelector('.chat-options').open = true; document.querySelector('.chat-options').scrollIntoView()`);
await sleep(300);
await shot('home-design-options-desktop-light.png');
// 대화 상태: 모의 전송
await ev(`(()=>{window.scrollTo(0,0); const t=document.getElementById('home-prompt'); t.value='게임 밸런스 기획을 도와줘'; t.dispatchEvent(new Event('input',{bubbles:true}));})()`);
await sleep(900);
await ev(`document.getElementById('home-send').click()`);
await waitFor(`document.getElementById('home-result') && !document.getElementById('home-result').hidden && document.getElementById('home-result').textContent.length > 20`, 20000).catch(() => undefined);
await sleep(1200);
// 확인 모달이 있으면 확인
await ev(`(()=>{const b=document.getElementById('modal-ok'); if(b && !document.getElementById('modal-backdrop').hidden) b.click();})()`);
await sleep(1500);
await ev(`window.scrollTo(0,0)`);
await shot('home-design-conversation-desktop-light.png');
console.log('resultTextLen=', await ev(`document.getElementById('home-result')?.textContent.length ?? -1`));
close();

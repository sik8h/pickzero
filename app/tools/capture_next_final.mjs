import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { SHOTS, launchCapture, sleep } from './capture_common.mjs';
const { port, send, ev, waitFor, close } = await launchCapture({ profile: 'nextfinal', width: 1440, height: 1000 });
let maxOverflow = 0, bad = 0, n = 0;
for (const screen of ['home','compare','history']) {
  for (const [label,width] of [['desktop',1440],['mobile',390]]) {
    for (const scheme of ['light','dark']) {
      await send('Emulation.setDeviceMetricsOverride', { width, height: 1000, deviceScaleFactor: 1, mobile: width < 760 });
      await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: scheme }] });
      await send('Page.navigate', { url: `http://127.0.0.1:${port}/index.html?screen=${screen}` });
      await waitFor(`document.querySelector('[data-screen="${screen}"]')?.getAttribute('aria-current') === 'page'`);
      await sleep(500);
      const overflow = await ev(`document.documentElement.scrollWidth - document.documentElement.clientWidth`);
      maxOverflow = Math.max(maxOverflow, overflow); if (overflow !== 0) bad++;
      const s = await send('Page.captureScreenshot', { format: 'png' });
      writeFileSync(join(SHOTS, `${screen}-next-${label}-${scheme}.png`), Buffer.from(s.result.data, 'base64'));
      n++; console.log(screen, label, scheme, 'overflow=' + overflow);
    }
  }
}
console.log(`SUMMARY scenarios=${n} maxOverflow=${maxOverflow} bad=${bad}`);
close();

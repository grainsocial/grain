// The home-screen web app's launch images on iOS (web/static/startup), the
// last frame of the apps' launch screen (ios/Grain/GrainLaunch.swift): the
// wordmark on Grain's background, light and dark. Safari draws none itself
// and shows an `apple-touch-startup-image` only where its pixels are the
// screen's exactly, so there is one for each iPhone's screen, which
// web/src/app.html names by media query. Run after changing the wordmark or
// adding an iPhone: `cd harness && node startup-images.mjs`, then paste the
// tags it prints over app.html's and `just fmt`.
import { chromium } from '@playwright/test';
import { mkdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const web = join(dirname(fileURLToPath(import.meta.url)), '..', 'web');
const out = join(web, 'static', 'startup');

// Each iPhone's screen in CSS pixels, portrait, and its pixel ratio.
const screens = [
	[440, 956, 3], // 16 Pro Max, 17 Pro Max
	[420, 912, 3], // Air
	[402, 874, 3], // 16 Pro, 17 Pro, 17
	[430, 932, 3], // 14 Pro Max, 15 Plus, 15 Pro Max, 16 Plus
	[393, 852, 3], // 14 Pro, 15, 15 Pro, 16, 16e
	[428, 926, 3], // 12 Pro Max, 13 Pro Max, 14 Plus
	[390, 844, 3], // 12, 12 Pro, 13, 13 Pro, 14
	[375, 812, 3], // X, XS, 11 Pro, 12 mini, 13 mini
	[414, 896, 3], // XS Max, 11 Pro Max
	[414, 896, 2], // XR, 11
	[414, 736, 3], // 6 Plus to 8 Plus
	[375, 667, 2], // 6 to 8, SE (2nd and 3rd)
	[320, 568, 2] // SE (1st)
];

// web/grain.social.json's look: background and text.
const looks = {
	light: { background: '#ffffff', text: '#0d1424' },
	dark: { background: '#080b12', text: '#e2e8f0' }
};

const font = pathToFileURL(join(web, 'static', 'fonts', 'syne-latin.cfff4120.woff2'));
const page = (look) => `<!doctype html><style>
	@font-face { font-family: Syne; src: url(${font}); font-weight: 800; }
	html, body { margin: 0; height: 100%; background: ${look.background}; }
	body { display: flex; align-items: center; justify-content: center; }
	b { font: 800 64px/1 Syne; letter-spacing: -0.035em; color: ${look.text}; transform: translateY(-34px); }
</style><b>grain</b>`;

mkdirSync(out, { recursive: true });
const browser = await chromium.launch();
const tags = [];
for (const [width, height, ratio] of screens) {
	const context = await browser.newContext({
		viewport: { width, height },
		deviceScaleFactor: ratio
	});
	const tab = await context.newPage();
	for (const [name, look] of Object.entries(looks)) {
		await tab.setContent(page(look));
		await tab.evaluate(() => document.fonts.ready);
		const file = `${width * ratio}x${height * ratio}-${name}.png`;
		await tab.screenshot({ path: join(out, file) });
		tags.push(
			`<link rel="apple-touch-startup-image" media="(device-width: ${width}px) and (device-height: ${height}px) and (-webkit-device-pixel-ratio: ${ratio}) and (orientation: portrait) and (prefers-color-scheme: ${name})" href="%sveltekit.assets%/startup/${file}" />`
		);
	}
	await context.close();
}
await browser.close();
console.log(tags.join('\n'));

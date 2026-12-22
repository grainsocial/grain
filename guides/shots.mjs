// Pictures of the built site's pages, desktop light and phone dark, four to
// a sheet as a run keeps only 32 files, into shots/ or the directory given:
// `npm run build && npm run shots`.
import { mkdir, readdir } from 'node:fs/promises';
import { preview } from 'astro';
import { chromium } from 'playwright';

const out = process.argv[2] ?? 'shots';
const guides = (await readdir(new URL('src/content/guides', import.meta.url))).map((file) =>
	file.replace(/\.mdx$/, '')
);
const pages = {
	home: '/',
	...Object.fromEntries(guides.map((slug) => [slug, `/${slug}/`])),
	groups: '/groups/',
	new: '/whats-new/',
	missing: '/404.html'
};
const sides = {
	desktop: { viewport: { width: 1440, height: 900 }, colorScheme: 'light' },
	phone: { viewport: { width: 390, height: 844 }, colorScheme: 'dark' }
};

await mkdir(out, { recursive: true });
const server = await preview({ root: import.meta.dirname, server: { port: 4400 }, logLevel: 'error' });
const browser = await chromium.launch();
const SHEET = 4;
let wide = 0;
for (const [side, options] of Object.entries(sides)) {
	const context = await browser.newContext(options);
	const taken = [];
	for (const [name, path] of Object.entries(pages)) {
		const page = await context.newPage();
		page.on('pageerror', (e) => console.log(`==> ${name}: ${e.message}`));
		const answer = await page.goto(`http://localhost:4400${path}`, { waitUntil: 'networkidle' });
		if (!answer.ok()) throw new Error(`${path}: ${answer.status()}`);
		const over = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
		if (over > 0) {
			wide++;
			console.log(`==> ${name} on ${side} is ${over}px wider than the screen`);
		}
		taken.push({ name, shot: await page.screenshot({ type: 'jpeg', quality: 85, fullPage: true }) });
		await page.close();
	}
	await context.close();
	const width = Math.min(options.viewport.width, 960);
	const sheet = await browser.newPage({ viewport: { width: width * SHEET, height: 800 } });
	for (let i = 0; i < taken.length; i += SHEET) {
		const some = taken.slice(i, i + SHEET);
		const images = some.map(
			({ shot }) => `<img width="${width}" src="data:image/jpeg;base64,${shot.toString('base64')}">`
		);
		await sheet.setContent(
			`<body style="margin:0;display:flex;align-items:start">${images.join('')}</body>`
		);
		const file = `${side}-${i / SHEET + 1}.jpg`;
		await sheet.screenshot({ path: `${out}/${file}`, type: 'jpeg', quality: 85, fullPage: true });
		console.log(`==> ${file}: ${some.map(({ name }) => name).join(', ')}`);
	}
	await sheet.close();
}

// The search finds the guide by a word in its text.
const page = await browser.newPage();
await page.goto('http://localhost:4400/');
await page.getByRole('searchbox').fill('panorama');
await page.locator('#results a').first().waitFor({ timeout: 10000 });
console.log(`==> search: ${await page.locator('#results a').first().innerText()}`);

// What a link to each page shows, on one sheet.
const shares = await readdir(new URL('dist/share', import.meta.url));
await page.setViewportSize({ width: 2400, height: 800 });
await page.setContent(
	`<body style="margin:0;display:grid;grid-template-columns:repeat(4,1fr);gap:16px;background:#888">${shares.map((file) => `<img width="100%" src="http://localhost:4400/share/${file}">`).join('')}</body>`
);
await page.screenshot({ path: `${out}/share.jpg`, type: 'jpeg', quality: 85, fullPage: true });
console.log(`==> share.jpg: ${shares.length} pictures`);

await browser.close();
await server.stop();
process.exit(wide ? 1 : 0);

// Pictures of the built site's pages, desktop light and phone dark, into
// shots/ or the directory given: `npm run build && npm run shots`.
import { mkdir } from 'node:fs/promises';
import { preview } from 'astro';
import { chromium } from 'playwright';

const out = process.argv[2] ?? 'shots';
const pages = {
	home: '/',
	guide: '/share-a-gallery/',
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
let wide = 0;
for (const [side, options] of Object.entries(sides)) {
	const context = await browser.newContext(options);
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
		await page.screenshot({ path: `${out}/${name}-${side}.png`, fullPage: true });
		await page.close();
	}
	await context.close();
}

// The search finds the guide by a word in its text.
const page = await browser.newPage();
await page.goto('http://localhost:4400/');
await page.getByRole('searchbox').fill('panorama');
await page.locator('#results a').first().waitFor({ timeout: 10000 });
console.log(`==> search: ${await page.locator('#results a').first().innerText()}`);

await browser.close();
await server.stop();
process.exit(wide ? 1 : 0);

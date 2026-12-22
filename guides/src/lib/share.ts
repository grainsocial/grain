import { create, type Font } from 'fontkit';
import sharp from 'sharp';
import gift from '../../../web/static/illustrations/wrapped-gift-small.svg?raw';
import syne from '../../../web/static/fonts/syne-latin.cfff4120.woff2?inline';
import { drawings } from './drawings';
import { BLUE, INK, ORANGE, PAPER } from './palette';

/** What a link to a page shows: its title on one card, its drawing on another. */
export const SIZE = { width: 1200, height: 630 };
const CARD = { y: 28, height: 574, radius: 30 };
const WORDS = { x: 28, width: 600, pad: 44 };
const ART = { x: 642, width: 530 };

const display = (create(Buffer.from(syne.split(',')[1], 'base64')) as Font).getVariation({
	wght: 800
});
const TIGHT = -0.02;

/** `text` set in Syne as outlines, since what draws the picture has no fonts, and how wide it is. */
function set(text: string, size: number) {
	const { glyphs, positions } = display.layout(text);
	const k = size / display.unitsPerEm;
	let x = 0;
	let d = '';
	glyphs.forEach((glyph, i) => {
		d += `<path transform="translate(${x} 0)" d="${glyph.path.toSVG()}"/>`;
		x += positions[i].xAdvance + TIGHT * display.unitsPerEm;
	});
	return { width: x * k, svg: `<g transform="scale(${k} ${-k})">${d}</g>` };
}

/** `title` on as few lines as hold it, as large as its card has room for. */
function fit(title: string) {
	const width = WORDS.width - 2 * WORDS.pad;
	for (let size = 80; ; size -= 2) {
		const lines: string[] = [];
		for (const word of title.split(' ')) {
			const longer = lines.length ? `${lines.at(-1)} ${word}` : word;
			if (lines.length && set(longer, size).width <= width) lines[lines.length - 1] = longer;
			else lines.push(word);
		}
		const fits = lines.length <= 5 && lines.every((line) => set(`${line}.`, size).width <= width);
		if (fits || size <= 40) return { size, lines };
	}
}

const words = (title: string) => {
	const { size, lines } = fit(title);
	const x = WORDS.x + WORDS.pad;
	const bottom = CARD.y + CARD.height - WORDS.pad - size * 0.18;
	const placed = lines.map((line, i) => {
		const y = bottom - (lines.length - 1 - i) * size;
		return `<g transform="translate(${x} ${y})">${set(line, size).svg}</g>`;
	});
	const end = set(lines.at(-1)!, size).width;
	const mark = set('grain ', 34);
	const top = CARD.y + WORDS.pad + 26;
	return `<g fill="${PAPER}">${placed.join('')}<g transform="translate(${x} ${top})">${mark.svg}</g></g>
<g fill="${ORANGE}" transform="translate(${x + end} ${bottom})">${set('.', size).svg}</g>
<g fill="#85a1ff" transform="translate(${x + mark.width} ${top})">${set('guides', 34).svg}</g>`;
};

/** The app's illustration of Grain Wrapped, less its rounded corners. */
const wrapped = `<svg x="${ART.x}" y="${CARD.y}" width="${ART.width}" height="${CARD.height}" viewBox="8 0 184 199">${gift}</svg>`;
const BOX = 440;
const drawn = (drawing: string) =>
	`<g filter="url(#cut)"><g transform="translate(${ART.x + (ART.width - BOX) / 2} ${CARD.y + (CARD.height - BOX) / 2}) scale(${BOX / 200})" stroke="${BLUE}" stroke-width="3" stroke-linejoin="round" paint-order="stroke">${drawing}</g></g>`;

/** The picture for the page `slug`, titled `title`. One with no drawing of its own has the groups'. */
export async function share(slug: string, title: string) {
	const art = slug === 'whats-new' ? wrapped : drawn(drawings[slug] ?? drawings.groups);
	const card = (x: number, width: number, fill: string) =>
		`<rect x="${x}" y="${CARD.y}" width="${width}" height="${CARD.height}" rx="${CARD.radius}" fill="${fill}"/>`;
	const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${SIZE.width}" height="${SIZE.height}"><defs>
<filter id="cut" x="-5%" y="-5%" width="110%" height="110%">
<feTurbulence type="fractalNoise" baseFrequency="0.017" numOctaves="2" seed="7" result="a"/>
<feDisplacementMap in="SourceGraphic" in2="a" scale="8" xChannelSelector="R" yChannelSelector="G" result="b"/>
<feTurbulence type="fractalNoise" baseFrequency="0.35" numOctaves="1" seed="2" result="c"/>
<feDisplacementMap in="b" in2="c" scale="3" xChannelSelector="G" yChannelSelector="R"/>
</filter>
<filter id="speck" x="0" y="0" width="100%" height="100%"><feTurbulence type="fractalNoise" baseFrequency=".9" numOctaves="2" seed="5"/><feColorMatrix type="matrix" values="0 0 0 0 0  0 0 0 0 0  0 0 0 0 0  0 0 0 -1.4 1"/></filter>
<clipPath id="art">${card(ART.x, ART.width, BLUE)}</clipPath>
</defs>
<rect width="100%" height="100%" fill="${PAPER}"/>
${card(WORDS.x, WORDS.width, INK)}${words(title)}
<g clip-path="url(#art)">${card(ART.x, ART.width, BLUE)}${art}
<rect x="${ART.x}" y="${CARD.y}" width="${ART.width}" height="${CARD.height}" filter="url(#speck)" opacity=".1"/></g>
</svg>`;
	return sharp(Buffer.from(svg)).jpeg({ quality: 88, chromaSubsampling: '4:4:4' }).toBuffer();
}

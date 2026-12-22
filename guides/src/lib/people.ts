import { BLUE, INK, ORANGE, PAPER, PERIWINKLE, PINK } from './palette';

/**
 * The people in the drawings (drawings.ts): the cast of the close friends
 * launch video. Flat skin, hair and top, and a `style` that names the hair, so
 * no two have the same outline.
 */
const LINE = '#2f3fc4';

export interface Person {
	skin: string;
	hair: string;
	top: string;
	style: 'curls' | 'ponytail' | 'beanie' | 'quiff' | 'puffs';
	stripes?: string;
	cheeks?: boolean;
	glasses?: boolean;
	wink?: boolean;
}

export const cast = {
	you: { skin: '#c68a5c', hair: INK, top: PINK, style: 'curls', glasses: true },
	mia: { skin: '#fadcc8', hair: ORANGE, top: BLUE, style: 'ponytail', cheeks: true },
	leo: { skin: '#f0bf93', hair: '#6b4130', top: ORANGE, style: 'beanie' },
	sam: { skin: '#f6cfa8', hair: PINK, top: PAPER, style: 'quiff', stripes: BLUE, wink: true },
	ava: { skin: '#8f5b3e', hair: INK, top: BLUE, style: 'puffs', cheeks: true }
} satisfies Record<string, Person>;

const EDGE = `stroke="${LINE}" stroke-width=".1" stroke-linejoin="round"`;
const PEN = `fill="none" stroke="${INK}" stroke-width=".1" stroke-linecap="round"`;
const BODY =
	'M-2.15 5V2.9C-2.15 1.75 -1.35 1.38 -.5 1.3H.5C1.35 1.38 2.15 1.75 2.15 2.9V5Z';
const STRIPES = [0, 1, 2, 3, 4, 5, 6, 7, 8].map((i) => `M-2.3 ${1.74 + i * 0.38}H2.3`).join('');
const SMILE = `<path d="M-.2 .42Q0 .6 .2 .42" ${PEN}/>`;
const SIDES = [-1, 1];

/** What is behind the head, and what is over the face, for each style of hair. */
const HAIR: Record<Person['style'], (p: Person) => { back?: string; front: string }> = {
	/** A mop of curls: a cloud behind the head, a curly fringe before it. */
	curls: ({ hair }) => ({
		back: Array.from({ length: 9 }, (_, i) => {
			const turn = Math.PI * (0.95 + (i / 8) * 1.1);
			return `<circle cx="${(Math.cos(turn) * 1.05).toFixed(3)}" cy="${(Math.sin(turn) * 1.05).toFixed(3)}" r=".44" fill="${hair}"/>`;
		}).join(''),
		front:
			[-0.62, -0.22, 0.2, 0.6]
				.map((x, i) => `<circle cx="${x}" cy="${i % 2 ? -0.8 : -0.74}" r=".3" fill="${hair}"/>`)
				.join('') + SMILE
	}),
	/** High, swinging out to one side, the fringe swept the other way. */
	ponytail: ({ hair }) => ({
		back: `<path d="M.25 -.95C.6 -1.95 1.95 -1.8 2 -.6C2.03 .1 1.65 .6 1.95 1.1C1.25 1.1 1 .45 1.12 -.15C1.2 -.6 1 -.85 .75 -.75Z" fill="${hair}" ${EDGE}/>`,
		front: `<path d="M-1.06 -.1A1.06 1.06 0 0 1 1.06 -.1Q1 -.55 .5 -.74Q.1 -.2 -.75 -.1Q-.95 -.08 -1.06 -.1Z" fill="${hair}" ${EDGE}/><ellipse cx=".7" cy="-1" rx=".3" ry=".17" transform="rotate(38 .7 -1)" fill="${BLUE}" ${EDGE}/>${SMILE}`
	}),
	/** A bobble hat pulled low, over a full beard. */
	beanie: ({ hair, skin }) => ({
		front: `<path d="M-1.05 -.15C-1.12 .7 -.62 1.2 0 1.2C.62 1.2 1.12 .7 1.05 -.15Q.95 .42 .5 .42Q.25 .3 0 .36Q-.25 .3 -.5 .42Q-.95 .42 -1.05 -.15Z" fill="${hair}" ${EDGE}/><circle cy="-1.58" r=".3" fill="${ORANGE}" ${EDGE}/><path d="M-1.1 -.3C-1.2 -1.85 1.2 -1.85 1.1 -.3Z" fill="${BLUE}" ${EDGE}/><rect x="-1.2" y="-.66" width="2.4" height=".46" rx=".2" fill="${PERIWINKLE}" ${EDGE}/><ellipse cy=".66" rx=".36" ry=".23" fill="${skin}"/><path d="M-.19 .61Q0 .78 .19 .61" ${PEN}/>`
	}),
	/** Cropped at the sides, a tall wave on top; and a hoop. */
	quiff: ({ hair }) => ({
		front: `<path d="M-1.04 -.05L-1.06 -.45C-1.2 -1.2 -.7 -1.8 .2 -1.8C.95 -1.8 1.5 -1.45 1.5 -.95C1.2 -1.15 .95 -1.1 .9 -.85C1 -.7 1.05 -.4 1.04 -.05C.95 -.3 .85 -.5 .7 -.62C.2 -.45 -.4 -.5 -.8 -.7C-.92 -.5 -1 -.3 -1.04 -.05Z" fill="${hair}" ${EDGE}/><circle cx="-1.05" cy=".42" r=".15" fill="none" stroke="${ORANGE}" stroke-width=".1"/>${SMILE}`
	}),
	/** Two puffs up high, parted in the middle; and hoops. */
	puffs: ({ hair }) => ({
		back: SIDES.map((s) => `<circle cx="${s * 0.98}" cy="-.95" r=".62" fill="${hair}"/>`).join(''),
		front: `<path d="M-1.05 -.15A1.06 1.06 0 0 1 1.05 -.15Q.7 -.62 0 -.68Q-.7 -.62 -1.05 -.15Z" fill="${hair}"/>${SIDES.map((s) => `<circle cx="${s * 1.05}" cy=".5" r=".2" fill="none" stroke="${PAPER}" stroke-width=".11"/>`).join('')}${SMILE}`
	})
};

let clips = 0;

/** `p`'s head and shoulders, the middle of their head at `x`,`y` and it `size` in radius. */
export function person(p: Person, x: number, y: number, size: number) {
	const { back = '', front } = HAIR[p.style](p);
	const eyeY = p.style === 'beanie' ? 0.02 : 0.08;
	const eyes = SIDES.map((s) =>
		p.wink && s > 0
			? `<path d="M.24 ${eyeY + 0.04}Q.36 ${eyeY - 0.12} .48 ${eyeY + 0.04}" ${PEN}/>`
			: `<circle cx="${s * 0.36}" cy="${eyeY}" r=".09" fill="${INK}"/>`
	).join('');
	const ears = SIDES.map(
		(s) => `<circle cx="${s}" cy=".12" r=".2" fill="${p.skin}" ${EDGE}/>`
	).join('');
	const cheeks = SIDES.map(
		(s) => `<circle cx="${s * 0.62}" cy=".36" r=".17" fill="${PINK}" opacity=".8"/>`
	).join('');
	const clip = `top${clips++}`;
	const stripes = `<clipPath id="${clip}"><path d="${BODY}"/></clipPath><path d="${STRIPES}" stroke="${p.stripes}" stroke-width=".17" clip-path="url(#${clip})"/><path d="${BODY}" fill="none" ${EDGE}/>`;
	const glasses =
		SIDES.map(
			(s) =>
				`<circle cx="${s * 0.4}" cy="${eyeY}" r=".3" fill="#fff" fill-opacity=".3" stroke="${INK}" stroke-width=".09"/>`
		).join('') + `<path d="M-.1 ${eyeY - 0.03}Q0 ${eyeY - 0.1} .1 ${eyeY - 0.03}" ${PEN}/>`;
	return `<g transform="translate(${x} ${y}) scale(${size})" stroke="none" paint-order="normal">${back}${ears}<path d="${BODY}" fill="${p.top}" ${EDGE}/>${p.stripes ? stripes : ''}<path d="M-.36 .7V1.3Q0 1.72 .36 1.3V.7Z" fill="${p.skin}" ${EDGE}/><circle r="1" fill="${p.skin}" ${EDGE}/>${p.cheeks ? cheeks : ''}${eyes}${front}${p.glasses ? glasses : ''}</g>`;
}

/** `people` in a round picture of radius `r`, its middle at 0,0: one, or as many as are given. */
export function portrait(back: string, r: number, ...people: string[]) {
	const clip = `face${clips++}`;
	return `<circle r="${r * 1.2}" fill="${PAPER}"/><circle r="${r}" fill="${back}"/><clipPath id="${clip}"><circle r="${r}"/></clipPath><g clip-path="url(#${clip})">${people.join('')}</g>`;
}

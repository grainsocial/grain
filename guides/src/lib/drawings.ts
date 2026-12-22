import { BLUSH, GREEN, INK, MINT, ORANGE, PAPER, PERIWINKLE, PINK } from './palette';
import { cast, person, portrait } from './people';

/**
 * A drawing for each page's share picture (share.ts), in the style of
 * Grain's illustrations (web/static/illustrations): flat shapes cut from ink,
 * paper and orange on Grain's blue. Each is drawn in a box of 200 by 200, with
 * some 20 to spare at the sides and 30 above and below, where people run off
 * the card.
 */
const at = (x: number, y: number, size: number, turn: number, shapes: string) =>
	`<g transform="translate(${x} ${y}) rotate(${turn}) scale(${size})">${shapes}</g>`;
const dot = (x: number, y: number, r: number, fill: string) =>
	`<circle cx="${x}" cy="${y}" r="${r}" fill="${fill}"/>`;
const box = (x: number, y: number, w: number, h: number, r: number, fill: string) =>
	`<rect x="${x}" y="${y}" width="${w}" height="${h}" rx="${r}" fill="${fill}"/>`;
const shape = (d: string, fill: string) => `<path d="${d}" fill="${fill}"/>`;
/** A line with the blue edge every shape has. */
const line = (d: string, color: string, width: number) =>
	`<g fill="none" stroke-linecap="round"><path d="${d}" stroke-width="${width + 3}"/><path d="${d}" stroke="${color}" stroke-width="${width}"/></g>`;

/** A print, its middle at 0,0: mountains under a sun. */
const print = (sky = INK, hills = PAPER) =>
	box(-50, -40, 100, 80, 4, PAPER) +
	box(-42, -32, 84, 64, 1, sky) +
	dot(-20, -12, 9, sky === ORANGE ? PAPER : ORANGE) +
	shape('M-42,32 L-42,22 L-14,-2 L2,14 L20,-14 L42,16 L42,32Z', hills);
const camera = (body: string, trim: string, glass: string) =>
	box(-26, -44, 34, 18, 4, body) +
	box(-56, -32, 112, 72, 10, body) +
	dot(0, 4, 28, trim) +
	dot(0, 4, 18, glass) +
	box(34, -24, 13, 9, 2, trim);
const pin = (fill: string, hole: string) =>
	shape('M0,64 C-10,38 -42,18 -42,-14 A42,42 0 0 1 42,-14 C42,18 10,38 0,64Z', fill) +
	dot(0, -14, 16, hole);
const bubble = (fill: string) =>
	shape(
		'M-44,-36 H44 Q58,-36 58,-22 V16 Q58,30 44,30 H-10 L-34,52 L-30,30 H-44 Q-58,30 -58,16 V-22 Q-58,-36 -44,-36Z',
		fill
	);
/** A folded map, its middle at 0,0. */
const map =
	shape('M-78,-44 L-26,-58 L-26,46 L-78,60Z', PAPER) +
	shape('M-26,-58 L26,-44 L26,60 L-26,46Z', INK) +
	shape('M26,-44 L78,-58 L78,46 L26,60Z', PAPER);

export const drawings: Record<string, string> = {
	'share-a-gallery':
		at(78, 78, 1, -16, print(ORANGE, INK)) +
		at(120, 88, 1, 9, print(INK, ORANGE)) +
		at(98, 128, 1.1, -4, print()),
	'alt-text':
		at(92, 82, 1.35, -5, print()) +
		at(122, 146, 0.95, 4, bubble(ORANGE)) +
		at(122, 146, 0.95, 4, line('M-38,-14 H36', INK, 8) + line('M-38,8 H12', INK, 8)),
	'add-a-place':
		at(100, 146, 1, 0, `<ellipse rx="82" ry="34" fill="${PAPER}"/><ellipse rx="42" ry="16" fill="${INK}"/>`) +
		at(100, 80, 1.15, 0, pin(ORANGE, INK)),
	'camera-settings':
		at(100, 78, 1.35, -5, camera(INK, PAPER, ORANGE)) +
		at(100, 164, 1, -2, box(-74, -16, 148, 32, 16, PAPER)) +
		at(100, 164, 1, -2, line('M-54,0 H54', INK, 6) + dot(18, 0, 13, ORANGE)),
	'post-to-bluesky':
		shape('M92,96 C60,18 2,22 10,74 C16,108 56,112 92,104Z', ORANGE) +
		shape('M108,96 C140,18 198,22 190,74 C184,108 144,112 108,104Z', ORANGE) +
		shape('M92,108 C52,108 26,130 40,158 C56,184 88,152 96,118Z', PAPER) +
		shape('M108,108 C148,108 174,130 160,158 C144,184 112,152 104,118Z', PAPER) +
		at(100, 104, 0.78, -4, print()),
	'share-a-story':
		at(
			100,
			100,
			1,
			-6,
			box(-50, -84, 100, 168, 16, PAPER) +
				box(-41, -75, 82, 150, 9, INK) +
				line('M-31,-64 H-10', ORANGE, 5) +
				line('M0,-64 H8', PAPER, 5) +
				line('M18,-64 H31', PAPER, 5) +
				dot(16, -22, 15, ORANGE) +
				shape('M-41,66 L-41,34 L-12,2 L6,24 L22,6 L41,30 L41,66 Q41,75 32,75 H-32 Q-41,75 -41,66Z', PAPER)
		),
	explore: at(
		100,
		100,
		1,
		-8,
		dot(0, 0, 82, PAPER) +
			dot(0, 0, 66, INK) +
			[0, 90, 180, 270].map((turn) => at(0, 0, 1, turn, box(-3, -60, 6, 13, 3, PAPER))).join('') +
			at(0, 0, 1, 40, shape('M-15,0 L0,-50 L15,0Z', ORANGE) + shape('M-15,0 L0,50 L15,0Z', PAPER)) +
			dot(0, 0, 7, INK)
	),
	'pin-feeds':
		at(92, 124, 1, -7, box(-72, -50, 144, 104, 12, PAPER)) +
		at(92, 124, 1, -7, line('M-50,8 H50', INK, 8) + line('M-50,30 H18', INK, 8)) +
		at(
			118,
			74,
			1,
			24,
			shape('M-4,30 H4 L0,68Z', INK) +
				shape('M-32,30 Q-32,8 -14,4 L-10,-30 H10 L14,4 Q32,8 32,30Z', ORANGE) +
				box(-22, -44, 44, 16, 6, ORANGE)
		),
	'browse-by-camera':
		at(58, 58, 0.72, -5, camera(INK, PAPER, INK)) +
		at(144, 64, 0.72, 5, camera(PAPER, INK, PAPER)) +
		at(56, 140, 0.72, 4, camera(PAPER, INK, PAPER)) +
		at(142, 146, 0.72, -5, camera(ORANGE, INK, ORANGE)),
	'browse-by-place':
		at(100, 116, 1.12, -3, map) +
		at(54, 80, 0.52, 0, pin(ORANGE, INK)) +
		at(102, 100, 0.62, 0, pin(ORANGE, INK)) +
		at(152, 66, 0.52, 0, pin(ORANGE, INK)),
	'follow-a-hashtag': at(
		100,
		100,
		1,
		-6,
		at(-24, 0, 1, 10, box(-12, -78, 24, 156, 10, PAPER)) +
			at(28, 0, 1, 10, box(-12, -78, 24, 156, 10, ORANGE)) +
			box(-74, -38, 148, 24, 10, INK) +
			box(-78, 16, 148, 24, 10, INK)
	),
	'who-can-message-you':
		at(128, 66, 1.05, 4, `<g transform="scale(-1 1)">${bubble(ORANGE)}</g>`) +
		at(82, 122, 1.22, -4, bubble(PAPER) + dot(-26, -3, 8, INK) + dot(0, -3, 8, INK) + dot(26, -3, 8, INK)),
	'mute-or-block':
		person({ ...cast.sam, wink: false }, 86, 106, 45) +
		at(
			156,
			156,
			1,
			0,
			dot(0, 0, 40, ORANGE) + `<g transform="rotate(45)">${box(-28, -8, 56, 16, 5, INK)}</g>`
		),
	'start-a-group':
		person({ ...cast.ava, top: PINK }, 26, 96, 34) +
		person(cast.sam, 172, 96, 34) +
		person(cast.leo, 100, 134, 38) +
		at(162, 184, 1, 0, dot(0, 0, 29, PAPER) + line('M0,-12 V12 M-12,0 H12', INK, 8)),
	'what-is-public':
		at(
			100,
			104,
			1,
			-5,
			shape('M-88,0 Q0,-94 88,0 Q0,94 -88,0Z', PAPER) + dot(0, 0, 39, INK) + dot(0, 0, 18, ORANGE)
		) + at(100, 104, 1, -5, line('M-52,-58 L-62,-76 M0,-70 V-90 M52,-58 L62,-76', INK, 9)),
	'private-account': at(
		100,
		104,
		1,
		-6,
		shape(
			'M-46,-10 V-40 A46,46 0 0 1 46,-40 V-10 H26 V-40 A26,26 0 0 0 -26,-40 V-10Z',
			PAPER
		) +
			box(-64, -20, 128, 100, 16, ORANGE) +
			dot(0, 20, 14, INK) +
			shape('M-7,26 H7 L11,54 H-11Z', INK)
	),
	'turn-off-location':
		at(100, 100, 1.45, 0, pin(PAPER, ORANGE)) + at(100, 96, 1, -45, box(-94, -10, 188, 20, 8, INK)),
	'content-filters': at(
		100,
		102,
		1.6,
		-4,
		print() +
			shape('M-42,-32 H8 C0,-10 2,10 -4,32 H-42Z', ORANGE) +
			line('M-28,-30 C-30,-8 -30,10 -31,30 M-10,-30 C-14,-8 -14,10 -18,30', INK, 2.5)
	),
	'report-something':
		at(100, 178, 1, 0, `<ellipse rx="54" ry="12" fill="${INK}"/>`) +
		at(
			62,
			100,
			1,
			0,
			shape('M0,-72 C34,-92 56,-50 110,-68 L98,-28 L110,14 C60,32 34,-8 0,12Z', ORANGE) +
				box(-8, -84, 15, 164, 6, PAPER)
		),
	'delete-your-account':
		at(104, 42, 0.62, 14, print()) +
		shape('M46,92 H154 L144,184 Q143,190 136,190 H64 Q57,190 56,184Z', PAPER) +
		line('M78,112 L82,170 M100,112 V170 M122,112 L118,170', INK, 8) +
		box(36, 76, 128, 20, 8, ORANGE),
	'sign-in': at(
		100,
		100,
		1,
		-40,
		shape('M-6,-11 H86 V22 H68 V11 H56 V26 H38 V11 H-6Z', ORANGE) +
			dot(-42, 0, 44, ORANGE) +
			dot(-54, 0, 15, INK)
	),
	'atmosphere-account':
		`<g fill="none"><ellipse cx="100" cy="100" rx="84" ry="84" stroke="${PAPER}" stroke-width="6"/></g>` +
		at(100, 100, 1, -4, portrait(PERIWINKLE, 46, person(cast.you, 0, -5, 20))) +
		at(38, 44, 1, 0, dot(0, 0, 24, INK) + dot(0, 0, 9, PAPER)) +
		at(172, 62, 1, 0, dot(0, 0, 20, ORANGE) + box(-8, -8, 16, 16, 3, INK)) +
		at(134, 176, 1, 0, dot(0, 0, 22, PAPER) + shape('M-9,8 L0,-10 L9,8Z', INK)),
	'edit-your-profile':
		at(88, 92, 1, -4, portrait(ORANGE, 66, person(cast.ava, 0, -5, 29))) +
		at(
			146,
			142,
			1,
			42,
			box(-13, -62, 26, 14, 5, INK) +
				box(-13, -46, 26, 76, 0, PAPER) +
				shape('M-13,30 H13 L0,58Z', ORANGE) +
				shape('M-5,47 H5 L0,58Z', INK)
		),
	'choose-notifications':
		at(
			98,
			100,
			1,
			-8,
			dot(0, 62, 17, INK) +
				dot(0, -72, 11, PAPER) +
				shape('M0,-70 C44,-70 50,-34 52,0 C54,26 60,36 72,54 H-72 C-60,36 -54,26 -52,0 C-50,-34 -44,-70 0,-70Z', ORANGE) +
				box(-78, 42, 156, 20, 9, PAPER)
		) + at(150, 58, 1, 0, dot(0, 0, 26, INK) + dot(0, 0, 9, PAPER)),
	'switch-accounts':
		at(64, 72, 1, -4, portrait(BLUSH, 47, person(cast.mia, -4, -5, 20))) +
		at(138, 132, 1, 4, portrait(MINT, 47, person(cast.leo, 0, 1, 20))) +
		line('M132,38 Q164,36 166,60', PAPER, 9) +
		shape('M148,58 H184 L166,82Z', PAPER) +
		line('M68,168 Q36,168 34,146', PAPER, 9) +
		shape('M16,148 H52 L34,124Z', PAPER),
	'close-friends':
		at(
			98,
			98,
			1,
			-4,
			dot(0, 0, 90, GREEN) +
				portrait(
					BLUSH,
					64,
					person(cast.sam, 28, -8, 26),
					person({ ...cast.ava, top: ORANGE }, -23, 8, 27)
				)
		) +
		at(
			164,
			160,
			1,
			0,
			dot(0, 0, 32, GREEN) +
				shape(
					'M0,-20 L5.9,-8.1 L19,-6.2 L9.5,3.1 L11.8,16.2 L0,10 L-11.8,16.2 L-9.5,3.1 L-19,-6.2 L-5.9,-8.1Z',
					PAPER
				)
		),
	/** The groups page's, and a guide's until it has its own. */
	groups:
		person(cast.mia, 4, 26, 27) +
		person({ ...cast.leo, skin: '#8f5b3e', hair: INK, top: PAPER }, 98, 26, 27) +
		person({ ...cast.sam, skin: '#c68a5c', hair: INK, wink: false }, 192, 26, 27) +
		person({ ...cast.ava, top: ORANGE }, 50, 104, 30) +
		person(cast.you, 150, 104, 30) +
		person(cast.leo, 0, 182, 33) +
		person(cast.sam, 100, 182, 33) +
		person(
			{ ...cast.mia, skin: '#c68a5c', hair: INK, top: PAPER, stripes: ORANGE },
			198,
			182,
			33
		),
	/** The home page's: one photographer, up close. */
	home:
		person({ ...cast.ava, top: ORANGE }, 100, 82, 52) +
		at(100, 192, 1.05, -4, camera(INK, PAPER, PERIWINKLE)) +
		`<g fill="${cast.ava.skin}"><ellipse cx="40" cy="204" rx="15" ry="21"/><ellipse cx="160" cy="196" rx="15" ry="21"/></g>`
};

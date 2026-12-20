import gift from '../../../web/static/illustrations/wrapped-gift-small.webp';
import shoots from '../../../web/static/illustrations/groups-shoots.webp';

/** Grain's illustrations, as the app has them. */
export const pictures = { gift, shoots };

const photo = (signed: string, cid: string) =>
	`https://cdn.grain.social/${signed}/feed_fullsize/plain/did:plc:bcgltzqazw5tb6k2g3ttenbj/${cid}`;

/** The first photos of @chadtmiller.com's "TMB Day 6: La Fouly to Col de la Forclaz", from Grain's CDN. */
export const photos = [
	photo(
		'nBFktG3G0NtpWDeP7ur-zD7Y3yr2UmvMigPB_N59BVE',
		'bafkreid3ucweefhwuolulr3d3ibqhbp4i2kiqyz5egkunksgxmgqwjk5wy'
	),
	photo(
		'SBhrJllpSsvPr1k-FV6V8rVrzQqwIJQSwhXIaoIvuzA',
		'bafkreif6533bwyqnd7ughu4rbwbmfdffbhf33apohusqzn52euhd5qogbq'
	),
	photo(
		'mOP9BeSc2Eb3wcbjHfOUyy7z6zKg5wjUJp2ppolIj3k',
		'bafkreic7xymsu3b3iwq7ftowpyxdv7g3wf6nys4j5tkm3vyx33ndff5hzu'
	)
];

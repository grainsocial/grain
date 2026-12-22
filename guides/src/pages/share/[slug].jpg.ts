import { getCollection } from 'astro:content';
import type { APIRoute } from 'astro';
import { share } from '../../lib/share';
import { appWord } from '../../lib/words';

/** Each page's share picture, which Base.astro names by the page's `share`. */
export async function getStaticPaths() {
	const pages = {
		home: 'Learn your way around Grain',
		groups: appWord('groups.howGroupsWork.value'),
		'whats-new': "What's new on Grain",
		...Object.fromEntries((await getCollection('guides')).map(({ id, data }) => [id, data.title]))
	};
	return Object.entries(pages).map(([slug, title]) => ({ params: { slug }, props: { title } }));
}

export const GET: APIRoute = async ({ params, props }) =>
	new Response(new Uint8Array(await share(params.slug!, props.title)), {
		headers: { 'content-type': 'image/jpeg' }
	});

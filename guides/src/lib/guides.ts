import { getCollection } from 'astro:content';
import { TOPICS, type Topic } from './site';
import { appWord } from './words';

export type Listed = { title: string; href: string; topic: Topic; order: number };

/** The topics that have guides, each with its own in order. The groups page is one. */
export async function topics() {
	const listed: Listed[] = (await getCollection('guides')).map(({ id, data }) => ({
		title: data.title,
		href: `/${id}/`,
		topic: data.topic,
		order: data.order
	}));
	listed.push({
		title: appWord('groups.howGroupsWork.value'),
		href: '/groups/',
		topic: 'people',
		order: 1
	});
	return Object.entries(TOPICS)
		.map(([topic, name]) => ({
			name,
			guides: listed.filter((g) => g.topic === topic).sort((a, b) => a.order - b.order)
		}))
		.filter(({ guides }) => guides.length);
}

/** What's new, the latest first. */
export async function news() {
	return (await getCollection('news')).sort(
		(a, b) => +b.data.date - +a.data.date || a.id.localeCompare(b.id)
	);
}

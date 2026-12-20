import { defineCollection } from 'astro:content';
import { glob } from 'astro/loaders';
import { z } from 'astro/zod';
import { TOPICS, type Topic } from './lib/site';

const guides = defineCollection({
	loader: glob({ pattern: '*.mdx', base: './src/content/guides' }),
	schema: z.object({
		title: z.string(),
		description: z.string(),
		topic: z.enum(Object.keys(TOPICS) as [Topic, ...Topic[]]),
		order: z.number(),
		try: z.string().optional()
	})
});

const news = defineCollection({
	loader: glob({ pattern: '*.md', base: './src/content/news' }),
	schema: z.object({
		title: z.string(),
		description: z.string(),
		date: z.coerce.date(),
		picture: z.enum(['shoots', 'gift']),
		/** A path on this site, or an address. */
		link: z.string(),
		label: z.string()
	})
});

export const collections = { guides, news };

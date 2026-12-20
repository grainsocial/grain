import mdx from '@astrojs/mdx';
import { defineConfig } from 'astro/config';

export default defineConfig({
	site: 'https://guides.grain.social',
	integrations: [mdx()],
	// Keep the space between inline elements, as between a word and its link.
	compressHTML: true,
	// The app's words, colors, fonts and illustrations are read from ../web.
	vite: { server: { fs: { allow: ['..'] } } }
});

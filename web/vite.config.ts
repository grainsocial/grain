/// <reference types="node" />
import adapter from '@sveltejs/adapter-node';
import { sveltekit } from '@sveltejs/kit/vite';
import { defineConfig } from 'vite';

// grain.social's web: a SvelteKit app that draws Grain's app file
// (grain.social.json) with HUD's shell, @hud/shell, which draws its frame
// and screens with @hud/renderer, every screen rendered on the server from
// what HUD's tools answer, then hydrated. The shell, the renderer and HUD's
// web/shared, @hud/shared, are packages from HUD's registry (.npmrc), which
// SvelteKit bundles as it does any package exporting Svelte.
//
// In production HUD is the front door: it answers its own paths (/mcp,
// /oauth, /.well-known/oauth-*, /xrpc, /blob, /icon, ...) and hands every other
// request to this app (its HUD_WEB), compressing what it answers. Under
// `vite dev` this server is the front door instead, and hands HUD's paths
// to the HUD at HUD_INTERNAL_URL, as HUD would answer them itself.

const hud = (process.env.HUD_INTERNAL_URL ?? 'http://localhost:8787').replace(/\/$/, '');

/** HUD's own paths, which it answers before handing a request to this app: of /.well-known, only its OAuth metadata (oauth-*), the rest (the apps' links) this app's. */
const HUD_PATHS = [
	'/mcp',
	'/oauth',
	'/.well-known/oauth-[^/]*',
	'/xrpc',
	'/blob',
	'/icon',
	'/workspace',
	'/terms',
	'/privacy',
	'/guidelines'
];

export default defineConfig({
	plugins: [
		sveltekit({
			compilerOptions: { runes: true },
			adapter: adapter(),
			// One small stylesheet: it comes with each page, so the first paint asks for nothing more.
			inlineStyleThreshold: 64 * 1024,
			// A tab open across a deploy learns of it within a minute (and as it
			// is focused again), and its next move loads the page anew
			// (Shell.svelte), from the new build.
			version: { pollInterval: 60_000 }
		})
	],
	build: {
		cssTarget: ['chrome123', 'edge123', 'firefox120', 'safari17.5']
	},
	server: {
		port: Number(process.env.PORT ?? 5191),
		// A quick tunnel (`cloudflared tunnel --url`) in front, for sign-in on a
		// public https origin (PUBLIC_ORIGIN): its host reaches this server too;
		// and portless's names under localtest.me, as harness/groups.mjs serves it.
		allowedHosts: ['.trycloudflare.com', '.localtest.me'],
		proxy: Object.fromEntries(
			HUD_PATHS.map((path) => [`^${path.replace('.', '\\.')}(/|$)`, { target: hud, xfwd: true }])
		)
	}
});

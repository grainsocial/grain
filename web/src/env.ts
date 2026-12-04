import { defineEnvVars } from '@sveltejs/kit/env';

/** A URL's origin with no trailing slash, or the fallback where none is set. */
const origin = (name: string, fallback?: string) => (value: string | undefined) => {
	const given = value || fallback;
	if (!given) throw new Error(`${name} must be set`);
	const url = new URL(given);
	if (url.protocol !== 'https:' && url.protocol !== 'http:')
		throw new Error(`${name} must be an http or https URL`);
	return url.origin + url.pathname.replace(/\/$/, '');
};

export const variables = defineEnvVars({
	GRAIN_COMMIT: {
		description:
			'The commit this server was built from, as `/_status` says it: the image sets it from its `GRAIN_COMMIT` build argument. Unset, `/_status` says null.',
		schema: (value) => value || null
	},
	HUD_INTERNAL_URL: {
		description:
			"HUD as this server reaches it, for /mcp, /oauth's token and revocation endpoints, and the uploads it carries: on the box, `http://hud-grain:8787`.",
		schema: origin('HUD_INTERNAL_URL', 'http://localhost:8787')
	},
	PUBLIC_ORIGIN: {
		description:
			"Where people open the app, HUD's public origin, which fronts this server: `https://grain.social`. Its canonical URLs, sitemap and OAuth client ID are under it.",
		schema: origin('PUBLIC_ORIGIN', 'http://localhost:5191')
	},
	SESSION_SECRET: {
		description:
			'The secret the session cookies are sealed with (AES-256-GCM, its key derived by HKDF): at least 32 random bytes, as text. Changing it signs everyone out.',
		schema: (value) => {
			if (value === undefined || value === '') return null;
			if (value.length < 32) throw new Error('SESSION_SECRET must be at least 32 characters');
			return value;
		}
	},
	TURNSTILE_SITE_KEY: {
		description:
			"The site key of the Cloudflare Turnstile widget on /groups/start, the page that sends people to Grain's group host to start a group: grain-serve verifies its tokens with the widget's secret (`TURNSTILE_SECRET`, docs/groups.md). Unset, the page says starting a group from Grain isn't open here.",
		schema: (value) => value || null
	}
});

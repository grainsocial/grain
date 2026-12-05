import { PUBLIC_ORIGIN } from '$app/env/private';

/** What crawlers may read: every public page, not the server's own paths nor HUD's, nor what is an account's alone, nor search's answers (noindex, kept out as grain.social keeps them, with /create, which old links name); and where the sitemap is. */
export const GET = () =>
	new Response(
		[
			'User-agent: *',
			'Allow: /',
			'Disallow: /api/',
			'Disallow: /auth/',
			'Disallow: /mcp',
			'Disallow: /oauth/',
			'Disallow: /xrpc/',
			'Disallow: /settings',
			'Disallow: /feeds$',
			'Disallow: /notifications',
			'Disallow: /messages',
			'Disallow: /search',
			'Disallow: /create',
			'',
			`Sitemap: ${PUBLIC_ORIGIN}/sitemap.xml`,
			''
		].join('\n'),
		{
			headers: {
				'content-type': 'text/plain; charset=utf-8',
				'cache-control': 'public, max-age=3600'
			}
		}
	);

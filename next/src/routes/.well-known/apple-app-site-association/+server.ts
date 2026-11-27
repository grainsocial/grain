import { json } from '@sveltejs/kit';

/**
 * iOS's universal links and shared web credentials for Grain's app
 * (`social.grain.grain`, ios/project.yml's `applinks:grain.social`): the
 * paths it opens, as grain.social on main answers them
 * (web/src/routes/.well-known/apple-app-site-association). JSON, no
 * redirect, as Apple's CDN fetches it.
 */
export const GET = () =>
	json({
		applinks: {
			apps: [],
			details: [
				{
					appID: 'YN68LN9T7Z.social.grain.grain',
					paths: ['/profile/*/gallery/*', '/profile/*/story/*', '/profile/*']
				}
			]
		},
		webcredentials: {
			apps: ['YN68LN9T7Z.social.grain.grain']
		}
	});

import { redirect } from '@sveltejs/kit';

/** Start a group, once a page of its own, is on the Groups page now; older links and app builds still open this. */
export const GET = () => redirect(308, '/groups');

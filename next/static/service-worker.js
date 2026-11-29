// The pages grain.social served before next/ (`web/src/service-worker.js`)
// registered a service worker here. A browser that still has it asks this
// path for an update about once a minute while a page is open, and its
// fetch handler stands between every page and the network. This is that
// update: it takes over at once, deletes the caches the old one kept and
// unregisters itself, so the browser keeps no worker here after. It has no
// fetch handler, so it never touches a page's requests meanwhile.
self.addEventListener('install', () => self.skipWaiting());

self.addEventListener('activate', (event) => {
	event.waitUntil(
		(async () => {
			for (const key of await caches.keys()) await caches.delete(key);
			await self.registration.unregister();
		})()
	);
});

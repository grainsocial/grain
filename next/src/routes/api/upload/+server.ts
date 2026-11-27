/** A picture uploaded as the account in use, streamed on to HUD's `place.hud.uploadBlob` (@hud/shell's `Hud.upload`), its size held to BODY_SIZE_LIMIT (the Dockerfile's), as every request's is. */
export const POST = ({ request, url, locals }) => locals.hud.upload(request, url);

#!/usr/bin/env python3
"""Upload a release bundle to Google Play and submit it for review, from
android/ (the android-release workflow, `just android-release`):

    python3 tools/publish_play.py --track internal
    python3 tools/publish_play.py --track production --rollout 0.2
    python3 tools/publish_play.py --track production --version-code 16

Play's publishing API is transactional: open an *edit*, make changes against
it, then commit the whole thing at once. Committing is what submits the release
for review — until then nothing you do here is visible in the Console, and
`--dry-run` discards the edit instead, which makes it a safe way to check that
the credentials and the bundle are both good.

Passing `--version-code` skips the upload and re-points a track at a build
that's already there. That's how a staged rollout gets advanced: run it again
with a larger `--rollout`, or with none at all to go to the full audience.

`--next-version-code` prints one past the highest versionCode Play holds,
bundles and APKs alike, and changes nothing: the android-release workflow
builds with it, so no one raises versionCode by hand.

Deliberately stdlib-only, so it runs as-is with no packages to install.
The one piece Python can't do unaided is signing the service account's JWT with
RS256, which `openssl` on PATH handles.

Credentials come from $GRAIN_PLAY_SERVICE_ACCOUNT, or android/play-service-account.json.
See android/RELEASE.md for how to create that file and grant it access to the app.
"""

import json
import os
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from base64 import urlsafe_b64encode
from pathlib import Path

# Permanent — the package name is fixed at the first upload and can't be
# changed afterwards. See RELEASE.md.
PACKAGE_NAME = "social.grain"

API = f"https://androidpublisher.googleapis.com/androidpublisher/v3/applications/{PACKAGE_NAME}"
UPLOAD_API = f"https://androidpublisher.googleapis.com/upload/androidpublisher/v3/applications/{PACKAGE_NAME}"
SCOPE = "https://www.googleapis.com/auth/androidpublisher"

DEFAULT_AAB = Path("app/build/outputs/bundle/release/app-release.aab")
DEFAULT_CREDENTIALS = Path("play-service-account.json")

# Play truncates anything longer, per language.
MAX_RELEASE_NOTE = 500


class PublishError(Exception):
    """Anything that should stop the run with a readable message."""


# MARK: - Auth


def b64url(raw: bytes) -> bytes:
    return urlsafe_b64encode(raw).rstrip(b"=")


def access_token(credentials: dict) -> str:
    """Trade the service account key for an OAuth token, via a signed JWT."""
    now = int(time.time())
    header = {"alg": "RS256", "typ": "JWT"}
    claims = {
        "iss": credentials["client_email"],
        "scope": SCOPE,
        "aud": credentials["token_uri"],
        "iat": now,
        # An hour is the maximum Google accepts, and far longer than an upload
        # takes; the token only has to outlive this one run.
        "exp": now + 3600,
    }
    signing_input = b".".join(
        b64url(json.dumps(part, separators=(",", ":")).encode()) for part in (header, claims)
    )

    # openssl wants the key as a path and the payload on stdin. Handing it
    # /dev/fd/N keeps the unencrypted key off disk entirely — it only ever
    # exists in a pipe. A 2048-bit PEM is under 2 KB, far inside the pipe
    # buffer, so it can be written and closed before openssl starts rather
    # than needing a thread to feed it.
    key_read, key_write = os.pipe()
    try:
        os.write(key_write, credentials["private_key"].encode())
        os.close(key_write)
        signed = subprocess.run(
            ["openssl", "dgst", "-sha256", "-sign", f"/dev/fd/{key_read}"],
            input=signing_input,
            capture_output=True,
            pass_fds=(key_read,),
        )
    finally:
        os.close(key_read)
    if signed.returncode != 0:
        raise PublishError(f"openssl could not sign the token: {signed.stderr.decode().strip()}")

    assertion = signing_input + b"." + b64url(signed.stdout)
    response = post_form(
        credentials["token_uri"],
        {
            "grant_type": "urn:ietf:params:oauth:grant-type:jwt-bearer",
            "assertion": assertion.decode(),
        },
    )
    return response["access_token"]


# MARK: - HTTP


def read_error(error: urllib.error.HTTPError) -> str:
    """Google's errors carry a useful message; a bare status code doesn't.

    Two shapes turn up. The Play API nests one — {"error": {"message": ...}} —
    while the OAuth token endpoint puts a code in "error" and the prose in
    "error_description", and the interesting failures here (a key for a deleted
    account, a clock too far out of sync) come back in that second form.
    """
    body = error.read().decode(errors="replace")
    fallback = body.strip() or f"HTTP {error.code}"
    try:
        payload = json.loads(body)
        detail = payload["error"]
    except (ValueError, KeyError, TypeError):
        return fallback
    if isinstance(detail, dict):
        return detail.get("message", fallback)
    description = payload.get("error_description")
    return f"{detail}: {description}" if description else str(detail)


def post_form(url: str, fields: dict) -> dict:
    data = "&".join(f"{k}={urllib.parse.quote(v)}" for k, v in fields.items()).encode()
    request = urllib.request.Request(
        url, data=data, headers={"Content-Type": "application/x-www-form-urlencoded"}
    )
    try:
        with urllib.request.urlopen(request) as response:
            return json.load(response)
    except urllib.error.HTTPError as error:
        raise PublishError(read_error(error)) from error


def api(token: str, method: str, path: str, body: dict | None = None) -> dict:
    request = urllib.request.Request(
        API + path,
        method=method,
        data=json.dumps(body).encode() if body is not None else None,
        headers={
            "Authorization": f"Bearer {token}",
            **({"Content-Type": "application/json"} if body is not None else {}),
        },
    )
    try:
        with urllib.request.urlopen(request) as response:
            payload = response.read()
            return json.loads(payload) if payload else {}
    except urllib.error.HTTPError as error:
        raise PublishError(read_error(error)) from error


# MARK: - Publishing


def upload_bundle(token: str, edit_id: str, aab: Path) -> int:
    """Upload the .aab and return the versionCode Play read out of it.

    Resumable rather than a plain POST: the bundle is tens of megabytes, which
    is past what simple uploads are meant for. Resumable is two requests — one
    to open a session, one to send the whole file — so there's no chunking here
    beyond what the socket does anyway.
    """
    size = aab.stat().st_size
    start = urllib.request.Request(
        f"{UPLOAD_API}/edits/{edit_id}/bundles?uploadType=resumable",
        method="POST",
        data=b"",
        headers={
            "Authorization": f"Bearer {token}",
            "X-Upload-Content-Type": "application/octet-stream",
            "X-Upload-Content-Length": str(size),
        },
    )
    try:
        with urllib.request.urlopen(start) as response:
            session = response.headers["Location"]
    except urllib.error.HTTPError as error:
        raise PublishError(read_error(error)) from error
    if not session:
        raise PublishError("Play accepted the upload request but returned no session URL")

    print(f"Uploading {aab.name} ({size / 1_000_000:.1f} MB)...")
    with aab.open("rb") as handle:
        send = urllib.request.Request(
            session,
            method="PUT",
            data=handle,
            headers={"Content-Type": "application/octet-stream", "Content-Length": str(size)},
        )
        try:
            with urllib.request.urlopen(send) as response:
                return int(json.load(response)["versionCode"])
        except urllib.error.HTTPError as error:
            raise PublishError(read_error(error)) from error


def build_release(version_code: int, rollout: float | None, notes: str | None) -> dict:
    """The track release object: which build, to how many people, with what notes."""
    release: dict = {"versionCodes": [str(version_code)]}
    if rollout is None:
        release["status"] = "completed"
    else:
        # A fraction of exactly 1.0 isn't a staged rollout, it's the whole
        # audience, and Play rejects "inProgress" for it.
        release["status"] = "inProgress"
        release["userFraction"] = rollout
    if notes:
        release["releaseNotes"] = [{"language": "en-US", "text": notes}]
    return release


def publish(
    credentials: dict,
    track: str,
    aab: Path | None,
    version_code: int | None,
    rollout: float | None,
    notes: str | None,
    dry_run: bool,
) -> int:
    token = access_token(credentials)
    print(f"Authenticated as {credentials['client_email']}.")

    edit_id = api(token, "POST", "/edits")["id"]
    try:
        if aab is not None:
            version_code = upload_bundle(token, edit_id, aab)
            print(f"Uploaded versionCode {version_code}.")

        assert version_code is not None
        api(
            token,
            "PUT",
            f"/edits/{edit_id}/tracks/{track}",
            {"releases": [build_release(version_code, rollout, notes)]},
        )
        audience = "the full audience" if rollout is None else f"{rollout:.0%} of users"
        print(f"Assigned versionCode {version_code} to {track}, to {audience}.")

        if dry_run:
            api(token, "DELETE", f"/edits/{edit_id}")
            print("Dry run: the edit was discarded, nothing was submitted.")
            return 0

        api(token, "POST", f"/edits/{edit_id}:commit")
    except BaseException:
        # Leaving an edit open isn't fatal — they expire — but a stale one makes
        # the next run's error messages confusing, so clean it up on the way out.
        # This includes Ctrl-C, which is when an abandoned edit is most likely.
        try:
            api(token, "DELETE", f"/edits/{edit_id}")
        except PublishError:
            pass
        raise

    print(f"Committed. Play is reviewing versionCode {version_code} for {track}.")
    return 0


def next_version_code(credentials: dict) -> int:
    """One past the highest versionCode uploaded, in an edit discarded after."""
    token = access_token(credentials)
    edit_id = api(token, "POST", "/edits")["id"]
    try:
        bundles = api(token, "GET", f"/edits/{edit_id}/bundles").get("bundles", [])
        apks = api(token, "GET", f"/edits/{edit_id}/apks").get("apks", [])
    finally:
        api(token, "DELETE", f"/edits/{edit_id}")
    return max((int(upload["versionCode"]) for upload in bundles + apks), default=0) + 1


# MARK: - CLI


def load_credentials() -> dict:
    path = Path(os.environ.get("GRAIN_PLAY_SERVICE_ACCOUNT", DEFAULT_CREDENTIALS))
    if not path.exists():
        raise PublishError(
            f"No service account key at {path}. Create one and grant it release\n"
            "access to the app — see 'Publishing from the command line' in RELEASE.md."
        )
    credentials = json.loads(path.read_text())
    missing = {"client_email", "private_key", "token_uri"} - credentials.keys()
    if missing:
        raise PublishError(
            f"{path} is missing {', '.join(sorted(missing))}. It should be the JSON key "
            "for a service account, downloaded from the Google Cloud console."
        )
    return credentials


def confirm(track: str, version_code: int | None, rollout: float | None) -> bool:
    build = "the new bundle" if version_code is None else f"versionCode {version_code}"
    audience = "everyone" if rollout is None else f"{rollout:.0%} of users"
    print(f"About to submit {build} to {track}, for release to {audience}.")
    print("Play reviews it before it goes live, but the submission itself can't be undone here.")
    return input("Continue? [y/N] ").strip().lower() in {"y", "yes"}


def main(argv: list[str]) -> int:
    import argparse

    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument(
        "--track",
        default="internal",
        help="Play track to release on: internal, alpha, beta, production (default: internal)",
    )
    parser.add_argument(
        "--aab", type=Path, default=DEFAULT_AAB, help=f"bundle to upload (default: {DEFAULT_AAB})"
    )
    parser.add_argument(
        "--version-code",
        type=int,
        help="re-point the track at a build already uploaded, instead of uploading",
    )
    parser.add_argument(
        "--rollout",
        type=float,
        help="staged rollout fraction, 0 < f < 1; omit to release to everyone",
    )
    parser.add_argument("--notes", type=Path, help="file holding the release notes (en-US)")
    parser.add_argument(
        "--dry-run", action="store_true", help="build the edit, then discard it without committing"
    )
    parser.add_argument(
        "--yes", action="store_true", help="skip the production confirmation prompt"
    )
    parser.add_argument(
        "--next-version-code",
        action="store_true",
        help="print one past the highest versionCode Play holds, and change nothing",
    )
    args = parser.parse_args(argv)

    try:
        # Asked before a bundle is built, to build it with: no bundle needed.
        if args.next_version_code:
            print(next_version_code(load_credentials()))
            return 0

        if args.rollout is not None and not 0 < args.rollout < 1:
            raise PublishError("--rollout must be between 0 and 1; omit it to release to everyone.")

        # --version-code means "use what's already up there", so an --aab
        # alongside it is a contradiction rather than a default worth honouring.
        if args.version_code is not None and args.aab != DEFAULT_AAB:
            raise PublishError("--aab and --version-code do the same job; pass only one.")
        aab = None if args.version_code else args.aab
        if aab is not None and not aab.exists():
            raise PublishError(f"No bundle at {aab}. Build it with `./gradlew :app:bundleRelease`.")

        notes = None
        if args.notes:
            if not args.notes.exists():
                raise PublishError(f"No release notes at {args.notes}.")
            notes = args.notes.read_text().strip()
            if len(notes) > MAX_RELEASE_NOTE:
                raise PublishError(
                    f"{args.notes} is {len(notes)} characters; Play allows {MAX_RELEASE_NOTE}."
                )

        credentials = load_credentials()

        # Only production asks. A wrong build on a testing track is undone by
        # uploading the next one; a wrong build in front of everybody isn't, so
        # that's the one worth a keystroke.
        needs_confirming = args.track == "production" and not args.yes and not args.dry_run
        if needs_confirming and not confirm(args.track, args.version_code, args.rollout):
            print("Nothing submitted.")
            return 1

        return publish(
            credentials, args.track, aab, args.version_code, args.rollout, notes, args.dry_run
        )
    except PublishError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    except KeyboardInterrupt:
        print("\nInterrupted; nothing submitted.", file=sys.stderr)
        return 130


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))

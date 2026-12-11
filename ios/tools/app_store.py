#!/usr/bin/env python3
"""Submit the iOS app to the App Store and release it, from ios/ (the
ios-release workflow, `just ios-release`):

    python3 tools/app_store.py status
    python3 tools/app_store.py submit --notes notes.txt
    python3 tools/app_store.py release
    python3 tools/app_store.py complete

Xcode Cloud archives each push to main touching the app and uploads it to
TestFlight (README.md, "TestFlight" and "Versions"). `submit` takes it from
there through the App Store Connect API: the newest build Apple has
processed, the App Store version of its own TestFlight version (made
unless one is there to edit), its What's New set to the notes, released
to everyone once Apple approves it (`--phased` over seven days; `--manual`
holds it for `release`), and submitted for review. `release` puts a
version held after approval on sale; `complete` ends a phased release, to
everyone now. `status` says where the versions and the
newest builds are, and changes nothing; so does `submit --dry-run`, once it
has found all it would use.

Stdlib only, as android/tools/publish_play.py is: openssl on PATH signs
the API's token (ES256).

Credentials come from the environment: ASC_KEY_ID, ASC_ISSUER_ID and
ASC_PRIVATE_KEY, the .p8's contents, of a team key made in App Store
Connect (Users and Access → Integrations → App Store Connect API) with the
App Manager role.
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
from datetime import datetime
from pathlib import Path

BUNDLE_ID = "social.grain.grain"
API = "https://api.appstoreconnect.apple.com"

# App Store Connect refuses longer, per localization.
MAX_WHATS_NEW = 4000

# A version's state, as appVersionState (or the older appStoreState) says.
EDITABLE = {
    "PREPARE_FOR_SUBMISSION",
    "DEVELOPER_REJECTED",
    "REJECTED",
    "METADATA_REJECTED",
    "INVALID_BINARY",
}
LIVE = {"READY_FOR_SALE", "READY_FOR_DISTRIBUTION"}
HELD = "PENDING_DEVELOPER_RELEASE"


class StoreError(Exception):
    """Anything that should stop the run with a readable message."""


# MARK: - Auth


def b64url(raw: bytes) -> bytes:
    return urlsafe_b64encode(raw).rstrip(b"=")


def der_to_raw(der: bytes) -> bytes:
    """openssl signs ECDSA as DER, SEQUENCE {INTEGER r, INTEGER s}; a JWT's
    ES256 signature is r and s side by side, 32 bytes each."""

    def integer(at: int) -> tuple[bytes, int]:
        if der[at] != 0x02:
            raise StoreError("openssl's signature is not an ECDSA signature")
        length = der[at + 1]
        value = der[at + 2 : at + 2 + length].lstrip(b"\0")
        if len(value) > 32:
            raise StoreError("openssl's signature is not a P-256 one: is the key the .p8?")
        return value.rjust(32, b"\0"), at + 2 + length

    if der[0] != 0x30:
        raise StoreError("openssl's signature is not an ECDSA signature")
    # A P-256 signature's sequence is under 128 bytes, its length one byte,
    # but openssl may write it in the long form.
    r, at = integer(3 if der[1] == 0x81 else 2)
    s, _ = integer(at)
    return r + s


class Client:
    """The App Store Connect API, as one team key."""

    def __init__(self, key_id: str, issuer_id: str, private_key: str):
        self.key_id = key_id
        self.issuer_id = issuer_id
        self.private_key = pem(private_key)
        self._token = ""
        self._made = 0

    def token(self) -> str:
        """A token for 20 minutes, the most Apple takes, made anew after 10:
        waiting for a build can outlast one."""
        now = int(time.time())
        if self._token and now - self._made < 600:
            return self._token
        header = {"alg": "ES256", "kid": self.key_id, "typ": "JWT"}
        claims = {
            "iss": self.issuer_id,
            "iat": now,
            "exp": now + 1200,
            "aud": "appstoreconnect-v1",
        }
        signing_input = b".".join(
            b64url(json.dumps(part, separators=(",", ":")).encode()) for part in (header, claims)
        )
        # The key through a pipe, never on disk, as publish_play.py does.
        key_read, key_write = os.pipe()
        try:
            os.write(key_write, self.private_key.encode())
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
            raise StoreError(f"openssl could not sign the token: {signed.stderr.decode().strip()}")
        self._token = (signing_input + b"." + b64url(der_to_raw(signed.stdout))).decode()
        self._made = now
        return self._token

    def call(self, method: str, path: str, body: dict | None = None, **query: str) -> dict:
        url = API + path + ("?" + urllib.parse.urlencode(query) if query else "")
        request = urllib.request.Request(
            url,
            method=method,
            data=json.dumps(body).encode() if body is not None else None,
            headers={
                "Authorization": f"Bearer {self.token()}",
                **({"Content-Type": "application/json"} if body is not None else {}),
            },
        )
        try:
            with urllib.request.urlopen(request) as response:
                payload = response.read()
                return json.loads(payload) if payload else {}
        except urllib.error.HTTPError as error:
            raise StoreError(f"{method} {path}: {read_error(error)}") from error


def read_error(error: urllib.error.HTTPError) -> str:
    """Apple answers {"errors": [{"title", "detail"}, ...]}; say them all."""
    body = error.read().decode(errors="replace")
    try:
        errors = json.loads(body)["errors"]
        return "; ".join(
            f"{e.get('title', '')}: {e.get('detail', '')}".strip(": ") for e in errors
        ) or f"HTTP {error.code}"
    except (ValueError, KeyError, TypeError):
        return body.strip() or f"HTTP {error.code}"


def ref(kind: str, id: str) -> dict:
    return {"data": {"type": kind, "id": id}}


def pem(key: str) -> str:
    """The .p8 as openssl reads it, though an environment lost its newlines
    or wrote them as \\n, as Xcode Cloud's may (marketing-version.swift)."""
    body = "".join(
        key.replace("\\n", "\n")
        .replace("-----BEGIN PRIVATE KEY-----", "")
        .replace("-----END PRIVATE KEY-----", "")
        .split()
    )
    lines = [body[i : i + 64] for i in range(0, len(body), 64)]
    return "\n".join(["-----BEGIN PRIVATE KEY-----", *lines, "-----END PRIVATE KEY-----", ""])


# MARK: - Reading


def app_id(client: Client) -> str:
    apps = client.call("GET", "/v1/apps", **{"filter[bundleId]": BUNDLE_ID})["data"]
    if not apps:
        raise StoreError(f"No app {BUNDLE_ID} for this key's team.")
    return apps[0]["id"]


def versions(client: Client, app: str) -> list[dict]:
    """The app's iOS versions, newest first, each with its build's number."""
    answer = client.call(
        "GET",
        f"/v1/apps/{app}/appStoreVersions",
        **{"filter[platform]": "IOS", "include": "build", "limit": "50"},
    )
    numbers = {
        item["id"]: item["attributes"]["version"]
        for item in answer.get("included", [])
        if item["type"] == "builds"
    }
    found = []
    for item in answer["data"]:
        attributes = item["attributes"]
        build = (item.get("relationships", {}).get("build", {}).get("data") or {}).get("id")
        found.append(
            {
                "id": item["id"],
                "version": attributes["versionString"],
                "state": attributes.get("appVersionState") or attributes.get("appStoreState"),
                "release": attributes.get("releaseType"),
                "created": attributes.get("createdDate") or "",
                "build": numbers.get(build),
            }
        )
    return sorted(found, key=lambda v: v["created"], reverse=True)


def builds(client: Client, app: str, version: str | None = None, number: str | None = None) -> list[dict]:
    """The app's unexpired builds, newest upload first."""
    query = {
        "filter[app]": app,
        "filter[expired]": "false",
        "sort": "-uploadedDate",
        "include": "preReleaseVersion",
        "limit": "10",
    }
    if version:
        query["filter[preReleaseVersion.version]"] = version
    if number:
        query["filter[version]"] = number
    answer = client.call("GET", "/v1/builds", **query)
    trains = {
        item["id"]: item["attributes"]["version"]
        for item in answer.get("included", [])
        if item["type"] == "preReleaseVersions"
    }
    return [
        {
            "id": item["id"],
            "number": item["attributes"]["version"],
            "processing": item["attributes"]["processingState"],
            "uploaded": item["attributes"]["uploadedDate"],
            "version": trains.get(
                (item.get("relationships", {}).get("preReleaseVersion", {}).get("data") or {}).get("id")
            ),
        }
        for item in answer["data"]
    ]


def phased_release(client: Client, version_id: str) -> dict | None:
    answer = client.call("GET", f"/v1/appStoreVersions/{version_id}/appStoreVersionPhasedRelease")
    return answer.get("data")


def find_build(client: Client, app: str, version: str | None, number: str | None, wait: int) -> dict:
    """The newest build Apple has processed, of the version if one is named.
    One still processing is waited for, up to `wait` minutes, rather than
    passed over for an older one."""
    deadline = time.time() + wait * 60
    while True:
        found = builds(client, app, version, number)
        newest = found[0] if found else None
        if newest and newest["processing"] == "VALID":
            return newest
        if time.time() < deadline and (newest is None or newest["processing"] == "PROCESSING"):
            what = f"build {newest['number']} is processing" if newest else "no build yet"
            print(f"{what}: waiting...", flush=True)
            time.sleep(60)
            continue
        valid = [b for b in found if b["processing"] == "VALID"]
        if newest and valid:
            print(f"build {newest['number']} is {newest['processing']}: taking {valid[0]['number']}")
            return valid[0]
        which = f"build {number}" if number else f"build of {version}" if version else "build"
        state = f" (the newest, {newest['number']}, is {newest['processing']})" if newest else ""
        raise StoreError(
            f"No {which} that Apple has processed{state}. Xcode Cloud uploads one "
            "when main changes ios/ or the app file; `--wait <minutes>` waits for it."
        )


def localizations(client: Client, version_id: str) -> list[dict]:
    return client.call(
        "GET", f"/v1/appStoreVersions/{version_id}/appStoreVersionLocalizations"
    )["data"]


# MARK: - Commands


def status(client: Client, _args) -> int:
    app = app_id(client)
    print(f"{BUNDLE_ID} ({app})")
    print("\nVersions:")
    for v in versions(client, app)[:5]:
        line = f"  {v['version']:<8} {v['state']:<28} build {v['build'] or '-':<6} {v['release'] or ''}"
        phased = phased_release(client, v["id"]) if v["state"] in LIVE | {HELD} else None
        if phased:
            attributes = phased["attributes"]
            line += f"  phased {attributes['phasedReleaseState']}, day {attributes.get('currentDayNumber') or 0} of 7"
        print(line)
    print("\nNewest builds:")
    for b in builds(client, app)[:5]:
        print(f"  {b['number']:<6} of {b['version'] or '?':<8} {b['processing']:<10} {b['uploaded']}")
    return 0


def submit(client: Client, args) -> int:
    notes = None
    if args.notes:
        notes = args.notes.read_text().strip()
        if len(notes) > MAX_WHATS_NEW:
            raise StoreError(f"{args.notes} is {len(notes)} characters; the App Store takes {MAX_WHATS_NEW}.")

    app = app_id(client)
    build = find_build(client, app, args.version, args.build, args.wait)
    # The App Store version is the build's own TestFlight version: approving
    # it closes both numbers, so they never part (README.md, "Versions").
    version = build["version"]
    if not version:
        raise StoreError(f"Build {build['number']} names no version.")
    existing = versions(client, app)
    target = next((v for v in existing if v["version"] == version), None)
    if target and target["state"] in LIVE:
        raise StoreError(
            f"Build {build['number']} is of {version}, on the App Store already: "
            "Xcode Cloud's next build is of the version after it."
        )
    if target and target["state"] not in EDITABLE:
        raise StoreError(f"{version} is {target['state']}: there is nothing to submit.")
    # Only one version is editable at a time: one of another number, never
    # submitted, is renamed to this one.
    target = target or next((v for v in existing if v["state"] in EDITABLE), None)

    if not notes:
        empty = True
        if target:
            empty = any(not (l["attributes"].get("whatsNew") or "").strip() for l in localizations(client, target["id"]))
        if empty:
            raise StoreError("What's New is empty: give it with --notes (NOTES, in the workflow).")

    release = "MANUAL" if args.manual else "AFTER_APPROVAL"
    plan = [
        f"version {version}: "
        + (
            "new"
            if not target
            else f"{target['version']}, {target['state']}"
            + (f", renamed {version}" if target["version"] != version else "")
        ),
        f"build {build['number']}, uploaded {build['uploaded']}",
        "released by Apple once approved" if release == "AFTER_APPROVAL" else "held for `release` once approved",
        "phased, over seven days" if args.phased else "to everyone at once",
    ]
    if notes:
        plan.append(f"What's New: {notes}")
    print("\n".join(plan))
    if args.dry_run:
        print("Dry run: nothing changed, nothing submitted.")
        return 0

    attributes = {"versionString": version, "releaseType": release}
    if target:
        version_id = target["id"]
        client.call(
            "PATCH",
            f"/v1/appStoreVersions/{version_id}",
            {"data": {"type": "appStoreVersions", "id": version_id, "attributes": attributes}},
        )
    else:
        version_id = client.call(
            "POST",
            "/v1/appStoreVersions",
            {
                "data": {
                    "type": "appStoreVersions",
                    "attributes": {"platform": "IOS", **attributes},
                    "relationships": {"app": ref("apps", app)},
                }
            },
        )["data"]["id"]
        print(f"Made version {version}.")

    client.call(
        "PATCH", f"/v1/appStoreVersions/{version_id}/relationships/build", ref("builds", build["id"])
    )
    print(f"Build {build['number']} is {version}'s.")

    if notes:
        for localization in localizations(client, version_id):
            client.call(
                "PATCH",
                f"/v1/appStoreVersionLocalizations/{localization['id']}",
                {
                    "data": {
                        "type": "appStoreVersionLocalizations",
                        "id": localization["id"],
                        "attributes": {"whatsNew": notes},
                    }
                },
            )
            print(f"What's New set for {localization['attributes']['locale']}.")

    phased = phased_release(client, version_id)
    if not args.phased and phased:
        client.call("DELETE", f"/v1/appStoreVersionPhasedReleases/{phased['id']}")
    elif args.phased and not phased:
        client.call(
            "POST",
            "/v1/appStoreVersionPhasedReleases",
            {
                "data": {
                    "type": "appStoreVersionPhasedReleases",
                    "attributes": {"phasedReleaseState": "INACTIVE"},
                    "relationships": {"appStoreVersion": ref("appStoreVersions", version_id)},
                }
            },
        )

    # A submission not yet sent, or one Apple sent back, is the one to send.
    open_ = client.call(
        "GET",
        "/v1/reviewSubmissions",
        **{
            "filter[app]": app,
            "filter[platform]": "IOS",
            "filter[state]": "READY_FOR_REVIEW,UNRESOLVED_ISSUES",
        },
    )["data"]
    if open_:
        submission = open_[0]["id"]
    else:
        submission = client.call(
            "POST",
            "/v1/reviewSubmissions",
            {
                "data": {
                    "type": "reviewSubmissions",
                    "attributes": {"platform": "IOS"},
                    "relationships": {"app": ref("apps", app)},
                }
            },
        )["data"]["id"]
    items = client.call(
        "GET", f"/v1/reviewSubmissions/{submission}/items", include="appStoreVersion"
    )["data"]
    has_version = any(
        (item.get("relationships", {}).get("appStoreVersion", {}).get("data") or {}).get("id") == version_id
        for item in items
    )
    if not has_version:
        client.call(
            "POST",
            "/v1/reviewSubmissionItems",
            {
                "data": {
                    "type": "reviewSubmissionItems",
                    "relationships": {
                        "reviewSubmission": ref("reviewSubmissions", submission),
                        "appStoreVersion": ref("appStoreVersions", version_id),
                    },
                }
            },
        )
    client.call(
        "PATCH",
        f"/v1/reviewSubmissions/{submission}",
        {"data": {"type": "reviewSubmissions", "id": submission, "attributes": {"submitted": True}}},
    )
    print(f"Submitted {version} (build {build['number']}) for review.")
    return 0


def release(client: Client, _args) -> int:
    held = next((v for v in versions(client, app_id(client)) if v["state"] == HELD), None)
    if not held:
        raise StoreError("No version is approved and held for release (`status` says where each is).")
    client.call(
        "POST",
        "/v1/appStoreVersionReleaseRequests",
        {
            "data": {
                "type": "appStoreVersionReleaseRequests",
                "relationships": {"appStoreVersion": ref("appStoreVersions", held["id"])},
            }
        },
    )
    print(f"Released {held['version']} (build {held['build']}).")
    return 0


def complete(client: Client, _args) -> int:
    live = next((v for v in versions(client, app_id(client)) if v["state"] in LIVE), None)
    if not live:
        raise StoreError("No version is on the App Store.")
    phased = phased_release(client, live["id"])
    if not phased or phased["attributes"]["phasedReleaseState"] == "COMPLETE":
        print(f"{live['version']} is out to everyone already.")
        return 0
    client.call(
        "PATCH",
        f"/v1/appStoreVersionPhasedReleases/{phased['id']}",
        {
            "data": {
                "type": "appStoreVersionPhasedReleases",
                "id": phased["id"],
                "attributes": {"phasedReleaseState": "COMPLETE"},
            }
        },
    )
    print(f"{live['version']} is out to everyone.")
    return 0


# MARK: - TestFlight


def beta_groups(client: Client, app: str) -> list[dict]:
    """The app's TestFlight groups: each its name, whether it is internal
    (the team's own testers, no review) and whether it gets every build
    as Apple processes it (automatic distribution, internal groups only)."""
    answer = client.call("GET", f"/v1/apps/{app}/betaGroups", limit="50")
    return [
        {
            "id": item["id"],
            "name": item["attributes"]["name"],
            "internal": bool(item["attributes"].get("isInternalGroup")),
            "all": bool(item["attributes"].get("hasAccessToAllBuilds")),
        }
        for item in answer["data"]
    ]


def group_builds(client: Client, group_id: str) -> set[str]:
    answer = client.call("GET", f"/v1/betaGroups/{group_id}/relationships/builds", limit="200")
    return {item["id"] for item in answer["data"]}


def beta_detail(client: Client, build_id: str) -> dict:
    """Where a build stands in TestFlight: its internal and external states,
    MISSING_EXPORT_COMPLIANCE among them, which holds it from every group."""
    answer = client.call("GET", f"/v1/builds/{build_id}/buildBetaDetail")
    attributes = answer["data"]["attributes"]
    return {
        "internal": attributes.get("internalBuildState"),
        "external": attributes.get("externalBuildState"),
    }


def named_group(groups: list[dict], name: str) -> dict:
    found = next((g for g in groups if g["name"].lower() == name.lower()), None)
    if not found:
        raise StoreError(f"No TestFlight group {name!r}: there are {', '.join(g['name'] for g in groups) or 'none'}.")
    return found


def groups(client: Client, _args) -> int:
    app = app_id(client)
    found = beta_groups(client, app)
    members = {g["id"]: group_builds(client, g["id"]) for g in found}
    print("TestFlight groups:")
    for g in found:
        kind = "internal" if g["internal"] else "external"
        every = ", every build" if g["all"] else ""
        print(f"  {g['name']:<24} {kind}{every}")
    print("\nNewest builds, and the groups each is in:")
    for b in builds(client, app)[:5]:
        detail = beta_detail(client, b["id"])
        given = [g["name"] for g in found if b["id"] in members[g["id"]]] or ["none"]
        print(
            f"  {b['number']:<6} of {b['version'] or '?':<6} {b['processing']:<10}"
            f" internal {detail['internal']}, external {detail['external']}: {', '.join(given)}"
        )
    return 0


def build_since(client: Client, app: str, since: str, wait: int) -> dict:
    """The newest build uploaded at or after `since` (ISO 8601), once Apple
    has processed it: Xcode Cloud's build of a push, which it starts as the
    push reaches the GitHub mirror and uploads some twenty minutes on.
    Waited for, up to `wait` minutes."""
    after = datetime.fromisoformat(since.replace("Z", "+00:00"))
    deadline = time.time() + wait * 60
    while True:
        fresh = [b for b in builds(client, app) if datetime.fromisoformat(b["uploaded"].replace("Z", "+00:00")) >= after]
        if fresh and fresh[0]["processing"] == "VALID":
            return fresh[0]
        if fresh and fresh[0]["processing"] not in ("PROCESSING", "VALID"):
            raise StoreError(f"Build {fresh[0]['number']} is {fresh[0]['processing']}.")
        if time.time() >= deadline:
            what = f"build {fresh[0]['number']} is still processing" if fresh else "no build was uploaded"
            raise StoreError(f"Since {since}, {what}, after {wait} minutes.")
        print(f"build {fresh[0]['number']} is processing: waiting..." if fresh else "no build since then yet: waiting...", flush=True)
        time.sleep(60)


def distribute(client: Client, args) -> int:
    app = app_id(client)
    build = build_since(client, app, args.since, args.wait) if args.since else find_build(client, app, None, args.build, args.wait)
    group = named_group(beta_groups(client, app), args.group)
    if build["id"] in group_builds(client, group["id"]):
        print(f"Build {build['number']} is in {group['name']} already.")
    else:
        client.call(
            "POST",
            f"/v1/betaGroups/{group['id']}/relationships/builds",
            {"data": [{"type": "builds", "id": build["id"]}]},
        )
        print(f"Build {build['number']} ({build['version']}) is in {group['name']}.")
    if group["internal"]:
        return 0
    # An external group's testers get it once Apple's beta review approves
    # it: submitted here, or by an earlier run, or not yet submittable, which
    # fails so that a rerun, once it is, finishes it.
    state = beta_detail(client, build["id"])["external"]
    if state == "READY_FOR_BETA_SUBMISSION":
        client.call(
            "POST",
            "/v1/betaAppReviewSubmissions",
            {"data": {"type": "betaAppReviewSubmissions", "relationships": {"build": ref("builds", build["id"])}}},
        )
        print("Submitted for TestFlight's review: the group gets it once Apple approves it.")
    elif state in {"WAITING_FOR_BETA_REVIEW", "IN_BETA_REVIEW", "BETA_APPROVED", "IN_BETA_TESTING"}:
        print(f"Its external state is {state}.")
    else:
        raise StoreError(f"Build {build['number']} can't go to TestFlight's review yet ({state}): run this again once it can.")
    return 0


# MARK: - CLI


def load_client() -> Client:
    names = ("ASC_KEY_ID", "ASC_ISSUER_ID", "ASC_PRIVATE_KEY")
    missing = [name for name in names if not os.environ.get(name)]
    if missing:
        raise StoreError(f"{', '.join(missing)} not set: see this script's head.")
    return Client(*(os.environ[name] for name in names))


def main(argv: list[str]) -> int:
    import argparse

    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("status", help="where each version and the newest builds are").set_defaults(run=status)
    commands.add_parser("release", help="put an approved version held for release on sale").set_defaults(run=release)
    commands.add_parser("complete", help="end a phased release: to everyone now").set_defaults(run=complete)
    commands.add_parser("groups", help="TestFlight's groups, and which the newest builds are in").set_defaults(run=groups)
    give = commands.add_parser("distribute", help="give a build to a TestFlight group")
    give.set_defaults(run=distribute)
    give.add_argument("--group", default="Devs", help="the group, by name (Devs)")
    give.add_argument("--build", help="this build number, not the newest")
    give.add_argument("--wait", type=int, default=0, help="minutes to wait for the build's processing")
    give.add_argument("--since", help="the newest build uploaded at or after this time (ISO 8601), waited for")
    sub = commands.add_parser("submit", help="submit the newest build for review")
    sub.set_defaults(run=submit)
    sub.add_argument("--version", help="the newest build of this version, not the newest of all")
    sub.add_argument("--build", help="this build number, not the newest")
    sub.add_argument("--notes", type=Path, help="file holding What's New, for every localization")
    sub.add_argument("--manual", action="store_true", help="hold it after approval, for `release`")
    sub.add_argument("--phased", action="store_true", help="over seven days, not to everyone at once")
    sub.add_argument("--wait", type=int, default=0, help="minutes to wait for the build's processing")
    sub.add_argument("--dry-run", action="store_true", help="find it all, change nothing")
    args = parser.parse_args(argv)

    try:
        if getattr(args, "notes", None) and not args.notes.exists():
            raise StoreError(f"No notes at {args.notes}.")
        return args.run(load_client(), args)
    except StoreError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))

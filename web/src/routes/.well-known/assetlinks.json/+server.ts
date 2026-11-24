import { json } from "@sveltejs/kit";

/**
 * The SHA-256 fingerprints Play Console lists for the app (App integrity →
 * App signing), Play App Signing's among them, which sign what Play
 * installs.
 */
const PLAY_SHA256 = [
  "F2:1B:87:4D:77:2F:0F:FA:2E:E3:67:36:6F:07:6A:8C:BA:74:81:23:B8:0B:1B:05:2B:E3:43:09:10:55:EC:EE",
  "83:BD:76:F3:C8:87:0F:11:72:CA:1E:E7:48:9F:56:B5:8D:AC:F9:A9:60:E3:F1:8A:16:97:38:F8:49:D2:3F:4E",
  "F5:65:81:2F:78:BC:32:71:00:7D:8E:B0:77:9C:1C:61:CC:2D:69:C8:38:A2:B3:98:9F:DE:F0:DC:10:55:62:20",
];

/** grain-android's upload key (its upload-keystore.jks, alias upload), which signs builds not from Play. */
const UPLOAD_SHA256 =
  "57:E1:22:86:AE:7A:4B:35:E9:BA:E3:5E:AB:BB:94:77:FF:81:7F:08:CB:5E:08:E7:29:10:30:A2:03:BF:B9:45";

/**
 * Android's App Links for Grain's app (`social.grain`): the keys whose
 * builds may open grain.social's links, as the next grain.social answers
 * them too (next/src/routes/.well-known/assetlinks.json on feature/hud).
 * The debug build (`social.grain.debug`) is signed with each machine's own
 * debug key and has none.
 */
export function GET() {
  return json([
    {
      relation: ["delegate_permission/common.handle_all_urls"],
      target: {
        namespace: "android_app",
        package_name: "social.grain",
        sha256_cert_fingerprints: [...PLAY_SHA256, UPLOAD_SHA256],
      },
    },
  ]);
}

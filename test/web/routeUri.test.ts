import { expect, test } from "vitest";
import { routeUri } from "$lib/utils/records";

test("a page's record is named by the URL's handle or DID", () => {
  expect(routeUri("alice.test", "social.grain.gallery", "fog")).toBe(
    "at://alice.test/social.grain.gallery/fog",
  );
  expect(routeUri("did:plc:alice", "social.grain.story", "fog")).toBe(
    "at://did:plc:alice/social.grain.story/fog",
  );
});

test("a handle written with its @ names the record without it", () => {
  expect(routeUri("@alice.test", "social.grain.gallery", "fog")).toBe(
    "at://alice.test/social.grain.gallery/fog",
  );
});

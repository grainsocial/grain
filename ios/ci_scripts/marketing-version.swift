// The marketing version Xcode Cloud archives, which ci_post_clone.sh writes
// into project.yml: project.yml's own (the argument), or past the newest
// version App Store Connect approved, whichever is higher. App Store Connect
// refuses a build whose CFBundleShortVersionString is not above every
// approved version, so once a version is approved, the next build is of the
// one after it, with no commit to bump it.
//
// It asks the App Store Connect API as the key the workflow's environment
// names: ASC_KEY_ID, ASC_ISSUER_ID and ASC_PRIVATE_KEY, the .p8's contents
// (its newlines may be lost). Without them, or should the API fail, it says
// why on stderr and answers project.yml's version: the build goes on as it
// did before. Prints the version alone on stdout.
//
//   swift marketing-version.swift <project.yml's version>

import CryptoKit
import Foundation

let env = ProcessInfo.processInfo.environment
let floor = CommandLine.arguments.dropFirst().first ?? ""
let bundleID = env["BUNDLE_ID"] ?? "social.grain.grain"

func warn(_ message: String) {
  FileHandle.standardError.write(Data("marketing-version: \(message)\n".utf8))
}

/// A version's numbers, "13.1" as [13, 1], or nil for anything else.
func parts(_ version: String) -> [Int]? {
  let parts = version.split(separator: ".", omittingEmptySubsequences: false).map { Int($0) }
  return parts.isEmpty || parts.contains(nil) ? nil : parts.compactMap { $0 }
}

/// Whether a is below b, as App Store Connect compares versions: 13 is 13.0.
func below(_ a: [Int], _ b: [Int]) -> Bool {
  for i in 0..<max(a.count, b.count) {
    let x = i < a.count ? a[i] : 0
    let y = i < b.count ? b[i] : 0
    if x != y { return x < y }
  }
  return false
}

/// States of a version App Store Connect still takes builds of: not yet
/// approved. Any other, approved, released or replaced, is closed, and so
/// is every version up to it.
let open: Set<String> = [
  "PREPARE_FOR_SUBMISSION", "READY_FOR_REVIEW", "WAITING_FOR_REVIEW", "IN_REVIEW",
  "WAITING_FOR_EXPORT_COMPLIANCE", "DEVELOPER_REJECTED", "REJECTED", "METADATA_REJECTED",
  "INVALID_BINARY",
]

func base64url(_ data: Data) -> String {
  data.base64EncodedString()
    .replacingOccurrences(of: "+", with: "-")
    .replacingOccurrences(of: "/", with: "_")
    .replacingOccurrences(of: "=", with: "")
}

/// A token for the API, as Apple's "Generating Tokens for API Requests" has it.
func token(keyID: String, issuer: String, pem: String) throws -> String {
  let body = pem
    .replacingOccurrences(of: "-----BEGIN PRIVATE KEY-----", with: "")
    .replacingOccurrences(of: "-----END PRIVATE KEY-----", with: "")
    .replacingOccurrences(of: "\\n", with: "")
    .filter { !$0.isWhitespace }
  guard let der = Data(base64Encoded: body) else {
    throw Failure("ASC_PRIVATE_KEY is not a .p8 key")
  }
  let key = try P256.Signing.PrivateKey(derRepresentation: der)
  let now = Int(Date().timeIntervalSince1970)
  let header = try JSONSerialization.data(withJSONObject: ["alg": "ES256", "kid": keyID, "typ": "JWT"])
  let claims = try JSONSerialization.data(withJSONObject: [
    "iss": issuer, "iat": now, "exp": now + 600, "aud": "appstoreconnect-v1",
  ])
  let signed = base64url(header) + "." + base64url(claims)
  let signature = try key.signature(for: Data(signed.utf8)).rawRepresentation
  return signed + "." + base64url(signature)
}

struct Failure: Error, CustomStringConvertible {
  let description: String
  init(_ description: String) { self.description = description }
}

func get(_ url: URL, _ token: String) async throws -> [String: Any] {
  var request = URLRequest(url: url, timeoutInterval: 30)
  request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
  let (data, response) = try await URLSession.shared.data(for: request)
  let status = (response as? HTTPURLResponse)?.statusCode ?? 0
  guard status == 200, let json = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
    throw Failure("\(url.path) answered \(status): \(String(decoding: data.prefix(500), as: UTF8.self))")
  }
  return json
}

/// The newest approved version of the app, or nil when none is: of its
/// App Store versions' own numbers, and of the TestFlight versions their
/// builds came from, as App Store version 12 shipped a build of 13, which
/// closed 13.
func newestApproved(_ token: String) async throws -> [Int]? {
  let api = "https://api.appstoreconnect.apple.com/v1"
  var apps = URLComponents(string: "\(api)/apps")!
  apps.queryItems = [URLQueryItem(name: "filter[bundleId]", value: bundleID)]
  let found = try await get(apps.url!, token)
  guard let app = (found["data"] as? [[String: Any]])?.first?["id"] as? String else {
    throw Failure("App Store Connect has no app \(bundleID)")
  }
  var newest: [Int]?
  func see(_ string: String?) {
    guard let v = string.flatMap(parts) else { return }
    if newest.map({ below($0, v) }) ?? true { newest = v }
  }
  var versions = URLComponents(string: "\(api)/apps/\(app)/appStoreVersions")!
  versions.queryItems = [
    URLQueryItem(name: "filter[platform]", value: "IOS"),
    URLQueryItem(name: "fields[appStoreVersions]", value: "versionString,appVersionState,appStoreState"),
    URLQueryItem(name: "limit", value: "200"),
  ]
  var approved: [String] = []
  var next = versions.url
  while let url = next {
    let page = try await get(url, token)
    for version in page["data"] as? [[String: Any]] ?? [] {
      let attributes = version["attributes"] as? [String: Any] ?? [:]
      let state = attributes["appVersionState"] as? String ?? attributes["appStoreState"] as? String ?? ""
      guard !open.contains(state), let id = version["id"] as? String else { continue }
      approved.append(id)
      see(attributes["versionString"] as? String)
    }
    next = ((page["links"] as? [String: Any])?["next"] as? String).flatMap(URL.init(string:))
  }
  guard !approved.isEmpty else { return newest }
  var builds = URLComponents(string: "\(api)/builds")!
  builds.queryItems = [
    URLQueryItem(name: "filter[app]", value: app),
    URLQueryItem(name: "filter[appStoreVersion]", value: approved.joined(separator: ",")),
    URLQueryItem(name: "include", value: "preReleaseVersion"),
    URLQueryItem(name: "fields[builds]", value: "preReleaseVersion"),
    URLQueryItem(name: "fields[preReleaseVersions]", value: "version"),
    URLQueryItem(name: "limit", value: "200"),
  ]
  next = builds.url
  while let url = next {
    let page = try await get(url, token)
    for train in page["included"] as? [[String: Any]] ?? [] {
      see((train["attributes"] as? [String: Any])?["version"] as? String)
    }
    next = ((page["links"] as? [String: Any])?["next"] as? String).flatMap(URL.init(string:))
  }
  return newest
}

guard let floorParts = parts(floor) else {
  warn("project.yml's version \"\(floor)\" is not numbers")
  print(floor)
  exit(0)
}
guard let keyID = env["ASC_KEY_ID"], let issuer = env["ASC_ISSUER_ID"], let pem = env["ASC_PRIVATE_KEY"],
  !keyID.isEmpty, !issuer.isEmpty, !pem.isEmpty
else {
  warn("no ASC_KEY_ID, ASC_ISSUER_ID and ASC_PRIVATE_KEY: \(floor), project.yml's")
  print(floor)
  exit(0)
}
do {
  guard var approved = try await newestApproved(try token(keyID: keyID, issuer: issuer, pem: pem)) else {
    warn("no version approved yet: \(floor), project.yml's")
    print(floor)
    exit(0)
  }
  let newest = approved.map(String.init).joined(separator: ".")
  approved[approved.count - 1] += 1
  let version = below(floorParts, approved) ? approved : floorParts
  warn("\(newest) is the newest approved: \(version.map(String.init).joined(separator: "."))")
  print(version.map(String.init).joined(separator: "."))
} catch {
  warn("\(error): \(floor), project.yml's")
  print(floor)
}

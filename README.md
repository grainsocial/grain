# grain

A photo sharing app built on the AT Protocol.

Users create galleries of photos, browse feeds, leave comments, and follow other photographers.

## Quickstart

```bash
just hud <a HUD checkout>    # a HUD server drawing Grain's views, on 8787
just web                     # the web at http://localhost:5191
```

grain.social's pages are the SvelteKit app in `web/`, drawn from the views
HUD resolves; grain-serve, the Rust server, is its appview: `just serve`.

## Project structure

| Directory            | Purpose                                                    |
| -------------------- | ---------------------------------------------------------- |
| `crates/grain-serve` | grain-serve: the appview, push and backfill                |
| `crates/grain`       | Core library and the `grain` CLI                           |
| `crates/grain-mcp`   | MCP server for moderation                                  |
| `web/`               | grain.social: its app file and views for HUD, SvelteKit    |
| `ios/`, `android/`   | The iOS and Android apps: grain.social in HUD's native shell |
| `lexicons/`          | AT Protocol lexicon schemas                                |
| `harness/`           | Test harness: reference PDS, check scripts, Groups' world  |
| `deploy/`            | Production deploy                                          |

See `AGENTS.md` for detailed development docs.

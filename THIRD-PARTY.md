# Third-party material

| What | Where | License |
|---|---|---|
| git-cowork (Mac app): ported code, design values, app icon, German translations | [michael-smao/git-cowork](https://github.com/michael-smao/git-cowork) (a submodule until 2026-12-10), ports in `crates/`, translations in `crates/core/i18n/mac-de.strings`, icon sizes in `packaging/icons/` | MIT, © smao GmbH |
| Inter typeface | `crates/app/assets/fonts/` | SIL Open Font License 1.1 (`Inter-LICENSE.txt`) |
| JetBrains Mono typeface (2.304) | `crates/app/assets/fonts/` | SIL Open Font License 1.1 (`JetBrainsMono-LICENSE.txt`) |
| GPUI | via `gpui-kit` | Apache-2.0, © Zed Industries |
| GPUI Kit / gpui-component, Lucide icons (embedded by `gpui-kit-assets`) | Cargo dependencies | Apache-2.0 (GPUI Kit), ISC (Lucide) |
| serde_json, sha2 (core: reading host API answers, credential socket names) | Cargo dependencies | MIT or Apache-2.0 |
| image (app: decoding and shrinking profile pictures; GPUI already uses it) | Cargo dependency | MIT or Apache-2.0 |

The Lucide icons are placeholders until git-cowork has its own SVG
icons. The first of those, `crates/app/assets/icons/git-branch.svg`, is Lucide's
git-branch (ISC) with a third dot. Apple's SF Symbols and SF fonts are not used: their license only
allows them on Apple platforms.

GitHub's logo (from `gpui-kit-assets`) marks GitHub accounts, in plain black or
white as [GitHub asks](https://brand.github.com/foundations/logo). It is a
trademark of GitHub, Inc.; git-cowork isn't affiliated with GitHub. GitLab's logo
isn't shown: its [trademark guidelines](https://handbook.gitlab.com/handbook/marketing/brand-experience/trademark-guidelines/)
don't allow it in other programs' interfaces.

Run `cargo tree` for all Rust dependencies.

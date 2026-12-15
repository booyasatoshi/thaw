# Thaw documentation

Plain HTML and CSS for [Thaw](https://github.com/booyasatoshi/thaw), derived from
unfr0zen's website. No build step is required. Repository-relative links support
local preview and a GitHub Pages project path; publication is a separate setup.
No custom domain or analytics endpoint is configured here.

The download page reads Thaw's latest GitHub release and shows only matching Gen3
OTA assets actually present. Current releases do not include desktop installers.
Initial Gen 3 USB setup uses the authenticated Plumage browser wizard described
in the [installation guide](install/index.html); users do not need a local
build. [BUILDING.md](../BUILDING.md) covers developer and advanced recovery tools.
Compatible command, package and file names retain `unfr0zen`; original project
credit remains explicit.

Local preview: `python3 -m http.server -d docs` and open <http://localhost:8000>.

Original copyright and license notices, including upstream and photo credits,
remain in the source. See [LICENSE](../LICENSE).

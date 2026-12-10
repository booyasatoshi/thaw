# Thaw documentation

Plain HTML and CSS for [Thaw](https://github.com/booyasatoshi/thaw), derived from
unfr0zen's website. No build step is required. Repository-relative links support
local preview and a GitHub Pages project path; publication is a separate setup.
No custom domain or analytics endpoint is configured here.

The download page reads Thaw's latest GitHub release and shows only matching Gen3
OTA assets actually present. Current releases do not include desktop installers.
Initial USB setup uses the source-built tools described in
[BUILDING.md](../BUILDING.md). Compatible command, package and file names retain
`unfr0zen`; upstream resources are labeled explicitly.

Local preview: `python3 -m http.server -d docs` and open <http://localhost:8000>.

Original copyright and license notices, including upstream and photo credits,
remain in the source. See [LICENSE](../LICENSE).

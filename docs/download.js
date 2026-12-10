// Thaw currently publishes signed Gen3 firmware, not desktop installers.
const REPO = "booyasatoshi/thaw";

const FILES = [
  [/^unfr0zen-diamond3-v[^/]+\.ota$/, "Download Gen3 OTA"],
  [/^unfr0zen-ota-diamond3-v[^/]+\.tgz$/, "Download signed setup bundle"],
  [/^SHA256SUMS$/, "Checksums"],
  [/^thaw-release\.pub$/, "Release public key"],
  [/^thaw-v[^/]+-build-provenance\.json$/, "Build provenance"],
];

function fillDownloads(box, assets) {
  box.replaceChildren();
  for (const [pattern, label] of FILES) {
    const asset = assets.find((candidate) => pattern.test(candidate.name));
    if (!asset) continue;
    const link = document.createElement("a");
    link.className = "btn btn-dark";
    link.textContent = label;
    link.href = asset.browser_download_url;
    box.append(link);
  }
}

async function loadRelease() {
  const box = document.getElementById("release-files");
  if (!box) return;
  try {
    const response = await fetch(`https://api.github.com/repos/${REPO}/releases/latest`);
    if (!response.ok) return;
    const release = await response.json();
    document.getElementById("version").textContent =
      `${release.tag_name} · ${new Date(release.published_at).toLocaleDateString()}`;
    fillDownloads(box, release.assets);
  } catch {
    // The static link remains usable when the API cannot be reached.
    document.getElementById("version").textContent = "Browse the latest published release";
  }
}

function addCopyButtons() {
  for (const pre of document.querySelectorAll("pre")) {
    const button = document.createElement("button");
    button.className = "copy";
    button.textContent = "copy";
    button.addEventListener("click", async () => {
      await navigator.clipboard.writeText(pre.querySelector("code").textContent);
      button.textContent = "copied";
      setTimeout(() => (button.textContent = "copy"), 1500);
    });
    pre.append(button);
  }
}

addCopyButtons();
loadRelease();

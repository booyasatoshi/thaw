#!/usr/bin/env python3
"""Render the original device artwork and MIT Meteocons static weather art."""

import io
import re
import tarfile
import urllib.request
from pathlib import Path

import cairosvg
from PIL import Image

ROOT = Path(__file__).parent


def svg(body, extra=""):
    return f"""<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128" viewBox="0 0 128 128">
<defs>
<linearGradient id="blue" x1="0" y1="0" x2="1" y2="1"><stop stop-color="#78DBFA"/><stop offset="1" stop-color="#4363CE"/></linearGradient>
<linearGradient id="violet" x1="0" y1="0" x2="1" y2="1"><stop stop-color="#C8A3FF"/><stop offset="1" stop-color="#7359D7"/></linearGradient>
<linearGradient id="mint" x1="0" y1="0" x2="1" y2="1"><stop stop-color="#91F2C9"/><stop offset="1" stop-color="#25B5B1"/></linearGradient>
<linearGradient id="gold" x1="0" y1="0" x2="1" y2="1"><stop stop-color="#FFE394"/><stop offset="1" stop-color="#F3A34E"/></linearGradient>
<linearGradient id="paper" x1="0" y1="0" x2="1" y2="1"><stop stop-color="#F6FBFF"/><stop offset="1" stop-color="#ADC9EA"/></linearGradient>
<linearGradient id="dark" x1="0" y1="0" x2="1" y2="1"><stop stop-color="#435C86"/><stop offset="1" stop-color="#202E50"/></linearGradient>
<linearGradient id="rose" x1="0" y1="0" x2="1" y2="1"><stop stop-color="#FFA8CB"/><stop offset="1" stop-color="#BC62C7"/></linearGradient>
{extra}</defs>{body}</svg>"""


DEVICES = {
    "tv": svg(
        """<ellipse cx="64" cy="113" rx="42" ry="5" fill="#172A55" opacity=".16"/>
<path d="M55 89h18l4 17H51z" fill="url(#dark)"/><rect x="37" y="105" width="54" height="7" rx="3.5" fill="url(#blue)"/>
<rect x="9" y="21" width="110" height="73" rx="11" fill="url(#dark)"/><rect x="14" y="26" width="100" height="62" rx="7" fill="#6474DF"/>
<path d="M21 26h86a7 7 0 0 1 7 7v48a7 7 0 0 1-7 7H21a7 7 0 0 1-7-7V33a7 7 0 0 1 7-7z" fill="url(#sky)"/>
<circle cx="88" cy="44" r="11" fill="#FFDDA0"/><path d="M14 74l28-24 30 27 19-14 23 18v1a6 6 0 0 1-6 6H20a6 6 0 0 1-6-6z" fill="#466BA8"/>
<path d="M14 83l39-14 29 12 32-10v11a6 6 0 0 1-6 6H20a6 6 0 0 1-6-6z" fill="#50C7CC"/>
<path d="M18 32v28l36-31H21a3 3 0 0 0-3 3z" fill="#FFF" opacity=".13"/><circle cx="64" cy="91" r="1.2" fill="#8BE6D2"/>""",
        """<linearGradient id="sky" x1="0" y1="0" x2="1" y2="1"><stop stop-color="#805FD7"/><stop offset=".56" stop-color="#C181D2"/><stop offset="1" stop-color="#F3ABBA"/></linearGradient>""",
    ),
    "speaker": svg("""<ellipse cx="64" cy="117" rx="30" ry="4" fill="#172A55" opacity=".16"/>
<rect x="33" y="9" width="62" height="106" rx="16" fill="url(#violet)"/><rect x="38" y="14" width="52" height="96" rx="12" fill="url(#dark)"/>
<path d="M43 18h42" stroke="#C4BAFF" stroke-width="2" opacity=".6"/><circle cx="64" cy="43" r="16" fill="#141F3C"/><circle cx="64" cy="43" r="11" fill="url(#blue)"/><circle cx="64" cy="43" r="5" fill="#CBE8FD"/>
<circle cx="64" cy="83" r="23" fill="#182341"/><circle cx="64" cy="83" r="19" fill="none" stroke="#B09AEF" stroke-width="3"/><circle cx="64" cy="83" r="13" fill="url(#blue)"/><circle cx="64" cy="83" r="7" fill="#26375A"/>
<rect x="56" y="18" width="16" height="3" rx="1.5" fill="#8FF1D2"/>"""),
    "lamp": svg("""<ellipse cx="64" cy="115" rx="32" ry="5" fill="#172A55" opacity=".16"/>
<rect x="60" y="56" width="8" height="48" rx="4" fill="url(#blue)"/><ellipse cx="64" cy="108" rx="29" ry="8" fill="url(#violet)"/><ellipse cx="64" cy="105" rx="25" ry="6" fill="#B3B3F1"/>
<path d="M40 14h48l18 47c2 5-82 5-80 0z" fill="url(#gold)"/><ellipse cx="66" cy="61" rx="40" ry="8" fill="#E9A04F"/><ellipse cx="66" cy="62" rx="32" ry="5" fill="#FFEFBB"/>
<path d="M43 17h13l-7 39H32z" fill="#FFF" opacity=".2"/><path d="M93 65v13" stroke="#B78C58" stroke-width="2"/><circle cx="93" cy="80" r="3" fill="#FFCF78"/>"""),
    "outdoor-light": svg("""<ellipse cx="66" cy="116" rx="34" ry="5" fill="#172A55" opacity=".16"/>
<rect x="18" y="29" width="12" height="58" rx="5" fill="url(#dark)"/><path d="M27 41h30V25" fill="none" stroke="#506C8B" stroke-width="8" stroke-linecap="round"/>
<path d="M45 35h48l-5 56H50z" fill="url(#gold)"/><path d="M69 11l33 24H36z" fill="url(#mint)"/><rect x="37" y="32" width="65" height="7" rx="3" fill="#318C91"/>
<path d="M46 38l5 54h37l5-54M69 39v52" fill="none" stroke="#315B76" stroke-width="5"/><circle cx="69" cy="63" r="11" fill="#FFF4C2"/><path d="M49 93h41l6 8H43z" fill="url(#dark)"/>
<path d="M69 102v9" stroke="#506A83" stroke-width="5" stroke-linecap="round"/>"""),
    "fan": svg("""<ellipse cx="64" cy="117" rx="34" ry="4" fill="#172A55" opacity=".16"/>
<path d="M58 77h12l5 31H53z" fill="url(#blue)"/><rect x="35" y="106" width="58" height="9" rx="4.5" fill="url(#violet)"/>
<circle cx="64" cy="48" r="39" fill="url(#blue)"/><circle cx="64" cy="48" r="33" fill="#D6F0F7"/>
<path d="M63 45C39 37 39 16 54 17c17 2 19 13 13 29z" fill="url(#mint)"/><path d="M66 48c19-16 39-5 30 8-10 14-21 11-31-3z" fill="url(#violet)"/><path d="M62 51c4 25-15 35-23 22-8-15 0-23 18-24z" fill="url(#blue)"/>
<circle cx="64" cy="48" r="26" fill="none" stroke="#54729A" opacity=".32"/><path d="M28 48h72M64 12v72M38 22l52 52M38 74l52-52" stroke="#527393" stroke-width="1.5" opacity=".35"/><circle cx="64" cy="48" r="8" fill="url(#gold)"/><circle cx="64" cy="48" r="3" fill="#FFF5C5"/>"""),
    "blinds": svg("""<ellipse cx="64" cy="117" rx="39" ry="4" fill="#172A55" opacity=".14"/>
<rect x="20" y="12" width="88" height="101" rx="8" fill="url(#blue)"/><rect x="27" y="20" width="74" height="85" rx="3" fill="#D7EFF8"/>
<path d="M64 20v85M27 62h74" stroke="#9CC4E5" stroke-width="4"/><path d="M31 22h65v9H31zm0 15h65v9H31zm0 15h65v9H31zm0 15h65v9H31zm0 15h65v9H31z" fill="url(#paper)"/>
<path d="M31 31h65M31 46h65M31 61h65M31 76h65M31 91h65" stroke="#7898C9" stroke-width="2"/><path d="M36 22v69M91 22v69" stroke="#FCF8E8" stroke-width="2"/>
<rect x="17" y="10" width="94" height="12" rx="5" fill="url(#violet)"/><path d="M113 24v62" stroke="#CAB478" stroke-width="2"/><rect x="110" y="84" width="6" height="13" rx="3" fill="url(#gold)"/>"""),
    "thermostat": svg("""<ellipse cx="64" cy="117" rx="40" ry="4" fill="#172A55" opacity=".16"/>
<circle cx="64" cy="62" r="51" fill="url(#blue)"/><circle cx="64" cy="62" r="45" fill="url(#dark)"/><circle cx="64" cy="62" r="37" fill="#273958"/>
<path d="M38 88a37 37 0 1 1 52 0" fill="none" stroke="#53678A" stroke-width="5" stroke-linecap="round"/><path d="M38 88a37 37 0 0 1 39-58" fill="none" stroke="#87E7CE" stroke-width="5" stroke-linecap="round"/>
<circle cx="77" cy="30" r="5" fill="#FFCEA4"/><text x="64" y="71" text-anchor="middle" font-family="DejaVu Sans,sans-serif" font-size="31" font-weight="400" fill="#F4F7FF">22°</text>
<path d="M60 87c0-5 8-8 10-8 0 7-4 11-10 8z" fill="#91EABF"/><path d="M31 28a44 44 0 0 1 39-9" fill="none" stroke="#FFF" stroke-width="2" opacity=".3"/>"""),
    "security": svg("""<ellipse cx="64" cy="116" rx="36" ry="4" fill="#172A55" opacity=".14"/>
<path d="M64 10c13 10 30 13 43 15v34c0 26-19 44-43 56-24-12-43-30-43-56V25c13-2 30-5 43-15z" fill="url(#blue)"/>
<path d="M64 17c12 8 26 12 36 14v28c0 21-15 37-36 48-21-11-36-27-36-48V31c10-2 24-6 36-14z" fill="url(#mint)"/>
<path d="M64 20v83C44 92 31 77 31 59V33c10-3 23-6 33-13z" fill="#FFF" opacity=".12"/><circle cx="64" cy="61" r="25" fill="#256B88" opacity=".32"/>
<path d="M49 61l10 10 20-23" fill="none" stroke="#F3FFF7" stroke-width="8" stroke-linecap="round" stroke-linejoin="round"/>"""),
    "camera": svg("""<ellipse cx="66" cy="116" rx="37" ry="4" fill="#172A55" opacity=".16"/>
<path d="M63 76v23l20 10" fill="none" stroke="#5877A0" stroke-width="10" stroke-linecap="round"/><ellipse cx="81" cy="108" rx="23" ry="7" fill="url(#violet)"/>
<rect x="17" y="21" width="95" height="61" rx="22" fill="url(#paper)"/><path d="M38 25h53a17 17 0 0 1 17 17v18H29V36a11 11 0 0 1 9-11z" fill="#FFF" opacity=".45"/>
<circle cx="67" cy="51" r="29" fill="url(#dark)"/><circle cx="67" cy="51" r="22" fill="#182844"/><circle cx="67" cy="51" r="16" fill="url(#blue)"/><circle cx="67" cy="51" r="9" fill="#2D3772"/><circle cx="61" cy="45" r="5" fill="#BDEAFF" opacity=".85"/>
<circle cx="101" cy="39" r="3" fill="#40D7A9"/>"""),
    "scene": svg("""<ellipse cx="64" cy="117" rx="42" ry="4" fill="#172A55" opacity=".14"/>
<rect x="20" y="21" width="76" height="90" rx="17" fill="url(#blue)" transform="rotate(-12 58 66)"/>
<rect x="31" y="13" width="76" height="90" rx="17" fill="url(#violet)" transform="rotate(8 69 58)"/>
<rect x="30" y="18" width="71" height="89" rx="16" fill="url(#rose)"/><path d="M44 22h43" stroke="#FFE0F2" stroke-width="2" opacity=".6"/>
<path d="M71 34L48 66h17l-5 25 24-35H67z" fill="url(#gold)"/><path d="M23 30l2-6 2 6 6 2-6 2-2 6-2-6-6-2zM105 79l2-7 2 7 7 2-7 2-2 7-2-7-7-2z" fill="#A2F3DD"/>"""),
}


def normalise(name, source, size):
    """Make the artwork fill a square consistently, with a small safe margin."""
    high = Image.open(
        io.BytesIO(cairosvg.svg2png(bytestring=source.encode(), output_width=512, output_height=512))
    ).convert("RGBA")
    bounds = high.getchannel("A").getbbox()
    if not bounds:
        raise ValueError(name)
    original = re.search(r'viewBox="([^"]+)"', source)
    vx, vy, vw, vh = map(float, original.group(1).split())
    x0, y0, x1, y1 = bounds
    width, height = (x1 - x0) * vw / 512, (y1 - y0) * vh / 512
    side = max(width, height) / 0.91
    cx, cy = vx + (x0 + x1) * vw / 1024, vy + (y0 + y1) * vh / 1024
    view = f'viewBox="{cx - side / 2:.4f} {cy - side / 2:.4f} {side:.4f} {side:.4f}"'
    source = source[: original.start()] + view + source[original.end() :]
    (ROOT / f"{name}.svg").write_text(source)
    png = cairosvg.svg2png(bytestring=source.encode(), output_width=size, output_height=size)
    Image.open(io.BytesIO(png)).convert("RGBA").save(ROOT / f"{name}.png", optimize=True)


for name, source in DEVICES.items():
    normalise(name, source, 128)

package = urllib.request.urlopen("https://registry.npmjs.org/@meteocons/svg-static/-/svg-static-0.1.0.tgz").read()
archive = tarfile.open(fileobj=io.BytesIO(package), mode="r:gz")
weather = {
    "sunny": "clear-day",
    "clear-night": "clear-night",
    "partly-cloudy": "partly-cloudy-day",
    "cloudy": "overcast",
    "rain": "rain",
    "snow": "snow",
    "thunder": "thunderstorms-rain",
    "fog": "fog",
    "wind": "wind",
    "hail": "hail",
    "sleet": "sleet",
}
for name, upstream in weather.items():
    source = archive.extractfile(f"package/fill/{upstream}.svg").read().decode()
    normalise(f"weather-{name}", source, 160)
(ROOT / "METEOCONS-LICENSE.txt").write_bytes(archive.extractfile("package/LICENSE").read())
(ROOT / "README.md").write_text("""# Colour illustrations

Device SVG artwork is original to this Aurora/Porcelain customization and is
provided under the repository's GPL-3.0 licence. The SVG sources are retained
beside the raster assets so the Home Assistant preview can use identical art.

`weather-*.svg` is derived from Bas Milius's Meteocons **fill** static icons,
@meteocons/svg-static 0.1.0, https://github.com/basmilius/meteocons (MIT).
The viewBoxes are cropped to consistent visual bounds. Its copyright and
licence are retained in METEOCONS-LICENSE.txt.

`generate.py` normalizes transparent artwork and renders the embedded PNGs.
Device PNGs are 128 pixels; weather PNGs are 160 pixels. Native drawing
preserves the art's RGB and alpha on all themes.
""")
print(f"Rendered {len(DEVICES)} original device and {len(weather)} Meteocons weather illustrations.")

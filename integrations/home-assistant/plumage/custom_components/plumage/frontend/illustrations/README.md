# Colour illustrations

Device SVG artwork is original to this Aurora/Porcelain customization and is
provided under the repository's GPL-3.0 licence. The SVG sources are retained
beside the raster assets so the Home Assistant preview can use identical art.

`weather-*.svg` is derived from Bas Milius's Meteocons **fill** static icons,
@meteocons/svg-static 0.1.0, [Meteocons](https://github.com/basmilius/meteocons) (MIT).
The viewBoxes are cropped to consistent visual bounds. Its copyright and
licence are retained in METEOCONS-LICENSE.txt.

`generate.py` normalizes transparent artwork and renders the embedded PNGs.
The 21 dimensional PNGs are 256 pixels and match the native panel renderer.
Drawing preserves their RGB and transparency on every theme.

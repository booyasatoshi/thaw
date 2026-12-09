# Control artwork

The embedded PNGs are the dimensional device and weather artwork used by
Thaw's custom themes. They are included in the application
binary, so signed software updates carry the matching artwork with the renderer.
They are provided under this repository's GPL-3.0 licence.

The SVGs are earlier vector artwork retained as source references. Device SVGs
are original to this customization. Weather SVGs derive from Bas Milius's
Meteocons fill icons (@meteocons/svg-static 0.1.0), under the MIT licence retained
in METEOCONS-LICENSE.txt. The legacy generate.py script regenerates those vector
variants; it does not recreate the dimensional PNGs.

The optional /media/data/thaw-artwork directory can hold replacement PNGs;
existing artwork is moved there from its legacy directory without replacing
an existing destination. THAW_ARTWORK_DIR can select another directory. Existing
FLEDGE_ARTWORK_DIR configurations are accepted for compatibility. Overrides are
optional: the embedded artwork is complete and requires no external files.

# Shared dimensional artwork

These transparent PNGs are shared by every Plumage theme. Home Assistant
selects catalogue slugs from an entity's domain, device class, name, icon and
device metadata; the browser and thermostat receive the same choice. Doors,
gates, garage doors and curtains select open/closed images from live state.

The expanded artwork was generated for this project with OpenAI's built-in
image generation tool. Prompts, subjects, categories and file hashes are
retained in `catalog.json`. Delivery images are 320 × 320 RGBA PNGs; original
masters are retained in the author's local artwork workspace. Existing device
and weather PNGs are retained at their original sizes and provenance.

The thermostat receives only referenced assets through retained MQTT topics
`nestlocal/<serial>/set/art/@artwork/<slug>`. This keeps new catalogue additions
out of the firmware binary. Existing embedded artwork remains available as a
fallback when a supplied image is missing.

Room photographs are processed from explicitly assigned Home Assistant areas
and travel separately as local RGBA data. They are not part of this catalogue
and are never written into the source repository.

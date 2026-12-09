// Renderer contracts run without HA or a browser. Visual checks use the real panel.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const source = fs.readFileSync(path.join(__dirname, "../custom_components/plumage/frontend/plumage-panel.js"), "utf8");
const sandbox = {
    HTMLElement: class {},
    customElements: { define() {} },
    document: {
        createElement: () => ({ getContext: () => ({ measureText: (text) => ({ width: String(text).length * 12 }) }) }),
    },
};
vm.createContext(sandbox);
vm.runInContext(source + "\nglobalThis.renderer={Face,porcelainCard,glanceFace,DEVICE_THEMES,themeLook};", sandbox);
const { Face, porcelainCard, glanceFace, DEVICE_THEMES, themeLook } = sandbox.renderer;

const climate = {
    kind: "climate",
    id: "climate.study",
    name: "Living room",
    icon: "mdi:thermostat",
    mode: "heat",
    action: "heating",
    current: 70,
    target: 72,
    min: 50,
    max: 90,
    unit: "°F",
};
for (const theme of ["cobalt", "juniper", "ember", "aurora", "plumage"]) {
    const face = new Face(theme);
    porcelainCard(face, climate);
    assert.match(face.html(), /thermostat\.png/);
    assert.match(face.html(), />72</);
    const photo = new Face(theme);
    const image = "data:image/png;base64,cHJldmlldy1maXh0dXJl";
    porcelainCard(photo, { ...climate, area_photo: { picture: "/api/image/serve/example/256x256", image } });
    assert.match(photo.html(), /room-photo/);
    assert.match(photo.html(), /photo-prepared/);
    assert.ok(photo.html().includes(image));
    assert.match(photo.html(), /data-art-fallback="\/plumage_static\/artwork\/thermostat\.png/);

    for (const artwork of ["door-open", "door-closed", "vacuum-roborock", "solar-inverter"]) {
        const reading = new Face(theme);
        glanceFace(reading, { layout: "number", artwork, big: { label: "Reading", value: "Open" } }, [], null, 0);
        assert.ok(reading.html().includes(`/artwork/${artwork}.png`), `${theme} lost ${artwork}`);
    }
}
for (const theme of ["cobalt", "juniper", "ember"]) {
    assert.equal(themeLook(theme.toUpperCase()), theme);
    assert.ok(DEVICE_THEMES[theme]);
    const face = new Face(theme);
    porcelainCard(face, climate);
    assert.ok(face.defs.filter((x) => x.includes("Gradient")).length >= 3, "Layered gradient missing");
}
assert.equal(themeLook("Fledge"), "plumage");
assert.equal(themeLook("Classic Nest"), "nest");
assert.equal(new Face("nest").plumage, false);
assert.equal(Object.keys(DEVICE_THEMES).length, 6);
console.log("Theme, shared artwork, area photo, and telemetry renderer contracts passed.");

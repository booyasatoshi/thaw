"""Shared semantic artwork selection for the device and browser preview.

Only catalogue slugs cross the wire. Entity/device metadata is resolved here
so the thermostat and its preview never guess different device types.
"""

from __future__ import annotations

import re
from collections.abc import Callable, Mapping
from typing import Any

CATALOG = frozenset(
    """tv speaker lamp outdoor-light fan blinds thermostat security camera scene
    weather-sunny weather-clear-night weather-partly-cloudy weather-cloudy weather-rain
    weather-snow weather-thunder weather-fog weather-wind weather-hail weather-sleet
    weather-lightning weather-tornado weather-flood weather-overcast weather-heat-alert
    light-bulb chandelier flood-lights garage-open garage-closed gate-open gate-closed
    pin-pad ceiling-fan washer dryer solar-panel solar-inverter solar-battery solar-grid
    solar-export solar-import voice-speaker location-pin apple-tv hue-bulb temperature-sensor
    delivery email calendar air-quality tv-remote water-heater vacuum-roborock vacuum-roomba
    pushover plex sonos shopping-list laser-printer unifi-access-point unifi-switch unifi-router
    security-camera synology-nas doorbell-camera ev-charger water-leak water-valve
    irrigation-valve pool-pump cat-feeder fridge bluetooth bitcoin diffuser coffee-maker
    curtains-open curtains-closed space-heater formula-one door-open door-closed siren starlink
    vestaboard vw-golf-electric tesla battery humidity motion smoke co2 power-plug""".split()
)


def resolve(
    entity_id: str,
    state: str = "",
    attributes: Mapping[str, Any] | None = None,
    manufacturer: str | None = None,
    model: str | None = None,
) -> str:
    """An entity's specific image, falling back to its semantic device kind."""
    a = attributes or {}
    domain = entity_id.partition(".")[0]
    device_class = str(a.get("device_class") or "").lower()
    hint = " ".join(
        str(v or "")
        for v in (
            entity_id,
            a.get("friendly_name"),
            a.get("icon"),
            manufacturer,
            model,
            a.get("manufacturer"),
            a.get("model"),
            a.get("model_id"),
        )
    ).lower()
    words = re.findall(r"[a-z0-9]+", hint)
    tokens = set(words)
    phrase_hint = " ".join(words)

    def has(*words: str) -> bool:
        return any(word in tokens or (" " in word and word in phrase_hint) for word in words)

    opened = state in ("open", "opening", "on", "unlocked")
    suffix = "open" if opened else "closed"

    if domain == "weather":
        return {
            "sunny": "weather-sunny",
            "clear-night": "weather-clear-night",
            "partlycloudy": "weather-partly-cloudy",
            "cloudy": "weather-overcast",
            "rainy": "weather-rain",
            "pouring": "weather-rain",
            "snowy": "weather-snow",
            "snowy-rainy": "weather-sleet",
            "lightning": "weather-lightning",
            "lightning-rainy": "weather-thunder",
            "fog": "weather-fog",
            "hail": "weather-hail",
            "windy": "weather-wind",
            "windy-variant": "weather-wind",
            "exceptional": "weather-heat-alert",
        }.get(state, "weather-cloudy")
    if has("keypad", "pinpad", "dialpad", "pin pad"):
        return "pin-pad"
    if domain in ("sensor", "binary_sensor", "event", "update"):
        if has("tornado"):
            return "weather-tornado"
        if has("lightning"):
            return "weather-lightning"
        if has("overcast"):
            return "weather-overcast"
        if has("flood", "flooding") and has("alert", "warning", "weather"):
            return "weather-flood"
        if has("heatwave") or has("heat") and has("alert", "warning"):
            return "weather-heat-alert"
    if domain == "cover" or (
        domain == "binary_sensor" and device_class in ("door", "window", "opening", "garage_door")
    ):
        if device_class in ("garage", "garage_door") or has("garage"):
            return f"garage-{suffix}"
        if device_class == "gate" or has("gate"):
            return f"gate-{suffix}"
        if device_class == "curtain" or has("curtain", "curtains", "drapes"):
            return f"curtains-{suffix}"
        if device_class in ("blind", "shade", "shutter", "awning") or has("blind", "blinds", "shades", "shutter"):
            return "blinds"
        return f"door-{suffix}"
    if domain == "light":
        if has("hue") or "signify" in hint:
            return "hue-bulb"
        if has("chandelier"):
            return "chandelier"
        if has("flood", "floodlight", "floodlights"):
            return "flood-lights"
        if has("outdoor", "outside", "porch", "garden", "patio", "lantern", "exterior"):
            return "outdoor-light"
        return "lamp" if has("lamp", "floor", "desk", "table") else "light-bulb"
    if domain == "media_player":
        if has("apple tv", "appletv"):
            return "apple-tv"
        if has("sonos"):
            return "sonos"
        if has("plex"):
            return "plex"
        if has("echo", "alexa", "homepod", "nest audio", "nest mini"):
            return "voice-speaker"
        return "tv" if device_class == "tv" or has("tv", "television", "chromecast") else "speaker"
    if domain == "vacuum":
        return "vacuum-roborock" if has("roborock", "dreame") else "vacuum-roomba"
    if domain == "camera":
        return "doorbell-camera" if has("doorbell", "intercom") else "security-camera"
    if domain == "climate":
        return "space-heater" if has("space heater", "spaceheater", "heater") and not has("nest") else "thermostat"
    if domain in ("person", "device_tracker"):
        if has("tesla"):
            return "tesla"
        if has("golf", "volkswagen"):
            return "vw-golf-electric"
        return "location-pin"
    if domain == "water_heater":
        return "water-heater"
    if domain == "remote":
        return "tv-remote"
    if domain == "calendar":
        return "calendar"
    if domain == "todo":
        return "shopping-list"
    if domain == "siren":
        return "siren"
    if domain == "valve":
        return "irrigation-valve" if has("irrigation", "sprinkler", "garden") else "water-valve"
    if domain == "humidifier":
        return "diffuser"
    if domain in ("lock", "alarm_control_panel"):
        return "security"
    if domain == "fan":
        return "ceiling-fan" if has("ceiling") else "fan"

    # Named appliances and integrations also expose sensors, switches and
    # buttons; resolve those before generic measurement/device classes.
    for words, slug in (
        (("bitcoin", "btc"), "bitcoin"),
        (("pushover",), "pushover"),
        (("vestaboard",), "vestaboard"),
        (("starlink",), "starlink"),
        (("synology", "diskstation", "nas"), "synology-nas"),
        (("bluetooth",), "bluetooth"),
        (("roborock",), "vacuum-roborock"),
        (("roomba", "irobot"), "vacuum-roomba"),
        (("printer", "laserjet", "laserprinter"), "laser-printer"),
        (("washer", "washing", "washingmachine"), "washer"),
        (("dryer", "tumble"), "dryer"),
        (("fridge", "refrigerator", "freezer"), "fridge"),
        (("coffee", "coffeemaker", "espresso"), "coffee-maker"),
        (("feeder", "catfeeder"), "cat-feeder"),
        (("diffuser",), "diffuser"),
        (("delivery", "deliveries", "package", "packages", "parcel", "parcels"), "delivery"),
        (("email", "mail", "gmail", "envelope"), "email"),
        (("calendar",), "calendar"),
        (("formula one", "formula 1", "formula1", "f1"), "formula-one"),
        (("water heater", "waterheater", "water boiler", "boiler"), "water-heater"),
    ):
        if has(*words):
            return slug
    if has("unifi", "ubiquiti"):
        if has("doorbell") or "doorbell" in hint:
            return "doorbell-camera"
        if has("camera", "protect", "g3", "g4", "g5", "g6") or any(token.startswith("uvc") for token in tokens):
            return "security-camera"
        if has("switch", "usw", "flex") or any(token.startswith("usw") for token in tokens):
            return "unifi-switch"
        if has("router", "gateway", "udm", "uxg", "cloudgateway") or any(
            token.startswith(("udm", "uxg", "ucg")) for token in tokens
        ):
            return "unifi-router"
        return "unifi-access-point"
    if has("powerwall"):
        return "solar-battery"
    if has("solar", "photovoltaic", "pv", "solaredge", "enphase", "fronius", "sma"):
        if has("inverter"):
            return "solar-inverter"
        if device_class == "battery" or has("battery", "storage", "powerwall"):
            return "solar-battery"
        if has("export", "exported", "feed"):
            return "solar-export"
        if has("import", "imported"):
            return "solar-import"
        if has("grid"):
            return "solar-grid"
        return "solar-inverter" if has("solaredge", "enphase", "fronius", "sma") else "solar-panel"
    if has("grid") and device_class in ("energy", "power"):
        return (
            "solar-export"
            if has("export", "exported")
            else "solar-import"
            if has("import", "imported")
            else "solar-grid"
        )
    if has("charger", "evse", "ev charger"):
        return "ev-charger"
    if has("pool") and has("pump"):
        return "pool-pump"
    if has("irrigation", "sprinkler"):
        return "irrigation-valve"
    if has("sonos"):
        return "sonos"
    if has("plex"):
        return "plex"
    if has("tesla"):
        return "tesla"
    if has("golf", "volkswagen"):
        return "vw-golf-electric"
    for words, slug in (
        (("co2", "carbon dioxide"), "co2"),
        (("humidity",), "humidity"),
        (("motion", "occupancy"), "motion"),
        (("smoke",), "smoke"),
        (("temperature", "thermometer"), "temperature-sensor"),
        (("battery",), "battery"),
        (("leak", "moisture"), "water-leak"),
    ):
        if has(*words):
            return slug
    return {
        "temperature": "temperature-sensor",
        "humidity": "humidity",
        "moisture": "water-leak",
        "carbon_dioxide": "co2",
        "carbon_monoxide": "smoke",
        "pm25": "air-quality",
        "pm10": "air-quality",
        "aqi": "air-quality",
        "volatile_organic_compounds": "air-quality",
        "motion": "motion",
        "occupancy": "motion",
        "presence": "location-pin",
        "smoke": "smoke",
        "battery": "battery",
        "power": "power-plug",
        "energy": "power-plug",
        "outlet": "power-plug",
    }.get(
        device_class,
        "scene" if domain in ("scene", "script", "button", "input_button", "select", "input_select") else "power-plug",
    )


def decorate(card: dict[str, Any], entity_id: str, slug_of: Callable[[str], str]) -> dict[str, Any]:
    """Attach the same selection to cards, light controls and read-only faces."""
    slug = slug_of(entity_id)
    out = {**card, "artwork": slug}
    for key in ("lights", "members"):
        if key in out:
            out[key] = [{**light, "artwork": slug_of(light["id"])} for light in out[key]]
    if out.get("kind") == "face" and isinstance(out.get("glance"), Mapping):
        glance = {**out["glance"], "artwork": slug}
        if isinstance(glance.get("big"), Mapping):
            glance["big"] = {**glance["big"], "artwork": slug}
        out["glance"] = glance
    return out


def referenced(value: Any) -> set[str]:
    """Catalogue assets needed by a published UI, including child controls."""
    if isinstance(value, Mapping):
        found = {value["artwork"]} if value.get("artwork") in CATALOG else set()
        return found.union(*(referenced(v) for v in value.values()))
    if isinstance(value, (list, tuple)):
        return set().union(*(referenced(v) for v in value))
    return set()

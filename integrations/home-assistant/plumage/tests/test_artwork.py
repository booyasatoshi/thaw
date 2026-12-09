"""Semantic art and private room photos reach the Nest and preview together."""

import base64
import json
from datetime import timedelta
from io import BytesIO
from unittest.mock import AsyncMock, patch

import pytest
from homeassistant.components.mqtt.const import MQTT_CONNECTION_STATE
from homeassistant.core import State
from homeassistant.helpers import area_registry as ar
from homeassistant.helpers import device_registry as dr
from homeassistant.helpers import entity_registry as er
from homeassistant.helpers.dispatcher import async_dispatcher_send
from homeassistant.util import dt as dt_util
from PIL import Image
from pytest_homeassistant_custom_component.common import MockConfigEntry, async_fire_time_changed

from custom_components.plumage import Thermostat, _area_image_path, art, artwork, cards
from custom_components.plumage.const import DOMAIN, DOMAINS

SERIAL = "09AB01AC36230301"


@pytest.mark.parametrize(
    ("entity", "state", "attributes", "manufacturer", "model", "expected"),
    [
        ("media_player.den", "playing", {}, "Apple", "Apple TV 4K", "apple-tv"),
        ("media_player.den", "playing", {}, "Sonos", "Era 100", "sonos"),
        ("light.table", "on", {}, "Signify", "Hue white", "hue-bulb"),
        ("light.chandelier", "on", {}, None, None, "chandelier"),
        ("cover.garage", "open", {"device_class": "garage"}, None, None, "garage-open"),
        ("cover.garage", "closed", {"device_class": "garage"}, None, None, "garage-closed"),
        ("binary_sensor.front_door", "on", {"device_class": "door"}, None, None, "door-open"),
        ("cover.drapes", "closed", {"device_class": "curtain"}, None, None, "curtains-closed"),
        ("sensor.solar_export", "120", {"device_class": "power"}, None, None, "solar-export"),
        ("sensor.bitcoin_price", "100000", {}, None, None, "bitcoin"),
        ("vacuum.downstairs", "cleaning", {}, "Roborock", "S8", "vacuum-roborock"),
        ("device_tracker.phone", "home", {}, None, None, "location-pin"),
        ("sensor.upstairs", "72", {"device_class": "temperature"}, None, None, "temperature-sensor"),
        ("sensor.unknown", "12", {}, None, None, "power-plug"),
        ("sensor.satoshi_estates_power", "12", {"device_class": "power"}, None, None, "power-plug"),
        ("sensor.camera_signal", "95", {}, "Ubiquiti", "UVC-G4-PRO", "security-camera"),
        ("sensor.keypad", "online", {"icon": "mdi:dialpad"}, None, None, "pin-pad"),
        ("event.formula_1", "race", {}, None, None, "formula-one"),
        ("sensor.flood_alert", "on", {}, None, None, "weather-flood"),
        ("sensor.packages", "2", {}, None, None, "delivery"),
    ],
)
def test_artwork_uses_registry_identity_and_state(entity, state, attributes, manufacturer, model, expected):
    assert artwork.resolve(entity, state, attributes, manufacturer, model) == expected
    assert expected in artwork.CATALOG


def test_read_only_entities_are_faces_and_never_accept_switching_commands():
    for entity, state in (("vacuum.downstairs", "cleaning"), ("person.alex", "home")):
        value = State(entity, state, {"friendly_name": "Downstairs"})
        assert entity.partition(".")[0] in DOMAINS
        shown = cards.card(value)
        assert shown["kind"] == "face" and shown["actions"] == []
        decorated = artwork.decorate(shown, entity, lambda entity: artwork.resolve(entity))
        assert decorated["artwork"] == decorated["glance"]["artwork"] == decorated["glance"]["big"]["artwork"]
        for action in ("on", "off", "run", "select", "temperature", "position"):
            assert (
                cards.command(
                    {"id": entity, "action": action, "value": 50, "option": "On"},
                    [entity],
                    lambda _, value=value: value,
                )
                is None
            )


def test_area_photo_preserves_alpha_and_feathers_edges():
    data = BytesIO()
    Image.new("RGBA", (640, 320), (60, 120, 180, 192)).save(data, "PNG")
    png = art.area_photo(data.getvalue())
    with Image.open(BytesIO(png)) as image:
        assert image.mode == "RGBA" and image.size == (256, 256)
        assert image.getpixel((128, 128))[3] == 192
        assert all(
            abs(actual - expected) <= 1
            for actual, expected in zip(image.getpixel((128, 128))[:3], (60, 120, 180), strict=True)
        )
        assert image.getpixel((0, 0))[3] == 0 and image.getpixel((128, 0))[3] == 0
        assert 0 < image.getpixel((128, 16))[3] < 192
    assert art.area_photo(b"not a picture") is None


def test_room_photo_sources_cannot_escape_ha_local_storage(hass, tmp_path):
    hass.config.config_dir = str(tmp_path)
    assert _area_image_path(hass, "/api/image/serve/abc123/512x512") == tmp_path / "image/abc123/original"
    assert _area_image_path(hass, "/local/rooms/dining.jpg?rev=2") == tmp_path / "www/rooms/dining.jpg"
    for unsafe in (
        "https://example.com/photo.jpg",
        "http://127.0.0.1/private",
        "//example.com/photo.jpg",
        "/local/../secrets.yaml",
        "/local/%2e%2e/secrets.yaml",
        "/api/image/serve/../original",
    ):
        assert _area_image_path(hass, unsafe) is None
    (tmp_path / "www").mkdir()
    (tmp_path / "www/outside").symlink_to(tmp_path)
    assert _area_image_path(hass, "/local/outside/secrets.yaml") is None


async def test_room_photos_follow_area_assignments_and_clear_when_invalid(hass, mqtt_mock, tmp_path):
    hass.config.config_dir = str(tmp_path)
    www = tmp_path / "www"
    www.mkdir()
    photo = www / "dining.png"
    Image.new("RGB", (600, 400), (120, 160, 190)).save(photo)
    area = ar.async_get(hass).async_create("Dining Room", picture="/local/dining.png")
    mqtt_entry = hass.config_entries.async_entries("mqtt")[0]
    device = dr.async_get(hass).async_get_or_create(
        config_entry_id=mqtt_entry.entry_id,
        identifiers={("mqtt", f"nestlocal_{SERIAL.lower()}")},
        name="Nest Thermostat",
        serial_number=SERIAL,
    )
    dr.async_get(hass).async_update_device(device.id, name_by_user="Dining Room Nest")
    entry = MockConfigEntry(domain=DOMAIN, data={"serial": SERIAL}, options={"entities": []})
    running = Thermostat(hass, entry)
    topic = f"nestlocal/{SERIAL}/set/art/@thermostat"

    def sent():
        return [call.args[1] for call in mqtt_mock.async_publish.call_args_list if call.args[0] == topic]

    await running._sync_area_art()
    assert running.photo_preview() is None and sent()[-1] == b"", "a room name alone never assigns a room photo"
    dr.async_get(hass).async_update_device(device.id, area_id=area.id)
    await running._sync_area_art()
    assert sent()[-1].startswith(b"\x89PNG")
    metadata = running.photo_preview()
    assert metadata["area_id"] == area.id and metadata["picture"] == "/local/dining.png"
    assert base64.b64decode(metadata["image"].split(",", 1)[1]) == sent()[-1]
    count = len(sent())
    await running._sync_area_art()
    assert len(sent()) == count, "the same revision is not decoded or published again"

    ar.async_get(hass).async_update(area.id, picture="https://example.com/private.jpg")
    await running._sync_area_art()
    assert sent()[-1] == b"" and running.photo_preview() is None
    ar.async_get(hass).async_update(area.id, picture="/local/dining.png")
    await running._sync_area_art()
    photo.write_bytes(b"corrupt image")
    await running._sync_area_art()
    assert sent()[-1] == b"" and running.photo_preview() is None

    # Moving the explicitly assigned device follows its new room.
    second = ar.async_get(hass).async_create("Office", picture="/local/dining.png")
    dr.async_get(hass).async_update_device(device.id, area_id=second.id)
    photo.unlink()
    await running._sync_area_art()
    assert running.photo_preview() is None, "deleted images remove the reference"


async def test_remote_climate_uses_its_entity_area_and_generic_nest_does_not_guess(hass, mqtt_mock, tmp_path):
    hass.config.config_dir = str(tmp_path)
    (tmp_path / "www").mkdir()
    Image.new("RGB", (256, 256), (80, 130, 90)).save(tmp_path / "www/office.png")
    area = ar.async_get(hass).async_create("Office", picture="/local/office.png")
    mqtt_entry = hass.config_entries.async_entries("mqtt")[0]
    registered = er.async_get(hass).async_get_or_create(
        "climate", "mqtt", "office", config_entry=mqtt_entry, suggested_object_id="office"
    )
    er.async_get(hass).async_update_entity(registered.entity_id, area_id=area.id)
    hass.states.async_set("climate.office", "heat", {"temperature": 72})
    entry = MockConfigEntry(domain=DOMAIN, data={"serial": SERIAL}, options={"entities": ["climate.office"]})
    running = Thermostat(hass, entry)
    await running._sync_area_art()
    assert running.photo_preview() is None
    shown = running.decorate_card(cards.card(hass.states.get("climate.office")), "climate.office")
    assert shown["artwork"] == "thermostat" and shown["picture"] == "climate.office"
    ar.async_get(hass).async_delete(area.id)
    await running._sync_area_art()
    assert "picture" not in running.decorate_card(cards.card(hass.states.get("climate.office")), "climate.office")


async def test_notifications_reference_selected_catalog_art_before_the_alert(hass, mqtt_mock):
    entry = MockConfigEntry(domain=DOMAIN, data={"serial": SERIAL}, options={"entities": []})
    running = Thermostat(hass, entry)
    with patch.object(running, "_sync_catalog", new_callable=AsyncMock) as catalog:
        await running.async_notify(
            "delivery", {"title": "Delivery", "message": "Two packages are here", "icon": "mdi:package"}
        )
        catalog.assert_awaited_once_with({"artwork": "delivery"})
    payloads = [
        json.loads(call.args[1])
        for call in mqtt_mock.async_publish.call_args_list
        if call.args[0] == f"nestlocal/{SERIAL}/set/alert"
    ]
    assert payloads[-1]["artwork"] == "delivery" and payloads[-1]["picture"] is None


async def test_registry_events_republish_photo_references_and_clear_deleted_rooms(hass, mqtt_mock, tmp_path):
    hass.config.config_dir = str(tmp_path)
    (tmp_path / "www").mkdir()
    Image.new("RGB", (320, 240), (100, 130, 80)).save(tmp_path / "www/room.png")
    area = ar.async_get(hass).async_create("Dining room", picture="/local/room.png")
    mqtt_entry = hass.config_entries.async_entries("mqtt")[0]
    device = dr.async_get(hass).async_get_or_create(
        config_entry_id=mqtt_entry.entry_id,
        identifiers={("mqtt", f"nestlocal_{SERIAL.lower()}")},
        name="Nest Thermostat",
        serial_number=SERIAL,
    )
    dr.async_get(hass).async_update_device(device.id, name_by_user="Dining room Nest")
    hass.states.async_set(
        "light.reading_lamp", "on", {"friendly_name": "Reading lamp", "supported_color_modes": ["brightness"]}
    )
    entry = MockConfigEntry(
        domain=DOMAIN,
        unique_id=SERIAL,
        data={"serial": SERIAL},
        options={"entities": ["light.reading_lamp"], "wake": "chooser"},
    )
    entry.add_to_hass(hass)
    assert await hass.config_entries.async_setup(entry.entry_id)
    await hass.async_block_till_done()

    def last():
        return json.loads(
            [
                call.args[1]
                for call in mqtt_mock.async_publish.call_args_list
                if call.args[0] == f"nestlocal/{SERIAL}/set/ui"
            ][-1]
        )

    assert "thermostat_picture" not in last(), "an unassigned Nest keeps its artwork even when its name matches a room"
    dr.async_get(hass).async_update_device(device.id, area_id=area.id)
    await hass.async_block_till_done()
    assert last()["thermostat_picture"] == "@thermostat"

    def images(key):
        return [
            call.args[1]
            for call in mqtt_mock.async_publish.call_args_list
            if call.args[0] == f"nestlocal/{SERIAL}/set/art/{key}"
        ]

    assert len(images("@artwork/lamp")) == 1
    photo_before = images("@thermostat")[-1]
    assert photo_before.startswith(b"\x89PNG")
    async_dispatcher_send(hass, MQTT_CONNECTION_STATE, False)
    async_dispatcher_send(hass, MQTT_CONNECTION_STATE, True)
    await hass.async_block_till_done()
    assert len(images("@artwork/lamp")) == 2, "unchanged selected art is retained again after reconnect"
    assert images("@thermostat")[-1] == photo_before and len(images("@thermostat")) == 3
    assert last()["thermostat_picture"] == "@thermostat"
    ar.async_get(hass).async_delete(area.id)
    async_fire_time_changed(hass, dt_util.utcnow() + timedelta(seconds=1))
    await hass.async_block_till_done()
    assert "thermostat_picture" not in last()
    assert entry.runtime_data.photo_preview() is None

"""A notification's picture (#31): a camera that has none, or gives a black
frame, leaves the Nest its icon; an image entity can give one instead."""

import json
import logging
from io import BytesIO
from unittest.mock import patch

from homeassistant.core import HomeAssistant
from homeassistant.exceptions import HomeAssistantError
from PIL import Image
from pytest_homeassistant_custom_component.common import MockConfigEntry

from custom_components.plumage import art
from custom_components.plumage.const import DOMAIN

SERIAL = "09AB01AC36230301"
ALERTS = f"nestlocal/{SERIAL}/set/alert"


def _sent(mqtt_mock, topic: str) -> list:
    return [c.args[1] for c in mqtt_mock.async_publish.call_args_list if c.args[0] == topic]


def _jpeg(colour) -> bytes:
    out = BytesIO()
    Image.new("RGB", (640, 360), colour).save(out, "JPEG")
    return out.getvalue()


def test_a_black_picture_is_told_apart():
    assert art.blank(_jpeg((0, 0, 0))) and art.blank(_jpeg((8, 8, 8)))
    assert not art.blank(_jpeg((30, 60, 90))) and not art.blank(b"not a picture")


async def test_a_doorbell_with_no_picture_leaves_the_icon(hass: HomeAssistant, mqtt_mock, caplog) -> None:
    from homeassistant.components.camera import Image as CameraImage
    from homeassistant.components.image import Image as PictureImage

    hass.states.async_set("camera.doorbell", "idle", {"friendly_name": "Doorbell"})
    hass.states.async_set("image.doorbell_last_event", "2026-12-01T10:00:00", {"friendly_name": "Last event"})
    entry = MockConfigEntry(
        domain=DOMAIN, unique_id=SERIAL, data={"serial": SERIAL}, options={"entities": [], "wake": "chooser"}
    )
    entry.add_to_hass(hass)
    assert await hass.config_entries.async_setup(entry.entry_id)
    await hass.async_block_till_done()

    caplog.set_level(logging.WARNING)
    with patch(
        "homeassistant.components.camera.async_get_image", side_effect=HomeAssistantError("Unable to get image")
    ):
        await hass.services.async_call(
            DOMAIN, "notify", {"message": "Ring", "camera": "camera.doorbell", "tag": "webrtc"}, blocking=True
        )
    assert json.loads(_sent(mqtt_mock, ALERTS)[-1])["picture"] is None, "no still: the icon, title and message"
    assert "camera.doorbell" in caplog.text and "Unable to get image" in caplog.text

    caplog.clear()
    with patch(
        "homeassistant.components.camera.async_get_image", return_value=CameraImage("image/jpeg", _jpeg((0, 0, 0)))
    ):
        await hass.services.async_call(
            DOMAIN, "notify", {"message": "Ring", "camera": "camera.doorbell", "tag": "black"}, blocking=True
        )
    assert json.loads(_sent(mqtt_mock, ALERTS)[-1])["picture"] is None, "a black frame: not sent"
    assert not _sent(mqtt_mock, f"nestlocal/{SERIAL}/set/art/alert:black")
    assert "is black" in caplog.text

    event = _jpeg((120, 90, 60))
    with (
        patch("homeassistant.components.camera.async_get_image", side_effect=HomeAssistantError("Unable to get image")),
        patch("homeassistant.components.image.async_get_image", return_value=PictureImage("image/jpeg", event)),
    ):
        await hass.services.async_call(
            DOMAIN,
            "notify",
            {"message": "Ring", "camera": "camera.doorbell", "image": "image.doorbell_last_event", "tag": "event"},
            blocking=True,
        )
    assert json.loads(_sent(mqtt_mock, ALERTS)[-1])["picture"] == "alert:event", "the event's picture instead"
    assert _sent(mqtt_mock, f"nestlocal/{SERIAL}/set/art/alert:event")[-1] == event

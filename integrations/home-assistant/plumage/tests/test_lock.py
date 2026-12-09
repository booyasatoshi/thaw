"""Protocol 17: a camera's name left off (#33), a notification's sound (#30),
and Settings locked with a PIN or hidden (#34)."""

import hashlib
import json

from homeassistant.core import HomeAssistant
from homeassistant.data_entry_flow import FlowResultType
from homeassistant.helpers import issue_registry as ir
from pytest_homeassistant_custom_component.common import MockConfigEntry, async_fire_mqtt_message

from custom_components.plumage import cards
from custom_components.plumage.config_flow import options_from
from custom_components.plumage.const import DOMAIN, PROTOCOL_LOCK, needs, wants_lock

SERIAL = "09AB01AC36230301"
CARDS = f"nestlocal/{SERIAL}/set/ui"
ALERTS = f"nestlocal/{SERIAL}/set/alert"


class State:
    def __init__(self, entity_id, state, **attributes):
        self.entity_id, self.state, self.attributes = entity_id, state, attributes


def _sent(mqtt_mock, topic: str) -> list:
    return [c.args[1] for c in mqtt_mock.async_publish.call_args_list if c.args[0] == topic]


async def _set_up(hass: HomeAssistant, **options) -> MockConfigEntry:
    entry = MockConfigEntry(
        domain=DOMAIN, unique_id=SERIAL, data={"serial": SERIAL}, options={"entities": [], "wake": "chooser", **options}
    )
    entry.add_to_hass(hass)
    assert await hass.config_entries.async_setup(entry.entry_id)
    await hass.async_block_till_done()
    return entry


def test_a_camera_s_name_is_left_off_only_when_asked():
    door = State("camera.door", "idle", friendly_name="Door")
    assert "show_name" not in cards.card(door), "shown, as before: nothing sent"
    assert cards.card(door, cameras={"camera.door": {"show_name": True}}).get("show_name") is None
    assert cards.card(door, cameras={"camera.door": {"show_name": False}})["show_name"] is False
    states = {"camera.door": door}
    shown = cards.cards(["camera.door"], states.get, cameras={"camera.door": {"show_name": False}})
    assert shown["cards"][0]["show_name"] is False
    assert cards.camera_settings(
        {
            "camera.door": {"show_name": False},
            "camera.gone": {"show_name": False},
            "camera.shown": {"show_name": True},
            "light.lamp": {"show_name": False},
        },
        ["camera.door", "camera.shown", "light.lamp"],
    ) == {"camera.door": {"show_name": False}}


def test_a_pin_is_kept_salted_and_hashed_never_as_it_is():
    one, two = cards.pin_record("2468"), cards.pin_record("2468")
    assert one["length"] == 4 and len(one["salt"]) == 32
    assert one["hash"] == hashlib.sha256((one["salt"] + "2468").encode()).hexdigest(), "as the Nest checks it"
    assert one["salt"] != two["salt"] and one["hash"] != two["hash"], "salted afresh each time"
    assert "2468" not in json.dumps(one)
    for wrong in ("123", "123456789", "12a4", "", "١٢٣٤"):
        try:
            cards.pin_record(wrong)
        except ValueError:
            continue
        raise AssertionError(f"{wrong!r} isn't a PIN")
    assert cards.settings_lock(one) == one and cards.settings_lock({"hash": "x"}) is None
    assert cards.settings_lock(None) is None


def test_protocol_17_s_settings_need_a_build_that_has_them():
    assert not wants_lock({}) and not wants_lock(
        {"alert_sound": "chime", "show_settings": True, "cameras": {"camera.a": {"show_name": True}}}
    )
    for options in (
        {"alert_sound": "none"},
        {"show_settings": False},
        {"settings_pin": cards.pin_record("1234")},
        {"cameras": {"camera.a": {"show_name": False}}},
    ):
        assert wants_lock(options), options
    assert needs(["light.a"], lock=True) == PROTOCOL_LOCK == 17
    assert needs(["light.a"]) == 6


def test_the_options_keep_only_what_isn_t_the_default():
    pin = cards.pin_record("1234")
    kept = options_from(
        {
            "entities": ["camera.a"],
            "cameras": {"camera.a": {"show_name": False}, "camera.b": {"show_name": False}},
            "alert_sound": "click",
            "settings_pin": pin,
            "show_settings": False,
        }
    )
    assert kept["cameras"] == {"camera.a": {"show_name": False}}, "a camera no longer shown: dropped"
    assert kept["alert_sound"] == "click" and kept["settings_pin"] == pin and kept["show_settings"] is False
    plain = options_from({"entities": [], "alert_sound": "chime", "show_settings": True, "settings_pin": "1234"})
    assert not {"alert_sound", "show_settings", "settings_pin", "cameras"} & set(plain), (
        "the defaults, and a PIN as it is (never kept): nothing"
    )


async def test_the_nest_is_sent_the_sound_the_lock_and_settings_hidden(hass: HomeAssistant, mqtt_mock) -> None:
    hass.states.async_set("camera.qr", "idle", {"friendly_name": "Song requests"})
    pin = cards.pin_record("97531")
    await _set_up(
        hass,
        entities=["camera.qr"],
        cameras={"camera.qr": {"show_name": False}},
        alert_sound="none",
        settings_pin=pin,
        show_settings=False,
    )
    shown = json.loads(_sent(mqtt_mock, CARDS)[-1])
    assert shown["cards"][0]["show_name"] is False
    assert shown["alert_sound"] == "none" and shown["show_settings"] is False
    assert shown["settings_lock"] == {"salt": pin["salt"], "hash": pin["hash"], "length": 5}
    assert "97531" not in json.dumps(shown)

    def issue():
        return ir.async_get(hass).async_get_issue(DOMAIN, f"outdated_{SERIAL}")

    async_fire_mqtt_message(hass, f"nestlocal/{SERIAL}/ui/protocol", "16")
    await hass.async_block_till_done()
    assert issue() is not None, "a v0.13 build can't lock Settings: a repair"
    async_fire_mqtt_message(hass, f"nestlocal/{SERIAL}/ui/protocol", "17")
    await hass.async_block_till_done()
    assert issue() is None


async def test_as_before_nothing_new_is_sent(hass: HomeAssistant, mqtt_mock) -> None:
    hass.states.async_set("camera.door", "idle", {"friendly_name": "Door"})
    await _set_up(hass, entities=["camera.door"])
    shown = json.loads(_sent(mqtt_mock, CARDS)[-1])
    assert not {"alert_sound", "settings_lock", "show_settings"} & set(shown)
    assert "show_name" not in shown["cards"][0]
    async_fire_mqtt_message(hass, f"nestlocal/{SERIAL}/ui/protocol", "16")
    await hass.async_block_till_done()
    assert ir.async_get(hass).async_get_issue(DOMAIN, f"outdated_{SERIAL}") is None, "v0.13 still does"


async def test_the_panel_saves_a_pin_hashed_and_keeps_or_removes_it(
    hass: HomeAssistant, mqtt_mock, hass_ws_client
) -> None:
    hass.states.async_set("camera.qr", "idle", {"friendly_name": "QR"})
    entry = await _set_up(hass, entities=["camera.qr"])
    client = await hass_ws_client(hass)
    save = {"type": "plumage/save", "entry_id": entry.entry_id, "wake": "chooser", "entities": ["camera.qr"]}
    await client.send_json(
        {
            "id": 1,
            **save,
            "settings_pin": "4321",
            "show_settings": False,
            "alert_sound": "click",
            "cameras": {"camera.qr": {"show_name": False}},
        }
    )
    assert (await client.receive_json())["success"]
    kept = entry.options["settings_pin"]
    assert (
        set(kept) == {"salt", "hash", "length"}
        and kept["hash"] == hashlib.sha256((kept["salt"] + "4321").encode()).hexdigest()
    )
    assert "4321" not in json.dumps(dict(entry.options)), "never the PIN itself"
    assert entry.options["show_settings"] is False and entry.options["alert_sound"] == "click"
    assert entry.options["cameras"] == {"camera.qr": {"show_name": False}}

    await client.send_json({"id": 2, **save})
    assert (await client.receive_json())["success"]
    assert entry.options["settings_pin"] == kept, "an older panel: all kept"
    assert entry.options["show_settings"] is False and entry.options["alert_sound"] == "click"
    assert entry.options["cameras"] == {"camera.qr": {"show_name": False}}

    await client.send_json({"id": 3, **save, "settings_pin": "12"})
    reply = await client.receive_json()
    assert not reply["success"] and "4 to 8" in reply["error"]["message"]
    assert entry.options["settings_pin"] == kept

    await client.send_json(
        {"id": 4, **save, "settings_pin": None, "show_settings": True, "alert_sound": "chime", "cameras": {}}
    )
    assert (await client.receive_json())["success"]
    assert not {"settings_pin", "show_settings", "alert_sound", "cameras"} & set(entry.options)


async def test_the_options_flow_keeps_the_panel_s_lock_and_sound(hass: HomeAssistant, mqtt_mock) -> None:
    hass.states.async_set("camera.qr", "idle", {"friendly_name": "QR"})
    pin = cards.pin_record("1111")
    entry = await _set_up(
        hass,
        entities=["camera.qr"],
        cameras={"camera.qr": {"show_name": False}},
        alert_sound="none",
        settings_pin=pin,
        show_settings=False,
    )
    result = await hass.config_entries.options.async_init(entry.entry_id)
    result = await hass.config_entries.options.async_configure(
        result["flow_id"],
        {"entities": ["camera.qr"], "wake": "chooser", "far": "wake", "near": "wake", "card_idle": 20},
    )
    assert result["type"] is FlowResultType.CREATE_ENTRY
    assert entry.options["settings_pin"] == pin and entry.options["show_settings"] is False
    assert entry.options["alert_sound"] == "none" and entry.options["cameras"] == {"camera.qr": {"show_name": False}}


async def test_a_notification_s_own_sound(hass: HomeAssistant, mqtt_mock) -> None:
    await _set_up(hass)
    await hass.services.async_call(
        DOMAIN, "notify", {"message": "Hush", "sound": "none", "tag": "quiet"}, blocking=True
    )
    assert json.loads(_sent(mqtt_mock, ALERTS)[-1])["sound"] == "none"
    await hass.services.async_call(DOMAIN, "notify", {"message": "Ding", "tag": "plain"}, blocking=True)
    assert "sound" not in json.loads(_sent(mqtt_mock, ALERTS)[-1]), "left out: the Nest's own choice"

"""Other rooms' temperatures on a climate card's dial (#26, protocol 18)."""

import json

from homeassistant.core import HomeAssistant
from pytest_homeassistant_custom_component.common import MockConfigEntry

from custom_components.plumage import cards
from custom_components.plumage.config_flow import options_from
from custom_components.plumage.const import DOMAIN, OWN_LIMITS, PROTOCOL_LOCK, PROTOCOL_ROOMS, needs, wants_rooms

SERIAL = "09AB01AC36230301"
CARDS = f"nestlocal/{SERIAL}/set/ui"


class State:
    def __init__(self, entity_id, state, **attributes):
        self.entity_id, self.state, self.attributes = entity_id, state, attributes


HALL = State("climate.hall", "heat", friendly_name="Hall", temperature=20, current_temperature=21.4)
STATES = {
    s.entity_id: s
    for s in (
        HALL,
        State("sensor.kitchen", "17.06", friendly_name="Kitchen temperature", unit_of_measurement="°C"),
        State("sensor.living", "68", friendly_name="Living", unit_of_measurement="°F"),
        State("sensor.front", "unavailable", friendly_name="Front", unit_of_measurement="°C"),
        State("sensor.loft", "21.2", friendly_name="Loft", unit_of_measurement="°C"),
    )
}
ROWS = [
    {"entity": "sensor.kitchen", "name": "", "colour": 0},
    {"entity": "sensor.living", "name": "Living room", "colour": 1},
    {"entity": "sensor.front", "name": "Front", "colour": 2},
]


def test_a_dial_s_rooms_read_now_in_the_climate_s_unit():
    rooms = cards.rooms(ROWS, STATES.get, "°C")
    assert rooms == [
        {"name": "Kitchen temp", "current": 17.1, "colour": "#F0E442"},
        {"name": "Living room", "current": 20.0, "colour": "#F49AC8"},
    ], "°F turned to °C; unavailable left out"
    assert cards.rooms(ROWS, STATES.get, "°F")[0]["current"] == 62.7


def test_a_climate_card_carries_its_rooms_and_the_nest_s_own_card_its_own():
    rooms_of = {"climate.hall": ROWS, OWN_LIMITS: [{"entity": "sensor.loft", "name": "Loft", "colour": 2}]}
    shown = cards.cards(["climate.hall"], STATES.get, unit="°C", rooms_of=rooms_of)
    assert [r["name"] for r in shown["cards"][0]["rooms"]] == ["Kitchen temp", "Living room"]
    assert shown["thermostat_rooms"] == [{"name": "Loft", "current": 21.2, "colour": "#4C9AFF", "unit": "°C"}]
    plain = cards.cards(["climate.hall"], STATES.get, unit="°C")
    assert "rooms" not in plain["cards"][0] and "thermostat_rooms" not in plain, "none: nothing sent"


def test_rooms_are_kept_three_at_most_each_sensor_and_colour_once():
    many = [{"entity": f"sensor.r{i}", "name": f"Room {i} with a long name", "colour": 0} for i in range(5)]
    kept = cards.room_settings(
        {
            "climate.hall": many + [{"entity": "light.no"}],
            "climate.gone": ROWS,
            OWN_LIMITS: ROWS[:1],
            "light.lamp": ROWS,
        },
        ["climate.hall"],
    )
    assert list(kept) == ["climate.hall", OWN_LIMITS], "only climates still shown, and the Nest's own card"
    assert [r["colour"] for r in kept["climate.hall"]] == [0, 1, 2], "a taken colour moves on"
    assert len(kept["climate.hall"]) == 3 and kept["climate.hall"][0]["name"] == "Room 0 with "
    twice = cards.room_settings({"climate.hall": [ROWS[0], ROWS[0]]})
    assert len(twice["climate.hall"]) == 1
    options = options_from({"entities": ["climate.hall"], "rooms": {"climate.hall": ROWS}})
    assert options["rooms"]["climate.hall"][1] == {"entity": "sensor.living", "name": "Living room", "colour": 1}


def test_rooms_need_protocol_18():
    assert not wants_rooms({}) and not wants_rooms({"rooms": {"climate.hall": []}})
    assert wants_rooms({"rooms": {"climate.hall": ROWS}})
    assert needs([], rooms=True) == PROTOCOL_ROOMS == 18
    assert needs([], lock=True) == PROTOCOL_LOCK, "without rooms, as before"


async def test_the_cards_carry_rooms_and_follow_their_sensors(hass: HomeAssistant, mqtt_mock, hass_ws_client) -> None:
    hass.states.async_set(
        "climate.hall", "heat", {"friendly_name": "Hall", "temperature": 20, "current_temperature": 21}
    )
    hass.states.async_set("sensor.kitchen", "17.0", {"friendly_name": "Kitchen", "unit_of_measurement": "°C"})
    entry = MockConfigEntry(
        domain=DOMAIN,
        unique_id=SERIAL,
        data={"serial": SERIAL},
        options={
            "entities": ["climate.hall"],
            "wake": "chooser",
            "rooms": {"climate.hall": [{"entity": "sensor.kitchen", "name": "", "colour": 0}]},
        },
    )
    entry.add_to_hass(hass)
    assert await hass.config_entries.async_setup(entry.entry_id)
    await hass.async_block_till_done()

    def last() -> dict:
        sent = [c.args[1] for c in mqtt_mock.async_publish.call_args_list if c.args[0] == CARDS]
        return json.loads(sent[-1])

    assert last()["cards"][0]["rooms"] == [{"name": "Kitchen", "current": 17.0, "colour": "#F0E442"}]
    hass.states.async_set("sensor.kitchen", "16.4", {"friendly_name": "Kitchen", "unit_of_measurement": "°C"})
    await hass.async_block_till_done()
    assert last()["cards"][0]["rooms"][0]["current"] == 16.4, "the first change goes at once"

    client = await hass_ws_client(hass)
    await client.send_json_auto_id(
        {
            "type": "plumage/save",
            "entry_id": entry.entry_id,
            "entities": ["climate.hall"],
            "wake": "chooser",
            "rooms": {
                "climate.hall": [{"entity": "sensor.kitchen", "colour": 2}],
                OWN_LIMITS: [{"entity": "sensor.kitchen", "name": "Kit"}],
            },
        }
    )
    response = await client.receive_json()
    assert response["success"], response
    assert entry.options["rooms"] == {
        "climate.hall": [{"entity": "sensor.kitchen", "name": "", "colour": 2}],
        OWN_LIMITS: [{"entity": "sensor.kitchen", "name": "Kit", "colour": 0}],
    }
    await client.send_json_auto_id(
        {
            "type": "plumage/save",
            "entry_id": entry.entry_id,
            "entities": ["climate.hall"],
            "wake": "chooser",
            "rooms": {"climate.hall": [{"entity": "sensor.kitchen", "colour": 7}]},
        }
    )
    assert not (await client.receive_json())["success"], "a colour outside the three"
    await client.send_json_auto_id(
        {
            "type": "plumage/preview",
            "entities": ["climate.hall"],
            "climate": "climate.hall",
            "rooms": {OWN_LIMITS: [{"entity": "sensor.kitchen"}]},
        }
    )
    preview = (await client.receive_json())["result"]
    assert preview["thermostat_rooms"][0]["name"] == "Kitchen" and "rooms" not in preview["cards"]["climate.hall"]

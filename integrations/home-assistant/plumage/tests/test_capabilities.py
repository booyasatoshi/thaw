"""Feature negotiation with Thaw while retaining earlier Plumage support."""

import json
from types import SimpleNamespace

from homeassistant.core import HomeAssistant
from homeassistant.helpers import device_registry as dr
from homeassistant.helpers import entity_registry as er
from pytest_homeassistant_custom_component.common import (
    MockConfigEntry,
    async_fire_mqtt_message,
)

from custom_components.plumage import Thermostat
from custom_components.plumage.const import DOMAIN
from custom_components.plumage.feeds import acts_as_thermostat, regulates_from_a_sensor, role_switch

SERIAL = "09AB01AC36230301"


def test_capability_roster_accepts_booleans_and_keeps_legacy_support(hass: HomeAssistant):
    entry = MockConfigEntry(domain=DOMAIN, data={"serial": SERIAL}, options={"entities": []})
    thermostat = Thermostat(hass, entry)
    assert thermostat.supports("heat_control"), "earlier Plumage has no feature roster"
    thermostat._capabilities(SimpleNamespace(payload='{"cards":true,"heat_control":false}'))
    assert thermostat.supports("cards")
    assert not thermostat.supports("heat_control")
    assert not thermostat.supports("hot_water_demand"), "a feature roster is explicit"
    for payload in ('{"heat_control":"false"}', "[]", "{"):
        thermostat._capabilities(SimpleNamespace(payload=payload))
        assert not thermostat.supports("heat_control"), "malformed rosters do not enable controls"
    thermostat._capabilities(SimpleNamespace(payload=""))
    assert thermostat.capabilities is None and thermostat.supports("heat_control")


async def test_thaw_capabilities_disable_stale_heating_demand_entities(hass: HomeAssistant, mqtt_mock):
    entry = MockConfigEntry(
        domain=DOMAIN, unique_id=SERIAL, data={"serial": SERIAL}, options={"entities": [], "wake": "chooser"}
    )
    entry.add_to_hass(hass)
    assert await hass.config_entries.async_setup(entry.entry_id)
    await hass.async_block_till_done()
    heat = er.async_get(hass).async_get_entity_id("switch", DOMAIN, f"{SERIAL}_call_for_heat")
    hot = er.async_get(hass).async_get_entity_id("switch", DOMAIN, f"{SERIAL}_call_for_hot_water")
    async_fire_mqtt_message(
        hass,
        f"nestlocal/{SERIAL}/state",
        json.dumps(
            {
                "heat_control": True,
                "has_hot_water_control": True,
                "hot_water_boost_end": None,
            }
        ),
    )
    await hass.async_block_till_done()
    assert hass.states.get(heat).state == "off"
    assert hass.states.get(hot).state == "off"
    async_fire_mqtt_message(
        hass,
        f"nestlocal/{SERIAL}/ui/capabilities",
        json.dumps(
            {
                "cards": True,
                "heat_control": False,
                "hot_water_demand": False,
                "acting": False,
            }
        ),
    )
    await hass.async_block_till_done()
    assert hass.states.get(heat).state == "unavailable"
    assert hass.states.get(hot).state == "unavailable"
    assert entry.runtime_data.capabilities["cards"] is True


async def test_paired_sensor_source_does_not_enable_external_readings(hass: HomeAssistant, mqtt_mock):
    mqtt_entry = hass.config_entries.async_entries("mqtt")[0]
    device = dr.async_get(hass).async_get_or_create(
        config_entry_id=mqtt_entry.entry_id,
        identifiers={("mqtt", f"nestlocal_{SERIAL.lower()}")},
        serial_number=SERIAL,
    )
    entry = MockConfigEntry(
        domain=DOMAIN, unique_id=SERIAL, data={"serial": SERIAL}, options={"entities": [], "wake": "chooser"}
    )
    entry.add_to_hass(hass)
    assert await hass.config_entries.async_setup(entry.entry_id)
    registry = er.async_get(hass)
    registry.async_get_or_create(
        "sensor", "mqtt", f"nestlocal_{SERIAL.lower()}_temperature_source", device_id=device.id, config_entry=mqtt_entry
    )
    assert regulates_from_a_sensor(hass, SERIAL), "earlier Plumage used source as the option marker"
    async_fire_mqtt_message(hass, f"nestlocal/{SERIAL}/ui/capabilities", '{"paired_sensors":true}')
    await hass.async_block_till_done()
    assert not regulates_from_a_sensor(hass, SERIAL)
    registry.async_get_or_create(
        "sensor",
        "mqtt",
        f"nestlocal_{SERIAL.lower()}_external_temperature",
        device_id=device.id,
        config_entry=mqtt_entry,
    )
    assert regulates_from_a_sensor(hass, SERIAL)


async def test_thaw_ignores_a_stale_plumage_role_switch(hass: HomeAssistant, mqtt_mock):
    mqtt_entry = hass.config_entries.async_entries("mqtt")[0]
    device = dr.async_get(hass).async_get_or_create(
        config_entry_id=mqtt_entry.entry_id,
        identifiers={("mqtt", f"nestlocal_{SERIAL.lower()}")},
        serial_number=SERIAL,
    )
    role = er.async_get(hass).async_get_or_create(
        "switch",
        "mqtt",
        f"nestlocal_{SERIAL.lower()}_act_as_thermostat",
        device_id=device.id,
        config_entry=mqtt_entry,
    )
    hass.states.async_set(role.entity_id, "off")
    entry = MockConfigEntry(
        domain=DOMAIN, unique_id=SERIAL, data={"serial": SERIAL}, options={"entities": [], "wake": "chooser"}
    )
    entry.add_to_hass(hass)
    assert await hass.config_entries.async_setup(entry.entry_id)
    assert role_switch(hass, SERIAL) == role.entity_id
    assert not acts_as_thermostat(hass, SERIAL)
    async_fire_mqtt_message(hass, f"nestlocal/{SERIAL}/ui/capabilities", '{"acting":false}')
    await hass.async_block_till_done()
    assert role_switch(hass, SERIAL) is None
    assert acts_as_thermostat(hass, SERIAL)

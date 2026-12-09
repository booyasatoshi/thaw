"""The Plumage integration's tests, against a real Home Assistant core.

uv venv --python 3.13 .venv && uv pip install -r requirements_test.txt
.venv/bin/pytest
"""

from unittest.mock import Mock

import pytest

pytest_plugins = "pytest_homeassistant_custom_component"


@pytest.fixture(autouse=True)
def auto_enable_custom_integrations(enable_custom_integrations):
    yield


@pytest.fixture
async def mqtt_client_mock(mqtt_client_mock, hass):
    """Close the mock socket as the real MQTT client does on disconnect."""

    def close():
        mqtt_client_mock.on_socket_close(mqtt_client_mock, None, Mock(fileno=Mock(return_value=-1)))
        return 0

    mqtt_client_mock.disconnect.side_effect = close
    yield mqtt_client_mock
    close()
    await hass.async_block_till_done()

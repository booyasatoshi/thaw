# Fan speed on the dial

A fan is its own card, `kind: "fan"`, with its own ring. It is not a light. The light card’s brightness, dimmer, warmth, and colour are the wrong shape, and the speed word and the stepped stops need thermostat firmware anyway. Cover is the pattern: its own kind, its own ring, its own command.

An on/off fan uses that same card with no speed ring. Direction, oscillate, and presets are rows on the press menu, and only when the fan has them. A face action that targets a fan stays an on/off toggle.

```mermaid
flowchart LR
  dial[Fan ring]
  cards[cards.py]
  ha[fan.set_percentage]
  dial -->|"percentage"| cards
  cards -->|"continuous: that percent"| ha
  cards -->|"stepped: band value 33, 66, 100"| ha
  ha -->|"percentage plus speed word"| dial
```

Current nestlocal drops an unknown `kind` (`Card::Unknown` is left out of the deck). A thermostat older than this card loses the fan until it updates, and the existing outdated-thermostat repair fires. That is the same rule as the alarm, the face, and Focus. Protocol 19 (`PROTOCOL_FAN`), and `needs()` returns it when any chosen entity is a `fan`. 17 and 18 are the Settings lock and rooms on a dial.

## How a speed is chosen

Read `supported_features` bit 1 (`SET_SPEED`) and `percentage_step` (default 1). This matches the Home Assistant frontend (`computeFanSpeedCount`: `round(100 / step) + 1`, counting Off).

- **On/off.** One on-speed, or no `SET_SPEED`. `speedable` is false. The ring toggles, the way a non-positionable cover only opens and closes. The large text is On or Off.
- **Continuous (DC).** Step is 1, or the count including Off is above 11. The ring moves 1% per click from 1 to 100. The large text is the percent. Turning past the bottom turns it off, because Home Assistant treats percentage 0 as off. This does not depend on the light dim-off setting.
- **Stepped (AC).** Count including Off is 3–11. The ring still sits on the 0–100 arc, but each click jumps one speed. The value sent is that speed’s percentage, and the large text is the speed word. Turning past the lowest speed turns it off. `0` is Off, not Low.

Home Assistant’s names, by count including Off:

- 2: Off, On. The on/off card above.
- 3: Off, Low, High. Two speeds, 50 and 100. Bands 1–50 and 51–100.
- 4: Off, Low, Medium, High. The 3-speed fan. Canonical values 33, 66, 100. Bands 1–33, 34–66, 67–100. This is the `percentage_to_ordered_list_item` split; 0 itself is Off.
- 5–11: Off plus `"1"`…`"n"`. A 4-speed fan is Off, 1, 2, 3, 4 at 25, 50, 75, 100. Home Assistant does not give those four English names.

Canonical value for on-speed `i` of `n` is `(i * 100) // n`. The word for the current percentage is the word of the band it falls in.

While the ring is moving, the thermostat snaps and relabels locally. Home Assistant’s next publish would otherwise put 33 back while the dial is still between stops.

## Card payload

`card()` branches on `fan` the way it branches on `cover`, before the light fall-through.

On/off:

```json
{ "kind": "fan", "id": "fan.bath", "name": "Bath", "icon": "mdi:fan", "on": false, "speedable": false }
```

Continuous, on at 40%:

```json
{ "kind": "fan", "id": "fan.dc", "name": "DC", "icon": "mdi:fan", "on": true, "speedable": true, "percentage": 40 }
```

3-speed, on medium:

```json
{
  "kind": "fan",
  "id": "fan.ac",
  "name": "AC",
  "icon": "mdi:fan",
  "on": true,
  "speedable": true,
  "percentage": 66,
  "speeds": [
    { "value": 33, "label": "low" },
    { "value": 66, "label": "medium" },
    { "value": 100, "label": "high" }
  ]
}
```

`percentage` is null while off. `label` is a key (`low`, `medium`, `high`, or a digit). Missing `speeds` with `speedable: true` means continuous. No kelvin, hue, brightness, or dimmable field.

Where the fan supports them, the card also carries `direction` (`forward`, `reverse`, or null), `oscillating`, and `presets` / `preset`. A press opens that menu. The commands are `direction` (option `forward` or `reverse`; omitted, it flips), `oscillate` (option `on` or `off`; omitted, it flips), and `preset` (one of its own presets). Setting a percentage leaves the preset to the fan entity, which is how Home Assistant drops one.

Commands are the fan’s own, not a light’s brightness:

```json
{"id":"fan.ac","action":"percentage","value":66}
{"id":"fan.ac","action":"off"}
{"id":"fan.ac","action":"on"}
```

`on` is `fan.turn_on` (last speed). `off` is `fan.turn_off`. `percentage` is clamped, then snapped to the band’s canonical value, then `fan.set_percentage`. A repeat of the current percentage does nothing. A fan with `speedable: false` refuses `percentage`.

Speed limits use `percentage`, stored on the fan entity and sent as `percentage_limits` / `percentage_push`. For a stepped fan, drop stops outside the held range; if that leaves none, ignore the limit.

## This repository

`custom_components/plumage/cards.py`

- `SET_SPEED = 1`, same style as `SELECT_SOURCE`. No Home Assistant import.
- `fan_speeds(step)` returns nothing for continuous, nothing for on/off, or the list of `{value, label}`.
- `fan(state, limits)` builds the card above. `LIMITS["fan"] = {"percentage": (1.0, 100.0)}`.
- `command()` handles `fan` on its own, through the `fan` domain.

`custom_components/plumage/const.py` — `PROTOCOL_FAN = 19`. `needs()` returns it when a chosen entity is a fan. Take `fan` out of the “one light or switch” path in the `SWITCHED` comment; on/off commands still exist, on the fan card.

`custom_components/plumage/__init__.py` — no dispatch change. `_command` already calls the `Call` it is given. `_check_protocol` already opens the outdated repair from `needs()`.

`custom_components/plumage/frontend/plumage-panel.js`

- `RING.fan`: a speedable fan turns through its speed; hold is on/off. An on/off fan’s ring toggles.
- `LIMITS.fan`: Speed, `%`, 1–100, shown only when the preview card is speedable.
- `FACES.fan`, next to `FACES.cover`. Speedable continuous: the ring filled to the percent, the percent large. Stepped: the ring filled to that stop, the word large (Low, Medium, High, or the digit). On/off: the whole ring lit while on, On or Off large.
- The light dim-off setting stays about lights.

`tests/test_plumage.py` — keep every `switch.fan` case; those are switches. Add `fan.*` cases: the card kind is `fan`; continuous has `speedable` and no `speeds`; a step of `100/3` yields 33/66/100 and labels low/medium/high; commands are `percentage`, not `brightness`; bands 34 and 67 snap to 66 and 100; an on/off fan is not speedable and refuses `percentage`; a limit of `[40, 90]` leaves medium and high; a repeat of the current percentage is `None`; `needs()` is 19 when a fan is chosen.

`README.md` — the card table gains a fan row. Turn sets the percentage or the named speed. Hold is on/off. The command paragraph that only allows switching a fan also allows setting its percentage, and names the thermostat build that has the card.

Leave `faces.py`, `glance.py`, and `config_flow.py` as they are. Glance already counts fans apart from switches. Wake-to-auto still prefers a light that is on.

## Thermostat firmware

Repo `sysmoon14/fledge`. This is the card, not a field bolted onto `Light`.

- `crates/nestlocal/src/ui/model.rs` — `Card::Fan(FanCard)`. Fields: id, name, icon, on, speedable, percentage, speeds (`{value, label}`), percentage_limits, percentage_push. A `percentage_ring()` like cover’s `position_ring()`, whole range 1–100. Bump `ui::PROTOCOL` to 19.
- `crates/nestlocal/src/ui/machine.rs` — `Mode::FanSet`. Speedable continuous: one percent per click, and past the bottom sends `Command::Off`. Stepped: a click selects the next or previous stop. From Off, the first click lands on the first stop inside the limits (or 1% for a continuous fan). One more click down from the lowest stop turns it off. Hold sends on or off. The level command is `Command::Percentage`, action `percentage`. Press opens a menu: on/off, then direction, oscillate, and presets where the card has them. Direction and oscillate flip. Presets are a list, like a climate's fan speeds.
- `crates/nestlocal/src/ui/screens.rs` — `fan_card`, `fan_still`, `fan_moving`, beside the cover screens. The large text is the percent, the speed word (`tr!` for `low`, `medium`, `high`; a digit as itself), or On/Off. The ring is filled to the percentage. On/off fans light the whole ring while on.
- Translations for those keys, next to the existing `state.on` strings (English and Dutch).
- Tests: a fan card parses; three stops jump 33 → 66 → 100 and the label changes with the stop; an unknown kind is still dropped.

## Out of scope

- Publishing a fan as a dimmable light.
- Naming a 4-speed fan with words other than the numbers Home Assistant uses.

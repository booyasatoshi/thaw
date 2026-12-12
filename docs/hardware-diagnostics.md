# Hardware diagnostic evidence

Attachment, wiring and electrical supply are independent facts. Thaw never
changes equipment configuration to describe a table-top controller.

Documented sources:

- The [published Nest USB charger driver](https://nest-open-source.googlesource.com/nest-learning-thermostat/5.1.9/linux/+/refs/heads/master/linux-imx/drivers/power/imx6_usb_charger.c)
  defines `online` as VBUS online, separately from charger `present`. It sets
  online on the VBUS connection callback and clears it on disconnect. Thaw
  labels this a kernel supply report, not a literal plugged-in cable or charge
  rate. The source is diagnostic evidence, not independent physical proof of
  the current cable position.
- The attachment sysfs `value` already applies `active_low`. It is a physical
  attachment signal, not equipment power. Thaw reads the logical value directly.
- Native diagnostic lines explicitly print `vi` in volts and terminal `pins`
  and `wires`. Thaw accepts bounded finite voltage values and reports a missing
  or older-than-90-second voltage sample as unknown. It does not infer usable
  equipment power from a nonzero voltage.
- The native wiring manager's normalized 13-entry Boolean `wires changed is`
  report and actual device PUT `hvac_wires` updates provide wiring evidence.
  Persisted server buckets and initial cached subscribe values are not accepted
  as a current physical-wire measurement. Reports are invalidated on an
  attachment edge; old diagnostic lines from before that edge do not qualify.
- Equipment type describes the native reported heating/cooling capabilities
  and heating source. Saved capabilities can outlast physical wiring. The
  source and limitation remain visible alongside the value.
- Native `backplate_temperature` is the built-in sensor report and can continue
  with the display detached. The entity keeps its ID and uses the label
  **Built-in sensor temperature**. Its existing native display rounding remains
  0.5 degrees Celsius or one degree Fahrenheit, transmitted in Celsius.

Unit conversion: kernel battery `voltage_now` is microvolts, divided by
1,000,000 for volts. The existing battery voltage entity suggests three decimal
places. A displayed whole `4 V` was not evidence of a constant or fabricated
source value. Battery percentage remains hardware capacity when available,
otherwise a settled voltage estimate, retained while supply status is uncertain
or charging. The source and retained-estimate status are reported separately.

Evidence gaps: these Gen 3 battery supplies expose voltage without a hardware
capacity or charging-status gauge. Native electrical diagnostics may be absent;
unknown is retained with its reason. Backplate presence, remembered equipment
configuration, battery voltage and USB charger type cannot establish that HVAC
is wired, powered, safe or operating. Native safety interlocks remain in charge.

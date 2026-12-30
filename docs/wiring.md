# Wiring precautions

[← DediBridge](../README.md) · [Pico](boards/pico.md) · [CH32V307](boards/ch32v307.md) · [nanoCH32H417](boards/ch32h417.md) · [Blue Pill](boards/blue-pill.md)

## Flash and power

- Use **3.3 V signals**. A 1.8 V flash needs a suitable supply and level shifters,
  or the [nanoCH32H417](boards/ch32h417.md#flash-voltage), which switches its
  flash pins to 1.8 V.
- Share ground. For a loose flash chip, provide a supply that matches
  the chip. For a 3.3 V chip, check the board regulator's capacity before
  powering it from a board's 3V3 pin.
- For in-system programming, **leave programmer 3V3 disconnected** if the
  target already powers the flash. Never tie competing supplies together.
- Ensure the target controller has released the flash bus before programming.
  Firmware releases flash outputs when idle and parks CS with a weak pull-up,
  but **Hi-Z is not electrical isolation or contention protection**.
- Fit appropriate external pull-ups on CS#, WP# and HOLD# as needed, to the
  flash supply. On the nanoCH32H417, leave CS# without one. On Pico,
  WP#/HOLD# double as IO2/IO3 for multi-lane reads and are released when idle.
- On the other boards, flashprog voltage commands are compatibility stubs: they
  succeed, but the I/O stays at 3.3 V. No board switches power to the flash.

## UART and board control

- UART is **3.3 V TTL**, not RS-232. Connect programmer TX to target RX and
  programmer RX to target TX, with shared ground.
- RESET# and POWER_SW# are open-drain: they pull low or release, never drive
  high. POWER_SW# connects to a motherboard's power-button input, not a power
  supply output. A roughly five-second pulse requests ATX-style power-off.
- For 5 V control lines, use external transistors or level shifting unless the
  complete open-drain electrical design has been checked. An MCU's
  “5 V-tolerant input” rating alone is not an output-mode guarantee.
- Power-state and auxiliary-state pins are digital inputs with **no internal
  pull-ups**. Keep them at defined, safe logic levels; do not leave them floating
  when using state reporting.
- External LEDs need current-limiting resistors. They are optional.

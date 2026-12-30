# DediBridge

Turn a Pico, CH32V307 or CH32H417 devboard, or Blue Pill into an SF600-compatible SPI flash
programmer, with a UART bridge and reset/power-button control over the same USB
cable. Use [flashprog](https://flashprog.org/) or
[rflasher](https://github.com/ArthurHeymans/rflasher) to read, write, and erase flash.

Successor to [DediPico](https://github.com/ArthurHeymans/dedipico) and
[dedich32](https://github.com/ArthurHeymans/dedich32).

## Pick your programmer

| Board guide · wiring & flashing | USB | SPI reads |
|---|---|---|
| [Raspberry Pi Pico](docs/boards/pico.md) | Full speed | single / dual / quad |
| [CH32V307 devboard](docs/boards/ch32v307.md) | High speed | single |
| [nanoCH32H417](docs/boards/ch32h417.md) · 1.8 V flash | Full speed | single |
| [STM32 Blue Pill](docs/boards/blue-pill.md) · proof of concept | Full speed | single |

## Use it

Download Pico UF2 or CH32 BIN images from
[Releases](https://github.com/ArthurHeymans/dedibridge/releases) or the
`dedibridge-firmware` [CI artifact](https://github.com/ArthurHeymans/dedibridge/actions).
Install these boards directly from the
[browser installer](https://arthurheymans.github.io/dedibridge/).
USB installation and programmer operation have been tested end to end on Pico,
CH32V307VCT6 and nanoCH32H417. See [installer documentation](docs/web-flasher.md).

Flash your board using its guide above, then:

```sh
flashprog -p dediprog --flash-name
flashprog -p dediprog -r dump.bin
flashprog -p dediprog -w image.bin
```

For a 1.8 V flash on the nanoCH32H417, use `-p dediprog:voltage=1.8V` **every
time**: without it, flashprog asks for 3.5 V.

**3.3 V I/O only, except on the nanoCH32H417; no electrical isolation.** Don’t connect
competing power supplies or drive a flash bus still owned by the target.
See [wiring precautions](docs/wiring.md) before connecting anything.

See [hardware validation](docs/hardware-validation.md) for additional stress,
fault-injection and board-specific checks.

- [UART, board control & USB permissions](docs/usage.md)
- [Build from source & development](docs/building.md)
- [Socket API](docs/socket-protocol.md) · [dutctl integration](integrations/dutctl/README.md)
- [Implementation notes](docs/implementation.md) · [licensing & attribution](NOTICE.md)

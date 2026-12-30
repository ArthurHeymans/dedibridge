# Vendored code

## PICOBOOT library

`picoflash/*.js` and `picoflash/LICENSE` are unmodified from
https://github.com/piersfinlayson/picoflash/tree/9f647ee9c46a21f4d1efc2d272f19be6cd309d1d/pkg
(MIT, Piers Finlayson). Keep the license and commit pin when updating.

Only RP2040 is enabled by the DediBridge adapter. The upstream library also
supports other devices, which are outside this installer's scope.

## CH32H417 flash loader

`wlink/ch32h417-loader.js` holds the flash loader from
https://github.com/ch32-rs/wlink/blob/329e606b8315d449b6d185d913076cabeabc1bc6/src/flash_op.rs
(MIT OR Apache-2.0, used under MIT). The WCH-LinkE runs it on the chip.

//! VIO18, the supply of the flash pins. The chip's own regulator makes it from
//! the board's 3.3 V, and R12, which would tie the two together, is not fitted.

use ch32_hal::{
    Peri,
    gpio::{Flex, Pull},
    pac::{PWR, RCC},
    peripherals::{PB10, PE8, PE9, PE10, PE11},
};
use dedi_core::protocol::SpiVoltage;
use embassy_time::{Duration, block_for};

/// PWR_CTLR.VSEL_VIO18.
#[derive(Clone, Copy)]
#[repr(u8)]
enum Level {
    V1_8 = 1,
    V2_5 = 2,
    V3_3 = 3,
}
impl From<SpiVoltage> for Level {
    fn from(voltage: SpiVoltage) -> Self {
        match voltage {
            // The pins have no off state. Idle at the level that is safe to
            // connect to any flash.
            SpiVoltage::Off | SpiVoltage::V1_8 => Self::V1_8,
            SpiVoltage::V2_5 => Self::V2_5,
            // Closest to the SF600's 3.5 V.
            SpiVoltage::V3_5 => Self::V3_3,
        }
    }
}

pub struct Vio {
    _sd_slot: [Flex<'static>; 5],
}
impl Vio {
    /// Starts at 1.8 V, which is also the board's power-up level.
    pub fn new(
        cmd: Peri<'static, PB10>,
        d0: Peri<'static, PE8>,
        d1: Peri<'static, PE9>,
        d2: Peri<'static, PE10>,
        d3: Peri<'static, PE11>,
    ) -> Self {
        // The SD slot pulls these VIO18 pins up to 3.3 V. Left floating, they
        // lift a 1.8 V rail to 1.96 V.
        let mut sd_slot = [
            Flex::new(cmd),
            Flex::new(d0),
            Flex::new(d1),
            Flex::new(d2),
            Flex::new(d3),
        ];
        for pin in &mut sd_slot {
            pin.set_as_input(Pull::Down);
        }
        RCC.hb1pcenr().modify(|w| w.set_pwren(true));
        let mut vio = Self { _sd_slot: sd_slot };
        vio.set(SpiVoltage::Off);
        vio
    }
    /// Returns once the rail has settled: 0.2 ms going up, 2 ms going down.
    pub fn set(&mut self, voltage: SpiVoltage) {
        let level = Level::from(voltage) as u8;
        let old = PWR.ctlr().read();
        if old.vio_sw_cr() && old.vsel_vio18() == level {
            return;
        }
        PWR.ctlr().modify(|w| {
            w.set_vsel_vio18(level);
            w.set_vio_sw_cr(true);
        });
        block_for(Duration::from_millis(3));
    }
}

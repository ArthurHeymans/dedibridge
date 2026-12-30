use ch32_hal::{
    gpio::{Flex, Pull, Speed},
    mode::Async,
    pac::{GPIOB, GPIOC, USART8, gpio::vals},
    peripherals::{self, SPI3},
    spi::Spi,
    time::Hertz,
    usart::{RingBufferedUartRx, UartTx},
};
use dedi_core::{
    aux::UartError,
    flash::{Error, SingleSpi},
    protocol::SpiVoltage,
};
use embassy_time::{Duration, Timer, with_timeout};

use crate::vio::Vio;

pub struct FlashBus {
    pub spi: Spi<'static, SPI3, Async>,
    pub cs: Flex<'static>,
    pub vio: Vio,
}
/// PC10 (SCK) and PC12 (MOSI): SPI outputs, or floating inputs.
fn drive_bus(active: bool) {
    let (mode, cnf) = if active {
        (
            vals::Mode::OUTPUT_50MHZ,
            vals::Cnf::PULL_IN__AF_PUSH_PULL_OUT,
        )
    } else {
        (vals::Mode::INPUT, vals::Cnf::FLOATING_IN__OPEN_DRAIN_OUT)
    };
    critical_section::with(|_| {
        GPIOC.cfghr().modify(|w| {
            for pin in [10, 12] {
                w.set_mode(pin - 8, mode);
                w.set_cnf(pin - 8, cnf);
            }
        });
    });
}
impl SingleSpi for FlashBus {
    fn select(&mut self, active: bool) {
        if active {
            drive_bus(true);
            self.cs.set_as_output(Speed::High);
            self.cs.set_low();
        } else {
            self.cs.set_high();
            drive_bus(false);
            self.cs.set_as_input(Pull::Up);
        }
    }
    fn set_frequency(&mut self, hz: u32) -> Result<(), Error> {
        let mut config = self.spi.get_current_config();
        config.frequency = Hertz::hz(hz);
        self.spi.set_config(&config).map_err(|_| Error::Hardware)
    }
    fn set_voltage(&mut self, voltage: SpiVoltage) -> Result<(), Error> {
        // The host can hold CS# low by hand. Never move the supply under a
        // selected chip.
        self.select(false);
        self.vio.set(voltage);
        Ok(())
    }
    fn blocking_write(&mut self, data: &[u8]) -> Result<(), Error> {
        self.spi.blocking_write(data).map_err(|_| Error::Hardware)
    }
    fn blocking_read(&mut self, data: &mut [u8]) -> Result<(), Error> {
        self.spi.blocking_read(data).map_err(|_| Error::Hardware)
    }
    async fn write(&mut self, data: &[u8]) -> Result<(), Error> {
        self.spi.write(data).await.map_err(|_| Error::Hardware)
    }
    async fn read(&mut self, data: &mut [u8]) -> Result<(), Error> {
        self.spi.read(data).await.map_err(|_| Error::Hardware)
    }
}

pub const RX_RING_SIZE: usize = 4096;
pub struct UsartRx(pub RingBufferedUartRx<'static, peripherals::USART8>);
pub struct UsartTx {
    uart: UartTx<'static, peripherals::USART8, Async>,
    driving: bool,
}
impl UsartTx {
    /// PB4 is also CC2 of the USB-C connector, where a driven pin can break the
    /// connection over a C-to-C cable. Leave it alone until the UART is used.
    pub fn new(uart: UartTx<'static, peripherals::USART8, Async>) -> Self {
        drive_tx(false);
        Self {
            uart,
            driving: false,
        }
    }
}
/// PB4: UART output, or a floating input.
fn drive_tx(active: bool) {
    let (mode, cnf) = if active {
        (
            vals::Mode::OUTPUT_50MHZ,
            vals::Cnf::PULL_IN__AF_PUSH_PULL_OUT,
        )
    } else {
        (vals::Mode::INPUT, vals::Cnf::FLOATING_IN__OPEN_DRAIN_OUT)
    };
    critical_section::with(|_| {
        GPIOB.cfglr().modify(|w| {
            w.set_mode(4, mode);
            w.set_cnf(4, cnf);
        });
    });
}

impl dedi_core::aux::UartRx for UsartRx {
    async fn read_byte(&mut self) -> Result<u8, UartError> {
        let mut byte = [0];
        self.read(&mut byte).await?;
        Ok(byte[0])
    }
    async fn read(&mut self, buffer: &mut [u8]) -> Result<usize, UartError> {
        // On a line that never goes idle the HAL wakes at half a ring, more than
        // the core's queue holds. Dropping its read loses nothing, so look at
        // the ring every millisecond instead.
        loop {
            let poll = Duration::from_millis(1);
            if let Ok(result) = with_timeout(poll, self.0.read(buffer)).await {
                return result.map_err(|_| UartError);
            }
        }
    }
    fn set_baud(&mut self, baud: u32) -> Result<(), UartError> {
        if baud == 0 {
            return Err(UartError);
        }
        let divider = (ch32_hal::rcc::clocks().pclk1.0 + baud / 2) / baud;
        if !(16..=u32::from(u16::MAX)).contains(&divider) {
            return Err(UartError);
        }
        // The caller waited for TX to finish. The receiver's interrupt handler
        // also writes CTLR1.
        critical_section::with(|_| {
            USART8.ctlr1().modify(|w| w.set_ue(false));
            USART8.brr().write(|w| w.0 = divider);
            USART8.ctlr1().modify(|w| w.set_ue(true));
        });
        self.0.start_uart();
        Ok(())
    }
    async fn flush_rx(&mut self) -> Result<(), UartError> {
        self.0.start_uart();
        Ok(())
    }
}
impl dedi_core::aux::UartTx for UsartTx {
    async fn write(&mut self, data: &[u8]) -> Result<(), UartError> {
        if data.is_empty() {
            return Ok(());
        }
        if !self.driving {
            drive_tx(true);
            self.driving = true;
            // At least a frame of idle line, down to the lowest baud rate, so
            // the receiver sees the first start bit.
            Timer::after_millis(6).await;
        }
        self.uart.write(data).await.map_err(|_| UartError)?;
        // DMA completion precedes the final stop bit.
        with_timeout(Duration::from_millis(100), self.uart.flush())
            .await
            .map_err(|_| UartError)?
            .map_err(|_| UartError)
    }
}

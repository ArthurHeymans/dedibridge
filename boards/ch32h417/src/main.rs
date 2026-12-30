#![no_std]
#![no_main]
mod backend;
mod usb_compat;
mod vio;
use backend::*;
use ch32_hal::{
    self as hal, bind_interrupts,
    gpio::{Flex, Input, Level, Output, OutputOpenDrain, Pull, Speed},
    peripherals::*,
    rcc,
    spi::{self, Spi},
    time::Hertz,
    usart::{self, Uart},
    usb::EndpointDataBuffer64,
};
use dedi_core::{
    aux::AuxState,
    bulk::Shared,
    flash::SingleFlash,
    gpio::{BoardGpio, Leds},
    handler::DediprogHandler,
    transport::{GuardedEndpoint, UsbIn, UsbOut},
};
use dedi_protocol::{aux::DeviceInfo, identity::DeviceIdentity};
use defmt_rtt as _;
use embassy_executor::Spawner;
use embassy_usb::Builder;
use panic_halt as _;
use static_cell::StaticCell;
use usb_compat::{Driver, EP_BUFFERS, FsRecovery};
use vio::Vio;

bind_interrupts!(struct Irqs {
    USBFS => hal::usbfs::InterruptHandler<USBFS>;
    USART8 => usart::InterruptHandler<USART8>;
});
type FlashShared = Shared<SingleFlash<FlashBus>, Leds<Output<'static>>, FsRecovery>;
type Gpio = BoardGpio<OutputOpenDrain<'static>, Input<'static>>;
type Out = <Driver as embassy_usb::driver::Driver<'static>>::EndpointOut;
type In = <Driver as embassy_usb::driver::Driver<'static>>::EndpointIn;
static AUX: AuxState = AuxState::new(DeviceInfo::new(
    4,
    <SingleFlash<FlashBus> as dedi_core::flash::Flash>::IO_MODES,
    3_000_000,
));

#[embassy_executor::main(entry = "qingke_rt::entry")]
async fn main(spawner: Spawner) -> ! {
    // The 480 MHz USBHS PLL feeds both the core (V3F at 120 MHz) and USBFS.
    let mut rcc = rcc::Config::with_sysclk_480m_v5f_240m_v3f_120m_hse();
    rcc.mux.usbfssrc = hal::pac::rcc::vals::Usbfssrc::USBHS_PLL;
    let p = hal::init(hal::Config {
        rcc,
        ..Default::default()
    });
    let vio = Vio::new(p.PB10, p.PE8, p.PE9, p.PE10, p.PE11);
    let mut cfg = spi::Config::default();
    cfg.frequency = Hertz::hz(24_000_000);
    let spi = Spi::new(p.SPI3, p.PC10, p.PC12, p.PC11, p.DMA1_CH1, p.DMA1_CH2, cfg);
    let flash = SingleFlash::new(FlashBus {
        spi,
        cs: Flex::new(p.PD0),
        vio,
    });
    // Green and blue, from 3.3 V to the pin.
    let leds = Leds::new(
        [
            Some(Output::new(p.PC2, Level::High, Speed::Low)),
            Some(Output::new(p.PC3, Level::High, Speed::Low)),
            None,
        ],
        0b011,
    );
    static SHARED: StaticCell<FlashShared> = StaticCell::new();
    let shared = SHARED.init(Shared::new(flash, leds));
    static IDENTITY: StaticCell<DeviceIdentity> = StaticCell::new();
    let identity = IDENTITY.init(DeviceIdentity::from_mcu_id(&hal::signature::unique_id()));

    // UART and board control sit on fixed 3.3 V pins, whatever the flash uses.
    let (tx, rx) = Uart::new(
        p.USART8,
        p.PA8,
        p.PB4,
        Irqs,
        p.DMA1_CH3,
        p.DMA1_CH4,
        usart::Config::default(),
    )
    .unwrap()
    .split();
    let tx = UsartTx::new(tx);
    static RX_RING: StaticCell<[u8; RX_RING_SIZE]> = StaticCell::new();
    let rx = rx.into_ring_buffered(RX_RING.init([0; RX_RING_SIZE]));
    let gpio = BoardGpio::new(
        OutputOpenDrain::new(p.PA5, Level::High, Speed::Low),
        OutputOpenDrain::new(p.PA6, Level::High, Speed::Low),
        Input::new(p.PA7, Pull::None),
        Input::new(p.PC4, Pull::None),
    );

    static EP_BUFFER: StaticCell<[EndpointDataBuffer64; EP_BUFFERS]> = StaticCell::new();
    let driver = Driver(hal::usbfs::Driver::new(
        p.USBFS,
        p.PA12,
        p.PA11,
        EP_BUFFER.init(core::array::from_fn(|_| EndpointDataBuffer64::default())),
    ));
    static CONFIG: StaticCell<[u8; 512]> = StaticCell::new();
    static BOS: StaticCell<[u8; 256]> = StaticCell::new();
    static MSOS: StaticCell<[u8; 256]> = StaticCell::new();
    static CONTROL: StaticCell<[u8; 128]> = StaticCell::new();
    let mut builder = Builder::new(
        driver,
        dedi_core::usb::config(identity),
        CONFIG.init([0; 512]),
        BOS.init([0; 256]),
        MSOS.init([0; 256]),
        CONTROL.init([0; 128]),
    );
    static HANDLER: StaticCell<
        DediprogHandler<'static, SingleFlash<FlashBus>, Leds<Output<'static>>, FsRecovery>,
    > = StaticCell::new();
    builder.handler(HANDLER.init(DediprogHandler::new(shared, identity)));
    let endpoints = dedi_core::usb::interfaces(&mut builder, 64, false);
    spawner.spawn(usb_task(builder.build()).unwrap());
    spawner.spawn(bulk_task(shared, endpoints.flash_in, endpoints.flash_out).unwrap());
    spawner.spawn(aux_task(endpoints.aux_out, endpoints.aux_in).unwrap());
    spawner.spawn(rx_task(UsartRx(rx)).unwrap());
    spawner.spawn(tx_task(tx).unwrap());
    spawner.spawn(gpio_task(gpio).unwrap());
    loop {
        embassy_time::Timer::after_secs(3600).await;
    }
}
#[embassy_executor::task]
async fn usb_task(mut usb: embassy_usb::UsbDevice<'static, Driver>) {
    usb.run().await;
}
#[embassy_executor::task]
async fn bulk_task(shared: &'static FlashShared, input: In, output: Out) {
    shared
        .run(
            UsbIn::<_, FsRecovery>::new(input, 64),
            UsbOut::<_, FsRecovery>::new(output),
        )
        .await;
}
#[embassy_executor::task]
async fn aux_task(output: Out, input: In) {
    AUX.run_usb(
        GuardedEndpoint::<_, FsRecovery>::new(output),
        GuardedEndpoint::<_, FsRecovery>::new(input),
    )
    .await;
}
#[embassy_executor::task]
async fn rx_task(rx: UsartRx) {
    AUX.run_rx(rx).await;
}
#[embassy_executor::task]
async fn tx_task(tx: UsartTx) {
    AUX.run_tx(tx).await;
}
#[embassy_executor::task]
async fn gpio_task(gpio: Gpio) {
    AUX.run_gpio(gpio).await;
}

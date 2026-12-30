//! ch32-hal implements embassy-usb-driver 0.3, while the workspace is on
//! embassy-usb 0.6 (driver 0.2) until embassy-rp and embassy-stm32 release
//! support for 0.3. Delete this module when they do.
//!
//! Driver 0.3 merged the control pipe into the bus and moves whole control
//! transfers instead of packets. The two halves here share the bus behind a
//! mutex: only `Bus::poll` holds it across a wait, and embassy-usb drops that
//! future before it runs a control transfer or touches an endpoint.

use core::{
    future::Future,
    pin::pin,
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
    task::{Context, Poll, Waker},
};

use dedi_core::transport::Recovery;
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::Mutex, signal::Signal};
use embassy_usb::driver as old;
use embassy_usb_driver::{self as new, Bus as _, Driver as _};
use static_cell::StaticCell;

type HalDriver = ch32_hal::usbfs::Driver<'static, ch32_hal::peripherals::USBFS, EP_BUFFERS, 64>;
type HalBus = <HalDriver as new::Driver<'static>>::Bus;
type SharedBus = Mutex<CriticalSectionRawMutex, HalBus>;

pub const EP_BUFFERS: usize = 5;
/// Fits the largest control transfer: the 512-byte configuration buffer.
const CONTROL_BUFFER: usize = 512;

static SETUP: Signal<CriticalSectionRawMutex, [u8; 8]> = Signal::new();

/// The HAL's endpoint operations are `async` in the trait but never wait.
fn now<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => unreachable!("endpoint operation waited"),
    }
}

fn new_address(address: old::EndpointAddress) -> new::EndpointAddress {
    u8::from(address).into()
}
fn old_error(error: new::EndpointError) -> old::EndpointError {
    match error {
        new::EndpointError::BufferOverflow => old::EndpointError::BufferOverflow,
        _ => old::EndpointError::Disabled,
    }
}
fn config(
    kind: old::EndpointType,
    address: Option<old::EndpointAddress>,
    max_packet_size: u16,
    interval_ms: u8,
) -> new::EndpointConfig {
    let kind = match kind {
        old::EndpointType::Control => new::EndpointType::Control,
        old::EndpointType::Isochronous => new::EndpointType::Isochronous,
        old::EndpointType::Bulk => new::EndpointType::Bulk,
        old::EndpointType::Interrupt => new::EndpointType::Interrupt,
    };
    new::EndpointConfig::new(
        address.map(new_address),
        kind,
        max_packet_size,
        new::EndpointInterval::from_ms(interval_ms),
    )
}

pub struct Driver(pub HalDriver);

impl old::Driver<'static> for Driver {
    type EndpointOut = Endpoint<<HalDriver as new::Driver<'static>>::EndpointOut>;
    type EndpointIn = Endpoint<<HalDriver as new::Driver<'static>>::EndpointIn>;
    type ControlPipe = ControlPipe;
    type Bus = Bus;

    fn alloc_endpoint_out(
        &mut self,
        kind: old::EndpointType,
        address: Option<old::EndpointAddress>,
        max_packet_size: u16,
        interval_ms: u8,
    ) -> Result<Self::EndpointOut, old::EndpointAllocError> {
        self.0
            .alloc_endpoint_out(&config(kind, address, max_packet_size, interval_ms))
            .map(|endpoint| Endpoint::new(endpoint, kind))
            .map_err(|_| old::EndpointAllocError)
    }
    fn alloc_endpoint_in(
        &mut self,
        kind: old::EndpointType,
        address: Option<old::EndpointAddress>,
        max_packet_size: u16,
        interval_ms: u8,
    ) -> Result<Self::EndpointIn, old::EndpointAllocError> {
        self.0
            .alloc_endpoint_in(&config(kind, address, max_packet_size, interval_ms))
            .map(|endpoint| Endpoint::new(endpoint, kind))
            .map_err(|_| old::EndpointAllocError)
    }
    fn start(self, control_max_packet_size: u16) -> (Bus, ControlPipe) {
        static BUS: StaticCell<SharedBus> = StaticCell::new();
        let bus: &'static SharedBus = BUS.init(Mutex::new(self.0.start(control_max_packet_size)));
        let control = ControlPipe {
            bus,
            max_packet_size: control_max_packet_size.into(),
            length: 0,
            buffer: [0; CONTROL_BUFFER],
            used: 0,
        };
        (Bus(bus), control)
    }
}

pub struct Bus(&'static SharedBus);

impl Bus {
    fn with<T>(&mut self, f: impl FnOnce(&mut HalBus) -> T) -> T {
        f(&mut self.0.try_lock().expect("bus polled during a request"))
    }
}
impl old::Bus for Bus {
    async fn enable(&mut self) {
        self.0.lock().await.enable().await;
    }
    async fn disable(&mut self) {
        self.0.lock().await.disable().await;
    }
    async fn poll(&mut self) -> old::Event {
        let mut bus = self.0.lock().await;
        loop {
            return match bus.poll().await {
                new::Event::Setup(packet) => {
                    SETUP.signal(packet);
                    continue;
                }
                new::Event::Reset(_) => {
                    SETUP.reset();
                    old::Event::Reset
                }
                new::Event::Suspend => {
                    SETUP.reset();
                    old::Event::Suspend
                }
                new::Event::Resume => old::Event::Resume,
                new::Event::PowerDetected => old::Event::PowerDetected,
                new::Event::PowerRemoved => old::Event::PowerRemoved,
                _ => continue,
            };
        }
    }
    fn endpoint_set_enabled(&mut self, address: old::EndpointAddress, enabled: bool) {
        self.with(|bus| now(bus.endpoint_set_enabled(new_address(address), enabled)));
        if let Some(pipe) = FlashPipe::at(address) {
            pipe.reset();
        }
    }
    fn endpoint_set_stalled(&mut self, address: old::EndpointAddress, stalled: bool) {
        let hal = new_address(address);
        self.with(|bus| {
            if let Some(pipe) = FlashPipe::at(address)
                && !stalled
                && pipe.is_halted()
            {
                // Drops the packet the HAL may still have armed.
                now(bus.endpoint_set_enabled(hal, false));
                now(bus.endpoint_set_enabled(hal, true));
                pipe.reset();
            }
            now(bus.endpoint_set_stalled(hal, stalled));
        });
    }
    fn endpoint_is_stalled(&mut self, address: old::EndpointAddress) -> bool {
        FlashPipe::at(address).is_some_and(FlashPipe::is_halted)
            || self.with(|bus| bus.endpoint_is_stalled(new_address(address)))
    }
    async fn remote_wakeup(&mut self) -> Result<(), old::Unsupported> {
        Err(old::Unsupported)
    }
}

pub struct ControlPipe {
    bus: &'static SharedBus,
    max_packet_size: usize,
    /// wLength of the current request.
    length: usize,
    buffer: [u8; CONTROL_BUFFER],
    /// Data collected (IN) or already handed out (OUT).
    used: usize,
}
impl old::ControlPipe for ControlPipe {
    fn max_packet_size(&self) -> usize {
        self.max_packet_size
    }
    async fn setup(&mut self) -> [u8; 8] {
        let packet = SETUP.wait().await;
        self.length = u16::from_le_bytes([packet[6], packet[7]]).into();
        packet
    }
    async fn data_out(
        &mut self,
        data: &mut [u8],
        first: bool,
        _last: bool,
    ) -> Result<usize, old::EndpointError> {
        if first {
            self.used = 0;
            let buffer = self
                .buffer
                .get_mut(..self.length)
                .ok_or(old::EndpointError::BufferOverflow)?;
            self.length = self
                .bus
                .lock()
                .await
                .control_data_out(buffer)
                .await
                .map_err(old_error)?;
        }
        let count = data.len().min(self.length - self.used);
        data[..count].copy_from_slice(&self.buffer[self.used..][..count]);
        self.used += count;
        Ok(count)
    }
    async fn data_in(
        &mut self,
        data: &[u8],
        first: bool,
        last: bool,
    ) -> Result<(), old::EndpointError> {
        if first {
            self.used = 0;
        }
        self.buffer
            .get_mut(self.used..self.used + data.len())
            .ok_or(old::EndpointError::BufferOverflow)?
            .copy_from_slice(data);
        self.used += data.len();
        if !last {
            return Ok(());
        }
        // embassy-usb 0.6 passes a zero-length packet as an empty last chunk.
        self.bus
            .lock()
            .await
            .control_data_in(&self.buffer[..self.used], data.is_empty())
            .await
            .map_err(|_| old::EndpointError::Disabled)
    }
    async fn accept(&mut self) {
        self.bus.lock().await.control_accept().await;
    }
    async fn reject(&mut self) {
        self.bus.lock().await.control_reject().await;
    }
    async fn accept_set_address(&mut self, address: u8) {
        self.bus
            .lock()
            .await
            .control_accept_set_address(address)
            .await;
    }
}

pub struct Endpoint<E> {
    endpoint: E,
    info: old::EndpointInfo,
}
impl<E: new::Endpoint> Endpoint<E> {
    fn new(endpoint: E, ep_type: old::EndpointType) -> Self {
        let info = endpoint.info();
        Self {
            endpoint,
            info: old::EndpointInfo {
                addr: u8::from(info.addr).into(),
                ep_type,
                max_packet_size: info.max_packet_size,
                interval_ms: 0,
            },
        }
    }
}
impl<E: new::Endpoint> old::Endpoint for Endpoint<E> {
    fn info(&self) -> &old::EndpointInfo {
        &self.info
    }
    async fn wait_enabled(&mut self) {
        self.endpoint.wait_enabled().await;
    }
}
impl<E: new::EndpointIn> old::EndpointIn for Endpoint<E> {
    async fn write(&mut self, data: &[u8]) -> Result<(), old::EndpointError> {
        self.endpoint
            .write_transfer(data, false)
            .await
            .map_err(old_error)
    }
}
impl<E: new::EndpointOut> old::EndpointOut for Endpoint<E> {
    async fn read(&mut self, data: &mut [u8]) -> Result<usize, old::EndpointError> {
        // One packet, as driver 0.2 specifies: a transfer read ends early only
        // on a short packet, so never offer it room for a second one.
        let packet = data.len().min(self.info.max_packet_size.into());
        self.endpoint
            .read_transfer(&mut data[..packet])
            .await
            .map_err(old_error)
    }
}

/// One direction of the flash interface.
///
/// It halts when a transfer fails or a packet future is dropped halfway, and
/// takes no new transfer until the host resets it: the HAL keeps a dropped
/// packet armed, and it must not reach the next transfer.
struct FlashPipe {
    halted: AtomicBool,
    /// Counts resets, so a packet future that outlives one does not halt the
    /// fresh pipe.
    resets: AtomicU32,
}
static FLASH_IN: FlashPipe = FlashPipe::new();
static FLASH_OUT: FlashPipe = FlashPipe::new();

impl FlashPipe {
    const fn new() -> Self {
        Self {
            halted: AtomicBool::new(false),
            resets: AtomicU32::new(0),
        }
    }
    fn of(input: bool) -> &'static Self {
        if input { &FLASH_IN } else { &FLASH_OUT }
    }
    /// None for the UART and GPIO endpoints, whose messages survive a
    /// cancelled wait.
    fn at(address: old::EndpointAddress) -> Option<&'static Self> {
        match (address.index(), address.direction()) {
            (1, old::Direction::Out) => Some(&FLASH_OUT),
            (2, old::Direction::In) => Some(&FLASH_IN),
            _ => None,
        }
    }
    fn is_halted(&self) -> bool {
        self.halted.load(Ordering::Relaxed)
    }
    fn reset(&self) {
        self.resets.fetch_add(1, Ordering::Relaxed);
        self.halted.store(false, Ordering::Relaxed);
    }
}

pub struct FsRecovery;
/// The pipe a packet belongs to and its reset count, until it completes.
pub struct PacketGuard(Option<(&'static FlashPipe, u32)>);

impl Recovery for FsRecovery {
    type Guard = PacketGuard;
    fn packet_guard(endpoint: old::EndpointAddress) -> PacketGuard {
        PacketGuard(FlashPipe::at(endpoint).map(|pipe| (pipe, pipe.resets.load(Ordering::Relaxed))))
    }
    fn complete(guard: &mut PacketGuard) {
        guard.0 = None;
    }
    fn can_submit(input: bool) -> bool {
        !FlashPipe::of(input).is_halted()
    }
    fn prepare(input: bool, stalled: bool) {
        use ch32_hal::pac::{
            USBFS,
            usbfs::{
                UsbfsDevice,
                vals::{EpRxResponse, EpTxResponse},
            },
        };
        // An idle pipe already answers NAK, and the HAL arms it per packet.
        if !stalled {
            return;
        }
        FlashPipe::of(input).halted.store(true, Ordering::Relaxed);
        let usb = unsafe { UsbfsDevice::from_ptr(USBFS.as_ptr()) };
        critical_section::with(|_| {
            if input {
                usb.uep_tx_ctrl(2)
                    .modify(|w| w.set_mask_uep_t_res(EpTxResponse::STALL));
            } else {
                usb.uep_rx_ctrl(1)
                    .modify(|w| w.set_mask_uep_r_res(EpRxResponse::STALL));
            }
        });
    }
}
impl Drop for PacketGuard {
    fn drop(&mut self) {
        if let Some((pipe, resets)) = self.0
            && resets == pipe.resets.load(Ordering::Relaxed)
        {
            pipe.halted.store(true, Ordering::Relaxed);
        }
    }
}

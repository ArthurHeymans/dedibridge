// SPDX-License-Identifier: GPL-2.0-only
// Programs the nanoCH32H417 through its onboard WCH-LinkE debug probe. The
// protocol follows ch32-rs/wlink (docs/protocol, src/operations.rs).
import { CH32H417_LOADER } from "../../vendor/wlink/ch32h417-loader.js";
import type { Backend, InstallResult, Progress } from "../installer.js";

const FLASH_BASE = 0x08000000;
const CH32H41X = 0xc6;
const CH32H417QEU6 = 0x4170050d;
const REVISION = 0x000000f0;
/** The variant byte of a WCH-LinkE, in both of its forms. */
const LINK_E = [0x02, 0x12];
/** The probe acknowledges flash data in blocks of this size. */
const BLOCK = 4096;

/** The probe's USB endpoints, or a fake. */
export interface LinkPort {
  send(endpoint: number, data: Uint8Array): Promise<void>;
  receive(endpoint: number, length: number): Promise<Uint8Array>;
  /** Largest packet of the data endpoint. */
  packetSize: number;
}

/** The probe answered, but refused the command. */
class Refused extends Error {}

export class WchLink {
  private dataPacket = 256;
  version = "";
  constructor(private port: LinkPort) {}

  /** Sends one command and returns the `length` bytes of its reply. */
  private async command(
    length: number,
    id: number,
    ...payload: number[]
  ): Promise<Uint8Array> {
    await this.port.send(
      1,
      Uint8Array.from([0x81, id, payload.length, ...payload]),
    );
    const reply = await this.port.receive(1, 64);
    if (
      reply[0] !== 0x82 ||
      reply[1] !== id ||
      reply[2] !== length ||
      reply.length !== 3 + length
    )
      throw new Refused(
        `WCH-LinkE refused command 0x${id.toString(16)}. Replug the board and try again.`,
      );
    return reply.subarray(3);
  }
  private async expect(value: number, id: number, ...payload: number[]) {
    const reply = await this.command(1, id, ...payload);
    if (reply[0] !== value)
      throw new Error(
        `WCH-LinkE command 0x${id.toString(16)} failed with 0x${(reply[0] ?? 0).toString(16)}.`,
      );
  }
  private region(id: number, length: number): Promise<Uint8Array> {
    const payload = new DataView(new ArrayBuffer(8));
    payload.setUint32(0, FLASH_BASE);
    payload.setUint32(4, length);
    return this.command(1, id, ...new Uint8Array(payload.buffer));
  }
  private async sendData(data: Uint8Array): Promise<void> {
    for (let offset = 0; offset < data.length; offset += this.dataPacket) {
      const packet = new Uint8Array(this.dataPacket).fill(0xff);
      packet.set(data.subarray(offset, offset + this.dataPacket));
      await this.port.send(2, packet);
    }
  }

  /** Halts the chip and checks that this firmware may replace what is on it. */
  private async attach(): Promise<void> {
    const [major = 0, minor = 0, variant = 0] = await this.command(
      4,
      0x0d,
      0x01,
    );
    if (!LINK_E.includes(variant)) throw new Error("This is not a WCH-LinkE.");
    const packed = 16 * major + minor;
    this.version = `v${packed >> 4}.${packed & 15}`;
    // From v3.8 on the probe takes 512 bytes per packet.
    this.dataPacket = packed >= 0x38 ? 512 : 256;
    await this.expect(1, 0x0c, CH32H41X, 1);
    let chip: Uint8Array;
    try {
      chip = await this.command(5, 0x0d, 0x02);
    } catch (error) {
      if (!(error instanceof Refused)) throw error;
      // A session that was cut off leaves the probe attached.
      await this.detach();
      await this.expect(1, 0x0c, CH32H41X, 1);
      chip = await this.command(5, 0x0d, 0x02);
    }
    const id = new DataView(chip.buffer, chip.byteOffset).getUint32(1);
    if (chip[0] !== CH32H41X || (id & ~REVISION) >>> 0 !== CH32H417QEU6)
      throw new Error(
        "This image requires a CH32H417QEU6. Other chips cannot be flashed.",
      );
    const readProtection = await this.command(1, 0x06, 0x01);
    const writeProtection = await this.command(1, 0x06, 0x04);
    if (readProtection[0] !== 2 || writeProtection[0] !== 0)
      throw new Error(
        "CH32 flash is protected. Resolve protection with native tools; this installer never changes option bytes.",
      );
  }
  /** Runs `use` on the halted chip, and lets go of it however that ends. */
  async attached<T>(use: () => Promise<T>, signal?: AbortSignal): Promise<T> {
    try {
      await this.attach();
      return await use();
    } catch (error) {
      // Stopping closes the device, so the transfer fails first.
      signal?.throwIfAborted();
      throw error;
    } finally {
      // Fails if the device is closed or gone. Then there is nothing to free.
      await this.detach().catch(() => {});
    }
  }
  private async detach(): Promise<void> {
    await this.command(1, 0x0d, 0xff);
  }
  async reset(): Promise<void> {
    await this.command(1, 0x0b, 0x01);
  }

  async write(
    data: Uint8Array,
    progress: (done: number) => void,
    signal: AbortSignal,
  ): Promise<void> {
    await this.region(0x01, data.length);
    await this.expect(5, 0x02, 0x05);
    await this.sendData(CH32H417_LOADER);
    await this.expect(7, 0x02, 0x07);
    await this.expect(2, 0x02, 0x02);
    for (let offset = 0; offset < data.length; offset += BLOCK) {
      signal.throwIfAborted();
      const block = data.subarray(offset, offset + BLOCK);
      await this.sendData(block);
      const reply = await this.port.receive(2, this.port.packetSize);
      if (
        reply.length !== 4 ||
        [0x41, 1, 1, 4].some((byte, index) => reply[index] !== byte)
      )
        throw new Error(
          `Programming failed at flash offset 0x${offset.toString(16)}.`,
        );
      progress(offset + block.length);
    }
    await this.expect(8, 0x02, 0x08);
  }

  /** Reads back `length` bytes, a multiple of four, in blocks. */
  async read(
    length: number,
    block: (offset: number, data: Uint8Array) => void,
  ): Promise<void> {
    await this.region(0x03, length);
    await this.expect(0x0c, 0x02, 0x0c);
    const { packetSize } = this.port;
    for (let offset = 0; offset < length;) {
      const wanted = Math.min(BLOCK, length - offset);
      const data = new Uint8Array(wanted);
      for (let filled = 0; filled < wanted;) {
        const part = await this.port.receive(
          2,
          Math.ceil((wanted - filled) / packetSize) * packetSize,
        );
        if (part.length === 0 || part.length > wanted - filled)
          throw new Error("WCH-LinkE returned an invalid readback.");
        data.set(part, filled);
        filled += part.length;
      }
      // Words arrive most significant byte first.
      const words = new DataView(data.buffer, data.byteOffset, data.length);
      for (let i = 0; i < wanted; i += 4)
        words.setUint32(i, words.getUint32(i), true);
      block(offset, data);
      offset += wanted;
    }
  }
}

export async function installLink(
  link: WchLink,
  image: Uint8Array,
  progress: Progress,
  signal: AbortSignal,
): Promise<InstallResult> {
  const data = new Uint8Array(Math.ceil(image.length / 4) * 4).fill(0xff);
  data.set(image);
  signal.throwIfAborted();
  // This checks the chip again: it may have been swapped since connecting.
  return link.attached(async () => {
    progress("write", 0, data.length);
    await link.write(
      data,
      (done) => progress("write", done, data.length),
      signal,
    );
    progress("verify", 0, data.length);
    await link.read(data.length, (offset, actual) => {
      signal.throwIfAborted();
      if (!actual.every((byte, index) => byte === data[offset + index]))
        throw new Error(
          `Readback verification failed in the block at flash offset 0x${offset.toString(16)}.`,
        );
      progress("verify", offset + actual.length, data.length);
    });
    try {
      await link.reset();
      return { rebooted: true };
    } catch {
      signal.throwIfAborted();
      return { rebooted: false };
    }
  }, signal);
}

/** One WebUSB transfer. The probe never takes this long, unless it hangs. */
async function transfer<T extends { status: string }>(
  close: () => Promise<void>,
  operation: Promise<T>,
): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    const result = await Promise.race([
      operation,
      new Promise<never>((_, reject) => {
        timer = setTimeout(() => {
          reject(new Error("WCH-LinkE did not answer. Replug the board."));
          // Also ends the transfer that is still pending.
          void close();
        }, 5000);
      }),
    ]);
    if (result.status !== "ok")
      throw new Error(`USB transfer failed: ${result.status}`);
    return result;
  } finally {
    clearTimeout(timer);
  }
}

export async function requestLink(): Promise<Backend> {
  if (!navigator.usb) throw new Error("WebUSB is not available.");
  const device = await navigator.usb.requestDevice({
    filters: [{ vendorId: 0x1a86, productId: 0x8010 }],
  });
  // Stop, a timeout and the installer can all close it. Each waits for the
  // same close, so Connect is not offered before the device is free.
  let closing: Promise<void> | undefined;
  const close = () => (closing ??= device.close().catch(() => {}));
  try {
    await device.open();
    if (!device.configuration) await device.selectConfiguration(1);
    await device.claimInterface(0);
    const data = device.configuration?.interfaces
      .find((entry) => entry.interfaceNumber === 0)
      ?.alternates[0]?.endpoints.find(
        (entry) => entry.endpointNumber === 2 && entry.direction === "in",
      );
    if (!data) throw new Error("This is not a supported WCH-LinkE.");
    const link = new WchLink({
      packetSize: data.packetSize,
      async send(endpoint, bytes) {
        const { bytesWritten } = await transfer(
          close,
          device.transferOut(endpoint, Uint8Array.from(bytes)),
        );
        if (bytesWritten !== bytes.length)
          throw new Error("USB transfer was incomplete.");
      },
      async receive(endpoint, length) {
        const { data } = await transfer(
          close,
          device.transferIn(endpoint, length),
        );
        if (!data) throw new Error("USB transfer returned no data.");
        return new Uint8Array(
          data.buffer,
          data.byteOffset,
          data.byteLength,
        ).slice();
      },
    });
    // Attaching halts the chip. Let it run until the installation starts.
    await link.attached(async () => {});
    return {
      board: "ch32h417",
      name: `CH32H417QEU6 · WCH-LinkE ${link.version}`,
      device,
      install: (image, progress, signal) =>
        installLink(link, image.data, progress, signal),
      close,
    };
  } catch (error) {
    await close();
    throw error;
  }
}

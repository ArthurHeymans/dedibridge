// SPDX-License-Identifier: GPL-2.0-only
import { WebUsbTransport, WchIspFlasher, type ConnectedChip } from "wchisp-web";
import type { Backend } from "../installer.js";

export function checkWchDevice(info: ConnectedChip): void {
  if (
    info.chipId !== 0x70 ||
    info.deviceType !== 0x17 ||
    info.chip?.name !== "CH32V307VCT6"
  ) {
    throw new Error(
      "This image requires CH32V307VCT6. Unknown or other chips cannot be flashed.",
    );
  }
  if (info.configRaw.length < 26 || info.uid.length !== 8)
    throw new Error("Incomplete CH32 configuration/UID response.");
  if (
    info.codeFlashProtected ||
    info.configRaw[2] !== 0xa5 ||
    !info.configRaw.slice(10, 14).every((byte) => byte === 0xff)
  ) {
    throw new Error(
      "CH32 flash is protected. Resolve protection with native tools; this installer never changes option bytes.",
    );
  }
  const config = new DataView(
    info.configRaw.buffer,
    info.configRaw.byteOffset,
    info.configRaw.byteLength,
  ).getUint32(2, true);
  if (((config >>> 22) & 3) === 3) {
    throw new Error(
      "CH32 is configured for only 32 KiB SRAM; DediBridge needs at least 64 KiB. Configure with native tools first.",
    );
  }
}

export async function requestWch(): Promise<Backend> {
  if (!navigator.usb) throw new Error("WebUSB is not available.");
  const device = await navigator.usb.requestDevice({
    filters: WebUsbTransport.DEFAULT_VENDOR_IDS.map((vendorId) => ({
      vendorId,
      productId: WebUsbTransport.DEFAULT_PRODUCT_ID,
    })),
  });
  const transport = await WebUsbTransport.openDevice(device);
  const isp = new WchIspFlasher(transport);
  try {
    const info = await isp.connect();
    checkWchDevice(info);
    return {
      board: "ch32v307",
      name: `CH32V307VCT6 · UID ${Array.from(info.uid, (byte) => byte.toString(16).padStart(2, "0")).join("")}`,
      async install(image, progress, signal) {
        signal.throwIfAborted();
        // Re-read identity/config immediately before erase, not just at pairing.
        checkWchDevice(await isp.connect());
        signal.throwIfAborted();
        await isp.flash(image.data, {
          unprotect: false,
          erase: true,
          verify: true,
          reset: false,
          progress(event) {
            signal.throwIfAborted();
            progress(event.phase, event.done, event.total);
          },
        });
        signal.throwIfAborted();
        try {
          await isp.reset();
          return { rebooted: true };
        } catch {
          signal.throwIfAborted();
          return { rebooted: false };
        }
      },
      close: () => isp.close(),
      device,
    };
  } catch (error) {
    await isp.close();
    throw error;
  }
}

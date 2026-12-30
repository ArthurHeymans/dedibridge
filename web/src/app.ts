// SPDX-License-Identifier: GPL-2.0-only
import { Installer, type Backend } from "./installer.js";
import {
  FILENAMES,
  MAX_IMAGE_BYTES,
  sha256,
  validateImage,
  type Board,
  type Image,
} from "./images.js";
import { loadRelease, loadReleaseImage, type Release } from "./releases.js";
import { requestWch } from "./backends/wch.js";
import { requestPico } from "./backends/pico.js";
import { requestLink } from "./backends/wchlink.js";

interface BoardUi {
  /** The bootloader instructions, by element id. */
  bootGuide: string;
  /** The board guide in docs/boards, and its diagram in docs/pinouts. */
  docs: string;
  name: string;
  /** What to know before connecting a flash chip. */
  flashVoltage: string;
  connectLabel: string;
  request: () => Promise<Backend>;
}
const FIXED_3V3 =
  "This board's flash pins always use 3.3 V. A 1.8 V flash chip needs level shifters and its own supply.";
const BOARDS: Record<Board, BoardUi> = {
  rp2040: {
    bootGuide: "pico-guide",
    docs: "pico",
    name: "Raspberry Pi Pico",
    flashVoltage: FIXED_3V3,
    connectLabel: "Connect bootloader",
    request: requestPico,
  },
  ch32v307: {
    bootGuide: "wch-guide",
    docs: "ch32v307",
    name: "CH32V307 devboard",
    flashVoltage: FIXED_3V3,
    connectLabel: "Connect bootloader",
    request: requestWch,
  },
  ch32h417: {
    bootGuide: "link-guide",
    docs: "ch32h417",
    name: "nanoCH32H417",
    flashVoltage:
      "For a 1.8 V flash chip, pass voltage=1.8V to flashprog every time. Without it, the pins go to 3.3 V, which can destroy the chip.",
    connectLabel: "Connect WCH-Link",
    request: requestLink,
  },
};

function element<T extends HTMLElement>(id: string): T {
  const found = document.getElementById(id);
  if (!found) throw new Error(`Missing UI element: ${id}`);
  return found as T;
}
const installer = new Installer();
const controls = {
  board: element<HTMLFieldSetElement>("board-controls"),
  file: element<HTMLInputElement>("file"),
  confirm: element<HTMLInputElement>("confirm"),
  connect: element<HTMLButtonElement>("connect"),
  disconnect: element<HTMLButtonElement>("disconnect"),
  install: element<HTMLButtonElement>("install"),
  stop: element<HTMLButtonElement>("stop"),
  useRelease: element<HTMLButtonElement>("use-release"),
  progress: element<HTMLProgressElement>("progress"),
};
// Firefox restores the previous choice when the page reloads.
let board = document.querySelector<HTMLInputElement>(
  'input[name="board"]:checked',
)!.value as Board;
let release: Release | null = null;
let selected: { image: Image; name: string; bundled: boolean } | undefined;
let uiBusy = false;
let installing = false;
const supported = window.isSecureContext && Boolean(navigator.usb);

/** The image type a board takes, including the dot. */
function extension(board: Board): string {
  return FILENAMES[board].slice(FILENAMES[board].lastIndexOf("."));
}

function log(message: string): void {
  const output = element("log");
  output.textContent =
    `${output.textContent}\n${new Date().toLocaleTimeString()}  ${message}`
      .trim()
      .slice(-20000);
  output.scrollTop = output.scrollHeight;
}
function status(message: string, kind = "info"): void {
  element("status").textContent = message;
  element("status").dataset.kind = kind;
}
function render(): void {
  const busy = uiBusy || installer.busy;
  controls.board.disabled = busy;
  // The connected board selection stays fixed until disconnected.
  controls.board.disabled ||= installer.connected;
  controls.file.disabled = busy;
  // Connecting clears it, so do not offer it earlier.
  controls.confirm.disabled = busy || !selected || !installer.connected;
  controls.useRelease.disabled = busy || !release || selected?.bundled === true;
  controls.useRelease.textContent = selected?.bundled
    ? "Bundled firmware selected"
    : "Use bundled firmware";
  controls.connect.disabled = busy || installer.connected || !supported;
  controls.disconnect.disabled = busy || !installer.connected;
  controls.install.disabled =
    busy || !selected || !installer.connected || !controls.confirm.checked;
  controls.stop.disabled = !installing;
  element("device").textContent = installer.deviceName;
  element("device-indicator").classList.toggle(
    "connected",
    installer.connected,
  );
  for (const [id, { bootGuide }] of Object.entries(BOARDS))
    element(bootGuide).hidden = id !== board;
  controls.connect.textContent = BOARDS[board].connectLabel;
  element("unsupported").hidden = supported;
  const { docs, name, flashVoltage } = BOARDS[board];
  const diagram = element<HTMLImageElement>("wiring-diagram");
  diagram.src = `./pinouts/${docs}.svg`;
  diagram.alt = `${name} pins and their DediBridge functions. The pin table has the same information as text.`;
  element<HTMLAnchorElement>("wiring-link").href = diagram.src;
  element("wiring-power").textContent = flashVoltage;
  const guide = element<HTMLAnchorElement>("board-docs");
  guide.href = `https://github.com/ArthurHeymans/dedibridge/blob/master/docs/boards/${docs}.md`;
  element<HTMLAnchorElement>("wiring-docs").href = guide.href;
  controls.file.accept = extension(board);
  element("file-format").textContent = `(${controls.file.accept})`;
  const download = element<HTMLAnchorElement>("download");
  download.hidden = !release;
  download.href = `./firmware/${FILENAMES[board]}`;
  download.download = FILENAMES[board];
}

async function action(operation: () => Promise<void>): Promise<void> {
  if (uiBusy) return;
  uiBusy = true;
  render();
  try {
    await operation();
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    const accessDenied =
      /access denied|permission denied|libusb_error_access/i.test(message);
    if (accessDenied)
      element<HTMLDetailsElement>("usb-permissions").open = true;
    status(
      accessDenied
        ? `${message} See USB access & udev rules below, then reconnect after applying the permissions.`
        : message,
      "error",
    );
    log(message);
  } finally {
    uiBusy = false;
    render();
  }
}

function clearImage(): void {
  selected = undefined;
  controls.confirm.checked = false;
  controls.progress.value = 0;
  element("image-info").hidden = true;
}

async function setImage(
  image: Image,
  name: string,
  source: string,
  bundled: boolean,
): Promise<void> {
  const hash = await sha256(image.bytes);
  selected = { image, name, bundled };
  controls.confirm.checked = false;
  element("image-info").hidden = false;
  element("image-name").textContent = name;
  element("image-size").textContent =
    `${image.bytes.length.toLocaleString()} bytes · ${source}`;
  element("image-hash").textContent = `SHA-256 ${hash}`;
  status(
    "Image checked. Connect the board, then confirm the board and erase warning.",
  );
  log(`Image validated: ${name} · ${source} · SHA-256 ${hash}`);
}

async function useRelease(): Promise<void> {
  clearImage();
  controls.file.value = "";
  if (!release) return;
  status("Downloading and checking the firmware image…");
  await setImage(
    await loadReleaseImage(release, board),
    FILENAMES[board],
    `build ${release.tag} · checksum matched`,
    true,
  );
}

for (const radio of document.querySelectorAll<HTMLInputElement>(
  'input[name="board"]',
)) {
  radio.addEventListener("change", () => {
    void action(async () => {
      if (installer.connected)
        throw new Error("Disconnect before changing boards.");
      board = radio.value as Board;
      clearImage();
      controls.file.value = "";
      render();
      if (release) await useRelease();
      else status("Choose a local image for this board.");
    });
  });
}
controls.useRelease.addEventListener("click", () => {
  void action(useRelease);
});
// Otherwise choosing the same file again, after a rebuild, does nothing.
controls.file.addEventListener("click", () => {
  controls.file.value = "";
});
controls.file.addEventListener("change", () => {
  const file = controls.file.files?.[0];
  clearImage();
  if (!file) {
    render();
    return;
  }
  void action(async () => {
    if (!file.name.toLowerCase().endsWith(extension(board)))
      throw new Error(`Choose a ${extension(board)} file for this board.`);
    if (file.size <= 0 || file.size > MAX_IMAGE_BYTES)
      throw new Error("File is empty or too large.");
    await setImage(
      validateImage(board, new Uint8Array(await file.arrayBuffer())),
      file.name,
      "local file · not release-authenticated",
      false,
    );
  });
});
controls.confirm.addEventListener("change", render);
controls.connect.addEventListener("click", () => {
  void action(async () => {
    status("Select the device in the browser USB chooser…");
    try {
      await installer.connect(BOARDS[board].request);
    } catch (error) {
      // NotFoundError alone also covers a board unplugged while opening it.
      if (!/no device selected/i.test(String(error))) throw error;
      status("No device chosen.");
      return;
    }
    controls.confirm.checked = false;
    status("Connected. Check the image and confirm before installing.");
    log(`Connected: ${installer.deviceName}`);
  });
});
controls.disconnect.addEventListener("click", () => {
  void action(async () => {
    await installer.disconnect();
    controls.confirm.checked = false;
    status("Disconnected.");
    log("Disconnected.");
  });
});
controls.install.addEventListener("click", () => {
  void action(async () => {
    if (!selected) throw new Error("Choose an image first.");
    installing = true;
    render();
    let lastPhase = "";
    let firstStage: number | undefined;
    try {
      const result = await installer.install(
        selected.image,
        controls.confirm.checked,
        (phase, done, total) => {
          const fraction = total > 0 ? Math.min(1, done / total) : 0;
          const stages: Record<string, number> = {
            erase: 0,
            write: 1,
            verify: 2,
          };
          // The WCH-Link erases while it writes, so that board starts there.
          const stage = stages[phase] ?? 0;
          firstStage ??= stage;
          controls.progress.value =
            ((stage - firstStage + fraction) / (3 - firstStage)) * 100;
          status(
            `${phase.charAt(0).toUpperCase() + phase.slice(1)} · ${Math.round(fraction * 100)}%`,
          );
          if (phase !== lastPhase) {
            log(`Starting ${phase}.`);
            lastPhase = phase;
          }
        },
      );
      controls.progress.value = 100;
      const message = result.rebooted
        ? "Firmware written and verified. Reboot requested; check that DediBridge enumerates."
        : "Firmware written and verified, but automatic reboot was not confirmed. Reset or power-cycle the board, with its boot settings restored.";
      status(message, "success");
      log(message);
    } finally {
      installing = false;
      controls.confirm.checked = false;
    }
  });
});
controls.stop.addEventListener("click", () => {
  installer.cancel();
  controls.stop.disabled = true;
  status(
    "Stopping. Firmware may be incomplete; reconnect the board before retrying.",
  );
  log("Stop requested.");
});
const usbEvents = navigator.usb as unknown as EventTarget | undefined;
usbEvents?.addEventListener("disconnect", (event) => {
  const { device } = event as Event & { device: unknown };
  if (!installer.unplugged(device)) return;
  controls.confirm.checked = false;
  status("The board was unplugged. Connect it again.");
  log("Device unplugged.");
  render();
});
window.addEventListener("pagehide", () => {
  if (installer.busy) installer.cancel();
  else void installer.disconnect();
});

// Firefox restores this on reload too, but it confirmed an earlier install.
controls.confirm.checked = false;
render();
void action(async () => {
  try {
    release = await loadRelease();
  } catch (error) {
    element("release").textContent =
      "Bundled release unavailable. Choose a trusted local image or use the manual download.";
    throw error;
  }
  if (!release) {
    element("release").textContent =
      "No release bundled with this build. Choose a local image or download one from GitHub Releases.";
    status("Choose a local firmware image to begin.");
    return;
  }
  element("release").textContent =
    `${release.tag} · source ${release.commit.slice(0, 12)}`;
  await useRelease();
});

import assert from "node:assert/strict";
import { test } from "node:test";
import { WchLink, installLink } from "../.test-build/src/backends/wchlink.js";

// Replies recorded from a nanoCH32H417 with WCH-LinkE v3.4, by command.
const RECORDED = {
  "0d01": "820d0402141200",
  "0cc6": "820c0101",
  "0d02": "820d05c64170052d",
  "0601": "82060102",
  "0604": "82060100",
  "0dff": "820d01ff",
  "0108": "82010101",
  "0205": "82020105",
  "0207": "82020107",
  "0202": "82020102",
  "0208": "82020108",
  "0308": "82030101",
  "020c": "8202010c",
  "0b01": "820b0101",
};
const LENGTH = 5001; // Two blocks, the second one short and unaligned.
const image = Uint8Array.from({ length: LENGTH }, (_, i) => i * 7);

/** Stores what is programmed and reads it back like the probe does. */
function probe({ replies = {}, corrupt = false } = {}) {
  const commands = [];
  const flash = [];
  let reply;
  let readOffset = 0;
  return {
    commands,
    packetSize: 64,
    async send(endpoint, bytes) {
      if (endpoint === 2) {
        if (commands.at(-1) === "0202") flash.push(...bytes);
        return;
      }
      const hex = Buffer.from(bytes).toString("hex");
      // Region commands carry an address, so their key ends at the length.
      const key = hex.slice(2, 4) + (bytes[2] === 8 ? "08" : hex.slice(6, 8));
      commands.push(key);
      reply = Buffer.from({ ...RECORDED, ...replies }[key], "hex");
    },
    async receive(endpoint) {
      if (endpoint === 1) return Uint8Array.from(reply);
      if (commands.at(-1) === "0202") return Uint8Array.of(0x41, 1, 1, 4);
      const end = Math.min(readOffset + 4096, Math.ceil(LENGTH / 4) * 4);
      const block = Buffer.from(flash.slice(readOffset, end)).swap32();
      if (corrupt && readOffset > 0) block[9] ^= 1;
      readOffset = end;
      return Uint8Array.from(block);
    },
  };
}
const install = (port) =>
  installLink(new WchLink(port), image, () => {}, new AbortController().signal);

test("the nanoCH32H417 is verified, then restarted and released", async () => {
  const port = probe();
  assert.deepEqual(await install(port), { rebooted: true });
  assert.deepEqual(port.commands.slice(-3), ["020c", "0b01", "0dff"]);
});

test("a readback mismatch fails without restarting the chip", async () => {
  const port = probe({ corrupt: true });
  await assert.rejects(install(port), /verification failed .* 0x1000/);
  assert.ok(!port.commands.includes("0b01"));
  assert.equal(port.commands.at(-1), "0dff");
});

test("another chip, probe or a protected chip is released unprogrammed", async () => {
  for (const [replies, message] of [
    [{ "0d01": "820d0402140100" }, /not a WCH-LinkE/],
    [{ "0d02": "820d05064170052d" }, /requires a CH32H417QEU6/],
    [{ "0d02": "820d05c64172050d" }, /requires a CH32H417QEU6/],
    [{ "0601": "82060101" }, /protected/],
    [{ "0604": "82060111" }, /protected/],
  ]) {
    const port = probe({ replies });
    await assert.rejects(install(port), message);
    assert.ok(!port.commands.includes("0205"));
    assert.equal(port.commands.at(-1), "0dff");
  }
});

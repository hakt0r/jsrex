// Disk throughput through the runtime (rt:io over the io_uring reactor).
//
//   jsrex run examples/disk_bench.js
//
// Writes then reads a large file through the runtime's own file ops and reports
// MiB/s. Page-cache-warm, so this measures the runtime path, not the device.
import { writeFile, readFile } from "rt:std";

const MiB = 64;
const path = "/tmp/jsrex-disk-bench.bin";
const bytes = MiB * 1024 * 1024;

// Build the payload (one 1 MiB block tiled to the full size).
const block = new Uint8Array(1024 * 1024);
for (let i = 0; i < block.length; i++) block[i] = i & 0xff;
const buf = new Uint8Array(bytes);
for (let off = 0; off < bytes; off += block.length) buf.set(block, off);

async function timed(label, fn) {
  const t0 = Date.now();
  const out = await fn();
  const dt = (Date.now() - t0) / 1000;
  console.log(`${label}: ${MiB} MiB in ${dt.toFixed(3)}s = ${(MiB / dt).toFixed(0)} MiB/s`);
  return out;
}

await timed("write", () => writeFile(path, buf));
const read = await timed("read", () => readFile(path));
console.log("read back bytes:", read.length ?? read.byteLength ?? "?");

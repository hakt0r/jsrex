// Worker side of the `rt:workers` demo — see `workers.js`.
//
// Runs on its own OS thread inside its own jsrex runtime, with the `parentPort`
// channels wired to the parent's `Worker`.
import { parentPort } from "rt:workers";

parentPort.postMessage({ from: "child", text: "hello from a worker thread" });

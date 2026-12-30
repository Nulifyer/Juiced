import { expect, test } from "bun:test";
import { memoryParts, overReserved, type Model } from "../src/domain";

const GiB = 1024 ** 3;
const memory = (values: object) => ({ total_bytes: 0, process_bytes: 0, gpu_bytes: 0, gpu_shared_bytes: 0, npu_bytes: 0, ...values });

test("memory parts name the largest first and leave out scraps", () => {
  expect(memoryParts(memory({ process_bytes: 4 * GiB, gpu_bytes: 4 * 1024 ** 2, gpu_shared_bytes: 52 * GiB }))).toBe("52.0 GiB shared with the GPU, 4.0 GiB engine process");
  expect(memoryParts(memory({ total_bytes: null, gpu_bytes: null, process_bytes: 2 * GiB }))).toBe("2.0 GiB engine process, GPU memory unknown");
});

test("only a clear overrun of the reservation is flagged", () => {
  const model = (used: number | null) => ({ resident_bytes: 10 * GiB, measured_memory: memory({ total_bytes: used }) }) as unknown as Model;
  expect(overReserved(model(10.5 * GiB))).toBe(false);
  expect(overReserved(model(12 * GiB))).toBe(true);
  expect(overReserved(model(null))).toBe(false);
});

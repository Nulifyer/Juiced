import { expect, test } from "bun:test";
import { mixVoices, parseVoiceRow, voiceMeaning } from "../src/voices";

test("a mix is written the way the engine reads it and shown in words", () => {
  expect(mixVoices("bf_emma", "am_adam", 7)).toBe("bf_emma.7+am_adam.3");
  expect(mixVoices("bf_emma", "", 7)).toBe("bf_emma");
  expect(mixVoices("bf_emma", "bf_emma", 7)).toBe("bf_emma");
  expect(voiceMeaning("bf_emma.7+am_adam.3")).toBe("bf_emma 70%, am_adam 30%");
  expect(voiceMeaning("A calm older narrator")).toBe("A calm older narrator");
});

test("a voice row keeps only well-formed values", () => {
  const row = parseVoiceRow({ data: [{ voices: ["af_heart", 3], default: "Kitchen", saved: { Kitchen: "af_heart", bad: 1 } }], aliases: { alloy: "af_alloy" } });
  expect(row).toEqual({ list: ["af_heart"], saved: [["Kitchen", "af_heart"]], fallback: "Kitchen", aliases: { af_alloy: ["alloy"] } });
  expect(parseVoiceRow(null)).toEqual({ list: [], saved: [], fallback: null, aliases: {} });
});

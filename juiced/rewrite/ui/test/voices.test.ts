import { expect, test } from "bun:test";
import { mixVoices, parseVoiceRow, splitMix, voiceMeaning, voiceNameProblem } from "../src/voices";

test("a mix is written the way the engine reads it and shown in words", () => {
  expect(mixVoices("bf_emma", "am_adam", 7)).toBe("bf_emma.7+am_adam.3");
  expect(mixVoices("bf_emma", "", 7)).toBe("bf_emma");
  expect(mixVoices("bf_emma", "bf_emma", 7)).toBe("bf_emma");
  expect(voiceMeaning("bf_emma.7+am_adam.3")).toBe("bf_emma 70%, am_adam 30%");
  expect(voiceMeaning("A calm older narrator")).toBe("A calm older narrator");
  expect(splitMix("bf_emma.7+am_adam.3")).toEqual({ first: "bf_emma", second: "am_adam", share: 7 });
  expect(splitMix("bf_emma")).toEqual({ first: "bf_emma", second: "", share: 5 });
  expect(splitMix("a.3+b.3+c.4")).toBeNull();
});

test("a voice name is checked by the service's rule before saving", () => {
  expect(voiceNameProblem("Zoë 2", ["af_heart"])).toBeNull();
  expect(voiceNameProblem("Mom's voice", [])).toContain("letters");
  expect(voiceNameProblem("Default", [])).toContain("reserved");
  expect(voiceNameProblem("AF_Heart", ["af_heart"])).toContain("already");
});

test("a voice row keeps only well-formed values", () => {
  const row = parseVoiceRow({ data: [{ voices: ["af_heart", 3], default: "Kitchen", saved: { Kitchen: "af_heart", bad: 1 } }], aliases: { alloy: "af_alloy" } });
  expect(row).toEqual({ list: ["af_heart"], saved: [["Kitchen", "af_heart"]], fallback: "Kitchen", error: null, aliases: { af_alloy: ["alloy"] } });
  expect(parseVoiceRow(null)).toEqual({ list: [], saved: [], fallback: null, error: null, aliases: {} });
});

test("an unreadable voice pack is reported", () => {
  expect(parseVoiceRow({ data: [{ voices: [], error: "voice_pack_missing" }] }).error).toContain("voice pack");
});

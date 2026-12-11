import { expect, test } from "bun:test";
import { cardStateText, overriddenText, parseCard, parseLaunch, shown } from "../src/launchCommandData";
import { parseModelDefaults } from "../src/modelDefaults";

const launch = {
  schema_version: 1, model: "qwen", source: "running", executable: "llama-server",
  arguments: [
    { flag: "--port", value: "(private port)", source: "engine", reason: "Juiced picks a free port.", overridden: [] },
    { flag: "-c", value: "8192", source: "operator", reason: "Saved in the launch settings.", overridden: [{ value: "32768", source: "header", reason: "The model was trained for 32768." }] },
    { flag: "--fit", value: "off", source: "hardware", reason: "Juiced already placed the layers.", overridden: [] },
    { flag: "--bogus", value: 3, source: "elsewhere", reason: "", overridden: [] },
  ],
  placement: { status: "applied", context: 4096, gpu_layers: 7, overrides: ["blk\\.19=CPU"], reason: "llama-fit-params placed 7 of 25 layers." },
  card: { repo: "o/r", status: "ok", commands: [{ tool: "llama-server", flags: [
    { flag: "-ngl", value: "99", state: "differs", juiced: { value: "7", source: "hardware" } },
    { flag: "--jinja", state: "same", juiced: { value: null, source: "engine" } },
    { flag: "--temp", value: "0.6", state: "not_passed", juiced: null },
  ] }] },
};

test("the launch command keeps rows with a known source and their overridden layers", () => {
  const view = parseLaunch(launch);
  expect(view.source).toBe("running");
  expect(view.arguments.map(shown)).toEqual(["--port (private port)", "-c 8192", "--fit off"]);
  expect(view.arguments[1]!.overridden.map(overriddenText)).toEqual(["Model file said 32768"]);
  expect(view.placement).toMatchObject({ status: "applied", gpu_layers: 7, overrides: ["blk\\.19=CPU"] });
  expect(parseLaunch({ arguments: [], placement: { status: "strange" } }).placement.status).toBe("not_applicable");
  expect(() => parseLaunch({})).toThrow();
});

test("card flags read as same, different or not passed beside what Juiced passes", () => {
  const card = parseLaunch(launch).card!;
  expect(card.commands[0]!.flags.map(cardStateText)).toEqual(["Juiced passes 7 (This machine)", "Juiced passes the same", "Juiced doesn't pass this"]);
  const discover = parseCard({ status: "ok", commands: [{ tool: "llama-cli", flags: [{ flag: "-ngl", value: "99" }] }, { tool: "llama-server", flags: [] }] })!;
  expect(discover.commands).toHaveLength(1);
  expect(cardStateText(discover.commands[0]!.flags[0]!)).toBeNull();
  expect(parseCard({ status: "unavailable", code: "huggingface_rate_limited", commands: [] })).toEqual({ status: "unavailable", code: "huggingface_rate_limited", commands: [] });
  expect(parseCard({ status: "odd" })).toBeNull();
});

test("a default chosen from the model's repository is kept", () => {
  const defaults = parseModelDefaults({ available: true, enabled: true, sampler: {}, entries: [{ flag: "--model-draft", value: "drafter.gguf", source: "repo", reason: "A drafter.", state: "applied" }] })!;
  expect(defaults.entries).toHaveLength(1);
});

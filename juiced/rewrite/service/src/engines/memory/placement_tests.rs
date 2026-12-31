//! `llama-fit-params` placements recorded from real runs: the upstream README's RTX 4090
//! transcript, and llama.cpp b13046 (Vulkan) on an RTX 5080 with a granite-moe Q2_K GGUF
//! (24 blocks), its free-memory margin raised with `-fitt` to force partial and no offload.

use super::*;

fn args(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

#[test]
fn a_partial_placement_keeps_its_layer_count_and_every_expert_override() {
    let placement = parse_fit_placement(include_str!(
        "fit_fixtures/b13046-rtx5080-granite-moe-partial.txt"
    ))
    .unwrap();
    assert_eq!(placement.context, 4096);
    assert_eq!(placement.gpu_layers, 7);
    assert_eq!(placement.tensor_split, None);
    assert_eq!(placement.overrides.len(), 6);
    assert_eq!(
        placement.overrides[0],
        r"blk\.19\.ffn_(up|down|gate_up|gate)_(ch|)exps=CPU"
    );
    assert!(!placement.fits(Some(24)));
}

#[test]
fn the_upstream_transcript_without_quotes_parses_the_same_way() {
    let placement = parse_fit_placement(include_str!(
        "fit_fixtures/readme-rtx4090-qwen3-30b-a3b.txt"
    ))
    .unwrap();
    assert_eq!((placement.context, placement.gpu_layers), (4096, 48));
    assert_eq!(placement.overrides.len(), 34);
    assert!(
        placement
            .overrides
            .iter()
            .all(|pattern| pattern.ends_with("=CPU"))
    );
}

#[test]
fn automatic_layers_mean_the_model_fits_and_zero_layers_do_not() {
    let fits = parse_fit_placement(include_str!(
        "fit_fixtures/b13046-rtx5080-granite-moe-fits.txt"
    ))
    .unwrap();
    assert_eq!(fits.gpu_layers, -1);
    assert!(fits.fits(Some(24)));
    let none = parse_fit_placement(include_str!(
        "fit_fixtures/b13046-rtx5080-granite-moe-none.txt"
    ))
    .unwrap();
    assert_eq!(none.gpu_layers, 0);
    assert!(!none.fits(Some(24)));
}

#[test]
fn a_failed_run_or_unexpected_output_gives_no_placement() {
    assert_eq!(parse_fit_placement(""), None);
    assert_eq!(parse_fit_placement("-c 4096"), None);
    assert_eq!(parse_fit_placement("-c 4096 -ngl 10 --mystery 1"), None);
    assert_eq!(
        parse_fit_placement("-c 4096 -ngl 10 -ot \"no-equals\""),
        None
    );
}

#[test]
fn split_gpus_print_a_tensor_split() {
    let placement = parse_fit_placement(
        "-c 32768 -ngl 30 -ts 18,12 -ot \"blk\\.30\\.ffn_(up|down|gate)_(ch|)exps=CPU\"",
    )
    .unwrap();
    assert_eq!(placement.tensor_split.as_deref(), Some("18,12"));
    assert!(!placement.fits(Some(40)));
}

#[test]
fn placement_arguments_leave_placement_to_the_tool() {
    let launch = args(
        "--model {model} -c 32768 -ngl 41 -ot per_layer_token_embd=CPU --n-cpu-moe 4 -cmoe -fa on --top-k 20",
    );
    assert_eq!(
        placement_arguments(&launch, "/m.gguf", 0, FIT_TARGET_MIB),
        args("-m /m.gguf -c 32768 -fa on")
    );
    assert_eq!(
        placement_arguments(&launch, "/m.gguf", 700 * 1024 * 1024 + 1, FIT_TARGET_MIB),
        args("-m /m.gguf -c 32768 -fa on --fit-target 1725"),
        "the drafter, adapter and projector widen the margin the tool leaves"
    );
    let table = args(
        "--model {model} -c 8192 --ple /store/table-Q8_0.gguf -ot per_layer_token_embd=CPU --lazy-mode on",
    );
    assert_eq!(
        placement_arguments(&table, "/m.gguf", 0, FIT_TARGET_MIB),
        args("-m /m.gguf -c 8192 --ple /store/table-Q8_0.gguf"),
        "the tool loads the table the launch loads"
    );
    assert_eq!(
        placement_arguments(
            &args("-c 8192 --ple {member:table.gguf}"),
            "/m.gguf",
            0,
            FIT_TARGET_MIB
        ),
        args("-m /m.gguf -c 8192"),
        "a table the probe cannot locate is left out instead of failing the probe"
    );
}

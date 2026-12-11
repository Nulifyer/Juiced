use super::*;
use crate::library::hub::{RepoInfo, parse_info};
use crate::library::test_gguf::Gguf;

const GIB: u64 = 1 << 30;

fn repo(body: &[u8]) -> RepoInfo {
    parse_info(body, 256).unwrap()
}

fn ista_27b() -> RepoInfo {
    repo(include_bytes!(
        "fixtures/ISTA-DASLab_Qwen3.8-27B-GSQ-RCO-GGUF.json"
    ))
}

fn ista_35b() -> RepoInfo {
    repo(include_bytes!(
        "fixtures/ISTA-DASLab_Qwen4-35B-A3B-GSQ-RCO-GGUF.json"
    ))
}

fn unsloth_35b() -> RepoInfo {
    repo(include_bytes!("fixtures/unsloth_Qwen4-35B-A3B-GGUF.json"))
}

fn unsloth_27b() -> RepoInfo {
    repo(include_bytes!("fixtures/unsloth_Qwen3.8-27B-GGUF.json"))
}

fn bartowski() -> RepoInfo {
    repo(include_bytes!("fixtures/bartowski_Qwen3.8-27B-GGUF.json"))
}

fn mradermacher() -> RepoInfo {
    repo(include_bytes!(
        "fixtures/mradermacher_Qwen3-235B-A22B-i1-GGUF.json"
    ))
}

fn file(path: &str, bytes: u64) -> FileMeta {
    FileMeta {
        path: path.to_owned(),
        bytes: Some(bytes),
        sha256: Some(format!("{:0>64}", bytes % 1_000_000)),
        blob: None,
    }
}

fn paths(files: &[FileMeta]) -> Vec<&str> {
    files.iter().map(|file| file.path.as_str()).collect()
}

fn labels(variants: &[Variant]) -> Vec<&str> {
    variants
        .iter()
        .map(|variant| variant.label.as_deref().unwrap_or(""))
        .collect()
}

fn find<'a>(variants: &'a [Variant], label: &str) -> &'a Variant {
    variants
        .iter()
        .find(|variant| variant.label.as_deref() == Some(label))
        .unwrap_or_else(|| panic!("no variant {label} in {:?}", labels(variants)))
}

fn projector() -> Gguf {
    Gguf::new(400)
        .text("general.type", "mmproj")
        .text("general.architecture", "clip")
}

fn imatrix() -> Gguf {
    Gguf::new(0).text("general.type", "imatrix")
}

/// Part 1 of an ISTA Qwen4-35B-A3B build: its split keys sit after the tokenizer.
fn qwen4_first_part() -> Gguf {
    Gguf::model("qwen4exp", Some("Qwen4-35B-A3B"), 911)
        .u32("qwen4exp.nextn_predict_layers", 1)
        .u32("qwen4exp.ple.embedding_length", 256)
        .tokens(64)
        .split(0, 2, 912)
}

fn table() -> Gguf {
    Gguf::part(1, 2, 912, 1)
}

fn picked(variants: &[Variant], host: Host, parameters: Option<u64>) -> (&str, bool) {
    let pick = default_variant(variants, host, parameters).expect("a default variant");
    (
        variants[pick.index].label.as_deref().unwrap_or(""),
        pick.fits,
    )
}

#[test]
fn role_reads_stop_at_the_tokenizer_and_full_reads_reach_the_split_keys() {
    let header = qwen4_first_part();
    let role = header.evidence(false);
    assert_eq!(role.architecture.as_deref(), Some("qwen4exp"));
    assert_eq!(role.basename.as_deref(), Some("Qwen4-35B-A3B"));
    assert_eq!(role.context_length, Some(262_144));
    assert_eq!(role.nextn_predict_layers, Some(1));
    assert!(role.per_layer_table);
    assert_eq!((role.split_no, role.split_tensors), (None, None));
    assert!(!role.complete);

    let full = header.evidence(true);
    assert_eq!(full.split_no, Some(0));
    assert_eq!(full.split_count, Some(2));
    assert_eq!(full.split_tensors, Some(912));
    assert_eq!(full.tensor_count, 911);
    assert!(full.complete);

    let table = table().evidence(false);
    assert_eq!(table.architecture, None);
    assert_eq!(
        (table.split_no, table.split_count, table.split_tensors),
        (Some(1), Some(2), Some(912))
    );
    assert_eq!(table.tensor_count, 1);
    assert!(table.complete);

    let truncated = qwen4_first_part().header();
    let error =
        crate::profiles::read_gguf_evidence(&mut std::io::Cursor::new(&truncated[..40]), 40, false);
    assert!(error.is_err());
}

#[test]
fn names_alone_classify_companions_drafters_and_byte_splits() {
    for (path, role) in [
        ("Model-Q4_K_M.gguf", Role::Model),
        ("ggml-base.en-q5_0.bin", Role::Model),
        ("Model-Q4_K_M-00002-of-00003.gguf", Role::SplitPart),
        ("imatrix-qwen3.8-27b.gguf", Role::Imatrix),
        ("Qwen3.8-27B-imatrix.gguf", Role::Imatrix),
        ("mmproj-F16.gguf", Role::Projector),
        ("MTP/mtp-Qwen3.8-27B-Q4_0.gguf", Role::MtpSidecar),
        ("mtp-Model.gguf", Role::MtpSidecar),
        ("Model-mtp-UD-Q4_K_XL.gguf", Role::MtpSidecar),
        ("MTP/dflash-Qwen4-35B-A3B-Q8_0.gguf", Role::Drafter),
        ("eagle3-Model.gguf", Role::Drafter),
        ("dflash.gguf", Role::Drafter),
        ("Model.i1-Q4_K_M.gguf.part2of3", Role::ByteSplit),
        ("mtp-patch/mtp-patch-20261207.bin", Role::Other),
        (
            "tensor-allocation/Model-IQ3_S.rco-allocation.txt",
            Role::Other,
        ),
        ("Model-IQ3_S-mtp.gguf", Role::Model),
    ] {
        assert_eq!(name_role(path), role, "{path}");
    }
    assert_eq!(
        byte_split("dir/Model.i1-Q4_K_M.gguf.part2of3"),
        Some(("Model.i1-Q4_K_M", 2, 3))
    );
    for path in [
        "Model.gguf.part0of3",
        "Model.gguf.part4of3",
        "Model.gguf.part1of1",
        "Model.gguf.partAof3",
        "Model.gguf.part1of",
    ] {
        assert_eq!(byte_split(path), None, "{path}");
    }
    assert_eq!(Role::MtpSidecar.name(), "drafter");
    assert_eq!(Role::TablePart.name(), "table");
}

#[test]
fn a_header_outranks_the_file_name() {
    let llama = Gguf::model("llama", Some("Model"), 10).evidence(false);
    assert_eq!(
        role("model.gguf", Some(&imatrix().evidence(false))),
        Role::Imatrix
    );
    assert_eq!(
        role("vision.gguf", Some(&projector().evidence(false))),
        Role::Projector
    );
    let clip = Gguf::new(5)
        .text("general.architecture", "clip")
        .evidence(false);
    assert_eq!(role("vision.gguf", Some(&clip)), Role::Projector);
    let adapter = Gguf::new(5)
        .text("general.type", "adapter")
        .text("general.architecture", "llama")
        .evidence(false);
    assert_eq!(role("Model-Q4_K_M.gguf", Some(&adapter)), Role::Adapter);
    let dflash = Gguf::new(5)
        .text("general.architecture", "dflash")
        .evidence(false);
    assert_eq!(role("draft.gguf", Some(&dflash)), Role::Drafter);
    assert_eq!(role("mmproj-looking.gguf", Some(&llama)), Role::Model);
    assert_eq!(role("mtp-Model.gguf", Some(&llama)), Role::MtpSidecar);
    assert_eq!(
        role("ngram/table-BF16.gguf", Some(&table().evidence(false))),
        Role::TablePart
    );
    assert_eq!(
        role("Model-00002-of-00002.gguf", Some(&table().evidence(false))),
        Role::SplitPart
    );
    assert_eq!(role("model.gguf.part1of2", Some(&llama)), Role::ByteSplit);
}

#[test]
fn ista_dense_repository_lists_plain_and_mtp_builds_per_quant() {
    let info = ista_27b();
    assert_eq!(info.parameters, Some(26_895_998_464));
    let none = Headers::new();
    assert_eq!(
        paths(&wanted_headers(&info.files, &none)),
        [
            "Qwen3.8-27B-GSQ-RCO-IQ2_S-mtp.gguf",
            "Qwen3.8-27B-GSQ-RCO-IQ2_S.gguf",
            "mmproj-Qwen3.8-27B-BF16.gguf",
            "imatrix-qwen3.8-27b.gguf"
        ]
    );
    let headers = Headers::from([
        (
            "imatrix-qwen3.8-27b.gguf".to_owned(),
            imatrix().evidence(false),
        ),
        (
            "mmproj-Qwen3.8-27B-BF16.gguf".to_owned(),
            projector().evidence(false),
        ),
    ]);
    assert_eq!(
        paths(&wanted_headers(&info.files, &headers)),
        [
            "Qwen3.8-27B-GSQ-RCO-IQ2_S-mtp.gguf",
            "Qwen3.8-27B-GSQ-RCO-IQ2_S.gguf"
        ],
        "one build of each name series"
    );
    let roles = roles(&info.files, &headers, false);
    let role_of = |path: &str| {
        roles[info
            .files
            .iter()
            .position(|file| file.path == path)
            .unwrap()]
    };
    assert_eq!(role_of("imatrix-qwen3.8-27b.gguf"), Role::Imatrix);
    assert_eq!(role_of("mmproj-Qwen3.8-27B-BF16.gguf"), Role::Projector);

    let variants = variants(&info.files, &headers, false);
    assert_eq!(
        labels(&variants),
        [
            "IQ2_S-mtp",
            "IQ2_S",
            "IQ2_XS-mtp",
            "IQ2_XS",
            "IQ3_S-mtp",
            "IQ3_S",
            "IQ3_XXS-mtp",
            "IQ3_XXS"
        ]
    );
    for variant in &variants {
        assert!(variant.complete && variant.table.is_none() && variant.unsupported.is_none());
        let label = variant.label.as_deref().unwrap();
        assert_eq!(
            variant.mtp,
            label.ends_with("-mtp").then_some(true),
            "{label}"
        );
        assert_eq!(paths(&variant.projectors), ["mmproj-Qwen3.8-27B-BF16.gguf"]);
    }

    let parameters = info.parameters;
    let host = |gpu: u64| Host {
        gpu_bytes: Some(gpu),
        ram_bytes: Some(64 * GIB),
    };
    assert_eq!(
        picked(&variants, host(16 * GIB), parameters),
        ("IQ3_S", true),
        "the plain build until engines report MTP support"
    );
    assert_eq!(
        picked(&variants, host(13_700_000_000), parameters),
        ("IQ3_S", true)
    );
    assert_eq!(
        picked(&variants, host(12 * GIB), parameters),
        ("IQ3_XXS", true)
    );
    assert_eq!(
        picked(&variants, host(4 * GIB), parameters),
        ("IQ2_XS", false)
    );
    assert_eq!(
        picked(&variants, Host::default(), parameters),
        ("IQ2_XS", false)
    );
    let ram_only = Host {
        gpu_bytes: None,
        ram_bytes: Some(12 * GIB),
    };
    assert_eq!(picked(&variants, ram_only, parameters), ("IQ3_XXS", true));
}

#[test]
fn ista_moe_builds_take_their_missing_part_from_an_ngram_table() {
    let info = ista_35b();
    let none = Headers::new();
    let roles_without = roles(&info.files, &none, false);
    for (file, role) in info.files.iter().zip(&roles_without) {
        if file.path.starts_with("ngram/") {
            assert_eq!(*role, Role::Pending, "{}", file.path);
        }
    }
    let unread = variants(&info.files, &none, false);
    assert_eq!(labels(&unread), ["IQ2_S", "IQ3_S", "IQ3_XXS", "Q2_K_XL"]);
    assert!(
        unread
            .iter()
            .all(|variant| !variant.complete && variant.table.is_none())
    );
    assert_eq!(
        paths(&wanted_headers(&info.files, &none)),
        [
            "mmproj-Qwen4-35B-A3B-BF16.gguf",
            "ngram/Qwen4-35B-A3B-ngram-BF16.gguf",
            "ngram/Qwen4-35B-A3B-ngram-Q8_0.gguf"
        ]
    );
    assert!(
        info.files
            .iter()
            .all(|file| !file.path.ends_with(".txt") && file.path != "README.md")
    );

    let mut headers = Headers::from([
        (
            "mmproj-Qwen4-35B-A3B-BF16.gguf".to_owned(),
            projector().evidence(false),
        ),
        (
            "ngram/Qwen4-35B-A3B-ngram-BF16.gguf".to_owned(),
            table().evidence(false),
        ),
        (
            "ngram/Qwen4-35B-A3B-ngram-Q8_0.gguf".to_owned(),
            table().evidence(false),
        ),
    ]);
    let variants_read = variants(&info.files, &headers, false);
    assert_eq!(
        labels(&variants_read),
        ["IQ2_S", "IQ3_S", "IQ3_XXS", "Q2_K_XL"]
    );
    for variant in &variants_read {
        assert!(variant.complete, "{:?}", variant.label);
        let slot = variant.table.as_ref().unwrap();
        assert_eq!((slot.part, slot.parts), (2, 2));
        assert_eq!(
            paths(&slot.candidates),
            [
                "ngram/Qwen4-35B-A3B-ngram-BF16.gguf",
                "ngram/Qwen4-35B-A3B-ngram-Q8_0.gguf"
            ]
        );
        assert_eq!(variant.files[1].path, "ngram/Qwen4-35B-A3B-ngram-BF16.gguf");
        let prefix = variant.primary.trim_end_matches("-00001-of-00002.gguf");
        assert_eq!(
            variant.names,
            [
                variant.primary.clone(),
                format!("{prefix}-00002-of-00002.gguf")
            ]
        );
        assert_eq!(variant.model_bytes(), variant.files[0].bytes);
        assert_eq!(
            paths(&variant.projectors),
            ["mmproj-Qwen4-35B-A3B-BF16.gguf"]
        );
    }
    let iq3 = find(&variants_read, "IQ3_S");
    let q8 = with_table(iq3, "ngram/Qwen4-35B-A3B-ngram-Q8_0.gguf").unwrap();
    assert_eq!(q8.files[1].path, "ngram/Qwen4-35B-A3B-ngram-Q8_0.gguf");
    assert_eq!(q8.names, iq3.names);
    assert!(with_table(iq3, "mmproj-Qwen4-35B-A3B-BF16.gguf").is_none());

    headers.insert(
        "Qwen4-35B-A3B-GSQ-RCO-IQ3_S-00001-of-00002.gguf".to_owned(),
        qwen4_first_part().evidence(true),
    );
    let full = variants(&info.files, &headers, false);
    let iq3 = find(&full, "IQ3_S");
    assert!(iq3.complete && iq3.table.is_some());
    assert_eq!(iq3.mtp, Some(true));

    headers.insert(
        "Qwen4-35B-A3B-GSQ-RCO-IQ3_S-00001-of-00002.gguf".to_owned(),
        Gguf::model("qwen4exp", None, 899)
            .tokens(1)
            .split(0, 2, 900)
            .evidence(true),
    );
    let mismatched = variants(&info.files, &headers, false);
    let iq3 = find(&mismatched, "IQ3_S");
    assert!(!iq3.complete && iq3.table.is_none());
    assert!(find(&mismatched, "IQ2_S").complete);

    let parameters = info.parameters;
    let host = Host {
        gpu_bytes: Some(24 * GIB),
        ram_bytes: Some(32 * GIB),
    };
    assert_eq!(picked(&variants_read, host, parameters), ("IQ3_S", true));
    let small_ram = Host {
        gpu_bytes: Some(24 * GIB),
        ram_bytes: Some(4 * GIB),
    };
    assert_eq!(
        picked(&variants_read, small_ram, parameters),
        ("IQ3_S", true),
        "the table is read from disk, so system memory doesn't limit it"
    );
}

#[test]
fn a_table_that_disagrees_with_its_siblings_fills_nothing() {
    let files = vec![
        file("Model-Q4_K_M-00001-of-00002.gguf", 100),
        file("tables/table-BF16.gguf", 50),
        file("tables/table-Q8_0.gguf", 25),
    ];
    let headers = Headers::from([
        (
            "tables/table-BF16.gguf".to_owned(),
            Gguf::part(1, 2, 912, 1).evidence(false),
        ),
        (
            "tables/table-Q8_0.gguf".to_owned(),
            Gguf::part(1, 2, 912, 2).evidence(false),
        ),
    ]);
    let variants = variants(&files, &headers, false);
    assert_eq!(variants.len(), 1);
    assert!(!variants[0].complete && variants[0].table.is_none());

    let wrong_slot = Headers::from([(
        "tables/table-BF16.gguf".to_owned(),
        Gguf::part(1, 3, 912, 1).evidence(false),
    )]);
    let variants = super::variants(&files[..2], &wrong_slot, false);
    assert!(variants.iter().all(|variant| variant.table.is_none()));

    let two_missing = vec![
        file("Model-Q4_K_M-00001-of-00003.gguf", 100),
        file("tables/table-BF16.gguf", 50),
    ];
    let headers = Headers::from([(
        "tables/table-BF16.gguf".to_owned(),
        Gguf::part(1, 3, 912, 1).evidence(false),
    )]);
    let variants = super::variants(&two_missing, &headers, false);
    assert!(!variants[0].complete && variants[0].table.is_none());
}

#[test]
fn unsloth_moe_repository_keeps_folders_and_never_offers_drafters() {
    let info = unsloth_35b();
    let none = Headers::new();
    let variants = variants(&info.files, &none, false);
    assert_eq!(
        labels(&variants),
        ["BF16", "Q8_0", "UD-IQ2_M", "UD-Q4_K_XL", "UD-Q8_K_XL"]
    );
    assert!(variants.iter().all(|variant| variant.complete));
    assert!(
        variants
            .iter()
            .all(|variant| !variant.primary.starts_with("MTP/"))
    );
    let roles = roles(&info.files, &none, false);
    for (file, role) in info.files.iter().zip(&roles) {
        if let Some(name) = file.path.strip_prefix("MTP/") {
            let expected = if name.starts_with("dflash-") {
                Role::Drafter
            } else {
                Role::MtpSidecar
            };
            assert_eq!(*role, expected, "{}", file.path);
        }
    }
    assert_eq!(
        paths(&find(&variants, "UD-Q4_K_XL").projectors),
        ["mmproj-BF16.gguf", "mmproj-F16.gguf", "mmproj-F32.gguf"]
    );
    let parameters = info.parameters;
    let host = |gpu: u64| Host {
        gpu_bytes: Some(gpu),
        ram_bytes: Some(128 * GIB),
    };
    assert_eq!(
        picked(&variants, host(32 * GIB), parameters),
        ("UD-IQ2_M", true)
    );
    assert_eq!(
        picked(&variants, host(48 * GIB), parameters),
        ("UD-Q4_K_XL", true)
    );
    assert_eq!(
        picked(&variants, host(256 * GIB), parameters),
        ("UD-Q4_K_XL", true)
    );
}

#[test]
fn unsloth_qwen4_parts_that_hold_only_the_ngram_table_are_read_from_disk() {
    let info = unsloth_35b();
    let none = Headers::new();
    let wanted = wanted_headers(&info.files, &none);
    let later: Vec<&str> = paths(&wanted)
        .into_iter()
        .filter(|path| !path.contains("-00001-of-"))
        .filter(|path| quant::split_part(path).is_some())
        .collect();
    assert_eq!(
        later,
        [
            "BF16/Qwen4-35B-A3B-BF16-00003-of-00003.gguf",
            "Q8_0/Qwen4-35B-A3B-Q8_0-00002-of-00002.gguf",
            "UD-IQ2_M/Qwen4-35B-A3B-UD-IQ2_M-00002-of-00002.gguf",
            "UD-Q4_K_XL/Qwen4-35B-A3B-UD-Q4_K_XL-00002-of-00002.gguf",
            "UD-Q8_K_XL/Qwen4-35B-A3B-UD-Q8_K_XL-00002-of-00002.gguf",
            "BF16/Qwen4-35B-A3B-BF16-00002-of-00003.gguf",
        ],
        "last parts first"
    );
    let ngram = Gguf::ngram_table(1, 2, 912).evidence(false);
    assert!(ngram.table && ngram.tensors_named);
    let mut headers: Headers = later
        .iter()
        .filter(|path| path.ends_with("-00002-of-00002.gguf"))
        .map(|path| (path.to_string(), ngram.clone()))
        .collect();
    headers.insert(
        "BF16/Qwen4-35B-A3B-BF16-00003-of-00003.gguf".into(),
        Gguf::ngram_table(2, 3, 913).evidence(false),
    );
    headers.insert(
        "BF16/Qwen4-35B-A3B-BF16-00002-of-00003.gguf".into(),
        Gguf::part(1, 3, 913, 2)
            .tensor_names(&["blk.20.ffn_up_exps.weight", "output.weight"])
            .evidence(false),
    );
    let variants = variants(&info.files, &headers, true);
    let iq2 = find(&variants, "UD-IQ2_M");
    assert!(iq2.complete);
    assert_eq!(iq2.model_bytes(), Some(15_092_736_096));
    assert_eq!(iq2.bytes(), Some(15_092_736_096 + 11_520_258_240));
    let slot = iq2.table.as_ref().unwrap();
    assert_eq!((slot.part, slot.parts), (2, 2));
    assert_eq!(
        paths(&slot.candidates),
        ["UD-IQ2_M/Qwen4-35B-A3B-UD-IQ2_M-00002-of-00002.gguf"]
    );
    assert!(
        iq2.names.is_empty(),
        "the published names already form the series"
    );
    let bf16 = find(&variants, "BF16");
    assert_eq!(bf16.model_bytes(), Some(36_113_704_416 + 35_736_365_888));
    assert_eq!(bf16.table.as_ref().unwrap().part, 3);
    for unread in super::variants(&info.files, &none, true) {
        assert!(unread.table.is_none(), "{:?}", unread.label);
    }
    assert!(
        variants
            .iter()
            .all(|variant| !variant.primary.starts_with("MTP/")
                && !variant.primary.starts_with("engram/")
                && variant.primary != "imatrix_unsloth.gguf_file")
    );
    let host = |gpu: u64| Host {
        gpu_bytes: Some(gpu),
        ram_bytes: Some(128 * GIB),
    };
    assert_eq!(
        picked(&variants, host(32 * GIB), info.parameters),
        ("UD-Q4_K_XL", true),
        "a 32 GiB GPU holds the 24.7 GB Q4 once its table is left out"
    );
}

#[test]
fn projectors_pair_deepest_first_then_sixteen_bit() {
    let info = unsloth_27b();
    let mut files = info.files.clone();
    files.push(file("BF16/mmproj-F32.gguf", 2_000));
    files.push(file("BF16/mmproj-Q8_0.gguf", 500));
    files.push(file("other/mmproj-F16.gguf", 1_000));
    let none = Headers::new();
    let variants = variants(&files, &none, false);
    assert_eq!(
        paths(&find(&variants, "BF16").projectors),
        [
            "BF16/mmproj-F32.gguf",
            "BF16/mmproj-Q8_0.gguf",
            "mmproj-BF16.gguf",
            "mmproj-F16.gguf"
        ]
    );
    assert_eq!(
        paths(&find(&variants, "Q4_0").projectors),
        ["mmproj-BF16.gguf", "mmproj-F16.gguf"]
    );
    assert!(
        variants
            .iter()
            .all(|variant| !variant.primary.contains("mtp"))
    );
    assert!(
        variants
            .iter()
            .all(|variant| variant.primary != "imatrix_unsloth.gguf")
    );

    let headers = Headers::from([
        (
            "Qwen3.8-27B-Q4_0.gguf".to_owned(),
            Gguf::model("qwen3", Some("Qwen3.8-27B"), 10).evidence(false),
        ),
        (
            "mmproj-F16.gguf".to_owned(),
            projector()
                .text("general.basename", "Other-Model")
                .evidence(false),
        ),
    ]);
    let variants = super::variants(&files, &headers, false);
    assert_eq!(
        paths(&find(&variants, "Q4_0").projectors),
        ["mmproj-BF16.gguf"]
    );
}

#[test]
fn bartowski_repository_defaults_up_to_eight_bits() {
    let info = bartowski();
    let headers = Headers::from([
        (
            "Qwen3.8-27B-imatrix.gguf".to_owned(),
            imatrix().evidence(false),
        ),
        (
            "mmproj-Qwen3.8-27B-bf16.gguf".to_owned(),
            projector().evidence(false),
        ),
        (
            "mmproj-Qwen3.8-27B-f16.gguf".to_owned(),
            projector().evidence(false),
        ),
    ]);
    let variants = variants(&info.files, &headers, false);
    assert_eq!(variants.len(), 28);
    assert!(
        variants
            .iter()
            .all(|variant| !variant.primary.contains("imatrix"))
    );
    let bf16 = find(&variants, "BF16");
    assert_eq!(bf16.parts, 2);
    assert!(bf16.complete);
    let parameters = info.parameters;
    let host = |gpu: u64| Host {
        gpu_bytes: Some(gpu),
        ram_bytes: Some(128 * GIB),
    };
    assert_eq!(
        picked(&variants, host(96 * GIB), parameters),
        ("Q8_0", true)
    );
    assert_eq!(
        picked(&variants, host(24 * GIB), parameters),
        ("Q5_K_L", true)
    );
    assert_eq!(
        picked(&variants, host(16 * GIB), parameters),
        ("IQ3_M", true)
    );
    assert_eq!(picked(&variants, host(96 * GIB), None), ("Q8_0", true));
}

#[test]
fn byte_splits_are_listed_but_never_runnable() {
    let info = mradermacher();
    assert!(info.files.iter().all(|file| file.path != "imatrix.dat"));
    let none = Headers::new();
    assert!(wanted_headers(&info.files, &none).is_empty());
    let variants = variants(&info.files, &none, false);
    assert_eq!(labels(&variants), ["IQ2_M", "Q4_K_M", "Q6_K"]);
    for variant in &variants {
        assert_eq!(variant.unsupported, Some("needs_joining"));
        assert!(!variant.complete);
    }
    assert_eq!(find(&variants, "Q4_K_M").parts, 3);
    assert_eq!(find(&variants, "Q4_K_M").files.len(), 3);
    assert_eq!(
        default_variant(
            &variants,
            Host {
                gpu_bytes: Some(512 * GIB),
                ram_bytes: Some(512 * GIB)
            },
            info.parameters
        ),
        None
    );
}

#[test]
fn shared_labels_fall_back_to_the_file_name_then_its_folder() {
    let files = vec![
        file("a/Model-Q4_K_M.gguf", 10),
        file("b/Model-Q4_K_M.gguf", 11),
        file("Model-Q4_K_M.gguf", 12),
        file("Other-Q4_K_M.gguf", 13),
        file("Model-Q8_0.gguf", 14),
    ];
    let variants = variants(&files, &Headers::new(), false);
    assert_eq!(
        labels(&variants),
        [
            "Model-Q4_K_M",
            "Q8_0",
            "Other-Q4_K_M",
            "a/Model-Q4_K_M",
            "b/Model-Q4_K_M"
        ]
    );
}

#[test]
fn a_lone_model_beside_an_incomplete_series_waits_for_its_header() {
    let files = vec![
        file("Model-Q4_K_M-00001-of-00002.gguf", 100),
        file("Model-IQ4_NL.gguf", 90),
    ];
    let none = Headers::new();
    assert_eq!(
        roles(&files, &none, false),
        [Role::SplitPart, Role::Pending]
    );
    assert_eq!(paths(&wanted_headers(&files, &none)), ["Model-IQ4_NL.gguf"]);
    let headers = Headers::from([(
        "Model-IQ4_NL.gguf".to_owned(),
        Gguf::model("llama", None, 10).evidence(false),
    )]);
    assert_eq!(
        roles(&files, &headers, false),
        [Role::SplitPart, Role::Model]
    );
    let complete = vec![file("Model-IQ4_NL.gguf", 90)];
    assert_eq!(roles(&complete, &none, false), [Role::Model]);
    assert_eq!(
        paths(&wanted_headers(&complete, &none)),
        ["Model-IQ4_NL.gguf"]
    );
}

#[test]
fn a_header_pass_that_could_not_read_a_file_takes_it_by_its_name() {
    let mut files = vec![file("Model-Q4_K_M-00001-of-00002.gguf", 100)];
    files.extend((0..100).map(|index| file(&format!("Model-{index:03}-IQ4_NL.gguf"), 90)));
    let none = Headers::new();
    assert_eq!(wanted_headers(&files, &none).len(), 100);
    assert!(
        roles(&files, &none, false)[1..]
            .iter()
            .all(|role| *role == Role::Pending)
    );
    assert!(
        roles(&files, &none, true)[1..]
            .iter()
            .all(|role| *role == Role::Model)
    );
    let read: Headers = files[1..=MAXIMUM_HEADER_READS]
        .iter()
        .map(|file| {
            (
                file.path.clone(),
                Gguf::model("llama", None, 10).evidence(false),
            )
        })
        .collect();
    let settled = variants(&files, &read, true);
    assert_eq!(settled.len(), 101);
    assert_eq!(
        settled.iter().filter(|variant| variant.complete).count(),
        100
    );
    assert_eq!(
        variants(&files, &read, false).len(),
        1 + MAXIMUM_HEADER_READS
    );

    let info = ista_35b();
    let unread = variants(&info.files, &none, true);
    assert!(
        [
            "ngram/Qwen4-35B-A3B-ngram-BF16.gguf",
            "ngram/Qwen4-35B-A3B-ngram-Q8_0.gguf"
        ]
        .iter()
        .all(|path| unread.iter().any(|variant| variant.primary == *path)),
        "{:?}",
        labels(&unread)
    );
}

#[test]
fn last_parts_are_read_before_drafters_and_importance_matrices() {
    let files = vec![
        file("imatrix-Model.gguf", 5),
        file("dflash-Model-Q8_0.gguf", 6),
        file("Model-Q4_K_M-00001-of-00003.gguf", 100),
        file("Model-Q4_K_M-00002-of-00003.gguf", 101),
        file("Model-Q4_K_M-00003-of-00003.gguf", 7),
        file("mmproj-Model-F16.gguf", 8),
    ];
    assert_eq!(
        paths(&wanted_headers(&files, &Headers::new())),
        [
            "mmproj-Model-F16.gguf",
            "Model-Q4_K_M-00003-of-00003.gguf",
            "Model-Q4_K_M-00002-of-00003.gguf",
            "imatrix-Model.gguf",
            "dflash-Model-Q8_0.gguf",
        ]
    );
    assert!(!settles_variants("imatrix-Model.gguf"));
    assert!(!settles_variants("dflash-Model-Q8_0.gguf"));
    assert!(settles_variants("Model-Q4_K_M-00003-of-00003.gguf"));
}

#[test]
fn a_parameter_count_far_below_every_build_is_ignored_for_the_default() {
    let files = vec![
        file("Model-IQ2_XS.gguf", 9 * GIB),
        file("Model-Q4_K_M.gguf", 18 * GIB),
        file("Model-BF16.gguf", 60 * GIB),
    ];
    let variants = variants(&files, &Headers::new(), true);
    let host = Host {
        gpu_bytes: Some(24 * GIB),
        ram_bytes: None,
    };
    assert_eq!(
        picked(&variants, host, Some(26_817_024)),
        ("Q4_K_M", true),
        "an adapter's 27M parameters would put every build above 8.5 bits"
    );
    assert_eq!(
        picked(&variants, host, Some(30_000_000_000)),
        ("Q4_K_M", true)
    );
    let named: Vec<FileMeta> = files
        .iter()
        .map(|meta| FileMeta {
            path: meta.path.replace("Model", "Model-35B-A3B"),
            ..meta.clone()
        })
        .collect();
    let named = variants_of(&named);
    assert_eq!(
        picked(&named, host, Some(2_000_000_000)),
        ("Q4_K_M", true),
        "the 35B the names state outweighs a 2B hub count"
    );
}

fn variants_of(files: &[FileMeta]) -> Vec<Variant> {
    variants(files, &Headers::new(), true)
}

#[test]
fn a_build_holding_its_table_inside_is_sized_without_it() {
    let table = file("Model-Q8_0-00002-of-00002.gguf", 20 * GIB);
    let headers = Headers::from([(
        table.path.clone(),
        GgufEvidence {
            table: true,
            ..GgufEvidence::default()
        },
    )]);
    let files = vec![
        file("Model-Q8_0-00001-of-00002.gguf", 40 * GIB),
        table,
        file("Model-IQ1_M.gguf", 22 * GIB),
    ];
    let variants = variants(&files, &headers, true);
    let inside = find(&variants, "IQ1_M");
    let resident = resident_bytes(inside, &variants).unwrap();
    assert_eq!(
        resident,
        22 * GIB - (20.0 * GIB as f64 * 4.5 / 8.5).round() as u64
    );
    assert_eq!(
        resident_bytes(find(&variants, "Q8_0"), &variants),
        Some(40 * GIB)
    );
    let host = Host {
        gpu_bytes: Some(16 * GIB),
        ram_bytes: None,
    };
    assert_eq!(
        picked(&variants, host, None),
        ("IQ1_M", true),
        "counting the table inside would leave nothing that fits"
    );
}

fn drafter_paths(variant: &Variant) -> Vec<(&str, DraftKind)> {
    variant
        .drafters
        .iter()
        .map(|drafter| (drafter.file.path.as_str(), drafter.kind))
        .collect()
}

fn default_drafter(variant: &Variant) -> Option<&str> {
    variant
        .default_drafter
        .map(|index| variant.drafters[index].file.path.as_str())
}

#[test]
fn drafters_beside_the_model_rank_by_exact_quant_then_nearest_bits_and_two_kinds_leave_the_choice()
{
    let files = [
        file("Qwen3.8-27B-Q4_K_M.gguf", 16 * GIB),
        file("Qwen3.8-27B-Q8_0.gguf", 28 * GIB),
        file("Qwen3.8-27B-BF16-00001-of-00002.gguf", 27 * GIB),
        file("Qwen3.8-27B-BF16-00002-of-00002.gguf", 27 * GIB),
        file("mtp-Qwen3.8-27B-Q8_0.gguf", 900 << 20),
        file("mtp-Qwen3.8-27B-Q4_K_M.gguf", 500 << 20),
        file("dflash-Qwen3.8-27B-Q8_0.gguf", 1 << 30),
        file("mmproj-Qwen3.8-27B-F16.gguf", 900 << 20),
    ];
    let none = Headers::new();
    let variants = variants(&files, &none, false);
    assert_eq!(labels(&variants), ["BF16", "Q4_K_M", "Q8_0"]);
    assert_eq!(
        drafter_paths(find(&variants, "Q4_K_M")),
        [
            ("mtp-Qwen3.8-27B-Q4_K_M.gguf", DraftKind::Mtp),
            ("dflash-Qwen3.8-27B-Q8_0.gguf", DraftKind::Dflash),
            ("mtp-Qwen3.8-27B-Q8_0.gguf", DraftKind::Mtp),
        ]
    );
    assert_eq!(
        drafter_paths(find(&variants, "Q8_0")),
        [
            ("dflash-Qwen3.8-27B-Q8_0.gguf", DraftKind::Dflash),
            ("mtp-Qwen3.8-27B-Q8_0.gguf", DraftKind::Mtp),
            ("mtp-Qwen3.8-27B-Q4_K_M.gguf", DraftKind::Mtp),
        ]
    );
    assert!(
        variants
            .iter()
            .all(|variant| variant.default_drafter.is_none()),
        "MTP and DFlash drafters leave the choice to the user"
    );
    assert!(
        variants.iter().all(|variant| variant
            .files
            .iter()
            .all(|file| !file.path.contains("mtp-") && !file.path.contains("dflash-"))),
        "a drafter joins a variant's files only when a pull picks it"
    );
}

#[test]
fn a_repository_with_only_dflash_drafters_defaults_to_the_nearest_one() {
    let files = [
        file("Model-Q4_K_M.gguf", 16 * GIB),
        file("Model-Q8_0.gguf", 28 * GIB),
        file("dflash-Model-Q4_K_M.gguf", 600 << 20),
        file("dflash-Model-Q8_0.gguf", 1 << 30),
        file("dflash-Model-BF16.gguf", 2 << 30),
    ];
    let headers = Headers::from([(
        "dflash-Model-Q8_0.gguf".to_owned(),
        Gguf::model("dflash", Some("Model"), 40).evidence(false),
    )]);
    let variants = variants(&files, &headers, true);
    assert_eq!(
        default_drafter(find(&variants, "Q4_K_M")),
        Some("dflash-Model-Q4_K_M.gguf")
    );
    assert_eq!(
        default_drafter(find(&variants, "Q8_0")),
        Some("dflash-Model-Q8_0.gguf")
    );
    assert_eq!(
        drafter_paths(find(&variants, "Q8_0"))[1..],
        [
            ("dflash-Model-Q4_K_M.gguf", DraftKind::Dflash),
            ("dflash-Model-BF16.gguf", DraftKind::Dflash),
        ],
        "after the exact quant, the nearest bits per weight"
    );
    assert_eq!(
        draft_kind("eagle3-Model-F16.gguf", None),
        Some(DraftKind::Eagle3)
    );
    assert_eq!(
        draft_kind(
            "speculator.gguf",
            Some(&Gguf::model("dflash", None, 40).evidence(false))
        ),
        Some(DraftKind::Dflash),
        "the dflash architecture names a DFlash drafter whatever the file is called"
    );
    assert_eq!(draft_kind("Model-Q8_0.gguf", None), None);
}

#[test]
fn current_ggml_types_are_quantizations_and_unlabelled_builds_never_lead_the_default() {
    let files = [
        file("Qwen3.8-27B-BF16.gguf", 53_810_000_000),
        file("Qwen3.8-27B-NVFP4.gguf", 18_970_000_000),
        file("Qwen3.8-27B-Q4_K_M.gguf", 19_400_000_000),
        file("Qwen3.8-27B-Q8_0.gguf", 28_600_000_000),
    ];
    let variants = variants(&files, &Headers::new(), false);
    assert_eq!(
        labels(&variants),
        ["BF16", "NVFP4", "Q4_K_M", "Q8_0"],
        "ggml-org names its NVFP4 build after the ggml type"
    );
    let gpu = |bytes: u64| Host {
        gpu_bytes: Some(bytes),
        ram_bytes: Some(64 * GIB),
    };
    assert_eq!(
        picked(&variants, gpu(16 * GIB), Some(27_000_000_000)),
        ("NVFP4", false),
        "nothing fits 16 GiB, so the smallest build"
    );
    assert_eq!(
        picked(&variants, gpu(24 * GIB), Some(27_000_000_000)),
        ("Q4_K_M", true)
    );
    for (label, bits) in [
        ("NVFP4", 4.5),
        ("MXFP4_MOE", 4.25),
        ("Q1_0", 1.125),
        ("Q2_0", 2.25),
        ("F8_E4M3", 8.0),
    ] {
        assert_eq!(listing::bits_per_weight(label), Some(bits), "{label}");
    }

    let files = [
        file("Model-custom.gguf", 10 * GIB),
        file("Model-Q4_K_M.gguf", 5 * GIB),
    ];
    let variants = super::variants(&files, &Headers::new(), false);
    assert_eq!(picked(&variants, gpu(16 * GIB), None), ("Q4_K_M", true));
    assert_eq!(
        picked(&variants, gpu(GIB), None),
        ("Q4_K_M", false),
        "a build the rule can't read the quantization of isn't the smallest pick either"
    );
    let lone: Vec<Variant> = variants
        .iter()
        .filter(|variant| variant.label.is_none())
        .cloned()
        .collect();
    assert_eq!(picked(&lone, gpu(16 * GIB), None), ("", true));
}

#[test]
fn dynamic_xl_builds_rank_drafters_by_the_preset_they_build_on() {
    let files = [
        file("Model-UD-Q6_K_XL.gguf", 30_000_000_000),
        file("Model-UD-Q4_K_XL.gguf", 21_000_000_000),
        file("MTP/dflash-Model-Q4_K_M.gguf", 900_000_000),
        file("MTP/mtp-Model-Q6_K.gguf", 800_000_000),
        file("MTP/mtp-Model-Q4_K.gguf", 600_000_000),
    ];
    let variants = variants(&files, &Headers::new(), false);
    assert_eq!(
        drafter_paths(find(&variants, "UD-Q6_K_XL"))[0],
        ("MTP/mtp-Model-Q6_K.gguf", DraftKind::Mtp),
        "UD-Q6_K_XL builds on Q6_K"
    );
    assert_eq!(
        drafter_paths(find(&variants, "UD-Q4_K_XL"))[..2],
        [
            ("MTP/dflash-Model-Q4_K_M.gguf", DraftKind::Dflash),
            ("MTP/mtp-Model-Q4_K.gguf", DraftKind::Mtp),
        ],
        "Q4_K is llama-quantize's alias of Q4_K_M, so both match and the path decides"
    );
}

#[test]
fn unsloth_mtp_folder_pairs_with_every_quant_but_never_replaces_an_embedded_head() {
    let info = unsloth_35b();
    let none = Headers::new();
    let variants = variants(&info.files, &none, false);
    let q4 = find(&variants, "UD-Q4_K_XL");
    assert_eq!(
        drafter_paths(q4),
        [
            ("MTP/dflash-Qwen4-35B-A3B-Q4_K_M.gguf", DraftKind::Dflash),
            ("MTP/mtp-Qwen4-35B-A3B-Q4_K.gguf", DraftKind::Mtp),
            ("MTP/mtp-Qwen4-35B-A3B-Q5_K.gguf", DraftKind::Mtp),
            ("MTP/mtp-Qwen4-35B-A3B-Q6_K.gguf", DraftKind::Mtp),
            ("MTP/dflash-Qwen4-35B-A3B-Q8_0.gguf", DraftKind::Dflash),
            ("MTP/mtp-Qwen4-35B-A3B-Q8_0.gguf", DraftKind::Mtp),
            ("MTP/mtp-Qwen4-35B-A3B-BF16.gguf", DraftKind::Mtp),
        ]
    );
    assert!(
        variants
            .iter()
            .all(|variant| variant.default_drafter.is_none()),
        "both kinds: the user picks"
    );

    let info = unsloth_27b();
    let variants = super::variants(&info.files, &none, false);
    let q4 = find(&variants, "Q4_0");
    assert_eq!(
        drafter_paths(q4),
        [("MTP/mtp-Qwen3.8-27B-Q4_0.gguf", DraftKind::Mtp)]
    );
    assert_eq!(
        default_drafter(q4),
        None,
        "until the header says otherwise the quant may carry its own MTP head"
    );
    let head = |layers: u32| {
        Headers::from([(
            q4.primary.clone(),
            Gguf::model("qwen35", Some("Qwen3.8-27B"), 900)
                .u32("qwen35.nextn_predict_layers", layers)
                .evidence(true),
        )])
    };
    let embedded = super::variants(&info.files, &head(1), false);
    assert_eq!(default_drafter(find(&embedded, "Q4_0")), None);
    let stripped = super::variants(&info.files, &head(0), false);
    assert_eq!(
        default_drafter(find(&stripped, "Q4_0")),
        Some("MTP/mtp-Qwen3.8-27B-Q4_0.gguf"),
        "a build without its own head drafts with the sidecar"
    );
}

#[test]
fn an_adapter_repository_offers_no_variant_and_reads_its_base_model() {
    let files = [file("Qwen4-35B-A3B-Coder-LoRA-F16.gguf", 120 << 20)];
    let adapter = Gguf::new(200)
        .text("general.type", "adapter")
        .text("general.architecture", "qwen4exp")
        .text(
            "general.base_model.0.repo_url",
            "https://huggingface.co/Qwen/Qwen4-35B-A3B",
        )
        .text("adapter.type", "lora")
        .evidence(false);
    assert_eq!(adapter.adapter_type.as_deref(), Some("lora"));
    assert_eq!(
        adapter.base_model.as_deref(),
        Some("https://huggingface.co/Qwen/Qwen4-35B-A3B")
    );
    let headers = Headers::from([(files[0].path.clone(), adapter)]);
    assert_eq!(roles(&files, &headers, true), [Role::Adapter]);
    assert!(variants(&files, &headers, true).is_empty());
    assert_eq!(
        adapters(&files, &headers),
        [Adapter {
            file: files[0].clone(),
            architecture: Some("qwen4exp".into()),
            adapter_type: Some("lora".into()),
            alpha: None,
            base_model: Some("https://huggingface.co/Qwen/Qwen4-35B-A3B".into()),
        }]
    );
}

#[test]
fn one_header_per_lone_name_series_gives_its_unread_files_their_roles() {
    let files = vec![
        file("Speech-Audio-F16.gguf", 30),
        file("Speech-Audio-Q8_0.gguf", 20),
        file("Speech-Draft-BF16.gguf", 10),
        file("Speech-Q4_K_M.gguf", 100),
        file("Speech-Q8_0.gguf", 200),
    ];
    let none = Headers::new();
    assert_eq!(
        paths(&wanted_headers(&files, &none)),
        [
            "Speech-Audio-F16.gguf",
            "Speech-Draft-BF16.gguf",
            "Speech-Q4_K_M.gguf"
        ]
    );
    let audio = Gguf::new(4)
        .text("general.architecture", "clip")
        .text("general.type", "mmproj");
    let headers = Headers::from([
        ("Speech-Audio-F16.gguf".to_owned(), audio.evidence(false)),
        (
            "Speech-Draft-BF16.gguf".to_owned(),
            Gguf::model("dflash", None, 3).evidence(false),
        ),
        (
            "Speech-Q4_K_M.gguf".to_owned(),
            Gguf::model("qwen3", None, 3).evidence(false),
        ),
    ]);
    assert!(wanted_headers(&files, &headers).is_empty());
    assert_eq!(
        roles(&files, &headers, true),
        [
            Role::Projector,
            Role::Projector,
            Role::Drafter,
            Role::Model,
            Role::Model
        ]
    );
    let variants = variants(&files, &headers, true);
    assert_eq!(
        variants
            .iter()
            .map(|variant| variant.primary.as_str())
            .collect::<Vec<_>>(),
        ["Speech-Q4_K_M.gguf", "Speech-Q8_0.gguf"]
    );
    for variant in &variants {
        assert_eq!(
            variant.header.as_ref().map(|header| header.language),
            Some(true)
        );
        assert_eq!(paths(&variant.projectors)[0], "Speech-Audio-F16.gguf");
        assert_eq!(variant.drafters[0].file.path, "Speech-Draft-BF16.gguf");
    }
}

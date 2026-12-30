use super::*;
use crate::hardware::tests::{cpu_only_host, report, rtx_host, strix_host};
use catalog::{EnvironmentSource, Unresolved, resolve};
use sha2::{Digest, Sha256};

fn inventory(host: &HostReport) -> Inventory {
    crate::hardware::project(&crate::catalog::Catalog::from_seed().unwrap(), host)
}

fn variant<'a>(
    inventory: &'a Inventory,
    recipe: &str,
    backend: &str,
) -> &'a crate::hardware::BackendVariant {
    inventory
        .backends
        .iter()
        .find(|variant| variant.recipe == recipe && variant.backend == backend)
        .unwrap()
}

/// Strix Halo: the gfx1151 iGPU DS4 and HRX publish for.
fn strix_halo() -> HostReport {
    let tree = strix_host(true);
    tree.file(
        "sys/class/kfd/kfd/topology/nodes/1/properties",
        "cpu_cores_count 0\nsimd_count 16\ngfx_target_version 110501\nvendor_id 4098\ndevice_id 5390\ndrm_render_minor 128\n",
    );
    report(&tree)
}

#[test]
fn engine_metadata_round_trips_through_names_aliases_and_serde() {
    for engine in Engine::all() {
        assert_eq!(Engine::parse(engine.name()), Some(engine));
        let implementation = engine.provider().implementation_id().unwrap();
        assert_eq!(
            Engine::parse(implementation),
            Some(engine),
            "{implementation}"
        );
        let encoded = serde_json::to_value(engine).unwrap();
        assert_eq!(encoded, engine.name());
        assert_eq!(serde_json::from_value::<Engine>(encoded).unwrap(), engine);
    }
    assert!(serde_json::from_value::<Engine>(serde_json::json!("flm")).is_err());
    assert_eq!(catalog::recipe_of(Engine::LlamaCpp, "hrx"), "llamacpp-hrx");
    assert_eq!(catalog::recipe_of(Engine::LlamaCpp, "cuda"), "llamacpp");
    assert_eq!(Engine::all().count(), 22);
}

#[test]
fn environment_pins_are_exact_and_the_lock_matches_its_digest() {
    let mut environments = 0;
    for build in catalog::builds() {
        let Some(environment) = build.environment else {
            continue;
        };
        environments += 1;
        assert!(build.sha256.is_some(), "{}", build.asset);
        match &environment.source {
            EnvironmentSource::Uv {
                lock, lock_sha256, ..
            } => {
                assert_eq!(
                    &format!("{:x}", Sha256::digest(lock.as_bytes())),
                    lock_sha256
                );
                let release = environment.release.unwrap();
                assert!(lock.contains(&match build.engine {
                    Engine::ExLlamaV3 => format!("exllamav3 @ https://github.com/turboderp-org/exllamav3/releases/download/{release}/"),
                    engine => format!("{}=={release} \\", engine.name()),
                }));
                assert!(lock.contains("ziglang==0.17.1 \\"));
                for requirement in lock
                    .lines()
                    .filter(|line| !line.starts_with([' ', '#']) && !line.is_empty())
                {
                    // A wheel only its project's own release publishes is pinned by URL.
                    let release_wheel = requirement.contains(" @ https://github.com/")
                        && requirement.contains("/releases/download/")
                        && requirement.ends_with(".whl \\");
                    assert!(
                        (requirement.contains("==") || release_wheel)
                            && requirement.ends_with(" \\"),
                        "{requirement}"
                    );
                }
                assert!(
                    !lock
                        .lines()
                        .any(|line| line.starts_with("-e ") || line.contains("git+"))
                );
            }
            EnvironmentSource::Parts { parts } => {
                assert_eq!(parts.len(), 2, "{}", build.asset);
                assert_eq!(parts[0].asset, build.asset);
                assert_eq!(parts[0].sha256, build.sha256.unwrap());
                assert_eq!(parts[0].bytes, build.archive_bytes);
                assert!(parts.iter().all(|part| part.asset.starts_with(build.tag)));
            }
            EnvironmentSource::Vendor { path, sha256 } => {
                assert!(!path.is_empty() && !path.starts_with('/'));
                assert_eq!(Some(*sha256), build.sha256);
                assert_eq!(build.asset, format!("{}.tar.gz", build.tag));
            }
        }
        assert!(environment.pin().len() > 10);
    }
    assert_eq!(environments, 10);
}

#[test]
fn rtx_host_offers_vllm_cuda_and_onnxruntime_and_refuses_amd_only_engines() {
    let host = report(&rtx_host());
    let inventory = inventory(&host);
    let vllm = resolve(Engine::Vllm, "cuda", &host).unwrap();
    assert_eq!(vllm.repository, "astral-sh/uv");
    assert!(vllm.environment.is_some());
    assert_eq!(
        variant(&inventory, "vllm", "cuda").state,
        Availability::Available
    );
    assert_eq!(
        catalog::licenses(&vllm),
        [
            "Apache-2.0",
            "BSD-3-Clause",
            "LicenseRef-NVIDIA-CUDA-Redistributable",
            "PSF-2.0"
        ]
    );
    assert_eq!(
        resolve(Engine::Vllm, "rocm", &host).unwrap_err(),
        Unresolved::NoMatchingGpu
    );
    assert_eq!(
        resolve(Engine::Ds4, "rocm", &host).unwrap_err(),
        Unresolved::NoMatchingGpu
    );
    assert_eq!(
        variant(&inventory, "llamacpp-hrx", "hrx").state,
        Availability::Unavailable
    );
    let rows = installable(&inventory, &host, &[]);
    let hrx = rows
        .iter()
        .find(|row| row.engine == Engine::LlamaCpp && row.backend == "hrx")
        .unwrap();
    assert_eq!(hrx.availability, Some(Availability::Unavailable));
    assert!(!hrx.reasons.is_empty());
    let installed = [Installed {
        package: format!("environment-{}", "b".repeat(64)),
        engine: Some(Engine::Vllm),
        backend: Some("cuda".into()),
        gpu_target: None,
        tag: Some(vllm.tag.into()),
        installed: true,
        declared_host_match: true,
    }];
    let choice = choose(Engine::Vllm, &inventory, &host, &installed, None).unwrap();
    assert_eq!(choice.backend, "cuda");
    assert!(choice.gpu);
    assert_eq!(choice.package, installed[0].package);
    let onnx = resolve(Engine::OnnxRuntime, "cpu", &host).unwrap();
    assert_eq!(onnx.asset, "ort-server-0.4.0-linux-x64.tar.gz");
    assert_eq!(
        variant(&inventory, "onnxruntime", "cpu").state,
        Availability::Available
    );
}

#[test]
fn strix_point_offers_vllm_rocm_but_not_gfx1151_only_engines() {
    let host = report(&strix_host(true));
    let inventory = inventory(&host);
    let vllm = resolve(Engine::Vllm, "rocm", &host).unwrap();
    assert_eq!(vllm.gpu_target, Some("gfx1150"));
    assert_eq!(
        vllm.asset,
        "vllm-portable-rocm-device-all-0.34.1.dev0_g62d4bc3c7.d20261202.rocm103-py314-x64.tar.gz"
    );
    assert_eq!(
        crate::engines::ReleaseEndpoints::from_environment().archive_url(&vllm),
        format!(
            "https://rocm.frameworks-nightlies.amd.com/whl-multi-arch-staging/vllm/tarball/{}",
            vllm.asset
        )
    );
    assert_eq!(
        variant(&inventory, "vllm", "rocm").state,
        Availability::Available
    );
    assert_eq!(
        variant(&inventory, "vllm", "cuda").state,
        Availability::Unavailable
    );
    assert_eq!(
        resolve(Engine::Ds4, "rocm", &host).unwrap_err(),
        Unresolved::NoMatchingGpu
    );
    assert_eq!(
        variant(&inventory, "llamacpp-hrx", "hrx").state,
        Availability::Unavailable
    );
    assert!(matches!(
        choose(Engine::Vllm, &inventory, &host, &[], None),
        Err(ChoiceError::NotInstalled {
            installable: true,
            ..
        })
    ));
}

#[test]
fn strix_halo_resolves_ds4_hrx_and_its_vllm_build() {
    let host = strix_halo();
    let inventory = inventory(&host);
    let ds4 = resolve(Engine::Ds4, "rocm", &host).unwrap();
    assert_eq!(ds4.asset, "ds4-b0012-linux-rocm-gfx1151-x64.tar.gz");
    assert_eq!(
        variant(&inventory, "ds4", "rocm").state,
        Availability::Available
    );
    assert_eq!(
        resolve(Engine::Vllm, "rocm", &host).unwrap().gpu_target,
        Some("gfx1151")
    );
    let exl3 = resolve(Engine::ExLlamaV3, "rocm", &host).unwrap();
    assert_eq!(exl3.gpu_target, Some("gfx1151"));
    assert!(
        exl3.environment
            .unwrap()
            .pin()
            .ends_with("https://stable.repo.amd.com/rocm/pytorch/whl-next/,https://stable.repo.amd.com/rocm/core/whl-next/,https://pypi.org/simple")
    );
    assert_eq!(
        variant(&inventory, "exllamav3", "rocm").state,
        Availability::Available
    );
    assert_eq!(
        variant(&inventory, "llamacpp-hrx", "hrx").state,
        Availability::Available
    );
    assert_eq!(
        resolve(Engine::LlamaCpp, "hrx", &host).unwrap().asset,
        "llama-hrx-b148-bin-manylinux-hrx-x64.tar.gz"
    );
    let hrx = Installed {
        package: format!("package-{}", "c".repeat(64)),
        engine: Some(Engine::LlamaCpp),
        backend: Some("hrx".into()),
        gpu_target: None,
        tag: Some("hrx-b148".into()),
        installed: true,
        declared_host_match: true,
    };
    let choice = choose(Engine::LlamaCpp, &inventory, &host, &[hrx], Some("hrx")).unwrap();
    assert_eq!(choice.backend, "hrx");
    let ds4_package = Installed {
        package: format!("package-{}", "d".repeat(64)),
        engine: Some(Engine::Ds4),
        backend: Some("rocm".into()),
        gpu_target: Some("gfx1151".into()),
        tag: Some("b0012".into()),
        installed: true,
        declared_host_match: true,
    };
    let choice = choose(Engine::Ds4, &inventory, &host, &[ds4_package], None).unwrap();
    assert_eq!(choice.backend, "rocm");
}

#[test]
fn cpu_only_hosts_get_onnxruntime_and_reasons_for_every_gpu_engine() {
    let host = report(&cpu_only_host());
    let inventory = inventory(&host);
    assert_eq!(
        variant(&inventory, "onnxruntime", "cpu").state,
        Availability::Available
    );
    for (recipe, backend) in [
        ("vllm", "cuda"),
        ("vllm", "rocm"),
        ("ds4", "rocm"),
        ("llamacpp-hrx", "hrx"),
    ] {
        let row = variant(&inventory, recipe, backend);
        assert_eq!(row.state, Availability::Unavailable, "{recipe} {backend}");
        assert!(!row.reasons.is_empty(), "{recipe} {backend}");
    }
    let ryzenai = variant(&inventory, "ryzenai-llm", "npu");
    assert_ne!(ryzenai.state, Availability::Available);
    assert!(!ryzenai.reasons.is_empty());
}

#[test]
fn exl3_checkpoints_register_on_exllamav3_with_a_paged_cache() {
    let directory = tempfile::tempdir().unwrap();
    let config = directory.path().join("config.json");
    std::fs::write(
        &config,
        r#"{"architectures":["Qwen3ForCausalLM"],"max_position_embeddings":40960,"num_hidden_layers":28,"num_attention_heads":16,"num_key_value_heads":8,"head_dim":128,"quantization_config":{"quant_method":"exl3","bits":4.0}}"#,
    )
    .unwrap();
    std::fs::write(directory.path().join("model.safetensors"), vec![0; 1024]).unwrap();
    let (format, bytes) = models::detect(&config).unwrap();
    assert_eq!(format.engines(), [Engine::ExLlamaV3]);
    let estimate = models::estimate(&format, bytes, models::context_tokens(&format));
    assert_eq!(estimate.basis, "exllamav3-cache");
    assert_eq!(estimate.kv_bytes, 2 * 2 * 28 * 8 * 128 * 8192);
    let mut registration = models::registration(&models::ProfileInputs {
        id: "Qwen3-0.6B-exl3",
        model_file: &config,
        artifact: None,
        artifact_set: None,
        package: "unused",
        backend: "cuda",
        gpu: true,
        cpu_threads: None,
        format: &format,
        estimate: &estimate,
        companion_arguments: &[],
    });
    assert_eq!(registration["execution_profile"]["adapter"], "exllamav3");
    crate::exllamav3::registration(&mut registration, 8192, crate::exllamav3::PARALLEL);
    let args: Vec<String> =
        serde_json::from_value(registration["execution_profile"]["args"].clone()).unwrap();
    let template =
        crate::runtime_arguments::validate(crate::config::Provider::ExLlamaV3, &args).unwrap();
    assert_eq!(
        crate::exllamav3::registered_cache_bytes(&config, &args),
        Some(estimate.kv_bytes)
    );
    let values = crate::engine_settings::values(crate::config::Provider::ExLlamaV3, &args);
    assert_eq!(values["kv_cache_tokens"], 8192);
    assert_eq!(values["parallel_slots"], 4);
    let quarter = crate::engine_settings::apply(
        crate::config::Provider::ExLlamaV3,
        &args,
        serde_json::json!({"kv_cache_type": "Q4", "kv_cache_tokens": 16384})
            .as_object()
            .unwrap(),
    )
    .unwrap();
    assert!(
        crate::runtime_arguments::validate(crate::config::Provider::ExLlamaV3, &quarter).is_ok()
    );
    assert_eq!(
        crate::exllamav3::registered_cache_bytes(&config, &quarter),
        Some(estimate.kv_bytes / 2)
    );
    drop(template);
}

#[test]
fn gguf_formats_offer_ds4_and_checkpoints_register_on_vllm() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("config.json"),
        r#"{"architectures":["Qwen3ForCausalLM"],"max_position_embeddings":40960,"num_hidden_layers":28,"num_attention_heads":16,"num_key_value_heads":8,"head_dim":128}"#,
    )
    .unwrap();
    std::fs::write(directory.path().join("model.safetensors"), vec![0; 1024]).unwrap();
    let config = directory.path().join("config.json");
    let (format, bytes) = models::detect(&config).unwrap();
    assert_eq!(bytes, 1024);
    assert_eq!(format.engine(), Engine::Vllm);
    assert_eq!(format.engines(), [Engine::Vllm, Engine::Sglang]);
    let moe = tempfile::tempdir().unwrap();
    std::fs::write(
        moe.path().join("config.json"),
        r#"{"architectures":["Qwen3MoeForCausalLM"],"num_hidden_layers":48,"hidden_size":2048,"num_attention_heads":32,"num_experts":128,"moe_intermediate_size":768,"torch_dtype":"float16","quantization_config":{"quant_method":"gptq","bits":4}}"#,
    )
    .unwrap();
    std::fs::write(moe.path().join("model.safetensors"), vec![0; 1024]).unwrap();
    assert_eq!(
        models::detect(&moe.path().join("config.json"))
            .unwrap()
            .0
            .engines(),
        [Engine::Vllm, Engine::Sglang, Engine::KTransformers]
    );
    let estimate = models::estimate(&format, bytes, models::context_tokens(&format));
    assert_eq!(estimate.context_tokens, Some(8192));
    let registration = models::registration(&models::ProfileInputs {
        id: "Qwen3-0.6B",
        model_file: &config,
        artifact: None,
        artifact_set: None,
        package: "unused",
        backend: "cuda",
        gpu: true,
        cpu_threads: None,
        format: &format,
        estimate: &estimate,
        companion_arguments: &[],
    });
    let profile = &registration["execution_profile"];
    assert_eq!(profile["adapter"], "vllm");
    let args: Vec<String> = serde_json::from_value(profile["args"].clone()).unwrap();
    assert!(crate::vllm::validate(&args).is_ok(), "{args:?}");
    assert_eq!(
        crate::vllm::context_argument(&args, "--max-model-len"),
        Some(8192)
    );
    assert_eq!(registration["max_inflight"], 4);
    assert_eq!(
        registration["operations"],
        serde_json::json!(["chat/completions", "completions", "responses"])
    );

    std::fs::write(directory.path().join("model.onnx"), b"\x08\x07onnx").unwrap();
    std::fs::write(directory.path().join("tokenizer.json"), b"{}").unwrap();
    std::fs::write(
        directory.path().join("config.json"),
        r#"{"architectures":["DistilBertForSequenceClassification"],"id2label":{"0":"safe","1":"phishing"}}"#,
    )
    .unwrap();
    let (classifier, _) = models::detect(&directory.path().join("model.onnx")).unwrap();
    assert_eq!(classifier.engine(), Engine::OnnxRuntime);
    assert_eq!(
        serde_json::to_value(&classifier).unwrap(),
        serde_json::json!({"format": "onnx-classifier", "architecture": "DistilBertForSequenceClassification", "labels": 2})
    );
    let mut ds4 =
        serde_json::json!({"resident_bytes": 90u64 << 30, "execution_profile": {"args": []}});
    models::ds4_registration(&mut ds4, Some(32768), 81 << 30);
    let args: Vec<String> =
        serde_json::from_value(ds4["execution_profile"]["args"].clone()).unwrap();
    assert_eq!(
        args,
        [
            "-m",
            "{model}",
            "--host",
            "127.0.0.1",
            "--port",
            "{port}",
            "-c",
            "32768",
            "--ssd-streaming"
        ]
    );
    assert_eq!(ds4["execution_profile"]["adapter"], "ds4");
    assert_eq!(ds4["resident_bytes"], (81u64 << 30) / 5);
    assert!(crate::runtime_arguments::validate(crate::config::Provider::Ds4, &args).is_ok());
}

#[test]
fn strata_installs_its_cuda_engine_with_the_control_bundle_on_nvidia_only() {
    let rtx = report(&rtx_host());
    let build = resolve(Engine::Strata, "cuda", &rtx).unwrap();
    assert_eq!(
        build.asset,
        "strata-engine-0.1.97-linux-x86_64-cuda-cuda13.tar.gz"
    );
    let control = build.runtime.unwrap();
    assert_eq!(control.directory, "control");
    assert_eq!(control.host, catalog::RuntimeHost::Github);
    let releases = crate::engines::ReleaseEndpoints {
        downloads: crate::engines::GITHUB.into(),
        api: crate::engines::GITHUB_API.into(),
        runtimes: catalog::THEROCK_HOST.into(),
        vendor: catalog::ROCM_FRAMEWORKS_HOST.into(),
        pinned_digests: true,
    };
    assert_eq!(
        releases.runtime_url(control),
        "https://github.com/Nulifyer/engine-builds/releases/download/strata-v0.2.45/strata-control-0.1.97-linux-x86_64.tar.gz"
    );
    assert!(control.keeps(std::path::Path::new("serve/server.py")));
    assert!(control.keeps(std::path::Path::new("python/bin/python3.12")));
    assert!(!control.keeps(std::path::Path::new("python/share/terminfo/x/xterm")));
    assert_eq!(Engine::Strata.alternative_to(), Some(Engine::LlamaCpp));
    let strix = report(&strix_host(true));
    assert_eq!(
        variant(&inventory(&strix), "strata", "cuda").state,
        Availability::Unavailable
    );
}

#[test]
fn mistralrs_runs_on_cuda_where_published_and_on_cpu_everywhere_else() {
    let rtx = report(&rtx_host());
    let nvidia = inventory(&rtx);
    let cuda = resolve(Engine::MistralRs, "cuda", &rtx).unwrap();
    assert_eq!(
        cuda.asset,
        "mistralrs-cuda130-sm120-x86_64-unknown-linux-gnu.tar.gz"
    );
    let package = |backend: &str, target: Option<&str>| Installed {
        package: format!("package-{}", "e".repeat(64)),
        engine: Some(Engine::MistralRs),
        backend: Some(backend.into()),
        gpu_target: target.map(str::to_owned),
        tag: Some("v0.9.5".into()),
        installed: true,
        declared_host_match: true,
    };
    let choice = choose(
        Engine::MistralRs,
        &nvidia,
        &rtx,
        &[package("cuda", Some("sm_120"))],
        None,
    )
    .unwrap();
    assert_eq!(choice.backend, "cuda");
    assert!(choice.gpu);

    let strix = report(&strix_host(true));
    let amd = inventory(&strix);
    assert_eq!(
        variant(&amd, "mistralrs", "cuda").state,
        Availability::Unavailable
    );
    assert_eq!(
        resolve(Engine::MistralRs, "cpu", &strix).unwrap().asset,
        "mistralrs-cpu-x86_64-unknown-linux-gnu.tar.gz"
    );
    let choice = choose(
        Engine::MistralRs,
        &amd,
        &strix,
        &[package("cpu", None)],
        None,
    )
    .unwrap();
    assert_eq!(choice.backend, "cpu");
    assert!(!choice.gpu);
}

#[test]
fn embedding_and_rerank_ggufs_register_for_their_own_endpoints() {
    use crate::config::Operation;
    use crate::library::test_gguf::Gguf;
    use serde_json::json;
    let directory = tempfile::tempdir().unwrap();
    let package = format!("package-{}", "a".repeat(64));
    let register = |header: Gguf| {
        let path = directory.path().join("model.gguf");
        std::fs::write(&path, header.with_data()).unwrap();
        let (format, bytes) = models::detect(&path).unwrap();
        let estimate = models::estimate(&format, bytes, Some(32_768));
        let registration = models::registration(&models::ProfileInputs {
            id: "pooled",
            model_file: &path,
            artifact: None,
            artifact_set: None,
            package: &package,
            backend: "cpu",
            gpu: false,
            cpu_threads: None,
            format: &format,
            estimate: &estimate,
            companion_arguments: &[],
        });
        let options = registration["execution_profile"]["options"].clone();
        let crate::config::Registration(spec) = serde_json::from_value(registration).unwrap();
        (format.engines(), spec, options)
    };
    let model = |architecture: &str, pooling: Option<u32>, encoder: bool, tensors: &[&str]| {
        let mut header = Gguf::model(architecture, None, tensors.len() as u64);
        if encoder {
            header = header.bool(&format!("{architecture}.attention.causal"), false);
        }
        if let Some(pooling) = pooling {
            header = header.u32(&format!("{architecture}.pooling_type"), pooling);
        }
        let tensors: Vec<(&str, u32, &[u64])> =
            tensors.iter().map(|name| (*name, 0, &[4u64][..])).collect();
        header.typed_tensors(&tensors)
    };
    let body = ["token_embd.weight"];
    let ranked = ["token_embd.weight", "cls.weight", "cls.output.weight"];
    for (header, operation, present, absent, batch) in [
        (
            model("bert", Some(2), true, &body),
            Operation::Embeddings,
            "--embeddings",
            "--pooling",
            json!(8192),
        ),
        (
            model("qwen3", Some(3), false, &body),
            Operation::Embeddings,
            "--embeddings",
            "--pooling",
            json!(null),
        ),
        (
            model("bert", None, true, &body),
            Operation::Embeddings,
            "--pooling",
            "--reranking",
            json!(8192),
        ),
        (
            model("bert", None, true, &ranked),
            Operation::Rerank,
            "--reranking",
            "--embeddings",
            json!(8192),
        ),
        (
            model("qwen3", Some(4), false, &body),
            Operation::Rerank,
            "--reranking",
            "--embeddings",
            json!(8192),
        ),
    ] {
        let (engines, spec, options) = register(header);
        assert_eq!(engines, [Engine::LlamaCpp]);
        assert_eq!(spec.operations, [operation]);
        let args = &spec.execution_profile.args;
        assert!(args.iter().any(|arg| arg == present), "{args:?}");
        assert!(!args.iter().any(|arg| arg == absent), "{args:?}");
        assert_eq!(
            options.get("ubatch_size").cloned().unwrap_or_default(),
            batch
        );
        assert_eq!(
            options.get("batch_size").cloned().unwrap_or_default(),
            batch
        );
    }
    let trained = |header: Gguf| {
        let path = directory.path().join("trained.gguf");
        std::fs::write(&path, header.with_data()).unwrap();
        models::detect(&path).unwrap().0.trained_context()
    };
    assert_eq!(trained(model("qwen3", Some(4), false, &body)), Some(8192));
    assert_eq!(
        trained(model("qwen3", Some(3), false, &body)),
        Some(262_144)
    );
    assert_eq!(trained(model("qwen3", None, false, &body)), Some(262_144));
    let (engines, spec, _) = register(model("qwen3", None, false, &body));
    assert!(engines.len() > 1);
    assert!(spec.operations.contains(&Operation::Chat));
}

use super::{Manager, fit};
use crate::{
    ApiError,
    launch_provenance::{self, Provenance},
};
use axum::http::StatusCode;
use serde_json::{Value, json};

fn rows(provenance: &Provenance, model: &str) -> Vec<Value> {
    let show = |value: &Option<String>| {
        value
            .as_deref()
            .map(|value| launch_provenance::display(value, model))
    };
    provenance
        .arguments()
        .iter()
        .map(|argument| {
            json!({
                "flag": argument.flag,
                "value": show(&argument.value),
                "source": argument.source,
                "reason": argument.reason,
                "overridden": argument.overridden.iter().map(|layer| json!({
                    "value": show(&layer.value),
                    "source": layer.source,
                    "reason": layer.reason,
                })).collect::<Vec<_>>(),
            })
        })
        .collect()
}

/// Marks each flag a model card suggests against what Juiced passes.
fn compare(card: &mut Value, provenance: &Provenance, model: &str) {
    let Some(commands) = card["commands"].as_array_mut() else {
        return;
    };
    for command in commands {
        let Some(flags) = command["flags"].as_array_mut() else {
            continue;
        };
        for flag in flags {
            let name = flag["flag"].as_str().unwrap_or_default().to_owned();
            let suggested = flag["value"].as_str().map(str::to_owned);
            let (state, passed) = match provenance.find(&name) {
                Some(argument) => {
                    let value = argument
                        .value
                        .as_deref()
                        .map(|value| launch_provenance::display(value, model));
                    let same = value == suggested;
                    (
                        if same { "same" } else { "differs" },
                        json!({"value": value, "source": argument.source}),
                    )
                }
                None => ("not_passed", Value::Null),
            };
            flag["state"] = json!(state);
            flag["juiced"] = passed;
        }
    }
}

impl Manager {
    /// The model's launch command with each argument's source and reason: the running
    /// command when the model is loaded, otherwise the one its next load would use.
    pub async fn launch_view(&self, id: &str) -> Result<Value, ApiError> {
        let worker = self.worker(id)?;
        self.ensure_registered(&worker)?;
        let mut spec = worker.spec.clone();
        let revision = worker.state.lock().await.revision;
        let running = {
            let state = worker.state.lock().await;
            state.running.as_ref().map(|run| {
                (
                    run.plan.provenance().clone(),
                    run.plan.weight_placement().clone(),
                )
            })
        };
        let (provenance, placement, source) = match running {
            Some((provenance, placement)) => (provenance, placement, "running"),
            None => {
                fit::refit(&mut spec, &worker).await;
                let placement = fit::weight_placement(&spec, Some(&worker), false).await;
                let companions = spec
                    .execution_profile
                    .resolved_arguments()
                    .map(|(template, options)| {
                        fit::companion_launch(
                            &spec,
                            Some(&worker),
                            template.arguments(),
                            options.as_ref(),
                        )
                    })
                    .unwrap_or_default();
                let provenance =
                    crate::profiles::preview(&spec, &placement, &companions).map_err(|error| {
                        ApiError::new(StatusCode::CONFLICT, error.code, error.message)
                    })?;
                (provenance, placement, "planned")
            }
        };
        let model = spec
            .model_file
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(spec.id.as_str())
            .to_owned();
        let executable = std::path::Path::new(&spec.execution_profile.command)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned();
        let card = if spec.execution_profile.adapter.llama_server() {
            match self.model_repository(&spec).await {
                Some(repo) => {
                    let mut card = self.library().card(&repo).await?;
                    compare(&mut card, &provenance, &model);
                    card
                }
                None => Value::Null,
            }
        } else {
            Value::Null
        };
        Ok(json!({
            "schema_version": 1,
            "model": id,
            "revision": revision,
            "provider": spec.execution_profile.adapter,
            "executable": executable,
            "source": source,
            "juiced_defaults": spec.juiced_defaults,
            "arguments": rows(&provenance, &model),
            "placement": placement,
            "card": card,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::ModelSpec,
        engines::memory::parse_fit_placement,
        launch_provenance::{Placement, Source},
        library::quant::DraftKind,
        profiles::{DeclaredContext, ModelShape},
    };
    use fit::{PlacementPlan, placement_outcome, placement_plan};

    const PARTIAL: &str =
        include_str!("../engines/memory/fit_fixtures/b13046-rtx5080-granite-moe-partial.txt");
    const FITS: &str =
        include_str!("../engines/memory/fit_fixtures/b13046-rtx5080-granite-moe-fits.txt");

    fn spec(extra: &[&str], gpu_layers: u32, origin_layers: Option<u32>) -> ModelSpec {
        let profile = |layers: u32, extra: &[&str]| {
            let mut args = vec![
                "--host",
                "127.0.0.1",
                "--port",
                "{port}",
                "--model",
                "{model}",
                "--slots",
                "--jinja",
            ];
            args.extend(extra);
            json!({"schema_version": 1, "adapter": "llama-cpp", "implementation_id": "llama-cpp",
                "command": "/opt/llama/llama-server", "args": args,
                "options": {"context_tokens": 32768, "gpu_layers": layers, "parallel_slots": 1}})
        };
        let crate::config::Registration(mut spec) = serde_json::from_value(json!({
            "id": "granite", "model_file": "/nonexistent/granite-moe-Q2_K.gguf",
            "execution_profile": profile(gpu_layers, extra), "resident_bytes": 1,
            "max_inflight": 1, "operations": ["chat/completions"],
        }))
        .unwrap();
        spec.launch_origin = origin_layers.and_then(|layers| {
            let crate::config::Registration(registered) = serde_json::from_value(json!({
                "id": "granite", "model_file": "/nonexistent/granite-moe-Q2_K.gguf",
                "execution_profile": profile(layers, &[]), "resident_bytes": 1,
                "max_inflight": 1, "operations": ["chat/completions"],
            }))
            .unwrap();
            crate::config::LaunchOrigin::of(&registered.execution_profile)
        });
        spec
    }

    fn shape(experts: Option<u64>) -> (DeclaredContext, ModelShape) {
        (
            DeclaredContext {
                source: "gguf:metadata",
                format_version: 3,
                architecture: Some("granitemoe".into()),
                training_context_tokens: Some(131_072),
            },
            ModelShape {
                block_count: Some(24),
                expert_count: experts,
                ..ModelShape::default()
            },
        )
    }

    fn skipped(plan: PlacementPlan) -> Placement {
        match plan {
            PlacementPlan::Skip(placement) => placement,
            PlacementPlan::Probe { .. } => panic!("expected the placement to be skipped"),
        }
    }

    #[test]
    fn only_gpu_launches_with_juiced_defaults_ask_for_a_placement() {
        let registered = spec(&[], 25, Some(25));
        assert!(matches!(
            placement_plan(&registered, None, &shape(Some(32)), true),
            PlacementPlan::Probe {
                layers: Some(24),
                ..
            }
        ));
        assert!(matches!(
            placement_plan(&registered, None, &shape(None), true),
            PlacementPlan::Probe { .. }
        ));
        assert_eq!(
            skipped(placement_plan(&registered, None, &shape(Some(32)), false)),
            Placement::NotApplicable
        );
        assert_eq!(
            skipped(placement_plan(
                &spec(&[], 0, Some(0)),
                None,
                &shape(Some(32)),
                true
            )),
            Placement::NotApplicable
        );
        let mut off = registered.clone();
        off.juiced_defaults = false;
        assert_eq!(
            skipped(placement_plan(&off, None, &shape(Some(32)), true)),
            Placement::NotApplicable
        );
    }

    #[test]
    fn ik_llama_places_the_layers_itself_unless_another_layer_chose() {
        let on_ik = |extra: &[&str], layers| {
            let mut spec = spec(extra, layers, Some(25));
            spec.execution_profile.adapter = crate::config::Provider::IkLlamaCpp;
            spec.execution_profile.args.retain(|arg| arg != "--slots");
            spec
        };
        let plain = on_ik(&[], 25);
        for experts in [Some(32), None] {
            assert!(matches!(
                skipped(placement_plan(&plain, None, &shape(experts), true)),
                Placement::Engine {
                    margin_mib: 1024,
                    ..
                }
            ));
        }
        let placement = skipped(placement_plan(&plain, None, &shape(None), true));
        let rows = crate::profiles::preview(&plain, &placement, &Default::default()).unwrap();
        assert_eq!(rows.find("--fit").unwrap().value, None);
        assert_eq!(
            rows.find("--fit-margin").unwrap().value.as_deref(),
            Some("1024")
        );
        for chosen in [on_ik(&["--n-cpu-moe", "6"], 25), on_ik(&[], 12)] {
            assert!(matches!(
                skipped(placement_plan(&chosen, None, &shape(Some(32)), true)),
                Placement::Kept { .. }
            ));
        }
        let mut fitted = plain.clone();
        fitted.execution_profile.args.push("--fit".into());
        assert_eq!(
            skipped(placement_plan(&fitted, None, &shape(None), true)),
            Placement::NotApplicable
        );
        assert_eq!(
            skipped(placement_plan(&plain, None, &shape(None), false)),
            Placement::NotApplicable
        );
    }

    #[test]
    fn a_dense_split_names_the_layers_left_in_system_memory() {
        let dense = parse_fit_placement("-c 8192 -ngl 31").unwrap();
        let Placement::Applied { reason, .. } = placement_outcome(Ok(dense), Some(40)) else {
            panic!("expected an applied placement");
        };
        assert!(reason.contains("31 of 41 layers"), "{reason}");
        assert!(!reason.contains("expert"), "{reason}");
    }

    #[test]
    fn an_operator_placement_wins_over_the_computed_one() {
        let changed = skipped(placement_plan(
            &spec(&[], 12, Some(25)),
            None,
            &shape(Some(32)),
            true,
        ));
        assert!(matches!(
            changed,
            Placement::Kept {
                source: Source::Operator,
                ..
            }
        ));
        let extra = skipped(placement_plan(
            &spec(&["--n-cpu-moe", "6"], 25, Some(25)),
            None,
            &shape(Some(32)),
            true,
        ));
        assert!(matches!(
            extra,
            Placement::Kept {
                source: Source::Operator,
                ..
            }
        ));
    }

    #[test]
    fn registrations_older_than_the_record_still_get_a_placement_for_all_layers() {
        assert!(matches!(
            placement_plan(&spec(&[], 25, None), None, &shape(Some(32)), true),
            PlacementPlan::Probe { .. }
        ));
        assert!(matches!(
            skipped(placement_plan(
                &spec(&[], 10, None),
                None,
                &shape(Some(32)),
                true
            )),
            Placement::Kept {
                source: Source::Operator,
                ..
            }
        ));
    }

    #[test]
    fn a_tuned_expert_offload_wins_and_a_tuned_override_does_not() {
        let mut tuned = spec(&[], 25, Some(25));
        tuned.tuned = Some(crate::config::TunedLaunch {
            arguments: vec!["--n-cpu-moe".into(), "4".into()],
            runtime_package: None,
            measured_at_ms: 0,
            measurements: Value::Null,
        });
        assert!(matches!(
            skipped(placement_plan(&tuned, None, &shape(Some(32)), true)),
            Placement::Kept {
                source: Source::Tune,
                ..
            }
        ));
        tuned.tuned.as_mut().unwrap().arguments =
            vec!["-ot".into(), "per_layer_token_embd=CPU".into()];
        assert!(matches!(
            placement_plan(&tuned, None, &shape(Some(32)), true),
            PlacementPlan::Probe { .. }
        ));
    }

    #[test]
    fn fit_params_answers_become_placements() {
        let applied = placement_outcome(Ok(parse_fit_placement(PARTIAL).unwrap()), Some(24));
        let Placement::Applied { placement, reason } = &applied else {
            panic!("expected an applied placement, got {applied:?}");
        };
        assert_eq!(placement.gpu_layers, 7);
        assert!(reason.contains("7 of 25 layers"), "{reason}");
        assert!(matches!(
            placement_outcome(Ok(parse_fit_placement(FITS).unwrap()), Some(24)),
            Placement::Fits { .. }
        ));
        for code in [
            "fit_params_unavailable",
            "fit_params_failed",
            "fit_params_timeout",
        ] {
            let Placement::Unavailable { code: kept, reason } = placement_outcome(Err(code), None)
            else {
                panic!("expected an unavailable placement");
            };
            assert_eq!(kept, code);
            assert!(reason.contains("as before"), "{reason}");
        }
    }

    #[test]
    fn a_placement_fitted_with_a_smaller_batch_replaces_the_batch() {
        let mut placement = parse_fit_placement(PARTIAL).unwrap();
        placement.ubatch = Some(512);
        let applied = Placement::Applied {
            placement,
            reason: String::new(),
        };
        let mut args: Vec<String> = ["--ubatch-size", "2048", "--jinja"]
            .map(String::from)
            .to_vec();
        applied.apply(&mut args, &mut Default::default());
        assert!(args.windows(2).any(|pair| pair == ["--ubatch-size", "512"]));
        assert!(!args.iter().any(|argument| argument == "2048"));
        assert!(args.iter().any(|argument| argument == "--jinja"));
    }

    #[test]
    fn an_applied_placement_replaces_the_layers_and_keeps_recipe_overrides() {
        let mut tuned = spec(&[], 25, Some(25));
        tuned.tuned = Some(crate::config::TunedLaunch {
            arguments: vec!["-ot".into(), "per_layer_token_embd=CPU".into()],
            runtime_package: None,
            measured_at_ms: 0,
            measurements: Value::Null,
        });
        let applied = placement_outcome(Ok(parse_fit_placement(PARTIAL).unwrap()), Some(24));
        let rows = crate::profiles::preview(&tuned, &applied, &Default::default()).unwrap();
        let layers = rows.find("-ngl").unwrap();
        assert_eq!(layers.value.as_deref(), Some("7"));
        assert_eq!(layers.source, Source::Hardware);
        assert_eq!(layers.overridden[0].value.as_deref(), Some("25"));
        let overrides: Vec<_> = rows
            .arguments()
            .iter()
            .filter(|row| row.flag == "-ot")
            .map(|row| row.source)
            .collect();
        assert_eq!(overrides, [Source::Hardware]);
        let fit = rows.find("--fit").unwrap();
        assert_eq!(fit.value.as_deref(), Some("off"));
        assert_eq!(rows.find("--alias").unwrap().source, Source::Engine);
        assert_eq!(rows.find("--mmproj"), None);
        let unchanged =
            crate::profiles::preview(&tuned, &Placement::NotApplicable, &Default::default())
                .unwrap();
        assert_eq!(unchanged.find("-ngl").unwrap().value.as_deref(), Some("25"));
        assert_eq!(unchanged.find("--fit"), None);
    }

    fn companions(
        kind: Option<DraftKind>,
        replaced: Option<DraftKind>,
        drop_projector: bool,
    ) -> crate::companions::Launch {
        let appended = |flag, member: &str, suffix: &str| crate::companions::Appended {
            flag,
            member: member.into(),
            suffix: suffix.into(),
        };
        crate::companions::Launch {
            appended: vec![
                appended("-md", "dflash-Model-Q8_0.gguf", ""),
                appended("--lora-scaled", "Model-LoRA-F16.gguf", ":0.5"),
            ],
            draft_kind: kind,
            replaced_kind: replaced,
            drop_projector,
        }
    }

    fn readable(spec: &mut ModelSpec, directory: &std::path::Path) {
        spec.model_file = directory.join("model.gguf");
        std::fs::write(
            &spec.model_file,
            crate::library::test_gguf::Gguf::model("qwen3", None, 0)
                .u32("qwen3.block_count", 24)
                .header(),
        )
        .unwrap();
    }

    #[test]
    fn companion_flags_carry_their_source_and_reason() {
        let directory = tempfile::tempdir().unwrap();
        let mut registered = spec(&[], 25, Some(25));
        readable(&mut registered, directory.path());
        let rows = crate::profiles::preview(
            &registered,
            &Placement::NotApplicable,
            &companions(Some(DraftKind::Dflash), None, false),
        )
        .unwrap();
        let drafter = rows.find("-md").unwrap();
        assert_eq!(drafter.source, Source::Repo);
        assert!(
            drafter.reason.contains("dflash-Model-Q8_0.gguf"),
            "{drafter:?}"
        );
        let kind = rows.find("--spec-type").unwrap();
        assert_eq!(
            (kind.value.as_deref(), kind.source),
            (Some("draft-dflash"), Source::Repo)
        );
        let adapter = rows.find("--lora-scaled").unwrap();
        assert_eq!(adapter.source, Source::Operator);
        assert!(adapter.reason.contains("scale 0.5"), "{adapter:?}");
        assert_eq!(
            crate::launch_provenance::display(adapter.value.as_deref().unwrap(), "m.gguf"),
            "Model-LoRA-F16.gguf:0.5"
        );
        assert!(
            rows.arguments()
                .iter()
                .all(|row| !row.reason.starts_with("Juiced adds this when it starts")),
            "no companion row is left unexplained"
        );

        let saved = spec(&["--spec-type", "draft-mtp"], 25, Some(25));
        let rows = crate::profiles::preview(
            &saved,
            &Placement::NotApplicable,
            &companions(None, Some(DraftKind::Dflash), false),
        )
        .unwrap();
        let kind = rows.find("--spec-type").unwrap();
        assert_eq!(
            (kind.value.as_deref(), kind.source),
            (Some("draft-mtp"), Source::Operator)
        );
        assert_eq!(kind.overridden[0].value.as_deref(), Some("draft-dflash"));
        assert_eq!(kind.overridden[0].source, Source::Repo);

        let mut tuned = spec(&[], 25, Some(25));
        readable(&mut tuned, directory.path());
        tuned.tuned = Some(crate::config::TunedLaunch {
            arguments: vec!["--spec-type".into(), "draft-mtp".into()],
            runtime_package: None,
            measured_at_ms: 0,
            measurements: Value::Null,
        });
        let rows = crate::profiles::preview(
            &tuned,
            &Placement::NotApplicable,
            &companions(Some(DraftKind::Dflash), None, false),
        )
        .unwrap();
        let kind = rows.find("--spec-type").unwrap();
        assert_eq!(
            (kind.value.as_deref(), kind.source),
            (Some("draft-mtp"), Source::Tune)
        );
        assert!(
            kind.overridden
                .iter()
                .any(|layer| layer.source == Source::Repo
                    && layer.value.as_deref() == Some("draft-dflash")),
            "{kind:?}"
        );
    }

    #[test]
    fn text_only_lists_the_projector_it_leaves_out() {
        let text_only = spec(
            &["--mmproj", "{member:mmproj-F16.gguf}", "--no-mmproj"],
            25,
            Some(25),
        );
        let rows = crate::profiles::preview(
            &text_only,
            &Placement::NotApplicable,
            &crate::companions::Launch {
                drop_projector: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(rows.find("--mmproj"), None);
        let switch = rows.find("--no-mmproj").unwrap();
        assert_eq!(switch.source, Source::Operator);
        assert!(switch.reason.contains("text only"), "{switch:?}");
        assert_eq!(switch.overridden.len(), 1);
        assert_eq!(switch.overridden[0].source, Source::Repo);
        assert_eq!(
            switch.overridden[0].value.as_deref(),
            Some("{member:mmproj-F16.gguf}")
        );
    }

    #[test]
    fn card_flags_are_marked_against_the_launch() {
        let mut provenance = Provenance::default();
        provenance.push("-ngl", Some("41".into()), Source::Hardware, "Every layer.");
        provenance.push(
            "--spec-type",
            Some("draft-mtp".into()),
            Source::Header,
            "MTP head.",
        );
        let mut card = json!({"commands": [{"tool": "llama-server", "flags": [
            {"flag": "-ngl", "value": "99"},
            {"flag": "--spec-type", "value": "draft-mtp"},
            {"flag": "--spec-draft-n-max", "value": "3"},
        ]}]});
        compare(&mut card, &provenance, "m.gguf");
        let flags = &card["commands"][0]["flags"];
        assert_eq!(flags[0]["state"], "differs");
        assert_eq!(flags[0]["juiced"]["value"], "41");
        assert_eq!(flags[1]["state"], "same");
        assert_eq!(flags[2]["state"], "not_passed");
        assert_eq!(flags[2]["juiced"], Value::Null);
    }
}

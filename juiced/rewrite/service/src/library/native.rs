//! Native `lemonade` checkpoint vocabulary (`owner/repo:VARIANT`, registry names) resolved onto
//! the library's verified Hugging Face pulls.

use super::*;

/// A pull the library can start: one repository and the files of exactly one variant.
#[derive(Clone, Debug)]
pub struct Selection {
    pub repo: String,
    pub files: Vec<String>,
    pub bytes: Option<u64>,
    pub label: Option<String>,
    /// The engine a checkpoint registers on when the format alone does not pick it.
    pub engine: Option<String>,
    /// Projectors the variant can run with, which a native `mmproj` may name.
    pub projectors: Vec<String>,
}

/// The repository a native model name pulls, and its model file where the repository holds
/// several models.
#[derive(Clone, Debug)]
pub struct Builtin {
    pub repo: String,
    pub file: Option<String>,
}

/// Splits `owner/repo[:VARIANT]`; a bare `owner/repo` selects the recommended variant.
pub fn parse_checkpoint(value: &str) -> Option<(String, Option<String>)> {
    let value = value.trim();
    let (repo, variant) = match value.split_once(':') {
        Some((repo, variant)) => (repo, Some(variant.trim()).filter(|text| !text.is_empty())),
        None => (value, None),
    };
    valid_repo(repo).then(|| (repo.to_owned(), variant.map(str::to_owned)))
}

/// A native registry model served from an original checkpoint (vLLM, ONNX Runtime or
/// TheNoise), which the GGUF catalog does not carry.
#[derive(Clone, Debug)]
pub struct RegistryCheckpoint {
    pub repo: String,
    pub file: Option<String>,
    pub companions: Vec<String>,
    pub engine: crate::engines::catalog::Engine,
}

pub fn registry_checkpoint(name: &str) -> Option<RegistryCheckpoint> {
    let registry: serde_json::Map<String, Value> =
        serde_json::from_str(crate::native_execution::NATIVE_REGISTRY).ok()?;
    let (_, entry) = registry
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(name))?;
    let engine = match entry["recipe"].as_str()? {
        "vllm" => crate::engines::catalog::Engine::Vllm,
        "onnxruntime" => crate::engines::catalog::Engine::OnnxRuntime,
        "thenoise" => crate::engines::catalog::Engine::TheNoise,
        _ => return None,
    };
    let main = entry["checkpoint"]
        .as_str()
        .or_else(|| entry["checkpoints"]["main"].as_str())?;
    let (repo, file) = match main.split_once(':') {
        Some((repo, file)) => (repo, Some(file.to_owned())),
        None => (main, None),
    };
    let companions = entry["checkpoints"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(role, _)| role.as_str() != "main")
        .filter_map(|(_, value)| value.as_str().map(str::to_owned))
        .collect();
    valid_repo(repo).then(|| RegistryCheckpoint {
        repo: repo.to_owned(),
        file,
        companions,
        engine,
    })
}

pub fn builtin(name: &str) -> Option<Builtin> {
    layouts::known().resolve(name).map(|(repo, file)| Builtin {
        repo: repo.to_owned(),
        file: file.map(str::to_owned),
    })
}

/// The full label first (`IQ3_S` is not `IQ3_S-mtp`), then a file path or name, then the
/// quantization token alone when exactly one variant carries it.
fn find_variant<'a>(variants: &'a [quant::Variant], wanted: &str) -> Option<&'a quant::Variant> {
    let label = |variant: &quant::Variant| {
        variant
            .label
            .as_deref()
            .is_some_and(|label| label.eq_ignore_ascii_case(wanted))
    };
    let file = |variant: &quant::Variant| {
        variant.files.iter().any(|file| {
            file.path.eq_ignore_ascii_case(wanted)
                || quant::basename(&file.path).eq_ignore_ascii_case(wanted)
        })
    };
    if let Some(found) = variants
        .iter()
        .find(|variant| label(variant))
        .or_else(|| variants.iter().find(|variant| file(variant)))
    {
        return Some(found);
    }
    let token: Vec<&quant::Variant> = variants
        .iter()
        .filter(|variant| {
            quant::label_for(&variant.primary)
                .is_some_and(|token| token.eq_ignore_ascii_case(wanted))
        })
        .collect();
    match token.as_slice() {
        [only] => Some(only),
        _ => None,
    }
}

impl Library {
    /// A repository's variants, and what its header pass left unread.
    async fn repo_variants(
        &self,
        repo: &str,
    ) -> Result<(Arc<hub::RepoInfo>, Vec<quant::Variant>, super::HeaderPass), ApiError> {
        if self.policy == SourcePolicy::Offline {
            return Err(ArtifactError::Offline.into());
        }
        if let Some(error) = self.hub.blocked() {
            return Err(hub_api_error(error));
        }
        let (info, _) = self
            .hub
            .info(repo, None, false)
            .await
            .map_err(hub_api_error)?;
        let pass = self.opened_headers(None, &info).await;
        let mut variants = resolve::variants(&info.files, &pass.headers, true);
        variants.extend(checkpoint::variants(&info.files, &info.summary));
        let bundles: Vec<_> = layouts::known()
            .sets(repo)
            .iter()
            .filter_map(|set| set.bundle(&info.files))
            .collect();
        variants.splice(0..0, bundles);
        super::mark_engineless(
            repo,
            super::listing::classify_files(
                &info.summary,
                info.files.iter().map(|file| file.path.as_str()),
            ),
            Some(&info.summary),
            &mut variants,
        );
        Ok((info, variants, pass))
    }

    /// Picks the variant a native checkpoint names, else the file a native alias names, else
    /// the host rule's default.
    pub async fn select_checkpoint(
        &self,
        repo: &str,
        variant: Option<&str>,
        alias_file: Option<&str>,
        engine: Option<crate::engines::catalog::Engine>,
    ) -> Result<Selection, ApiError> {
        let (info, mut variants, pass) = self.repo_variants(repo).await?;
        if let Some(wait) = pass.rate_limited {
            return Err(super::rate_limited(wait));
        }
        let settled = pass.note().is_none();
        let kind = engine.and_then(checkpoint::Kind::for_engine);
        variants.retain(|variant| variant.checkpoint == kind);
        let parameters = info.parameters;
        let chosen = match variant.or(alias_file) {
            Some(wanted) if kind.is_some() => variants.iter().find(|variant| {
                find_variant(std::slice::from_ref(variant), wanted).is_some()
                    || variant.primary.eq_ignore_ascii_case(wanted)
            }),
            None if kind.is_some() => variants
                .iter()
                .find(|variant| variant.complete && variant.unsupported.is_none()),
            Some(wanted) => find_variant(&variants, wanted),
            None if !settled => {
                return Err(library_error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "library_headers_unread",
                    "Some of this repository's file headers couldn't be read, so Juiced can't tell which file is the model to pick. Retry, or name a quantization.",
                ));
            }
            None => resolve::default_variant(&variants, self.known_host(), parameters)
                .map(|pick| &variants[pick.index]),
        }
        .ok_or_else(|| {
            if variants
                .iter()
                .any(|variant| variant.unsupported == Some(super::NO_ENGINE))
            {
                return super::no_engine();
            }
            library_error(
                StatusCode::NOT_FOUND,
                "library_file_not_found",
                "The checkpoint names no model file or quantization in this repository.",
            )
        })?;
        if chosen.unsupported == Some(super::NO_ENGINE) {
            return Err(super::no_engine());
        }
        Ok(Selection {
            repo: repo.to_owned(),
            files: chosen.files.iter().map(|file| file.path.clone()).collect(),
            bytes: chosen.bytes(),
            label: chosen.label.clone(),
            engine: chosen
                .checkpoint
                .map(|kind| kind.engine().name().to_owned()),
            projectors: chosen
                .projectors
                .iter()
                .map(|file| file.path.clone())
                .collect(),
        })
    }

    /// The native `GET /pull/variants` body for one repository.
    pub async fn native_variants(&self, repo: &str) -> Result<Value, ApiError> {
        let (info, variants, pass) = self.repo_variants(repo).await?;
        let mut ranked: Vec<&quant::Variant> = variants
            .iter()
            .filter(|variant| {
                variant.complete
                    && variant.unsupported.is_none()
                    && variant.roles.is_empty()
                    && variant.checkpoint.is_none()
            })
            .collect();
        let checkpoints: Vec<&quant::Variant> = variants
            .iter()
            .filter(|variant| {
                variant.complete && variant.unsupported.is_none() && variant.checkpoint.is_some()
            })
            .collect();
        let recipe = match (ranked.is_empty(), checkpoints.first()) {
            (true, Some(first)) => {
                let kind = first.checkpoint.expect("checkpoint variant");
                ranked = checkpoints
                    .iter()
                    .filter(|variant| variant.checkpoint == Some(kind))
                    .copied()
                    .collect();
                kind.engine().recipe()
            }
            _ => "llamacpp",
        };
        let preferred = pass
            .note()
            .is_none()
            .then(|| {
                resolve::default_variant(
                    &ranked
                        .iter()
                        .map(|variant| (*variant).clone())
                        .collect::<Vec<_>>(),
                    self.known_host(),
                    info.parameters,
                )
            })
            .flatten()
            .map(|pick| ranked[pick.index].primary.clone());
        ranked.sort_by(|left, right| {
            (Some(&right.primary) == preferred.as_ref())
                .cmp(&(Some(&left.primary) == preferred.as_ref()))
                .then_with(|| left.model_bytes().cmp(&right.model_bytes()))
                .then_with(|| left.primary.cmp(&right.primary))
        });
        let mmproj_files: Vec<&str> = variants
            .iter()
            .flat_map(|variant| &variant.projectors)
            .map(|file| quant::basename(&file.path))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let lower = repo.to_ascii_lowercase();
        let mut labels = Vec::new();
        if !mmproj_files.is_empty() {
            labels.push("vision");
        }
        if lower.contains("embed") {
            labels.push("embeddings");
        }
        if lower.contains("rerank") {
            labels.push("reranking");
        }
        let variants: Vec<Value> = ranked
            .into_iter()
            .take(5)
            .map(|variant| {
                json!({
                    "name": variant.label.clone().unwrap_or_else(|| quant::basename(&variant.primary).trim_end_matches(".gguf").to_owned()),
                    "primary_file": variant.primary,
                    "files": variant.files.iter().map(|file| file.path.as_str()).collect::<Vec<_>>(),
                    "sharded": variant.parts > 1,
                    "size_bytes": variant.bytes(),
                })
            })
            .collect();
        Ok(json!({
            "checkpoint": repo,
            "recipe": recipe,
            "suggested_name": repo.split_once('/').map_or(repo, |(_, name)| name),
            "suggested_labels": labels,
            "mmproj_files": mmproj_files,
            "variants": variants,
        }))
    }
}

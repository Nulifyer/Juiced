use super::{Manager, ModelView, Worker};
use crate::{
    config::{Operation, Policy, Provider},
    model_discovery::{
        ContextPlan, EngineFacts, LaunchFacts, LevelSource, TemplateFacts, context_plan,
        default_choice, engine_facts, nearest_choice, template_facts, thinking_choices,
    },
};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, SystemTime},
};

const PROPS_LIMIT: usize = 1024 * 1024;
const FILE_CACHE_ENTRIES: usize = 512;

#[derive(Clone, Debug, Default)]
struct FileFacts {
    architecture: Option<String>,
    basename: Option<String>,
    size_label: Option<String>,
    trained: Option<u64>,
    embedding: Option<u64>,
    template: Option<TemplateFacts>,
}

type EngineEntry = (u64, u32, Arc<EngineFacts>);
type FileKey = (PathBuf, u64, Option<SystemTime>);

fn file_cache() -> &'static Mutex<HashMap<FileKey, Arc<FileFacts>>> {
    static CACHE: OnceLock<Mutex<HashMap<FileKey, Arc<FileFacts>>>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

/// Keyed by model, worker generation and pid; a worker's engine facts never change while it runs.
fn engine_cache() -> &'static Mutex<HashMap<String, EngineEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<String, EngineEntry>>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

fn cached_file_facts(path: &Path) -> Option<Arc<FileFacts>> {
    let metadata = std::fs::metadata(path).ok()?;
    let key = (path.to_owned(), metadata.len(), metadata.modified().ok());
    file_cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(&key)
        .cloned()
}

pub(super) fn recipe_languages(path: &Path) -> Vec<String> {
    read_file_facts(path)
        .and_then(|file| {
            crate::engines::recipes::speech(crate::engines::recipes::Names {
                basename: file.basename.as_deref(),
                architecture: file.architecture.as_deref(),
            })
        })
        .map(|speech| speech.languages.clone())
        .unwrap_or_default()
}

/// The parts of a recipe that apply per request, without those the operator chose at launch.
#[derive(Default)]
pub(crate) struct RequestRecipe {
    pub thinking: Option<&'static crate::engines::recipes::Thinking>,
    pub sampling: Option<&'static crate::engines::recipes::Sampling>,
    /// The thinking switch in the saved launch arguments.
    pub launched: Option<&'static str>,
}

impl RequestRecipe {
    fn read(spec: &crate::config::ModelSpec, file: &FileFacts) -> Self {
        use crate::engines::recipes;
        let profile = &spec.execution_profile;
        if !spec.juiced_defaults
            || profile.native_model_id().is_some()
            || !spec.operations.contains(&Operation::Chat)
        {
            return Self::default();
        }
        let Ok((template, _)) = profile.resolved_arguments() else {
            return Self::default();
        };
        let saved = template.arguments();
        let names = recipes::Names {
            basename: file.basename.as_deref(),
            architecture: file.architecture.as_deref(),
        };
        let launched = LaunchFacts::read(saved).thinking;
        let levelled = launched.is_some()
            || saved
                .iter()
                .any(|argument| argument.contains("reasoning_effort"));
        Self {
            thinking: recipes::thinking(names).filter(|_| !levelled),
            sampling: recipes::sampling(names)
                .filter(|_| !crate::engines::memory::sets_sampler(saved)),
            launched,
        }
    }
}

fn read_file_facts(path: &Path) -> Option<Arc<FileFacts>> {
    let metadata = std::fs::metadata(path).ok()?;
    let key = (path.to_owned(), metadata.len(), metadata.modified().ok());
    if let Some(facts) = file_cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(&key)
    {
        return Some(facts.clone());
    }
    let mut file = std::fs::File::open(path).ok()?;
    let summary = crate::profiles::read_gguf_summary(&mut file).ok()?;
    let facts = Arc::new(FileFacts {
        architecture: summary.architecture,
        basename: summary.basename,
        size_label: summary.size_label,
        trained: summary.training_context_tokens,
        embedding: summary.embedding_length,
        template: summary
            .chat_template
            .filter(|template| !template.is_empty())
            .map(|template| template_facts(&template)),
    });
    let mut cache = file_cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if cache.len() >= FILE_CACHE_ENTRIES {
        cache.clear();
    }
    cache.insert(key, facts.clone());
    Some(facts)
}

struct RunningFacts {
    base: String,
    pid: u32,
    generation: u64,
    args: Vec<String>,
}

pub(crate) struct Discovered {
    pub view: ModelView,
    pub fields: Map<String, Value>,
    pub device: &'static str,
}

impl Discovered {
    /// The catalog entry: the supervisor view plus the native-compatible discovery fields.
    pub fn entry(&self) -> Value {
        let mut entry = serde_json::to_value(&self.view).unwrap_or_else(|_| json!({}));
        if let Some(object) = entry.as_object_mut() {
            object.extend(self.fields.clone());
        }
        entry
    }

    /// An OpenAI model-list entry with the native discovery fields.
    pub fn openai(&self, id: &str, alias_of: Option<&str>) -> Value {
        let mut entry = json!({"id": id, "object": "model", "created": 0,
            "owned_by": if alias_of.is_some() { "juiced-alias" } else { "juiced" },
            "downloaded": self.view.downloaded, "loaded": self.view.loaded,
            "policy": self.view.policy, "operations": self.view.operations, "vision": self.view.vision});
        if let Some(target) = alias_of {
            entry["aliased_to"] = json!(target);
        }
        if let Some(object) = entry.as_object_mut() {
            object.extend(self.fields.clone());
        }
        entry
    }

    /// The entry of an alias. One that holds its requests to a level leaves a client no choice.
    pub fn alias(&self, alias: &str, held: Option<&str>) -> Value {
        let mut entry = self.openai(alias, Some(&self.view.id));
        if let Some(level) = held {
            hold_thinking(&mut entry["thinking"], level);
        }
        entry
    }

    pub fn chat(&self) -> bool {
        self.view.operations.contains(&Operation::Chat)
    }

    /// The fields whose change matters to a client caching the model list.
    fn fingerprint(&self) -> Value {
        json!([
            self.view.id,
            self.view.policy,
            self.view.revision,
            self.view.downloaded,
            self.view.loaded,
            self.view.state,
            self.view.operations,
            self.view.vision,
            self.view.max_inflight,
            self.fields.get("context"),
            self.fields.get("thinking"),
            self.fields.get("default_language"),
            self.fields.get("tool_calls"),
            self.fields.get("max_output_tokens")
        ])
    }
}

pub(crate) fn revision(
    models: &[Discovered],
    aliases: &[(String, String, Option<String>)],
) -> String {
    let mut hash = Sha256::new();
    for model in models {
        hash.update(model.fingerprint().to_string().as_bytes());
        hash.update(b"\n");
    }
    for (alias, target, thinking) in aliases {
        hash.update(format!("alias {alias} {target} {thinking:?}\n").as_bytes());
    }
    let digest = hash.finalize();
    digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(crate) fn recipe(provider: Provider) -> Option<&'static str> {
    match provider {
        Provider::ExternalHttp => None,
        Provider::LlamaCpp => Some("llamacpp"),
        Provider::IkLlamaCpp => Some("ik-llamacpp"),
        Provider::WhisperCpp => Some("whispercpp"),
        Provider::StableDiffusionCpp => Some("sd-cpp"),
        Provider::Kokoros => Some("kokoro"),
        Provider::Parakeet => Some("parakeet"),
        Provider::Moonshine => Some("moonshine"),
        Provider::Asr4all => Some("asr4all"),
        Provider::FastFlowLm => Some("flm"),
        Provider::Vllm => Some("vllm"),
        Provider::Ds4 => Some("ds4"),
        Provider::MistralRs => Some("mistralrs"),
        Provider::Strata => Some("strata"),
        Provider::ExLlamaV3 => Some("exllamav3"),
        Provider::Sglang => Some("sglang"),
        Provider::KTransformers => Some("ktransformers"),
        Provider::OnnxRuntime => Some("onnxruntime"),
        Provider::AceStep => Some("acestep"),
        Provider::ThinkSound => Some("thinksound"),
        Provider::Trellis => Some("trellis"),
        Provider::OpenMoss => Some("openmoss"),
        Provider::TheNoise => Some("thenoise"),
    }
}

/// Native `ModelType` names, used by `/health` and the `service` filter of `/v1/models`.
pub(crate) fn model_type(operations: &[Operation]) -> &'static str {
    if operations.iter().any(|operation| {
        matches!(
            operation,
            Operation::Chat | Operation::Completion | Operation::Responses
        )
    }) {
        "llm"
    } else if operations.contains(&Operation::Embeddings) {
        "embedding"
    } else if operations.contains(&Operation::Rerank) {
        "reranking"
    } else if operations.contains(&Operation::Transcription) {
        "transcription"
    } else if operations.contains(&Operation::Speech) {
        "tts"
    } else if operations.contains(&Operation::ImageGeneration) {
        "image"
    } else if operations.contains(&Operation::VideoGeneration) {
        "video"
    } else if operations.contains(&Operation::AudioGeneration) {
        "audio-generation"
    } else if operations.contains(&Operation::Model3dGeneration) {
        "mesh"
    } else {
        "unknown"
    }
}

fn device(worker: &Worker) -> &'static str {
    let profile = &worker.spec.execution_profile;
    if profile.adapter == Provider::FastFlowLm {
        return "npu";
    }
    match super::fit::bundle_gpu(profile.runtime_bundle()) {
        Some(true) => "gpu",
        Some(false) => "cpu",
        None => "unknown",
    }
}

fn text_model(operations: &[Operation]) -> bool {
    matches!(model_type(operations), "llm" | "embedding")
}

fn support(supported: Option<bool>, source: Option<&str>, reason: Option<&str>) -> Value {
    json!({"supported": supported, "source": source, "reason": reason})
}

impl Manager {
    async fn engine_props(&self, base: &str) -> Option<Value> {
        let mut response = self
            .client
            .get(format!("{base}/props"))
            .timeout(Duration::from_millis(500))
            .send()
            .await
            .ok()
            .filter(|response| response.status().is_success())?;
        let mut bytes = Vec::with_capacity(16 * 1024);
        while let Some(chunk) = response.chunk().await.ok()? {
            if bytes.len() + chunk.len() > PROPS_LIMIT {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes).ok()
    }

    async fn engine_facts_for(
        &self,
        id: &str,
        base: &str,
        pid: u32,
        worker_generation: u64,
    ) -> Option<Arc<EngineFacts>> {
        if let Some((generation, cached_pid, facts)) = engine_cache()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(id)
            && *generation == worker_generation
            && *cached_pid == pid
        {
            return Some(facts.clone());
        }
        let facts = Arc::new(engine_facts(&self.engine_props(base).await?));
        if facts.per_request.is_some() {
            engine_cache()
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .insert(id.to_owned(), (worker_generation, pid, facts.clone()));
        }
        Some(facts)
    }

    /// What the llama-server worker serving `lease` reports on `/props`, read once per worker
    /// generation. It takes no worker lock, so a request that is loading or starting beside this
    /// one cannot hide the answer.
    pub(crate) async fn lease_facts(
        &self,
        lease: &super::RequestLease,
        base: &str,
    ) -> Option<Arc<EngineFacts>> {
        if !lease.adapter().llama_server() {
            return None;
        }
        let facts = self
            .engine_facts_for(lease.model_id(), base, lease.pid?, lease.generation)
            .await?;
        if let Some(levels) = &facts.effort_levels {
            let spec = &lease.worker.spec;
            if let Some(file) = self.lease_file(spec).await {
                self.remember_levels(spec, &spec_launch(spec), &file, levels);
            }
        }
        Some(facts)
    }

    async fn lease_file(&self, spec: &crate::config::ModelSpec) -> Option<Arc<FileFacts>> {
        let path = spec.model_file.clone();
        match cached_file_facts(&path) {
            Some(facts) => Some(facts),
            None => tokio::task::spawn_blocking(move || read_file_facts(&path))
                .await
                .ok()
                .flatten(),
        }
    }

    fn remember_levels(
        &self,
        spec: &crate::config::ModelSpec,
        launch: &LaunchFacts,
        file: &FileFacts,
        levels: &[String],
    ) {
        self.thinking_levels.store(
            self.config_root.as_ref(),
            &levels_key(spec, launch, file),
            levels,
        );
    }

    /// What the model's recipe adds to one of this lease's chat requests.
    pub(crate) async fn lease_recipe(&self, lease: &super::RequestLease) -> RequestRecipe {
        let spec = &lease.worker.spec;
        if !spec.execution_profile.adapter.llama_server() {
            return RequestRecipe::default();
        }
        self.lease_file(spec)
            .await
            .map_or_else(RequestRecipe::default, |file| {
                RequestRecipe::read(spec, &file)
            })
    }

    fn running_facts(worker: &Worker) -> Option<RunningFacts> {
        let state = worker.state.try_lock().ok()?;
        let run = state.running.as_ref()?;
        Some(RunningFacts {
            base: run.base.clone(),
            pid: run.child.id()?,
            generation: run.child.generation(),
            args: run.plan.arguments().to_vec(),
        })
    }

    /// Discovery facts for every registered model. `probe` allows reading GGUF headers and
    /// asking loaded engines; without it only cached facts are used.
    pub(crate) async fn discovered(&self, probe: bool) -> Vec<Discovered> {
        let views = self.catalog().await;
        let tasks = views.into_iter().map(|view| async move {
            let worker = self.worker(&view.id).ok();
            let (fields, device) = match worker {
                Some(worker) => (
                    self.discovery_fields(&view, &worker, probe).await,
                    device(&worker),
                ),
                None => (Map::new(), "unknown"),
            };
            Discovered {
                view,
                fields,
                device,
            }
        });
        futures_util::future::join_all(tasks).await
    }

    /// What Ollama clients show for a model's files: bytes on disk, modification time, a digest
    /// and the quantization and size labels. The digest is the verified SHA-256 when Juiced
    /// holds one, else a hash of the file's identity, so it still changes with the file.
    pub(crate) fn weight_facts(&self, id: &str) -> Value {
        let Ok(worker) = self.worker(id) else {
            return json!({});
        };
        let spec = &worker.spec;
        let metadata = std::fs::metadata(&spec.model_file).ok();
        let modified = metadata
            .as_ref()
            .and_then(|metadata| metadata.modified().ok());
        let companions: u64 = spec
            .companions
            .iter()
            .filter_map(|companion| std::fs::metadata(&companion.path).ok())
            .map(|metadata| metadata.len())
            .sum();
        let bytes = metadata
            .as_ref()
            .map(|metadata| metadata.len().saturating_add(companions));
        let size_label = metadata.as_ref().and_then(|metadata| {
            file_cache()
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .get(&(spec.model_file.clone(), metadata.len(), modified))
                .and_then(|facts| facts.size_label.clone())
        });
        let file_name = spec
            .model_file
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let stem = file_name
            .rsplit_once('.')
            .map_or(file_name, |(stem, _)| stem);
        let quantization = crate::variants::classify(stem)
            .quant
            .or_else(|| crate::variants::classify(&spec.id).quant);
        let extension = spec
            .model_file
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase);
        let sha256 = worker
            ._artifact
            .as_ref()
            .map(|artifact| artifact.artifact().sha256.clone())
            .filter(|digest| digest.len() == 64);
        let modified_ms = modified
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|elapsed| elapsed.as_millis() as u64);
        let digest = sha256.clone().unwrap_or_else(|| {
            let identity = format!(
                "{}\0{}\0{:?}\0{:?}",
                spec.id,
                spec.model_file.display(),
                bytes,
                modified_ms
            );
            Sha256::digest(identity.as_bytes())
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect()
        });
        json!({
            "bytes": bytes, "modified_unix_ms": modified_ms, "digest": digest,
            "verified_digest": sha256.is_some(), "format": extension,
            "quantization": quantization, "size_label": size_label,
        })
    }

    pub(crate) async fn discovered_model(&self, id: &str) -> Option<Discovered> {
        let view = self
            .catalog()
            .await
            .into_iter()
            .find(|view| view.id == id)?;
        let worker = self.worker(id).ok()?;
        let fields = self.discovery_fields(&view, &worker, true).await;
        Some(Discovered {
            view,
            fields,
            device: device(&worker),
        })
    }

    async fn discovery_fields(
        &self,
        view: &ModelView,
        worker: &Arc<Worker>,
        probe: bool,
    ) -> Map<String, Value> {
        let profile = &worker.spec.execution_profile;
        let llama = profile.adapter.llama_server();
        let configured_args = profile
            .resolved_arguments()
            .ok()
            .map(|(template, _)| template.arguments().to_vec())
            .unwrap_or_default();
        let running = view.loaded.then(|| Self::running_facts(worker)).flatten();
        let file = if llama && view.downloaded {
            let path = worker.spec.model_file.clone();
            match cached_file_facts(&path) {
                Some(facts) => Some(facts),
                None if probe => tokio::task::spawn_blocking(move || read_file_facts(&path))
                    .await
                    .ok()
                    .flatten(),
                None => None,
            }
        } else {
            None
        };
        let engine = match &running {
            Some(running) if llama && probe => {
                self.engine_facts_for(&view.id, &running.base, running.pid, running.generation)
                    .await
            }
            Some(running) if llama => engine_cache()
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .get(&view.id)
                .filter(|(generation, pid, _)| {
                    *generation == running.generation && *pid == running.pid
                })
                .map(|(_, _, facts)| facts.clone()),
            _ => None,
        };
        let trained = file.as_ref().and_then(|facts| facts.trained);
        let configured = LaunchFacts::read(&configured_args);
        let applied = running
            .as_ref()
            .map(|running| LaunchFacts::read(&running.args));
        let text = text_model(&view.operations);
        let chat = view.operations.contains(&Operation::Chat);
        let mut fields = Map::new();
        fields.insert(
            "discovery_schema_version".into(),
            json!(crate::model_discovery::SCHEMA_VERSION),
        );
        fields.insert("recipe".into(), json!(recipe(profile.adapter)));
        fields.insert(
            "engine".into(),
            json!(
                crate::engines::catalog::Engine::all()
                    .find(|engine| engine.provider() == profile.adapter)
                    .map(crate::engines::catalog::Engine::name)
            ),
        );
        let context = context_view(
            llama && text,
            trained,
            &configured,
            applied.as_ref(),
            engine.as_deref(),
            running.as_ref(),
        );
        let per_request = context["per_request_tokens"].clone();
        if !per_request.is_null() {
            fields.insert("context_length".into(), per_request.clone());
        }
        if let Some(trained) = trained.filter(|_| text) {
            fields.insert("max_context_window".into(), json!(trained));
        }
        let launch = applied.as_ref().unwrap_or(&configured);
        if let Some(predict) = launch.predict.filter(|_| llama && chat) {
            fields.insert("max_output_tokens".into(), json!(predict));
            fields.insert("max_completion_tokens".into(), json!(predict));
        }
        if let Some(size) = file
            .as_ref()
            .and_then(|facts| facts.embedding)
            .filter(|_| view.operations.contains(&Operation::Embeddings) && !chat)
        {
            fields.insert("embedding_dimensions".into(), json!(size));
        }
        let defaults = self.request_defaults(&view.id);
        let (thinking, tools) = if !chat {
            (
                support(Some(false), Some("operations"), None),
                support(Some(false), Some("operations"), None),
            )
        } else if !llama {
            (
                support(None, None, Some("provider_unobserved")),
                support(None, None, Some("provider_unobserved")),
            )
        } else {
            let reported = engine
                .as_ref()
                .and_then(|engine| engine.effort_levels.clone());
            let levels = match (reported, &file) {
                (Some(levels), file) => {
                    if let Some(file) = file {
                        self.remember_levels(&worker.spec, launch, file, &levels);
                    }
                    Some((levels, LevelSource::Engine))
                }
                (None, Some(file)) => self
                    .thinking_levels
                    .get(&levels_key(&worker.spec, launch, file))
                    .map(|levels| (levels, LevelSource::Remembered)),
                (None, None) => None,
            };
            let recipe = file
                .as_ref()
                .and_then(|file| RequestRecipe::read(&worker.spec, file).thinking);
            let (mut thinking, tools) = chat_support(
                file.as_deref(),
                launch,
                engine.as_deref(),
                view.downloaded,
                levels,
                defaults
                    .thinking
                    .as_deref()
                    .or(recipe.map(|recipe| recipe.level.as_str())),
            );
            thinking["default_level"] = json!(defaults.thinking);
            if let Some(recipe) = recipe {
                thinking["recipe"] = json!(recipe);
            }
            (thinking, tools)
        };
        if let Some(language) = defaults.language {
            fields.insert("default_language".into(), json!(language));
        }
        if let Some(voice) = defaults.voice {
            fields.insert("default_voice".into(), json!(voice));
        }
        if !defaults.voices.is_empty() {
            fields.insert("saved_voices".into(), json!(defaults.voices));
        }
        if let Some(speech) = file
            .as_ref()
            .filter(|_| view.operations.contains(&Operation::Transcription))
            .and_then(|file| {
                crate::engines::recipes::speech(crate::engines::recipes::Names {
                    basename: file.basename.as_deref(),
                    architecture: file.architecture.as_deref(),
                })
            })
        {
            fields.insert("speech".into(), json!(speech));
        }
        let mut labels = Vec::new();
        for (operation, label) in [
            (Operation::Chat, "chat"),
            (Operation::Embeddings, "embeddings"),
            (Operation::Rerank, "reranking"),
            (Operation::Transcription, "transcription"),
            (Operation::Speech, "tts"),
            (Operation::ImageGeneration, "image"),
            (Operation::VideoGeneration, "video"),
            (Operation::AudioGeneration, "audio-generation"),
            (Operation::Model3dGeneration, "3d"),
        ] {
            if view.operations.contains(&operation) {
                labels.push(label);
            }
        }
        if view.vision {
            labels.push("vision");
        }
        if thinking["supported"] == true {
            labels.push("reasoning");
        }
        if tools["supported"] == true {
            labels.push("tool-calling");
        }
        let declared = |value: &Value| match value["supported"].as_bool() {
            Some(true) => json!("declared"),
            Some(false) => json!(false),
            None => Value::Null,
        };
        let operations: Vec<Value> = view
            .operations
            .iter()
            .map(|operation| json!({"id": operation.path().replace('/', "."), "support": "declared", "source": "juiced_registration", "streaming": null, "conformance": "not_recorded"}))
            .collect();
        fields.insert(
            "capability_contract".into(),
            json!({
                "schema_version": 1, "model": view.id,
                "artifact": {"architecture": file.as_ref().and_then(|facts| facts.architecture.clone()), "downloaded": view.downloaded},
                "execution": {"recipe": recipe(profile.adapter), "worker_loaded": view.loaded, "settings_pending": context["settings_pending"]},
                "runtime_service": true, "operations": operations,
                "limits": {"context_tokens": context["advertised_tokens"], "context_scope": context["advertised_source"],
                    "concurrent_requests": view.max_inflight, "observed_slots": context["observed_slots"],
                    "per_request_context_tokens": per_request},
                "context": context,
                "features": {"tools": declared(&tools), "vision": if view.vision { json!("declared") } else { json!(false) }, "reasoning": declared(&thinking)},
            }),
        );
        fields.insert("labels".into(), json!(labels));
        fields.insert("context".into(), context);
        fields.insert("thinking".into(), thinking);
        fields.insert("tool_calls".into(), tools);
        fields
    }
}

fn context_view(
    text: bool,
    trained: Option<u64>,
    configured: &LaunchFacts,
    applied: Option<&LaunchFacts>,
    engine: Option<&EngineFacts>,
    running: Option<&RunningFacts>,
) -> Value {
    if !text {
        return json!({"schema_version": 1, "declared_tokens": null, "declared_source": null,
            "configured_tokens": null, "configured_automatic": false, "configured_slots": null, "kv_unified": null,
            "applied_tokens": null, "observed_per_request_tokens": null, "observed_slots": null,
            "observed_source": null, "worker_generation": null, "settings_pending": false,
            "advertised_tokens": null, "advertised_source": "unknown",
            "per_request_tokens": null, "per_request_source": null});
    }
    let configured_plan = context_plan(configured, trained);
    let applied_plan = applied.map(|applied| context_plan(applied, trained));
    let observed = engine.and_then(|engine| engine.per_request);
    let (per_request, per_request_source, advertised_source) = match (observed, &applied_plan) {
        (Some(tokens), _) => (Some(tokens), Some("observed"), "runtime_observation"),
        (
            None,
            Some(ContextPlan {
                per_request: Some(tokens),
                automatic,
                ..
            }),
        ) => (
            Some(*tokens),
            Some(if *automatic { "declared" } else { "applied" }),
            if *automatic {
                "model_metadata"
            } else {
                "applied_options"
            },
        ),
        _ => match configured_plan.per_request {
            Some(tokens) if configured_plan.automatic => {
                (Some(tokens), Some("declared"), "model_metadata")
            }
            Some(tokens) => (Some(tokens), Some("configured"), "configured_options"),
            None => (None, None, "unknown"),
        },
    };
    let plan = applied_plan.as_ref().unwrap_or(&configured_plan);
    json!({
        "schema_version": 1,
        "declared_tokens": trained, "declared_source": trained.map(|_| "model_metadata"),
        "configured_tokens": configured.context, "configured_automatic": configured_plan.automatic,
        "configured_slots": configured_plan.slots, "kv_unified": plan.unified,
        "applied_tokens": applied.and_then(|applied| applied.context),
        "observed_per_request_tokens": observed,
        "observed_slots": engine.and_then(|engine| engine.slots),
        "observed_source": observed.map(|_| "llamacpp:/props"),
        "worker_generation": running.map(|running| running.generation),
        "settings_pending": applied.is_some_and(|applied| applied.context != configured.context || applied.slots != configured.slots || applied.kv_unified != configured.kv_unified),
        "advertised_tokens": per_request, "advertised_source": advertised_source,
        "per_request_tokens": per_request, "per_request_source": per_request_source,
    })
}

fn spec_launch(spec: &crate::config::ModelSpec) -> LaunchFacts {
    spec.execution_profile
        .resolved_arguments()
        .map(|(template, _)| LaunchFacts::read(template.arguments()))
        .unwrap_or_default()
}

fn levels_key(spec: &crate::config::ModelSpec, launch: &LaunchFacts, file: &FileFacts) -> String {
    let template = file.template.as_ref().map(|facts| facts.digest.as_str());
    super::thinking_levels::key(spec, launch, template)
}

fn hold_thinking(thinking: &mut Value, level: &str) {
    let Some(choices) = thinking["choices"].as_array() else {
        return;
    };
    let listed: Vec<String> = choices
        .iter()
        .filter_map(|choice| choice["value"].as_str().map(str::to_owned))
        .collect();
    thinking["default_choice"] = json!(nearest_choice(&listed, level));
    thinking["choices"] = json!([]);
}

/// `reported` is what an engine said of this template, now or before. `saved` is the level Juiced
/// adds to a request that says nothing about thinking.
fn chat_support(
    file: Option<&FileFacts>,
    launch: &LaunchFacts,
    engine: Option<&EngineFacts>,
    downloaded: bool,
    reported: Option<(Vec<String>, LevelSource)>,
    saved: Option<&str>,
) -> (Value, Value) {
    let no_levels = |mut value: Value, reason: Option<&str>| {
        let known = value["supported"] == false;
        for (field, content) in [
            ("effort_levels", known.then(|| json!([]))),
            ("effort_levels_source", None),
            ("choices", known.then(|| json!([]))),
            ("default_choice", None),
        ] {
            value[field] = content.unwrap_or(Value::Null);
        }
        if !known {
            value["effort_levels_reason"] = json!(reason);
        }
        value
    };
    let thinking_view = |facts: &TemplateFacts, source: &str| {
        let levels = reported.clone().or_else(|| {
            facts
                .effort_levels
                .clone()
                .map(|levels| (levels, LevelSource::Template))
        });
        let mut value = if facts.thinking {
            support(Some(true), Some(source), None)
        } else if facts.renders_reasoning {
            support(None, Some(source), Some("template_renders_reasoning_only"))
        } else {
            support(Some(false), Some(source), None)
        };
        let control = facts.thinking.then_some(facts.thinking_control).flatten();
        value["request_control"] = json!(control);
        value["request_values"] = match control {
            Some("chat_template_kwargs.enable_thinking") => json!([false, true]),
            Some(_) => json!(
                levels
                    .as_ref()
                    .map(|(levels, _)| levels)
                    .filter(|levels| !levels.is_empty())
            ),
            None => Value::Null,
        };
        if !facts.thinking {
            value["request_values"] = Value::Null;
            return no_levels(value, None);
        }
        value["effort_levels"] = json!(levels.as_ref().map(|(levels, _)| levels));
        value["effort_levels_source"] = json!(levels.as_ref().map(|(_, source)| source.name()));
        if levels.is_none() {
            value["effort_levels_reason"] = json!("never_loaded");
        }
        let known = levels.map(|(levels, _)| levels).unwrap_or_default();
        value["choices"] = json!(thinking_choices(facts, &known));
        value["default_choice"] = json!(default_choice(facts, &known, launch, saved));
        // llama-server enables thinking unless a request or launch setting turns it off.
        let engine_default = match control {
            Some("chat_template_kwargs.enable_thinking") => Some("on"),
            _ if facts.opens_reasoning => Some("on"),
            _ => None,
        };
        value["default"] = json!(
            facts
                .thinking
                .then(|| launch.thinking.or(engine_default))
                .flatten()
        );
        value
    };
    if !launch.jinja {
        let reason = Some("jinja_disabled");
        return (
            no_levels(support(Some(false), Some("launch_arguments"), reason), None),
            support(Some(false), Some("launch_arguments"), reason),
        );
    }
    if let Some(engine) = engine
        && let Some(template) = &engine.template
    {
        let tools = support(
            engine.tools,
            Some(if engine.tools.is_some() {
                "engine_template_caps"
            } else {
                "engine_chat_template"
            }),
            None,
        );
        return (thinking_view(template, "engine_chat_template"), tools);
    }
    let template = if launch.template_override {
        match launch.inline_template.as_deref() {
            Some(inline) => Some((template_facts(inline), "launch_chat_template")),
            None => {
                let reason = Some("chat_template_overridden");
                return (
                    no_levels(support(None, None, reason), reason),
                    support(None, None, reason),
                );
            }
        }
    } else {
        file.and_then(|facts| facts.template.clone())
            .map(|facts| (facts, "gguf_chat_template"))
    };
    match template {
        Some((facts, source)) => {
            let tools = support(Some(facts.tools), Some(source), None);
            (thinking_view(&facts, source), tools)
        }
        None => {
            let reason = Some(match file {
                Some(_) => "no_chat_template",
                None if downloaded => "metadata_unreadable",
                None => "weights_missing",
            });
            (
                no_levels(support(None, None, reason), reason),
                support(None, None, reason),
            )
        }
    }
}

pub(crate) fn loaded_entry(model: &Discovered) -> Value {
    let view = &model.view;
    let context = model.fields.get("context");
    json!({
        "model_name": view.id, "type": model_type(&view.operations),
        "recipe": model.fields.get("recipe"),
        "recipe_options": {"ctx_size": context.and_then(|context| context.get("applied_tokens").cloned())},
        "device": model.device,
        "status": if view.active_requests > 0 { "busy" } else { "ready" },
        "loaded": true, "backend_alive": true, "cleanup_pending": false,
        "is_busy": view.active_requests > 0, "pinned": view.policy == Policy::Hot,
        "pid": view.pid, "worker_generation": context.and_then(|context| context.get("worker_generation").cloned()),
        "last_use": view.residency.as_ref().and_then(|residency| residency.last_used_unix_ms),
        "max_context_window": model.fields.get("max_context_window"),
        "context_length": model.fields.get("context_length"),
        "context_observation": context.map(|context| json!({"per_request_tokens": context["observed_per_request_tokens"], "slots": context["observed_slots"], "source": context["observed_source"]})),
    })
}

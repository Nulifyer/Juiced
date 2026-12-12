use super::*;
use crate::library::{LocalInventory, LocalInventoryFile, LocalStorage, RemovalPull, RemovalTouch};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const MAXIMUM_MODELS: usize = 64;
/// How long a removal waits for a disabled model's running requests to finish.
const DRAIN: Duration = Duration::from_secs(30);
const DRAIN_POLL: Duration = Duration::from_millis(50);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelRemoval {
    pub model: String,
    pub expected_revision: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelsRemoval {
    pub models: Vec<ModelRemoval>,
}

/// One model, answered with an error when it can't be removed, or several, answered per model.
#[derive(Deserialize)]
#[serde(untagged)]
pub enum RemovalRequest {
    One(ModelRemoval),
    Many(ModelsRemoval),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemovalPreview {
    pub models: Vec<String>,
}

type Refusal = (&'static str, String);

fn refusal_view(refusal: Option<&Refusal>) -> Value {
    refusal.map_or(
        Value::Null,
        |(code, message)| json!({"code": code, "message": message}),
    )
}

struct Kept<'a> {
    file: &'a LocalInventoryFile,
    reason: &'static str,
    others: Vec<String>,
}

struct Plan<'a> {
    deletes: Vec<&'a LocalInventoryFile>,
    keeps: Vec<Kept<'a>>,
    refusals: BTreeMap<String, Refusal>,
}

fn folder(file: &LocalInventoryFile) -> String {
    file.location
        .parent()
        .unwrap_or(&file.location)
        .display()
        .to_string()
}

fn digest(file: &LocalInventoryFile) -> Option<&str> {
    file.digest.as_deref().or(file.artifact.as_deref())
}

/// What removing `models` together does to each file they use. Files a model outside the set
/// uses stay, and so does a file linked from outside Juiced's storage, which nothing would
/// find again. A file Juiced would find again but cannot delete refuses the models that use
/// it: they would come straight back.
fn plan<'a>(inventory: &'a LocalInventory, models: &BTreeSet<String>) -> Plan<'a> {
    let mut plan = Plan {
        deletes: Vec::new(),
        keeps: Vec::new(),
        refusals: BTreeMap::new(),
    };
    let owned: Vec<&std::path::Path> = inventory
        .hubs
        .iter()
        .filter(|hub| hub.owned)
        .map(|hub| hub.path.as_path())
        .collect();
    for file in inventory.groups.iter().flat_map(|group| &group.files) {
        let users: Vec<&String> = file
            .used_by
            .iter()
            .filter(|user| models.contains(*user))
            .collect();
        if users.is_empty() {
            continue;
        }
        let others: Vec<String> = file
            .used_by
            .iter()
            .filter(|user| !models.contains(*user))
            .cloned()
            .collect();
        if !others.is_empty() {
            plan.keeps.push(Kept {
                file,
                reason: "shared",
                others,
            });
            continue;
        }
        if file.storage == LocalStorage::Local {
            plan.keeps.push(Kept {
                file,
                reason: "linked",
                others,
            });
            continue;
        }
        let refusal = if file.read_only {
            Some((
                "model_files_read_only",
                format!(
                    "{} is in a read-only folder ({}), so Juiced can't delete it. Set the model to Disabled to keep it out of use.",
                    file.name,
                    folder(file)
                ),
            ))
        } else if file.storage == LocalStorage::HuggingfaceCache
            && !owned.iter().any(|hub| file.location.starts_with(hub))
        {
            Some((
                "model_files_not_owned",
                format!(
                    "{} is in a Hugging Face cache outside Juiced's data folder ({}), so Juiced won't delete it. Delete it there, or set the model to Disabled.",
                    file.name,
                    folder(file)
                ),
            ))
        } else {
            None
        };
        match refusal {
            Some(refusal) => {
                for user in users {
                    plan.refusals
                        .entry(user.clone())
                        .or_insert_with(|| refusal.clone());
                }
            }
            None => plan.deletes.push(file),
        }
    }
    plan
}

struct Resolved<'a> {
    plan: Plan<'a>,
    removing: BTreeSet<String>,
    pulls: Vec<RemovalPull>,
}

/// Narrows `removing` to the models that can go: a refused model keeps its files, which may
/// make a file it shares a kept one, so the plan is made again until nothing more is refused.
fn resolve<'a>(
    inventory: &'a LocalInventory,
    mut removing: BTreeSet<String>,
    refusals: &mut BTreeMap<String, Refusal>,
    downloads: impl Fn(&BTreeSet<String>, &BTreeSet<String>) -> Vec<RemovalPull>,
) -> Resolved<'a> {
    loop {
        let mut plan = plan(inventory, &removing);
        let digests: BTreeMap<&str, &LocalInventoryFile> = plan
            .deletes
            .iter()
            .filter_map(|file| digest(file).map(|digest| (digest, *file)))
            .collect();
        let pulls = downloads(
            &removing,
            &digests.keys().map(|digest| (*digest).to_owned()).collect(),
        );
        for pull in &pulls {
            let RemovalTouch::Fetching(fetched) = &pull.touch else {
                continue;
            };
            let Some(file) = digests.get(fetched.as_str()) else {
                continue;
            };
            let message = format!(
                "{} is part of a download in progress ({}). Cancel that download under Downloads, or wait for it to finish.",
                file.name, pull.name
            );
            for user in file.used_by.iter().filter(|user| removing.contains(*user)) {
                plan.refusals
                    .entry(user.clone())
                    .or_insert_with(|| ("model_files_downloading", message.clone()));
            }
        }
        if plan.refusals.is_empty() {
            return Resolved {
                plan,
                removing,
                pulls,
            };
        }
        for (model, refusal) in std::mem::take(&mut plan.refusals) {
            removing.remove(&model);
            refusals.entry(model).or_insert(refusal);
        }
    }
}

fn plan_view(resolved: &Resolved<'_>) -> Value {
    let plan = &resolved.plan;
    json!({
        "freed_bytes": plan.deletes.iter().map(|file| file.freed_bytes()).sum::<u64>(),
        "deletes": plan.deletes.iter().map(|file| json!({
            "name": file.name, "bytes": file.bytes, "location": file.location,
        })).collect::<Vec<_>>(),
        "keeps": plan.keeps.iter().map(|kept| json!({
            "name": kept.file.name, "bytes": kept.file.bytes, "location": kept.file.location,
            "reason": kept.reason, "used_by": kept.others, "role": kept.file.role,
        })).collect::<Vec<_>>(),
        "downloads": resolved.pulls.iter().filter(|pull| pull.touch == RemovalTouch::Cancel).map(|pull| json!({
            "pull": pull.id, "name": pull.name, "models": pull.models,
        })).collect::<Vec<_>>(),
    })
}

fn running(view: &ModelView) -> bool {
    view.loaded || view.pid.is_some() || view.preparation_pending
}

/// What happened to each model a removal named.
struct Outcome {
    removed: bool,
    refusal: Option<Refusal>,
    disabled: bool,
    unloaded: bool,
}

struct Removal {
    order: Vec<String>,
    outcomes: BTreeMap<String, Outcome>,
    freed: u64,
    deleted: Vec<String>,
    kept: Vec<Value>,
    cancelled: Vec<String>,
    sessions_forgotten: u64,
}

impl Removal {
    fn refuse(&mut self, id: &str, refusal: Refusal) {
        if let Some(outcome) = self.outcomes.get_mut(id) {
            outcome.refusal.get_or_insert(refusal);
        }
    }

    fn pending(&self) -> BTreeSet<String> {
        self.outcomes
            .iter()
            .filter(|(_, outcome)| outcome.refusal.is_none() && !outcome.removed)
            .map(|(id, _)| id.clone())
            .collect()
    }
}

impl Manager {
    /// Each named model's view, and the reasons the ones that can't go now are refused.
    async fn subjects(
        &self,
        ids: &BTreeSet<String>,
    ) -> (BTreeMap<String, ModelView>, BTreeMap<String, Refusal>) {
        let catalog = self.catalog().await;
        let aliases = self.config.lock().await.aliases.entries.clone();
        let mut views = BTreeMap::new();
        let mut refusals = BTreeMap::new();
        for id in ids {
            let Some(view) = catalog.iter().find(|model| model.id == *id) else {
                refusals.insert(
                    id.clone(),
                    ("model_not_found", "No model has this ID.".to_owned()),
                );
                continue;
            };
            let targeting: Vec<&str> = aliases
                .iter()
                .filter(|(_, target)| *target == id)
                .map(|(alias, _)| alias.as_str())
                .take(8)
                .collect();
            if !targeting.is_empty() {
                refusals.insert(
                    id.clone(),
                    (
                        "alias_target",
                        format!(
                            "Re-point or delete the aliases that target this model first: {}.",
                            targeting.join(", ")
                        ),
                    ),
                );
            }
            views.insert(id.clone(), view.clone());
        }
        (views, refusals)
    }

    fn downloads(&self) -> impl Fn(&BTreeSet<String>, &BTreeSet<String>) -> Vec<RemovalPull> {
        let library = self.library().clone();
        move |models, digests| library.removal_pulls(models, digests)
    }

    /// What removing a model deletes, what stays and why, whether it is unloaded first, and
    /// the reason when it can't be removed.
    pub async fn removal_plan(&self, id: &str) -> Result<Value, ApiError> {
        self.worker(id)?;
        let ids = BTreeSet::from([id.to_owned()]);
        let (views, mut refusals) = self.subjects(&ids).await;
        let view = views.get(id).cloned().ok_or_else(model_not_found)?;
        let inventory = self.local_library(false).await?;
        let removing = ids
            .iter()
            .filter(|id| !refusals.contains_key(*id))
            .cloned()
            .collect();
        let resolved = resolve(&inventory, removing, &mut refusals, self.downloads());
        let mut body = plan_view(&resolved);
        let refusal = refusals.get(id);
        body["schema_version"] = json!(1);
        body["model"] = json!(id);
        body["revision"] = json!(view.revision);
        body["removable"] = json!(refusal.is_none());
        body["refusal"] = refusal_view(refusal);
        body["unload"] = json!(running(&view));
        body["active_requests"] = json!(view.active_requests);
        Ok(body)
    }

    /// The combined preview for removing several models together: files they share only with
    /// each other are deleted with the last of them.
    pub async fn removal_plans(&self, request: RemovalPreview) -> Result<Value, ApiError> {
        let ids: BTreeSet<String> = request.models.iter().cloned().collect();
        if ids.is_empty() || ids.len() != request.models.len() || ids.len() > MAXIMUM_MODELS {
            return Err(invalid_removal());
        }
        let (views, mut refusals) = self.subjects(&ids).await;
        let inventory = self.local_library(false).await?;
        let removing = ids
            .iter()
            .filter(|id| !refusals.contains_key(*id))
            .cloned()
            .collect();
        let resolved = resolve(&inventory, removing, &mut refusals, self.downloads());
        let mut body = plan_view(&resolved);
        body["schema_version"] = json!(1);
        body["removable"] = json!(resolved.removing.len());
        body["models"] = request
            .models
            .iter()
            .map(|id| {
                let view = views.get(id);
                let refusal = refusals.get(id);
                json!({
                    "model": id, "revision": view.map(|view| view.revision),
                    "removable": refusal.is_none(), "refusal": refusal_view(refusal),
                    "unload": view.is_some_and(running),
                    "active_requests": view.map_or(0, |view| view.active_requests),
                })
            })
            .collect();
        Ok(body)
    }

    /// Removes a model and deletes the files only it uses. It is disabled first so nothing
    /// new starts on it, then unloaded once its requests finish. Nothing changes when a file
    /// can't be deleted or the model is refused for another reason.
    pub async fn remove_model(self: &Arc<Self>, request: ModelRemoval) -> Result<Value, ApiError> {
        let id = request.model.clone();
        self.worker(&id)?;
        let removal = self.remove_models(vec![request], DRAIN).await?;
        let outcome = &removal.outcomes[&id];
        if let Some((code, message)) = &outcome.refusal {
            let message = if outcome.disabled {
                format!("{message} The model is now Disabled.")
            } else {
                message.clone()
            };
            let status = match *code {
                "model_not_found" => StatusCode::NOT_FOUND,
                _ => StatusCode::CONFLICT,
            };
            return Err(ApiError::new(status, code, message));
        }
        Ok(json!({
            "schema_version": 1,
            "model": id,
            "removed": true,
            "unloaded": outcome.unloaded,
            "freed_bytes": removal.freed,
            "deleted": removal.deleted,
            "kept": removal.kept,
            "downloads_cancelled": removal.cancelled,
            "sessions_forgotten": removal.sessions_forgotten,
        }))
    }

    /// Removes each model that can go and reports every one: removed, or the reason it stays.
    pub async fn remove_many(self: &Arc<Self>, request: ModelsRemoval) -> Result<Value, ApiError> {
        let removal = self.remove_models(request.models, DRAIN).await?;
        let models: Vec<Value> = removal
            .order
            .iter()
            .map(|id| {
                let outcome = &removal.outcomes[id];
                json!({
                    "model": id, "removed": outcome.removed,
                    "refusal": refusal_view(outcome.refusal.as_ref()),
                    "disabled": outcome.disabled && !outcome.removed,
                    "unloaded": outcome.unloaded,
                })
            })
            .collect();
        Ok(json!({
            "schema_version": 1,
            "models": models,
            "removed": removal.outcomes.values().filter(|outcome| outcome.removed).count(),
            "freed_bytes": removal.freed,
            "deleted": removal.deleted,
            "kept": removal.kept,
            "downloads_cancelled": removal.cancelled,
            "sessions_forgotten": removal.sessions_forgotten,
        }))
    }

    /// Disable, cancel the downloads that belong to the models, wait for running requests,
    /// unload, check again, unregister, delete. A model refused at any step keeps its files
    /// and its registration; one refused after its disable stays Disabled.
    async fn remove_models(
        self: &Arc<Self>,
        requests: Vec<ModelRemoval>,
        drain: Duration,
    ) -> Result<Removal, ApiError> {
        let ids: BTreeSet<String> = requests
            .iter()
            .map(|request| request.model.clone())
            .collect();
        if ids.is_empty() || ids.len() != requests.len() || ids.len() > MAXIMUM_MODELS {
            return Err(invalid_removal());
        }
        let mut removal = Removal {
            order: requests
                .iter()
                .map(|request| request.model.clone())
                .collect(),
            outcomes: ids
                .iter()
                .map(|id| {
                    (
                        id.clone(),
                        Outcome {
                            removed: false,
                            refusal: None,
                            disabled: false,
                            unloaded: false,
                        },
                    )
                })
                .collect(),
            freed: 0,
            deleted: Vec::new(),
            kept: Vec::new(),
            cancelled: Vec::new(),
            sessions_forgotten: 0,
        };
        let (views, mut refusals) = self.subjects(&ids).await;
        for request in &requests {
            if views
                .get(&request.model)
                .is_some_and(|view| view.revision != request.expected_revision)
            {
                refusals.entry(request.model.clone()).or_insert((
                    "revision_conflict",
                    "The model changed. Refresh before removing it.".to_owned(),
                ));
            }
        }
        let pulls = {
            let inventory = self.local_library(true).await?;
            let removing = ids
                .iter()
                .filter(|id| !refusals.contains_key(*id))
                .cloned()
                .collect();
            resolve(&inventory, removing, &mut refusals, self.downloads()).pulls
        };
        for (id, refusal) in refusals {
            removal.refuse(&id, refusal);
        }

        for id in removal.pending() {
            let view = &views[&id];
            if view.policy == Policy::Disabled {
                continue;
            }
            match self
                .change_policy(&id, Policy::Disabled, view.revision, true)
                .await
            {
                Ok(_) => removal.outcomes.get_mut(&id).expect("named model").disabled = true,
                Err(error) => removal.refuse(&id, (error.code, error.message)),
            }
        }

        let store = self.artifacts().ok();
        for pull in &pulls {
            match pull.touch {
                RemovalTouch::Cancel => {
                    if !pull.models.iter().any(|id| removal.pending().contains(id)) {
                        continue;
                    }
                    let cancelled = match &store {
                        Some(store) => self.library().remove_pull(store.clone(), &pull.id).await,
                        // Without a store no transfer runs, so forgetting the record cancels it.
                        None => {
                            self.library().forget_pull(&pull.id);
                            Ok(Value::Null)
                        }
                    };
                    match cancelled {
                        Ok(_) => removal.cancelled.push(pull.name.clone()),
                        Err(error) if error.code == "library_pull_not_found" => {}
                        Err(error) => {
                            for id in &pull.models {
                                removal.refuse(
                                    id,
                                    (
                                        "model_download_active",
                                        format!(
                                            "Its download {} couldn't be cancelled: {}",
                                            pull.name, error.message
                                        ),
                                    ),
                                );
                            }
                        }
                    }
                }
                RemovalTouch::Forget | RemovalTouch::Fetching(_) => {}
            }
        }

        let busy = self.drain(&removal.pending(), drain).await;
        for (id, (active, loading)) in busy {
            let wait = drain.as_secs().max(1);
            let message = if active > 0 {
                format!(
                    "{active} {} still running on {id} after {wait} s, so it wasn't removed. Nothing new starts on it; remove it again once they finish.",
                    if active == 1 {
                        "request was"
                    } else {
                        "requests were"
                    }
                )
            } else if loading {
                format!(
                    "{id} was still loading after {wait} s, so it wasn't removed. Remove it again once it has loaded."
                )
            } else {
                continue;
            };
            removal.refuse(&id, ("model_busy", message));
        }

        let catalog = self.catalog().await;
        for id in removal.pending() {
            let Some(view) = catalog.iter().find(|model| model.id == id) else {
                continue;
            };
            if !(view.loaded || view.pid.is_some() || view.state == "cleanup-pending") {
                continue;
            }
            match self.unload(&id).await {
                Ok(_) => removal.outcomes.get_mut(&id).expect("named model").unloaded = true,
                Err(error) => removal.refuse(
                    &id,
                    (
                        error.code,
                        format!("It couldn't be unloaded: {}", error.message),
                    ),
                ),
            }
        }

        // Another client may have enabled, loaded, aliased or downloaded meanwhile.
        let (views, mut refusals) = self.subjects(&removal.pending()).await;
        for (id, view) in &views {
            if view.policy != Policy::Disabled || running(view) || view.active_requests > 0 {
                refusals.entry(id.clone()).or_insert((
                    "model_changed",
                    "The model was enabled or loaded again while it was being removed. Retry."
                        .to_owned(),
                ));
            }
        }
        let inventory = self.local_library(true).await?;
        let removing = removal
            .pending()
            .into_iter()
            .filter(|id| !refusals.contains_key(id))
            .collect();
        let resolved = resolve(&inventory, removing, &mut refusals, self.downloads());
        for (id, refusal) in refusals {
            removal.refuse(&id, refusal);
        }
        for id in &resolved.removing {
            match self.unregister(id, views[id].revision).await {
                Ok(reply) => {
                    removal.outcomes.get_mut(id).expect("named model").removed = true;
                    removal.sessions_forgotten += reply["sessions_forgotten"].as_u64().unwrap_or(0);
                }
                Err(error) => removal.refuse(id, (error.code, error.message)),
            }
        }
        let gone: BTreeSet<&String> = removal
            .outcomes
            .iter()
            .filter(|(_, outcome)| outcome.removed)
            .map(|(id, _)| id)
            .collect();
        let deletes: Vec<(String, String)> = resolved
            .plan
            .deletes
            .iter()
            .filter(|file| file.used_by.iter().all(|user| gone.contains(user)))
            .map(|file| (file.id.clone(), file.name.clone()))
            .collect();
        removal.kept = resolved
            .plan
            .keeps
            .iter()
            .filter(|kept| kept.file.used_by.iter().any(|user| gone.contains(user)))
            .map(|kept| json!({"name": kept.file.name, "reason": kept.reason, "used_by": kept.others, "role": kept.file.role}))
            .collect();
        for pull in &resolved.pulls {
            if pull.touch == RemovalTouch::Forget && !deletes.is_empty() {
                self.library().forget_pull(&pull.id);
            }
        }
        drop(resolved);
        if !deletes.is_empty() {
            let ids: Vec<String> = deletes.iter().map(|(id, _)| id.clone()).collect();
            let (deleted, freed, failed) = match self.delete_unused(&ids).await {
                Ok(result) => result,
                Err(_) => (Vec::new(), 0, ids.clone()),
            };
            let name = |id: &String| {
                deletes
                    .iter()
                    .find(|(known, _)| known == id)
                    .map_or_else(|| id.clone(), |(_, name)| name.clone())
            };
            removal.freed = freed;
            removal.deleted = deleted.iter().map(name).collect();
            removal.kept.extend(
                failed
                    .iter()
                    .map(|id| json!({"name": name(id), "reason": "undeleted", "used_by": []})),
            );
        }
        if !gone.is_empty() {
            self.invalidate_storage_view();
            self.register_local_models();
        }
        Ok(removal)
    }

    /// Waits until the models have no running requests and are not loading, up to `bound`.
    /// Returns the ones still busy, with their running request count and whether they load.
    async fn drain(
        &self,
        ids: &BTreeSet<String>,
        bound: Duration,
    ) -> BTreeMap<String, (u32, bool)> {
        let deadline = tokio::time::Instant::now() + bound;
        loop {
            let busy: BTreeMap<String, (u32, bool)> = ids
                .iter()
                .filter_map(|id| {
                    let worker = self.worker(id).ok()?;
                    // Requests whose end the engine never confirmed are settled by the unload.
                    let uncertain = worker.uncertain_requests.load(Ordering::Acquire)
                        + worker.uncertain_state_operations.load(Ordering::Acquire);
                    let active = worker
                        .active
                        .load(Ordering::Acquire)
                        .saturating_sub(uncertain);
                    let loading = worker.preparing.load(Ordering::Acquire);
                    (active > 0 || loading).then(|| (id.clone(), (active, loading)))
                })
                .collect();
            if busy.is_empty() || tokio::time::Instant::now() >= deadline {
                return busy;
            }
            tokio::time::sleep(DRAIN_POLL).await;
        }
    }
}

fn model_not_found() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "model_not_found",
        "No model has this ID.",
    )
}

fn invalid_removal() -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "invalid_model_removal",
        format!("Name between 1 and {MAXIMUM_MODELS} different models."),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::test_inventory;
    use crate::supervisor::tests::manager;

    const STORE: LocalStorage = LocalStorage::ArtifactStore;

    fn set(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    fn names(files: &[&LocalInventoryFile]) -> Vec<String> {
        files.iter().map(|file| file.name.clone()).collect()
    }

    fn none(_: &BTreeSet<String>, _: &BTreeSet<String>) -> Vec<RemovalPull> {
        Vec::new()
    }

    #[test]
    fn files_shared_only_within_the_removed_set_are_deleted_and_the_rest_stay() {
        let inventory = test_inventory(&[
            ("a.gguf", &["a"], STORE, false, "d1"),
            ("ab.gguf", &["a", "b"], STORE, false, "d2"),
            ("bc.gguf", &["b", "c"], STORE, false, "d3"),
        ]);
        let alone = plan(&inventory, &set(&["a"]));
        assert_eq!(names(&alone.deletes), ["a.gguf"]);
        assert_eq!(alone.keeps[0].file.name, "ab.gguf");
        assert_eq!(alone.keeps[0].others, ["b"]);
        let together = plan(&inventory, &set(&["a", "b"]));
        assert_eq!(names(&together.deletes), ["a.gguf", "ab.gguf"]);
        assert_eq!(together.keeps.len(), 1);
        assert_eq!(together.keeps[0].reason, "shared");
        assert_eq!(together.keeps[0].others, ["c"]);
        assert!(together.refusals.is_empty());
    }

    #[test]
    fn a_refused_model_keeps_the_files_it_shares_with_the_others() {
        let inventory = test_inventory(&[
            ("locked.gguf", &["a"], STORE, true, "d1"),
            ("ab.gguf", &["a", "b"], STORE, false, "d2"),
            ("b.gguf", &["b"], STORE, false, "d3"),
            (
                "foreign.gguf",
                &["c"],
                LocalStorage::HuggingfaceCache,
                false,
                "d4",
            ),
        ]);
        let mut refusals = BTreeMap::new();
        let resolved = resolve(&inventory, set(&["a", "b", "c"]), &mut refusals, none);
        assert_eq!(resolved.removing, set(&["b"]));
        assert_eq!(refusals["a"].0, "model_files_read_only");
        assert!(refusals["a"].1.contains("locked.gguf"), "{:?}", refusals);
        assert_eq!(refusals["c"].0, "model_files_not_owned");
        assert_eq!(names(&resolved.plan.deletes), ["b.gguf"]);
        assert_eq!(resolved.plan.keeps[0].file.name, "ab.gguf");
        assert_eq!(resolved.plan.keeps[0].others, ["a"]);
    }

    #[test]
    fn a_file_another_download_is_fetching_refuses_the_models_that_use_it() {
        let inventory = test_inventory(&[
            ("a.gguf", &["a"], STORE, false, "d1"),
            ("b.gguf", &["b"], STORE, false, "d2"),
        ]);
        let fetching = |_: &BTreeSet<String>, digests: &BTreeSet<String>| {
            digests
                .contains("d1")
                .then(|| RemovalPull {
                    id: "pull".into(),
                    name: "acme/Tiny Q4_K_M".into(),
                    models: Vec::new(),
                    touch: RemovalTouch::Fetching("d1".into()),
                })
                .into_iter()
                .collect()
        };
        let mut refusals = BTreeMap::new();
        let resolved = resolve(&inventory, set(&["a", "b"]), &mut refusals, fetching);
        assert_eq!(resolved.removing, set(&["b"]));
        let (code, message) = &refusals["a"];
        assert_eq!(*code, "model_files_downloading");
        assert!(
            message.contains("a.gguf") && message.contains("acme/Tiny Q4_K_M"),
            "{message}"
        );
        assert_eq!(names(&resolved.plan.deletes), ["b.gguf"]);
    }

    fn request(revision: u64) -> Vec<ModelRemoval> {
        vec![ModelRemoval {
            model: "one".into(),
            expected_revision: revision,
        }]
    }

    #[tokio::test]
    async fn removal_disables_first_then_waits_for_running_requests_then_unregisters() {
        let (_directory, manager) = manager();
        let worker = manager.worker("one").unwrap();
        worker.active.fetch_add(1, Ordering::AcqRel);
        let preview = manager.removal_plan("one").await.unwrap();
        assert_eq!(preview["removable"], true, "{preview}");
        assert_eq!(preview["active_requests"], 1);
        let removing = {
            let manager = manager.clone();
            tokio::spawn(async move {
                manager
                    .remove_models(request(1), Duration::from_secs(5))
                    .await
            })
        };
        tokio::time::timeout(Duration::from_secs(5), async {
            while manager.catalog().await[0].policy != Policy::Disabled {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the model is disabled while its request still runs");
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(
            manager.worker("one").is_ok(),
            "still registered while a request runs"
        );
        assert!(!removing.is_finished());
        worker.active.fetch_sub(1, Ordering::AcqRel);
        let removal = removing.await.unwrap().unwrap();
        let outcome = &removal.outcomes["one"];
        assert!(outcome.removed && outcome.disabled && outcome.refusal.is_none());
        assert!(manager.worker("one").is_err());
        assert_eq!(removal.kept[0]["reason"], "linked", "{:?}", removal.kept);
    }

    #[tokio::test]
    async fn requests_that_do_not_finish_leave_the_model_disabled_with_their_count() {
        let (_directory, manager) = manager();
        let worker = manager.worker("one").unwrap();
        worker.active.fetch_add(2, Ordering::AcqRel);
        let removal = manager
            .remove_models(request(1), Duration::from_millis(100))
            .await
            .unwrap();
        worker.active.fetch_sub(2, Ordering::AcqRel);
        let outcome = &removal.outcomes["one"];
        assert!(!outcome.removed && outcome.disabled);
        let (code, message) = outcome.refusal.as_ref().unwrap();
        assert_eq!(*code, "model_busy");
        assert!(
            message.starts_with("2 requests were still running"),
            "{message}"
        );
        let view = &manager.catalog().await[0];
        assert_eq!(view.policy, Policy::Disabled);
        let error = manager
            .remove_model(ModelRemoval {
                model: "one".into(),
                expected_revision: 1,
            })
            .await
            .unwrap_err();
        assert_eq!(error.code, "revision_conflict");
        let removed = manager
            .remove_model(ModelRemoval {
                model: "one".into(),
                expected_revision: view.revision,
            })
            .await
            .unwrap();
        assert_eq!(removed["removed"], true, "{removed}");
    }

    #[tokio::test]
    async fn removal_cancels_the_models_own_update_download() {
        let (_directory, manager) = manager();
        manager.library().insert_test_pull(
            "update",
            &"0".repeat(64),
            true,
            Some(crate::library::FollowUp::Update {
                model: "one".into(),
                from_artifact: "1".repeat(64),
            }),
        );
        let preview = manager.removal_plan("one").await.unwrap();
        assert_eq!(preview["downloads"][0]["pull"], "update", "{preview}");
        let removed = manager
            .remove_model(ModelRemoval {
                model: "one".into(),
                expected_revision: 1,
            })
            .await
            .unwrap();
        assert_eq!(
            removed["downloads_cancelled"],
            json!(["acme/Tiny Q4_K_M"]),
            "{removed}"
        );
        assert!(manager.library().pull_view("update").is_err());
    }

    #[tokio::test]
    async fn removal_cancels_an_adapter_download_for_the_model() {
        let (_directory, manager) = manager();
        manager.library().insert_test_pull(
            "adapter",
            &"2".repeat(64),
            true,
            Some(crate::library::FollowUp::Attach {
                model: "one".into(),
                architecture: "llama".into(),
                scale: None,
            }),
        );
        let preview = manager.removal_plan("one").await.unwrap();
        assert_eq!(preview["downloads"][0]["pull"], "adapter", "{preview}");
        let removed = manager
            .remove_model(ModelRemoval {
                model: "one".into(),
                expected_revision: 1,
            })
            .await
            .unwrap();
        assert_eq!(
            removed["downloads_cancelled"],
            json!(["acme/Tiny Q4_K_M"]),
            "{removed}"
        );
        assert!(manager.library().pull_view("adapter").is_err());
    }

    #[tokio::test]
    async fn refusals_change_nothing_and_name_their_reason() {
        let (_directory, manager) = manager();
        let error = manager
            .remove_model(ModelRemoval {
                model: "absent".into(),
                expected_revision: 1,
            })
            .await
            .unwrap_err();
        assert_eq!(error.status, StatusCode::NOT_FOUND);
        let error = manager
            .remove_many(ModelsRemoval { models: Vec::new() })
            .await
            .unwrap_err();
        assert_eq!(error.code, "invalid_model_removal");
        let reply = manager
            .remove_many(ModelsRemoval {
                models: vec![
                    ModelRemoval {
                        model: "one".into(),
                        expected_revision: 0,
                    },
                    ModelRemoval {
                        model: "absent".into(),
                        expected_revision: 1,
                    },
                ],
            })
            .await
            .unwrap();
        assert_eq!(reply["removed"], 0, "{reply}");
        assert_eq!(reply["models"][0]["refusal"]["code"], "revision_conflict");
        assert_eq!(reply["models"][0]["disabled"], false);
        assert_eq!(reply["models"][1]["refusal"]["code"], "model_not_found");
        assert_eq!(manager.catalog().await[0].policy, Policy::OnDemand);
    }
}

use super::{FollowUp, Library, PullRecord};
use std::collections::BTreeSet;

/// What removing models does to a download that touches them or their files.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RemovalTouch {
    /// Fetches files for a model being removed, such as its update or an adapter for it:
    /// cancelled.
    Cancel,
    /// Finished, and would otherwise make a model of files being deleted: forgotten.
    Forget,
    /// Still fetching, or still needs, the file with this digest for something else.
    Fetching(String),
}

#[derive(Clone, Debug)]
pub struct RemovalPull {
    pub id: String,
    pub name: String,
    /// The models being removed this download belongs to.
    pub models: Vec<String>,
    pub touch: RemovalTouch,
}

impl PullRecord {
    fn removal_touch(
        &self,
        models: &BTreeSet<String>,
        digests: &BTreeSet<String>,
    ) -> Option<(Vec<String>, RemovalTouch)> {
        if self.settled() {
            return None;
        }
        let owner = match self.follow_up.as_ref().map(|saved| &saved.then) {
            Some(
                FollowUp::Update { model, .. }
                | FollowUp::Attach { model, .. }
                | FollowUp::AttachDrafter { model, .. },
            ) => Some(model),
            Some(FollowUp::Add { id: Some(id), .. }) => Some(id),
            _ => None,
        };
        if let Some(owner) = owner.filter(|owner| models.contains(*owner)) {
            return Some((vec![owner.clone()], RemovalTouch::Cancel));
        }
        let touched = self
            .parts
            .iter()
            .find(|part| digests.contains(&part.request.expected_sha256))?;
        match self.state().0 {
            "complete" => Some((Vec::new(), RemovalTouch::Forget)),
            // A failed download fetches nothing; resuming it downloads the file again.
            "failed" => None,
            _ => Some((
                Vec::new(),
                RemovalTouch::Fetching(touched.request.expected_sha256.clone()),
            )),
        }
    }

    fn display_name(&self) -> String {
        match &self.label {
            Some(label) => format!("{} {label}", self.repo),
            None => self.repo.clone(),
        }
    }
}

impl Library {
    /// Downloads that removing `models`, and deleting the files with `digests`, affects.
    pub fn removal_pulls(
        &self,
        models: &BTreeSet<String>,
        digests: &BTreeSet<String>,
    ) -> Vec<RemovalPull> {
        self.pulls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .filter_map(|record| {
                let record = record.lock().unwrap_or_else(|error| error.into_inner());
                let (owners, touch) = record.removal_touch(models, digests)?;
                Some(RemovalPull {
                    id: record.id.clone(),
                    name: record.display_name(),
                    models: owners,
                    touch,
                })
            })
            .collect()
    }

    /// Forgets a finished download without touching its files, so its follow-up never runs.
    pub fn forget_pull(&self, id: &str) {
        self.pulls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .retain(|record| record.lock().unwrap_or_else(|error| error.into_inner()).id != id);
        self.forget_saved(id);
        self.invalidate_local();
    }
}

#[cfg(test)]
impl Library {
    /// A download of one file with `digest` that is still fetching it, or has finished.
    pub(crate) fn insert_test_pull(
        &self,
        id: &str,
        digest: &str,
        fetching: bool,
        then: Option<FollowUp>,
    ) {
        use super::{Part, PartStatus, follow_up};
        let record = PullRecord {
            id: id.into(),
            key: format!("acme/Tiny@main:{id}.gguf"),
            repo: "acme/Tiny".into(),
            revision: "main".into(),
            label: Some("Q4_K_M".into()),
            parts: vec![Part {
                file: format!("{id}.gguf"),
                name: None,
                request: crate::artifacts::DownloadRequest {
                    source_url: format!("https://huggingface.co/acme/Tiny/resolve/main/{id}.gguf"),
                    expected_sha256: digest.into(),
                    expected_bytes: Some(1),
                    maximum_bytes: 1,
                },
                status: if fetching {
                    PartStatus::Queued
                } else {
                    PartStatus::Present { job: None }
                },
            }],
            set: None,
            checkpoint: None,
            follow_up: then.map(|then| follow_up::Saved {
                then,
                outcome: super::FollowUpOutcome::default(),
            }),
            released: false,
            removed: false,
        };
        self.pulls
            .lock()
            .unwrap()
            .push(std::sync::Arc::new(std::sync::Mutex::new(record)));
    }
}

/// An inventory of one group holding these files: name, models that use it, storage,
/// whether its folder is read-only, and its digest.
#[cfg(test)]
pub(crate) fn test_inventory(
    files: &[(&str, &[&str], super::LocalStorage, bool, &str)],
) -> super::LocalInventory {
    let files: Vec<super::LocalInventoryFile> = files
        .iter()
        .map(
            |(name, used_by, storage, read_only, digest)| super::LocalInventoryFile {
                id: format!("artifact:{digest}"),
                name: (*name).to_owned(),
                path: (*name).to_owned(),
                quant: None,
                role: "model",
                bytes: 100,
                location: std::path::PathBuf::from("/store").join(name),
                storage: *storage,
                revision: None,
                artifact: Some((*digest).to_owned()),
                read_only: *read_only,
                removable: false,
                refusal: None,
                used_by: used_by.iter().map(|user| (*user).to_owned()).collect(),
                unverified: false,
                canonical: std::path::PathBuf::from("/store").join(name),
                digest: Some((*digest).to_owned()),
                repo_directory: None,
                link_only: false,
            },
        )
        .collect();
    super::LocalInventory {
        schema_version: 1,
        artifact_generation: None,
        total_bytes: 0,
        removable_bytes: 0,
        truncated: false,
        hubs: Vec::new(),
        groups: vec![super::local::LocalGroup {
            id: "group".into(),
            repo: None,
            name: "group".into(),
            publisher: None,
            storage: Vec::new(),
            location: None,
            read_only: false,
            bytes: 0,
            removable_bytes: 0,
            used_by: Vec::new(),
            quants: Vec::new(),
            files,
        }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Policy;

    fn library() -> Library {
        Library::from_environment(crate::artifacts::SourcePolicy::PublicHttps)
    }

    fn set(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    fn add() -> Option<FollowUp> {
        Some(FollowUp::Add {
            id: None,
            policy: Policy::OnDemand,
            engine: None,
        })
    }

    #[test]
    fn a_download_still_fetching_a_deleted_file_holds_the_removal_back() {
        let library = library();
        library.insert_test_pull("fetching", "d1", true, add());
        library.insert_test_pull("elsewhere", "d9", true, add());
        let pulls = library.removal_pulls(&set(&["one"]), &set(&["d1"]));
        assert_eq!(pulls.len(), 1);
        assert_eq!(pulls[0].id, "fetching");
        assert_eq!(pulls[0].name, "acme/Tiny Q4_K_M");
        assert_eq!(pulls[0].touch, RemovalTouch::Fetching("d1".into()));
        assert!(pulls[0].models.is_empty());
    }

    #[test]
    fn a_models_own_update_is_cancelled_and_a_finished_add_of_its_files_is_forgotten() {
        let library = library();
        let update = FollowUp::Update {
            model: "one".into(),
            from_artifact: "d1".into(),
        };
        library.insert_test_pull("update", "new", true, Some(update.clone()));
        library.insert_test_pull(
            "other-update",
            "new2",
            true,
            Some(FollowUp::Update {
                model: "two".into(),
                from_artifact: "d2".into(),
            }),
        );
        library.insert_test_pull("finished", "d1", false, add());
        let mut pulls = library.removal_pulls(&set(&["one"]), &set(&["d1"]));
        pulls.sort_by(|left, right| left.id.cmp(&right.id));
        let touches: Vec<(&str, &RemovalTouch, &[String])> = pulls
            .iter()
            .map(|pull| (pull.id.as_str(), &pull.touch, pull.models.as_slice()))
            .collect();
        assert_eq!(
            touches,
            [
                ("finished", &RemovalTouch::Forget, &[][..]),
                ("update", &RemovalTouch::Cancel, &["one".to_owned()][..]),
            ]
        );
        library.forget_pull("finished");
        assert!(library.pull_view("finished").is_err());
        assert!(library.pull_view("update").is_ok());
    }

    #[test]
    fn an_adapter_download_for_a_removed_model_is_cancelled_even_once_fetched() {
        let library = library();
        let attach = |model: &str| {
            Some(FollowUp::Attach {
                model: model.into(),
                architecture: "llama".into(),
                scale: None,
            })
        };
        library.insert_test_pull("fetching", "a1", true, attach("one"));
        library.insert_test_pull("fetched", "a2", false, attach("one"));
        library.with_pull("fetched", |record| {
            record.follow_up.as_mut().unwrap().outcome =
                super::super::FollowUpOutcome::failed("worker_busy", "busy");
        });
        library.insert_test_pull("other", "a3", true, attach("two"));
        let mut pulls = library.removal_pulls(&set(&["one"]), &set(&[]));
        pulls.sort_by(|left, right| left.id.cmp(&right.id));
        let touches: Vec<(&str, &RemovalTouch, &[String])> = pulls
            .iter()
            .map(|pull| (pull.id.as_str(), &pull.touch, pull.models.as_slice()))
            .collect();
        let one = ["one".to_owned()];
        assert_eq!(
            touches,
            [
                ("fetched", &RemovalTouch::Cancel, &one[..]),
                ("fetching", &RemovalTouch::Cancel, &one[..]),
            ]
        );
    }

    #[test]
    fn failed_and_settled_downloads_are_left_alone() {
        let library = library();
        library.insert_test_pull("settled", "d1", false, None);
        library.with_pull("settled", |record| record.released = true);
        library.insert_test_pull("failed", "d1", true, add());
        library.with_pull("failed", |record| {
            record.parts[0].status = super::super::PartStatus::Failed("artifact_network");
        });
        assert!(
            library
                .removal_pulls(&set(&["one"]), &set(&["d1"]))
                .is_empty()
        );
    }
}

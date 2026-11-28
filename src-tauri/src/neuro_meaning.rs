//! Recall by meaning over the whole memory, cached incrementally.
//!
//! Every memory entry's vector is kept per embedding model in the vector store
//! (`neuro_vectors`, one file per base URL + model), keyed by the entry's text.
//! So only new or changed entries are ever embedded, a model you switch back to
//! still has all its vectors, the app and the Coding Agent's MCP server share
//! them, and ranking covers every entry that has one, not a sample. Entries
//! without a vector are filled in the background, in small batches, this
//! project's and the most used first; recall meanwhile uses what is there.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde::Serialize;

use crate::neuro_embed::{active_config, embed_within, CodingEmbedConfig};
use crate::neuro_memory::{project_key, with_memory, MeaningHit};
use crate::neuro_vectors::{fnv64, quantize, similarity, with_store, QVec};

/// Small batches: a local server answers one call at a time, and a request's own embedding waits behind each.
const PRIME_BATCH: usize = 8;
const QUERY_TIMEOUT: Duration = Duration::from_secs(10);
const BATCH_TIMEOUT: Duration = Duration::from_secs(90);
const MAX_TEXT_CHARS: usize = 8000;
/// Below this cosine an entry is not related enough to recall.
pub const MIN_SIMILARITY: f32 = 0.3;

static RUNNING: AtomicBool = AtomicBool::new(false);
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);
/// Texts the model refused on their own (this process); later runs skip them.
static FAILED: LazyLock<Mutex<HashSet<u64>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

/// The vector store for a model: shared with the code search's vectors.
pub fn model_key(cfg: &CodingEmbedConfig) -> String {
    format!("{}|{}", cfg.base_url.trim_end_matches('/'), cfg.model)
}

pub fn entry_key(content: &str) -> u64 {
    fnv64(&[b"memory", content.as_bytes()])
}

fn query_key(text: &str) -> u64 {
    fnv64(&[b"query", text.as_bytes()])
}

fn clip(text: &str) -> String {
    text.trim().chars().take(MAX_TEXT_CHARS).collect()
}

fn set_error(e: Option<String>) {
    *LAST_ERROR.lock().unwrap_or_else(|p| p.into_inner()) = e;
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeaningResult {
    pub hits: Vec<MeaningHit>,
    /// Entries that have a vector for the current model, of all entries.
    pub embedded: usize,
    pub total: usize,
    /// False when no embedding model is set up (Coding Embed).
    pub on: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VectorStatus {
    pub on: bool,
    pub model: String,
    pub embedded: usize,
    pub total: usize,
    pub running: bool,
    pub last_error: Option<String>,
}

/// Vectors for request texts (the task, its parts): cached ones from the store,
/// the rest in one call. Shared by recall by meaning and code grounding, so a
/// request is embedded once however many stages use it.
pub(crate) fn query_vectors(
    cfg: &CodingEmbedConfig,
    mk: &str,
    texts: &[String],
) -> Result<Vec<QVec>, String> {
    let texts: Vec<String> = texts.iter().map(|t| clip(t.as_str())).collect();
    let keys: Vec<u64> = texts.iter().map(|t| query_key(t.as_str())).collect();
    let mut out: Vec<Option<QVec>> =
        with_store(mk, |s| keys.iter().map(|k| s.get(*k).cloned()).collect());
    let missing: Vec<usize> = (0..texts.len()).filter(|i| out[*i].is_none()).collect();
    if !missing.is_empty() {
        crate::neuro_embed::ensure_server(cfg);
        let vecs = embed_within(
            cfg,
            missing.iter().map(|i| texts[*i].clone()).collect(),
            QUERY_TIMEOUT,
        )?;
        if vecs.len() != missing.len() {
            return Err("the embedding model returned nothing for the request".into());
        }
        let mut fresh = Vec::new();
        for (i, v) in missing.iter().zip(vecs) {
            out[*i] = quantize(&v);
            fresh.push((keys[*i], v));
        }
        with_store(mk, |s| s.put_many(fresh));
    }
    out.into_iter()
        .map(|v| v.ok_or_else(|| "the embedding model returned an empty vector".to_string()))
        .collect()
}

/// The query's vector: from the cache when this text was embedded before.
fn query_vector(cfg: &CodingEmbedConfig, mk: &str, text: &str) -> Result<QVec, String> {
    query_vectors(cfg, mk, &[text.to_string()])?
        .pop()
        .ok_or_else(|| "the embedding model returned nothing for the query".to_string())
}

/// Memory ranked by meaning for `query`, weighted for the project at `project_path`
/// (this project, similar projects and fitting training sets count more). Blocking.
pub fn search(
    query: &str,
    project_path: Option<&str>,
    limit: usize,
    min_similarity: f32,
) -> Result<MeaningResult, String> {
    let Some(cfg) = active_config() else {
        return Ok(MeaningResult::default());
    };
    let text = clip(query);
    if text.is_empty() {
        return Ok(MeaningResult {
            on: true,
            ..MeaningResult::default()
        });
    }
    let mk = model_key(&cfg);
    let qv = query_vector(&cfg, &mk, &text)?;
    let project = project_path.and_then(project_key);
    let similar = project_path
        .map(crate::neuro_profile::similarities_for_path)
        .unwrap_or_default();
    let (hits, embedded, total) = with_memory(|m| {
        with_store(&mk, |s| {
            m.rank_by_meaning(
                |content| s.get(entry_key(content)).map(|v| similarity(&qv, v)),
                project.as_deref(),
                &similar,
                min_similarity,
                limit,
            )
        })
    });
    if embedded < total {
        prime(project_path.map(str::to_string));
    }
    Ok(MeaningResult {
        hits,
        embedded,
        total,
        on: true,
    })
}

/// Fill in missing vectors in the background (one run at a time). True when a run started.
pub fn prime(project_path: Option<String>) -> bool {
    if active_config().is_none() || RUNNING.swap(true, Ordering::SeqCst) {
        return false;
    }
    let started = std::thread::Builder::new()
        .name("memory-vectors".into())
        .spawn(move || {
            let result = fill(project_path.as_deref());
            set_error(result.err());
            RUNNING.store(false, Ordering::SeqCst);
        });
    if started.is_err() {
        RUNNING.store(false, Ordering::SeqCst);
        return false;
    }
    true
}

fn fill(project_path: Option<&str>) -> Result<(), String> {
    let project = project_path.and_then(project_key);
    // Texts this run already sent (a vector the store refuses, e.g. all zeros, is not retried forever).
    let mut tried: HashSet<u64> = HashSet::new();
    let refused = FAILED.lock().unwrap_or_else(|p| p.into_inner()).clone();
    loop {
        // Re-read each batch: switching the model (or turning embeddings off) ends this run.
        // A send being packed goes first.
        crate::neuro_embed::yield_to_sends();
        let Some(cfg) = active_config() else {
            return Ok(());
        };
        let mk = model_key(&cfg);
        crate::neuro_embed::ensure_server(&cfg);
        let batch = with_memory(|m| {
            with_store(&mk, |s| {
                m.missing_for_meaning(
                    |content| {
                        let k = entry_key(content);
                        s.get(k).is_some() || tried.contains(&k) || refused.contains(&k)
                    },
                    project.as_deref(),
                    PRIME_BATCH,
                )
            })
        });
        if batch.is_empty() {
            return Ok(());
        }
        tried.extend(batch.iter().map(|c| entry_key(c.as_str())));
        let texts: Vec<String> = batch.iter().map(|c| clip(c.as_str())).collect();
        match embed_within(&cfg, texts.clone(), BATCH_TIMEOUT) {
            Ok(vecs) if vecs.len() == batch.len() => {
                with_store(&mk, |s| {
                    s.put_many(
                        batch
                            .iter()
                            .map(|c| entry_key(c.as_str()))
                            .zip(vecs)
                            .collect(),
                    )
                });
            }
            Ok(vecs) => {
                return Err(format!(
                    "expected {} vectors, got {}",
                    batch.len(),
                    vecs.len()
                ))
            }
            Err(batch_error) => {
                // One text the model rejects (too long for it, say) must not stop the rest: one by one.
                let mut made = 0usize;
                let mut bad = Vec::new();
                for (content, text) in batch.iter().zip(texts) {
                    let key = entry_key(content.as_str());
                    match embed_within(&cfg, vec![text], BATCH_TIMEOUT) {
                        Ok(mut v) if v.len() == 1 => {
                            let vector = v.remove(0);
                            with_store(&mk, |s| s.put_many(vec![(key, vector)]));
                            made += 1;
                        }
                        _ => bad.push(key),
                    }
                }
                if made == 0 {
                    // Nothing went through: the endpoint is down, not the texts. Try again later.
                    return Err(batch_error);
                }
                FAILED.lock().unwrap_or_else(|p| p.into_inner()).extend(bad);
            }
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

pub fn status() -> VectorStatus {
    let Some(cfg) = active_config() else {
        return VectorStatus::default();
    };
    let mk = model_key(&cfg);
    let (embedded, total) = with_memory(|m| {
        with_store(&mk, |s| {
            m.meaning_coverage(|c| s.get(entry_key(c)).is_some())
        })
    });
    VectorStatus {
        on: true,
        model: cfg.model,
        embedded,
        total,
        running: RUNNING.load(Ordering::SeqCst),
        last_error: LAST_ERROR.lock().unwrap_or_else(|p| p.into_inner()).clone(),
    }
}

/// Run `f` on a plain thread (the embedding client starts its own runtime there).
async fn off_runtime<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || {
        std::thread::spawn(f)
            .join()
            .map_err(|_| "memory vectors: worker failed".to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Memory recalled by meaning (the app's fused recall adds it to the word-matched list).
#[tauri::command]
pub async fn neuro_memory_meaning(
    query: String,
    project: Option<String>,
    limit: Option<usize>,
    min_similarity: Option<f32>,
) -> Result<MeaningResult, String> {
    off_runtime(move || {
        search(
            &query,
            project.as_deref(),
            limit.unwrap_or(24).clamp(1, 100),
            min_similarity.unwrap_or(MIN_SIMILARITY),
        )
    })
    .await?
}

/// Start filling missing vectors (Coding Agent opened, a model switched on, a training set taught).
#[tauri::command]
pub async fn neuro_memory_prime(project: Option<String>) -> Result<VectorStatus, String> {
    off_runtime(move || {
        prime(project);
        status()
    })
    .await
}

#[tauri::command]
pub async fn neuro_memory_vectors_status() -> Result<VectorStatus, String> {
    off_runtime(status).await
}

//! Reproducible benchmark gate for pidges v2.
//!
//! Run with:
//!   cargo run --release --example benchmark
//!
//! Fixtures live in `bench/`: `corpus.jsonl`, `queries.jsonl` and
//! `overlap.jsonl`. The harness never edits the fixtures.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use pidges::memory::{self, Kind, MemoryDoc, Status};
use pidges::names;
use pidges::store::{ForgetMode, ForgetRequest, RecallRequest, RememberRequest, Store};
use serde::Deserialize;
use serde_json::Value;

const RECALL_BUDGET: u64 = 4000;
const ONE_SHOT_BUDGET: u64 = 2000;
const TOP_K: usize = 5;
const LATENCY_RECORDS: usize = 1000;

#[derive(Debug, Deserialize)]
struct CorpusEntry {
    collection: String,
    key: String,
    subject: String,
    kind: String,
    status: String,
    #[serde(default, deserialize_with = "null_vec")]
    tags: Vec<String>,
    #[serde(default, deserialize_with = "null_vec")]
    sources: Vec<String>,
    #[serde(default = "default_author")]
    updated_by: String,
    #[serde(default = "default_timestamp")]
    updated_at: String,
    #[serde(default)]
    supersedes: Option<String>,
    #[serde(default)]
    superseded_by: Option<String>,
    #[serde(default)]
    deprecated_reason: Option<String>,
    #[serde(default)]
    data: Option<Value>,
    #[serde(default)]
    body: String,
}

#[derive(Debug, Deserialize)]
struct QueryCase {
    query: String,
    #[serde(default)]
    collection: Option<String>,
    #[serde(default = "default_true")]
    include_global: bool,
    #[serde(default)]
    status: Option<String>,
    #[serde(default, deserialize_with = "null_vec")]
    kinds: Vec<String>,
    #[serde(default, deserialize_with = "null_vec")]
    tags: Vec<String>,
    expected: Vec<String>,
    #[serde(default)]
    category: String,
}

#[derive(Debug, Deserialize)]
struct OverlapCase {
    probe_subject: String,
    #[serde(default = "default_kind")]
    probe_kind: String,
    #[serde(default, deserialize_with = "null_vec")]
    tags: Vec<String>,
    #[serde(default)]
    expected_ref: Option<String>,
    related: bool,
}

fn default_author() -> String {
    "bench".to_string()
}

fn default_timestamp() -> String {
    "2026-11-29T09:00:00.000Z".to_string()
}

fn default_true() -> bool {
    true
}

fn default_kind() -> String {
    "fact".to_string()
}

fn null_vec<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Option::<Vec<T>>::deserialize(deserializer)?.unwrap_or_default())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("benchmark error: {error}");
        std::process::exit(2);
    }
}

fn run() -> Result<(), String> {
    let fixtures = Path::new("bench");
    let corpus = load_jsonl::<CorpusEntry>(&fixtures.join("corpus.jsonl"))?;
    let queries = load_jsonl::<QueryCase>(&fixtures.join("queries.jsonl"))?;
    let overlap = load_jsonl::<OverlapCase>(&fixtures.join("overlap.jsonl"))?;
    if corpus.len() != 200 {
        return Err(format!(
            "bench/corpus.jsonl has {} records; the design requires 200",
            corpus.len()
        ));
    }
    if queries.len() != 40 {
        return Err(format!(
            "bench/queries.jsonl has {} queries; the design requires 40",
            queries.len()
        ));
    }
    if overlap.len() != 80 {
        return Err(format!(
            "bench/overlap.jsonl has {} probes; the design requires 80",
            overlap.len()
        ));
    }

    let statuses = corpus
        .iter()
        .map(|entry| {
            (
                format!("{}/{}", entry.collection, entry.key),
                entry.status.clone(),
            )
        })
        .collect::<HashMap<_, _>>();
    validate_corpus(&corpus, &statuses)?;
    validate_queries(&queries, &statuses)?;
    validate_overlap(&overlap, &statuses)?;

    let work = tempfile::tempdir().map_err(|error| format!("cannot create temp dir: {error}"))?;
    let store_path = work.path().join("corpus-store");
    write_corpus(&store_path, &corpus)?;
    let store = Store::open(&store_path).map_err(|error| error.to_string())?;
    println!(
        "corpus: {} memories, {} queries",
        corpus.len(),
        queries.len()
    );

    let mut pidges_p5 = 0.0;
    let mut pidges_rp = 0.0;
    let mut pidges_mrr = 0.0;
    let mut pidges_r5 = 0.0;
    let mut pidges_ndcg = 0.0;
    let mut naive_p5 = 0.0;
    let mut naive_rp = 0.0;
    let mut naive_r5 = 0.0;
    let mut naive_ndcg = 0.0;
    let mut disciplined_p5 = 0.0;
    let mut disciplined_rp = 0.0;
    let mut disciplined_r5 = 0.0;
    let mut disciplined_ndcg = 0.0;
    let mut scoped_p5 = 0.0;
    let mut scoped_rp = 0.0;
    let mut scoped_r5 = 0.0;
    let mut scoped_ndcg = 0.0;
    let mut one_shot = 0usize;
    let mut leakage = 0usize;
    let mut by_category: BTreeMap<String, (usize, f64, f64)> = BTreeMap::new();
    let mut eligible_queries = 0usize;

    let disciplined_dir = work.path().join("disciplined");
    write_disciplined_vault(&store_path.join("vault"), &disciplined_dir, &statuses)?;

    for case in &queries {
        let request = recall_request(case, RECALL_BUDGET, TOP_K);
        let result = store.recall(request).map_err(|error| error.to_string())?;
        let refs = result
            .memories
            .iter()
            .map(|memory| memory.reference.clone())
            .collect::<Vec<_>>();
        let expected = case.expected.iter().cloned().collect::<HashSet<_>>();
        let hits = refs
            .iter()
            .filter(|reference| expected.contains(*reference))
            .count();
        let precision = hits as f64 / TOP_K as f64;
        let precision_at_r = r_precision(&refs, &expected);
        let mrr = reciprocal_rank(&refs, &expected);
        let recall = if expected.is_empty() {
            0.0
        } else {
            hits as f64 / expected.len() as f64
        };
        if std::env::var_os("PIDGES_BENCH_DEBUG").is_some() {
            let positions = case
                .expected
                .iter()
                .map(|reference| {
                    refs.iter()
                        .position(|hit| hit == reference)
                        .map_or("miss".to_string(), |index| (index + 1).to_string())
                })
                .collect::<Vec<_>>()
                .join(",");
            println!(
                "debug {:?} cat={} expected_ranks=[{}]",
                case.query, case.category, positions
            );
        }
        pidges_p5 += precision;
        pidges_rp += precision_at_r;
        pidges_r5 += recall;
        pidges_ndcg += ndcg_at_5(&refs, &expected);
        pidges_mrr += mrr;
        eligible_queries += 1;

        if refs.iter().any(|reference| {
            statuses
                .get(reference)
                .is_some_and(|status| status != "active")
        }) {
            leakage += 1;
        }

        let one_shot_result = store
            .recall(recall_request(case, ONE_SHOT_BUDGET, TOP_K))
            .map_err(|error| error.to_string())?;
        let present = expected
            .iter()
            .filter(|reference| {
                one_shot_result
                    .memories
                    .iter()
                    .any(|memory| memory.reference.as_str() == reference.as_str())
            })
            .count();
        let sufficient = if expected.len() == 1 {
            present == 1
        } else {
            present >= 2
        };
        if sufficient {
            one_shot += 1;
        }

        let naive = rg_rank(&store_path.join("vault"), &case.query, false, None, true)?;
        let disciplined = rg_rank(&disciplined_dir, &case.query, true, None, true)?;
        let scoped = rg_rank(
            &disciplined_dir,
            &case.query,
            true,
            case.collection.as_deref(),
            case.include_global,
        )?;
        let naive_hits = naive
            .iter()
            .filter(|reference| expected.contains(*reference))
            .count();
        let disciplined_hits = disciplined
            .iter()
            .filter(|reference| expected.contains(*reference))
            .count();
        naive_p5 += naive_hits as f64 / TOP_K as f64;
        naive_rp += r_precision(&naive, &expected);
        naive_ndcg += ndcg_at_5(&naive, &expected);
        naive_r5 += if expected.is_empty() {
            0.0
        } else {
            naive_hits as f64 / expected.len() as f64
        };
        disciplined_p5 += disciplined_hits as f64 / TOP_K as f64;
        disciplined_rp += r_precision(&disciplined, &expected);
        disciplined_ndcg += ndcg_at_5(&disciplined, &expected);
        disciplined_r5 += if expected.is_empty() {
            0.0
        } else {
            disciplined_hits as f64 / expected.len() as f64
        };

        let scoped_hits = scoped
            .iter()
            .filter(|reference| expected.contains(*reference))
            .count();
        scoped_p5 += scoped_hits as f64 / TOP_K as f64;
        scoped_rp += r_precision(&scoped, &expected);
        scoped_ndcg += ndcg_at_5(&scoped, &expected);
        scoped_r5 += if expected.is_empty() {
            0.0
        } else {
            scoped_hits as f64 / expected.len() as f64
        };

        let category = if case.category.is_empty() {
            "uncategorised".to_string()
        } else {
            case.category.clone()
        };
        let entry = by_category.entry(category).or_insert((0, 0.0, 0.0));
        entry.0 += 1;
        entry.1 += precision;
        entry.2 += recall;
    }

    let denominator = eligible_queries as f64;
    let pidges_p5 = pidges_p5 / denominator;
    let pidges_rp = pidges_rp / denominator;
    let pidges_mrr = pidges_mrr / denominator;
    let pidges_r5 = pidges_r5 / denominator;
    let pidges_ndcg = pidges_ndcg / denominator;
    let naive_p5 = naive_p5 / denominator;
    let naive_rp = naive_rp / denominator;
    let naive_r5 = naive_r5 / denominator;
    let naive_ndcg = naive_ndcg / denominator;
    let disciplined_p5 = disciplined_p5 / denominator;
    let disciplined_rp = disciplined_rp / denominator;
    let disciplined_r5 = disciplined_r5 / denominator;
    let disciplined_ndcg = disciplined_ndcg / denominator;
    let scoped_p5 = scoped_p5 / denominator;
    let scoped_rp = scoped_rp / denominator;
    let scoped_r5 = scoped_r5 / denominator;
    let scoped_ndcg = scoped_ndcg / denominator;
    let one_shot_rate = one_shot as f64 / denominator;

    println!();
    println!("ranking (mean over {eligible_queries} queries)");
    println!(
        "  pidges             P@5 {pidges_p5:.3}  R-Prec {pidges_rp:.3}  R@5 {pidges_r5:.3}  nDCG@5 {pidges_ndcg:.3}  MRR {pidges_mrr:.3}"
    );
    println!(
        "  naive rg           P@5 {naive_p5:.3}  R-Prec {naive_rp:.3}  R@5 {naive_r5:.3}  nDCG@5 {naive_ndcg:.3}"
    );
    println!(
        "  disciplined rg     P@5 {disciplined_p5:.3}  R-Prec {disciplined_rp:.3}  R@5 {disciplined_r5:.3}  nDCG@5 {disciplined_ndcg:.3}"
    );
    println!(
        "  scoped rg (extra)  P@5 {scoped_p5:.3}  R-Prec {scoped_rp:.3}  R@5 {scoped_r5:.3}  nDCG@5 {scoped_ndcg:.3}"
    );
    println!(
        "  delta vs naive     R-Prec {:.1} pp",
        (pidges_rp - naive_rp) * 100.0
    );
    println!(
        "  delta vs disciplined R-Prec {:.1} pp  R@5 {:.1} pp",
        (pidges_rp - disciplined_rp) * 100.0,
        (pidges_r5 - disciplined_r5) * 100.0
    );
    println!(
        "  delta vs scoped rg  R-Prec {:.1} pp  R@5 {:.1} pp",
        (pidges_rp - scoped_rp) * 100.0,
        (pidges_r5 - scoped_r5) * 100.0
    );
    println!("  active leakage     {leakage} queries");
    println!("  one-shot           {:.1}%", one_shot_rate * 100.0);

    println!();
    println!("by category");
    for (category, (count, precision, recall)) in &by_category {
        println!(
            "  {category:<22} n={count:<2} P@5 {:.3}  R@5 {:.3}",
            precision / *count as f64,
            recall / *count as f64
        );
    }

    let overlap = overlap_metrics(&store_path, &corpus, &overlap)?;
    println!();
    println!("overlap advice");
    println!(
        "  related Recall@3   {:.1}%  ({}/{})",
        overlap.related_recall * 100.0,
        overlap.related_hits,
        overlap.related_total
    );
    println!(
        "  unrelated false+  {:.1}%  ({}/{})",
        overlap.false_positive_rate * 100.0,
        overlap.false_positives,
        overlap.unrelated_total
    );

    let latency = latency_metrics(work.path())?;
    println!();
    println!("latency over {LATENCY_RECORDS} records");
    println!("  warm open median   {:?}", latency.open_median);
    println!("  warm open p95      {:?}", latency.open_p95);
    println!("  recall p95         {:?}", latency.recall_p95);
    println!("  identifier p95     {:?}", latency.unique_recall_p95);
    println!("  conceptual p95     {:?}", latency.concept_recall_p95);
    println!("  cold-cache p95     {:?}", latency.cold_recall_p95);
    println!("  rebuild median     {:?}", latency.rebuild_median);
    println!("  zero Git spawns    {}", latency.no_git_spawns);

    let mut failures = Vec::new();
    if pidges_rp - naive_rp < 0.20 {
        failures.push("pidges must beat naive rg by at least +20 pp R-Precision");
    }
    if leakage != 0 {
        failures.push("default recall must have zero superseded/deprecated leakage");
    }
    if pidges_rp - disciplined_rp < 0.10 {
        failures.push("pidges must beat disciplined rg by at least +10 pp R-Precision");
    }
    if pidges_r5 - disciplined_r5 < 0.10 {
        failures.push("pidges must beat disciplined rg by at least +10 pp R@5");
    }
    if one_shot_rate < 0.85 {
        failures.push("one-shot sufficiency must be at least 85% within 2,000 characters");
    }
    if overlap.related_recall < 0.80 {
        failures.push("overlap advice must reach at least 80% Recall@3");
    }
    if overlap.false_positive_rate > 0.15 {
        failures.push("overlap advice must stay at or below 15% false positives");
    }
    if latency.open_p95 >= Duration::from_millis(50) {
        failures.push("warm open p95 must be under 50 ms");
    }
    if latency.recall_p95 >= Duration::from_millis(15) {
        failures.push("cached-burst recall p95 must be under 15 ms");
    }
    if latency.cold_recall_p95 >= Duration::from_millis(15) {
        failures.push("cold-cache recall p95 must be under 15 ms");
    }
    if !latency.no_git_spawns {
        failures.push("recall must not spawn Git");
    }
    if latency.rebuild_median >= Duration::from_millis(300) {
        failures.push("full rebuild median must be under 300 ms");
    }

    println!();
    if failures.is_empty() {
        println!("automated benchmark: PASS");
        if pidges_r5 - scoped_r5 < 0.10 {
            println!(
                "note: the stronger collection-scoped rg baseline reaches {:.1} pp R@5, below the \
                 +10 pp target",
                (pidges_r5 - scoped_r5) * 100.0
            );
        }
        println!("release gate: PENDING 14-day dogfood across at least two agent harnesses");
        Ok(())
    } else {
        println!("automated benchmark: FAIL");
        for failure in failures {
            println!("  - {failure}");
        }
        Err("automated benchmark criteria were not met".to_string())
    }
}

fn load_jsonl<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<Vec<T>, String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    text.lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(index, line)| {
            serde_json::from_str::<T>(line)
                .map_err(|error| format!("{} line {}: {error}", path.display(), index + 1))
        })
        .collect()
}

fn validate_corpus(
    corpus: &[CorpusEntry],
    statuses: &HashMap<String, String>,
) -> Result<(), String> {
    let mut seen = HashSet::new();
    let mut active = 0;
    let mut superseded = 0;
    let mut deprecated = 0;
    let mut pairs = 0;
    for entry in corpus {
        let reference = format!("{}/{}", entry.collection, entry.key);
        names::validate_name("collection", &entry.collection).map_err(|error| {
            format!(
                "corpus record {reference} has an invalid collection: {}",
                error.message
            )
        })?;
        names::validate_name("key", &entry.key).map_err(|error| {
            format!(
                "corpus record {reference} has an invalid key: {}",
                error.message
            )
        })?;
        memory::validate_tags(&entry.tags).map_err(|error| {
            format!(
                "corpus record {reference} has invalid tags: {}",
                error.message
            )
        })?;
        Kind::parse(&entry.kind).map_err(|error| {
            format!(
                "corpus record {reference} has invalid kind: {}",
                error.message
            )
        })?;
        if !seen.insert(reference.clone()) {
            return Err(format!("duplicate corpus ref: {reference}"));
        }
        match entry.status.as_str() {
            "active" => active += 1,
            "superseded" => superseded += 1,
            "deprecated" => deprecated += 1,
            other => return Err(format!("invalid corpus status {other:?} for {reference}")),
        }
        if entry.status == "superseded" {
            let target = entry
                .superseded_by
                .as_deref()
                .ok_or_else(|| format!("superseded record {reference} has no superseded_by"))?;
            if statuses.get(target) != Some(&"active".to_string()) {
                return Err(format!(
                    "superseded record {reference} points at non-active {target}"
                ));
            }
        } else if entry.superseded_by.is_some() {
            return Err(format!(
                "non-superseded record {reference} has superseded_by"
            ));
        }
        if entry.status != "deprecated" && entry.deprecated_reason.is_some() {
            return Err(format!(
                "non-deprecated record {reference} has deprecated_reason"
            ));
        }
        if let Some(target) = &entry.supersedes {
            if statuses.get(target) != Some(&"superseded".to_string()) {
                return Err(format!(
                    "replacement {reference} supersedes a record that is not superseded: {target}"
                ));
            }
            let target_entry = corpus
                .iter()
                .find(|candidate| format!("{}/{}", candidate.collection, candidate.key) == *target)
                .ok_or_else(|| format!("replacement {reference} supersedes missing {target}"))?;
            if target_entry.superseded_by.as_deref() != Some(reference.as_str()) {
                return Err(format!(
                    "replacement {reference} and superseded {target} are inconsistent"
                ));
            }
            pairs += 1;
        }
    }
    if active != 140 || superseded != 40 || deprecated != 20 || pairs != 40 {
        return Err(format!(
            "corpus must have 140 active, 40 superseded, 20 deprecated and 40 pairs; got \
             {active}, {superseded}, {deprecated}, {pairs}"
        ));
    }
    Ok(())
}

fn validate_queries(
    queries: &[QueryCase],
    statuses: &HashMap<String, String>,
) -> Result<(), String> {
    for case in queries {
        if case.expected.is_empty() {
            return Err(format!("query {:?} has no expected refs", case.query));
        }
        for reference in &case.expected {
            let status = statuses
                .get(reference)
                .ok_or_else(|| format!("query expected ref does not exist: {reference}"))?;
            if status != "active" {
                return Err(format!(
                    "query expected ref {reference} has status {status}, not active"
                ));
            }
        }
    }
    Ok(())
}

fn validate_overlap(
    overlap: &[OverlapCase],
    statuses: &HashMap<String, String>,
) -> Result<(), String> {
    for case in overlap {
        match (&case.expected_ref, case.related) {
            (Some(reference), true) => {
                if statuses.get(reference) != Some(&"active".to_string()) {
                    return Err(format!(
                        "overlap expected ref is not active or does not exist: {reference}"
                    ));
                }
            }
            (None, false) => {}
            (Some(_), false) => {
                return Err("an unrelated overlap probe must have a null expected_ref".to_string())
            }
            (None, true) => {
                return Err("a related overlap probe must have an expected_ref".to_string())
            }
        }
    }
    Ok(())
}

fn write_corpus(store_path: &Path, corpus: &[CorpusEntry]) -> Result<(), String> {
    let vault = store_path.join("vault");
    for entry in corpus {
        let kind = Kind::parse(&entry.kind).map_err(|error| error.message)?;
        let status = Status::parse(&entry.status).map_err(|error| error.message)?;
        let directory = vault.join(&entry.collection);
        fs::create_dir_all(&directory)
            .map_err(|error| format!("cannot create {}: {error}", directory.display()))?;
        let document = memory::render(&MemoryDoc {
            key: &entry.key,
            subject: &entry.subject,
            kind,
            status,
            tags: &entry.tags,
            sources: &entry.sources,
            data: entry.data.as_ref(),
            updated_by: &entry.updated_by,
            updated_at: &entry.updated_at,
            supersedes: entry.supersedes.as_deref(),
            superseded_by: entry.superseded_by.as_deref(),
            deprecated_reason: entry.deprecated_reason.as_deref(),
            body: &entry.body,
        });
        fs::write(directory.join(format!("{}.md", entry.key)), document)
            .map_err(|error| format!("cannot write corpus memory: {error}"))?;
    }
    Ok(())
}

fn write_disciplined_vault(
    source: &Path,
    destination: &Path,
    statuses: &HashMap<String, String>,
) -> Result<(), String> {
    fs::create_dir_all(destination)
        .map_err(|error| format!("cannot create {}: {error}", destination.display()))?;
    for collection in fs::read_dir(source).map_err(|error| error.to_string())? {
        let collection = collection.map_err(|error| error.to_string())?;
        if !collection.path().is_dir() || collection.file_name() == ".git" {
            continue;
        }
        let collection_name = collection.file_name().to_string_lossy().to_string();
        for file in fs::read_dir(collection.path()).map_err(|error| error.to_string())? {
            let file = file.map_err(|error| error.to_string())?;
            let Some(key) = file
                .file_name()
                .to_string_lossy()
                .strip_suffix(".md")
                .map(str::to_owned)
            else {
                continue;
            };
            let reference = format!("{collection_name}/{key}");
            let archived = statuses
                .get(&reference)
                .is_some_and(|status| status != "active");
            let target_dir = if archived {
                destination.join("archive").join(&collection_name)
            } else {
                destination.join(&collection_name)
            };
            fs::create_dir_all(&target_dir)
                .map_err(|error| format!("cannot create {}: {error}", target_dir.display()))?;
            fs::copy(file.path(), target_dir.join(format!("{key}.md")))
                .map_err(|error| format!("cannot copy benchmark memory: {error}"))?;
        }
    }
    Ok(())
}

fn recall_request(case: &QueryCase, max_chars: u64, limit: usize) -> RecallRequest {
    RecallRequest {
        query: if case.query.trim().is_empty() {
            None
        } else {
            Some(case.query.clone())
        },
        collection: case.collection.clone(),
        include_global: case.include_global,
        kinds: case
            .kinds
            .iter()
            .filter_map(|kind| Kind::parse(kind).ok())
            .collect(),
        tags: case.tags.clone(),
        status: case
            .status
            .as_deref()
            .and_then(|status| Status::parse(status).ok())
            .unwrap_or(Status::Active),
        max_chars: Some(max_chars),
        limit: Some(limit as u64),
    }
}

fn rg_rank(
    vault: &Path,
    query: &str,
    disciplined: bool,
    scope: Option<&str>,
    include_global: bool,
) -> Result<Vec<String>, String> {
    let tokens = query_tokens(query);
    if tokens.is_empty() {
        return Ok(Vec::new());
    }
    let mut command = Command::new("rg");
    command
        .current_dir(vault)
        .args(["-i", "-F", "-c", "--no-messages", "--glob", "*.md"]);
    if disciplined {
        command.args(["--glob", "!archive/**"]);
    }
    for token in &tokens {
        command.arg("-e").arg(token);
    }
    match scope {
        Some(collection) => {
            command.arg(collection);
            if include_global && collection != "global" {
                command.arg("global");
            }
        }
        None => {
            command.arg(".");
        }
    }
    let output = command
        .output()
        .map_err(|error| format!("cannot run rg: {error}"))?;
    if !output.status.success() && output.status.code() != Some(1) {
        return Err(format!(
            "rg failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let Some((path, count)) = line.rsplit_once(':') else {
            continue;
        };
        let Ok(count) = count.parse::<usize>() else {
            continue;
        };
        let path = path
            .trim_start_matches(".\\")
            .trim_start_matches("./")
            .replace('\\', "/");
        let Some(reference) = path.strip_suffix(".md") else {
            continue;
        };
        counts.insert(reference.to_string(), count);
    }
    let mut ranked = counts.into_iter().collect::<Vec<_>>();
    ranked.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    Ok(ranked
        .into_iter()
        .take(TOP_K)
        .map(|(reference, _)| reference)
        .collect())
}

fn r_precision(refs: &[String], expected: &HashSet<String>) -> f64 {
    let cutoff = expected.len().min(TOP_K);
    if cutoff == 0 {
        return 0.0;
    }
    let hits = refs
        .iter()
        .take(cutoff)
        .filter(|reference| expected.contains(*reference))
        .count();
    hits as f64 / cutoff as f64
}

fn reciprocal_rank(refs: &[String], expected: &HashSet<String>) -> f64 {
    expected
        .iter()
        .filter_map(|reference| refs.iter().position(|hit| hit == reference))
        .min()
        .map_or(0.0, |index| 1.0 / (index + 1) as f64)
}

fn ndcg_at_5(refs: &[String], expected: &HashSet<String>) -> f64 {
    let dcg = refs
        .iter()
        .take(TOP_K)
        .enumerate()
        .filter(|(_, reference)| expected.contains(*reference))
        .map(|(index, _)| 1.0 / ((index + 2) as f64).log2())
        .sum::<f64>();
    let ideal = expected.len().min(TOP_K);
    let idcg = (0..ideal)
        .map(|index| 1.0 / ((index + 2) as f64).log2())
        .sum::<f64>();
    if idcg == 0.0 {
        0.0
    } else {
        dcg / idcg
    }
}

fn query_tokens(query: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut tokens = Vec::new();
    let trimmed = query.trim();
    if !trimmed.is_empty()
        && trimmed
            .chars()
            .any(|character| !character.is_alphanumeric() && !character.is_whitespace())
    {
        let token = trimmed.to_lowercase();
        seen.insert(token.clone());
        tokens.push(token);
    }
    for token in query.split(|character: char| !character.is_alphanumeric()) {
        if token.len() < 2 {
            continue;
        }
        let token = token.to_lowercase();
        if seen.insert(token.clone()) {
            tokens.push(token);
        }
        if tokens.len() == 16 {
            break;
        }
    }
    if tokens.is_empty() && !trimmed.is_empty() {
        tokens.push(trimmed.to_lowercase());
    }
    tokens
}

struct OverlapMetrics {
    related_total: usize,
    related_hits: usize,
    related_recall: f64,
    unrelated_total: usize,
    false_positives: usize,
    false_positive_rate: f64,
}

fn overlap_metrics(
    store_path: &Path,
    corpus: &[CorpusEntry],
    overlap: &[OverlapCase],
) -> Result<OverlapMetrics, String> {
    let related_store_path = store_path.to_path_buf();
    let mut related_hits = 0;
    let mut related_total = 0;
    let mut probe_index = 0;

    let related_store = Store::open(&related_store_path).map_err(|error| error.to_string())?;
    for case in overlap.iter().filter(|case| case.related) {
        let expected = case
            .expected_ref
            .as_deref()
            .ok_or_else(|| "related probe has no expected_ref".to_string())?;
        let (collection, _) = expected
            .split_once('/')
            .ok_or_else(|| format!("invalid expected ref: {expected}"))?;
        let kind = Kind::parse(&case.probe_kind).unwrap_or(Kind::Fact);
        let probe_key = format!("related-probe-{probe_index}");
        let result = related_store
            .remember(RememberRequest {
                collection: collection.to_string(),
                key: probe_key.clone(),
                subject: case.probe_subject.clone(),
                kind,
                body: Some("Overlap benchmark probe.".to_string()),
                tags: case.tags.clone(),
                sources: Vec::new(),
                data: None,
                updated_by: "bench".to_string(),
                expected_revision: None,
                supersedes: None,
                supersedes_expected_revision: None,
            })
            .map_err(|error| error.to_string())?;
        if result
            .similar_entries
            .iter()
            .any(|entry| entry.reference == expected)
        {
            related_hits += 1;
        }
        related_store
            .forget(ForgetRequest {
                collection: collection.to_string(),
                key: probe_key,
                mode: ForgetMode::Delete,
                reason: None,
                updated_by: "bench".to_string(),
                expected_revision: None,
            })
            .map_err(|error| error.to_string())?;
        related_total += 1;
        probe_index += 1;
    }
    drop(related_store);

    let unrelated_store_path = store_path.with_file_name("unrelated-store");
    write_corpus(&unrelated_store_path, corpus)?;
    let unrelated_store = Store::open(&unrelated_store_path).map_err(|error| error.to_string())?;
    let mut false_positives = 0;
    let mut unrelated_total = 0;
    probe_index = 0;
    let collections = [
        "global",
        "repo-play-pidges",
        "repo-data-api",
        "repo-web-console",
        "repo-infra",
    ];
    for case in overlap.iter().filter(|case| !case.related) {
        let collection = collections[probe_index % collections.len()];
        let probe_key = format!("unrelated-probe-{probe_index}");
        let kind = Kind::parse(&case.probe_kind).unwrap_or(Kind::Fact);
        let result = unrelated_store
            .remember(RememberRequest {
                collection: collection.to_string(),
                key: probe_key.clone(),
                subject: case.probe_subject.clone(),
                kind,
                body: Some("Overlap benchmark probe.".to_string()),
                tags: case.tags.clone(),
                sources: Vec::new(),
                data: None,
                updated_by: "bench".to_string(),
                expected_revision: None,
                supersedes: None,
                supersedes_expected_revision: None,
            })
            .map_err(|error| error.to_string())?;
        if !result.similar_entries.is_empty() {
            false_positives += 1;
        }
        unrelated_store
            .forget(ForgetRequest {
                collection: collection.to_string(),
                key: probe_key,
                mode: ForgetMode::Delete,
                reason: None,
                updated_by: "bench".to_string(),
                expected_revision: None,
            })
            .map_err(|error| error.to_string())?;
        unrelated_total += 1;
        probe_index += 1;
    }

    Ok(OverlapMetrics {
        related_total,
        related_hits,
        related_recall: related_hits as f64 / related_total.max(1) as f64,
        unrelated_total,
        false_positives,
        false_positive_rate: false_positives as f64 / unrelated_total.max(1) as f64,
    })
}

struct LatencyMetrics {
    open_median: Duration,
    open_p95: Duration,
    recall_p95: Duration,
    unique_recall_p95: Duration,
    concept_recall_p95: Duration,
    cold_recall_p95: Duration,
    rebuild_median: Duration,
    no_git_spawns: bool,
}

fn latency_metrics(work: &Path) -> Result<LatencyMetrics, String> {
    let store_path = work.join("latency-store");
    write_latency_corpus(&store_path)?;
    let store = Store::open(&store_path).map_err(|error| error.to_string())?;
    drop(store);

    let mut opens = Vec::new();
    for _ in 0..10 {
        let started = Instant::now();
        let store = Store::open(&store_path).map_err(|error| error.to_string())?;
        opens.push(started.elapsed());
        drop(store);
    }
    let open_median = percentile(&mut opens.clone(), 50);
    let open_p95 = percentile(&mut opens, 95);

    let store = Store::open(&store_path).map_err(|error| error.to_string())?;
    let old_path = std::env::var_os("PATH");
    std::env::set_var("PATH", work.join("empty-path"));
    let mut recalls = Vec::new();
    let mut unique_recalls = Vec::new();
    let mut concept_recalls = Vec::new();
    let mut no_git_spawns = true;
    for index in 0..50 {
        let value = (index * 37) % LATENCY_RECORDS;
        let query = if index % 2 == 0 {
            format!("LATENCY_{value}")
        } else {
            format!("module {value} build cache")
        };
        let started = Instant::now();
        let result = store.recall(RecallRequest {
            query: Some(query),
            collection: Some("repo-latency".to_string()),
            include_global: true,
            kinds: Vec::new(),
            tags: Vec::new(),
            status: Status::Active,
            max_chars: Some(4000),
            limit: Some(10),
        });
        let elapsed = started.elapsed();
        recalls.push(elapsed);
        if index % 2 == 0 {
            unique_recalls.push(elapsed);
        } else {
            concept_recalls.push(elapsed);
        }
        if result.is_err() {
            no_git_spawns = false;
            break;
        }
    }
    if let Some(path) = old_path {
        std::env::set_var("PATH", path);
    }
    let mut cold_recalls = Vec::new();
    for index in 0..5 {
        std::thread::sleep(Duration::from_millis(1100));
        let query = format!("module {} build cache", (index * 37) % LATENCY_RECORDS);
        let started = Instant::now();
        let result = store.recall(RecallRequest {
            query: Some(query),
            collection: Some("repo-latency".to_string()),
            include_global: true,
            kinds: Vec::new(),
            tags: Vec::new(),
            status: Status::Active,
            max_chars: Some(4000),
            limit: Some(10),
        });
        cold_recalls.push(started.elapsed());
        result.map_err(|error| error.to_string())?;
    }
    drop(store);

    // Warm the vault files and one full rebuild so the measured rebuilds
    // reflect a store that has already been read once, not first-touch
    // antivirus scanning.
    warm_latency_files(&store_path)?;
    let _ = fs::remove_file(store_path.join(".index.sqlite"));
    let _ = fs::remove_file(store_path.join(".index.sqlite-wal"));
    let _ = fs::remove_file(store_path.join(".index.sqlite-shm"));
    let store = Store::open(&store_path).map_err(|error| error.to_string())?;
    drop(store);

    let mut rebuilds = Vec::new();
    for _ in 0..5 {
        let _ = fs::remove_file(store_path.join(".index.sqlite"));
        let _ = fs::remove_file(store_path.join(".index.sqlite-wal"));
        let _ = fs::remove_file(store_path.join(".index.sqlite-shm"));
        let started = Instant::now();
        let store = Store::open(&store_path).map_err(|error| error.to_string())?;
        drop(store);
        rebuilds.push(started.elapsed());
    }

    Ok(LatencyMetrics {
        open_median,
        open_p95,
        recall_p95: percentile(&mut recalls, 95),
        unique_recall_p95: percentile(&mut unique_recalls, 95),
        concept_recall_p95: percentile(&mut concept_recalls, 95),
        cold_recall_p95: percentile(&mut cold_recalls, 95),
        rebuild_median: percentile(&mut rebuilds, 50),
        no_git_spawns,
    })
}

fn write_latency_corpus(store_path: &Path) -> Result<(), String> {
    let vault = store_path.join("vault");
    let collection = vault.join("repo-latency");
    fs::create_dir_all(&collection)
        .map_err(|error| format!("cannot create latency corpus: {error}"))?;
    for index in 0..LATENCY_RECORDS {
        let key = format!("latency-{index}");
        let document = memory::render(&MemoryDoc {
            key: &key,
            subject: &format!("Module {index} build cache"),
            kind: if index % 3 == 0 {
                Kind::Fact
            } else {
                Kind::Gotcha
            },
            status: Status::Active,
            tags: &[
                "topic/build".to_string(),
                format!("module/{}", index % 100),
            ],
            sources: &["path:build.gradle".to_string()],
            data: None,
            updated_by: "bench",
            updated_at: "2026-11-29T09:00:00.000Z",
            supersedes: None,
            superseded_by: None,
            deprecated_reason: None,
            body: &format!(
                "Build cache notes for module {index}. Invalidate the cache when the toolchain changes. \
                 Unique marker LATENCY_{index}."
            ),
        });
        fs::write(collection.join(format!("{key}.md")), document)
            .map_err(|error| format!("cannot write latency corpus: {error}"))?;
    }
    Ok(())
}

fn warm_latency_files(store_path: &Path) -> Result<(), String> {
    let collection = store_path.join("vault").join("repo-latency");
    for entry in fs::read_dir(collection).map_err(|error| format!("cannot warm corpus: {error}"))? {
        let entry = entry.map_err(|error| format!("cannot warm corpus: {error}"))?;
        fs::read(entry.path()).map_err(|error| format!("cannot warm corpus: {error}"))?;
    }
    Ok(())
}

fn percentile(samples: &mut [Duration], percent: usize) -> Duration {
    samples.sort();
    samples[(samples.len() - 1) * percent / 100]
}

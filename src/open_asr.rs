use crate::config::AppConfig;
use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::Duration;

type Scores = BTreeMap<String, f64>;

#[derive(Deserialize)]
struct Catalog {
    families: BTreeMap<String, String>,
    bundled_scores: Scores,
}

static CATALOG: LazyLock<Catalog> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/catalog/open-asr-wer.json"))
        .expect("validated Open ASR catalog mapping")
});

fn cache() -> PathBuf {
    AppConfig::local_data_dir().join("open-asr-english-wer.json")
}

pub fn scores() -> Scores {
    let scores: Scores = std::fs::read(cache())
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_else(|| CATALOG.bundled_scores.clone());
    CATALOG
        .families
        .iter()
        .filter_map(|(family, checkpoint)| {
            let wer = *scores.get(checkpoint)?;
            (wer.is_finite() && wer > 0.0).then(|| (family.clone(), wer))
        })
        .collect()
}

pub fn refresh() -> Result<()> {
    // Refresh the entire English table together, so one ranking never mixes snapshots.
    let response = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(6))
        .build()?
        .get("https://hf-audio-open-asr-leaderboard.hf.space/config")
        .send()?
        .error_for_status()?;
    const MAX_SIZE: u64 = 2 * 1024 * 1024;
    let mut bytes = Vec::new();
    response.take(MAX_SIZE + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(
        bytes.len() as u64 <= MAX_SIZE,
        "Open ASR response too large"
    );
    let next = parse_scores(&serde_json::from_slice(&bytes)?)?;
    let path = cache();
    let directory = path.parent().context("Open ASR cache directory")?;
    std::fs::create_dir_all(directory)?;
    let mut temp = tempfile::NamedTempFile::new_in(directory)?;
    serde_json::to_writer(&mut temp, &next)?;
    temp.flush()?;
    temp.persist(path)?;
    Ok(())
}

fn parse_scores(config: &Value) -> Result<Scores> {
    let table = config["components"]
        .as_array()
        .and_then(|components| {
            components
                .iter()
                .find(|component| component["props"]["elem_id"] == "leaderboard-table")
        })
        .context("Open ASR English leaderboard table not found")?;
    let table = &table["props"]["value"];
    anyhow::ensure!(
        table["headers"][2] == "model"
            && table["headers"][3]
                .as_str()
                .is_some_and(|header| header.starts_with("Average WER")),
        "Open ASR leaderboard columns changed"
    );
    let rows = table["data"].as_array().context("Open ASR rows missing")?;
    let mut result = Scores::new();
    for row in rows {
        let Some((checkpoint, wer)) = row[2]
            .as_str()
            .and_then(|label| label.split_once("href=\"https://huggingface.co/"))
            .and_then(|(_, rest)| rest.split_once('"'))
            .and_then(|(checkpoint, _)| row[3].as_f64().map(|wer| (checkpoint, wer)))
        else {
            continue;
        };
        // The labels contain links and badges. Only known upstream IDs enter the cache.
        if wer.is_finite() && wer > 0.0 && CATALOG.families.values().any(|id| id == checkpoint) {
            result.entry(checkpoint.to_owned()).or_insert(wer);
        }
    }
    anyhow::ensure!(!result.is_empty(), "Open ASR returned no mapped scores");
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_only_known_checkpoints_from_the_english_table() {
        let mut value = serde_json::json!({"components":[{"props":{
            "elem_id":"leaderboard-table",
            "value": {
                "headers":["Rank","Change","model","Average WER"],
                "data":[
                    [1,0,"<a href=\"https://huggingface.co/CohereLabs/cohere-transcribe-2.0-nano\">Nano</a>",5.77],
                    [2,0,"<a href=\"https://huggingface.co/CohereLabs/other\">Other</a>",2.0]
                ]
            }
        }}]});
        assert_eq!(
            parse_scores(&value).unwrap(),
            Scores::from([("CohereLabs/cohere-transcribe-2.0-nano".to_owned(), 5.77)])
        );
        value["components"][0]["props"]["value"]["headers"][3] = "Speed".into();
        assert!(parse_scores(&value).is_err());
    }
}

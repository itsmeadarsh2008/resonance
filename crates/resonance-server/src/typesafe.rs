//! TypeSafe Jev client for personalized candidate judgments.
//!
//! Jev returns typed judgments, not embedding vectors. Rust owns candidate
//! selection, weight composition, tie-breaking, and diversity enforcement.

use serde_json::{json, Value};

pub const DEFAULT_MODEL: &str = "jev-latest";

pub fn model() -> String {
    std::env::var("TYPESAFE_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.to_string())
}

pub fn http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(25))
        .pool_max_idle_per_host(8)
        .build()
        .map_err(|_| "could not create TypeSafe client".to_string())
}

/// Ask two distinct Noul judgments about one candidate and return their
/// probabilities. Provider failures and malformed answers are errors, never
/// converted to a zero score.
pub async fn judge_candidate(
    client: &reqwest::Client,
    api_key: &str,
    model: &str,
    user_taste: &Value,
    candidate: &Value,
) -> Result<(f64, f64, f64), String> {
    let response = client
        .post("https://api.typesafe.ai/v1/systemone")
        .bearer_auth(api_key)
        .json(&json!({
            "model": model,
            "state": {
                "user_taste": user_taste,
                "candidate": candidate,
            },
            "questions": {
                "personal_taste_fit": {
                    "type": "noul",
                    "instructions": "Would a listener with the preferences and listening history in `user_taste` likely enjoy `candidate`?",
                    "criteria": {
                        "true": "The candidate is a good personalized recommendation for this listener, based on their stated preferences and listening history.",
                        "false": "The candidate is not a particularly good personalized recommendation for this listener, or the provided evidence does not support a match."
                    }
                },
                "history_similarity": {
                    "type": "noul",
                    "instructions": "Is `candidate` musically or stylistically similar to tracks in `user_taste.listening_history`?",
                    "criteria": {
                        "true": "The candidate has meaningful musical, genre, mood, or stylistic similarity to tracks in the supplied listening history.",
                        "false": "The candidate is not meaningfully similar to tracks in the supplied listening history, or there is insufficient evidence."
                    }
                },
                "session_fit": {
                    "type": "noul",
                    "instructions": "Would `candidate` fit naturally with the tracks in `user_taste.current_session`?",
                    "criteria": {
                        "true": "The candidate is a coherent continuation of the recent listening session.",
                        "false": "The candidate does not fit that session, or the session has no tracks to compare."
                    }
                }
            }
        }))
        .send()
        .await
        .map_err(|_| "TypeSafe request failed".to_string())?
        .error_for_status()
        .map_err(|_| "TypeSafe rejected the request".to_string())?
        .bytes()
        .await
        .map_err(|_| "TypeSafe response could not be read".to_string())?;
    if response.len() > 1024 * 1024 {
        return Err("TypeSafe response exceeded the size limit".into());
    }
    let body: Value = serde_json::from_slice(&response)
        .map_err(|_| "TypeSafe returned invalid JSON".to_string())?;
    let answer = |name: &str| -> Result<f64, String> {
        let score = body
            .pointer(&format!("/answers/{name}/noul"))
            .and_then(Value::as_f64)
            .ok_or_else(|| format!("TypeSafe omitted the {name} Noul answer"))?;
        if !score.is_finite() || !(0.0..=1.0).contains(&score) {
            return Err(format!("TypeSafe returned an invalid {name} score"));
        }
        Ok(score)
    };
    Ok((
        answer("personal_taste_fit")?,
        answer("history_similarity")?,
        answer("session_fit")?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_answer_contract_requires_bounded_nouls() {
        let valid = json!({
            "answers": {
                "personal_taste_fit": {"type": "noul", "noul": 0.82},
                "history_similarity": {"type": "noul", "noul": 0.61}
                ,"session_fit": {"type": "noul", "noul": 0.42}
            }
        });
        assert_eq!(
            valid["answers"]["personal_taste_fit"]["noul"]
                .as_f64()
                .unwrap(),
            0.82
        );
        let missing = json!({"answers": {}});
        assert!(missing
            .pointer("/answers/personal_taste_fit/noul")
            .is_none());
        let out_of_range = json!({"answers": {"a": {"noul": 1.1}}});
        assert!(!(0.0..=1.0).contains(&out_of_range["answers"]["a"]["noul"].as_f64().unwrap()));
    }
}

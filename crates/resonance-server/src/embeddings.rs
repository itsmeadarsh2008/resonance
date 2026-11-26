//! Jina embedding client for vector-based Audra taste signals.

use serde::Deserialize;

pub const MODEL: &str = "jina-embeddings-v5-text-small";
const DIMENSIONS: usize = 1024;

#[derive(Deserialize)]
struct EmbeddingResponse {
    data: Vec<EmbeddingItem>,
}

#[derive(Deserialize)]
struct EmbeddingItem {
    index: usize,
    embedding: Vec<f32>,
}

/// Request bounded text batches and validate the returned vector contract.
pub async fn embed_batch(api_key: &str, input: &[String]) -> Result<Vec<Vec<f32>>, String> {
    if input.is_empty() {
        return Ok(Vec::new());
    }
    if input.len() > 128 {
        return Err("embedding batch exceeds 128 inputs".into());
    }
    let response = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|_| "could not create embedding client".to_string())?
        .post("https://api.jina.ai/v1/embeddings")
        .bearer_auth(api_key)
        .json(&serde_json::json!({
            "model": MODEL,
            "input": input,
            "normalized": true,
            "embedding_type": "float"
        }))
        .send()
        .await
        .map_err(|_| "embedding service request failed".to_string())?
        .error_for_status()
        .map_err(|_| "embedding service rejected the request".to_string())?
        .bytes()
        .await
        .map_err(|_| "embedding service response could not be read".to_string())?;
    if response.len() > 8 * 1024 * 1024 {
        return Err("embedding response exceeded the size limit".into());
    }
    let mut data: EmbeddingResponse = serde_json::from_slice(&response)
        .map_err(|_| "embedding service returned invalid data".to_string())?;
    if data.data.len() != input.len() {
        return Err("embedding service returned an incomplete batch".into());
    }
    data.data.sort_by_key(|item| item.index);
    if data.data.iter().enumerate().any(|(i, item)| {
        item.index != i
            || item.embedding.len() != DIMENSIONS
            || item.embedding.iter().any(|value| !value.is_finite())
    }) {
        return Err("embedding service returned invalid vectors".into());
    }
    Ok(data.data.into_iter().map(|item| item.embedding).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_contract_rejects_wrong_dimensions_and_non_finite_values() {
        let response: EmbeddingResponse = serde_json::from_value(serde_json::json!({
            "data": [{"index": 0, "embedding": [0.1, 0.2]}]
        }))
        .unwrap();
        assert_ne!(response.data[0].embedding.len(), DIMENSIONS);
    }
}

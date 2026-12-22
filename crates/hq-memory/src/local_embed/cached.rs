use std::{path::Path, sync::Arc};

use anyhow::{Result, bail};
use model2vec_rs::model::StaticModel;

use super::{MAX_TOKENS, MODEL, MODEL_FILES, file_matches, local_model_dir};

/// Embed a batch using verified model files already on disk or the loaded model.
/// This entry point does not fetch files or record calls in the spend ledger.
pub async fn embed_cached_only(texts: Vec<String>) -> Result<Vec<Vec<f32>>> {
    let model = if let Some(model) = MODEL.get() {
        model.clone()
    } else {
        load_cached(&local_model_dir()).await?
    };
    Ok(
        tokio::task::spawn_blocking(move || model.encode_with_args(&texts, Some(MAX_TOKENS), 1))
            .await?,
    )
}

async fn load_cached(dir: &Path) -> Result<Arc<StaticModel>> {
    for (name, hash) in MODEL_FILES {
        if !file_matches(&dir.join(name), hash).await {
            bail!("the local embedding model is unavailable");
        }
    }
    // The regular initializer may download. This request loads independently of it.
    let dir = dir.to_path_buf();
    tokio::task::spawn_blocking(move || {
        StaticModel::from_pretrained(&dir, None, None, None)
            .map(Arc::new)
            .map_err(|_| anyhow::anyhow!("the local embedding model is unavailable"))
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn absent_or_corrupt_files_stay_unavailable_without_a_write() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load_cached(dir.path()).await.is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        let file = dir.path().join(MODEL_FILES[0].0);
        std::fs::write(&file, b"corrupt").unwrap();
        assert!(load_cached(dir.path()).await.is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"corrupt");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

use reqwest::header::CONTENT_DISPOSITION;
use serde::{Deserialize, Serialize};

use crate::auth::{format_date, parse_server_date};
use crate::{ArgoError, ArgoSession};

/// Una circolare/comunicazione della bacheca.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Notice {
    #[serde(rename = "pk")]
    pub id: String,
    pub autore: String,
    pub messaggio: String,
    pub data: String,
    #[serde(rename = "datEvento")]
    pub data_evento: String,
    pub categoria: String,
    #[serde(rename = "isPresaVisione")]
    pub is_presa_visione: bool,
    #[serde(rename = "dataScadenza")]
    pub data_scadenza: Option<String>,
    pub url: Option<String>,
    #[serde(rename = "listaAllegati", default)]
    pub allegati: Vec<Allegato>,
}

/// Un allegato di una circolare.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Allegato {
    #[serde(rename = "nomeFile")]
    pub nome_file: String,
    /// uid dell'allegato, usato per risolvere l'url di download
    pub pk: String,
    #[serde(rename = "descrizioneFile")]
    pub descrizione_file: Option<String>,
}

impl ArgoSession {
    /// Recupera l'intera bacheca (sempre come fetch completo: richiama
    /// l'endpoint incrementale dell'API passando sempre la data di inizio
    /// anno, ignorando la semantica di delta `operazione: I/D`). Il
    /// chiamante è responsabile del dedup (es. hash per circolare).
    pub async fn get_bacheca(&self) -> Result<Vec<Notice>, ArgoError> {
        let session = self.session().await;
        let data_inizio_anno = format_date(parse_server_date(&session.data_inizio_anno)?);
        let opzioni = serde_json::to_string(&session.opzioni)?;
        let body = serde_json::json!({
            "dataultimoaggiornamento": data_inizio_anno,
            "opzioni": opzioni,
        });
        let value = self.api_request("dashboard/dashboard", Some(body)).await?;
        let dati = value
            .pointer("/data/dati/0")
            .ok_or_else(|| ArgoError::Api("data.dati[0] mancante nella risposta dashboard".to_string()))?;
        let items = dati
            .get("bacheca")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        let mut notices = Vec::with_capacity(items.len());
        for item in items {
            if item.get("operazione").and_then(|v| v.as_str()) == Some("D") {
                continue;
            }
            match serde_json::from_value::<Notice>(item.clone()) {
                Ok(notice) => notices.push(notice),
                Err(e) => log::warn!("bacheca: elemento scartato, deserializzazione fallita: {e}"),
            }
        }
        log::info!("bacheca: {} circolari recuperate", notices.len());
        Ok(notices)
    }

    /// Risolve l'url firmato per scaricare un allegato della bacheca.
    async fn resolve_allegato_url(&self, allegato: &Allegato) -> Result<String, ArgoError> {
        let body = serde_json::json!({ "uid": allegato.pk });
        let value = self
            .api_request("famiglia/downloadallegatobacheca", Some(body))
            .await?;
        value
            .get("url")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .ok_or_else(|| ArgoError::Api("url mancante nella risposta downloadallegatobacheca".to_string()))
    }

    /// Scarica un singolo allegato in memoria: `(nome_file, bytes)`.
    pub async fn download_allegato_bytes(&self, allegato: &Allegato) -> Result<(String, Vec<u8>), ArgoError> {
        let url = self.resolve_allegato_url(allegato).await?;
        let res = self.http().get(&url).send().await?;
        if !res.status().is_success() {
            return Err(ArgoError::Api(format!(
                "download allegato fallito: HTTP {}",
                res.status()
            )));
        }
        let filename = if !allegato.nome_file.is_empty() {
            allegato.nome_file.clone()
        } else {
            filename_from_content_disposition(&res).unwrap_or_else(|| "allegato".to_string())
        };
        let filename = sanitize_filename(&filename);
        let bytes = res.bytes().await?.to_vec();
        Ok((filename, bytes))
    }

    /// Scarica una lista di allegati in memoria, continuando anche in caso
    /// di errore sul singolo allegato (il chiamante ispeziona ogni `Result`).
    pub async fn download_allegati_bytes(
        &self,
        allegati: &[Allegato],
    ) -> Vec<Result<(String, Vec<u8>), ArgoError>> {
        let mut results = Vec::with_capacity(allegati.len());
        for allegato in allegati {
            results.push(self.download_allegato_bytes(allegato).await);
        }
        results
    }

    /// Scarica una lista di allegati su disco, in `folder_path`. Si ferma al
    /// primo errore.
    pub async fn download_allegati(&self, allegati: &[Allegato], folder_path: &str) -> Result<(), ArgoError> {
        tokio::fs::create_dir_all(folder_path).await?;
        for allegato in allegati {
            let (filename, bytes) = self.download_allegato_bytes(allegato).await?;
            let path = std::path::Path::new(folder_path).join(filename);
            tokio::fs::write(path, bytes).await?;
        }
        Ok(())
    }
}

fn filename_from_content_disposition(res: &reqwest::Response) -> Option<String> {
    let header = res.headers().get(CONTENT_DISPOSITION)?.to_str().ok()?;
    let start = header.find("filename=")? + "filename=".len();
    let rest = header[start..].trim();
    let rest = rest.trim_matches('"');
    let end = rest.find(';').unwrap_or(rest.len());
    Some(rest[..end].trim_matches('"').to_string())
}

/// Tiene solo il nome file (scarta directory/traversal) da un valore
/// fornito dal server, prima di usarlo per un percorso su disco.
fn sanitize_filename(name: &str) -> String {
    std::path::Path::new(name)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or("allegato")
        .to_string()
}

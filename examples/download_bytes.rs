use argo_rs::ArgoSession;
use std::env;
use std::path::Path;

fn detect_file_type(bytes: &[u8]) -> &'static str {
    match bytes {
        [0x25, 0x50, 0x44, 0x46, ..] => "pdf",
        [0x89, 0x50, 0x4E, 0x47, ..] => "png",
        [0xFF, 0xD8, 0xFF, ..] => "jpg",
        [0x50, 0x4B, 0x03, 0x04, ..] => "zip",
        _ => "bin",
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let school_code = env::var("ARGO_SCHOOL_CODE")?;
    let username = env::var("ARGO_USERNAME")?;
    let password = env::var("ARGO_PASSWORD")?;

    let session = ArgoSession::new(&school_code, &username, &password).await?;
    let notices = session.get_bacheca().await?;

    let out_dir = "download_bytes";
    tokio::fs::create_dir_all(out_dir).await?;

    for notice in notices.iter().take(3) {
        for result in session.download_allegati_bytes(&notice.allegati).await {
            match result {
                Ok((filename, bytes)) => {
                    let kind = detect_file_type(&bytes);
                    println!("{filename}: {} bytes, tipo rilevato: {kind}", bytes.len());
                    tokio::fs::write(Path::new(out_dir).join(&filename), &bytes).await?;
                }
                Err(e) => eprintln!("errore scaricando un allegato di '{}': {e}", notice.id),
            }
        }
    }

    Ok(())
}

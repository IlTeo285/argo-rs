use argo_rs::ArgoSession;
use std::env;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let school_code = env::var("ARGO_SCHOOL_CODE")?;
    let username = env::var("ARGO_USERNAME")?;
    let password = env::var("ARGO_PASSWORD")?;

    let session = ArgoSession::new(&school_code, &username, &password).await?;
    println!("Login effettuato.");

    let notices = session.get_bacheca().await?;
    println!("Trovate {} circolari.", notices.len());

    for notice in notices.iter().take(3) {
        println!("- [{}] {}", notice.data, notice.messaggio);
        if notice.allegati.is_empty() {
            continue;
        }
        let folder = format!("esempi_download/{}", notice.id);
        session.download_allegati(&notice.allegati, &folder).await?;
        println!("  allegati salvati in {folder}");
    }

    Ok(())
}

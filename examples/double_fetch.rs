use argo_rs::ArgoSession;
use std::env;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let school_code = env::var("ARGO_SCHOOL_CODE")?;
    let username = env::var("ARGO_USERNAME")?;
    let password = env::var("ARGO_PASSWORD")?;

    let session = ArgoSession::new(&school_code, &username, &password).await?;

    let first = session.get_bacheca().await?;
    println!("prima chiamata: {} circolari", first.len());

    let second = session.get_bacheca().await?;
    println!("seconda chiamata: {} circolari", second.len());

    Ok(())
}

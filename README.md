# argo-rs

Libreria Rust per interagire con il portale **Argo DidUp** (Registro Elettronico), limitatamente alla bacheca/circolari e ai relativi allegati.

Stesso spirito del mio [`spaggiari-rs`](https://github.com/IlTeo285/spaggiari-rs) (libreria per il vecchio portale Spaggiari): un client minimale, senza fronzoli, per leggere circolari scolastiche da codice invece che dal browser.

Il login usa il flusso OAuth2/PKCE reale dell'app didUP famiglia; l'API è REST/JSON (nessuno scraping HTML).

## Uso

```toml
[dependencies]
argo-rs = { path = "../argo-rs" }
```

```rust
use argo_rs::ArgoSession;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let session = ArgoSession::new("SC12345", "nome.utente", "password").await?;

    let notices = session.get_bacheca().await?;
    for notice in &notices {
        println!("{}: {}", notice.data, notice.messaggio);
        session.download_allegati(&notice.allegati, "download").await?;
    }

    Ok(())
}
```

Per riusare una sessione senza rifare il login OAuth2 ogni volta, persistere `session.session().await` (serializzabile) e ricostruire con `ArgoSession::from_session(...)`.

Vedi `examples/usage.rs` (download su disco), `examples/download_bytes.rs` (download in memoria) e `examples/double_fetch.rs` (verifica che due `get_bacheca()` nella stessa sessione tornino entrambe la lista completa).

## Configurazione

Copiare `.env.example` in `.env` e valorizzare:

```
ARGO_SCHOOL_CODE=SC12345
ARGO_USERNAME=nome.utente
ARGO_PASSWORD=tua_password_qui
```

## Scope

Solo autenticazione, profilo e bacheca (circolari + allegati). Voti, assenze, orario, tasse e PCTO non sono coperti da questa libreria.

## Ringraziamenti

Il flusso di login OAuth2/PKCE e la mappatura degli endpoint dell'API famiglia sono stati ricostruiti a partire dal lavoro di reverse engineering di [`DTrombett/portaleargo-api`](https://github.com/DTrombett/portaleargo-api). Senza quel lavoro questa libreria non sarebbe esistita.

## Licenza

MIT

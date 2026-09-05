#[derive(thiserror::Error, Debug)]
pub enum ArgoError {
    #[error("richiesta HTTP fallita: {0}")]
    Http(#[from] reqwest::Error),

    #[error("errore di autenticazione: {0}")]
    Auth(String),

    #[error("sessione scaduta, serve un nuovo login")]
    SessionExpired,

    #[error("versione client non più supportata dal server (HTTP 410)")]
    ClientVersionOutdated,

    #[error("risposta API non valida: {0}")]
    Api(String),

    #[error("errore di parsing: {0}")]
    Parse(#[from] serde_json::Error),

    #[error("errore I/O: {0}")]
    Io(#[from] std::io::Error),
}

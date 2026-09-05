mod auth;
mod bacheca;
mod error;

pub use auth::Session;
pub use bacheca::{Allegato, Notice};
pub use error::ArgoError;

use auth::{
    field_str, format_date, get_code, get_token, opzioni_to_object, random_string, refresh_token,
    BASE_URL, DEFAULT_CLIENT_VERSION,
};
use serde_json::Value;
use tokio::sync::RwLock;

/// Sessione autenticata verso il portale Argo DidUp (bacheca/circolari).
///
/// Il flusso OAuth2/PKCE (con la sua danza di redirect e cookie) è
/// interamente contenuto in `auth::get_code`, con client dedicati: questo
/// client generico basta per le chiamate REST bearer-token e per scaricare
/// gli allegati (che possono avere url firmati con redirect verso storage
/// esterno, quindi qui i redirect vanno seguiti normalmente).
pub struct ArgoSession {
    http: reqwest::Client,
    version: String,
    session: RwLock<Session>,
}

impl ArgoSession {
    /// Effettua il login completo (flusso OAuth2/PKCE + bootstrap API famiglia)
    /// usando la versione client di default.
    pub async fn new(school_code: &str, username: &str, password: &str) -> Result<Self, ArgoError> {
        Self::with_version(school_code, username, password, DEFAULT_CLIENT_VERSION).await
    }

    /// Come [`ArgoSession::new`], specificando la versione da inviare come
    /// header `argo-client-version` (il server rifiuta con HTTP 410 le
    /// versioni troppo vecchie).
    pub async fn with_version(
        school_code: &str,
        username: &str,
        password: &str,
        version: &str,
    ) -> Result<Self, ArgoError> {
        let http = reqwest::Client::builder().build()?;

        let (code, code_verifier) = get_code(school_code, username, password).await?;
        let token = get_token(&http, &code, &code_verifier).await?;

        let login_body = serde_json::json!({
            "lista-opzioni-notifiche": "{}",
            "lista-x-auth-token": "[]",
            "clientID": random_string(163),
        });
        let login_res = raw_request(
            &http,
            "login",
            version,
            &token.access_token,
            &[("x-date-exp-auth", &format_date(token.expire_date))],
            Some(&login_body),
        )
        .await?;
        let login_data = login_res
            .pointer("/data/0")
            .ok_or_else(|| ArgoError::Api("data[0] mancante nella risposta login".to_string()))?;
        let auth_token = field_str(login_data, "token")?;
        let cod_min = field_str(login_data, "codMin")?;
        let login_username = field_str(login_data, "username")?;
        let opzioni = opzioni_to_object(login_data.get("opzioni").unwrap_or(&Value::Null));

        let profilo_res = raw_request(
            &http,
            "profilo",
            version,
            &token.access_token,
            &[
                ("x-auth-token", &auth_token),
                ("x-cod-min", &cod_min),
                ("x-date-exp-auth", &format_date(token.expire_date)),
            ],
            None,
        )
        .await?;
        let pk_scheda = field_str(
            profilo_res
                .pointer("/data/scheda")
                .ok_or_else(|| ArgoError::Api("data.scheda mancante nella risposta profilo".to_string()))?,
            "pk",
        )?;
        let data_inizio_anno = field_str(
            profilo_res
                .pointer("/data/anno")
                .ok_or_else(|| ArgoError::Api("data.anno mancante nella risposta profilo".to_string()))?,
            "dataInizio",
        )?;

        let session = Session {
            access_token: token.access_token,
            refresh_token: token.refresh_token,
            id_token: token.id_token,
            expire_date: token.expire_date,
            scope: token.scope,
            token_type: token.token_type,
            auth_token,
            cod_min,
            pk_scheda,
            data_inizio_anno,
            username: login_username,
            opzioni,
        };

        Ok(Self {
            http,
            version: version.to_string(),
            session: RwLock::new(session),
        })
    }

    /// Ricostruisce una sessione da uno stato persistito dal chiamante
    /// (nessuna I/O su disco qui, a differenza di spaggiari-rs).
    pub fn from_session(session: Session) -> Self {
        Self::from_session_with_version(session, DEFAULT_CLIENT_VERSION)
    }

    pub fn from_session_with_version(session: Session, version: &str) -> Self {
        let http = reqwest::Client::builder()
            .build()
            .expect("client reqwest di default valido");
        Self {
            http,
            version: version.to_string(),
            session: RwLock::new(session),
        }
    }

    /// Ritorna una copia dello stato di sessione corrente, da persistere se necessario.
    pub async fn session(&self) -> Session {
        self.session.read().await.clone()
    }

    /// Verifica che la sessione sia (o possa tornare ad essere, via refresh) valida.
    pub async fn is_valid(&self) -> bool {
        self.api_request("profilo", None).await.is_ok()
    }

    async fn ensure_fresh_token(&self) -> Result<(), ArgoError> {
        let expired = self.session.read().await.is_expired();
        if !expired {
            return Ok(());
        }
        let mut guard = self.session.write().await;
        if !guard.is_expired() {
            return Ok(());
        }
        let refreshed = match refresh_token(&self.http, &guard, &self.version).await {
            Ok(r) => r,
            Err(ArgoError::Auth(msg))
                if msg.to_lowercase().contains("invalid_grant")
                    || msg.to_lowercase().contains("invalid_token") =>
            {
                return Err(ArgoError::SessionExpired);
            }
            Err(e) => return Err(e),
        };
        guard.access_token = refreshed.access_token;
        guard.refresh_token = refreshed.refresh_token;
        guard.expire_date = refreshed.expire_date;
        Ok(())
    }

    pub(crate) async fn api_request(&self, path: &str, body: Option<Value>) -> Result<Value, ArgoError> {
        self.ensure_fresh_token().await?;
        let session = self.session.read().await.clone();
        raw_request(
            &self.http,
            path,
            &self.version,
            &session.access_token,
            &[
                ("x-auth-token", &session.auth_token),
                ("x-cod-min", &session.cod_min),
                ("x-date-exp-auth", &format_date(session.expire_date)),
            ],
            body.as_ref(),
        )
        .await
    }

    pub(crate) fn http(&self) -> &reqwest::Client {
        &self.http
    }
}

/// Chiamata grezza all'API REST famiglia. Usata sia in fase di bootstrap
/// (login/profilo, prima che la `Session` sia completa) sia da
/// [`ArgoSession::api_request`] a sessione stabilita.
async fn raw_request(
    http: &reqwest::Client,
    path: &str,
    version: &str,
    bearer: &str,
    extra_headers: &[(&str, &str)],
    body: Option<&Value>,
) -> Result<Value, ArgoError> {
    let method = if body.is_some() {
        reqwest::Method::POST
    } else {
        reqwest::Method::GET
    };
    let mut req = http
        .request(method, format!("{BASE_URL}/appfamiglia/api/rest/{path}"))
        .header("accept", "application/json")
        .header("argo-client-version", version)
        .header("authorization", format!("Bearer {bearer}"));
    for (key, value) in extra_headers {
        req = req.header(*key, *value);
    }
    if let Some(b) = body {
        req = req.json(b);
    }

    let res = req.send().await?;
    if res.status() == reqwest::StatusCode::GONE {
        return Err(ArgoError::ClientVersionOutdated);
    }
    let value: Value = res.json().await?;
    let success = value.get("success").and_then(|v| v.as_bool()).unwrap_or(true);
    if !success {
        let msg = value
            .get("msg")
            .and_then(|v| v.as_str())
            .unwrap_or("errore sconosciuto")
            .to_string();
        return Err(ArgoError::Api(msg));
    }
    Ok(value)
}

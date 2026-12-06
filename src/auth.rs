use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::{DateTime, Utc};
use rand::Rng;
use reqwest::cookie::Jar;
use reqwest::header::LOCATION;
use reqwest::redirect::Policy;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use url::Url;

use crate::error::ArgoError;

pub(crate) const BASE_URL: &str = "https://www.portaleargo.it";
pub(crate) const AUTH_URL: &str = "https://auth.portaleargo.it";
pub(crate) const CLIENT_ID: &str = "72fd6dea-d0ab-4bb9-8eaa-3ac24c84886c";
pub(crate) const DEFAULT_CLIENT_VERSION: &str = "1.40.0";
pub(crate) const REDIRECT_URI: &str = "it.argosoft.didup.famiglia.new://login-callback";

/// Sessione autenticata verso il portale Argo DidUp.
///
/// Serializzabile: il chiamante decide se e come persisterla (es. su file,
/// a differenza di spaggiari-rs che scriveva un file token da dentro la libreria).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub access_token: String,
    pub refresh_token: String,
    pub id_token: String,
    pub expire_date: DateTime<Utc>,
    pub scope: String,
    pub token_type: String,
    /// header `x-auth-token`, ottenuto dalla chiamata `login` dell'API famiglia
    pub auth_token: String,
    /// header `x-cod-min`, ottenuto dalla chiamata `login` dell'API famiglia
    pub cod_min: String,
    /// `scheda.pk` del profilo, usato come `pkScheda` da alcuni endpoint
    pub pk_scheda: String,
    /// `anno.dataInizio` del profilo, usato come default per il fetch della bacheca
    pub data_inizio_anno: String,
    /// `loginData.username`, richiesto nel body della chiamata di refresh-token
    pub username: String,
    /// `loginData.opzioni` (chiave/valore), richiesto nel body di `dashboard/dashboard`
    pub opzioni: serde_json::Value,
}

impl Session {
    pub(crate) fn is_expired(&self) -> bool {
        self.expire_date <= Utc::now()
    }
}

pub(crate) struct TokenResponse {
    pub access_token: String,
    pub refresh_token: String,
    pub id_token: String,
    pub scope: String,
    pub token_type: String,
    pub expire_date: DateTime<Utc>,
}

pub(crate) fn random_string(len: usize) -> String {
    const CHARSET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut rng = rand::thread_rng();
    (0..len)
        .map(|_| CHARSET[rng.gen_range(0..CHARSET.len())] as char)
        .collect()
}

fn code_challenge(code_verifier: &str) -> String {
    let digest = Sha256::digest(code_verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

/// Estrae un parametro di query da un URL di redirect, tollerando schemi
/// custom (es. `it.argosoft.didup.famiglia.new://login-callback?code=...`)
/// che `Url::parse` a volte non gestisce come ci si aspetterebbe.
fn extract_query_param(location: &str, param: &str) -> Option<String> {
    if let Ok(url) = Url::parse(location) {
        if let Some(value) = url
            .query_pairs()
            .find(|(k, _)| k == param)
            .map(|(_, v)| v.into_owned())
        {
            return Some(value);
        }
    }
    let needle = format!("{param}=");
    let start = location.find(&needle)? + needle.len();
    let rest = &location[start..];
    let end = rest.find('&').unwrap_or(rest.len());
    Some(rest[..end].to_string())
}

fn location_header(response: &reqwest::Response) -> Result<String, ArgoError> {
    response
        .headers()
        .get(LOCATION)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
        .ok_or_else(|| ArgoError::Auth("redirect senza header Location".to_string()))
}

/// Da novembre 2026 Argo chiude il consenso con una pagina HTML 200
/// ("Accesso completato") invece di un redirect: il prossimo URL sta nel
/// link `<a ... href="..." data-auth-app-redirect>`.
fn app_redirect_link(html: &str) -> Option<String> {
    let marker = html.find("data-auth-app-redirect")?;
    let tag_start = html[..marker].rfind("<a")?;
    let tag_end = marker + html[marker..].find('>')?;
    let tag = &html[tag_start..tag_end];
    let href_start = tag.find("href=\"")? + "href=\"".len();
    let href_len = tag[href_start..].find('"')?;
    Some(tag[href_start..href_start + href_len].replace("&amp;", "&"))
}

/// Esegue l'intero flusso OAuth2/PKCE fino ad ottenere il codice di autorizzazione.
///
/// Le due richieste hanno bisogno di policy di redirect diverse (mirror
/// esatto di `getCode` in `DTrombett/portaleargo-api`, che usa `undici` con
/// `maxRedirections: 0` sulla prima e un dispatcher con redirect abilitati
/// sulla seconda): la prima richiede zero hop perché `login_challenge` va
/// letto dal primo `Location`; la seconda deve invece poter seguire i
/// redirect intermedi dell'SSO (Ory Hydra) fino ad arrivare al callback
/// custom-scheme da cui si legge `code`. `reqwest` non permette override
/// di redirect per singola richiesta, quindi usiamo due client che
/// condividono lo stesso cookie jar.
pub(crate) async fn get_code(
    school_code: &str,
    username: &str,
    password: &str,
) -> Result<(String, String), ArgoError> {
    let code_verifier = random_string(43);
    let challenge = code_challenge(&code_verifier);
    let state = random_string(22);
    let nonce = random_string(22);

    let jar = Arc::new(Jar::default());
    let no_redirect_http = reqwest::Client::builder()
        .cookie_provider(jar.clone())
        .redirect(Policy::none())
        .build()?;
    let follow_redirect_http = reqwest::Client::builder()
        .cookie_provider(jar.clone())
        .redirect(Policy::custom(|attempt| {
            if attempt.url().scheme() != "http" && attempt.url().scheme() != "https" {
                attempt.stop()
            } else {
                attempt.follow()
            }
        }))
        .build()?;

    let auth_url = format!(
        "{AUTH_URL}/oauth2/auth?redirect_uri={redirect}&client_id={CLIENT_ID}&response_type=code&prompt=login&state={state}&nonce={nonce}&scope={scope}&code_challenge={challenge}&code_challenge_method=S256",
        redirect = urlencoding_encode(REDIRECT_URI),
        scope = urlencoding_encode("openid offline profile user.roles argo"),
    );

    let res = no_redirect_http.get(&auth_url).send().await?;
    let location = location_header(&res)?;
    let login_challenge = extract_query_param(&location, "login_challenge")
        .ok_or_else(|| ArgoError::Auth("login_challenge mancante nel redirect".to_string()))?;

    let res = follow_redirect_http
        .post(format!("{BASE_URL}/auth/sso/login"))
        .form(&[
            ("challenge", login_challenge.as_str()),
            ("client_id", CLIENT_ID),
            ("famiglia_customer_code", school_code),
            ("login", "true"),
            ("username", username),
            ("password", password),
        ])
        .send()
        .await?;
    let location = match location_header(&res) {
        Ok(location) => location,
        // Nuovo flusso: pagina "Accesso completato" con link verso l'app.
        Err(_) if res.status().is_success() => {
            let html = res.text().await?;
            let link = app_redirect_link(&html).ok_or_else(|| {
                ArgoError::Auth(
                    "pagina di login senza link di ritorno all'app (credenziali errate o flusso cambiato)"
                        .to_string(),
                )
            })?;
            let res = follow_redirect_http.get(&link).send().await?;
            location_header(&res)?
        }
        Err(e) => return Err(e),
    };
    let code = extract_query_param(&location, "code").ok_or_else(|| {
        ArgoError::Auth("credenziali non valide o codice di autorizzazione mancante".to_string())
    })?;

    Ok((code, code_verifier))
}

pub(crate) async fn get_token(
    http: &reqwest::Client,
    code: &str,
    code_verifier: &str,
) -> Result<TokenResponse, ArgoError> {
    let now = Utc::now();
    let res = http
        .post(format!("{AUTH_URL}/oauth2/token"))
        .form(&[
            ("code", code),
            ("grant_type", "authorization_code"),
            ("redirect_uri", REDIRECT_URI),
            ("code_verifier", code_verifier),
            ("client_id", CLIENT_ID),
        ])
        .send()
        .await?;
    let body: serde_json::Value = res.json().await?;

    if let Some(err) = body.get("error").and_then(|v| v.as_str()) {
        let desc = body
            .get("error_description")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        return Err(ArgoError::Auth(format!("{err} {desc}")));
    }

    let access_token = field_str(&body, "access_token")?;
    let refresh_token = field_str(&body, "refresh_token")?;
    let id_token = field_str(&body, "id_token")?;
    let scope = field_str(&body, "scope")?;
    let token_type = field_str(&body, "token_type")?;
    let expires_in = body
        .get("expires_in")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| ArgoError::Api("expires_in mancante nella risposta token".to_string()))?;

    Ok(TokenResponse {
        access_token,
        refresh_token,
        id_token,
        scope,
        token_type,
        expire_date: now + chrono::Duration::seconds(expires_in),
    })
}

/// Rinnova il token usando il refresh token, tramite l'API famiglia (non oauth2/token).
pub(crate) async fn refresh_token(
    http: &reqwest::Client,
    session: &Session,
    version: &str,
) -> Result<TokenResponse, ArgoError> {
    let now = Utc::now();
    let scopes: String = session
        .scope
        .split(' ')
        .collect::<Vec<_>>()
        .join(", ");
    let body = serde_json::json!({
        "r-token": session.refresh_token,
        "client-id": CLIENT_ID,
        "scopes": format!("[{scopes}]"),
        "old-bearer": session.access_token,
        "primo-accesso": "false",
        "ripeti-login": "false",
        "exp-bearer": format_date(session.expire_date),
        "ts-app": format_date(now),
        "proc": "initState_global_random_12345",
        "username": session.username,
    });

    let res = http
        .post(format!("{BASE_URL}/appfamiglia/api/rest/auth/refresh-token"))
        .header("accept", "application/json")
        .header("argo-client-version", version)
        .header("authorization", format!("Bearer {}", session.access_token))
        .header("x-auth-token", &session.auth_token)
        .header("x-cod-min", &session.cod_min)
        .json(&body)
        .send()
        .await?;

    if res.status() == reqwest::StatusCode::GONE {
        return Err(ArgoError::ClientVersionOutdated);
    }

    let data: serde_json::Value = res.json().await?;
    if let Some(err) = data.get("error").and_then(|v| v.as_str()) {
        let desc = data
            .get("error_description")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        return Err(ArgoError::Auth(format!("{err} {desc}")));
    }

    let access_token = field_str(&data, "access_token")?;
    let refresh_token = field_str(&data, "refresh_token")?;
    let expires_in = data
        .get("expires_in")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| ArgoError::Api("expires_in mancante nella risposta refresh".to_string()))?;

    Ok(TokenResponse {
        access_token,
        refresh_token,
        id_token: session.id_token.clone(),
        scope: session.scope.clone(),
        token_type: session.token_type.clone(),
        expire_date: now + chrono::Duration::seconds(expires_in),
    })
}

/// Formatta una data come si aspetta l'API Argo: `yyyy-MM-dd HH:mm:ss.SSS`
/// nel fuso orario locale (l'app ufficiale usa `Date.prototype.getHours()`
/// ecc., quindi orario locale, non UTC).
pub(crate) fn format_date(date: DateTime<Utc>) -> String {
    date.with_timezone(&chrono::Local)
        .format("%Y-%m-%d %H:%M:%S%.3f")
        .to_string()
}

/// Converte in un `DateTime<Utc>` (mezzanotte UTC se la stringa contiene
/// solo la data) una stringa data restituita dall'API (es. `anno.dataInizio`).
pub(crate) fn parse_server_date(value: &str) -> Result<DateTime<Utc>, ArgoError> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(value) {
        return Ok(dt.with_timezone(&Utc));
    }
    for fmt in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M:%S", "%Y-%m-%d"] {
        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(value, fmt) {
            return Ok(naive.and_utc());
        }
        if let Ok(date) = chrono::NaiveDate::parse_from_str(value, fmt) {
            return Ok(date.and_hms_opt(0, 0, 0).unwrap().and_utc());
        }
    }
    Err(ArgoError::Api(format!("formato data non riconosciuto: '{value}'")))
}

/// Converte l'array `[{chiave, valore}, ...]` restituito dall'API in un
/// oggetto `{chiave: valore, ...}`, come si aspetta il body di
/// `dashboard/dashboard`.
pub(crate) fn opzioni_to_object(opzioni: &serde_json::Value) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    if let Some(arr) = opzioni.as_array() {
        for item in arr {
            if let (Some(chiave), Some(valore)) = (item.get("chiave").and_then(|v| v.as_str()), item.get("valore")) {
                map.insert(chiave.to_string(), valore.clone());
            }
        }
    }
    serde_json::Value::Object(map)
}

pub(crate) fn field_str(value: &serde_json::Value, field: &str) -> Result<String, ArgoError> {
    value
        .get(field)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| ArgoError::Api(format!("campo '{field}' mancante nella risposta")))
}

fn urlencoding_encode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estrae_link_continua_dalla_pagina_di_consenso() {
        let html = r#"<a class="auth-button btn" href="https://auth.portaleargo.it/oauth2/auth?client_id=x&amp;consent_verifier=y" data-auth-app-redirect rel="noopener">Continua</a>"#;
        assert_eq!(
            app_redirect_link(html).as_deref(),
            Some("https://auth.portaleargo.it/oauth2/auth?client_id=x&consent_verifier=y")
        );
    }

    #[test]
    fn parses_date_only_and_date_time_strings() {
        assert!(parse_server_date("2024-09-01").is_ok());
        assert!(parse_server_date("2024-09-01T00:00:00").is_ok());
        assert!(parse_server_date("not-a-date").is_err());
    }

    #[test]
    fn formats_date_like_the_argo_app() {
        let date = DateTime::parse_from_rfc3339("2024-09-01T10:30:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let formatted = format_date(date);
        assert!(
            regex_like_match(&formatted),
            "formato inatteso: {formatted}"
        );
    }

    fn regex_like_match(s: &str) -> bool {
        // yyyy-MM-dd HH:mm:ss.SSS senza dipendere da una crate regex
        let bytes = s.as_bytes();
        s.len() == 23
            && bytes[4] == b'-'
            && bytes[7] == b'-'
            && bytes[10] == b' '
            && bytes[13] == b':'
            && bytes[16] == b':'
            && bytes[19] == b'.'
            && s.chars().enumerate().all(|(i, c)| {
                matches!(i, 4 | 7 | 10 | 13 | 16 | 19) || c.is_ascii_digit()
            })
    }
}

use argo_rs::{Allegato, Notice};

/// Forma minima di un elemento `bacheca` restituito da `dashboard/dashboard`,
/// ricostruita dai tipi TypeScript di `DTrombett/portaleargo-api`
/// (`types/apiTypes.ts`). Verifica che i `#[serde(rename = ...)]` combacino
/// con i nomi di campo reali dell'API.
const RAW_NOTICE: &str = r#"{
    "pk": "999",
    "operazione": "I",
    "autore": "Prof. Rossi",
    "messaggio": "Testo della circolare",
    "data": "2024-09-16T00:00:00",
    "datEvento": "2024-09-16T00:00:00",
    "categoria": "Comunicazione",
    "pvRichiesta": false,
    "dataConfermaPresaVisione": "",
    "isPresaVisione": false,
    "dataScadenza": null,
    "adRichiesta": false,
    "dataConfermaAdesione": "",
    "url": null,
    "listaAllegati": [
        {
            "nomeFile": "circolare.pdf",
            "path": "/some/internal/path",
            "descrizioneFile": null,
            "pk": "abc-123",
            "url": "https://example.invalid/allegato"
        }
    ],
    "dataScadAdesione": null,
    "isPresaAdesioneConfermata": false
}"#;

#[test]
fn deserializes_bacheca_item_field_names() {
    let notice: Notice = serde_json::from_str(RAW_NOTICE).expect("deserializzazione fallita");

    assert_eq!(notice.id, "999");
    assert_eq!(notice.autore, "Prof. Rossi");
    assert_eq!(notice.messaggio, "Testo della circolare");
    assert_eq!(notice.data_evento, "2024-09-16T00:00:00");
    assert!(!notice.is_presa_visione);
    assert_eq!(notice.data_scadenza, None);
    assert_eq!(notice.url, None);

    assert_eq!(notice.allegati.len(), 1);
    let Allegato {
        nome_file,
        pk,
        descrizione_file,
    } = &notice.allegati[0];
    assert_eq!(nome_file, "circolare.pdf");
    assert_eq!(pk, "abc-123");
    assert_eq!(*descrizione_file, None);
}

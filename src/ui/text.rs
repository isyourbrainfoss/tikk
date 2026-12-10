// SPDX-License-Identifier: GPL-3.0-or-later
//! User-visible strings. Norwegian Bokmål, in one place. Item names are
//! quoted so a title that looks like the rest of the sentence stays distinct.
//! Code, comments, and docs stay in English.

use crate::store::ChangeKind;
use crate::sync::sharing::PrincipalKind;
use crate::sync::{FailureKind, RejectReason, ShareFailure, ShareFailureKind};

pub const UNDO: &str = "Angre";
pub const ADD_TASK: &str = "Legg til en oppgave";
pub const ADD_SUBTASK: &str = "Legg til en underoppgave";
pub const DELETE: &str = "Slett";
pub const RENAME: &str = "Gi nytt navn";
pub const MOVE_UP: &str = "Flytt opp";
pub const MOVE_DOWN: &str = "Flytt ned";
pub const SET_CATEGORY: &str = "Sett kategori";
pub const SHOW_COMPLETED: &str = "Vis fullførte";
pub const SORT_BY_STORE: &str = "Sorter etter butikk…";
pub const MOVE_TO_ACCOUNT: &str = "Flytt til konto…";
pub const COMPLETED_SECTION: &str = "Fullført";
pub const NEW_LIST: &str = "Ny liste";
pub const ADD_ACCOUNT: &str = "Legg til konto";
pub const EMPTY_TITLE: &str = "Ingen lister ennå";
pub const EMPTY_BODY: &str =
    "Legg til en Nextcloud-konto, eller start en liste som blir på denne enheten.";
pub const STORES: &str = "Butikker";
pub const ADD_STORE: &str = "Legg til butikk";
pub const ADD_AISLE: &str = "Legg til hylle";
pub const RESTORE_STORES: &str = "Gjenopprett standardbutikkene";
pub const ANNET: &str = "Annet";
pub const ALREADY_ON_SERVER: &str = "Denne listen ligger allerede på serveren.";
pub const PICK_ACCOUNT: &str =
    "Neste synkronisering oppretter kalenderen på denne kontoen og laster opp oppgavene.";
pub const NO_ACCOUNT_YET: &str = "Legg til en konto først.";
pub const CLEARTEXT_BANNER: &str =
    "http:// sender apppassordet uten kryptering. Bekreft før du legger det til.";
pub const CLEARTEXT_TITLE: &str = "Sende passordet i klartekst?";
pub const CLEARTEXT_BODY: &str = "Denne serveradressen bruker http://. Basic-autentisering sender apppassordet på nettverket uten kryptering.";
pub const ADD_ANYWAY: &str = "Legg til likevel";
pub const LIST_MENU: &str = "Liste";
pub const MENU: &str = "Meny";
pub const DISMISS: &str = "Lukk";
pub const LISTS: &str = "Lister";
pub const TASKS: &str = "Oppgaver";
pub const SYNC: &str = "Synkroniser nå";
pub const SYNCING: &str = "Synkroniserer…";
pub const SYNCED_NOW: &str = "Synkronisert nå";
pub const NAME: &str = "Navn";
pub const NEW_LIST_BODY: &str = "Gi listen et navn.";
pub const CANCEL: &str = "Avbryt";
pub const ADD: &str = "Legg til";
pub const RENAME_LIST: &str = "Gi listen nytt navn";
pub const DELETE_LIST_TITLE: &str = "Slette listen?";
pub const DELETE_LIST_SYNCED: &str =
    "Listen fjernes fra Tikk. Kalenderen blir liggende på serveren.";
pub const DELETE_LIST_LOCAL: &str = "Dette sletter listen og oppgavene fra denne enheten.";
pub const SORT_BODY: &str =
    "Sorter de åpne punktene etter denne butikken. Underoppgaver blir hos forelderen.";
pub const SORT: &str = "Sorter";
pub const VIEW: &str = "Visning…";
pub const VIEW_TITLE: &str = "Visning";
pub const VIEW_BODY: &str =
    "Gjelder bare denne listen på denne enheten. Egen rekkefølge blir ikke endret.";
pub const GROUP_BY_CATEGORY: &str = "Grupper etter kategori";
pub const APPLY: &str = "Bruk";
pub const SORT_MANUAL: &str = "Egen rekkefølge";
pub const SORT_STORE: &str = "Etter butikk";
pub const SORT_CATEGORY: &str = "Etter kategori";
pub const SORT_LAST_ADDED: &str = "Sist lagt til";
pub const SORT_ALPHABETICAL: &str = "Alfabetisk";
pub const ACCOUNT: &str = "Konto";
pub const MOVE: &str = "Flytt";
pub const ACCOUNTS: &str = "Kontoer";
pub const CHECK: &str = "Merk av";
pub const DRAG_REORDER: &str = "Dra for å endre rekkefølge";
pub const TASK_MENU: &str = "Oppgavemeny";
pub const CLOSE: &str = "Lukk";
pub const SAVE: &str = "Lagre";
pub const OK: &str = "OK";
pub const DELETE_STORE: &str = "Slett butikk";
pub const RENAME_STORE: &str = "Gi butikken nytt navn";
pub const RENAME_AISLE: &str = "Gi hyllen nytt navn";
pub const STORE_NOTE: &str =
    "Coop Mega og Rema 1000 er redigerbare gjetninger, ikke offisielle butikkart.";
pub const ACCOUNTS_INTRO: &str =
    "Bruk et apppassord fra Nextcloud. Tikk lagrer det i systemnøkkelringen, ikke i databasen.";
pub const CLEARTEXT_GROUP: &str = "Klartekst";
pub const GOA: &str = "GNOME Online Accounts";
pub const GOA_LOOKUP: &str = "Slår opp Online Accounts…";
pub const GOA_LOOKUP_SUB: &str = "Dette blokkerer ikke vinduet.";
pub const GOA_UNAVAILABLE: &str = "Online Accounts er ikke tilgjengelig";
pub const GOA_UNAVAILABLE_SUB: &str = "Valget skjules når tjenesten ikke kjører på økta.";
pub const GOA_NONE: &str = "Ingen Nextcloud-konto";
pub const GOA_NONE_SUB: &str = "Legg til en under Innstillinger → Online Accounts.";
pub const GOA_READ_FAILED: &str = "Kunne ikke lese Online Accounts";
pub const APP_PASSWORD: &str = "Apppassord";
pub const APP_PASSWORD_HELP: &str =
    "I Nextcloud: Innstillinger → Sikkerhet → Enheter og økter → Opprett nytt apppassord.";
pub const SERVER_URL: &str = "Serveradresse";
pub const USERNAME: &str = "Brukernavn";
pub const FIELDS_REQUIRED: &str = "Server, brukernavn og apppassord må fylles ut.";
pub const BAD_URL: &str = "Serveradressen må ha http eller https og et vertsnavn.";
pub const SAVED_ACCOUNTS: &str = "Lagrede kontoer";
pub const NO_ACCOUNTS_YET: &str = "Ingen kontoer ennå";
pub const REMOVE: &str = "Fjern";
pub const ALREADY_ADDED: &str = "Allerede lagt til";
pub const USE: &str = "Bruk";
pub const SAVE_ACCOUNT_FAILED: &str = "Kunne ikke lagre kontoen.";
pub const ACCOUNT_NO_SERVER: &str = "Kontoen har ingen server.";
pub const ACCOUNT_NO_USERNAME: &str = "Kontoen har ingen brukernavn.";
pub const ACCOUNT_NO_GOA: &str = "Kontoen har ingen Online Accounts-id.";
pub const GOA_MISSING: &str = "Online Accounts er ikke tilgjengelig.";
pub const GOA_GONE: &str = "Nextcloud-kontoen finnes ikke lenger i Online Accounts.";
pub const SETTINGS: &str = "Innstillinger";
pub const SYNC_INTERVAL: &str = "Synkroniseringsintervall";
pub const SYNC_INTERVAL_BODY: &str = "Manuelt synkroniserer bare når du trykker Synkroniser nå, når appen starter, og etter endringer.";
pub const INTERVAL_MANUAL: &str = "Manuelt";
pub const INTERVAL_1_MIN: &str = "1 min";
pub const INTERVAL_5_MIN: &str = "5 min";
pub const INTERVAL_15_MIN: &str = "15 min";
pub const INTERVAL_30_MIN: &str = "30 min";
pub const INTERVAL_1_HOUR: &str = "1 time";

pub fn open_count(count: i64) -> String {
    if count == 1 {
        "1 åpen".to_string()
    } else {
        format!("{count} åpne")
    }
}

pub fn done(name: &str) -> String {
    format!("«{name}» fullført")
}

pub fn deleted(name: &str) -> String {
    format!("«{name}» slettet")
}

pub fn next_occurrence(name: &str, when: &str) -> String {
    format!("«{name}» neste {when}")
}

pub fn done_repeat_kept(name: &str) -> String {
    format!("«{name}» fullført. Gjentakelsen ble ikke flyttet.")
}

pub fn sorted(store: &str) -> String {
    format!("Sortert etter {store}")
}

pub fn already_sorted(store: &str) -> String {
    format!("Allerede i {store}-rekkefølge")
}

pub fn category_set(name: &str, aisle: &str) -> String {
    format!("«{name}» → {aisle}")
}

pub fn keyring_failed(err: &str) -> String {
    format!("Kunne ikke lagre apppassordet i nøkkelringen: {err}")
}

pub const READ_ONLY_NOTE: &str = "Denne listen er delt med deg som skrivebeskyttet";
pub const READ_ONLY_BADGE: &str = "Skrivebeskyttet";
pub const READ_ONLY_TOOLTIP: &str = "Listen er skrivebeskyttet";
pub const DETAILS: &str = "Detaljer";
pub const SYNC_DETAILS_TITLE: &str = "Synkroniseringen mislyktes";

/// One short line for a list that failed to sync. The full text is behind
/// the details button.
// Sharing a list (Nextcloud calendar sharing).
pub const SHARE_LIST: &str = "Del liste…";
pub const SHARE_INTRO: &str =
    "De du deler med ser listen i Nextcloud. Skriv lar dem også endre den.";
pub const SHARE_SHARED_WITH: &str = "Delt med";
pub const SHARE_NOBODY: &str = "Ingen enda";
pub const SHARE_ADD_GROUP: &str = "Legg til";
pub const SHARE_SEARCH: &str = "Søk etter navn eller gruppe";
pub const SHARE_READ: &str = "Les";
pub const SHARE_WRITE: &str = "Skriv";
pub const SHARE_REMOVE: &str = "Fjern deling";
pub const SHARE_USER: &str = "Bruker";
pub const SHARE_GROUP: &str = "Gruppe";
pub const SHARE_TEAM: &str = "Team";
pub const SHARE_TAP_TO_ADD: &str = "Trykk for å dele, bare lesing";
pub const SHARE_LOADING: &str = "Henter delinger…";
pub const SHARE_SEARCHING: &str = "Søker…";
pub const SHARE_NO_RESULTS: &str = "Ingen treff";
pub const SHARE_LOCAL_TITLE: &str = "Listen er bare på denne enheten";
pub const SHARE_LOCAL_BODY: &str =
    "En lokal liste kan ikke deles. Flytt den til en konto først, så kan du dele den.";
pub const SHARE_NOT_ON_SERVER_TITLE: &str = "Listen er ikke på serveren ennå";
pub const SHARE_NOT_ON_SERVER_BODY: &str =
    "Listen opprettes på serveren ved neste synkronisering. Synkroniser, og prøv igjen.";
pub const NEW_LIST_WHERE: &str = "Hvor skal listen ligge?";
pub const NEW_LIST_LOCAL: &str = "Bare på denne enheten";

/// Why a share change did not go through. Nothing is queued: sharing needs
/// the server, and the dialog says the change was not made.
pub fn share_failure(failure: &ShareFailure) -> String {
    match failure.kind {
        ShareFailureKind::Offline => {
            "Ingen kontakt med serveren. Deling krever nett, og endringen ble ikke gjort."
                .to_string()
        }
        ShareFailureKind::Auth => "Innloggingen ble avvist.".to_string(),
        ShareFailureKind::Forbidden => {
            "Serveren tillater ikke at du deler denne listen.".to_string()
        }
        ShareFailureKind::Missing => "Listen finnes ikke på serveren.".to_string(),
        ShareFailureKind::Unsupported => {
            "Denne serveren kan ikke dele kalendere. Deling virker med Nextcloud.".to_string()
        }
        ShareFailureKind::Other => format!("Delingen mislyktes: {}", failure.detail),
    }
}

pub fn share_title(list: &str) -> String {
    format!("Del «{list}»")
}

pub fn share_kind(kind: PrincipalKind) -> &'static str {
    match kind {
        PrincipalKind::User => SHARE_USER,
        PrincipalKind::Group => SHARE_GROUP,
        PrincipalKind::Circle => SHARE_TEAM,
    }
}

pub fn issue_short(kind: FailureKind) -> &'static str {
    match kind {
        FailureKind::Unreachable => "Ingen kontakt med serveren",
        FailureKind::Auth => "Innloggingen ble avvist",
        FailureKind::Server => "Serveren svarte med feil",
        FailureKind::Other => "Synkroniseringen mislyktes",
    }
}

pub fn lists_failed(count: usize) -> String {
    if count == 1 {
        "1 liste feilet".to_string()
    } else {
        format!("{count} lister feilet")
    }
}

pub fn more_rejected(count: usize) -> String {
    format!("{count} endringer til ble angret fordi serveren avviste dem")
}

/// One toast for one change that was taken back. No undo: it is already undone.
pub fn rejected(list: &str, item: &str, change: ChangeKind, reason: RejectReason) -> String {
    match (reason, change) {
        (RejectReason::ReadOnly, ChangeKind::Added) => {
            format!("«{item}» ble ikke lagret. «{list}» er skrivebeskyttet.")
        }
        (RejectReason::ReadOnly, ChangeKind::Edited) => {
            format!("Endringen i «{item}» ble ikke lagret. «{list}» er skrivebeskyttet.")
        }
        (RejectReason::ReadOnly, ChangeKind::Deleted) => {
            format!("«{item}» ble ikke slettet. «{list}» er skrivebeskyttet.")
        }
        (RejectReason::Refused(code), ChangeKind::Added) => {
            format!("Serveren tok ikke imot «{item}» ({code}). Den er fjernet igjen.")
        }
        (RejectReason::Refused(code), ChangeKind::Edited) => {
            format!("Serveren avviste endringen i «{item}» ({code}). Endringen er angret.")
        }
        (RejectReason::Refused(code), ChangeKind::Deleted) => {
            format!("Serveren avviste slettingen av «{item}» ({code}). Den er tilbake.")
        }
        (RejectReason::Conflict, _) => {
            format!("«{item}» er endret et annet sted. Serverens versjon er beholdt.")
        }
    }
}

/// Relative time after a successful sync. Under a minute is "now".
pub fn synced_ago(elapsed_secs: u64) -> String {
    if elapsed_secs < 60 {
        return SYNCED_NOW.to_string();
    }
    let minutes = elapsed_secs / 60;
    if minutes < 60 {
        return format!("Synkronisert for {minutes} min siden");
    }
    let hours = minutes / 60;
    if hours < 24 {
        if hours == 1 {
            return "Synkronisert for 1 time siden".to_string();
        }
        return format!("Synkronisert for {hours} timer siden");
    }
    let days = hours / 24;
    if days == 1 {
        return "Synkronisert for 1 dag siden".to_string();
    }
    format!("Synkronisert for {days} dager siden")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rejected_change_names_the_item_and_never_offers_undo() {
        let text = rejected(
            "Juleliste (Martine)",
            "Gaver",
            ChangeKind::Added,
            RejectReason::ReadOnly,
        );
        assert_eq!(
            text,
            "«Gaver» ble ikke lagret. «Juleliste (Martine)» er skrivebeskyttet."
        );
        assert!(!text.contains(UNDO));
    }

    #[test]
    fn failure_lines_are_short() {
        for kind in [
            FailureKind::Unreachable,
            FailureKind::Auth,
            FailureKind::Server,
            FailureKind::Other,
        ] {
            assert!(issue_short(kind).len() < 40);
        }
        assert_eq!(lists_failed(1), "1 liste feilet");
        assert_eq!(lists_failed(3), "3 lister feilet");
    }

    #[test]
    fn relative_sync_time_matches_the_norwegian_phrases() {
        assert_eq!(synced_ago(0), "Synkronisert nå");
        assert_eq!(synced_ago(59), "Synkronisert nå");
        assert_eq!(synced_ago(60), "Synkronisert for 1 min siden");
        assert_eq!(synced_ago(3 * 60), "Synkronisert for 3 min siden");
        assert_eq!(synced_ago(60 * 60), "Synkronisert for 1 time siden");
        assert_eq!(synced_ago(2 * 60 * 60), "Synkronisert for 2 timer siden");
        assert_eq!(synced_ago(26 * 60 * 60), "Synkronisert for 1 dag siden");
        assert_eq!(
            synced_ago(3 * 24 * 60 * 60),
            "Synkronisert for 3 dager siden"
        );
    }
    #[test]
    fn share_failures_say_what_happened_and_that_nothing_changed() {
        let failure = |kind| ShareFailure {
            kind,
            detail: "detail".into(),
        };
        let offline = share_failure(&failure(ShareFailureKind::Offline));
        assert!(offline.contains("ikke gjort"), "{offline}");
        assert!(share_failure(&failure(ShareFailureKind::Forbidden)).contains("tillater ikke"));
        assert!(share_failure(&failure(ShareFailureKind::Unsupported)).contains("Nextcloud"));
        assert!(share_failure(&failure(ShareFailureKind::Other)).contains("detail"));
        assert_eq!(share_title("Jul"), "Del «Jul»");
        assert_eq!(share_kind(PrincipalKind::Group), "Gruppe");
    }
}

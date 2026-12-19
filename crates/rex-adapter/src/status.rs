//! État de la fenêtre signalé à Rex : protocole Program Status (`OSC 7501`,
//! révision 0.4, <https://superlogical.com/rex/docs/build/program-status>).
//!
//! Rex l'affiche à sa façon (indicateur dans la liste des sessions, symbole
//! sur un onglet en arrière-plan). Le moteur reste seul à décider des alertes :
//! ceci n'est qu'un affichage de plus.

use crate::resume::base64;

/// Identifiant stable du programme pour Rex.
pub const APP: &str = "matruix";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Rien de nouveau.
    Idle,
    /// Du nouveau à lire (reste affiché jusqu'au prochain signalement).
    Done,
    /// Quelqu'un attend une réponse (mention).
    Blocked,
}

/// Signalement complet : chaque signalement remplace le précédent.
pub fn report(state: State, title: &str, msg: Option<&str>) -> String {
    let state = match state {
        State::Idle => "idle",
        State::Done => "done",
        State::Blocked => "blocked:kind=question",
    };
    let mut body = format!(
        "state={state}:app={APP}:title={}",
        base64(clip(title, 192).as_bytes())
    );
    if let Some(msg) = msg {
        body.push_str(&format!(":msg={}", base64(clip(msg, 2048).as_bytes())));
    }
    format!("\x1b]7501;{body}\x1b\\")
}

/// Retire l'état de cette fenêtre (sortie).
pub fn clear() -> String {
    "\x1b]7501;state=clear\x1b\\".to_owned()
}

/// Coupe le texte à `max` octets sans casser un caractère, sans caractère de contrôle.
fn clip(text: &str, max: usize) -> String {
    let mut out = String::new();
    for c in text.chars().filter(|c| !c.is_control()) {
        if out.len() + c.len_utf8() > max {
            break;
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signalement_avec_accents_en_base64() {
        let s = report(State::Done, "Salon A · équipe", Some("2 non lus"));
        assert!(s.starts_with("\x1b]7501;state=done:app=matruix:title="));
        assert!(s.contains(&format!(":msg={}", base64("2 non lus".as_bytes()))));
        assert!(s.ends_with("\x1b\\"));
        // Aucune valeur ne sort de l'alphabet du protocole.
        let body = &s[7..s.len() - 2];
        assert!(
            body.chars()
                .all(|c| c.is_ascii_alphanumeric() || "_.,+/=-:".contains(c))
        );
    }

    #[test]
    fn coupe_sans_casser_un_caractere() {
        assert_eq!(clip("éé", 3), "é");
        assert_eq!(clip("a\nb", 10), "ab");
    }
}

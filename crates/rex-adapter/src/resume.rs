//! Reprise après redémarrage de Rex : protocole Program Resume (`OSC 7577`,
//! révision 0.6, <https://superlogical.com/rex/docs/build/program-resume>).
//!
//! Le terminal donne un jeton secret au premier processus (`OSC7577_TOKEN`) ;
//! le programme signe avec lui la commande qui le relance. Un onglet de salon
//! ou de fil revient ainsi sur sa cible après un redémarrage de Rex.

use sha2::{Digest, Sha256};

pub const TOKEN_VAR: &str = "OSC7577_TOKEN";

/// Signalement : « relance-moi avec `argv`, dans `cwd` ».
pub fn report(token: &str, pid: u32, time: u64, argv: &[String], cwd: Option<&str>) -> String {
    let argv: Vec<String> = argv.iter().map(|a| base64(a.as_bytes())).collect();
    let mut body = format!("pid={pid}:time={time}:argv={}", argv.join(","));
    if let Some(cwd) = cwd {
        body.push_str(&format!(":cwd={}", base64(cwd.as_bytes())));
    }
    sign(token, &body)
}

/// Retrait, à la sortie voulue par l'utilisateur : ne pas relancer.
pub fn clear(token: &str, pid: u32, time: u64) -> String {
    sign(token, &format!("pid={pid}:time={time}:clear=1"))
}

fn sign(token: &str, body: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(body.as_bytes());
    hash.update(b":");
    hash.update(token.as_bytes());
    let mac: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    format!("\x1b]7577;{body}:mac={mac}\x1b\\")
}

pub(crate) fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // Vecteurs d'exemple de la spécification (jeton factice).
    const TOKEN: &str = "dummy-token-replace-me";

    #[test]
    fn retrait_conforme_a_la_specification() {
        assert_eq!(
            clear(TOKEN, 74877, 1795543200),
            "\x1b]7577;pid=74877:time=1795543200:clear=1:mac=c30603369f98fef581a4098be889175b0c74f0641e49f8b25f4326cb38f97c93\x1b\\"
        );
    }

    #[test]
    fn signalement_conforme_a_la_specification() {
        let s = report(
            TOKEN,
            74877,
            1795543200,
            &["lazygit".into()],
            Some("/home/user/src/project"),
        );
        assert!(s.contains("argv=bGF6eWdpdA==:cwd=L2hvbWUvdXNlci9zcmMvcHJvamVjdA=="));
        assert!(s.ends_with(
            ":mac=35cb909805c380336efd3689a125acc774a9dec8422a1d21492ebec06ca758e1\x1b\\"
        ));
    }

    #[test]
    fn base64_standard() {
        assert_eq!(base64(b"nvim"), "bnZpbQ==");
        assert_eq!(base64(b"-S"), "LVM=");
        assert_eq!(base64(b"ssh"), "c3No");
    }
}

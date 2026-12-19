//! Mise en forme du texte des messages : Markdown courant (gras, italique,
//! `code`, blocs de code, citations, listes, liens), mis en lignes à une
//! largeur donnée. Le style des cartes choisit les couleurs ; ce module ne
//! connaît que la nature de chaque morceau.

use unicode_width::UnicodeWidthStr;

/// Nature d'un morceau de texte.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Kind {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: bool,
    /// Ligne d'un bloc de code (```).
    pub block: bool,
    /// Citation (« > »).
    pub quote: bool,
}

pub type Piece = (String, Kind);

/// Le message mis en lignes de `width` colonnes au plus.
pub fn lines(body: &str, width: usize) -> Vec<Vec<Piece>> {
    let width = width.max(8);
    let mut out = Vec::new();
    let mut in_block = false;
    for raw in body.split('\n') {
        let line = raw.trim_end_matches('\r');
        if line.trim_start().starts_with("```") {
            in_block = !in_block;
            continue;
        }
        if in_block {
            let kind = Kind {
                block: true,
                ..Kind::default()
            };
            out.extend(hard_wrap(line, width).into_iter().map(|l| vec![(l, kind)]));
            continue;
        }
        let (prefix, rest, base) = line_prefix(line);
        let pieces = inline(rest, base);
        let prefix_width = prefix.width();
        let wrapped = wrap_pieces(&pieces, width.saturating_sub(prefix_width).max(4));
        for (n, mut l) in wrapped.into_iter().enumerate() {
            let lead = if n == 0 {
                prefix.clone()
            } else {
                " ".repeat(prefix_width)
            };
            if !lead.is_empty() {
                l.insert(0, (lead, base));
            }
            out.push(l);
        }
    }
    // Pas de lignes vides en fin de message.
    while out.len() > 1
        && out
            .last()
            .is_some_and(|l| l.iter().all(|(t, _)| t.trim().is_empty()))
    {
        out.pop();
    }
    if out.is_empty() {
        out.push(Vec::new());
    }
    out
}

/// Texte sans marqueurs, sur une ligne (aperçu dans la liste des salons).
pub fn plain(body: &str) -> String {
    lines(body, usize::MAX / 4)
        .iter()
        .map(|l| l.iter().map(|(t, _)| t.as_str()).collect::<String>())
        .filter(|l| !l.trim().is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Citation, élément de liste : préfixe affiché, reste de la ligne, style de base.
fn line_prefix(line: &str) -> (String, &str, Kind) {
    let trimmed = line.trim_start();
    let indent = line.len() - trimmed.len();
    if let Some(rest) = trimmed
        .strip_prefix("> ")
        .or_else(|| trimmed.strip_prefix('>'))
    {
        let base = Kind {
            quote: true,
            ..Kind::default()
        };
        return ("▎ ".to_owned(), rest, base);
    }
    for bullet in ["- ", "* ", "+ "] {
        if let Some(rest) = trimmed.strip_prefix(bullet) {
            return (format!("{}• ", " ".repeat(indent)), rest, Kind::default());
        }
    }
    (String::new(), line, Kind::default())
}

/// Marqueurs reconnus dans une ligne.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Bold,
    Italic(char),
    Strike,
    Code,
}

enum Token {
    Text(String),
    Mark(Mark, String),
}

/// Découpe une ligne en morceaux stylés. Un marqueur sans partenaire reste
/// du texte ; `snake_case` et `2*3*4` ne deviennent pas de l'italique.
fn inline(text: &str, base: Kind) -> Vec<Piece> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens: Vec<Token> = Vec::new();
    let mut plain = String::new();
    let mut i = 0;
    let boundary = |c: Option<&char>| c.is_none_or(|c| !c.is_alphanumeric());
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1);
        let prev = if i == 0 { None } else { chars.get(i - 1) };
        let mark = match c {
            '`' => Some((Mark::Code, 1)),
            '*' if next == Some(&'*') => Some((Mark::Bold, 2)),
            '~' if next == Some(&'~') => Some((Mark::Strike, 2)),
            '*' | '_' if boundary(prev) || boundary(next) => Some((Mark::Italic(c), 1)),
            _ => None,
        };
        match mark {
            Some((mark, len)) => {
                if !plain.is_empty() {
                    tokens.push(Token::Text(std::mem::take(&mut plain)));
                }
                tokens.push(Token::Mark(mark, chars[i..i + len].iter().collect()));
                i += len;
                // Code en ligne : tout jusqu'au ` suivant est littéral.
                if mark == Mark::Code
                    && let Some(end) = chars[i..].iter().position(|&c| c == '`')
                {
                    tokens.push(Token::Text(chars[i..i + end].iter().collect()));
                    tokens.push(Token::Mark(Mark::Code, "`".into()));
                    i += end + 1;
                }
            }
            None => {
                plain.push(c);
                i += 1;
            }
        }
    }
    if !plain.is_empty() {
        tokens.push(Token::Text(plain));
    }

    // Appariement des marqueurs ; les orphelins redeviennent du texte.
    let mut paired = vec![false; tokens.len()];
    let mut open: Vec<(Mark, usize)> = Vec::new();
    for (n, token) in tokens.iter().enumerate() {
        if let Token::Mark(mark, _) = token {
            if let Some(pos) = open.iter().rposition(|(m, _)| m == mark) {
                paired[open[pos].1] = true;
                paired[n] = true;
                open.truncate(pos);
            } else {
                open.push((*mark, n));
            }
        }
    }

    let mut kind = base;
    let mut pieces: Vec<Piece> = Vec::new();
    let push = |text: &str, kind: Kind, pieces: &mut Vec<Piece>| {
        if text.is_empty() {
            return;
        }
        match pieces.last_mut() {
            Some((t, k)) if *k == kind => t.push_str(text),
            _ => pieces.push((text.to_owned(), kind)),
        }
    };
    for (n, token) in tokens.iter().enumerate() {
        match token {
            Token::Text(text) => {
                for (part, is_link) in links(text) {
                    let k = Kind {
                        link: is_link && !kind.code,
                        ..kind
                    };
                    push(part, k, &mut pieces);
                }
            }
            Token::Mark(mark, _) if paired[n] => match mark {
                Mark::Bold => kind.bold = !kind.bold,
                Mark::Italic(_) => kind.italic = !kind.italic,
                Mark::Strike => kind.strike = !kind.strike,
                Mark::Code => kind.code = !kind.code,
            },
            Token::Mark(_, raw) => push(raw, kind, &mut pieces),
        }
    }
    pieces
}

/// Adresses web d'un message, dans l'ordre, sans doublon.
pub fn urls(body: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (text, is_link) in links(body) {
        if is_link && !out.iter().any(|u| u == text) {
            out.push(text.to_owned());
        }
    }
    out
}

/// Découpe autour des adresses web (http, https).
fn links(text: &str) -> Vec<(&str, bool)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = ["https://", "http://"]
        .iter()
        .filter_map(|p| rest.find(p))
        .min()
    {
        let end = rest[start..]
            .find(char::is_whitespace)
            .map_or(rest.len(), |e| start + e);
        // Ponctuation finale hors du lien.
        let trimmed =
            rest[start..end].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '\'', '"']);
        let end = start + trimmed.len();
        if start > 0 {
            out.push((&rest[..start], false));
        }
        out.push((&rest[start..end], true));
        rest = &rest[end..];
    }
    if !rest.is_empty() {
        out.push((rest, false));
    }
    out
}

/// Mise en lignes des morceaux, mot par mot, en gardant les styles.
fn wrap_pieces(pieces: &[Piece], width: usize) -> Vec<Vec<Piece>> {
    // Mots : suites de caractères sans espace, éventuellement à cheval sur
    // plusieurs styles ; l'espace qui les précède est gardé.
    let mut words: Vec<Vec<Piece>> = Vec::new();
    let mut current: Vec<Piece> = Vec::new();
    let mut space_before = false;
    let mut spaces: Vec<bool> = Vec::new();
    for (text, kind) in pieces {
        let mut buf = String::new();
        for c in text.chars() {
            if c.is_whitespace() {
                if !buf.is_empty() {
                    current.push((std::mem::take(&mut buf), *kind));
                }
                if !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                    spaces.push(space_before);
                }
                space_before = true;
            } else {
                buf.push(c);
            }
        }
        if !buf.is_empty() {
            current.push((buf, *kind));
        }
    }
    if !current.is_empty() {
        words.push(current);
        spaces.push(space_before);
    }

    let mut lines: Vec<Vec<Piece>> = Vec::new();
    let mut line: Vec<Piece> = Vec::new();
    let mut used = 0;
    for (word, space) in words.into_iter().zip(spaces) {
        let w: usize = word.iter().map(|(t, _)| t.width()).sum();
        let gap = usize::from(space && used > 0);
        if used > 0 && used + gap + w > width {
            lines.push(std::mem::take(&mut line));
            used = 0;
        } else if gap == 1 {
            let kind = line.last().map(|(_, k)| *k).unwrap_or_default();
            // L'espace prend le style courant, sauf code et lien (pas de fond
            // ni de soulignement entre deux mots).
            let kind = Kind {
                code: false,
                link: false,
                ..kind
            };
            line.push((" ".into(), kind));
            used += 1;
        }
        for (text, kind) in word {
            // Mot plus long que la ligne : coupé.
            let mut text = text;
            while used + text.width() > width && !text.is_empty() {
                let room = width.saturating_sub(used).max(1);
                let (head, tail) = split_at_width(&text, room);
                if head.is_empty() {
                    lines.push(std::mem::take(&mut line));
                    used = 0;
                    continue;
                }
                line.push((head, kind));
                lines.push(std::mem::take(&mut line));
                used = 0;
                text = tail;
            }
            used += text.width();
            if !text.is_empty() {
                line.push((text, kind));
            }
        }
    }
    if !line.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    lines
}

fn split_at_width(text: &str, width: usize) -> (String, String) {
    let mut used = 0;
    for (i, c) in text.char_indices() {
        let w = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        if used + w > width {
            return (text[..i].to_owned(), text[i..].to_owned());
        }
        used += w;
    }
    (text.to_owned(), String::new())
}

fn hard_wrap(line: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = line.replace('\t', "    ");
    loop {
        let (head, tail) = split_at_width(&rest, width);
        out.push(head);
        if tail.is_empty() {
            break;
        }
        rest = tail;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(line: &[Piece]) -> String {
        line.iter().map(|(t, _)| t.as_str()).collect()
    }

    #[test]
    fn gras_italique_code_et_liens() {
        let l = lines(
            "du **gras**, de l'*italique* et `du code` : https://example.org.",
            80,
        );
        assert_eq!(l.len(), 1);
        assert_eq!(
            text(&l[0]),
            "du gras, de l'italique et du code : https://example.org."
        );
        let kind = |word: &str| l[0].iter().find(|(t, _)| t.contains(word)).unwrap().1;
        assert!(kind("gras").bold);
        assert!(kind("italique").italic);
        assert!(kind("code").code);
        assert!(kind("example").link);
        assert!(!kind("example.org").bold);
    }

    #[test]
    fn marqueurs_orphelins_et_noms_de_variables() {
        let l = lines("snake_case_name et 2*3 et **pas fermé", 80);
        assert_eq!(text(&l[0]), "snake_case_name et 2*3 et **pas fermé");
        assert!(l[0].iter().all(|(_, k)| !k.italic && !k.bold));
    }

    #[test]
    fn retours_a_la_ligne_blocs_citations_listes() {
        let body = "Liste :\n- un\n- deux\n> cité\n```\nfn main() {}\n```\nfin";
        let l = lines(body, 80);
        let all: Vec<String> = l.iter().map(|l| text(l)).collect();
        assert_eq!(
            all,
            vec!["Liste :", "• un", "• deux", "▎ cité", "fn main() {}", "fin"]
        );
        assert!(l[3].iter().all(|(_, k)| k.quote));
        assert!(l[4][0].1.block);
    }

    #[test]
    fn coupure_a_la_largeur_en_gardant_les_styles() {
        let l = lines("un **mot gras** puis du texte normal assez long", 12);
        assert!(l.iter().all(|l| text(l).width() <= 12));
        let joined: Vec<String> = l.iter().map(|l| text(l)).collect();
        assert_eq!(
            joined.join(" "),
            "un mot gras puis du texte normal assez long"
        );
        assert!(l.iter().flatten().any(|(t, k)| t == "gras" && k.bold));
    }

    #[test]
    fn liens_du_message() {
        assert_eq!(
            super::urls("voir https://a.org/x, puis (http://b.fr) et https://a.org/x."),
            vec!["https://a.org/x".to_owned(), "http://b.fr".to_owned()]
        );
        assert!(super::urls("rien").is_empty());
    }
}

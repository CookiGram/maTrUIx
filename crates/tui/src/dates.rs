//! Jours des messages, à l'heure locale, pour les séparateurs de la
//! conversation (« Aujourd'hui », « Hier », « lundi 14 décembre »).

/// Un jour local.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Day {
    /// Jours depuis le 1er janvier 1970, à l'heure locale.
    pub number: i64,
    pub year: i32,
    /// 1 à 12.
    pub month: u32,
    pub day: u32,
    /// 0 = dimanche.
    pub weekday: u32,
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Jour local d'un horodatage (secondes) ; 0 (inconnu) : aujourd'hui.
pub fn day_of(stamp: u64) -> Day {
    let stamp = if stamp == 0 { now() } else { stamp };
    let t = stamp as libc::time_t;
    // SAFETY : `localtime_r` remplit la structure fournie, sans état partagé.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        tm
    };
    Day {
        number: (stamp as i64 + tm.tm_gmtoff).div_euclid(86_400),
        year: tm.tm_year + 1900,
        month: (tm.tm_mon + 1) as u32,
        day: tm.tm_mday as u32,
        weekday: tm.tm_wday as u32,
    }
}

const WEEKDAYS: [&str; 7] = [
    "dimanche", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi",
];
const MONTHS: [&str; 12] = [
    "janvier",
    "février",
    "mars",
    "avril",
    "mai",
    "juin",
    "juillet",
    "août",
    "septembre",
    "octobre",
    "novembre",
    "décembre",
];

/// « Aujourd'hui », « Hier », le jour de la semaine (moins d'une semaine),
/// sinon la date (avec l'année si ce n'est pas celle d'aujourd'hui).
pub fn label(day: Day, today: Day) -> String {
    let weekday = WEEKDAYS[day.weekday as usize % 7];
    match today.number - day.number {
        0 => "Aujourd'hui".into(),
        1 => "Hier".into(),
        2..=6 => capitalize(weekday),
        _ => {
            let month = MONTHS[(day.month as usize + 11) % 12];
            let mut text = format!("{} {} {}", capitalize(weekday), day.day, month);
            if day.year != today.year {
                text.push_str(&format!(" {}", day.year));
            }
            text
        }
    }
}

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn libelles_des_jours() {
        let today = Day {
            number: 20_000,
            year: 2026,
            month: 12,
            day: 19,
            weekday: 6,
        };
        let back = |n: i64, weekday: u32, day: u32, month: u32, year: i32| Day {
            number: today.number - n,
            year,
            month,
            day,
            weekday,
        };
        assert_eq!(label(today, today), "Aujourd'hui");
        assert_eq!(label(back(1, 5, 18, 12, 2026), today), "Hier");
        assert_eq!(label(back(5, 1, 14, 12, 2026), today), "Lundi");
        assert_eq!(label(back(9, 4, 10, 12, 2026), today), "Jeudi 10 décembre");
        assert_eq!(
            label(back(30, 3, 19, 11, 2025), today),
            "Mercredi 19 novembre 2025"
        );
        // Horodatage inconnu : aujourd'hui.
        assert_eq!(day_of(0), day_of(now()));
    }
}
